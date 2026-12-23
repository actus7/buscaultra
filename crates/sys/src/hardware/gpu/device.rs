//! Dispositivos PnP de adaptadores de vídeo e NPU: estado de energia (D0 ou não) e versão do driver.
//! Lê só o estado que o PnP guarda para o nó; nada é enviado ao aparelho.

use std::collections::HashMap;
use std::mem::size_of;

use windows::core::PCWSTR;
use windows::Win32::Devices::DeviceAndDriverInstallation::{
    CM_Get_DevNode_PropertyW, CM_Get_Device_IDW, CM_Locate_DevNodeW, SetupDiDestroyDeviceInfoList,
    SetupDiEnumDeviceInfo, SetupDiGetClassDevsW, CM_LOCATE_DEVNODE_NORMAL, CR_SUCCESS,
    DIGCF_ALLCLASSES, DIGCF_PRESENT, HDEVINFO, MAX_DEVICE_ID_LEN, SP_DEVINFO_DATA,
};
use windows::Win32::Devices::Display::DEVPKEY_Device_AdapterLuid;
use windows::Win32::Devices::Properties::{
    DEVPKEY_Device_DriverVersion, DEVPKEY_Device_PowerData, DEVPROPTYPE, DEVPROP_TYPE_BINARY,
    DEVPROP_TYPE_INT64, DEVPROP_TYPE_STRING,
};
use windows::Win32::Foundation::DEVPROPKEY;
use windows::Win32::System::Power::{
    PowerDeviceD0, PowerDeviceD1, PowerDeviceD2, PowerDeviceD3, CM_POWER_DATA,
};

/// Um nó PnP, guardado pelo ID de instância (um nó só vale para a enumeração que o devolveu).
pub(crate) struct Device(Vec<u16>);

impl Device {
    /// Estado de energia atual: `Some(true)` em D0, `Some(false)` em D1 a D3, `None` se desconhecido.
    pub fn working(&self) -> Option<bool> {
        let node = self.locate()?;
        power_state(node)
    }

    fn locate(&self) -> Option<u32> {
        let mut node = 0;
        // SAFETY: `self.0` é um ID de instância terminado em NUL que dura a chamada.
        let status = unsafe {
            CM_Locate_DevNodeW(&mut node, PCWSTR(self.0.as_ptr()), CM_LOCATE_DEVNODE_NORMAL)
        };
        (status == CR_SUCCESS).then_some(node)
    }
}

/// Dispositivo e versão do driver, por LUID do adaptador.
pub(crate) struct PnpAdapter {
    pub device: Device,
    pub driver_version: Option<String>,
}

/// Todos os dispositivos presentes que expõem `DEVPKEY_Device_AdapterLuid`, por chave de LUID.
pub(crate) fn adapters_by_luid() -> HashMap<u64, PnpAdapter> {
    let mut found = HashMap::new();
    // SAFETY: a chamada sem classe lista todos os dispositivos presentes; o conjunto é liberado no `Drop`.
    let Ok(set) = (unsafe {
        SetupDiGetClassDevsW(None, PCWSTR::null(), None, DIGCF_PRESENT | DIGCF_ALLCLASSES)
    }) else {
        return found;
    };
    let set = DeviceSet(set);
    for index in 0..4096 {
        let mut info = SP_DEVINFO_DATA {
            cbSize: size_of::<SP_DEVINFO_DATA>() as u32,
            ..Default::default()
        };
        // SAFETY: `info` tem `cbSize` correto e vive na chamada.
        if unsafe { SetupDiEnumDeviceInfo(set.0, index, &mut info) }.is_err() {
            break;
        }
        let Some(key) = property(info.DevInst, &DEVPKEY_Device_AdapterLuid)
            .and_then(|(kind, bytes)| luid_from(kind, &bytes))
        else {
            continue;
        };
        let Some(device) = instance_id(info.DevInst) else {
            continue;
        };
        let driver_version = property(info.DevInst, &DEVPKEY_Device_DriverVersion)
            .filter(|(kind, _)| *kind == DEVPROP_TYPE_STRING)
            .map(|(_, bytes)| wide_text(&bytes));
        found.entry(key).or_insert(PnpAdapter {
            device,
            driver_version,
        });
    }
    found
}

