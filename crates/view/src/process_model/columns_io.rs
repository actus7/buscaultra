//! Texto das colunas Disco, Rede e GPU da aba Processos. Sem dado mostra `—`; a rede
//! sem admin/serviço leva o tooltip `NET_NEEDS_ADMIN`.

use buscaultra_sys::process::Process;

use crate::format;

pub const NO_DATA: &str = "—";
pub const NET_NEEDS_ADMIN: &str = "requer admin/serviço";

/// Taxa de disco do processo, ex.: `1,5 KB/s`.
pub fn disk_text(p: &Process) -> String {
    format!("{}/s", format::size(p.disk_bytes_per_sec))
}

/// Taxa de rede do processo; `—` sem dado (exige admin/serviço).
pub fn net_text(p: &Process) -> String {
    match p.net_bytes_per_sec {
        Some(bytes) => format!("{}/s", format::size(bytes)),
        None => NO_DATA.to_owned(),
    }
}

/// Uso de GPU pelo processo; `—` sem dado. Vírgula decimal, uma casa só abaixo de 10%.
pub fn gpu_text(p: &Process) -> String {
    match p.gpu_percent {
        Some(value) if value < 10.0 => format!("{value:.1}%").replace('.', ","),
        Some(value) => format!("{value:.0}%"),
        None => NO_DATA.to_owned(),
    }
}

/// Memória de GPU do processo; `—` sem dado.
pub fn gpu_memory_text(p: &Process) -> String {
    match p.gpu_memory_bytes {
        Some(bytes) => format::size(bytes),
        None => NO_DATA.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::super::fixtures::process;
    use super::*;

    #[test]
    fn disk_shows_the_rate_per_second() {
        let mut p = process(1, 0, "a.exe");
        assert_eq!(disk_text(&p), "0 B/s");
        p.disk_bytes_per_sec = 1536;
        assert_eq!(disk_text(&p), "1,5 KB/s");
    }

    #[test]
    fn network_without_data_shows_a_dash() {
        let mut p = process(1, 0, "a.exe");
        assert_eq!(net_text(&p), NO_DATA);
        p.net_bytes_per_sec = Some(2048);
        assert_eq!(net_text(&p), "2 KB/s");
    }

    #[test]
    fn gpu_percent_uses_comma_and_one_decimal_only_when_small() {
        let mut p = process(1, 0, "a.exe");
        assert_eq!(gpu_text(&p), NO_DATA);
        p.gpu_percent = Some(3.25);
        assert_eq!(gpu_text(&p), "3,2%");
        p.gpu_percent = Some(42.4);
        assert_eq!(gpu_text(&p), "42%");
    }

    #[test]
    fn gpu_memory_without_data_shows_a_dash() {
        let mut p = process(1, 0, "a.exe");
        assert_eq!(gpu_memory_text(&p), NO_DATA);
        p.gpu_memory_bytes = Some(1024 * 1024);
        assert_eq!(gpu_memory_text(&p), "1 MB");
    }
}
