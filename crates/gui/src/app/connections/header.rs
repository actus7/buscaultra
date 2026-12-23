//! Cabeçalho da aba Conexões: envio e recebimento ao vivo (NetFeed), contagens da amostra e os
//! apps de maior banda, em cartões de `page_header` e numa linha alternada logo abaixo.

use std::collections::{HashMap, HashSet};

use buscaultra_sys::connections::Connection;
use buscaultra_view::format;
use eframe::egui;

use super::top_line::{self, Rotation};
use super::Owner;
use crate::app::processes::net_data::{Rate, Rates};
use crate::app::status::FooterFacts;
use crate::theme::Tone;
use crate::widgets::{page_header, Metric};

/// Quantos apps aparecem como "maiores consumidores de banda".
const TOP_APPS: usize = 3;
const NET_UNAVAILABLE: &str = "sem medição, veja o aviso";

/// Contagens da amostra. `listening` vale para TCP em `LISTENING` e para UDP (sem par remoto);
/// `exposed` são as escutas em todas as interfaces (`0.0.0.0` / `::`).
#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct Counts {
    pub total: usize,
    pub established: usize,
    pub listening: usize,
    pub exposed: usize,
    pub owners: usize,
}

/// Escuta exposta: sem endereço remoto e ligada em todas as interfaces (`0.0.0.0` ou `::`).
pub(super) fn is_exposed(conn: &Connection) -> bool {
    conn.remote.is_none() && conn.local.ip().is_unspecified()
}

pub(super) fn counts(conns: &[Connection]) -> Counts {
    let established = conns.iter().filter(|c| c.state == "ESTABLISHED").count();
    let listening = conns.iter().filter(|c| c.remote.is_none()).count();
    let exposed = conns.iter().filter(|c| is_exposed(c)).count();
    let owners = conns.iter().map(|c| c.pid).collect::<HashSet<u32>>().len();
    Counts { total: conns.len(), established, listening, exposed, owners }
}

/// Um app do ranking de banda: envio e recebimento somados entre os seus processos.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct AppRate {
    pub name: String,
    pub rate: Rate,
}

/// Tráfego ao vivo: totais de envio e recebimento e os apps de maior banda.
#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct Traffic {
    pub sent: u64,
    pub received: u64,
    pub top: Vec<AppRate>,
}

/// Soma as taxas por direção e agrupa por app (só PIDs com dono conhecido entram no ranking).
pub(super) fn traffic(rates: &HashMap<u32, Rate>, owners: &HashMap<u32, Owner>) -> Traffic {
    let mut per_app: HashMap<&str, Rate> = HashMap::new();
    let (mut sent, mut received) = (0u64, 0u64);
    for (pid, rate) in rates {
        sent = sent.saturating_add(rate.sent);
        received = received.saturating_add(rate.received);
        if let Some(owner) = owners.get(pid) {
            let app = per_app.entry(owner.name.as_ref()).or_default();
            app.sent = app.sent.saturating_add(rate.sent);
            app.received = app.received.saturating_add(rate.received);
        }
    }
    let mut top: Vec<AppRate> = per_app
        .into_iter()
        .filter(|(_, rate)| rate.total() > 0)
        .map(|(name, rate)| AppRate { name: name.to_owned(), rate })
        .collect();
    top.sort_by(|a, b| b.rate.total().cmp(&a.rate.total()).then_with(|| a.name.cmp(&b.name)));
    top.truncate(TOP_APPS);
    Traffic { sent, received, top }
}

/// Contagens e tráfego de uma amostra. Calculado uma vez por amostra (ver `connections::summary`).
#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct Summary {
    pub counts: Counts,
    /// `None` sem medição de rede por processo.
    pub traffic: Option<Traffic>,
}

impl Summary {
    pub(super) fn of(conns: &[Connection], owners: &HashMap<u32, Owner>, rates: Option<&Rates>) -> Self {
        Self { counts: counts(conns), traffic: rates.map(|r| traffic(r, owners)) }
    }
}

/// Rodapé da aba: "326 conexões · 41 apps" e, com medição, "↑ 2 KB/s ↓ 1 MB/s".
pub(super) fn footer(summary: &Summary) -> FooterFacts {
    let c = &summary.counts;
    let items = format!("{} conexões · {} apps", format::count(c.total), format::count(c.owners));
    let extra = summary
        .traffic
        .as_ref()
        .map(|t| format!("↑ {}/s ↓ {}/s", format::size(t.sent), format::size(t.received)));
    FooterFacts { items: Some(items), extra, updated_secs: None }
}

