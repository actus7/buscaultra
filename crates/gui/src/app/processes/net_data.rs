//! Rede por processo para a coluna Rede. Uma thread de fundo mede enquanto a
//! aba Processos está em uso: pede ao serviço, ou mede localmente quando o app
//! roda elevado. Sem dado, a coluna mostra `—` (ver `NO_DATA_TIP`).

use std::collections::HashMap;
use std::io;
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use buscaultra_core::privileged::ActionErrorKind;
use buscaultra_core::protocol::{Request, Response};
use buscaultra_sys::elevation::is_elevated;
use buscaultra_sys::process::net::NetTracker;
use buscaultra_sys::process::net_meter::NetworkMeter;
use buscaultra_sys::process::Process;
use eframe::egui;

use crate::service::{Service, UNAVAILABLE};

/// Intervalo entre medições enquanto a aba está visível.
const EVERY: Duration = Duration::from_secs(1);
/// Sem toque da aba nesse tempo, a medição para (a concessão do serviço vence em 15 s).
const WANTED_FOR: Duration = Duration::from_secs(2);
/// Espera enquanto ninguém pede; curta para retomar logo ao voltar à aba.
const IDLE_POLL: Duration = Duration::from_millis(250);
const LOCAL_SESSION: &str = "BuscaUltra Network (app)";

/// Texto do tooltip da coluna quando não há dado (ver `columns.rs`).
pub const NO_DATA_TIP: &str = "Requer o serviço BuscaUltra em execução ou o app como administrador";

/// Taxa de um processo, em bytes/s, por direção.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Rate {
    pub sent: u64,
    pub received: u64,
}

impl Rate {
    /// Envio somado ao recebimento (satura em vez de estourar).
    pub fn total(self) -> u64 {
        self.sent.saturating_add(self.received)
    }
}

/// Taxas por PID, compartilhadas com a interface sem copiar a tabela a cada quadro.
pub type Rates = Arc<HashMap<u32, Rate>>;

/// Último resultado: taxas (bytes/s por PID) ou `None` antes da primeira medição /
/// quando a medição falhou (`tip` diz por quê).
#[derive(Default)]
struct Latest {
    rates: Option<Rates>,
    tip: Option<String>,
    generation: u64,
}

/// Lado da interface. `touch` vem de cada quadro da aba; o restante é leitura.
pub struct NetFeed {
    latest: Arc<Mutex<Latest>>,
    last_touch: Arc<Mutex<Option<Instant>>>,
    seen: u64,
}

impl NetFeed {
    /// Cria o feed e inicia a thread de medição (uma por janela).
    pub fn new(ctx: egui::Context) -> Self {
        let latest = Arc::new(Mutex::new(Latest::default()));
        let last_touch = Arc::new(Mutex::new(None));
        let (shared, touched) = (Arc::clone(&latest), Arc::clone(&last_touch));
        thread::Builder::new()
            .name("rede-processos".into())
            .spawn(move || run(&ctx, &shared, &touched))
            .expect("thread da rede por processo");
        Self { latest, last_touch, seen: 0 }
    }

    /// Marca que a aba está sendo desenhada (chamar a cada quadro).
    pub fn touch(&self) {
        *self.last_touch.lock().unwrap_or_else(PoisonError::into_inner) = Some(Instant::now());
    }

    /// `true` se houve medição nova desde a última chamada (a aba deve reconstruir as linhas).
    pub fn take_changed(&mut self) -> bool {
        let generation = self.latest.lock().unwrap_or_else(PoisonError::into_inner).generation;
        let changed = generation != self.seen;
        self.seen = generation;
        changed
    }

    /// Cópia dos processos com `net_bytes_per_sec` preenchido (`None` sem dado).
    pub fn apply(&self, procs: &[Process]) -> Arc<[Process]> {
        let latest = self.latest.lock().unwrap_or_else(PoisonError::into_inner);
        procs
            .iter()
            .map(|p| {
                let mut p = p.clone();
                p.net_bytes_per_sec = latest.rates.as_ref().map(|m| m.get(&p.key.pid).map_or(0, |r| r.total()));
                p
            })
            .collect()
    }

    /// Taxas da última medição por PID (`None` sem dado).
    pub fn rates(&self) -> Option<Rates> {
        self.latest.lock().unwrap_or_else(PoisonError::into_inner).rates.clone()
    }

    /// Motivo de não haver taxas (texto para o usuário); `None` quando há dado.
    pub fn unavailable(&self) -> Option<String> {
        let latest = self.latest.lock().unwrap_or_else(PoisonError::into_inner);
        if latest.rates.is_some() {
            return None;
        }
        Some(latest.tip.clone().unwrap_or_else(|| "Medindo a rede…".to_owned()))
    }
}

