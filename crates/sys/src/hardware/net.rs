//! Adaptadores de rede: nome, tipo, SSID, endereços, velocidade do link e taxas. TIME DISCO-REDE.
//!
//! Só adaptadores conectados entram na lista; loopback e duplicatas de filtro são ignorados.

mod wifi;
mod win;

use std::collections::HashMap;
use std::net::{Ipv4Addr, Ipv6Addr};
use std::time::{Duration, Instant};

/// Endereços e SSID são relidos neste intervalo; a tabela de tráfego é lida a cada amostra.
const IDENTITY_REFRESH: Duration = Duration::from_secs(10);
/// `IFTYPE` do Windows.
const IF_TYPE_ETHERNET: u32 = 6;
const IF_TYPE_LOOPBACK: u32 = 24;
const IF_TYPE_WIFI: u32 = 71;
const BITS_PER_MEGABIT: u64 = 1_000_000;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum NetKind {
    #[default]
    Other,
    Ethernet,
    Wifi,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Net {
    pub name: String,
    pub kind: NetKind,
    pub connected: bool,
    pub ssid: Option<String>,
    pub ipv4: Option<String>,
    pub ipv6: Option<String>,
    pub link_mbps: Option<u64>,
    pub sent_bytes_per_sec: u64,
    pub received_bytes_per_sec: u64,
}

/// Linha da tabela de interfaces, sem tipos do Windows.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Row {
    pub luid: u64,
    pub guid: u128,
    pub name: String,
    pub if_type: u32,
    pub hardware: bool,
    pub filter: bool,
    pub up: bool,
    pub in_octets: u64,
    pub out_octets: u64,
    pub link_bps: u64,
}

/// Endereços e SSID de um adaptador, relidos a cada `IDENTITY_REFRESH`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Identity {
    ipv4: Option<String>,
    ipv6: Option<String>,
    ssid: Option<String>,
}

/// Adaptador conectado, físico ou com tráfego; fora disso não entra na lista.
pub(crate) fn wanted(row: &Row) -> bool {
    row.up
        && !row.filter
        && row.if_type != IF_TYPE_LOOPBACK
        && (row.hardware || row.in_octets.saturating_add(row.out_octets) > 0)
}

pub(crate) fn kind_of(if_type: u32) -> NetKind {
    match if_type {
        IF_TYPE_ETHERNET => NetKind::Ethernet,
        IF_TYPE_WIFI => NetKind::Wifi,
        _ => NetKind::Other,
    }
}

/// Bytes por segundo entre dois contadores. Contador que recuou (adaptador reiniciado) dá zero.
pub(crate) fn rate(now: u64, prev: u64, secs: f64) -> u64 {
    match now.checked_sub(prev) {
        Some(delta) if secs > 0.0 => (delta as f64 / secs) as u64,
        _ => 0,
    }
}

pub(crate) fn ipv4_text(octets: [u8; 4]) -> String {
    Ipv4Addr::from(octets).to_string()
}

/// Endereço IPv6 global; link-local (fe80::/10) é ruído para o usuário e fica de fora.
pub(crate) fn global_v6(octets: [u8; 16]) -> Option<String> {
    let ip = Ipv6Addr::from(octets);
    (!ip.is_unicast_link_local()).then(|| ip.to_string())
}

/// Velocidade do link em Mbit/s; `None` quando o Windows não informa.
fn link_mbps(bps: u64) -> Option<u64> {
    (bps > 0).then_some(bps / BITS_PER_MEGABIT)
}

#[derive(Default)]
pub struct NetCollector {
    identities: HashMap<u64, Identity>,
    identities_at: Option<Instant>,
    prev: HashMap<u64, (u64, u64)>,
    last: Option<Instant>,
}

