//! Thread de amostragem: publica o último `Snapshot` e avisa a interface por callback.

use std::cell::Cell;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use crate::hardware::HardwareCollector;
use crate::process::collect::ProcessCollector;
use crate::rules::{Rule, RuleTracker};
use crate::snapshot::{take_snapshot, CpuSample, Roster, Snapshot};

const FOREGROUND_MS: u64 = 1000;
/// Cadência de regras em segundo plano: roster leve, sem repaint.
const RULES_MS: u64 = 5000;

/// O que a thread coleta. A thread começa pausada até a interface pedir outra coisa.
/// `Performance` = CPU, memória e hardware (aba Desempenho). `Processes` = CPU, memória e roster
/// (aba Processos). `Rules` = só o roster, lento, para as regras (sem aba visível; não avisa a interface).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cadence {
    Performance,
    Processes,
    Rules,
    Paused,
}

impl Cadence {
    /// Intervalo entre amostras; `None` quando não coleta.
    pub fn interval(self) -> Option<Duration> {
        match self {
            Self::Performance | Self::Processes => Some(Duration::from_millis(FOREGROUND_MS)),
            Self::Rules => Some(Duration::from_millis(RULES_MS)),
            Self::Paused => None,
        }
    }

    /// Inclui o roster de processos?
    pub fn collects_processes(self) -> bool {
        matches!(self, Self::Processes | Self::Rules)
    }

    /// Inclui o hardware (CPU detalhada, discos, rede, GPU, bateria)?
    pub fn collects_hardware(self) -> bool {
        self == Self::Performance
    }

    /// Avisa a interface a cada amostra? Não na cadência de regras, para não redesenhar em segundo plano.
    pub fn notifies_ui(self) -> bool {
        self != Self::Rules
    }
}

/// Mensagens para a thread de amostragem.
#[derive(Debug, Clone, PartialEq)]
enum Command {
    Cadence(Cadence),
    Rules(Arc<[Rule]>),
}

type Latest = Arc<Mutex<Option<Arc<Snapshot>>>>;

pub struct SamplerHandle {
    latest: Latest,
    inbox: Sender<Command>,
    /// Última cadência enviada: só envia quando muda, para não acordar a thread a cada quadro.
    sent: Cell<Cadence>,
}

impl SamplerHandle {
    /// Último snapshot já publicado (não bloqueia).
    pub fn latest(&self) -> Option<Arc<Snapshot>> {
        lock(&self.latest).clone()
    }

    pub fn set_cadence(&self, cadence: Cadence) {
        if self.sent.replace(cadence) == cadence {
            return;
        }
        // Se a thread já encerrou, não há cadência a ajustar.
        let _ = self.inbox.send(Command::Cadence(cadence));
    }

    /// Regras persistentes: a thread as aplica a cada processo novo que vê. Só enquanto a cadência
    /// coleta o roster (aba Processos visível): fora dela não há amostra de processos.
    pub fn set_rules(&self, rules: Arc<[Rule]>) {
        let _ = self.inbox.send(Command::Rules(rules));
    }
}

/// Inicia a thread de amostragem. `on_snapshot` roda depois de cada snapshot publicado.
pub fn spawn(on_snapshot: impl Fn() + Send + 'static) -> SamplerHandle {
    let latest: Latest = Arc::new(Mutex::new(None));
    let (inbox_tx, inbox) = mpsc::channel();
    let shared = Arc::clone(&latest);
    thread::spawn(move || run(&inbox, &shared, &on_snapshot));
    SamplerHandle {
        latest,
        inbox: inbox_tx,
        sent: Cell::new(Cadence::Paused),
    }
}

/// Estado que a thread guarda entre amostras.
#[derive(Default)]
struct State {
    prev_cpu: Option<CpuSample>,
    processes: ProcessCollector,
    hardware: HardwareCollector,
    rules: Arc<[Rule]>,
    tracker: RuleTracker,
}

