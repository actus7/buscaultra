//! Bateria: carga, estado, taxa, tempo restante e desgaste (IOCTL_BATTERY_*). TIME GPU.
//! Só a primeira bateria. Leitura sem administrador: abre o dispositivo só com acesso de leitura.

use std::time::{Duration, Instant};

use windows::core::PCWSTR;
use windows::Win32::Devices::DeviceAndDriverInstallation::{
    SetupDiDestroyDeviceInfoList, SetupDiEnumDeviceInterfaces, SetupDiGetClassDevsW,
    SetupDiGetDeviceInterfaceDetailW, DIGCF_DEVICEINTERFACE, DIGCF_PRESENT,
    SP_DEVICE_INTERFACE_DATA, SP_DEVICE_INTERFACE_DETAIL_DATA_W,
};
use windows::Win32::Foundation::{CloseHandle, GENERIC_READ, HANDLE};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, FILE_ATTRIBUTE_NORMAL, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
};
use windows::Win32::System::Power::{
    BatteryInformation, GetSystemPowerStatus, BATTERY_CHARGING, BATTERY_DISCHARGING,
    BATTERY_INFORMATION, BATTERY_QUERY_INFORMATION, BATTERY_STATUS, BATTERY_UNKNOWN_RATE,
    BATTERY_WAIT_STATUS, GUID_DEVICE_BATTERY, IOCTL_BATTERY_QUERY_INFORMATION,
    IOCTL_BATTERY_QUERY_STATUS, IOCTL_BATTERY_QUERY_TAG, SYSTEM_POWER_STATUS,
};
use windows::Win32::System::IO::DeviceIoControl;

use super::gpu::counter::{charge_percent, remaining_minutes, wear_percent};

/// Sem bateria (desktop) o Windows não muda de ideia; a busca se repete a cada tanto.
const RESCAN_EVERY: Duration = Duration::from_secs(60);
const AC_ONLINE: u8 = 1;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Battery {
    /// Carga, 0..=100.
    pub percent: u8,
    pub charging: bool,
    pub ac_online: bool,
    /// Taxa de carga (positiva) ou descarga (negativa), mW.
    pub rate_mw: Option<i64>,
    pub remaining_minutes: Option<u32>,
    /// Desgaste: 100 - capacidade_cheia / capacidade_projetada, em %.
    pub wear_percent: Option<f32>,
}

/// Dispositivo de bateria aberto, com a etiqueta (`tag`) que o driver atribuiu.
struct OpenBattery {
    handle: OwnedHandle,
    tag: u32,
}

#[derive(Default)]
pub struct BatteryCollector {
    battery: Option<OpenBattery>,
    next_scan: Option<Instant>,
}

impl BatteryCollector {
    /// `None` = sem bateria (desktop) ou sem dado.
    pub fn sample(&mut self) -> Option<Battery> {
        let now = Instant::now();
        if self.battery.is_none() && self.next_scan.is_none_or(|at| now >= at) {
            self.battery = open_first();
            self.next_scan = Some(now + RESCAN_EVERY);
        }
        let battery = self.battery.as_ref()?;
        let Some(status) = read_status(battery) else {
            // Bateria saiu (dock, troca): a próxima amostra refaz a busca.
            self.battery = None;
            self.next_scan = Some(now);
            return None;
        };
        let info = read_info(battery);
        let system = read_system_power();
        Some(Battery {
            percent: system
                .as_ref()
                .and_then(|s| charge_percent(s.BatteryLifePercent))?,
            charging: status.PowerState & BATTERY_CHARGING != 0,
            ac_online: system.as_ref().is_some_and(|s| s.ACLineStatus == AC_ONLINE),
            rate_mw: (status.Rate != BATTERY_UNKNOWN_RATE as i32).then_some(i64::from(status.Rate)),
            remaining_minutes: discharging(&status)
                .then(|| {
                    system
                        .as_ref()
                        .and_then(|s| remaining_minutes(s.BatteryLifeTime))
                })
                .flatten(),
            wear_percent: info
                .and_then(|i| wear_percent(i.DesignedCapacity, i.FullChargedCapacity)),
        })
    }
}

fn discharging(status: &BATTERY_STATUS) -> bool {
    status.PowerState & BATTERY_DISCHARGING != 0
}

/// Estado instantâneo da bateria (não espera mudança: tempo limite zero).
fn read_status(battery: &OpenBattery) -> Option<BATTERY_STATUS> {
    let wait = BATTERY_WAIT_STATUS {
        BatteryTag: battery.tag,
        ..Default::default()
    };
    let mut status = BATTERY_STATUS::default();
    ioctl(
        &battery.handle,
        IOCTL_BATTERY_QUERY_STATUS,
        &wait,
        &mut status,
    )?;
    Some(status)
}

/// Capacidades da bateria (mWh). `None` se o driver não as informar.
fn read_info(battery: &OpenBattery) -> Option<BATTERY_INFORMATION> {
    let query = BATTERY_QUERY_INFORMATION {
        BatteryTag: battery.tag,
        InformationLevel: BatteryInformation,
        AtRate: 0,
    };
    let mut info = BATTERY_INFORMATION::default();
    ioctl(
        &battery.handle,
        IOCTL_BATTERY_QUERY_INFORMATION,
        &query,
        &mut info,
    )?;
    Some(info)
}

