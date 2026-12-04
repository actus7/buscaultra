//! Detalhes de disco físico (temperatura e saúde) a partir do log de saúde NVMe.
//!
//! Só a interpretação do log está pronta. A leitura do dispositivo (IOCTL
//! sobre `\\.\PhysicalDriveN`, com a allowlist de drivers) ainda não está
//! ligada: `details` responde `Unsupported` até lá.

// ponytail: IOCTL de SMART/NVMe pendente; ver contrato REDE-DISCO.
use buscaultra_core::privileged::{ActionError, ActionErrorKind, DiskDetails};

/// Tamanho do log de saúde NVMe (log page 0x02).
const NVME_HEALTH_LEN: usize = 512;
const KELVIN_OFFSET: f32 = 273.0;

/// Temperatura (°C) e saúde de um log NVMe. `None` se o log for curto ou a
/// temperatura não vier preenchida (valor 0 = não informado).
#[allow(dead_code)] // ponytail: usado quando details() ler o log.
pub fn parse_nvme_health(log: &[u8]) -> Option<(Option<f32>, Option<String>)> {
    if log.len() < NVME_HEALTH_LEN {
        return None;
    }
    let critical_warning = log[0];
    let kelvin = u16::from_le_bytes([log[1], log[2]]);
    let temperature = (kelvin != 0).then(|| f32::from(kelvin) - KELVIN_OFFSET);
    let health = if critical_warning == 0 {
        "Saudável"
    } else {
        "Alerta do controlador"
    };
    Some((temperature, Some(health.to_string())))
}

#[allow(dead_code)] // ponytail: ligado pelo despacho de ops.rs (SERVICO-SEGURANCA).
pub fn details(_index: u32) -> Result<DiskDetails, ActionError> {
    Err(ActionError::new(
        ActionErrorKind::Unsupported,
        "Detalhes do disco ainda não disponíveis neste serviço.",
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn log(critical: u8, kelvin: u16) -> Vec<u8> {
        let mut bytes = vec![0u8; NVME_HEALTH_LEN];
        bytes[0] = critical;
        bytes[1..3].copy_from_slice(&kelvin.to_le_bytes());
        bytes
    }

    #[test]
    fn converts_kelvin_to_celsius_and_reports_healthy_without_warnings() {
        let parsed = parse_nvme_health(&log(0, 313)).unwrap();
        assert_eq!(parsed, (Some(40.0), Some("Saudável".to_string())));
    }

    #[test]
    fn zero_temperature_is_absent_and_warnings_flag_the_controller() {
        let parsed = parse_nvme_health(&log(4, 0)).unwrap();
        assert_eq!(parsed.0, None);
        assert_eq!(parsed.1.as_deref(), Some("Alerta do controlador"));
    }

    #[test]
    fn short_log_is_rejected() {
        assert_eq!(parse_nvme_health(&[0u8; 100]), None);
    }
}
