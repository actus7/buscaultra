//! Colunas da aba Conexões: texto das células em pt-BR, filtro, ordenação e o `TableSource`.

use std::cmp::Ordering;
use std::collections::HashMap;

use buscaultra_core::search::natural_cmp;
use buscaultra_sys::connections::{Connection, Protocol};
use buscaultra_view::format;
use buscaultra_view::sort::SortSpec;
use eframe::egui::{Color32, FontId, TextureId};

use super::header::is_exposed;
use super::Owner;
use crate::app::processes::net_data::{Rate, Rates};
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

/// Colunas extra, só com medição de rede por processo: envio e recebimento do app dono da conexão.
const SENT_KEY: &str = "sent";
const RECV_KEY: &str = "received";
const RATE_COLS: [(&str, &str); 2] = [(SENT_KEY, "↑ Envio"), (RECV_KEY, "↓ Recebimento")];
const RATE_W: f32 = 10.0;
const RATE_MIN_W: f32 = 84.0;
/// Dica das células de taxa: a medição é do processo, não da conexão.
const RATE_TIP: &str = "Taxa do processo dono desta conexão (o Windows não mede por conexão)";

/// As colunas que cabem em `avail_w`; as de taxa entram só quando há medição (`with_rate`).
pub fn columns(with_rate: bool, avail_w: f32) -> Vec<Column> {
    let mut cols: Vec<Column> = COLS
        .iter()
        .map(|&(key, title, default, numeric, min_w, prio)| Column { key, title, default, numeric, min_w, prio })
        .collect();
    if with_rate {
        cols.extend(RATE_COLS.iter().map(|&(key, title)| Column {
            key,
            title,
            default: RATE_W,
            numeric: true,
            min_w: RATE_MIN_W,
            prio: 2,
        }));
    }
    fit_columns(cols, avail_w)
}

/// Colunas de taxa (envio ou recebimento).
fn is_rate(key: &str) -> bool {
    key == SENT_KEY || key == RECV_KEY
}

/// Alinha à direita as colunas numéricas (inclusive as de taxa).
fn is_numeric(key: &str) -> bool {
    is_rate(key) || COLS.iter().any(|col| col.0 == key && col.3)
}

/// Índices das conexões visíveis, já filtradas e ordenadas pelas colunas de `sort` (vazia = ordem
/// da coleta).
pub fn visible(
    conns: &[Connection],
    owners: &HashMap<u32, Owner>,
    filter: &str,
    sort: &SortSpec<&'static str>,
    rates: Option<&Rates>,
) -> Vec<usize> {
    let needle = filter.trim().to_lowercase();
    let mut rows: Vec<usize> = (0..conns.len())
        .filter(|&i| needle.is_empty() || matches(&conns[i], owners, &needle))
        .collect();
    if !sort.is_empty() {
        rows.sort_by(|&a, &b| {
            sort.compare(&conns[a], &conns[b], |key, x, y| compare(x, y, owners, rates, key))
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

/// Ordem crescente de uma coluna: PID e taxa são numéricos; o resto é texto, em ordem natural e
/// sem diferenciar maiúsculas (`arquivo2` antes de `arquivo10`, IPs e portas na ordem certa).
fn compare(a: &Connection, b: &Connection, owners: &HashMap<u32, Owner>, rates: Option<&Rates>, key: &str) -> Ordering {
    match key {
        "pid" => a.pid.cmp(&b.pid),
        SENT_KEY => rate_of(a, rates).sent.cmp(&rate_of(b, rates).sent),
        RECV_KEY => rate_of(a, rates).received.cmp(&rate_of(b, rates).received),
        _ => natural_cmp(&text(a, owners, key).to_lowercase(), &text(b, owners, key).to_lowercase()),
    }
}

/// Taxa (envio e recebimento) do app dono da conexão; sem medição, zero.
pub fn rate_of(conn: &Connection, rates: Option<&Rates>) -> Rate {
    rates.and_then(|r| r.get(&conn.pid)).copied().unwrap_or_default()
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
    /// Taxas por PID da última medição; `None` esconde as colunas de envio e recebimento.
    pub rates: Option<&'a Rates>,
}

impl ConnRows<'_> {
    fn row(&self, row: usize) -> Option<&Connection> {
        match self.entries.get(row)? {
            Entry::Conn(i) => self.conns.get(*i),
            Entry::Group { .. } => None,
        }
    }

    /// Taxa de envio ou de recebimento do app dono; sem entrada na medição, 0 B/s.
    fn rate_text(&self, conn: &Connection, key: &str) -> String {
        let rate = rate_of(conn, self.rates);
        let bytes = if key == SENT_KEY { rate.sent } else { rate.received };
        format!("{}/s", format::size(bytes))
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

    fn tooltip(&self, row: usize, key: &str) -> Option<String> {
        (is_rate(key) && self.row(row).is_some()).then(|| RATE_TIP.to_owned())
    }

    fn cell(&self, row: usize, key: &str, p: &Palette) -> Option<Cell> {
        if let Some(Entry::Group { name, count }) = self.entries.get(row) {
            return group_cell(name, *count, key, p);
        }
        let conn = self.row(row)?;
        let text = if is_rate(key) { self.rate_text(conn, key) } else { text(conn, self.owners, key) };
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
mod tests;