/// Desenha o cabeçalho: cartões, e abaixo a linha alternada de maior banda. Sem tráfego, os
/// cartões de banda mostram o motivo (`reason`).
pub(super) fn show(ui: &mut egui::Ui, summary: &Summary, reason: Option<&str>, rotation: &mut Rotation) {
    let c = &summary.counts;
    let traffic = summary.traffic.as_ref();
    let (sent, received) = match traffic {
        Some(t) => (format!("{}/s", format::size(t.sent)), format!("{}/s", format::size(t.received))),
        None => ("—".to_owned(), "—".to_owned()),
    };
    let band_sub = if reason.is_some() { NET_UNAVAILABLE } else { "ao vivo" };
    let (total, established, listening) = (format::count(c.total), format::count(c.established), format::count(c.listening));
    let (exposed_sub, exposed_tone) = if c.exposed > 0 {
        (format!("{} expostas à rede", format::count(c.exposed)), Tone::Danger)
    } else {
        ("aguardando entrada".to_owned(), Tone::Neutral)
    };
    let metrics = [
        Metric { title: "Envio", value: &sent, sub: Some(band_sub), tone: Tone::Accent, spark: None },
        Metric { title: "Recebimento", value: &received, sub: Some(band_sub), tone: Tone::Success, spark: None },
        Metric { title: "Estabelecidas", value: &established, sub: Some("TCP ativas"), tone: Tone::Neutral, spark: None },
        Metric { title: "Escutando", value: &listening, sub: Some(&exposed_sub), tone: exposed_tone, spark: None },
    ];
    let subtitle = format!("{total} conexões · {} apps", format::count(c.owners));
    page_header(ui, "Conexões", &subtitle, &metrics);
    top_line::show(ui, traffic.map(|t| t.top.as_slice()), rotation);
}

#[cfg(test)]
mod tests {
    use super::*;
    use buscaultra_sys::connections::Protocol;
    use buscaultra_sys::process::ProcessKey;
    use std::net::{Ipv4Addr, SocketAddr};
    use std::sync::Arc;

    fn conn(pid: u32, state: &str, remote: bool) -> Connection {
        let local = SocketAddr::from((Ipv4Addr::LOCALHOST, 1000));
        Connection {
            protocol: Protocol::Tcp4,
            pid,
            local,
            remote: remote.then_some(SocketAddr::from((Ipv4Addr::LOCALHOST, 443))),
            state: state.to_owned(),
        }
    }

    fn listener(local: &str) -> Connection {
        Connection {
            protocol: Protocol::Tcp4,
            pid: 1,
            local: local.parse().unwrap(),
            remote: None,
            state: "LISTEN".to_owned(),
        }
    }

    #[test]
    fn listener_on_all_interfaces_counts_as_exposed() {
        let conns = [listener("0.0.0.0:445"), listener("[::]:135"), listener("127.0.0.1:8080")];
        assert_eq!(counts(&conns).exposed, 2);
        assert!(is_exposed(&listener("[::]:1")));
        assert!(!is_exposed(&conn(1, "ESTABLISHED", true)));
    }

    #[test]
    fn footer_shows_counts_and_traffic_only_when_measured() {
        let conns = [conn(1, "ESTABLISHED", true), conn(2, "LISTEN", false)];
        let owners = HashMap::from([(1, owner(1, "Chrome"))]);
        let rates = Arc::new(HashMap::from([(1, Rate { sent: 2048, received: 1_048_576 })]));
        let with = footer(&Summary::of(&conns, &owners, Some(&rates)));
        assert_eq!(with.items.as_deref(), Some("2 conexões · 2 apps"));
        assert_eq!(with.extra.as_deref(), Some("↑ 2 KB/s ↓ 1 MB/s"));
        let without = footer(&Summary::of(&conns, &owners, None));
        assert_eq!(without.extra, None);
    }

    fn owner(pid: u32, name: &str) -> Owner {
        Owner { key: ProcessKey { pid, birth: 1 }, name: Arc::from(name), image: None }
    }

    #[test]
    fn counts_split_established_listening_and_owners() {
        let conns = [conn(1, "ESTABLISHED", true), conn(1, "LISTENING", false), conn(2, "ESTABLISHED", true)];
        assert_eq!(counts(&conns), Counts { total: 3, established: 2, listening: 1, exposed: 0, owners: 2 });
    }

    #[test]
    fn counts_are_zero_without_connections() {
        assert_eq!(counts(&[]), Counts::default());
    }

    #[test]
    fn traffic_sums_each_direction_and_ranks_apps_by_band() {
        let rates = HashMap::from([
            (1, Rate { sent: 100, received: 400 }),
            (2, Rate { sent: 10, received: 0 }),
            (3, Rate { sent: 5, received: 5 }),
        ]);
        let owners = HashMap::from([(1, owner(1, "Chrome")), (2, owner(2, "Spotify")), (3, owner(3, "Chrome"))]);
        let t = traffic(&rates, &owners);
        assert_eq!((t.sent, t.received), (115, 405));
        assert_eq!(
            t.top,
            vec![
                AppRate { name: "Chrome".to_owned(), rate: Rate { sent: 105, received: 405 } },
                AppRate { name: "Spotify".to_owned(), rate: Rate { sent: 10, received: 0 } },
            ]
        );
    }

    #[test]
    fn traffic_without_owner_or_bytes_has_empty_ranking() {
        let rates = HashMap::from([(9, Rate { sent: 0, received: 0 }), (8, Rate { sent: 3, received: 0 })]);
        let t = traffic(&rates, &HashMap::new());
        assert_eq!(t.sent, 3);
        assert!(t.top.is_empty());
    }
}
