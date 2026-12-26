//! USN Journal do NTFS: registro de todas as mudanças do volume.
//! Lido em laço para manter o índice atualizado em tempo real.

#![cfg(windows)]

use std::collections::HashSet;
use std::fs::File;
use std::io;
use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
use std::os::windows::io::AsRawHandle;

use windows_sys::Win32::Storage::FileSystem::GetCompressedFileSizeW;
use windows_sys::Win32::System::IO::DeviceIoControl;

use crate::index::{Volume, ATTR_COMPRESSED, ATTR_SPARSE};

const FSCTL_QUERY_USN_JOURNAL: u32 = 0x0009_00F4;
const FSCTL_READ_USN_JOURNAL: u32 = 0x0009_00BB;
const FSCTL_CREATE_USN_JOURNAL: u32 = 0x0009_00E7;

const ERROR_JOURNAL_NOT_ACTIVE: i32 = 1179;
const ERROR_JOURNAL_DELETE_IN_PROGRESS: i32 = 1178;
const ERROR_JOURNAL_ENTRY_DELETED: i32 = 1181;

const REASON_DATA_OVERWRITE: u32 = 0x1;
const REASON_DATA_EXTEND: u32 = 0x2;
const REASON_DATA_TRUNCATION: u32 = 0x4;
const REASON_FILE_CREATE: u32 = 0x100;
const REASON_FILE_DELETE: u32 = 0x200;
const REASON_RENAME_OLD_NAME: u32 = 0x1000;
const REASON_RENAME_NEW_NAME: u32 = 0x2000;
const REASON_BASIC_INFO_CHANGE: u32 = 0x8000;
const REASON_CLOSE: u32 = 0x8000_0000;

/// Abre o volume bruto (`\\.\C:`). Exige administrador.
pub fn open_volume(letter: char) -> io::Result<File> {
    let path = format!(r"\\.\{letter}:");
    // Escrita só é necessária para criar o journal quando ele não existe.
    std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .share_mode(0x1 | 0x2 | 0x4)
        .open(&path)
        .or_else(|_| std::fs::OpenOptions::new().read(true).share_mode(0x1 | 0x2 | 0x4).open(&path))
}

#[repr(C)]
#[derive(Default)]
struct JournalData {
    id: u64,
    first_usn: i64,
    next_usn: i64,
    lowest_valid: i64,
    max_usn: i64,
    max_size: u64,
    alloc_delta: u64,
    // campos extras das versões V1/V2 (ignorados)
    _pad: [u64; 4],
}

#[repr(C)]
struct ReadData {
    start_usn: i64,
    reason_mask: u32,
    return_only_on_close: u32,
    timeout: u64,
    bytes_to_wait_for: u64,
    journal_id: u64,
    min_major: u16,
    max_major: u16,
    _padding: u32,
}

fn ioctl(h: &File, code: u32, input: &[u8], out: &mut [u8]) -> io::Result<usize> {
    let mut ret = 0u32;
    // SAFETY: buffers válidos pelo tempo da chamada; o handle é um volume aberto.
    let ok = unsafe {
        DeviceIoControl(
            h.as_raw_handle() as _,
            code,
            input.as_ptr() as _,
            input.len() as u32,
            out.as_mut_ptr() as _,
            out.len() as u32,
            &mut ret,
            std::ptr::null_mut(),
        )
    };
    if ok == 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(ret as usize)
    }
}

/// Estado do journal: `(id, próximo USN)`. Cria o journal se não existir.
pub fn query_journal(h: &File) -> io::Result<(u64, i64)> {
    let mut out = [0u8; std::mem::size_of::<JournalData>()];
    let read = match ioctl(h, FSCTL_QUERY_USN_JOURNAL, &[], &mut out) {
        Ok(read) => read,
        Err(e) if matches!(e.raw_os_error(), Some(ERROR_JOURNAL_NOT_ACTIVE) | Some(ERROR_JOURNAL_DELETE_IN_PROGRESS)) => {
            let mut create = [0u8; 16];
            create[..8].copy_from_slice(&(32u64 << 20).to_le_bytes());
            create[8..].copy_from_slice(&(8u64 << 20).to_le_bytes());
            ioctl(h, FSCTL_CREATE_USN_JOURNAL, &create, &mut [])?;
            ioctl(h, FSCTL_QUERY_USN_JOURNAL, &[], &mut out)?
        }
        Err(e) => return Err(e),
    };
    if read < 56 {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "cabeçalho do USN Journal incompleto"));
    }
    let id = u64::from_le_bytes(out[0..8].try_into().unwrap_or_default());
    let next = i64::from_le_bytes(out[16..24].try_into().unwrap_or_default());
    Ok((id, next))
}