fn run(inbox: &Receiver<Command>, latest: &Latest, on_snapshot: &impl Fn()) {
    let mut cadence = Cadence::Paused;
    let mut state = State::default();
    let mut next_due = Instant::now();
    loop {
        let Some(period) = cadence.interval() else {
            let Ok(command) = inbox.recv() else { return };
            apply_command(command, &mut cadence, &mut state.rules);
            next_due = Instant::now();
            continue;
        };
        match inbox.recv_timeout(next_due.saturating_duration_since(Instant::now())) {
            // Cadência nova não pode esperar o período antigo (ex.: 5 s de Regras para 1 s).
            Ok(command) => {
                apply_command(command, &mut cadence, &mut state.rules);
                next_due = Instant::now();
            }
            Err(RecvTimeoutError::Timeout) => {
                if let Some(snapshot) = collect(&mut state, cadence) {
                    *lock(latest) = Some(Arc::new(snapshot));
                    if cadence.notifies_ui() {
                        on_snapshot();
                    }
                }
                next_due = Instant::now() + period;
            }
            Err(RecvTimeoutError::Disconnected) => return,
        }
    }
}

fn apply_command(command: Command, cadence: &mut Cadence, rules: &mut Arc<[Rule]>) {
    match command {
        Command::Cadence(next) => *cadence = next,
        Command::Rules(next) => *rules = next,
    }
}

/// Uma amostra completa. CPU e memória sempre; roster e regras só com `Cadence::Processes`.
fn collect(state: &mut State, cadence: Cadence) -> Option<Snapshot> {
    let (mut snapshot, cpu) = take_snapshot(state.prev_cpu.as_ref())?;
    state.prev_cpu = Some(cpu);
    if cadence.collects_processes() {
        snapshot.roster = match state.processes.sample() {
            Ok(procs) => {
                state.tracker.apply(&procs, &state.rules);
                Roster::Ready(procs)
            }
            Err(error) => Roster::Failed(error),
        };
    } else {
        state.processes.forget_sample();
    }
    if cadence.collects_hardware() {
        snapshot.hardware = Some(Arc::new(state.hardware.sample()));
    }
    Some(snapshot)
}

fn lock(latest: &Latest) -> MutexGuard<'_, Option<Arc<Snapshot>>> {
    latest.lock().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paused_collects_nothing_and_foreground_has_a_period() {
        assert_eq!(Cadence::Paused.interval(), None);
        assert_eq!(
            Cadence::Performance.interval(),
            Some(Duration::from_millis(FOREGROUND_MS))
        );
        assert_eq!(
            Cadence::Rules.interval(),
            Some(Duration::from_millis(RULES_MS))
        );
    }

    #[test]
    fn only_processes_cadence_collects_the_roster() {
        assert!(Cadence::Processes.collects_processes());
        assert!(Cadence::Rules.collects_processes());
        assert!(!Cadence::Performance.collects_processes());
        assert!(!Cadence::Paused.collects_processes());
    }

    #[test]
    fn only_performance_collects_hardware_and_rules_stay_silent() {
        assert!(Cadence::Performance.collects_hardware());
        assert!(!Cadence::Processes.collects_hardware());
        assert!(!Cadence::Rules.notifies_ui());
        assert!(Cadence::Processes.notifies_ui());
    }

    #[test]
    fn set_cadence_sends_only_changes() {
        let (tx, rx) = mpsc::channel();
        let handle = SamplerHandle {
            latest: Arc::new(Mutex::new(None)),
            inbox: tx,
            sent: Cell::new(Cadence::Paused),
        };
        handle.set_cadence(Cadence::Paused);
        handle.set_cadence(Cadence::Performance);
        handle.set_cadence(Cadence::Performance);
        handle.set_cadence(Cadence::Paused);
        let sent: Vec<Cadence> = rx
            .try_iter()
            .filter_map(|command| match command {
                Command::Cadence(cadence) => Some(cadence),
                Command::Rules(_) => None,
            })
            .collect();
        assert_eq!(sent, [Cadence::Performance, Cadence::Paused]);
    }

    #[test]
    fn first_sample_is_published_and_notifies_the_callback() {
        // Folga larga: a primeira amostra enumera dispositivos e pode demorar no primeiro acesso a frio.
        let (notify, notified) = mpsc::channel();
        let handle = spawn(move || {
            let _ = notify.send(());
        });
        handle.set_cadence(Cadence::Performance);
        notified
            .recv_timeout(Duration::from_secs(20))
            .expect("callback após o primeiro snapshot");
        let snapshot = handle.latest().expect("snapshot publicado");
        assert!(snapshot.memory.total_bytes > 0);
    }
}
