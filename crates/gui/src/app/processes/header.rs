//! Cabeçalho da aba Processos: CPU, memória, disco e rede em cartões de `page_header`.
//! Uso do sistema vem do último snapshot; disco e rede somam os processos (uma vez por amostra).

use buscaultra_sys::process::Process;
use buscaultra_sys::snapshot::Snapshot;
use buscaultra_view::format;
use eframe::egui;

use super::columns::percent;
use crate::theme::Tone;
use crate::widgets::{page_header, Metric};

/// Acima deste percentual o cartão ganha cor de alerta.
const ALERT_PERCENT: f32 = 80.0;
/// Texto do cartão de rede quando não há medição (o motivo aparece no aviso e no tooltip).
const NET_UNAVAILABLE: &str = "sem medição, veja o aviso";

/// Somas dos processos que já vêm da amostra (disco e rede por segundo).
#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct Io {
    pub disk_bytes_per_sec: u64,
    /// `None` quando nenhum processo tem medição de rede.
    pub net_bytes_per_sec: Option<u64>,
}

pub(super) fn io_totals(procs: &[Process]) -> Io {
    let net_known = procs.iter().any(|p| p.net_bytes_per_sec.is_some());
    Io {
        disk_bytes_per_sec: procs.iter().map(|p| p.disk_bytes_per_sec).fold(0, u64::saturating_add),
        net_bytes_per_sec: net_known.then(|| procs.iter().filter_map(|p| p.net_bytes_per_sec).fold(0, u64::saturating_add)),
    }
}

/// Cor do cartão: alerta acima de `ALERT_PERCENT`, neutra no resto.
pub(super) fn alert_tone(percent: f32) -> Tone {
    if percent > ALERT_PERCENT {
        Tone::Danger
    } else {
        Tone::Neutral
    }
}

/// Desenha o cabeçalho. `snap` dá CPU e memória do sistema; `io` dá disco e rede.
pub(super) fn show(ui: &mut egui::Ui, snap: &Snapshot, io: &Io, net_reason: Option<&str>, processes: usize) {
    let cpu = snap.cpu.total_percent;
    let memory = snap.memory.load_percent.min(100) as f32;
    let cpu_text = percent(cpu);
    let memory_text = percent(memory);
    let disk_text = format!("{}/s", format::size(io.disk_bytes_per_sec));
    let net_text = io.net_bytes_per_sec.map_or_else(|| "—".to_owned(), |b| format!("{}/s", format::size(b)));
    let used = snap.memory.total_bytes.saturating_sub(snap.memory.available_bytes);
    let memory_sub = format!("{} de {} em uso", format::size(used), format::size(snap.memory.total_bytes));
    let net_sub = if net_reason.is_some() { NET_UNAVAILABLE } else { "envio e recebimento" };
    let metrics = [
        Metric { title: "CPU", value: &cpu_text, sub: None, tone: alert_tone(cpu), spark: None },
        Metric { title: "Memória", value: &memory_text, sub: Some(&memory_sub), tone: alert_tone(memory), spark: None },
        Metric { title: "Disco", value: &disk_text, sub: Some("leitura e escrita"), tone: Tone::Neutral, spark: None },
        Metric { title: "Rede", value: &net_text, sub: Some(net_sub), tone: Tone::Neutral, spark: None },
    ];
    let subtitle = format!("{} processos ativos", format::count(processes));
    page_header(ui, "Processos", &subtitle, &metrics);
}

#[cfg(test)]
mod tests {
    use super::*;
    use buscaultra_sys::process::ProcessKey;
    use std::sync::Arc;

    fn with_net(pid: u32, disk: u64, net: Option<u64>) -> Process {
        let mut p = Process {
            key: ProcessKey { pid, birth: 1 },
            parent_pid: 0,
            name: Arc::from("x.exe"),
            session_id: 1,
            user: None,
            system: false,
            has_window: false,
            cpu_percent: 0.0,
            cpu_time_ms: 0,
            private_bytes: 0,
            working_set_bytes: 0,
            threads: 1,
            handles: 1,
            disk_total_bytes: 0,
            disk_bytes_per_sec: 0,
            net_bytes_per_sec: None,
            gpu_percent: None,
            gpu_memory_bytes: None,
        };
        p.disk_bytes_per_sec = disk;
        p.net_bytes_per_sec = net;
        p
    }

    #[test]
    fn io_sums_disk_and_net_of_all_processes() {
        let procs = [with_net(1, 10, Some(5)), with_net(2, 20, Some(7))];
        assert_eq!(io_totals(&procs), Io { disk_bytes_per_sec: 30, net_bytes_per_sec: Some(12) });
    }

    #[test]
    fn net_total_is_none_without_any_measurement() {
        let procs = [with_net(1, 10, None), with_net(2, 20, None)];
        assert_eq!(io_totals(&procs), Io { disk_bytes_per_sec: 30, net_bytes_per_sec: None });
    }

    #[test]
    fn alert_starts_only_above_eighty_percent() {
        assert_eq!(alert_tone(80.0), Tone::Neutral);
        assert_eq!(alert_tone(80.5), Tone::Danger);
        assert_eq!(alert_tone(0.0), Tone::Neutral);
    }
}
