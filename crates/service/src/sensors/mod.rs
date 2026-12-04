//! Leituras de sensores de CPU/placa feitas pelo serviço via PawnIO.
//! Sem driver, todos os campos ficam `None` (sem erro).

#[allow(dead_code)] // ponytail: ligado quando a leitura PawnIO for portada
pub mod fans;

use buscaultra_core::privileged::SensorSnapshot;

use crate::driver;

/// Fotografia dos sensores. Só informa o estado do driver até o protocolo PawnIO ser portado.
#[allow(dead_code)] // ponytail: ligado quando ops.rs despachar SensorSnapshot
pub fn sensor_snapshot() -> SensorSnapshot {
    // ponytail: leitura via módulos PawnIO (MSR/SMU/LpcIO) pendente; add quando o driver real for testado.
    SensorSnapshot {
        driver: Some(driver::status().state),
        ..SensorSnapshot::default()
    }
}
