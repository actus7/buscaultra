//! Prioridade de CPU, de I/O e de memória, e modo eficiência (EcoQoS).

use std::mem::size_of;

use windows::Win32::System::Threading::{
    GetPriorityClass, IDLE_PRIORITY_CLASS, MEMORY_PRIORITY, MEMORY_PRIORITY_INFORMATION,
    NORMAL_PRIORITY_CLASS, PROCESS_CREATION_FLAGS, PROCESS_POWER_THROTTLING_CURRENT_VERSION,
    PROCESS_POWER_THROTTLING_EXECUTION_SPEED, PROCESS_POWER_THROTTLING_STATE,
    PROCESS_SET_INFORMATION, ProcessMemoryPriority, ProcessPowerThrottling, SetPriorityClass,
    SetProcessInformation,
};

use super::guard::open_checked;
use super::nt;
use super::win::os_error;
use crate::error::SysError;
use crate::process::priority::flags_of;
use crate::process::{IoPriority, MemoryPriority, PriorityClass, ProcessKey};

/// Maior prioridade de memória aceita (faixa de 0 a 7).
const MAX_MEMORY_PRIORITY: u8 = 7;

/// Valor de `ProcessIoPriority`: 0 muito baixa, 1 baixa, 2 normal.
fn io_hint(priority: IoPriority) -> u32 {
    match priority {
        IoPriority::VeryLow => 0,
        IoPriority::Low => 1,
        IoPriority::Normal => 2,
    }
}

pub fn set_priority(key: ProcessKey, class: PriorityClass) -> Result<(), SysError> {
    let handle = open_checked(key, PROCESS_SET_INFORMATION.0)?;
    unsafe { SetPriorityClass(handle.raw(), PROCESS_CREATION_FLAGS(flags_of(class))) }
        .map_err(|error| os_error("SetPriorityClass", error))
}

pub fn set_io_priority(key: ProcessKey, priority: IoPriority) -> Result<(), SysError> {
    let handle = open_checked(key, PROCESS_SET_INFORMATION.0)?;
    let hint = io_hint(priority);
    let status = unsafe {
        nt::NtSetInformationProcess(
            handle.raw(),
            nt::PROCESS_IO_PRIORITY,
            (&hint as *const u32).cast(),
            size_of::<u32>() as u32,
        )
    };
    nt::check(status, "NtSetInformationProcess")
}

pub fn set_memory_priority(key: ProcessKey, priority: MemoryPriority) -> Result<(), SysError> {
    if priority.0 > MAX_MEMORY_PRIORITY {
        eprintln!("prioridade de memória fora de 0..=7: {}", priority.0);
        return Err(SysError::Failed);
    }
    let handle = open_checked(key, PROCESS_SET_INFORMATION.0)?;
    let info = MEMORY_PRIORITY_INFORMATION {
        MemoryPriority: MEMORY_PRIORITY(u32::from(priority.0)),
    };
    unsafe {
        SetProcessInformation(
            handle.raw(),
            ProcessMemoryPriority,
            (&info as *const MEMORY_PRIORITY_INFORMATION).cast(),
            size_of::<MEMORY_PRIORITY_INFORMATION>() as u32,
        )
    }
    .map_err(|error| os_error("SetProcessInformation", error))
}

/// Modo eficiência como o Gerenciador de Tarefas: EcoQoS, e prioridade ociosa ao ligar.
/// Ao desligar, devolve o QoS ao Windows e volta à prioridade normal se ainda estiver ociosa.
pub fn set_efficiency(key: ProcessKey, enabled: bool) -> Result<(), SysError> {
    let handle = open_checked(key, PROCESS_SET_INFORMATION.0)?;
    let mask = if enabled {
        PROCESS_POWER_THROTTLING_EXECUTION_SPEED
    } else {
        0
    };
    let state = PROCESS_POWER_THROTTLING_STATE {
        Version: PROCESS_POWER_THROTTLING_CURRENT_VERSION,
        ControlMask: mask,
        StateMask: mask,
    };
    unsafe {
        SetProcessInformation(
            handle.raw(),
            ProcessPowerThrottling,
            (&state as *const PROCESS_POWER_THROTTLING_STATE).cast(),
            size_of::<PROCESS_POWER_THROTTLING_STATE>() as u32,
        )
    }
    .map_err(|error| os_error("SetProcessInformation", error))?;
    if enabled {
        return unsafe { SetPriorityClass(handle.raw(), IDLE_PRIORITY_CLASS) }
            .map_err(|error| os_error("SetPriorityClass", error));
    }
    if unsafe { GetPriorityClass(handle.raw()) } == IDLE_PRIORITY_CLASS.0 {
        return unsafe { SetPriorityClass(handle.raw(), NORMAL_PRIORITY_CLASS) }
            .map_err(|error| os_error("SetPriorityClass", error));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn io_hint_matches_process_io_priority_values() {
        assert_eq!(io_hint(IoPriority::VeryLow), 0);
        assert_eq!(io_hint(IoPriority::Low), 1);
        assert_eq!(io_hint(IoPriority::Normal), 2);
    }

    #[test]
    fn memory_priority_out_of_range_is_refused_before_opening() {
        let key = ProcessKey { pid: 999_999, birth: 1 };
        assert_eq!(
            set_memory_priority(key, MemoryPriority(8)),
            Err(SysError::Failed)
        );
    }
}
