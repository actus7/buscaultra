//! Rede por processo para o serviço: um único medidor ETW compartilhado pelos
//! clientes. Uma thread de fundo fecha a sessão quando a concessão vence.

use std::io;
use std::sync::{Mutex, MutexGuard, OnceLock, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use buscaultra_core::privileged::{ActionError, ActionErrorKind, NetworkSnapshot, ProcessNetwork};
use buscaultra_sys::process::net::{stop_session, NetTracker};
use buscaultra_sys::process::net_meter::{Measure, NetworkMeter};

const SESSION: &str = "BuscaUltra Network";
/// Intervalo em que a thread de fundo confere a concessão.
const REAP_EVERY: Duration = Duration::from_secs(1);

type Live = NetworkMeter<NetTracker, fn() -> io::Result<NetTracker>>;

static METER: OnceLock<Mutex<Live>> = OnceLock::new();

fn open() -> io::Result<NetTracker> {
    NetTracker::start(SESSION)
}

fn lock() -> MutexGuard<'static, Live> {
    METER
        .get_or_init(|| {
            spawn_reaper();
            Mutex::new(NetworkMeter::new(open as fn() -> io::Result<NetTracker>))
        })
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
}

fn spawn_reaper() {
    thread::Builder::new()
        .name("rede-concessao".into())
        .spawn(|| loop {
            thread::sleep(REAP_EVERY);
            lock().tick(Instant::now());
        })
        .expect("thread da concessão de rede");
}

/// Rede por processo (bytes/s), coalescida. Renova a concessão do pedido.
pub fn snapshot() -> Result<NetworkSnapshot, ActionError> {
    let measure = lock().snapshot(Instant::now()).map_err(open_error)?;
    Ok(to_wire(measure))
}

/// Encerra a sessão ETW ao parar o serviço. O medidor é `static`, então o `Drop` não roda.
pub fn shutdown() {
    stop_session(SESSION);
}

fn to_wire(measure: Measure) -> NetworkSnapshot {
    NetworkSnapshot {
        processes: measure
            .rates
            .into_iter()
            .map(|r| ProcessNetwork { pid: r.pid, sent_per_sec: r.sent_per_sec, received_per_sec: r.received_per_sec })
            .collect(),
        age_ms: measure.age_ms,
    }
}

fn open_error(error: io::Error) -> ActionError {
    let kind = if error.kind() == io::ErrorKind::PermissionDenied {
        ActionErrorKind::AccessDenied
    } else {
        ActionErrorKind::Failed
    };
    ActionError::new(kind, format!("Não foi possível medir a rede: {error}"))
}

#[cfg(test)]
mod tests {
    use buscaultra_sys::process::net_meter::PidRate;

    use super::*;

    #[test]
    fn denied_open_is_access_denied_and_other_failures_are_failed() {
        let denied = open_error(io::Error::from(io::ErrorKind::PermissionDenied));
        assert_eq!(denied.kind, ActionErrorKind::AccessDenied);
        let other = open_error(io::Error::other("sem ETW"));
        assert_eq!(other.kind, ActionErrorKind::Failed);
    }

    #[test]
    fn wire_snapshot_keeps_pid_order_rates_and_age() {
        let measure = Measure {
            rates: vec![PidRate { pid: 3, sent_per_sec: 1, received_per_sec: 2 }],
            age_ms: 120,
        };
        let wire = to_wire(measure);
        assert_eq!(wire.age_ms, 120);
        assert_eq!(wire.processes, vec![ProcessNetwork { pid: 3, sent_per_sec: 1, received_per_sec: 2 }]);
    }
}