fn wanted(last_touch: &Mutex<Option<Instant>>) -> bool {
    let last = last_touch.lock().unwrap_or_else(PoisonError::into_inner);
    last.is_some_and(|at| at.elapsed() < WANTED_FOR)
}

fn run(ctx: &egui::Context, latest: &Mutex<Latest>, last_touch: &Mutex<Option<Instant>>) {
    let mut source = Source::pick();
    loop {
        if !wanted(last_touch) {
            source.idle();
            thread::sleep(IDLE_POLL);
            continue;
        }
        let outcome = source.measure();
        store(latest, outcome);
        ctx.request_repaint();
        thread::sleep(EVERY);
    }
}

fn store(latest: &Mutex<Latest>, outcome: Result<Rates, String>) {
    let mut guard = latest.lock().unwrap_or_else(PoisonError::into_inner);
    let (rates, tip) = match outcome {
        Ok(rates) => (Some(rates), None),
        Err(tip) => (None, Some(tip)),
    };
    guard.rates = rates;
    guard.tip = tip;
    guard.generation = guard.generation.wrapping_add(1);
}

/// Fonte da medição: o próprio app (elevado) ou o serviço.
enum Source {
    Local(LocalMeter),
    Service(Service),
}

type LocalMeter = NetworkMeter<NetTracker, fn() -> io::Result<NetTracker>>;

fn open_local() -> io::Result<NetTracker> {
    NetTracker::start(LOCAL_SESSION)
}

impl Source {
    fn pick() -> Self {
        if is_elevated() {
            Self::Local(NetworkMeter::new(open_local as fn() -> io::Result<NetTracker>))
        } else {
            Self::Service(Service::default())
        }
    }

    /// Sem pedido, o medidor local deve soltar o ETW quando a concessão vence.
    fn idle(&mut self) {
        if let Self::Local(meter) = self {
            meter.tick(Instant::now());
        }
    }

    fn measure(&mut self) -> Result<Rates, String> {
        match self {
            Self::Local(meter) => meter
                .snapshot(Instant::now())
                .map(|m| rates_by_pid(m.rates.iter().map(|r| (r.pid, r.sent_per_sec, r.received_per_sec))))
                .map_err(local_tip),
            Self::Service(svc) => service_rates(svc),
        }
    }
}

/// Taxas do serviço. O motivo de falha vai como texto para o aviso da aba (não só no tooltip).
fn service_rates(svc: &mut Service) -> Result<Rates, String> {
    match svc.call(Request::NetworkSnapshot) {
        Ok(Response::Network(snapshot)) => {
            Ok(rates_by_pid(snapshot.processes.iter().map(|p| (p.pid, p.sent_per_sec, p.received_per_sec))))
        }
        Ok(Response::Failed { error }) if error.kind == ActionErrorKind::AccessDenied => Err(NO_DATA_TIP.into()),
        Ok(Response::Failed { error }) => Err(error.detail),
        Ok(_) => Err("resposta inesperada do serviço".into()),
        Err(message) if message == UNAVAILABLE => Err(NO_DATA_TIP.into()),
        Err(message) => Err(message),
    }
}

/// Soma envio e recebimento por PID.
fn rates_by_pid(items: impl Iterator<Item = (u32, u64, u64)>) -> Rates {
    let mut map: HashMap<u32, Rate> = HashMap::new();
    for (pid, sent, received) in items {
        let rate = map.entry(pid).or_default();
        rate.sent = rate.sent.saturating_add(sent);
        rate.received = rate.received.saturating_add(received);
    }
    Arc::new(map)
}

fn local_tip(error: io::Error) -> String {
    if error.kind() == io::ErrorKind::PermissionDenied {
        NO_DATA_TIP.into()
    } else {
        format!("Rede indisponível: {error}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rates_keep_directions_and_sum_entries_per_pid() {
        let map = rates_by_pid([(7, 100, 50), (7, 1, 1)].into_iter());
        assert_eq!(map.get(&7), Some(&Rate { sent: 101, received: 51 }));
        assert_eq!(map[&7].total(), 152, "o total de um PID soma envio e recebimento");
    }

    #[test]
    fn rates_saturate_instead_of_overflowing() {
        let map = rates_by_pid(std::iter::once((1, u64::MAX, 5)));
        assert_eq!(map[&1].total(), u64::MAX);
    }

    #[test]
    fn denied_local_open_shows_the_admin_tip() {
        assert_eq!(local_tip(io::Error::from(io::ErrorKind::PermissionDenied)), NO_DATA_TIP);
        assert!(local_tip(io::Error::other("falha")).starts_with("Rede indisponível"));
    }
}
