//! Discos físicos: modelo, tipo, capacidade, volumes, atividade e temperatura (allowlist). TIME DISCO-REDE.
//!
//! Regras: consultas só em disco ligado (`GetDevicePowerState`); temperatura só nos drivers
//! da Microsoft (`stornvme`, `storahci`, `atapi`) e nunca em HDD, cuja consulta acordaria o motor.

mod discovery;
mod win;

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use discovery::Found;

/// Reconsulta quais discos existem e em quais volumes estão (barato, sem tocar a mídia).
const RESCAN_EVERY: Duration = Duration::from_secs(15);
/// O sensor responde a cada consulta e a temperatura muda devagar.
const TEMPERATURE_EVERY: Duration = Duration::from_secs(5);
/// Contadores de tempo do Windows vêm em unidades de 100 ns.
const UNITS_PER_SEC: f64 = 10_000_000.0;
const UNITS_PER_MS: f64 = 10_000.0;
const PERCENT: f64 = 100.0;
/// Drivers da Microsoft que atendem a consulta de temperatura sem travar.
const TEMPERATURE_DRIVERS: [&str; 3] = ["stornvme", "storahci", "atapi"];
/// `STORAGE_BUS_TYPE`: ATA, SATA e NVMe.
const BUS_ATA: u32 = 3;
const BUS_SATA: u32 = 11;
const BUS_NVME: u32 = 17;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum DiskKind {
    #[default]
    Unknown,
    Hdd,
    Ssd,
    Nvme,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Disk {
    /// Número do disco físico (PhysicalDriveN).
    pub number: u32,
    pub model: String,
    pub kind: DiskKind,
    pub capacity_bytes: u64,
    /// Letras dos volumes montados, ex.: `C:`.
    pub volumes: Vec<String>,
    /// Ocupação do disco, 0.0..=100.0.
    pub active_percent: f32,
    pub read_bytes_per_sec: u64,
    pub write_bytes_per_sec: u64,
    pub response_ms: Option<f32>,
    /// Só para drivers da allowlist (stornvme/storahci/atapi). `None` = não consultado.
    pub temperature_c: Option<f32>,
    /// Saúde informada pelo próprio disco, com as mesmas restrições da temperatura.
    pub health: Option<String>,
    /// Em spin-down: não foi consultado para não acordar o disco.
    pub spun_down: bool,
}

/// Barramento, como importa para a classificação e para a temperatura.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum Bus {
    /// ATA ou SATA.
    Sata,
    Nvme,
    #[default]
    Other,
}

/// Identidade estática: lida uma vez, quando o disco está ligado.
#[derive(Debug, Clone, Default, PartialEq)]
struct Identity {
    model: String,
    bus: Bus,
    kind: DiskKind,
    capacity_bytes: u64,
}

/// Contadores acumulados de `IOCTL_DISK_PERFORMANCE`; tempos em unidades de 100 ns.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Counters {
    pub query_time: i64,
    pub bytes_read: i64,
    pub bytes_written: i64,
    pub idle_time: i64,
    pub read_time: i64,
    pub write_time: i64,
    pub read_count: u32,
    pub write_count: u32,
}

/// Atividade entre duas leituras.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
struct Activity {
    active_percent: f32,
    read_bytes_per_sec: u64,
    write_bytes_per_sec: u64,
    response_ms: f32,
}

/// Barramento a partir do código de `STORAGE_BUS_TYPE`.
pub(crate) fn bus_from_code(code: u32) -> Bus {
    match code {
        BUS_ATA | BUS_SATA => Bus::Sata,
        BUS_NVME => Bus::Nvme,
        _ => Bus::Other,
    }
}

/// NVMe é sempre NVMe; nos demais, a penalidade de busca separa HDD de SSD.
pub(crate) fn classify(bus: Bus, seek_penalty: Option<bool>) -> DiskKind {
    match (bus, seek_penalty) {
        (Bus::Nvme, _) => DiskKind::Nvme,
        (_, Some(true)) => DiskKind::Hdd,
        (_, Some(false)) => DiskKind::Ssd,
        (_, None) => DiskKind::Unknown,
    }
}

