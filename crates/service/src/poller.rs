//! Cache e concessão dos coletores sob demanda do serviço (rede, disco).
//!
//! O relógio é passado por quem chama (`now`), para os testes controlarem o tempo.

use std::time::{Duration, Instant};

/// Intervalo mínimo entre coletas reais; pedidos mais rápidos reusam a última.
pub const MIN_INTERVAL: Duration = Duration::from_millis(250);
/// Idade máxima de um valor antigo servido quando a coleta falha.
pub const TTL: Duration = Duration::from_secs(2);
/// Tempo que o coletor fica ligado após o último pedido de um cliente.
pub const LEASE: Duration = Duration::from_secs(15);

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
    pub fn get<E>(
        &mut self,
        now: Instant,
        collect: impl FnOnce() -> Result<T, E>,
    ) -> Result<(T, u64), E> {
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

#[cfg(test)]
mod tests {
    use super::*;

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
    fn requests_within_min_interval_reuse_the_last_collection() {
        let start = Instant::now();
        let mut cache = Coalesced::default();
        let mut calls = 0;
        let mut collect = |v: u32| {
            calls += 1;
            Ok::<u32, ()>(v)
        };
        assert_eq!(cache.get(start, || collect(7)), Ok((7, 0)));
        let within = start + MIN_INTERVAL - Duration::from_millis(1);
        assert_eq!(cache.get(within, || collect(9)), Ok((7, 249)));
        assert_eq!(calls, 1);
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
}
