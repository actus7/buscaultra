//! Detalhes de um disco físico (modelo, temperatura e saúde), pela mesma coleta da aba Desempenho.

use buscaultra_core::privileged::{ActionError, ActionErrorKind, DiskDetails};
use buscaultra_sys::hardware::disk::DiskCollector;

pub fn details(index: u32) -> Result<DiskDetails, ActionError> {
    DiskCollector::default()
        .sample()
        .into_iter()
        .find(|disk| disk.number == index)
        .map(|disk| DiskDetails { index, model: disk.model, temperature_c: disk.temperature_c, health: disk.health })
        .ok_or_else(|| ActionError::new(ActionErrorKind::NotFound, "Disco não encontrado."))
}
