//! Thread de amostragem: publica o último `Snapshot` e avisa a interface por callback.
//! Também alimenta o gravador do histórico a cada `HISTORY_INTERVAL`, com o app aberto em qualquer estado.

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
/// Intervalo entre amostras gravadas no histórico (independe da cadência da interface).
pub const HISTORY_INTERVAL: Duration = Duration::from_secs(5);

/// O que a thread coleta. A thread começa pausada até a interface pedir outra coisa.
/// `Performance` = CPU, memória e hardware (aba Desempenho); `roster` traz as regras de processo.
/// `Processes` = CPU, memória e roster (aba Processos); `hardware` traz GPU e rede para os monitores.
/// `Monitors` = CPU e memória a cada segundo (hardware só com `hardware`), sem avisar a interface
/// (os monitores se repintam sozinhos); `roster` traz as regras de processo, no ritmo lento de `RULES_MS`.
/// `Rules` = só o roster, lento, para as regras (sem aba visível; não avisa a interface).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cadence {
    Performance { roster: bool },
    Processes { hardware: bool },
    Monitors { roster: bool, hardware: bool },
    Rules,
    Paused,
}

impl Cadence {
    /// Intervalo entre amostras; `None` quando não coleta.
    pub fn interval(self) -> Option<Duration> {
        match self {
            Self::Performance { .. } | Self::Processes { .. } => Some(Duration::from_millis(FOREGROUND_MS)),
            // Com regras, o roster é lento: a cadência inteira segue o ritmo de regras.
            Self::Monitors { roster: true, .. } | Self::Rules => Some(Duration::from_millis(RULES_MS)),
            Self::Monitors { roster: false, .. } => Some(Duration::from_millis(FOREGROUND_MS)),
            Self::Paused => None,
        }
    }

    /// Inclui o roster de processos?
    pub fn collects_processes(self) -> bool {
        match self {
            Self::Processes { .. } | Self::Rules => true,
            Self::Performance { roster } | Self::Monitors { roster, .. } => roster,
            Self::Paused => false,
        }
    }

    /// Inclui o hardware (CPU detalhada, discos, rede, GPU, bateria)?
    pub fn collects_hardware(self) -> bool {
        match self {
            Self::Performance { .. } => true,
            Self::Monitors { hardware, .. } | Self::Processes { hardware } => hardware,
            Self::Rules | Self::Paused => false,
        }
    }

    /// Avisa a interface a cada amostra? Não nas cadências de regras e monitores, para não redesenhar em segundo plano.
    pub fn notifies_ui(self) -> bool {
        !matches!(self, Self::Rules | Self::Monitors { .. })
    }
}

/// Gravador do histórico. Recebe a amostra completa (CPU, memória, roster e hardware) a cada
/// `HISTORY_INTERVAL`, na própria thread de amostragem: precisa ser rápido (meta: < 3 ms por amostra).
pub trait Recorder: Send {
    fn record(&mut self, snapshot: &Snapshot);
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
    spawn_with_recorder(on_snapshot, None)
}

/// Como `spawn`, com gravador do histórico. Com `Some`, `Recorder::record` roda a cada `HISTORY_INTERVAL`
/// enquanto a thread viver, em qualquer cadência, sem avisar a interface.
pub fn spawn_with_recorder(on_snapshot: impl Fn() + Send + 'static, recorder: Option<Box<dyn Recorder>>) -> SamplerHandle {
    let latest: Latest = Arc::new(Mutex::new(None));
    let (inbox_tx, inbox) = mpsc::channel();
    let shared = Arc::clone(&latest);
    thread::spawn(move || run(&inbox, &shared, &on_snapshot, recorder));
    SamplerHandle {
        latest,
        inbox: inbox_tx,
        sent: Cell::new(Cadence::Paused),
    }
}

/// Estado que a thread guarda entre amostras.
#[derive(Default)]
struct State {
    /// Base de CPU da interface (delta entre duas amostras da cadência atual).
    prev_cpu: Option<CpuSample>,
    /// Base de CPU do histórico: a média de CPU de cada amostra gravada cobre os 5 s inteiros.
    prev_history_cpu: Option<CpuSample>,
    processes: ProcessCollector,
    hardware: HardwareCollector,
    /// Coletores próprios do histórico: CPU por processo, disco e rede não usam a base da interface.
    history_processes: ProcessCollector,
    history_hardware: HardwareCollector,
    rules: Arc<[Rule]>,
    tracker: RuleTracker,
}

