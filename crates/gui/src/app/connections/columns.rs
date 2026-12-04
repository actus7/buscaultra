//! Colunas da aba Conexões: texto das células em pt-BR, filtro, ordenação e o `TableSource`.

use std::cmp::Ordering;
use std::collections::HashMap;

use buscaultra_sys::connections::{Connection, Protocol};
use buscaultra_view::format;
use eframe::egui::{Color32, FontId, TextureId};

use super::header::is_exposed;
use super::Owner;
use crate::app::processes::net_data::Rates;
use crate::icons::Icons;
use crate::table::{fit_columns, Cell, Column, Lead, TableSource, simple_job};
use crate::theme::Palette;

const TEXT_SIZE: f32 = 12.5;
const DASH: &str = "—";

/// Chave, título, largura relativa, se é numérica (alinhada à direita), largura mínima em pixels
/// e prioridade ao caber (0 some primeiro).
const COLS: [(&str, &str, f32, bool, f32, u8); 6] = [
    ("process", "Processo", 22.0, false, 150.0, u8::MAX),
    ("protocol", "Protocolo", 9.0, false, 90.0, 1),
    ("local", "Endereço local", 22.0, false, 150.0, 2),
    ("remote", "Endereço remoto", 22.0, false, 150.0, 2),
    ("state", "Estado", 15.0, false, 96.0, 3),
    ("pid", "PID", 8.0, true, 52.0, 4),
];

/// Coluna extra, só com medição de rede por processo: a taxa do app dono da conexão.
const RATE_KEY: &str = "rate";
const RATE_TITLE: &str = "Rede do app";
const RATE_W: f32 = 10.0;
const RATE_MIN_W: f32 = 84.0;

/// As colunas que cabem em `avail_w`; a de taxa entra só quando há medição (`with_rate`).
pub fn columns(with_rate: bool, avail_w: f32) -> Vec<Column> {
    let mut cols: Vec<Column> = COLS
        .iter()
        .map(|&(key, title, default, numeric, min_w, prio)| Column { key, title, default, numeric, min_w, prio })
        .collect();
    if with_rate {
        cols.push(Column { key: RATE_KEY, title: RATE_TITLE, default: RATE_W, numeric: true, min_w: RATE_MIN_W, prio: 2 });
    }
    fit_columns(cols, avail_w)
}

/// Alinha à direita as colunas numéricas (inclusive a de taxa).
fn is_numeric(key: &str) -> bool {
    key == RATE_KEY || COLS.iter().any(|col| col.0 == key && col.3)
}

/// Clicar numa coluna: a mesma inverte; outra começa crescente.
pub fn next_sort(
    current: Option<(&'static str, bool)>,
    key: &'static str,
) -> Option<(&'static str, bool)> {
    match current {
        Some((current_key, descending)) if current_key == key => Some((key, !descending)),
        _ => Some((key, false)),
    }
}

/// Índices das conexões visíveis, já filtradas e ordenadas.
pub fn visible(
    conns: &[Connection],
    owners: &HashMap<u32, Owner>,
    filter: &str,
    sort: Option<(&str, bool)>,
) -> Vec<usize> {
    let needle = filter.trim().to_lowercase();
    let mut rows: Vec<usize> = (0..conns.len())
        .filter(|&i| needle.is_empty() || matches(&conns[i], owners, &needle))
        .collect();
    if let Some((key, descending)) = sort {
        rows.sort_by(|&a, &b| {
            let ord = compare(&conns[a], &conns[b], owners, key);
            if descending { ord.reverse() } else { ord }
        });
    }
    rows
}

/// Linha da tabela: cabeçalho de um app (agrupamento) ou uma conexão (índice em `conns`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Entry {
    Group { name: String, count: usize },
    Conn(usize),
}

/// Intercala um cabeçalho antes das conexões de cada app. Os apps seguem a ordem em que
/// aparecem em `rows`, então a ordenação escolhida vale também para os grupos.
pub fn grouped(conns: &[Connection], owners: &HashMap<u32, Owner>, rows: &[usize]) -> Vec<Entry> {
    let mut order: Vec<String> = Vec::new();
    let mut members: HashMap<String, Vec<usize>> = HashMap::new();
    for &i in rows {
        let name = text(&conns[i], owners, "process");
        let list = members.entry(name.clone()).or_insert_with(|| {
            order.push(name);
            Vec::new()
        });
        list.push(i);
    }
    let mut out = Vec::with_capacity(rows.len() + order.len());
    for name in order {
        let items = members.remove(&name).unwrap_or_default();
        out.push(Entry::Group { name, count: items.len() });
        out.extend(items.into_iter().map(Entry::Conn));
    }
    out
}

