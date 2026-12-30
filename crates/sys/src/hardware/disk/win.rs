//! Chamadas Win32 dos discos: abertura sem direitos de acesso, estado de energia, identidade,
//! contadores, temperatura e mapa de volumes. Nenhuma consulta de disco ocorre sem `is_working`.

use std::collections::HashMap;
use std::mem::{offset_of, size_of};

use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, FILE_FLAGS_AND_ATTRIBUTES, FILE_SHARE_READ, FILE_SHARE_WRITE, GetDriveTypeW,
    GetLogicalDrives, OPEN_EXISTING,
};
use windows::Win32::System::IO::DeviceIoControl;
use windows::Win32::System::Ioctl::{
    DEVICE_SEEK_PENALTY_DESCRIPTOR, DISK_EXTENT, DISK_GEOMETRY_EX, DISK_PERFORMANCE,
    IOCTL_DISK_GET_DRIVE_GEOMETRY_EX, IOCTL_DISK_PERFORMANCE, IOCTL_STORAGE_GET_DEVICE_NUMBER,
    IOCTL_STORAGE_QUERY_PROPERTY, PropertyStandardQuery, STORAGE_DEVICE_DESCRIPTOR,
    STORAGE_DEVICE_NUMBER, STORAGE_PROPERTY_ID, STORAGE_PROPERTY_QUERY,
    STORAGE_TEMPERATURE_DATA_DESCRIPTOR, StorageDeviceProperty, StorageDeviceSeekPenaltyProperty,
    StorageDeviceTemperatureProperty, VOLUME_DISK_EXTENTS,
};
use windows::Win32::System::Power::GetDevicePowerState;
use windows::core::{BOOL, PCWSTR};

use super::{Counters, Identity, bus_from_code, classify, model_name};

const IOCTL_VOLUME_GET_VOLUME_DISK_EXTENTS: u32 = 0x0056_0000;
const DRIVE_REMOVABLE: u32 = 2;
const DRIVE_FIXED: u32 = 3;
/// `FILE_DEVICE_DISK`: só interfaces de disco entram no mapa de números.
const FILE_DEVICE_DISK: u32 = 7;
/// Letras de A a Z.
const LETTERS: u32 = 26;
/// `ERROR_INVALID_DATA`: resposta menor que a estrutura esperada.
pub(super) const ERROR_INVALID_DATA: u32 = 13;
const PROPERTY_BYTES: usize = 1024;
/// Temperatura fora de (0, 120) °C é leitura não informada.
const MAX_PLAUSIBLE_CELSIUS: f32 = 120.0;

/// Handle sem direitos de acesso: consulta metadados e energia sem ler a mídia.
pub(super) struct Handle(HANDLE);

impl Drop for Handle {
    fn drop(&mut self) {
        // SAFETY: o handle foi obtido de CreateFileW e é fechado uma única vez, aqui.
        let _ = unsafe { CloseHandle(self.0) };
    }
}

/// Código Win32 (16 bits baixos do HRESULT).
pub(super) fn error_code(error: &windows::core::Error) -> u32 {
    (error.code().0 as u32) & 0xFFFF
}

