//! Leitor da MFT (Master File Table) do NTFS.
//!
//! Lê o volume bruto (`\\.\C:`) — ou uma imagem de disco nos testes — sem passar
//! pela API de diretórios: setor de boot → registro 0 (`$MFT`) → runs de dados
//! → todos os registros. De cada registro extrai `$STANDARD_INFORMATION`
//! (datas e atributos), `$FILE_NAME` (nome e pasta-pai) e `$DATA` (tamanho).
//! Um volume com milhões de arquivos é lido em poucos segundos.

use std::io::{self, Read, Seek, SeekFrom};

use rayon::prelude::*;

use crate::index::{Method, Volume, ATTR_DIRECTORY};

/// Registro raiz (`.`) no NTFS.
pub const ROOT_RECORD: u32 = 5;
/// Registros reservados para metadados do NTFS (`$MFT`, `$LogFile`, ...).
pub(crate) const FIRST_USER_RECORD: u32 = 24;
const CHUNK: usize = 8 << 20;

fn err(msg: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, msg.to_string())
}

#[inline]
fn u16_at(b: &[u8], o: usize) -> Option<u16> {
    Some(u16::from_le_bytes(b.get(o..o + 2)?.try_into().ok()?))
}
#[inline]
fn u32_at(b: &[u8], o: usize) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(o..o + 4)?.try_into().ok()?))
}
#[inline]
fn u64_at(b: &[u8], o: usize) -> Option<u64> {
    Some(u64::from_le_bytes(b.get(o..o + 8)?.try_into().ok()?))
}

/// Geometria lida do setor de boot.
#[derive(Debug, Clone, Copy)]
pub struct Boot {
    pub cluster: u64,
    pub record: usize,
    pub mft_lcn: u64,
}

pub fn read_boot(sector: &[u8]) -> io::Result<Boot> {
    if sector.get(3..11) != Some(b"NTFS    ") {
        return Err(err("não é NTFS"));
    }
    let bps = u16_at(sector, 0x0B).ok_or_else(|| err("boot curto"))? as u64;
    if !(512..=4096).contains(&bps) || !bps.is_power_of_two() {
        return Err(err("tamanho de setor NTFS inválido"));
    }
    let spc_raw = *sector.get(0x0D).ok_or_else(|| err("boot curto"))?;
    let spc = if spc_raw > 0x80 {
        1u64.checked_shl(256 - u32::from(spc_raw)).ok_or_else(|| err("cluster NTFS inválido"))?
    } else {
        u64::from(spc_raw)
    };
    if !spc.is_power_of_two() || spc > (2 << 20) / bps {
        return Err(err("cluster NTFS inválido"));
    }
    let cluster = bps * spc;
    let mft_lcn = u64_at(sector, 0x30).ok_or_else(|| err("boot curto"))?;
    let cpr = *sector.get(0x40).ok_or_else(|| err("boot curto"))? as i8;
    let record = if cpr < 0 {
        1usize.checked_shl(cpr.unsigned_abs().into()).ok_or_else(|| err("registro NTFS inválido"))?
    } else {
        cpr as usize * cluster as usize
    };
    if !(256..=65536).contains(&record) || !record.is_power_of_two() {
        return Err(err("geometria NTFS inválida"));
    }
    Ok(Boot { cluster, record, mft_lcn })
}

/// Aplica o "update sequence array" (proteção contra escrita parcial de setor).
pub fn apply_fixups(rec: &mut [u8]) -> bool {
    let (Some(off), Some(cnt)) = (u16_at(rec, 4), u16_at(rec, 6)) else { return false };
    let (off, cnt) = (off as usize, cnt as usize);
    if cnt < 2 || off < 8 || off + cnt * 2 > rec.len() || !rec.len().is_multiple_of(cnt - 1) {
        return false;
    }
    let stride = rec.len() / (cnt - 1);
    if stride < 2 || off + cnt * 2 > stride - 2 {
        return false;
    }
    let usn = [rec[off], rec[off + 1]];
    for i in 1..cnt {
        let end = i * stride;
        if end > rec.len() || rec[end - 2..end] != usn {
            return false;
        }
        rec[end - 2] = rec[off + i * 2];
        rec[end - 1] = rec[off + i * 2 + 1];
    }
    true
}

