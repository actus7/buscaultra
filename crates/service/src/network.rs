//! Rede por processo sob demanda: o ETW só roda enquanto um cliente pediu nos
//! últimos `LEASE`, e pedidos próximos reusam a mesma coleta (`Coalesced`).

use std::io;
use std::time::{Duration, Instant};

use buscaultra_core::privileged::{ActionError, ActionErrorKind, NetworkSnapshot, ProcessNetwork};
use buscaultra_sys::process::net::{NetTracker, Totals};

use crate::poller::{Coalesced, Lease};

const SESSION: &str = "BuscaUltra Network";
const MICROS_PER_SEC: u128 = 1_000_000;

/// Origem dos bytes por PID. O real é o ETW (`NetTracker`); os testes usam um fake.
pub(crate) trait ByteSource {
    /// Bytes desde a chamada anterior (zera os acumulados).
    fn drain(&mut self) -> Totals;
}

impl ByteSource for NetTracker {
    fn drain(&mut self) -> Totals {
        self.take()
    }
}

// ponytail: ligado pelo despacho de ops.rs (SERVICO-SEGURANCA); até lá não há chamador.
#[allow(dead_code)]
pub(crate) struct NetworkService<S, F> {
    lease: Lease,
    cache: Coalesced<Vec<ProcessNetwork>>,
    source: Option<S>,
    open: F,
    last_drain: Option<Instant>,
}

#[allow(dead_code)]
impl<S: ByteSource, F: FnMut() -> io::Result<S>> NetworkService<S, F> {
    pub fn new(open: F) -> Self {
        Self {
            lease: Lease::default(),
            cache: Coalesced::default(),
            source: None,
            open,
            last_drain: None,
        }
    }

    /// Renova a concessão e devolve a rede por processo (taxas em bytes/s).
    pub fn snapshot(&mut self, now: Instant) -> Result<NetworkSnapshot, ActionError> {
        self.tick(now);
        self.lease.renew(now);
        let (processes, age_ms) = self.cache.get(now, || {
            collect(&mut self.source, &mut self.open, &mut self.last_drain, now)
        })?;
        Ok(NetworkSnapshot { processes, age_ms })
    }

    /// Para o coletor se a concessão venceu sem novos pedidos. Deve ser chamado
    /// periodicamente pelo laço do serviço, para o ETW não rodar à toa.
    pub fn tick(&mut self, now: Instant) {
        if !self.lease.is_active(now) {
            self.source = None;
            self.last_drain = None;
        }
    }
}

/// Abre o coletor se preciso, drena os bytes e converte em taxas. Na primeira
/// leitura após abrir não há intervalo, então as taxas são zero.
fn collect<S: ByteSource>(
    source: &mut Option<S>,
    open: &mut impl FnMut() -> io::Result<S>,
    last_drain: &mut Option<Instant>,
    now: Instant,
) -> Result<Vec<ProcessNetwork>, ActionError> {
    if source.is_none() {
        *source = Some(open().map_err(open_error)?);
    }
    let totals = source.as_mut().map(ByteSource::drain).unwrap_or_default();
    let elapsed = last_drain.replace(now).map(|last| now.saturating_duration_since(last));
    Ok(rates(&totals, elapsed))
}

/// Taxas em bytes/s por PID, ordenadas por PID. Sem intervalo, tudo zero.
fn rates(totals: &Totals, elapsed: Option<Duration>) -> Vec<ProcessNetwork> {
    let mut processes: Vec<ProcessNetwork> = totals
        .iter()
        .map(|(&pid, &(sent, received))| ProcessNetwork {
            pid,
            sent_per_sec: per_sec(sent, elapsed),
            received_per_sec: per_sec(received, elapsed),
        })
        .collect();
    processes.sort_by_key(|process| process.pid);
    processes
}

fn per_sec(bytes: u64, elapsed: Option<Duration>) -> u64 {
    let Some(elapsed) = elapsed else {
        return 0;
    };
    let micros = elapsed.as_micros().max(1);
    u64::try_from(u128::from(bytes) * MICROS_PER_SEC / micros).unwrap_or(u64::MAX)
}

fn open_error(error: io::Error) -> ActionError {
    let kind = if error.kind() == io::ErrorKind::PermissionDenied {
        ActionErrorKind::AccessDenied
    } else {
        ActionErrorKind::Failed
    };
    ActionError::new(kind, format!("Não foi possível medir a rede: {error}"))
}