/// Registra a falha no log do sampler, sem derrubar a coleta.
pub(super) fn report(stage: &str, code: u32) {
    eprintln!("buscaultra: disco: {stage} falhou ({code:#x})");
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

pub(super) fn open(path: &str) -> Result<Handle, u32> {
    let path = wide(path);
    // SAFETY: `path` é UTF-16 terminado em zero e vive durante a chamada.
    unsafe {
        CreateFileW(
            PCWSTR(path.as_ptr()),
            0,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            None,
            OPEN_EXISTING,
            FILE_FLAGS_AND_ATTRIBUTES(0),
            None,
        )
    }
    .map(Handle)
    .map_err(|error| error_code(&error))
}

/// Número do disco físico de uma interface de disco.
pub(super) fn device_number(handle: &Handle) -> Result<u32, u32> {
    let mut out = vec![0u8; size_of::<STORAGE_DEVICE_NUMBER>()];
    let returned = ioctl(handle, IOCTL_STORAGE_GET_DEVICE_NUMBER, None, &mut out)?;
    let number: STORAGE_DEVICE_NUMBER =
        read_at(&out[..returned], 0).ok_or(ERROR_INVALID_DATA)?;
    if number.DeviceType != FILE_DEVICE_DISK {
        return Err(ERROR_INVALID_DATA);
    }
    Ok(number.DeviceNumber)
}

/// Disco em D0 (ligado), segundo o gerenciador de energia; nenhuma requisição vai ao disco.
/// Estado desconhecido conta como parado: sem certeza de D0, nada é consultado (nem temperatura).
pub(super) fn is_working(handle: &Handle) -> bool {
    let mut on = BOOL(1);
    // SAFETY: `on` é um BOOL válido e o handle está aberto.
    let known = unsafe { GetDevicePowerState(handle.0, &mut on) }.as_bool();
    known && on.as_bool()
}

/// Identidade do disco. Falhas viram valores padrão e vão para o log.
pub(super) fn identity(handle: &Handle, number: u32) -> Identity {
    let mut identity = Identity::default();
    match query_property(handle, StorageDeviceProperty) {
        Ok(bytes) => match read_at::<STORAGE_DEVICE_DESCRIPTOR>(&bytes, 0) {
            Some(desc) => {
                identity.bus = bus_from_code(desc.BusType.0 as u32);
                identity.model = model_name(
                    &string_at(&bytes, desc.VendorIdOffset),
                    &string_at(&bytes, desc.ProductIdOffset),
                );
            }
            None => report(&format!("identidade do disco {number}"), ERROR_INVALID_DATA),
        },
        Err(code) => report(&format!("identidade do disco {number}"), code),
    }
    let seek_penalty = query_property(handle, StorageDeviceSeekPenaltyProperty)
        .ok()
        .and_then(|bytes| {
            // Lido como u8: o campo é BOOLEAN e o Windows não garante o bool em Rust.
            read_at::<u8>(
                &bytes,
                offset_of!(DEVICE_SEEK_PENALTY_DESCRIPTOR, IncursSeekPenalty),
            )
        })
        .map(|value| value != 0);
    identity.kind = classify(identity.bus, seek_penalty);
    identity.capacity_bytes = capacity(handle).unwrap_or_else(|code| {
        report(&format!("capacidade do disco {number}"), code);
        0
    });
    identity
}

fn capacity(handle: &Handle) -> Result<u64, u32> {
    let mut out = vec![0u8; size_of::<DISK_GEOMETRY_EX>()];
    let returned = ioctl(handle, IOCTL_DISK_GET_DRIVE_GEOMETRY_EX, None, &mut out)?;
    let size: i64 = read_at(&out[..returned], offset_of!(DISK_GEOMETRY_EX, DiskSize))
        .ok_or(ERROR_INVALID_DATA)?;
    Ok(u64::try_from(size).unwrap_or(0))
}

/// Contadores de atividade do disco.
pub(super) fn counters(handle: &Handle) -> Result<Counters, u32> {
    let mut out = vec![0u8; size_of::<DISK_PERFORMANCE>()];
    let returned = ioctl(handle, IOCTL_DISK_PERFORMANCE, None, &mut out)?;
    let perf: DISK_PERFORMANCE = read_at(&out[..returned], 0).ok_or(ERROR_INVALID_DATA)?;
    Ok(Counters {
        query_time: perf.QueryTime,
        bytes_read: perf.BytesRead,
        bytes_written: perf.BytesWritten,
        idle_time: perf.IdleTime,
        read_time: perf.ReadTime,
        write_time: perf.WriteTime,
        read_count: perf.ReadCount,
        write_count: perf.WriteCount,
    })
}

/// Temperatura composta do disco, em °C. Só deve ser chamada após a allowlist de driver.
pub(super) fn temperature(handle: &Handle) -> Option<f32> {
    let bytes = query_property(handle, StorageDeviceTemperatureProperty).ok()?;
    let desc: STORAGE_TEMPERATURE_DATA_DESCRIPTOR = read_at(&bytes, 0)?;
    if desc.InfoCount == 0 {
        return None;
    }
    let celsius = desc.TemperatureInfo[0].Temperature as f32;
    (celsius > 0.0 && celsius < MAX_PLAUSIBLE_CELSIUS).then_some(celsius)
}

/// Log de saúde NVMe (512 bytes). Só deve ser chamada após a allowlist de driver.
pub(super) fn nvme_health_log(handle: &Handle) -> Option<Vec<u8>> {
    const LOG_BYTES: usize = 512;
    /// Cabeçalho da consulta e do descritor (8 bytes) e `STORAGE_PROTOCOL_SPECIFIC_DATA` (40 bytes).
    const HEADER: usize = 8;
    const SPECIFIC: usize = 40;
    // PropertyId = StorageDeviceProtocolSpecificProperty (50), consulta padrão; protocolo NVMe (3),
    // página de log (2), página 0x02 (saúde), dados logo depois da estrutura.
    let words: [u32; 12] = [50, 0, 3, 2, 2, 0, SPECIFIC as u32, LOG_BYTES as u32, 0, 0, 0, 0];
    let mut buffer = vec![0u8; HEADER + SPECIFIC + LOG_BYTES];
    buffer[..HEADER + SPECIFIC].copy_from_slice(as_bytes(&words));
    let input = buffer.clone();
    let returned = ioctl(handle, IOCTL_STORAGE_QUERY_PROPERTY, Some(&input), &mut buffer).ok()?;
    let offset: u32 = read_at(&buffer, HEADER + 16)?;
    let start = HEADER.checked_add(offset as usize)?;
    buffer[..returned].get(start..start + LOG_BYTES).map(<[u8]>::to_vec)
}

/// O disco ATA/SATA prevê a própria falha (SMART)? `None` se ele não responde.
pub(super) fn predicts_failure(handle: &Handle) -> Option<bool> {
    const IOCTL_STORAGE_PREDICT_FAILURE: u32 = 0x002D_1100;
    // `STORAGE_PREDICT_FAILURE`: um u32 e 512 bytes do fabricante.
    let mut out = [0u8; 516];
    let returned = ioctl(handle, IOCTL_STORAGE_PREDICT_FAILURE, None, &mut out).ok()?;
    read_at::<u32>(&out[..returned], 0).map(|code| code != 0)
}

/// Mapa de número físico → letras dos volumes locais (fixos e removíveis).
pub(super) fn volume_map() -> HashMap<u32, Vec<String>> {
    let mut map: HashMap<u32, Vec<String>> = HashMap::new();
    // SAFETY: GetLogicalDrives só lê a máscara de unidades.
    let mask = unsafe { GetLogicalDrives() };
    let letters = (0..LETTERS)
        .filter(|bit| mask & (1 << bit) != 0)
        .map(|bit| format!("{}:", char::from(b'A' + bit as u8)));
    for letter in letters {
        if !is_local(&letter) {
            continue;
        }
        match volume_disks(&letter) {
            Ok(numbers) => {
                for number in numbers {
                    let list = map.entry(number).or_default();
                    if !list.contains(&letter) {
                        list.push(letter.clone());
                    }
                }
            }
            Err(code) => report(&format!("volume {letter}"), code),
        }
    }
    for list in map.values_mut() {
        list.sort();
    }
    map
}

/// Só unidades locais: sondar óptico ou rede pode bloquear.
fn is_local(letter: &str) -> bool {
    let root = wide(&format!(r"{letter}\"));
    // SAFETY: `root` é UTF-16 terminado em zero e vive durante a chamada.
    let kind = unsafe { GetDriveTypeW(PCWSTR(root.as_ptr())) };
    kind == DRIVE_FIXED || kind == DRIVE_REMOVABLE
}

fn volume_disks(letter: &str) -> Result<Vec<u32>, u32> {
    let handle = open(&format!(r"\\.\{letter}"))?;
    let mut out = vec![0u8; 512];
    let returned = ioctl(
        &handle,
        IOCTL_VOLUME_GET_VOLUME_DISK_EXTENTS,
        None,
        &mut out,
    )?;
    let bytes = &out[..returned];
    let count: u32 = read_at(bytes, offset_of!(VOLUME_DISK_EXTENTS, NumberOfDiskExtents))
        .ok_or(ERROR_INVALID_DATA)?;
    let first = offset_of!(VOLUME_DISK_EXTENTS, Extents);
    let mut numbers = Vec::new();
    for index in 0..count as usize {
        let extent: DISK_EXTENT = read_at(bytes, first + index * size_of::<DISK_EXTENT>())
            .ok_or(ERROR_INVALID_DATA)?;
        // Extensão vazia não ocupa disco: pula só ela, o resto do volume continua válido.
        if extent.ExtentLength > 0 {
            numbers.push(extent.DiskNumber);
        }
    }
    numbers.sort_unstable();
    numbers.dedup();
    Ok(numbers)
}

fn query_property(handle: &Handle, id: STORAGE_PROPERTY_ID) -> Result<Vec<u8>, u32> {
    let query = STORAGE_PROPERTY_QUERY {
        PropertyId: id,
        QueryType: PropertyStandardQuery,
        AdditionalParameters: [0],
    };
    let mut out = vec![0u8; PROPERTY_BYTES];
    let returned = ioctl(
        handle,
        IOCTL_STORAGE_QUERY_PROPERTY,
        Some(as_bytes(&query)),
        &mut out,
    )?;
    out.truncate(returned);
    Ok(out)
}

/// IOCTL com saída em `out`; devolve os bytes escritos, limitados ao tamanho do buffer.
fn ioctl(handle: &Handle, code: u32, input: Option<&[u8]>, out: &mut [u8]) -> Result<usize, u32> {
    let mut returned = 0u32;
    let input_len = input.map_or(0, |bytes| bytes.len() as u32);
    // SAFETY: entrada e saída são buffers vivos do tamanho informado; `returned` é local.
    unsafe {
        DeviceIoControl(
            handle.0,
            code,
            input.map(|bytes| bytes.as_ptr().cast()),
            input_len,
            Some(out.as_mut_ptr().cast()),
            out.len() as u32,
            Some(&mut returned),
            None,
        )
    }
    .map(|()| (returned as usize).min(out.len()))
    .map_err(|error| error_code(&error))
}

fn as_bytes<T: Copy>(value: &T) -> &[u8] {
    // SAFETY: `value` é uma referência válida e `T` é Copy de layout fixo (repr(C) do Windows).
    unsafe { std::slice::from_raw_parts((value as *const T).cast::<u8>(), size_of::<T>()) }
}

/// Lê um `T` em `offset`; `None` se o buffer não couber.
fn read_at<T: Copy>(bytes: &[u8], offset: usize) -> Option<T> {
    let end = offset.checked_add(size_of::<T>())?;
    let slice = bytes.get(offset..end)?;
    // SAFETY: `slice` tem exatamente size_of::<T>() bytes; leitura sem alinhamento.
    Some(unsafe { std::ptr::read_unaligned(slice.as_ptr().cast::<T>()) })
}

/// Texto ASCII de um descritor, a partir de um deslocamento; vazio se fora do buffer. Deslocamento 0
/// quer dizer "campo ausente" (ler dali traria o cabeçalho do descritor).
fn string_at(bytes: &[u8], offset: u32) -> String {
    let Some(tail) = bytes.get(offset as usize..).filter(|_| offset != 0) else {
        return String::new();
    };
    let end = tail.iter().position(|&b| b == 0).unwrap_or(tail.len());
    String::from_utf8_lossy(&tail[..end]).trim().to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_descriptor_field_is_empty_instead_of_the_header() {
        let bytes = b"\x28\0\0\0KINGSTON \0";
        assert_eq!(string_at(bytes, 0), "");
        assert_eq!(string_at(bytes, 4), "KINGSTON");
        assert_eq!(string_at(bytes, 99), "");
    }
}