/// Nome do modelo: o produto, com o fabricante na frente quando ele não está no começo.
pub(crate) fn model_name(vendor: &str, product: &str) -> String {
    let (vendor, product) = (vendor.trim(), product.trim());
    if vendor.is_empty() || product.starts_with(vendor) {
        product.to_owned()
    } else {
        format!("{vendor} {product}")
    }
}

/// Só drivers da allowlist, e só em barramento que eles atendem.
pub(crate) fn temperature_allowed(bus: Bus, controller: Option<&str>) -> bool {
    bus != Bus::Other
        && controller.is_some_and(|name| {
            TEMPERATURE_DRIVERS
                .iter()
                .any(|driver| name.eq_ignore_ascii_case(driver))
        })
}

/// Texto da saúde a partir do log NVMe (página 0x02): byte 0 = alertas, byte 5 = desgaste em %.
fn nvme_health(log: &[u8]) -> Option<String> {
    let (&warning, &worn) = (log.first()?, log.get(5)?);
    let state = if warning == 0 { "Saudável" } else { "Alerta do controlador" };
    Some(format!("{state} (desgaste {worn}%)"))
}

/// Atividade entre duas leituras. `None` quando o tempo não avançou ou um contador recuou
/// (disco trocado, reativado ou contador reiniciado): a nova leitura vira a base.
fn activity_between(prev: &Counters, now: &Counters) -> Option<Activity> {
    let elapsed = now.query_time.checked_sub(prev.query_time).filter(|e| *e > 0)? as f64;
    let bytes_read = advance(prev.bytes_read, now.bytes_read)?;
    let bytes_written = advance(prev.bytes_written, now.bytes_written)?;
    let idle = advance(prev.idle_time, now.idle_time)?;
    let io_time = advance(prev.read_time, now.read_time)?
        .checked_add(advance(prev.write_time, now.write_time)?)?;
    let transfers = u64::from(now.read_count.wrapping_sub(prev.read_count))
        + u64::from(now.write_count.wrapping_sub(prev.write_count));
    Some(Activity {
        active_percent: ((1.0 - idle as f64 / elapsed) * PERCENT).clamp(0.0, PERCENT) as f32,
        read_bytes_per_sec: per_second(bytes_read, elapsed),
        write_bytes_per_sec: per_second(bytes_written, elapsed),
        response_ms: if transfers == 0 {
            0.0
        } else {
            (io_time as f64 / transfers as f64 / UNITS_PER_MS) as f32
        },
    })
}

/// Diferença de um contador acumulado; recuo vira `None`.
fn advance(prev: i64, now: i64) -> Option<i64> {
    now.checked_sub(prev).filter(|delta| *delta >= 0)
}

fn per_second(delta: i64, elapsed_units: f64) -> u64 {
    // `as` satura e converte NaN em 0, então nunca quebra.
    (delta as f64 * UNITS_PER_SEC / elapsed_units) as u64
}

/// Estado de um disco entre amostras.
#[derive(Default)]
struct DiskState {
    number: u32,
    path: String,
    controller: Option<String>,
    volumes: Vec<String>,
    identity: Option<Identity>,
    prev: Option<Counters>,
    temperature: Option<f32>,
    health: Option<String>,
    temperature_at: Option<Instant>,
}