/// Decodifica a lista de runs de um atributo não-residente: `(lcn, clusters)`; lcn `None` = esparso.
type DataRun = (Option<u64>, u64);

pub fn decode_runs(b: &[u8]) -> Vec<DataRun> {
    let mut out = Vec::new();
    let mut pos = 0;
    let mut lcn: i64 = 0;
    while let Some(&h) = b.get(pos) {
        if h == 0 {
            break;
        }
        let (ls, os) = ((h & 0xF) as usize, (h >> 4) as usize);
        pos += 1;
        if ls == 0 || ls > 8 || os > 8 || pos + ls + os > b.len() {
            break;
        }
        let mut len: u64 = 0;
        for k in 0..ls {
            len |= (b[pos + k] as u64) << (8 * k);
        }
        pos += ls;
        if os == 0 {
            out.push((None, len));
            continue;
        }
        let mut off: i64 = 0;
        for k in 0..os {
            off |= (b[pos + k] as i64) << (8 * k);
        }
        if b[pos + os - 1] & 0x80 != 0 && os < 8 {
            off |= -1i64 << (8 * os); // extensão de sinal
        }
        pos += os;
        let Some(next) = lcn.checked_add(off).filter(|&lcn| lcn >= 0) else { break };
        lcn = next;
        out.push((Some(lcn as u64), len));
    }
    out
}

/// Bits do cabeçalho do `$DATA`: esparso (0x8000) e compactado (0x00FF).
const DATA_SPARSE_OR_COMPRESSED: u16 = 0x80FF;

/// Dados extraídos de um registro.
#[derive(Default, Debug)]
pub struct Parsed {
    pub recno: u32,
    /// Registro base (≠ recno quando este é um registro de extensão).
    pub base: u32,
    pub is_dir: bool,
    pub name: Option<(u32, u8, String)>,
    pub std: Option<(u64, u64, u32)>,
    pub data_size: Option<u64>,
    /// Bytes ocupados, só quando o `$DATA` é esparso ou compactado.
    pub on_disk: Option<u64>,
    pub fn_size: u64,
    pub mft_runs: Option<(Vec<DataRun>, u64)>,
}

/// Interpreta um registro de MFT (já com fixups). `None` se livre/inválido.
pub fn parse_record(rec: &[u8], recno: u32) -> Option<Parsed> {
    if rec.get(0..4)? != b"FILE" {
        return None;
    }
    let flags = u16_at(rec, 0x16)?;
    if flags & 1 == 0 {
        return None; // não está em uso
    }
    let base_ref = u64_at(rec, 0x20)? & 0xFFFF_FFFF_FFFF;
    let mut p = Parsed {
        recno,
        base: if base_ref == 0 { recno } else { u32::try_from(base_ref).ok()? },
        is_dir: flags & 2 != 0,
        ..Default::default()
    };
    let mut off = u16_at(rec, 0x14)? as usize;
    while off + 16 <= rec.len() {
        let ty = u32_at(rec, off)?;
        if ty == 0xFFFF_FFFF {
            break;
        }
        let len = u32_at(rec, off + 4)? as usize;
        if len < 16 || off + len > rec.len() {
            break;
        }
        let a = &rec[off..off + len];
        let nonres = a[8] != 0;
        let name_len = a[9];
        match (ty, nonres) {
            (0x10, false) => {
                let v = resident(a)?;
                p.std = Some((u64_at(v, 0)?, u64_at(v, 8)?, u32_at(v, 32)?));
            }
            (0x30, false) => {
                let v = resident(a)?;
                let parent = u32::try_from(u64_at(v, 0)? & 0xFFFF_FFFF_FFFF).ok();
                let fsize = u64_at(v, 48)?;
                let nlen = *v.get(64)? as usize;
                let ns = *v.get(65)?;
                let raw = v.get(66..66 + nlen * 2)?;
                let units: Vec<u16> = raw.as_chunks::<2>().0.iter().map(|c| u16::from_le_bytes(*c)).collect();
                let better = match &p.name {
                    None => true,
                    Some((_, old_ns, _)) => *old_ns == 2 && ns != 2, // prefere nome longo ao 8.3
                };
                if better {
                    if let (Some(parent), Ok(name)) = (parent, String::from_utf16(&units)) {
                        if crate::index::is_searchable_name(&name) {
                            p.name = Some((parent, ns, name));
                            p.fn_size = fsize;
                        }
                    }
                }
            }
            (0x80, false) if name_len == 0 => {
                p.data_size = Some(u32_at(a, 0x10)? as u64);
            }
            (0x80, true) if name_len == 0 => {
                let start_vcn = u64_at(a, 0x10)?;
                if start_vcn == 0 {
                    let size = u64_at(a, 0x30)?;
                    p.data_size = Some(size);
                    if u16_at(a, 0x0C)? & DATA_SPARSE_OR_COMPRESSED != 0 {
                        // Campo que só existe com unidade de compressão; sem ela, fica o tamanho.
                        p.on_disk = u64_at(a, 0x40).filter(|_| u16_at(a, 0x20).is_some_and(|runs| runs >= 0x48));
                    }
                    if recno == 0 {
                        let ro = u16_at(a, 0x20)? as usize;
                        p.mft_runs = Some((decode_runs(a.get(ro..)?), size));
                    }
                }
            }
            _ => {}
        }
        off += len;
    }
    Some(p)
}