/// Estado de energia do nó: D0 é ligado; D1 a D3, desligado; qualquer outro valor é desconhecido.
fn power_state(node: u32) -> Option<bool> {
    let mut data = CM_POWER_DATA::default();
    let mut size = size_of::<CM_POWER_DATA>() as u32;
    let mut kind = DEVPROPTYPE::default();
    // SAFETY: `data` tem o tamanho informado em `size`; a propriedade é binária de `CM_POWER_DATA`.
    let status = unsafe {
        CM_Get_DevNode_PropertyW(
            node,
            &DEVPKEY_Device_PowerData,
            &mut kind,
            Some((&raw mut data).cast()),
            &mut size,
            0,
        )
    };
    let complete = (size as usize) >= std::mem::offset_of!(CM_POWER_DATA, PD_Capabilities);
    if status != CR_SUCCESS || kind != DEVPROP_TYPE_BINARY || !complete {
        return None;
    }
    let state = data.PD_MostRecentPowerState;
    if state == PowerDeviceD0 {
        Some(true)
    } else if [PowerDeviceD1, PowerDeviceD2, PowerDeviceD3].contains(&state) {
        Some(false)
    } else {
        None
    }
}

fn instance_id(node: u32) -> Option<Device> {
    let mut id = vec![0u16; MAX_DEVICE_ID_LEN as usize + 1];
    // SAFETY: `id` tem o tamanho máximo de ID de dispositivo mais o NUL.
    let status = unsafe { CM_Get_Device_IDW(node, &mut id, 0) };
    (status == CR_SUCCESS).then_some(Device(id))
}

/// Lê uma propriedade do nó. Tamanho limitado a 4 KiB, como o restante do coletor.
fn property(node: u32, key: &DEVPROPKEY) -> Option<(DEVPROPTYPE, Vec<u8>)> {
    let mut bytes = vec![0u8; 4096];
    let mut size = bytes.len() as u32;
    let mut kind = DEVPROPTYPE::default();
    // SAFETY: `bytes` tem `size` bytes e vive na chamada; `kind` é local.
    let status = unsafe {
        CM_Get_DevNode_PropertyW(node, key, &mut kind, Some(bytes.as_mut_ptr()), &mut size, 0)
    };
    if status != CR_SUCCESS || size as usize > bytes.len() {
        return None;
    }
    bytes.truncate(size as usize);
    Some((kind, bytes))
}

/// LUID como `u64` no formato de `luid_key`: 8 bytes little-endian (LowPart, depois HighPart).
fn luid_from(kind: DEVPROPTYPE, bytes: &[u8]) -> Option<u64> {
    if kind != DEVPROP_TYPE_INT64 && kind != DEVPROP_TYPE_BINARY {
        return None;
    }
    let raw: [u8; 8] = bytes.get(..8)?.try_into().ok()?;
    Some(u64::from_le_bytes(raw)).filter(|key| *key != 0)
}

/// Texto UTF-16 LE de uma propriedade de cadeia, sem o NUL final.
fn wide_text(bytes: &[u8]) -> String {
    let units: Vec<u16> = bytes
        .as_chunks::<2>()
        .0
        .iter()
        .map(|pair| u16::from_le_bytes(*pair))
        .collect();
    let end = units.iter().position(|&c| c == 0).unwrap_or(units.len());
    String::from_utf16_lossy(&units[..end])
}

/// Conjunto de dispositivos do SetupAPI, liberado ao sair de escopo.
struct DeviceSet(HDEVINFO);

impl Drop for DeviceSet {
    fn drop(&mut self) {
        // SAFETY: `self.0` veio de `SetupDiGetClassDevsW` e ainda não foi liberado.
        let _ = unsafe { SetupDiDestroyDeviceInfoList(self.0) };
    }
}
