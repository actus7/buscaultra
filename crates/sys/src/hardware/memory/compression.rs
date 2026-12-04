//! Memória comprimida: working set do processo Memory Compression (armazenamento de compressão).
//! Consulta com direitos padrão, sem administrador.

use std::ffi::c_void;
use std::mem::size_of;

use windows::Wdk::System::SystemInformation::{NtQuerySystemInformation, SYSTEM_INFORMATION_CLASS};

const SYSTEM_STORE_INFORMATION: SYSTEM_INFORMATION_CLASS = SYSTEM_INFORMATION_CLASS(109);
const STORE_REQUEST_VERSION: u32 = 1;
const STORE_COMPRESSION_VERSION: u32 = 3;
const MEM_COMPRESSION_INFO_REQUEST: u32 = 22;

#[repr(C)]
struct SystemStoreInformation {
    version: u32,
    command: u32,
    data: *mut c_void,
    length: u32,
}

#[repr(C)]
#[derive(Default)]
struct StoreCompressionInformation {
    version: u32,
    pid: u32,
    /// O Windows devolve 32 bits: o valor passa de 4 GiB só com um armazenamento enorme.
    working_set: u32,
    total_data_compressed: usize,
    total_compressed_size: usize,
    total_unique_data_compressed: usize,
}

/// Bytes residentes do armazenamento de compressão. `None` = consulta falhou (já registrada no log).
pub fn resident_bytes() -> Option<u64> {
    let mut reply = StoreCompressionInformation {
        version: STORE_COMPRESSION_VERSION,
        ..Default::default()
    };
    let mut request = SystemStoreInformation {
        version: STORE_REQUEST_VERSION,
        command: MEM_COMPRESSION_INFO_REQUEST,
        data: (&mut reply as *mut StoreCompressionInformation).cast(),
        length: size_of::<StoreCompressionInformation>() as u32,
    };
    let mut returned = 0u32;
    let status = unsafe {
        NtQuerySystemInformation(
            SYSTEM_STORE_INFORMATION,
            (&mut request as *mut SystemStoreInformation).cast(),
            size_of::<SystemStoreInformation>() as u32,
            &mut returned,
        )
    };
    if status.is_err() {
        eprintln!("buscaultra: falha ao consultar a memória comprimida: {status:?}");
        return None;
    }
    Some(u64::from(reply.working_set))
}