/// Coletor real: sessão ETW com o nome do BuscaUltra.
#[allow(dead_code)]
pub(crate) fn live() -> NetworkService<NetTracker, fn() -> io::Result<NetTracker>> {
    let open: fn() -> io::Result<NetTracker> = || NetTracker::start(SESSION);
    NetworkService::new(open)
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::collections::{HashMap, VecDeque};
    use std::rc::Rc;

    use super::*;

    /// Fila de leituras pré-prontas; cada `drain` consome uma.
    struct Fake(Rc<RefCell<VecDeque<Totals>>>);

    impl ByteSource for Fake {
        fn drain(&mut self) -> Totals {
            self.0.borrow_mut().pop_front().unwrap_or_default()
        }
    }

    fn service(
        reads: Rc<RefCell<VecDeque<Totals>>>,
        opens: Rc<RefCell<u32>>,
    ) -> NetworkService<Fake, impl FnMut() -> io::Result<Fake>> {
        NetworkService::new(move || {
            *opens.borrow_mut() += 1;
            Ok(Fake(reads.clone()))
        })
    }

    fn reads(items: Vec<Totals>) -> Rc<RefCell<VecDeque<Totals>>> {
        Rc::new(RefCell::new(items.into()))
    }

    #[test]
    fn first_read_after_open_is_baseline_and_later_reads_are_rates() {
        let start = Instant::now();
        let queue = reads(vec![
            HashMap::from([(42, (100, 0))]),
            HashMap::from([(42, (1000, 2000))]),
        ]);
        let mut svc = service(queue, Rc::new(RefCell::new(0)));
        let first = svc.snapshot(start).unwrap();
        assert_eq!(first.processes, vec![ProcessNetwork { pid: 42, sent_per_sec: 0, received_per_sec: 0 }]);
        let second = svc.snapshot(start + Duration::from_secs(2)).unwrap();
        assert_eq!(
            second.processes,
            vec![ProcessNetwork { pid: 42, sent_per_sec: 500, received_per_sec: 1000 }]
        );
    }

    #[test]
    fn requests_within_min_interval_share_one_collection() {
        let start = Instant::now();
        let queue = reads(vec![HashMap::new(), HashMap::new()]);
        let mut svc = service(queue.clone(), Rc::new(RefCell::new(0)));
        svc.snapshot(start).unwrap();
        let before = queue.borrow().len();
        svc.snapshot(start + Duration::from_millis(100)).unwrap();
        assert_eq!(queue.borrow().len(), before, "segundo pedido não drenou");
    }

    #[test]
    fn lease_expiry_stops_the_collector_and_next_request_reopens_it() {
        let start = Instant::now();
        let opens = Rc::new(RefCell::new(0));
        let mut svc = service(reads(vec![HashMap::new(), HashMap::new()]), opens.clone());
        svc.snapshot(start).unwrap();
        svc.tick(start + Duration::from_secs(14));
        assert!(svc.source.is_some(), "ainda dentro da concessão");
        svc.tick(start + Duration::from_secs(16));
        assert!(svc.source.is_none(), "concessão venceu sem cliente");
        svc.snapshot(start + Duration::from_secs(20)).unwrap();
        assert_eq!(*opens.borrow(), 2);
    }

    #[test]
    fn denied_open_is_access_denied_and_other_failures_are_failed() {
        let denied = open_error(io::Error::from(io::ErrorKind::PermissionDenied));
        assert_eq!(denied.kind, ActionErrorKind::AccessDenied);
        let other = open_error(io::Error::other("sem ETW"));
        assert_eq!(other.kind, ActionErrorKind::Failed);
    }

    #[test]
    fn rates_are_zero_without_elapsed_time_and_sorted_by_pid() {
        let totals = HashMap::from([(9, (10, 20)), (3, (1, 2))]);
        let out = rates(&totals, Some(Duration::from_secs(1)));
        assert_eq!(out[0].pid, 3);
        assert_eq!(out[1], ProcessNetwork { pid: 9, sent_per_sec: 10, received_per_sec: 20 });
        assert!(rates(&totals, None).iter().all(|p| p.sent_per_sec == 0 && p.received_per_sec == 0));
    }
}