/// Filtro por qualquer texto visível: processo, porta, endereço, estado ou PID.
fn matches(conn: &Connection, owners: &HashMap<u32, Owner>, needle: &str) -> bool {
    COLS.iter()
        .any(|(key, ..)| text(conn, owners, key).to_lowercase().contains(needle))
}

fn compare(a: &Connection, b: &Connection, owners: &HashMap<u32, Owner>, key: &str) -> Ordering {
    match key {
        "pid" => a.pid.cmp(&b.pid),
        _ => text(a, owners, key).cmp(&text(b, owners, key)),
    }
}

/// Texto de uma célula, sem cor.
pub fn text(conn: &Connection, owners: &HashMap<u32, Owner>, key: &str) -> String {
    match key {
        "process" => owners
            .get(&conn.pid)
            .map_or(DASH, |o| o.name.as_ref())
            .to_owned(),
        "protocol" => protocol_text(conn.protocol).to_owned(),
        "local" => conn.local.to_string(),
        "remote" => conn
            .remote
            .map_or_else(|| DASH.to_owned(), |addr| addr.to_string()),
        "state" if is_exposed(conn) => format!("{} · exposta", state_text(&conn.state)),
        "state" => state_text(&conn.state).to_owned(),
        "pid" => conn.pid.to_string(),
        _ => String::new(),
    }
}

fn protocol_text(protocol: Protocol) -> &'static str {
    match protocol {
        Protocol::Tcp4 => "TCP",
        Protocol::Tcp6 => "TCP6",
        Protocol::Udp4 => "UDP",
        Protocol::Udp6 => "UDP6",
    }
}

/// Estado TCP em pt-BR; UDP (sem estado) e estados desconhecidos saem como estão.
fn state_text(state: &str) -> &str {
    match state {
        "" => DASH,
        "LISTEN" => "Escutando",
        "ESTABLISHED" => "Estabelecida",
        "SYN_SENT" => "Enviando SYN",
        "SYN_RCVD" => "SYN recebido",
        "FIN_WAIT_1" | "FIN_WAIT_2" => "Encerrando",
        "CLOSE_WAIT" => "Aguardando fechamento",
        "CLOSING" => "Fechando",
        "LAST_ACK" => "Último ACK",
        "TIME_WAIT" => "Aguardando timeout",
        "CLOSED" | "DELETE_TCB" => "Fechada",
        other => other,
    }
}

/// Adaptador: as linhas visíveis (índices em `conns`) para o `TableSource` genérico.
pub struct ConnRows<'a> {
    pub conns: &'a [Connection],
    pub entries: &'a [Entry],
    pub owners: &'a HashMap<u32, Owner>,
    pub icons: &'a Icons,
    pub selected: Option<&'a Connection>,
    /// Taxas por PID da última medição; `None` esconde a coluna "Rede do app".
    pub rates: Option<&'a Rates>,
}

impl ConnRows<'_> {
    fn row(&self, row: usize) -> Option<&Connection> {
        match self.entries.get(row)? {
            Entry::Conn(i) => self.conns.get(*i),
            Entry::Group { .. } => None,
        }
    }

    /// Taxa total (envio + recebimento) do app dono; sem entrada na medição, 0 B/s.
    fn rate_text(&self, conn: &Connection) -> String {
        let total = self.rates.and_then(|r| r.get(&conn.pid)).map_or(0, |rate| rate.total());
        format!("{}/s", format::size(total))
    }

    /// Ícone do executável do dono da conexão, se já carregado.
    fn icon(&self, conn: &Connection) -> Option<TextureId> {
        let image = self.owners.get(&conn.pid)?.image.as_deref()?;
        self.icons.get_key(image)
    }
}

