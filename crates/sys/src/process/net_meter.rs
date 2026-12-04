//! Medidor de rede por processo: uma fonte de bytes sob concessão (lease) e
//! coleta coalescida. Usado pelo serviço e pelo app quando roda elevado.
//!
//! O relógio entra por parâmetro (`now`), então os testes controlam o tempo.
//! Os contadores são deltas drenados a cada coleta, não acumulados: um PID
//! reaproveitado nunca herda o tráfego do processo anterior.

use std::io;
use std::time::{Duration, Instant};

use super::net::{NetTracker, Totals};

/// Intervalo mínimo entre coletas reais; pedidos mais rápidos reusam a última.
pub const MIN_INTERVAL: Duration = Duration::from_millis(250);
/// Idade máxima de um valor antigo servido quando a coleta falha.
pub const TTL: Duration = Duration::from_secs(2);
/// Tempo que o coletor fica ligado após o último pedido de um cliente.
pub const LEASE: Duration = Duration::from_secs(15);
const MICROS_PER_SEC: u128 = 1_000_000;

/// Origem dos bytes por PID. O real é o ETW (`NetTracker`); os testes usam um fake.
pub trait ByteSource {
    /// Bytes desde a chamada anterior (zera os acumulados).
    fn drain(&mut self) -> Totals;
}

impl ByteSource for NetTracker {
    fn drain(&mut self) -> Totals {
        self.take()
    }
}

/// Taxa de um processo, em bytes/s.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PidRate {
    pub pid: u32,
    pub sent_per_sec: u64,
    pub received_per_sec: u64,
}

/// Uma medição: taxas por PID (ordenadas) e idade do valor em ms.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Measure {
    pub rates: Vec<PidRate>,
    pub age_ms: u64,
}

/// Concessão: o coletor só roda enquanto houver pedido recente.
#[derive(Debug, Default)]
pub struct Lease {
    until: Option<Instant>,
}

impl Lease {
    pub fn renew(&mut self, now: Instant) {
        self.until = Some(now + LEASE);
    }

    pub fn is_active(&self, now: Instant) -> bool {
        self.until.is_some_and(|until| now < until)
    }
}

/// Último valor coletado, servido de novo dentro de `MIN_INTERVAL`.
#[derive(Debug)]
pub struct Coalesced<T> {
    last: Option<(Instant, T)>,
}

impl<T> Default for Coalesced<T> {
    fn default() -> Self {
        Self { last: None }
    }
}

impl<T: Clone> Coalesced<T> {
    /// Devolve o valor e a idade dele em ms. Se a coleta falha, serve o último
    /// valor enquanto ele tiver até `TTL`; depois, devolve o erro.
    pub fn get<E>(&mut self, now: Instant, collect: impl FnOnce() -> Result<T, E>) -> Result<(T, u64), E> {
        if let Some((at, value)) = &self.last {
            let age = now.saturating_duration_since(*at);
            if age < MIN_INTERVAL {
                return Ok((value.clone(), millis(age)));
            }
        }
        match collect() {
            Ok(value) => {
                self.last = Some((now, value.clone()));
                Ok((value, 0))
            }
            Err(error) => match &self.last {
                Some((at, value)) if now.saturating_duration_since(*at) <= TTL => {
                    Ok((value.clone(), millis(now.saturating_duration_since(*at))))
                }
                _ => Err(error),
            },
        }
    }
}

fn millis(age: Duration) -> u64 {
    u64::try_from(age.as_millis()).unwrap_or(u64::MAX)
}

/// Medidor com concessão. A fonte é aberta sob demanda e fechada quando a
/// concessão vence (`tick`), então nada roda sem cliente.
pub struct NetworkMeter<S, F> {
    lease: Lease,
    cache: Coalesced<Vec<PidRate>>,
    source: Option<S>,
    open: F,
    last_drain: Option<Instant>,
}

impl<S: ByteSource, F: FnMut() -> io::Result<S>> NetworkMeter<S, F> {
    pub fn new(open: F) -> Self {
        Self { lease: Lease::default(), cache: Coalesced::default(), source: None, open, last_drain: None }
    }

    /// Renova a concessão e devolve as taxas (coalescidas).
    pub fn snapshot(&mut self, now: Instant) -> io::Result<Measure> {
        self.tick(now);
        self.lease.renew(now);
        let (rates, age_ms) = self.cache.get(now, || collect(&mut self.source, &mut self.open, &mut self.last_drain, now))?;
        Ok(Measure { rates, age_ms })
    }

    /// Fecha a fonte se a concessão venceu. Deve ser chamado periodicamente
    /// quando ninguém pede, para o ETW não rodar à toa.
    pub fn tick(&mut self, now: Instant) {
        if !self.lease.is_active(now) {
            self.source = None;
            self.last_drain = None;
        }
    }
}

/// Abre a fonte se preciso, drena os bytes e converte em taxas. Na primeira
/// leitura após abrir não há intervalo, então as taxas são zero.
fn collect<S: ByteSource>(
    source: &mut Option<S>,
    open: &mut impl FnMut() -> io::Result<S>,
    last_drain: &mut Option<Instant>,
    now: Instant,
) -> io::Result<Vec<PidRate>> {
    if source.is_none() {
        *source = Some(open()?);
    }
    let totals = source.as_mut().map(ByteSource::drain).unwrap_or_default();
    let elapsed = last_drain.replace(now).map(|last| now.saturating_duration_since(last));
    Ok(rates(&totals, elapsed))
}

