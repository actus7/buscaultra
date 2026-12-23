//! Dispositivo PawnIO: carga de módulo verificado e chamadas de função por IOCTL.
//! Só leitura de hardware. Nada aqui instala ou inicia o driver.

use std::ffi::c_void;
use std::ptr;

use windows_sys::Win32::Foundation::{CloseHandle, GetLastError, HANDLE, INVALID_HANDLE_VALUE};
use windows_sys::Win32::Storage::FileSystem::{
    CreateFileW, FILE_ATTRIBUTE_NORMAL, FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE,
    OPEN_EXISTING,
};
use windows_sys::Win32::System::IO::DeviceIoControl;

use super::modules::{Module, ModuleError};

/// Caminho global do dispositivo criado pelo driver.
const DEVICE: &str = r"\\?\GLOBALROOT\Device\PawnIO";
/// Código de controle de carga do módulo (dispositivo 41394, função 0x821).
const IOCTL_LOAD: u32 = (41394 << 16) | (0x821 << 2);
/// Código de controle de execução de função (dispositivo 41394, função 0x841).
const IOCTL_EXECUTE: u32 = (41394 << 16) | (0x841 << 2);
/// Nome da função ocupa 32 bytes, com zeros à direita.
const NAME_BYTES: usize = 32;
/// Máximo de argumentos de 64 bits por chamada.
const MAX_INPUT: usize = 2;
/// Máximo de saídas de 64 bits por chamada (uma página de módulo).
const MAX_OUTPUT: usize = 512;

/// Erro de Win32 ou de forma de chamada. Código 0 = saída de tamanho inesperado.
pub type CallError = u32;

/// Handle do dispositivo com um módulo carregado.
pub struct Device {
    handle: HANDLE,
}

// SAFETY: o handle identifica um dispositivo do kernel; as chamadas são síncronas e
// não guardam estado de thread além do que a própria chamada recebe.
unsafe impl Send for Device {}

impl Device {
    /// Abre o dispositivo e carrega o módulo, depois de verificar o SHA-256 dele.
    pub fn open(module: Module) -> Result<Self, LoadError> {
        let blob = module.verified_bytes().map_err(LoadError::Module)?;
        let device = Self::open_handle()?;
        let mut returned = 0u32;
        // SAFETY: `blob` vive durante a chamada; a entrada tem o tamanho dele; sem saída.
        let ok = unsafe {
            DeviceIoControl(
                device.handle,
                IOCTL_LOAD,
                blob.as_ptr().cast::<c_void>(),
                blob.len() as u32,
                ptr::null_mut(),
                0,
                &mut returned,
                ptr::null_mut(),
            )
        };
        if ok == 0 {
            return Err(LoadError::Rejected(last_error()));
        }
        Ok(device)
    }

    fn open_handle() -> Result<Self, LoadError> {
        let wide: Vec<u16> = DEVICE.encode_utf16().chain(std::iter::once(0)).collect();
        // SAFETY: `wide` é UTF-16 terminado em nulo e vive durante a chamada.
        let handle = unsafe {
            CreateFileW(
                wide.as_ptr(),
                0xC000_0000, // GENERIC_READ | GENERIC_WRITE
                FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                ptr::null(),
                OPEN_EXISTING,
                FILE_ATTRIBUTE_NORMAL,
                ptr::null_mut(),
            )
        };
        if handle == INVALID_HANDLE_VALUE {
            return Err(LoadError::NoDevice(last_error()));
        }
        Ok(Self { handle })
    }

    /// Executa `function` com até `MAX_INPUT` entradas e preenche `output`.
    pub fn call(&self, function: &str, input: &[u64], output: &mut [u64]) -> Result<(), CallError> {
        let request = encode_request(function, input).ok_or(0u32)?;
        if output.len() > MAX_OUTPUT {
            return Err(0);
        }
        let out_bytes = std::mem::size_of_val(output) as u32;
        let mut returned = 0u32;
        // SAFETY: `request` e `output` vivem durante a chamada e os tamanhos batem com eles.
        let ok = unsafe {
            DeviceIoControl(
                self.handle,
                IOCTL_EXECUTE,
                request.as_ptr().cast::<c_void>(),
                request.len() as u32,
                if output.is_empty() {
                    ptr::null_mut()
                } else {
                    output.as_mut_ptr().cast::<c_void>()
                },
                out_bytes,
                &mut returned,
                ptr::null_mut(),
            )
        };
        if ok == 0 {
            return Err(last_error());
        }
        if returned != out_bytes {
            return Err(0);
        }
        Ok(())
    }

    /// Lê uma célula de 64 bits; `None` em qualquer falha.
    pub fn read(&self, function: &str, input: &[u64]) -> Option<u64> {
        let mut value = [0u64];
        self.call(function, input, &mut value).ok().map(|()| value[0])
    }
}

impl Drop for Device {
    fn drop(&mut self) {
        // SAFETY: `handle` veio de CreateFileW e ainda não foi fechado.
        unsafe { CloseHandle(self.handle) };
    }
}

/// Por que o módulo não foi carregado.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LoadError {
    /// O módulo não passou na verificação do SHA-256.
    Module(ModuleError),
    /// O dispositivo PawnIO não existe ou não abre (código Win32).
    NoDevice(u32),
    /// O driver recusou o módulo (código Win32).
    Rejected(u32),
}

fn last_error() -> u32 {
    // SAFETY: lê o erro da última chamada na mesma thread.
    unsafe { GetLastError() }
}

/// Monta o pedido: nome da função em 32 bytes, depois as entradas em little-endian.
/// `None` se o nome não cabe ou há entradas demais.
pub fn encode_request(function: &str, input: &[u64]) -> Option<Vec<u8>> {
    if function.len() >= NAME_BYTES || input.len() > MAX_INPUT {
        return None;
    }
    let mut request = vec![0u8; NAME_BYTES + input.len() * 8];
    request[..function.len()].copy_from_slice(function.as_bytes());
    for (index, value) in input.iter().enumerate() {
        let start = NAME_BYTES + index * 8;
        request[start..start + 8].copy_from_slice(&value.to_le_bytes());
    }
    Some(request)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn request_pads_name_and_places_inputs_after_it() {
        let request = encode_request("ioctl_read_msr", &[0x19C]).expect("cabe");
        assert_eq!(request.len(), NAME_BYTES + 8);
        assert_eq!(&request[..14], b"ioctl_read_msr");
        assert!(request[14..NAME_BYTES].iter().all(|b| *b == 0));
        assert_eq!(&request[NAME_BYTES..], &0x19Cu64.to_le_bytes());
    }

    #[test]
    fn request_without_inputs_is_only_the_name_block() {
        assert_eq!(encode_request("ioctl_resolve_pm_table", &[]).map(|r| r.len()), Some(32));
    }

    #[test]
    fn rejects_names_that_do_not_fit_and_too_many_inputs() {
        assert!(encode_request(&"x".repeat(32), &[]).is_none());
        assert!(encode_request("f", &[1, 2, 3]).is_none());
    }
}
