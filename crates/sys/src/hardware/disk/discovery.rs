//! Interfaces de disco presentes (SetupDi): caminho para abrir, número físico e driver do pai.
//! Só enumeração e metadados de PnP: nenhuma requisição de I/O ao disco.

use std::mem::{offset_of, size_of};

use windows::Win32::Devices::DeviceAndDriverInstallation::{
    CM_Get_DevNode_PropertyW, CM_Get_Parent, CR_SUCCESS, DIGCF_DEVICEINTERFACE, DIGCF_PRESENT,
    HDEVINFO, SP_DEVICE_INTERFACE_DATA, SP_DEVICE_INTERFACE_DETAIL_DATA_W, SP_DEVINFO_DATA,
    SetupDiDestroyDeviceInfoList, SetupDiEnumDeviceInterfaces, SetupDiGetClassDevsW,
    SetupDiGetDeviceInterfaceDetailW,
};
use windows::Win32::Devices::Properties::{DEVPROP_TYPE_STRING, DEVPROPTYPE};
use windows::Win32::Foundation::DEVPROPKEY;
use windows::Win32::System::Ioctl::GUID_DEVINTERFACE_DISK;
use windows::core::GUID;

use super::win;

/// Limites de segurança para laços e buffers; o SetupDi para antes no fim da lista.
const MAX_INTERFACES: u32 = 4096;
const MAX_DETAIL_BYTES: u32 = 64 * 1024;
const SERVICE_BYTES: usize = 512;

/// `DEVPKEY_Device_Service` (devpkey.h): nome do serviço (driver) de um devnode.
const SERVICE: DEVPROPKEY = DEVPROPKEY {
    fmtid: GUID::from_u128(0xa45c254e_df1c_4efd_8020_67d146a850e0),
    pid: 6,
};

/// Interface de disco presente.
pub(super) struct Found {
    pub(super) number: u32,
    pub(super) path: String,
    /// Serviço do driver que atende o disco (ex.: `stornvme`), se o PnP informar.
    pub(super) controller: Option<String>,
}

struct Devices(HDEVINFO);

impl Drop for Devices {
    fn drop(&mut self) {
        // SAFETY: o conjunto foi criado por SetupDiGetClassDevsW e é destruído uma vez, aqui.
        let _ = unsafe { SetupDiDestroyDeviceInfoList(self.0) };
    }
}

/// Todos os discos presentes. Interface que falha é registrada e pulada.
pub(super) fn disks() -> Vec<Found> {
    // SAFETY: GUID válido; sem enumerador nem janela pai.
    let set = match unsafe {
        SetupDiGetClassDevsW(
            Some(&GUID_DEVINTERFACE_DISK),
            None,
            None,
            DIGCF_PRESENT | DIGCF_DEVICEINTERFACE,
        )
    } {
        Ok(set) => Devices(set),
        Err(error) => {
            win::report("enumeração de discos", win::error_code(&error));
            return Vec::new();
        }
    };
    (0..MAX_INTERFACES)
        .map_while(|index| interface_at(&set, index))
        .flatten()
        .collect()
}

/// `None` no fim da lista; `Some(None)` para uma interface que não serve.
fn interface_at(set: &Devices, index: u32) -> Option<Option<Found>> {
    let mut interface = SP_DEVICE_INTERFACE_DATA {
        cbSize: size_of::<SP_DEVICE_INTERFACE_DATA>() as u32,
        ..Default::default()
    };
    // SAFETY: `interface` tem cbSize preenchido e vive durante a chamada.
    unsafe {
        SetupDiEnumDeviceInterfaces(set.0, None, &GUID_DEVINTERFACE_DISK, index, &mut interface)
    }
    .ok()?;
    Some(describe(set, &interface))
}

fn describe(set: &Devices, interface: &SP_DEVICE_INTERFACE_DATA) -> Option<Found> {
    let (path, device) = interface_detail(set, interface)?;
    let handle = win::open(&path)
        .inspect_err(|code| win::report("abertura da interface", *code))
        .ok()?;
    let number = win::device_number(&handle)
        .inspect_err(|code| win::report("número do disco", *code))
        .ok()?;
    Some(Found {
        number,
        path,
        controller: controller_of(device.DevInst),
    })
}