/// Um registro do journal (USN_RECORD_V2).
#[derive(Debug)]
pub struct Change {
    pub recno: u32,
    pub parent: u32,
    pub reason: u32,
    pub attrs: u32,
    pub name: String,
}

/// Erro que exige reindexar o volume (journal recriado ou registros já descartados).
pub fn needs_rescan(e: &io::Error) -> bool {
    matches!(
        e.raw_os_error(),
        Some(ERROR_JOURNAL_ENTRY_DELETED) | Some(ERROR_JOURNAL_NOT_ACTIVE) | Some(ERROR_JOURNAL_DELETE_IN_PROGRESS)
    )
}

/// Lê as mudanças a partir de `start`. Retorna o próximo USN e as mudanças (sem bloquear).
pub fn read_changes(h: &File, journal: u64, start: i64, buf: &mut [u8]) -> io::Result<(i64, Vec<Change>)> {
    let req = ReadData {
        start_usn: start,
        reason_mask: 0xFFFF_FFFF,
        return_only_on_close: 0,
        timeout: 0,
        bytes_to_wait_for: 0,
        journal_id: journal,
        min_major: 2,
        max_major: 2,
        _padding: 0,
    };
    // SAFETY: ReadData é repr(C), tem 48 bytes e todos os bytes são inicializados.
    const _: () = assert!(size_of::<ReadData>() == 48);
    let input = unsafe { std::slice::from_raw_parts((&req as *const ReadData).cast::<u8>(), size_of::<ReadData>()) };
    let n = match ioctl(h, FSCTL_READ_USN_JOURNAL, input, buf) {
        Ok(n) => n,
        Err(e) if e.raw_os_error() == Some(38) => return Ok((start, Vec::new())), // ERROR_HANDLE_EOF
        Err(e) => return Err(e),
    };
    if n < 8 {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "resposta do USN Journal incompleta"));
    }
    let next = i64::from_le_bytes(buf[0..8].try_into().unwrap_or_default());
    let mut out = Vec::new();
    let mut off = 8;
    while off < n {
        if n - off < 60 {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "registro USN incompleto"));
        }
        let len = u32::from_le_bytes(buf[off..off + 4].try_into().unwrap_or_default()) as usize;
        if len < 60 || off + len > n {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "tamanho de registro USN inválido"));
        }
        let r = &buf[off..off + len];
        let major = u16::from_le_bytes([r[4], r[5]]);
        if major == 2 {
            let frn = u64::from_le_bytes(r[8..16].try_into().unwrap_or_default());
            let pfrn = u64::from_le_bytes(r[16..24].try_into().unwrap_or_default());
            let reason = u32::from_le_bytes(r[40..44].try_into().unwrap_or_default());
            let attrs = u32::from_le_bytes(r[52..56].try_into().unwrap_or_default());
            let nlen = u16::from_le_bytes([r[56], r[57]]) as usize;
            let noff = u16::from_le_bytes([r[58], r[59]]) as usize;
            if let (Ok(recno), Ok(parent), Some(raw)) = (
                u32::try_from(frn & 0xFFFF_FFFF_FFFF),
                u32::try_from(pfrn & 0xFFFF_FFFF_FFFF),
                r.get(noff..noff + nlen).filter(|_| noff >= 60 && nlen.is_multiple_of(2)),
            ) {
                let units: Vec<u16> = raw.as_chunks::<2>().0.iter().map(|c| u16::from_le_bytes(*c)).collect();
                let Ok(name) = String::from_utf16(&units) else { off += len; continue };
                out.push(Change {
                    recno,
                    parent,
                    reason,
                    attrs,
                    name,
                });
            }
        }
        off += len;
    }
    Ok((next, out))
}

/// Bytes que um arquivo esparso ou compactado ocupa. `None` se o Windows não informar.
fn occupied(path: &str) -> Option<u64> {
    const INVALID_FILE_SIZE: u32 = u32::MAX;
    // Prefixo de caminho longo: `path` é absoluto e vem do índice, já normalizado.
    let wide: Vec<u16> = r"\\?\".encode_utf16().chain(path.encode_utf16()).chain([0]).collect();
    let mut high = 0u32;
    // SAFETY: caminho terminado em zero e ponteiro de saída válido.
    let low = unsafe { GetCompressedFileSizeW(wide.as_ptr(), &mut high) };
    // 0xFFFFFFFF também pode ser um tamanho; descartar esse caso raro só mantém o valor anterior.
    (low != INVALID_FILE_SIZE).then(|| u64::from(high) << 32 | u64::from(low))
}