fn read_system_power() -> Option<SYSTEM_POWER_STATUS> {
    let mut power = SYSTEM_POWER_STATUS::default();
    // SAFETY: `power` é local e tem o tamanho da estrutura de status do sistema.
    unsafe { GetSystemPowerStatus(&mut power) }.ok()?;
    Some(power)
}

/// Abre a primeira bateria presente e lê a etiqueta dela.
fn open_first() -> Option<OpenBattery> {
    let path = first_device_path()?;
    // SAFETY: `path` é terminado em NUL e vive na chamada; só leitura, sem compartilhamento de escrita exigido.
    let handle = unsafe {
        CreateFileW(
            PCWSTR(path.as_ptr()),
            GENERIC_READ.0,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            None,
            OPEN_EXISTING,
            FILE_ATTRIBUTE_NORMAL,
            None,
        )
    }
    .ok()
    .map(OwnedHandle)?;
    let timeout = 0u32;
    let mut tag = 0u32;
    ioctl(&handle, IOCTL_BATTERY_QUERY_TAG, &timeout, &mut tag)?;
    (tag != 0).then_some(OpenBattery { handle, tag })
}

/// Caminho da interface de primeira bateria presente, terminado em NUL.
fn first_device_path() -> Option<Vec<u16>> {
    // SAFETY: conjunto de interfaces da classe de bateria; liberado antes de sair.
    let set = unsafe {
        SetupDiGetClassDevsW(
            Some(&GUID_DEVICE_BATTERY),
            PCWSTR::null(),
            None,
            DIGCF_PRESENT | DIGCF_DEVICEINTERFACE,
        )
    }
    .ok()?;
    let path = interface_path(set);
    // SAFETY: `set` veio de `SetupDiGetClassDevsW` e não é mais usado.
    let _ = unsafe { SetupDiDestroyDeviceInfoList(set) };
    path
}

fn interface_path(
    set: windows::Win32::Devices::DeviceAndDriverInstallation::HDEVINFO,
) -> Option<Vec<u16>> {
    let mut iface = SP_DEVICE_INTERFACE_DATA {
        cbSize: size_of::<SP_DEVICE_INTERFACE_DATA>() as u32,
        ..Default::default()
    };
    // SAFETY: `iface` tem `cbSize` correto e vive na chamada.
    unsafe { SetupDiEnumDeviceInterfaces(set, None, &GUID_DEVICE_BATTERY, 0, &mut iface) }.ok()?;
    let mut needed = 0u32;
    // SAFETY: sem buffer, a chamada só informa o tamanho necessário.
    let _ =
        unsafe { SetupDiGetDeviceInterfaceDetailW(set, &iface, None, 0, Some(&mut needed), None) };
    if needed == 0 {
        return None;
    }
    // Vec<u64> garante o alinhamento que a estrutura exige.
    let mut buf = vec![0u64; (needed as usize).div_ceil(8)];
    let detail = buf.as_mut_ptr().cast::<SP_DEVICE_INTERFACE_DETAIL_DATA_W>();
    // SAFETY: `buf` tem `needed` bytes alinhados; grava só o `cbSize` que a API pede.
    unsafe { (*detail).cbSize = size_of::<SP_DEVICE_INTERFACE_DETAIL_DATA_W>() as u32 };
    // SAFETY: `detail` aponta para `needed` bytes válidos em `buf`.
    unsafe { SetupDiGetDeviceInterfaceDetailW(set, &iface, Some(detail), needed, None, None) }
        .ok()?;
    let offset = std::mem::offset_of!(SP_DEVICE_INTERFACE_DETAIL_DATA_W, DevicePath);
    let units = (needed as usize).saturating_sub(offset) / 2;
    // SAFETY: o caminho UTF-16 começa em `offset` dentro de `buf` e tem `units` unidades.
    let wide = unsafe {
        std::slice::from_raw_parts(buf.as_ptr().cast::<u8>().add(offset).cast::<u16>(), units)
    };
    let end = wide.iter().position(|&c| c == 0)?;
    let mut path = wide[..=end].to_vec();
    path.shrink_to_fit();
    Some(path)
}

/// Uma IOCTL de tamanho fixo; devolve `None` se falhar.
fn ioctl<I, O>(handle: &OwnedHandle, code: u32, input: &I, output: &mut O) -> Option<u32> {
    let mut returned = 0u32;
    // SAFETY: `input` e `output` vivem na chamada e têm os tamanhos informados.
    unsafe {
        DeviceIoControl(
            handle.0,
            code,
            Some((input as *const I).cast()),
            size_of::<I>() as u32,
            Some((output as *mut O).cast()),
            size_of::<O>() as u32,
            Some(&mut returned),
            None,
        )
    }
    .ok()
    .map(|()| returned)
}

/// Handle do Windows fechado ao sair de escopo.
struct OwnedHandle(HANDLE);

impl Drop for OwnedHandle {
    fn drop(&mut self) {
        // SAFETY: o handle foi aberto por `CreateFileW` e não é fechado em outro lugar.
        let _ = unsafe { CloseHandle(self.0) };
    }
}