impl DiskState {
    fn sample(&mut self, now: Instant) -> Option<Disk> {
        let handle = win::open(&self.path).ok()?;
        if !win::is_working(&handle) {
            // Em spin-down nada é consultado; a próxima taxa não cruza a pausa.
            self.prev = None;
            self.temperature = None;
            return Some(self.snapshot(None, true));
        }
        if self.identity.is_none() {
            self.identity = Some(win::identity(&handle, self.number));
        }
        let activity = match win::counters(&handle) {
            Ok(counters) => self.advance(counters),
            Err(code) => {
                win::report("contadores", code);
                None
            }
        };
        if self.temperature_due(now) {
            self.temperature = win::temperature(&handle);
            self.health = match self.identity.as_ref().map(|i| i.bus) {
                Some(Bus::Nvme) => win::nvme_health_log(&handle).and_then(|log| nvme_health(&log)),
                _ => win::predicts_failure(&handle).map(|fails| if fails { "Falha prevista" } else { "Saudável" }.to_owned()),
            };
            self.temperature_at = Some(now);
        }
        Some(self.snapshot(activity, false))
    }

    fn advance(&mut self, counters: Counters) -> Option<Activity> {
        let activity = self
            .prev
            .as_ref()
            .and_then(|prev| activity_between(prev, &counters));
        self.prev = Some(counters);
        activity
    }

    fn temperature_due(&self, now: Instant) -> bool {
        let Some(identity) = &self.identity else {
            return false;
        };
        // Só SSD/NVMe: HDD ou tipo desconhecido (penalidade de busca falhou) podem ser HDD, e a
        // consulta acordaria o motor. ponytail: add when houver HDD que precise.
        matches!(identity.kind, DiskKind::Ssd | DiskKind::Nvme)
            && temperature_allowed(identity.bus, self.controller.as_deref())
            && self
                .temperature_at
                .is_none_or(|at| now.duration_since(at) > TEMPERATURE_EVERY)
    }

    fn snapshot(&self, activity: Option<Activity>, spun_down: bool) -> Disk {
        let identity = self.identity.clone().unwrap_or_default();
        let measured = activity.unwrap_or_default();
        Disk {
            number: self.number,
            model: identity.model,
            kind: identity.kind,
            capacity_bytes: identity.capacity_bytes,
            volumes: self.volumes.clone(),
            active_percent: measured.active_percent,
            read_bytes_per_sec: measured.read_bytes_per_sec,
            write_bytes_per_sec: measured.write_bytes_per_sec,
            response_ms: activity.map(|a| a.response_ms),
            temperature_c: self.temperature,
            health: self.health.clone(),
            spun_down,
        }
    }
}

/// Coletor dos discos físicos: enumeração a cada 15 s, amostra a cada chamada.
#[derive(Default)]
pub struct DiskCollector {
    disks: BTreeMap<u32, DiskState>,
    scanned_at: Option<Instant>,
}

impl DiskCollector {
    pub fn sample(&mut self) -> Vec<Disk> {
        let now = Instant::now();
        if self
            .scanned_at
            .is_none_or(|at| now.duration_since(at) > RESCAN_EVERY)
        {
            self.rescan(now);
        }
        self.disks
            .values_mut()
            .filter_map(|state| state.sample(now))
            .collect()
    }

