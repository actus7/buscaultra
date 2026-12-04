//! Thread de amostragem: publica o último `Snapshot` e avisa a interface por callback.

use std::cell::Cell;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use crate::snapshot::{take_snapshot, CpuSample, Snapshot};

const FOREGROUND_MS: u64 = 1000;

/// Só a aba Desempenho consome amostras; por isso não há cadência de fundo.
/// A thread começa pausada até a interface pedir `Foreground`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cadence {
    Foreground,
    Paused,
}

impl Cadence {
    /// Intervalo entre amostras; `None` quando não coleta.
    pub fn interval(self) -> Option<Duration> {
        match self {
            Self::Foreground => Some(Duration::from_millis(FOREGROUND_MS)),
            Self::Paused => None,
        }
    }
}

type Latest = Arc<Mutex<Option<Arc<Snapshot>>>>;

pub struct SamplerHandle {
    latest: Latest,
    cadence: Sender<Cadence>,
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
        let _ = self.cadence.send(cadence);
    }
}

/// Inicia a thread de amostragem. `on_snapshot` roda depois de cada snapshot publicado.
pub fn spawn(on_snapshot: impl Fn() + Send + 'static) -> SamplerHandle {
    let latest: Latest = Arc::new(Mutex::new(None));
    let (cadence, inbox) = mpsc::channel();
    let shared = Arc::clone(&latest);
    thread::spawn(move || run(&inbox, &shared, &on_snapshot));
    SamplerHandle { latest, cadence, sent: Cell::new(Cadence::Paused) }
}

fn run(inbox: &Receiver<Cadence>, latest: &Latest, on_snapshot: &impl Fn()) {
    let mut cadence = Cadence::Paused;
    let mut prev: Option<CpuSample> = None;
    let mut next_due = Instant::now();
    loop {
        let Some(period) = cadence.interval() else {
            let Ok(next) = inbox.recv() else { return };
            cadence = next;
            next_due = Instant::now();
            continue;
        };
        match inbox.recv_timeout(next_due.saturating_duration_since(Instant::now())) {
            Ok(next) => cadence = next,
            Err(RecvTimeoutError::Timeout) => {
                if let Some((snapshot, cpu)) = take_snapshot(prev.as_ref()) {
                    prev = Some(cpu);
                    *lock(latest) = Some(Arc::new(snapshot));
                    on_snapshot();
                }
                next_due = Instant::now() + period;
            }
            Err(RecvTimeoutError::Disconnected) => return,
        }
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
        assert_eq!(Cadence::Foreground.interval(), Some(Duration::from_millis(FOREGROUND_MS)));
    }

    #[test]
    fn set_cadence_sends_only_changes() {
        let (tx, rx) = mpsc::channel();
        let handle = SamplerHandle { latest: Arc::new(Mutex::new(None)), cadence: tx, sent: Cell::new(Cadence::Paused) };
        handle.set_cadence(Cadence::Paused);
        handle.set_cadence(Cadence::Foreground);
        handle.set_cadence(Cadence::Foreground);
        handle.set_cadence(Cadence::Paused);
        assert_eq!(rx.try_iter().collect::<Vec<_>>(), [Cadence::Foreground, Cadence::Paused]);
    }

    #[test]
    fn first_sample_is_published_and_notifies_the_callback() {
        let (notify, notified) = mpsc::channel();
        let handle = spawn(move || {
            let _ = notify.send(());
        });
        handle.set_cadence(Cadence::Foreground);
        notified
            .recv_timeout(Duration::from_secs(5))
            .expect("callback após o primeiro snapshot");
        let snapshot = handle.latest().expect("snapshot publicado");
        assert!(snapshot.memory.total_bytes > 0);
    }
}