/// Aplica as mudanças no volume e atualiza tamanho/datas via `stat`.
/// Retorna `true` se algo mudou.
pub fn apply(vol: &mut Volume, changes: &[Change]) -> bool {
    let mut to_stat: HashSet<u32> = HashSet::new();
    let mut changed = false;
    for c in changes {
        if c.recno < crate::mft::FIRST_USER_RECORD { continue; }
        if c.reason & REASON_FILE_DELETE != 0 {
            if let Some(entry) = vol.get(c.recno) {
                if entry.is_dir() {
                    vol.remove_subtree(c.recno);
                } else {
                    vol.remove(c.recno);
                }
                to_stat.remove(&c.recno);
                changed = true;
            }
            continue;
        }
        if c.reason & REASON_RENAME_OLD_NAME != 0 && c.reason & REASON_RENAME_NEW_NAME == 0 {
            continue; // o registro com o nome novo vem em seguida
        }
        let parent_ok = c.parent == vol.root_idx || vol.get(c.parent).is_some_and(|p| p.is_dir());
        if !parent_ok || !crate::index::is_searchable_name(&c.name) {
            if let Some(e) = vol.get(c.recno) {
                if e.is_dir() { vol.remove_subtree(c.recno); } else { vol.remove(c.recno); }
                to_stat.remove(&c.recno);
                changed = true;
            }
            continue;
        }
        const RELEVANT: u32 = REASON_FILE_CREATE
            | REASON_RENAME_NEW_NAME
            | REASON_DATA_OVERWRITE
            | REASON_DATA_EXTEND
            | REASON_DATA_TRUNCATION
            | REASON_BASIC_INFO_CHANGE
            | REASON_CLOSE;
        let old = vol.get(c.recno);
        if c.reason & RELEVANT != 0 || old.is_none() {
            if old.is_none_or(|e| e.parent != c.parent || e.attrs != c.attrs || vol.name(e) != c.name) {
                vol.set(c.recno, c.parent, &c.name, c.attrs);
                changed = true;
            }
            to_stat.insert(c.recno);
        }
    }
    for recno in to_stat {
        let Some(path) = vol.full_path(recno) else { continue };
        if let Ok(md) = std::fs::symlink_metadata(&path) {
            let size = if md.is_dir() { 0 } else { md.file_size() };
            let times = (md.last_write_time(), md.creation_time());
            if vol.get(recno).is_some_and(|e| (e.size, e.mtime, e.ctime) != (size, times.0, times.1)) {
                vol.set_meta(recno, size, times.0, times.1);
                changed = true;
            }
            if !md.is_dir() && md.file_attributes() & (ATTR_SPARSE | ATTR_COMPRESSED) != 0 {
                if let Some(bytes) = occupied(&path) {
                    vol.set_on_disk(recno, bytes);
                    changed = true;
                }
            }
        }
    }
    changed
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::index::{Method, ATTR_DIRECTORY};

    #[test]
    fn occupied_bytes_of_a_sparse_file_are_far_below_its_size() {
        let path = std::env::temp_dir().join(format!("buscaultra-esparso-{}.bin", std::process::id()));
        let file = File::create(&path).unwrap();
        let mut returned = 0;
        // SAFETY: handle aberto para escrita; FSCTL_SET_SPARSE (0x900C4) não usa buffers.
        let ok = unsafe {
            DeviceIoControl(file.as_raw_handle(), 0x0009_00C4, std::ptr::null(), 0, std::ptr::null_mut(), 0, &mut returned, std::ptr::null_mut())
        };
        assert_ne!(ok, 0, "{}", io::Error::last_os_error());
        file.set_len(50 << 20).unwrap();
        drop(file);
        let bytes = occupied(path.to_str().unwrap());
        std::fs::remove_file(&path).unwrap();
        assert!(bytes.is_some_and(|b| b < 1 << 20), "{bytes:?}");
        assert_eq!(occupied(path.to_str().unwrap()), None, "arquivo que não existe");
    }

    #[test]
    fn deleting_a_directory_removes_all_descendants() {
        let root = crate::mft::ROOT_RECORD;
        let dir = crate::mft::FIRST_USER_RECORD;
        let mut volume = Volume::new("X:", Method::Mft, root);
        volume.set(dir, root, "pasta", ATTR_DIRECTORY);
        volume.set(dir + 1, dir, "arquivo.txt", 0);
        assert!(apply(&mut volume, &[Change {
            recno: dir, parent: root, reason: REASON_FILE_DELETE, attrs: ATTR_DIRECTORY, name: "pasta".into(),
        }]));
        assert!(volume.is_empty());
    }
}