    fn rescan(&mut self, now: Instant) {
        self.scanned_at = Some(now);
        let mut volumes = win::volume_map();
        let mut next = BTreeMap::new();
        for found in discovery::disks() {
            let Found {
                number,
                path,
                controller,
            } = found;
            let mut state = self.disks.remove(&number).unwrap_or_else(|| DiskState {
                number,
                ..DiskState::default()
            });
            state.path = path;
            state.controller = controller;
            state.volumes = volumes.remove(&number).unwrap_or_default();
            next.insert(number, state);
        }
        self.disks = next;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn counters(query_time: i64, bytes_read: i64, idle: i64) -> Counters {
        Counters {
            query_time,
            bytes_read,
            idle_time: idle,
            ..Counters::default()
        }
    }

    #[test]
    fn nvme_bus_is_nvme_whatever_the_seek_penalty() {
        assert_eq!(classify(Bus::Nvme, Some(true)), DiskKind::Nvme);
        assert_eq!(classify(Bus::Nvme, None), DiskKind::Nvme);
    }

    #[test]
    fn nvme_log_reports_wear_and_controller_warnings() {
        let mut log = [0u8; 512];
        log[5] = 7;
        assert_eq!(nvme_health(&log).as_deref(), Some("Saudável (desgaste 7%)"));
        log[0] = 4;
        assert_eq!(nvme_health(&log).as_deref(), Some("Alerta do controlador (desgaste 7%)"));
        assert_eq!(nvme_health(&[0; 3]), None);
    }

    #[test]
    #[ignore = "mede o disco real; rodar manualmente"]
    fn print_health_of_the_real_disks() {
        for d in DiskCollector::default().sample() {
            println!("{} {} {:?} {:?} {:?}", d.number, d.model, d.kind, d.temperature_c, d.health);
        }
    }

    #[test]
    fn seek_penalty_tells_hdd_from_ssd_on_sata() {
        assert_eq!(classify(Bus::Sata, Some(true)), DiskKind::Hdd);
        assert_eq!(classify(Bus::Sata, Some(false)), DiskKind::Ssd);
        assert_eq!(classify(Bus::Sata, None), DiskKind::Unknown);
    }

    #[test]
    fn bus_codes_map_to_sata_nvme_and_other() {
        assert_eq!(bus_from_code(BUS_NVME), Bus::Nvme);
        assert_eq!(bus_from_code(BUS_SATA), Bus::Sata);
        assert_eq!(bus_from_code(BUS_ATA), Bus::Sata);
        assert_eq!(bus_from_code(7), Bus::Other);
    }

    #[test]
    fn model_puts_vendor_in_front_only_when_product_lacks_it() {
        assert_eq!(model_name("Samsung", "SSD 980 PRO"), "Samsung SSD 980 PRO");
        assert_eq!(model_name("ATA", "ATA WDC WD10"), "ATA WDC WD10");
        assert_eq!(model_name("", " SSD 870 "), "SSD 870");
    }

    #[test]
    fn temperature_only_from_microsofts_storage_drivers() {
        assert!(temperature_allowed(Bus::Nvme, Some("stornvme")));
        assert!(temperature_allowed(Bus::Sata, Some("storahci")));
        assert!(temperature_allowed(Bus::Sata, Some("ATAPI")));
        assert!(!temperature_allowed(Bus::Sata, Some("iaStorAC")));
        assert!(!temperature_allowed(Bus::Nvme, None));
        assert!(!temperature_allowed(Bus::Other, Some("stornvme")));
    }

    #[test]
    fn rates_come_from_the_delta_over_the_elapsed_time() {
        let prev = Counters {
            bytes_read: 1_000,
            bytes_written: 0,
            read_count: 10,
            ..counters(0, 1_000, 0)
        };
        let now = Counters {
            query_time: 10_000_000,
            bytes_read: 1_000_000 + 1_000,
            bytes_written: 500_000,
            idle_time: 2_500_000,
            read_time: 50_000,
            read_count: 20,
            ..Counters::default()
        };
        let activity = activity_between(&prev, &now).expect("taxa");
        assert_eq!(activity.read_bytes_per_sec, 1_000_000);
        assert_eq!(activity.write_bytes_per_sec, 500_000);
        assert!((activity.active_percent - 75.0).abs() < 0.01);
        // 50_000 unidades (5 ms) em 10 transferências: 0,5 ms cada.
        assert!((activity.response_ms - 0.5).abs() < 0.001);
    }

    #[test]
    fn counter_that_recedes_or_time_that_stands_still_gives_no_rate() {
        let base = counters(10_000_000, 5_000, 0);
        assert!(activity_between(&base, &counters(10_000_000, 9_000, 0)).is_none());
        assert!(activity_between(&base, &counters(20_000_000, 4_000, 0)).is_none());
    }

    #[test]
    fn idle_beyond_elapsed_clamps_activity_to_zero() {
        let prev = counters(0, 0, 0);
        let now = counters(10_000_000, 0, 20_000_000);
        let activity = activity_between(&prev, &now).expect("taxa");
        assert_eq!(activity.active_percent, 0.0);
        assert_eq!(activity.response_ms, 0.0);
    }
}
