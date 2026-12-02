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
const FIRST_USER_RECORD: u32 = 24;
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
    let spc_raw = sector[0x0D];
    let spc = if spc_raw > 0x80 { 1u64 << (256 - spc_raw as u32) } else { spc_raw as u64 };
    let cluster = bps * spc;
    let mft_lcn = u64_at(sector, 0x30).ok_or_else(|| err("boot curto"))?;
    let cpr = sector[0x40] as i8;
    let record = if cpr < 0 { 1usize << (-cpr) as u32 } else { cpr as usize * cluster as usize };
    if cluster == 0 || !(256..=65536).contains(&record) {
        return Err(err("geometria NTFS inválida"));
    }
    Ok(Boot { cluster, record, mft_lcn })
}

/// Aplica o "update sequence array" (proteção contra escrita parcial de setor).
pub fn apply_fixups(rec: &mut [u8]) -> bool {
    let (Some(off), Some(cnt)) = (u16_at(rec, 4), u16_at(rec, 6)) else { return false };
    let (off, cnt) = (off as usize, cnt as usize);
    if cnt < 2 || off + cnt * 2 > rec.len() {
        return false;
    }
    let stride = rec.len() / (cnt - 1);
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
pub fn decode_runs(b: &[u8]) -> Vec<(Option<u64>, u64)> {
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
        lcn += off;
        out.push((Some(lcn as u64), len));
    }
    out
}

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
    pub fn_size: u64,
    pub mft_runs: Option<(Vec<(Option<u64>, u64)>, u64)>,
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
        base: if base_ref == 0 { recno } else { base_ref as u32 },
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
                let parent = (u64_at(v, 0)? & 0xFFFF_FFFF_FFFF) as u32;
                let fsize = u64_at(v, 48)?;
                let nlen = *v.get(64)? as usize;
                let ns = *v.get(65)?;
                let raw = v.get(66..66 + nlen * 2)?;
                let units: Vec<u16> = raw.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
                let better = match &p.name {
                    None => true,
                    Some((_, old_ns, _)) => *old_ns == 2 && ns != 2, // prefere nome longo ao 8.3
                };
                if better {
                    p.name = Some((parent, ns, String::from_utf16_lossy(&units)));
                    p.fn_size = fsize;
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
    let mut boot_sec = vec![0u8; 512];
    r.seek(SeekFrom::Start(0))?;
    r.read_exact(&mut boot_sec)?;
    let boot = read_boot(&boot_sec)?;

    // Registro 0 = a própria $MFT: dela tiramos onde estão os demais registros.
    let mut rec0 = vec![0u8; boot.record.max(boot.cluster as usize)];
    r.seek(SeekFrom::Start(boot.mft_lcn * boot.cluster))?;
    r.read_exact(&mut rec0)?;
    let mut rec0 = rec0[..boot.record].to_vec();
    if !apply_fixups(&mut rec0) {
        return Err(err("registro $MFT corrompido"));
    }
    let (runs, mft_size) = parse_record(&rec0, 0)
        .and_then(|p| p.mft_runs)
        .ok_or_else(|| err("$MFT sem runs de dados"))?;
    let total_records = (mft_size / boot.record as u64) as usize;

    let mut vol = Volume::new(root, Method::Mft, ROOT_RECORD);
    vol.reserve(total_records);
    // namespace do nome escolhido e "tamanho veio de $DATA"
    let mut name_ns = vec![255u8; total_records];
    let mut has_data = vec![false; total_records];

    let mut next_rec: u64 = 0;
    let mut buf = vec![0u8; CHUNK];
    for (lcn, clusters) in runs {
        let bytes = clusters * boot.cluster;
        let Some(lcn) = lcn else {
            next_rec += bytes / boot.record as u64;
            continue;
        };
        let mut done = 0u64;
        while done < bytes && (next_rec as usize) < total_records {
            let want = ((bytes - done) as usize).min(CHUNK);
            r.seek(SeekFrom::Start(lcn * boot.cluster + done))?;
            r.read_exact(&mut buf[..want])?;
            let first = next_rec as usize;
            let n = (want / boot.record).min(total_records - first);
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
    if e.attrs & ATTR_DIRECTORY != 0 {
        e.size = 0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
