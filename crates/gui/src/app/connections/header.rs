//! Cabeçalho da aba Conexões: envio e recebimento ao vivo (NetFeed), contagens da amostra e os
//! apps de maior banda, em cartões de `page_header`.

use std::collections::{HashMap, HashSet};

use buscaultra_sys::connections::Connection;
use buscaultra_view::format;
use eframe::egui;

use super::Owner;
use crate::app::processes::net_data::Rate;
use crate::theme::Tone;
use crate::widgets::{page_header, Metric};

/// Quantos apps aparecem como "maiores consumidores de banda".
const TOP_APPS: usize = 3;
const NET_UNAVAILABLE: &str = "sem medição, veja o aviso";

/// Contagens da amostra. `listening` vale para TCP em `LISTENING` e para UDP (sem par remoto).
#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct Counts {
    pub total: usize,
    pub established: usize,
    pub listening: usize,
    pub owners: usize,
}

pub(super) fn counts(conns: &[Connection]) -> Counts {
    let established = conns.iter().filter(|c| c.state == "ESTABLISHED").count();
    let listening = conns.iter().filter(|c| c.remote.is_none()).count();
    let owners = conns.iter().map(|c| c.pid).collect::<HashSet<u32>>().len();
    Counts { total: conns.len(), established, listening, owners }
}

/// Tráfego ao vivo: totais de envio e recebimento e os apps de maior banda (nome, bytes/s).
#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct Traffic {
    pub sent: u64,
    pub received: u64,
    pub top: Vec<(String, u64)>,
}

/// Soma as taxas por direção e agrupa por app (só PIDs com dono conhecido entram no ranking).
pub(super) fn traffic(rates: &HashMap<u32, Rate>, owners: &HashMap<u32, Owner>) -> Traffic {
    let mut per_app: HashMap<&str, u64> = HashMap::new();
    let (mut sent, mut received) = (0u64, 0u64);
    for (pid, rate) in rates {
        sent = sent.saturating_add(rate.sent);
        received = received.saturating_add(rate.received);
        if let Some(owner) = owners.get(pid) {
            let total = per_app.entry(owner.name.as_ref()).or_insert(0);
            *total = total.saturating_add(rate.total());
        }
    }
    let mut top: Vec<(String, u64)> = per_app.into_iter().filter(|(_, bytes)| *bytes > 0).map(|(n, b)| (n.to_owned(), b)).collect();
    top.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    top.truncate(TOP_APPS);
    Traffic { sent, received, top }
}

/// Texto do ranking: "Maiores: Chrome 1,2 MB/s · Spotify 300 KB/s" (vazio sem tráfego).
fn top_text(top: &[(String, u64)]) -> String {
    if top.is_empty() {
        return String::new();
    }
    let items: Vec<String> = top.iter().map(|(name, bytes)| format!("{name} {}/s", format::size(*bytes))).collect();
    format!(" · maiores: {}", items.join(" · "))
}

/// Desenha o cabeçalho. Sem `traffic`, os cartões de banda mostram o motivo (`reason`).
pub(super) fn show(ui: &mut egui::Ui, conns: &[Connection], traffic: Option<&Traffic>, reason: Option<&str>) {
    let c = counts(conns);
    let (sent, received) = match traffic {
        Some(t) => (format!("{}/s", format::size(t.sent)), format!("{}/s", format::size(t.received))),
        None => ("—".to_owned(), "—".to_owned()),
    };
    let band_sub = if reason.is_some() { NET_UNAVAILABLE } else { "ao vivo" };
    let (total, established, listening) = (format::count(c.total), format::count(c.established), format::count(c.listening));
    let metrics = [
        Metric { title: "Envio", value: &sent, sub: Some(band_sub), tone: Tone::Accent, spark: None },
        Metric { title: "Recebimento", value: &received, sub: Some(band_sub), tone: Tone::Success, spark: None },
        Metric { title: "Estabelecidas", value: &established, sub: Some("TCP ativas"), tone: Tone::Neutral, spark: None },
        Metric { title: "Escutando", value: &listening, sub: Some("aguardando entrada"), tone: Tone::Neutral, spark: None },
    ];
    let top = traffic.map_or_else(String::new, |t| top_text(&t.top));
    let subtitle = format!("{total} conexões · {} apps{top}", format::count(c.owners));
    page_header(ui, "Conexões", &subtitle, &metrics);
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

    fn owner(pid: u32, name: &str) -> Owner {
        Owner { key: ProcessKey { pid, birth: 1 }, name: Arc::from(name), image: None }
    }

    #[test]
    fn counts_split_established_listening_and_owners() {
        let conns = [conn(1, "ESTABLISHED", true), conn(1, "LISTENING", false), conn(2, "ESTABLISHED", true)];
        assert_eq!(counts(&conns), Counts { total: 3, established: 2, listening: 1, owners: 2 });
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
        assert_eq!(t.top, vec![("Chrome".to_owned(), 510), ("Spotify".to_owned(), 10)]);
    }

    #[test]
    fn traffic_without_owner_or_bytes_has_empty_ranking() {
        let rates = HashMap::from([(9, Rate { sent: 0, received: 0 }), (8, Rate { sent: 3, received: 0 })]);
        let t = traffic(&rates, &HashMap::new());
        assert_eq!(t.sent, 3);
        assert!(t.top.is_empty());
        assert_eq!(top_text(&t.top), "");
    }
}