/// Caminho da interface e o devnode dela.
fn interface_detail(
    set: &Devices,
    interface: &SP_DEVICE_INTERFACE_DATA,
) -> Option<(String, SP_DEVINFO_DATA)> {
    let mut needed = 0u32;
    // Sem buffer a chamada só informa o tamanho, e falha por desenho.
    // SAFETY: sem buffer de saída; `needed` vive durante a chamada.
    let _ = unsafe {
        SetupDiGetDeviceInterfaceDetailW(set.0, interface, None, 0, Some(&mut needed), None)
    };
    let minimum = size_of::<SP_DEVICE_INTERFACE_DETAIL_DATA_W>() as u32;
    if !(minimum..=MAX_DETAIL_BYTES).contains(&needed) {
        win::report("tamanho da interface", win::ERROR_INVALID_DATA);
        return None;
    }
    // Buffer de u32: a struct é alinhada a 4 bytes e o SetupDi escreve nela.
    let mut buffer = vec![0u32; needed.div_ceil(4) as usize];
    // cbSize é o primeiro campo da struct.
    buffer[0] = minimum;
    let mut device = SP_DEVINFO_DATA {
        cbSize: size_of::<SP_DEVINFO_DATA>() as u32,
        ..Default::default()
    };
    let detail = buffer.as_mut_ptr().cast::<SP_DEVICE_INTERFACE_DETAIL_DATA_W>();
    // SAFETY: `detail` aponta para `needed` bytes vivos, com cbSize definido.
    if let Err(error) = unsafe {
        SetupDiGetDeviceInterfaceDetailW(
            set.0,
            interface,
            Some(detail),
            needed,
            None,
            Some(&mut device),
        )
    } {
        win::report("detalhe da interface", win::error_code(&error));
        return None;
    }
    // SAFETY: o buffer de u32 tem buffer.len() * 4 bytes válidos, e é lido só como bytes.
    let bytes = unsafe {
        std::slice::from_raw_parts(buffer.as_ptr().cast::<u8>(), buffer.len() * 4)
    };
    let path = wide_string(bytes.get(offset_of!(SP_DEVICE_INTERFACE_DETAIL_DATA_W, DevicePath)..)?)?;
    Some((path, device))
}

/// Serviço do pai do devnode do disco (o driver de porta ou miniport).
fn controller_of(device: u32) -> Option<String> {
    let mut parent = 0u32;
    // SAFETY: `parent` é um u32 local; o devnode vem do SetupDi.
    if unsafe { CM_Get_Parent(&mut parent, device, 0) } != CR_SUCCESS {
        return None;
    }
    let mut kind = DEVPROPTYPE::default();
    let mut value = vec![0u8; SERVICE_BYTES];
    let mut size = value.len() as u32;
    // SAFETY: buffer e tamanho consistentes; `kind` e `size` vivem durante a chamada.
    let status = unsafe {
        CM_Get_DevNode_PropertyW(
            parent,
            &SERVICE,
            &mut kind,
            Some(value.as_mut_ptr()),
            &mut size,
            0,
        )
    };
    if status != CR_SUCCESS || kind != DEVPROP_TYPE_STRING {
        return None;
    }
    wide_string(value.get(..size as usize)?)
}

/// Texto UTF-16 little-endian até o terminador zero; `None` se vazio ou inválido.
fn wide_string(bytes: &[u8]) -> Option<String> {
    let units: Vec<u16> = bytes
        .as_chunks::<2>()
        .0
        .iter()
        .map(|pair| u16::from_le_bytes(*pair))
        .take_while(|unit| *unit != 0)
        .collect();
    let text = String::from_utf16(&units).ok()?;
    (!text.is_empty()).then_some(text)
}

#[cfg(test)]
mod tests {
    use super::wide_string;

    fn utf16le(text: &str) -> Vec<u8> {
        text.encode_utf16().flat_map(u16::to_le_bytes).collect()
    }

    #[test]
    fn wide_string_stops_at_the_terminator() {
        let mut bytes = utf16le("stornvme");
        bytes.extend_from_slice(&[0, 0]);
        bytes.extend(utf16le("lixo"));
        assert_eq!(wide_string(&bytes).as_deref(), Some("stornvme"));
    }

    #[test]
    fn wide_string_of_nothing_is_none() {
        assert_eq!(wide_string(&[0, 0, 0, 0]), None);
        assert_eq!(wide_string(&[]), None);
    }
}
