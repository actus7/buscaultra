//! Sensores de GPU NVIDIA via NVML, carregado dinamicamente de `System32\nvml.dll`.
//! Sem driver NVIDIA (ou com erro), devolve valores ausentes sem falhar.

use std::ffi::c_void;
use std::sync::OnceLock;

use windows::core::{s, w, PCSTR};
use windows::Win32::Foundation::HMODULE;
use windows::Win32::System::LibraryLoader::{
    GetProcAddress, LoadLibraryExW, LOAD_LIBRARY_SEARCH_SYSTEM32,
};

/// Leituras de uma GPU. `None` = não disponível.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct GpuSensors {
    pub temperature_c: Option<f32>,
    pub power_w: Option<f32>,
}

const NVML_SUCCESS: u32 = 0;
/// `NVML_TEMPERATURE_GPU`: sensor principal do núcleo da GPU.
const NVML_TEMPERATURE_GPU: u32 = 0;
const MILLIWATTS_PER_WATT: f32 = 1000.0;

type InitFn = unsafe extern "system" fn() -> u32;
type HandleByIndexFn = unsafe extern "system" fn(u32, *mut *mut c_void) -> u32;
type TemperatureFn = unsafe extern "system" fn(*mut c_void, u32, *mut u32) -> u32;
type PowerUsageFn = unsafe extern "system" fn(*mut c_void, *mut u32) -> u32;

/// Funções exportadas pelo NVML. A DLL nunca é descarregada (o NVML não tolera isso).
struct Api {
    handle_by_index: HandleByIndexFn,
    temperature: TemperatureFn,
    power_usage: PowerUsageFn,
}

static API: OnceLock<Option<Api>> = OnceLock::new();

/// Lê temperatura e potência da GPU de índice `index` (ordem do NVML).
pub fn read_gpu(index: u32) -> GpuSensors {
    let Some(api) = API.get_or_init(load).as_ref() else {
        return GpuSensors::default();
    };
    let mut device = std::ptr::null_mut();
    // SAFETY: NVML grava em `device` um handle válido ou devolve erro (índice inválido).
    if unsafe { (api.handle_by_index)(index, &mut device) } != NVML_SUCCESS {
        return GpuSensors::default();
    }
    let mut temp = 0u32;
    let mut milliwatts = 0u32;
    // SAFETY: `device` veio de NVML; os ponteiros de saída apontam para variáveis locais.
    let temperature_c = (unsafe { (api.temperature)(device, NVML_TEMPERATURE_GPU, &mut temp) }
        == NVML_SUCCESS)
        .then_some(temp as f32);
    // SAFETY: mesmas condições do bloco acima.
    let power_w = (unsafe { (api.power_usage)(device, &mut milliwatts) } == NVML_SUCCESS)
        .then_some(milliwatts as f32 / MILLIWATTS_PER_WATT);
    GpuSensors {
        temperature_c,
        power_w,
    }
}

fn load() -> Option<Api> {
    // SAFETY: nome fixo e busca restrita a System32 (evita DLL hijacking).
    let lib = unsafe { LoadLibraryExW(w!("nvml.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32) }.ok()?;
    let init: InitFn = symbol(lib, s!("nvmlInit_v2"))?;
    // SAFETY: função exportada pelo NVML sem argumentos.
    if unsafe { init() } != NVML_SUCCESS {
        return None;
    }
    Some(Api {
        handle_by_index: symbol(lib, s!("nvmlDeviceGetHandleByIndex_v2"))?,
        temperature: symbol(lib, s!("nvmlDeviceGetTemperature"))?,
        power_usage: symbol(lib, s!("nvmlDeviceGetPowerUsage"))?,
    })
}

/// Resolve um símbolo e o converte para o ponteiro de função `F` esperado.
fn symbol<F>(lib: HMODULE, name: PCSTR) -> Option<F> {
    // SAFETY: `name` é uma string C terminada em nulo (literal `s!`).
    let proc = unsafe { GetProcAddress(lib, name) }?;
    // SAFETY: `F` é sempre um ponteiro de função com a assinatura documentada pelo NVML;
    // ponteiros de função têm o mesmo tamanho que `FARPROC`.
    Some(unsafe { std::mem::transmute_copy(&proc) })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn invalid_gpu_index_yields_no_values() {
        // Índice impossível: com ou sem NVML instalado, nenhum valor deve aparecer.
        assert_eq!(read_gpu(u32::MAX), GpuSensors::default());
    }
}