fn resident(a: &[u8]) -> Option<&[u8]> {
    let vlen = u32_at(a, 0x10)? as usize;
    let voff = u16_at(a, 0x14)? as usize;
    a.get(voff..voff + vlen)
}

/// Lê a MFT inteira e monta o volume. `root` é como `C:`.
pub fn scan<R: Read + Seek>(mut r: R, root: &str) -> io::Result<Volume> {
    let mut boot_sec = vec![0u8; 4096];
    r.seek(SeekFrom::Start(0))?;
    r.read_exact(&mut boot_sec)?;
    let boot = read_boot(&boot_sec)?;

    // Registro 0 = a própria $MFT: dela tiramos onde estão os demais registros.
    let mut rec0 = vec![0u8; boot.record.max(boot.cluster as usize)];
    let mft_offset = boot.mft_lcn.checked_mul(boot.cluster).ok_or_else(|| err("posição da MFT inválida"))?;
    r.seek(SeekFrom::Start(mft_offset))?;
    r.read_exact(&mut rec0)?;
    let mut rec0 = rec0[..boot.record].to_vec();
    if !apply_fixups(&mut rec0) {
        return Err(err("registro $MFT corrompido"));
    }
    let (runs, mft_size) = parse_record(&rec0, 0)
        .and_then(|p| p.mft_runs)
        .ok_or_else(|| err("$MFT sem runs de dados"))?;
    let record_size = boot.record as u64;
    let total_records = u32::try_from(mft_size / record_size).map_err(|_| err("MFT com registros demais"))? as usize;
    if total_records <= ROOT_RECORD as usize {
        return Err(err("MFT pequena demais para conter o diretório raiz"));
    }

    let mut vol = Volume::new(root, Method::Mft, ROOT_RECORD);
    // Cresce conforme os runs são lidos, sem alocar pelo tamanho declarado no registro 0.
    let mut name_ns = Vec::new();
    let mut has_data = Vec::new();

    let mut next_rec: u64 = 0;
    let mut buf = vec![0u8; CHUNK];
    for (lcn, clusters) in runs {
        let bytes = clusters.checked_mul(boot.cluster).ok_or_else(|| err("run da MFT longo demais"))?;
        if bytes % record_size != 0 {
            return Err(err("run da MFT desalinhado"));
        }
        let Some(lcn) = lcn else {
            next_rec = next_rec.saturating_add(bytes / record_size).min(total_records as u64);
            continue;
        };
        let run_offset = lcn.checked_mul(boot.cluster).ok_or_else(|| err("posição do run da MFT inválida"))?;
        let mut done = 0u64;
        while done < bytes && (next_rec as usize) < total_records {
            let want = (bytes - done).min(CHUNK as u64) as usize;
            let position = run_offset.checked_add(done).ok_or_else(|| err("posição do registro da MFT inválida"))?;
            r.seek(SeekFrom::Start(position))?;
            r.read_exact(&mut buf[..want])?;
            let first = next_rec as usize;
            let n = (want / boot.record).min(total_records - first);
            let end = first + n;
            vol.try_reserve(end)?;
            name_ns.try_reserve_exact(end - name_ns.len()).map_err(io::Error::other)?;
            name_ns.resize(end, 255);
            has_data.try_reserve_exact(end - has_data.len()).map_err(io::Error::other)?;
            has_data.resize(end, false);
            let parsed: Vec<Parsed> = buf[..n * boot.record]
                .par_chunks_mut(boot.record)
                .enumerate()
                .filter_map(|(k, rec)| {
                    if !apply_fixups(rec) {
                        return None;
                    }
                    parse_record(rec, (first + k) as u32)
                })
                .collect();
            for p in parsed {
                merge(&mut vol, &mut name_ns, &mut has_data, p);
            }
            next_rec += n as u64;
            done += want as u64;
        }
    }
    if next_rec < total_records as u64 {
        return Err(err("runs da MFT incompletos"));
    }
    // Remove metadados do NTFS e órfãos.
    for i in 0..FIRST_USER_RECORD.min(vol.entries.len() as u32) {
        if i != ROOT_RECORD {
            vol.remove(i);
        }
    }
    vol.set(ROOT_RECORD, crate::index::NO_PARENT, "", ATTR_DIRECTORY);
    vol.prune_unreachable();
    Ok(vol)
}

