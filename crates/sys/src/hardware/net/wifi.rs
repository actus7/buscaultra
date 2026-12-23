//! SSID das redes Wi-Fi conectadas (API WLAN). Só leitura: nenhuma varredura nem conexão.

use std::collections::HashMap;
use std::ffi::c_void;

use windows::Win32::Foundation::HANDLE;
use windows::Win32::NetworkManagement::WiFi::{
    DOT11_SSID, WLAN_CONNECTION_ATTRIBUTES, WLAN_INTERFACE_INFO_LIST, WlanCloseHandle,
    WlanEnumInterfaces, WlanFreeMemory, WlanOpenHandle, WlanQueryInterface,
    wlan_intf_opcode_current_connection,
};

/// Versão 2 da API WLAN (WLAN_API_VERSION_2_0).
const WLAN_API_VERSION_2: u32 = 2;
const SSID_MAX_BYTES: usize = 32;

/// SSID por GUID de interface, só para as interfaces conectadas.
pub(super) fn ssids() -> HashMap<u128, String> {
    let mut out = HashMap::new();
    let mut negotiated = 0u32;
    let mut client = HANDLE::default();
    // SAFETY: os ponteiros apontam para variáveis locais vivas na chamada.
    if unsafe { WlanOpenHandle(WLAN_API_VERSION_2, None, &mut negotiated, &mut client) } != 0 {
        return out;
    }
    let mut list: *mut WLAN_INTERFACE_INFO_LIST = std::ptr::null_mut();
    // SAFETY: `client` é um handle aberto; a lista é liberada com WlanFreeMemory.
    if unsafe { WlanEnumInterfaces(client, None, &mut list) } == 0 && !list.is_null() {
        // SAFETY: a lista tem dwNumberOfItems entradas válidas até WlanFreeMemory.
        let interfaces = unsafe {
            let count = (*list).dwNumberOfItems as usize;
            std::slice::from_raw_parts((*list).InterfaceInfo.as_ptr(), count)
        };
        for info in interfaces {
            if let Some(ssid) = connected_ssid(client, &info.InterfaceGuid) {
                out.insert(info.InterfaceGuid.to_u128(), ssid);
            }
        }
        // SAFETY: a lista foi alocada pela API WLAN e não é mais usada.
        unsafe { WlanFreeMemory(list.cast::<c_void>()) };
    }
    // SAFETY: `client` foi aberto acima e é fechado uma única vez.
    unsafe { WlanCloseHandle(client, None) };
    out
}

fn connected_ssid(client: HANDLE, guid: &windows::core::GUID) -> Option<String> {
    let mut size = 0u32;
    let mut data: *mut c_void = std::ptr::null_mut();
    // SAFETY: a API aloca `data` em caso de sucesso; liberado logo após a leitura.
    let status = unsafe {
        WlanQueryInterface(
            client,
            guid,
            wlan_intf_opcode_current_connection,
            None,
            &mut size,
            &mut data,
            None,
        )
    };
    if status != 0 || data.is_null() {
        return None;
    }
    // SAFETY: a API devolve um WLAN_CONNECTION_ATTRIBUTES quando o opcode é de conexão atual.
    let ssid = unsafe {
        let attributes = &*data.cast::<WLAN_CONNECTION_ATTRIBUTES>();
        ssid_text(&attributes.wlanAssociationAttributes.dot11Ssid)
    };
    // SAFETY: `data` foi alocado pela API WLAN e não é mais usado.
    unsafe { WlanFreeMemory(data) };
    ssid
}

fn ssid_text(ssid: &DOT11_SSID) -> Option<String> {
    let len = (ssid.uSSIDLength as usize).min(SSID_MAX_BYTES);
    ssid_bytes_text(&ssid.ucSSID[..len])
}

/// Texto de um SSID; `None` se vazio. SSID não é necessariamente UTF-8: perda vira �.
fn ssid_bytes_text(bytes: &[u8]) -> Option<String> {
    let text = String::from_utf8_lossy(bytes).trim().to_owned();
    (!text.is_empty()).then_some(text)
}

#[cfg(test)]
mod tests {
    use super::ssid_bytes_text;

    #[test]
    fn ssid_text_is_the_connected_network_name() {
        assert_eq!(ssid_bytes_text(b"Casa 5G").as_deref(), Some("Casa 5G"));
    }

    #[test]
    fn empty_ssid_is_none() {
        assert_eq!(ssid_bytes_text(b""), None);
        assert_eq!(ssid_bytes_text(b"   "), None);
    }
}