impl TableSource for ConnRows<'_> {
    fn total(&self) -> usize {
        self.entries.len()
    }

    fn loaded(&self, _row: usize) -> bool {
        true
    }

    fn selected(&self, row: usize) -> bool {
        self.row(row).is_some() && self.row(row) == self.selected
    }

    fn cursor(&self) -> Option<usize> {
        let selected = self.selected?;
        self.entries
            .iter()
            .position(|e| matches!(e, Entry::Conn(i) if self.conns.get(*i) == Some(selected)))
    }

    fn cell(&self, row: usize, key: &str, p: &Palette) -> Option<Cell> {
        if let Some(Entry::Group { name, count }) = self.entries.get(row) {
            return group_cell(name, *count, key, p);
        }
        let conn = self.row(row)?;
        let text = if key == RATE_KEY { self.rate_text(conn) } else { text(conn, self.owners, key) };
        let color = if key == "state" && is_exposed(conn) { p.warn } else { p.text };
        let lead = (key == "process")
            .then(|| self.icon(conn))
            .flatten()
            .map(|id| Lead::Image(id, Color32::WHITE));
        Some(Cell {
            job: simple_job(&text, FontId::proportional(TEXT_SIZE), color),
            right: is_numeric(key),
            lead,
        })
    }
}

/// Cabeçalho de grupo: nome do app e contagem na primeira coluna; as outras ficam vazias.
fn group_cell(name: &str, count: usize, key: &str, p: &Palette) -> Option<Cell> {
    if key != "process" {
        return Some(Cell { job: simple_job("", FontId::proportional(TEXT_SIZE), p.text2), right: false, lead: None });
    }
    let noun = if count == 1 { "conexão" } else { "conexões" };
    let text = format!("{name} · {count} {noun}");
    Some(Cell { job: simple_job(&text, FontId::proportional(TEXT_SIZE), p.text), right: false, lead: None })
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use buscaultra_sys::process::ProcessKey;

    use super::*;

    fn conn(
        protocol: Protocol,
        pid: u32,
        local: &str,
        remote: Option<&str>,
        state: &str,
    ) -> Connection {
        Connection {
            protocol,
            pid,
            local: local.parse().unwrap(),
            remote: remote.map(|r| r.parse().unwrap()),
            state: state.to_owned(),
        }
    }

    fn owners() -> HashMap<u32, Owner> {
        HashMap::from([(
            10,
            Owner {
                key: ProcessKey { pid: 10, birth: 1 },
                name: Arc::from("navegador.exe"),
                image: None,
            },
        )])
    }

    #[test]
    fn filter_matches_process_port_and_state_in_portuguese() {
        let conns = [
            conn(
                Protocol::Tcp4,
                10,
                "192.168.0.2:51000",
                Some("93.184.216.34:443"),
                "ESTABLISHED",
            ),
            conn(Protocol::Udp4, 99, "0.0.0.0:5353", None, ""),
        ];
        assert_eq!(visible(&conns, &owners(), ":443", None), vec![0]);
        assert_eq!(visible(&conns, &owners(), "navegador", None), vec![0]);
        assert_eq!(visible(&conns, &owners(), "estabelecida", None), vec![0]);
        assert_eq!(visible(&conns, &owners(), "", None), vec![0, 1]);
    }

    #[test]
    fn unknown_owner_shows_a_dash_and_listening_has_no_remote() {
        let listener = conn(Protocol::Tcp4, 77, "127.0.0.1:8080", None, "LISTEN");
        assert_eq!(text(&listener, &owners(), "process"), DASH);
        assert_eq!(text(&listener, &owners(), "remote"), DASH);
        assert_eq!(text(&listener, &owners(), "state"), "Escutando");
    }

    #[test]
    fn group_header_comes_before_its_connections() {
        let conns = [
            conn(Protocol::Udp4, 99, "0.0.0.0:5353", None, ""),
            conn(Protocol::Tcp4, 10, "127.0.0.1:1", None, "LISTEN"),
            conn(Protocol::Tcp4, 10, "127.0.0.1:2", None, "LISTEN"),
        ];
        let rows = visible(&conns, &owners(), "", None);
        assert_eq!(
            grouped(&conns, &owners(), &rows),
            vec![
                Entry::Group { name: "—".into(), count: 1 },
                Entry::Conn(0),
                Entry::Group { name: "navegador.exe".into(), count: 2 },
                Entry::Conn(1),
                Entry::Conn(2),
            ]
        );
    }

    #[test]
    fn sorts_pid_numerically_and_flips_on_second_click() {
        let conns = [
            conn(Protocol::Udp4, 100, "0.0.0.0:1", None, ""),
            conn(Protocol::Udp4, 9, "0.0.0.0:2", None, ""),
        ];
        assert_eq!(
            visible(&conns, &owners(), "", Some(("pid", false))),
            vec![1, 0]
        );
        assert_eq!(next_sort(Some(("pid", false)), "pid"), Some(("pid", true)));
        assert_eq!(
            next_sort(Some(("pid", true)), "local"),
            Some(("local", false))
        );
    }
}