impl NetCollector {
    pub fn sample(&mut self) -> Vec<Net> {
        let now = Instant::now();
        let secs = self.last.map(|at| now.duration_since(at).as_secs_f64());
        self.last = Some(now);
        let rows = win::rows();
        if self
            .identities_at
            .is_none_or(|at| now.duration_since(at) > IDENTITY_REFRESH)
        {
            self.identities = identities(&rows);
            self.identities_at = Some(now);
        }
        let mut next = HashMap::new();
        let mut out: Vec<Net> = rows
            .iter()
            .filter(|row| wanted(row))
            .map(|row| {
                let (received, sent) = match (self.prev.get(&row.luid), secs) {
                    (Some(&(prev_in, prev_out)), Some(secs)) => (
                        rate(row.in_octets, prev_in, secs),
                        rate(row.out_octets, prev_out, secs),
                    ),
                    _ => (0, 0),
                };
                next.insert(row.luid, (row.in_octets, row.out_octets));
                let identity = self.identities.get(&row.luid).cloned().unwrap_or_default();
                Net {
                    name: row.name.clone(),
                    kind: kind_of(row.if_type),
                    connected: true,
                    ssid: identity.ssid,
                    ipv4: identity.ipv4,
                    ipv6: identity.ipv6,
                    link_mbps: link_mbps(row.link_bps),
                    sent_bytes_per_sec: sent,
                    received_bytes_per_sec: received,
                }
            })
            .collect();
        self.prev = next;
        out.sort_by_key(|net| std::cmp::Reverse(net.link_mbps));
        out
    }
}

fn identities(rows: &[Row]) -> HashMap<u64, Identity> {
    let addresses = win::addresses();
    let ssids = wifi::ssids();
    rows.iter()
        .map(|row| {
            let (ipv4, ipv6) = addresses.get(&row.luid).cloned().unwrap_or_default();
            let identity = Identity {
                ipv4,
                ipv6,
                ssid: ssids.get(&row.guid).cloned(),
            };
            (row.luid, identity)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(if_type: u32) -> Row {
        Row {
            if_type,
            up: true,
            in_octets: 0,
            out_octets: 0,
            ..Row::default()
        }
    }

    #[test]
    fn disconnected_adapters_are_ignored() {
        let down = Row {
            up: false,
            hardware: true,
            ..row(IF_TYPE_ETHERNET)
        };
        assert!(!wanted(&down));
    }

    #[test]
    fn loopback_and_filter_duplicates_are_ignored() {
        let loopback = Row {
            hardware: true,
            ..row(IF_TYPE_LOOPBACK)
        };
        let filter = Row {
            hardware: true,
            filter: true,
            ..row(IF_TYPE_ETHERNET)
        };
        assert!(!wanted(&loopback));
        assert!(!wanted(&filter));
    }

    #[test]
    fn physical_adapter_is_kept_even_without_traffic_but_virtual_needs_traffic() {
        let physical = Row {
            hardware: true,
            ..row(IF_TYPE_WIFI)
        };
        let idle_virtual = row(IF_TYPE_ETHERNET);
        let busy_virtual = Row {
            in_octets: 10,
            ..row(IF_TYPE_ETHERNET)
        };
        assert!(wanted(&physical));
        assert!(!wanted(&idle_virtual));
        assert!(wanted(&busy_virtual));
    }

    #[test]
    fn kind_follows_the_interface_type() {
        assert_eq!(kind_of(IF_TYPE_ETHERNET), NetKind::Ethernet);
        assert_eq!(kind_of(IF_TYPE_WIFI), NetKind::Wifi);
        assert_eq!(kind_of(131), NetKind::Other);
    }

    #[test]
    fn rate_is_delta_over_seconds_and_zero_on_reset() {
        assert_eq!(rate(3_000, 1_000, 2.0), 1_000);
        assert_eq!(rate(500, 1_000, 1.0), 0);
        assert_eq!(rate(3_000, 1_000, 0.0), 0);
    }

    #[test]
    fn addresses_are_formatted_and_link_local_ipv6_is_dropped() {
        assert_eq!(ipv4_text([192, 168, 0, 10]), "192.168.0.10");
        let global = "2001:db8::1".parse::<Ipv6Addr>().expect("ipv6").octets();
        let link_local = "fe80::1".parse::<Ipv6Addr>().expect("ipv6").octets();
        assert_eq!(global_v6(global).as_deref(), Some("2001:db8::1"));
        assert_eq!(global_v6(link_local), None);
    }

    #[test]
    fn link_speed_is_reported_in_megabits() {
        assert_eq!(link_mbps(1_000_000_000), Some(1_000));
        assert_eq!(link_mbps(0), None);
    }
}
