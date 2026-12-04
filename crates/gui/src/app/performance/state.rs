//! Estado da aba Desempenho: séries de 60 s por dispositivo e o dispositivo selecionado.
//! Vive no `App`; a barra lateral é montada uma vez por snapshot novo, não a cada quadro.

use std::sync::Arc;

use buscaultra_sys::snapshot::Snapshot;
use buscaultra_view::series::Series;

use buscaultra_core::privileged::SensorSnapshot;

use super::device::{Device, Entry};
use super::{fmt, window};

/// 60 amostras a 1 Hz = 60 s de histórico.
pub const HISTORY_LEN: usize = 60;
/// Amostra de lacuna: `NaN` não entra no gráfico e interrompe a linha.
const GAP: f32 = f32::NAN;

pub struct PerfState {
    pub selected: Device,
    /// Barra lateral do último snapshot novo.
    pub entries: Vec<Entry>,
    last: Option<Arc<Snapshot>>,
    cpu: Series<f32>,
    memory: Series<f32>,
    disks: Vec<Series<f32>>,
    nets: Vec<Series<f32>>,
    gpus: Vec<Series<f32>>,
    /// Última leitura de sensores do serviço; `None` = indisponível ou ainda não pedida.
    sensors: Option<SensorSnapshot>,
}

impl PerfState {
    pub fn new(selected: Device) -> Self {
        Self {
            selected,
            entries: Vec::new(),
            last: None,
            cpu: Series::new(HISTORY_LEN),
            memory: Series::new(HISTORY_LEN),
            disks: Vec::new(),
            nets: Vec::new(),
            gpus: Vec::new(),
            sensors: None,
        }
    }

    pub fn sensors(&self) -> Option<&SensorSnapshot> {
        self.sensors.as_ref()
    }

    pub fn set_sensors(&mut self, sensors: Option<SensorSnapshot>) {
        self.sensors = sensors;
    }

    /// Marca a lacuna ao sair da aba: o histórico fica, mas a linha não liga o antes ao depois da pausa.
    pub fn mark_gap(&mut self) {
        self.cpu.push(GAP);
        self.memory.push(GAP);
        for series in self
            .disks
            .iter_mut()
            .chain(&mut self.nets)
            .chain(&mut self.gpus)
        {
            series.push(GAP);
        }
    }

    /// Acrescenta uma amostra. Devolve `false` se for o mesmo snapshot do quadro anterior.
    pub fn ingest(&mut self, snap: &Arc<Snapshot>) -> bool {
        if self
            .last
            .as_ref()
            .is_some_and(|last| Arc::ptr_eq(last, snap))
        {
            return false;
        }
        self.last = Some(Arc::clone(snap));
        self.cpu.push(snap.cpu.total_percent);
        self.memory.push(snap.memory.load_percent as f32);
        let Some(hw) = snap.hardware.as_deref() else {
            return true;
        };
        push_each(&mut self.disks, hw.disks.iter().map(|d| d.active_percent));
        push_each(
            &mut self.nets,
            hw.nets
                .iter()
                .map(|n| (n.sent_bytes_per_sec + n.received_bytes_per_sec) as f32),
        );
        push_each(&mut self.gpus, hw.gpus.iter().map(|g| g.busy_percent));
        true
    }

    /// Pico e média de 60 s do dispositivo, em texto para copiar. `None` sem histórico.
    pub fn summary_text(&self, device: Device) -> Option<String> {
        let format: fn(f32) -> String = match device {
            Device::Net(_) => |v| fmt::rate(v as u64),
            _ => fmt::percent,
        };
        window::summary(self.series(device), format)
    }

    /// Histórico do dispositivo, quando ele tem um (bateria e NPU não têm gráfico).
    pub fn series(&self, device: Device) -> Option<&Series<f32>> {
        match device {
            Device::Cpu => Some(&self.cpu),
            Device::Memory => Some(&self.memory),
            Device::Disk(i) => self.disks.get(i),
            Device::Net(i) => self.nets.get(i),
            Device::Gpu(i) => self.gpus.get(i),
            Device::Npu(_) | Device::Battery => None,
        }
    }
}

/// Empurra um valor por dispositivo. Se a quantidade muda (um disco USB saiu, por exemplo), o
/// histórico recomeça: a posição não identifica o dispositivo, então não se herda o de outro.
// ponytail: índice por posição; chave estável (número do disco) quando o histórico precisar sobreviver.
fn push_each(all: &mut Vec<Series<f32>>, values: impl ExactSizeIterator<Item = f32>) {
    if all.len() != values.len() {
        all.clear();
        all.resize_with(values.len(), || Series::new(HISTORY_LEN));
    }
    for (series, value) in all.iter_mut().zip(values) {
        series.push(value);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn same_snapshot_twice_is_pushed_once() {
        let mut state = PerfState::new(Device::Cpu);
        let snap = Arc::new(Snapshot {
            cpu: Default::default(),
            memory: buscaultra_sys::snapshot::memory_usage(100, 50, 50),
            roster: buscaultra_sys::snapshot::Roster::NotCollected,
            hardware: None,
        });
        state.ingest(&snap);
        state.ingest(&snap);
        assert_eq!(state.series(Device::Cpu).map(Series::len), Some(1));
    }

    #[test]
    fn devices_without_hardware_have_no_series_entry() {
        let state = PerfState::new(Device::Battery);
        assert!(state.series(Device::Disk(0)).is_none());
        assert!(state.series(Device::Battery).is_none());
    }

    #[test]
    fn leaving_the_tab_keeps_history_and_marks_a_gap() {
        let mut state = PerfState::new(Device::Cpu);
        let snap = Arc::new(Snapshot {
            cpu: Default::default(),
            memory: buscaultra_sys::snapshot::memory_usage(100, 50, 50),
            roster: buscaultra_sys::snapshot::Roster::NotCollected,
            hardware: None,
        });
        state.ingest(&snap);
        state.mark_gap();
        let cpu = state.series(Device::Cpu).expect("cpu series");
        assert_eq!(cpu.len(), 2);
        let values: Vec<f32> = cpu.iter().collect();
        assert!(values[1].is_nan());
        assert_eq!(state.selected, Device::Cpu);
    }

    #[test]
    fn history_restarts_when_the_device_count_changes() {
        let mut all = Vec::new();
        push_each(&mut all, [1.0, 2.0].into_iter());
        push_each(&mut all, [3.0].into_iter());
        assert_eq!(all.len(), 1);
        assert_eq!(all[0].len(), 1);
    }
}
