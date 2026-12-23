//! Sensores lidos pelo serviço (PawnIO) na aba Desempenho: temperatura, núcleos, potência,
//! clock e ventoinhas. Sem serviço, sem driver ou sem leitura, a linha diz o motivo em vez de zero.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver};
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use buscaultra_core::privileged::{DriverState, SensorSnapshot};
use buscaultra_core::protocol::{Request, Response};
use eframe::egui;

use super::fmt;
use crate::service::Service;

/// Intervalo entre consultas com a aba Desempenho aberta.
const EVERY: Duration = Duration::from_secs(2);
/// Espera enquanto a aba está fechada; curta para retomar logo ao voltar.
const IDLE: Duration = Duration::from_millis(250);

/// Pede a fotografia ao serviço. Bloqueante: chamar fora da thread da interface.
/// `None` se o serviço não respondeu ou falou outro protocolo.
fn fetch(service: &mut Service) -> Option<SensorSnapshot> {
    match service.call(Request::SensorSnapshot) {
        Ok(Response::Sensors(snapshot)) => Some(snapshot),
        _ => None,
    }
}

/// Consulta de sensores em segundo plano. Só consulta enquanto `set_open(true)`.
pub struct SensorFeed {
    open: Arc<AtomicBool>,
    replies: Receiver<Option<SensorSnapshot>>,
}

impl SensorFeed {
    pub fn spawn(ctx: egui::Context) -> Self {
        let (tx, replies) = channel();
        let open = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&open);
        thread::Builder::new()
            .name("sensores".into())
            .spawn(move || {
                let mut service = Service::default();
                loop {
                    if !flag.load(Ordering::Relaxed) {
                        thread::sleep(IDLE);
                        continue;
                    }
                    if tx.send(fetch(&mut service)).is_err() {
                        return;
                    }
                    ctx.request_repaint();
                    thread::sleep(EVERY);
                }
            })
            .expect("thread dos sensores");
        Self { open, replies }
    }

    pub fn set_open(&self, open: bool) {
        self.open.store(open, Ordering::Relaxed);
    }

    /// Leitura mais recente chegada desde a última chamada (`Some(None)` = serviço indisponível).
    pub fn latest(&self) -> Option<Option<SensorSnapshot>> {
        self.replies.try_iter().last()
    }
}

/// Linhas (rótulo, valor) da seção de sensores. `None` = serviço indisponível.
pub fn rows(snapshot: Option<&SensorSnapshot>) -> Vec<(&'static str, String)> {
    let Some(snapshot) = snapshot else {
        return vec![("Estado", "Serviço indisponível".into())];
    };
    match snapshot.driver {
        Some(DriverState::Installed) | None => reading_rows(snapshot),
        Some(state) => vec![("Driver PawnIO", driver_text(state).into())],
    }
}

fn reading_rows(snapshot: &SensorSnapshot) -> Vec<(&'static str, String)> {
    vec![
        (
            "Temperatura do processador",
            fmt::opt(snapshot.cpu_temperature_c, celsius),
        ),
        (
            "Núcleos (mín – máx)",
            cores_text(&snapshot.core_temperatures_c),
        ),
        (
            "Potência do processador",
            fmt::opt(snapshot.cpu_power_w, fmt::watts),
        ),
        (
            "Clock aproximado",
            fmt::opt(snapshot.cpu_clock_mhz, fmt::mhz),
        ),
        ("Ventoinhas", fans_text(&snapshot.fan_rpm)),
    ]
}

fn driver_text(state: DriverState) -> &'static str {
    match state {
        DriverState::Missing => "Não instalado (ação em Sistema)",
        DriverState::Blocked => "Bloqueado pelo Windows",
        DriverState::Installed => "Instalado",
    }
}

fn celsius(value: f32) -> String {
    format!("{value:.0} °C")
}

/// Faixa de temperatura dos núcleos lidos, ou `—` sem leitura por núcleo.
fn cores_text(temperatures: &[f32]) -> String {
    if temperatures.is_empty() {
        return fmt::opt(None::<f32>, celsius);
    }
    let (low, high) = temperatures
        .iter()
        .fold((f32::MAX, f32::MIN), |(low, high), t| {
            (low.min(*t), high.max(*t))
        });
    format!("{low:.0} – {high:.0} °C ({} núcleos)", temperatures.len())
}

fn fans_text(rpm: &[u32]) -> String {
    if rpm.is_empty() {
        return fmt::opt(None::<u32>, |v| v.to_string());
    }
    rpm.iter()
        .map(|speed| format!("{speed} RPM"))
        .collect::<Vec<_>>()
        .join(", ")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn value<'a>(rows: &'a [(&'static str, String)], label: &str) -> &'a str {
        rows.iter()
            .find(|(l, _)| *l == label)
            .map(|(_, v)| v.as_str())
            .expect("linha existente")
    }

    #[test]
    fn no_service_says_so_instead_of_showing_zero() {
        let rows = rows(None);
        assert_eq!(rows, vec![("Estado", "Serviço indisponível".to_string())]);
    }

    #[test]
    fn missing_driver_is_reported_without_reading_rows() {
        let snapshot = SensorSnapshot {
            driver: Some(DriverState::Missing),
            ..SensorSnapshot::default()
        };
        let rows = rows(Some(&snapshot));
        assert_eq!(rows.len(), 1);
        assert!(rows[0].1.starts_with("Não instalado"));
    }

    #[test]
    fn installed_driver_without_values_shows_dashes() {
        let snapshot = SensorSnapshot {
            driver: Some(DriverState::Installed),
            ..SensorSnapshot::default()
        };
        let rows = rows(Some(&snapshot));
        assert_eq!(value(&rows, "Temperatura do processador"), "—");
        assert_eq!(value(&rows, "Ventoinhas"), "—");
    }

    #[test]
    fn readings_are_formatted_with_range_and_units() {
        let snapshot = SensorSnapshot {
            driver: Some(DriverState::Installed),
            cpu_temperature_c: Some(61.4),
            core_temperatures_c: vec![50.2, 58.9, 54.0],
            cpu_power_w: Some(12.34),
            cpu_clock_mhz: Some(4300),
            fan_rpm: vec![1200, 931],
        };
        let rows = rows(Some(&snapshot));
        assert_eq!(value(&rows, "Temperatura do processador"), "61 °C");
        assert_eq!(
            value(&rows, "Núcleos (mín – máx)"),
            "50 – 59 °C (3 núcleos)"
        );
        assert_eq!(value(&rows, "Potência do processador"), "12,3 W");
        assert_eq!(value(&rows, "Clock aproximado"), "4,30 GHz");
        assert_eq!(value(&rows, "Ventoinhas"), "1200 RPM, 931 RPM");
    }
}