fn merge(vol: &mut Volume, name_ns: &mut [u8], has_data: &mut [bool], p: Parsed) {
    let b = p.base as usize;
    if b >= name_ns.len() {
        return;
    }
    let base_is_record = p.base == p.recno;
    if let Some((parent, ns, name)) = p.name {
        let better = name_ns[b] == 255 || (name_ns[b] == 2 && ns != 2);
        if better {
            let attrs = vol.entries.get(b).map_or(0, |e| e.attrs);
            vol.set(p.base, parent, &name, attrs | if p.is_dir { ATTR_DIRECTORY } else { 0 });
            name_ns[b] = ns;
            if !has_data[b] && !p.is_dir {
                if let Some(e) = vol.entries.get_mut(b) {
                    e.size = p.fn_size;
                }
            }
        }
    }
    let Some(e) = vol.entries.get_mut(b) else { return };
    if base_is_record {
        if p.is_dir {
            e.attrs |= ATTR_DIRECTORY;
        }
        if let Some((ctime, mtime, attrs)) = p.std {
            e.ctime = ctime;
            e.mtime = mtime;
            e.attrs = attrs | (e.attrs & ATTR_DIRECTORY);
        }
    }
    if let Some(size) = p.data_size {
        if e.attrs & ATTR_DIRECTORY == 0 && !p.is_dir {
            e.size = size;
            has_data[b] = true;
        }
    }
    let on_disk = p.on_disk.filter(|_| e.attrs & ATTR_DIRECTORY == 0);
    if e.attrs & ATTR_DIRECTORY != 0 {
        e.size = 0;
    }
    if let Some(bytes) = on_disk {
        vol.set_on_disk(p.base, bytes);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_short_or_invalid_boot_geometry_and_fixups() {
        let mut boot = [0u8; 512];
        boot[3..11].copy_from_slice(b"NTFS    ");
        boot[0x0B..0x0D].copy_from_slice(&512u16.to_le_bytes());
        boot[0x0D] = 8;
        assert!(read_boot(&boot[..0x40]).is_err());
        boot[0x40] = 0x80;
        assert!(read_boot(&boot).is_err());
        boot[0x40] = (-10i8) as u8;
        assert_eq!(read_boot(&boot).unwrap().record, 1024);
        boot[0x0D] = 0x81;
        assert!(read_boot(&boot).is_err());

        let mut record = [0u8; 64];
        record[4..6].copy_from_slice(&8u16.to_le_bytes());
        record[6..8].copy_from_slice(&32u16.to_le_bytes());
        assert!(!apply_fixups(&mut record));
    }

    /// Registro com um `$DATA` não residente de 10 MB, dos quais 64 KB ocupados.
    fn record_with_data(attr_flags: u16, runs_at: u16) -> Vec<u8> {
        let mut r = vec![0u8; 1024];
        r[..4].copy_from_slice(b"FILE");
        r[0x14..0x16].copy_from_slice(&0x38u16.to_le_bytes());
        r[0x16..0x18].copy_from_slice(&1u16.to_le_bytes());
        let a = &mut r[0x38..0x38 + 0x50];
        a[..4].copy_from_slice(&0x80u32.to_le_bytes());
        a[4..8].copy_from_slice(&0x50u32.to_le_bytes());
        a[8] = 1;
        a[0x0C..0x0E].copy_from_slice(&attr_flags.to_le_bytes());
        a[0x20..0x22].copy_from_slice(&runs_at.to_le_bytes());
        a[0x30..0x38].copy_from_slice(&(10u64 << 20).to_le_bytes());
        a[0x40..0x48].copy_from_slice(&(64u64 << 10).to_le_bytes());
        r[0x88..0x8C].copy_from_slice(&u32::MAX.to_le_bytes());
        r
    }

    #[test]
    fn sparse_data_reports_the_occupied_bytes() {
        let read = |flags, runs_at| {
            let p = parse_record(&record_with_data(flags, runs_at), 100).unwrap();
            (p.data_size, p.on_disk)
        };
        assert_eq!(read(0x8000, 0x48), (Some(10 << 20), Some(64 << 10)), "esparso");
        assert_eq!(read(0x0001, 0x48), (Some(10 << 20), Some(64 << 10)), "compactado");
        assert_eq!(read(0, 0x40), (Some(10 << 20), None), "comum");
        assert_eq!(read(0x8000, 0x40), (Some(10 << 20), None), "sem o campo extra");
    }

    #[test]
    fn runs_with_negative_offsets() {
        // 0x21: len 1 byte, off 2 bytes. run1: 0x10 clusters @ 0x1000; run2: 0x08 @ -0x100 relativo
        let b = [0x21, 0x10, 0x00, 0x10, 0x21, 0x08, 0x00, 0xFF, 0x01, 0x05, 0x00];
        let r = decode_runs(&b);
        assert_eq!(r[0], (Some(0x1000), 0x10));
        assert_eq!(r[1], (Some(0x0F00), 0x08));
        assert_eq!(r[2], (None, 5));
    }

    #[test]
    fn fixups_restore_sector_tails() {
        let mut rec = vec![0u8; 1024];
        rec[4..6].copy_from_slice(&0x30u16.to_le_bytes());
        rec[6..8].copy_from_slice(&3u16.to_le_bytes());
        rec[0x30..0x32].copy_from_slice(&[0xAB, 0xCD]);
        rec[0x32..0x34].copy_from_slice(&[1, 2]);
        rec[0x34..0x36].copy_from_slice(&[3, 4]);
        rec[510..512].copy_from_slice(&[0xAB, 0xCD]);
        rec[1022..1024].copy_from_slice(&[0xAB, 0xCD]);
        assert!(apply_fixups(&mut rec));
        assert_eq!(&rec[510..512], &[1, 2]);
        assert_eq!(&rec[1022..1024], &[3, 4]);
    }
}

#[cfg(test)]
mod image_tests {
    /// Usa a imagem criada por `scripts/mk-ntfs-image.sh` (WSL + ntfs-3g), se existir.
    #[test]
    fn scans_real_ntfs_image() {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../target/ntfs-test/t.img");
        let Ok(f) = std::fs::File::open(path) else {
            eprintln!("imagem NTFS ausente, teste pulado");
            return;
        };
        let vol = super::scan(std::io::BufReader::new(f), "X:").unwrap();
        let find = |n: &str| (0..vol.entries.len() as u32).find(|&i| vol.get(i).is_some_and(|e| vol.name(e) == n));
        let rel = find("Relatório Final.txt").expect("arquivo com acento");
        assert_eq!(vol.full_path(rel).unwrap(), r"X:\Users\Ana\Documentos\Relatório Final.txt");
        assert_eq!(vol.get(rel).unwrap().size, "olá mundo\n".len() as u64);
        assert!(vol.get(rel).unwrap().mtime > 0);
        let big = find("grande.bin").unwrap();
        assert_eq!(vol.get(big).unwrap().size, 300_000);
        assert!(find("arquivo_1500.rs").is_some());
        assert!(find("$MFT").is_none());
        assert!(find("$UsnJrnl").is_none());
        assert!(vol.len() >= 1500 + 6, "len = {}", vol.len());
    }
}