fn run(inbox: &Receiver<Command>, latest: &Latest, on_snapshot: &impl Fn(), mut recorder: Option<Box<dyn Recorder>>) {
    let mut cadence = Cadence::Paused;
    let mut state = State::default();
    let mut next_due = Instant::now();
    let mut next_record = recorder.as_ref().map(|_| Instant::now() + HISTORY_INTERVAL);
    loop {
        let deadline = match (cadence.interval().map(|_| next_due), next_record) {
            (Some(ui), Some(record)) => Some(ui.min(record)),
            (ui, record) => ui.or(record),
        };
        let received = match deadline {
            None => inbox.recv().map_err(|_| RecvTimeoutError::Disconnected),
            Some(at) => inbox.recv_timeout(at.saturating_duration_since(Instant::now())),
        };
        match received {
            // Cadência nova não pode esperar o período antigo (ex.: 5 s de Regras para 1 s).
            Ok(command) => {
                apply_command(command, &mut cadence, &mut state.rules);
                next_due = Instant::now();
            }
            Err(RecvTimeoutError::Timeout) => {
                let now = Instant::now();
                if let (Some(at), Some(gravador)) = (next_record, recorder.as_mut()) {
                    if now >= at {
                        record_history(&mut state, gravador.as_mut());
                        next_record = Some(now + HISTORY_INTERVAL);
                    }
                }
                if let Some(period) = cadence.interval().filter(|_| now >= next_due) {
                    if let Some(snapshot) = collect(&mut state, cadence) {
                        *lock(latest) = Some(Arc::new(snapshot));
                        if cadence.notifies_ui() {
                            on_snapshot();
                        }
                    }
                    next_due = Instant::now() + period;
                }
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

/// Uma amostra para a interface. CPU e memória sempre; roster e regras só com `Cadence::Processes`.
fn collect(state: &mut State, cadence: Cadence) -> Option<Snapshot> {
    let mut snapshot = base_snapshot(&mut state.prev_cpu)?;
    if cadence.collects_processes() {
        snapshot.roster = sample_roster(state);
    } else {
        state.processes.forget_sample();
    }
    if cadence.collects_hardware() {
        snapshot.hardware = Some(Arc::new(state.hardware.sample()));
    }
    Some(snapshot)
}

/// Uma amostra para o gravador: roster e hardware sempre, medidos desde a gravação anterior, com bases próprias.
/// A primeira leitura só prepara as bases; não grava nada (evita um quadro de CPU zerada).
fn record_history(state: &mut State, recorder: &mut dyn Recorder) {
    let had_base = state.prev_history_cpu.is_some();
    let Some(mut snapshot) = base_snapshot(&mut state.prev_history_cpu) else {
        return;
    };
    snapshot.roster = sample_history_roster(state);
    snapshot.hardware = Some(Arc::new(state.history_hardware.sample()));
    if had_base {
        recorder.record(&snapshot);
    }
}

/// Snapshot de CPU e memória; `prev` guarda a leitura de CPU para o próximo delta.
fn base_snapshot(prev: &mut Option<CpuSample>) -> Option<Snapshot> {
    let (snapshot, cpu) = take_snapshot(prev.as_ref())?;
    *prev = Some(cpu);
    Some(snapshot)
}

/// Roster de processos, com as regras aplicadas aos processos novos.
fn sample_roster(state: &mut State) -> Roster {
    match state.processes.sample() {
        Ok(procs) => {
            state.tracker.apply(&procs, &state.rules);
            Roster::Ready(procs)
        }
        Err(error) => Roster::Failed(error),
    }
}

/// Roster para o histórico: sem regras, que a interface e as cadências de regras aplicam.
fn sample_history_roster(state: &mut State) -> Roster {
    match state.history_processes.sample() {
        Ok(procs) => Roster::Ready(procs),
        Err(error) => Roster::Failed(error),
    }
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
            Cadence::Performance { roster: false }.interval(),
            Some(Duration::from_millis(FOREGROUND_MS))
        );
        assert_eq!(
            Cadence::Rules.interval(),
            Some(Duration::from_millis(RULES_MS))
        );
    }

    #[test]
    fn only_processes_cadence_collects_the_roster() {
        assert!(Cadence::Processes { hardware: false }.collects_processes());
        assert!(Cadence::Rules.collects_processes());
        assert!(!Cadence::Performance { roster: false }.collects_processes());
        assert!(!Cadence::Paused.collects_processes());
    }

    #[test]
    fn only_performance_collects_hardware_and_rules_stay_silent() {
        assert!(Cadence::Performance { roster: false }.collects_hardware());
        assert!(!Cadence::Processes { hardware: false }.collects_hardware());
        assert!(Cadence::Processes { hardware: true }.collects_hardware());
        assert!(!Cadence::Rules.notifies_ui());
        assert!(Cadence::Processes { hardware: false }.notifies_ui());
    }

    #[test]
    fn monitors_poll_cpu_each_second_without_waking_the_ui() {
        assert!(!Cadence::Monitors { roster: false, hardware: false }.collects_processes());
        assert!(!Cadence::Monitors { roster: true, hardware: false }.notifies_ui());
        assert_eq!(
            Cadence::Monitors { roster: false, hardware: false }.interval(),
            Some(Duration::from_millis(FOREGROUND_MS))
        );
    }

    #[test]
    fn monitors_collect_hardware_only_when_asked() {
        assert!(Cadence::Monitors { roster: false, hardware: true }.collects_hardware());
        assert!(!Cadence::Monitors { roster: false, hardware: false }.collects_hardware());
        assert!(Cadence::Monitors { roster: true, hardware: false }.collects_processes());
    }

    #[test]
    fn monitors_with_rules_poll_at_the_rules_pace() {
        assert_eq!(
            Cadence::Monitors { roster: true, hardware: false }.interval(),
            Some(Duration::from_millis(RULES_MS))
        );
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
        handle.set_cadence(Cadence::Performance { roster: false });
        handle.set_cadence(Cadence::Performance { roster: false });
        handle.set_cadence(Cadence::Paused);
        let sent: Vec<Cadence> = rx
            .try_iter()
            .filter_map(|command| match command {
                Command::Cadence(cadence) => Some(cadence),
                Command::Rules(_) => None,
            })
            .collect();
        assert_eq!(sent, [Cadence::Performance { roster: false }, Cadence::Paused]);
    }

    #[test]
    fn first_sample_is_published_and_notifies_the_callback() {
        // Folga larga: a primeira amostra enumera dispositivos e pode demorar no primeiro acesso a frio.
        let (notify, notified) = mpsc::channel();
        let handle = spawn(move || {
            let _ = notify.send(());
        });
        handle.set_cadence(Cadence::Performance { roster: false });
        notified
            .recv_timeout(Duration::from_secs(20))
            .expect("callback após o primeiro snapshot");
        let snapshot = handle.latest().expect("snapshot publicado");
        assert!(snapshot.memory.total_bytes > 0);
    }

    struct Discard;

    impl Recorder for Discard {
        fn record(&mut self, _snapshot: &Snapshot) {}
    }

    /// CPU de usuário + kernel do processo, em tempo de CPU.
    fn process_cpu() -> Duration {
        use windows::Win32::Foundation::FILETIME;
        use windows::Win32::System::Threading::{GetCurrentProcess, GetProcessTimes};
        let (mut created, mut exited, mut kernel, mut user) = (FILETIME::default(), FILETIME::default(), FILETIME::default(), FILETIME::default());
        // SAFETY: pseudo-handle do próprio processo; ponteiros para variáveis locais.
        unsafe { GetProcessTimes(GetCurrentProcess(), &mut created, &mut exited, &mut kernel, &mut user) }.expect("GetProcessTimes");
        let ticks = |t: FILETIME| (u64::from(t.dwHighDateTime) << 32) | u64::from(t.dwLowDateTime);
        Duration::from_nanos((ticks(kernel) + ticks(user)) * 100)
    }

    /// Mede o custo real de cada cadência: CPU do processo dividida pelo tempo de parede (inclui as esperas).
    /// Rodar: cargo test -p buscaultra-sys sampler_cost_per_cadence -- --ignored --nocapture
    #[test]
    #[ignore = "mede a coleta real; rodar manualmente"]
    fn sampler_cost_per_cadence() {
        const CALLS: u32 = 10;
        let cadences = [
            ("Performance", Cadence::Performance { roster: false }),
            ("Performance+roster", Cadence::Performance { roster: true }),
            ("Processes", Cadence::Processes { hardware: false }),
            ("Processes+hardware", Cadence::Processes { hardware: true }),
            ("Monitors", Cadence::Monitors { roster: false, hardware: false }),
            ("Monitors+hardware", Cadence::Monitors { roster: false, hardware: true }),
            ("Rules", Cadence::Rules),
        ];
        for (name, cadence) in cadences {
            let mut state = State::default();
            let _ = collect(&mut state, cadence);
            let period = cadence.interval().expect("cadência com coleta");
            let (cpu0, wall0) = (process_cpu(), Instant::now());
            let mut worst = Duration::ZERO;
            for _ in 0..CALLS {
                let t = Instant::now();
                let _ = collect(&mut state, cadence);
                worst = worst.max(t.elapsed());
                thread::sleep(period);
            }
            let (cpu, wall) = (process_cpu() - cpu0, wall0.elapsed());
            println!(
                "{name}: {:.2}% CPU de processo, {:?} de CPU por amostra, pior amostra {worst:?}",
                cpu.as_secs_f64() * 100.0 / wall.as_secs_f64(),
                cpu / CALLS,
            );
        }
        let mut state = State::default();
        record_history(&mut state, &mut Discard);
        let (cpu0, wall0) = (process_cpu(), Instant::now());
        for _ in 0..CALLS {
            record_history(&mut state, &mut Discard);
            thread::sleep(HISTORY_INTERVAL);
        }
        let (cpu, wall) = (process_cpu() - cpu0, wall0.elapsed());
        println!(
            "Historico (coleta sem gravar): {:.2}% CPU de processo, {:?} por amostra",
            cpu.as_secs_f64() * 100.0 / wall.as_secs_f64(),
            cpu / CALLS,
        );
    }
}