/// Taxas em bytes/s por PID, ordenadas por PID. Sem intervalo, tudo zero.
pub fn rates(totals: &Totals, elapsed: Option<Duration>) -> Vec<PidRate> {
    let mut out: Vec<PidRate> = totals
        .iter()
        .map(|(&pid, &(sent, received))| PidRate {
            pid,
            sent_per_sec: per_sec(sent, elapsed),
            received_per_sec: per_sec(received, elapsed),
        })
        .collect();
    out.sort_by_key(|rate| rate.pid);
    out
}

fn per_sec(bytes: u64, elapsed: Option<Duration>) -> u64 {
    let Some(elapsed) = elapsed else {
        return 0;
    };
    let micros = elapsed.as_micros().max(1);
    u64::try_from(u128::from(bytes) * MICROS_PER_SEC / micros).unwrap_or(u64::MAX)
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

    type Opens = Rc<RefCell<u32>>;

    fn meter(reads: Rc<RefCell<VecDeque<Totals>>>, opens: Opens) -> NetworkMeter<Fake, impl FnMut() -> io::Result<Fake>> {
        NetworkMeter::new(move || {
            *opens.borrow_mut() += 1;
            Ok(Fake(reads.clone()))
        })
    }

    fn reads(items: Vec<Totals>) -> Rc<RefCell<VecDeque<Totals>>> {
        Rc::new(RefCell::new(items.into()))
    }

    fn rate(pid: u32, sent: u64, received: u64) -> PidRate {
        PidRate { pid, sent_per_sec: sent, received_per_sec: received }
    }

    #[test]
    fn first_read_after_open_is_baseline_and_later_reads_are_rates() {
        let start = Instant::now();
        let queue = reads(vec![HashMap::from([(42, (100, 0))]), HashMap::from([(42, (1000, 2000))])]);
        let mut m = meter(queue, Opens::default());
        let first = m.snapshot(start).unwrap();
        assert_eq!(first.rates, vec![rate(42, 0, 0)]);
        let second = m.snapshot(start + Duration::from_secs(2)).unwrap();
        assert_eq!(second.rates, vec![rate(42, 500, 1000)]);
    }

    #[test]
    fn requests_within_min_interval_share_one_collection() {
        let start = Instant::now();
        let queue = reads(vec![HashMap::new(), HashMap::new()]);
        let mut m = meter(queue.clone(), Opens::default());
        m.snapshot(start).unwrap();
        let before = queue.borrow().len();
        let reused = m.snapshot(start + Duration::from_millis(100)).unwrap();
        assert_eq!(queue.borrow().len(), before, "segundo pedido não drenou");
        assert_eq!(reused.age_ms, 100);
    }

    #[test]
    fn lease_expiry_stops_the_collector_and_next_request_reopens_it() {
        let start = Instant::now();
        let opens = Opens::default();
        let mut m = meter(reads(vec![HashMap::new(), HashMap::new()]), opens.clone());
        m.snapshot(start).unwrap();
        m.tick(start + Duration::from_secs(14));
        assert!(m.source.is_some(), "ainda dentro da concessão");
        m.tick(start + Duration::from_secs(16));
        assert!(m.source.is_none(), "concessão venceu sem cliente");
        m.snapshot(start + Duration::from_secs(20)).unwrap();
        assert_eq!(*opens.borrow(), 2);
    }

    #[test]
    fn lease_is_active_until_fifteen_seconds_after_the_last_request() {
        let start = Instant::now();
        let mut lease = Lease::default();
        assert!(!lease.is_active(start));
        lease.renew(start);
        assert!(lease.is_active(start + LEASE - Duration::from_millis(1)));
        assert!(!lease.is_active(start + LEASE));
    }

    #[test]
    fn failed_collection_serves_value_within_ttl_then_errors() {
        let start = Instant::now();
        let mut cache = Coalesced::default();
        assert_eq!(cache.get(start, || Ok::<u32, &str>(5)), Ok((5, 0)));
        let fresh_enough = start + TTL;
        assert_eq!(cache.get(fresh_enough, || Err("falhou")), Ok((5, 2000)));
        let too_old = start + TTL + Duration::from_millis(1);
        assert_eq!(cache.get(too_old, || Err("falhou")), Err("falhou"));
    }

    #[test]
    fn rates_are_zero_without_elapsed_time_and_sorted_by_pid() {
        let totals = HashMap::from([(9, (10, 20)), (3, (1, 2))]);
        let out = rates(&totals, Some(Duration::from_secs(1)));
        assert_eq!(out, vec![rate(3, 1, 2), rate(9, 10, 20)]);
        assert!(rates(&totals, None).iter().all(|r| r.sent_per_sec == 0 && r.received_per_sec == 0));
    }

    #[test]
    fn open_failure_is_returned_and_nothing_is_cached() {
        let mut m = NetworkMeter::new(|| Err::<Fake, _>(io::Error::from(io::ErrorKind::PermissionDenied)));
        let err = m.snapshot(Instant::now()).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::PermissionDenied);
    }
}
