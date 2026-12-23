//! Topologia do processador pelo Windows: núcleos físicos, pacotes, classe de eficiência por processador lógico e caches.

use std::mem::size_of;

use windows::Win32::System::SystemInformation::{
    GROUP_AFFINITY, GetLogicalProcessorInformationEx, RelationAll, RelationCache,
    RelationProcessorCore, RelationProcessorPackage, SYSTEM_LOGICAL_PROCESSOR_INFORMATION_EX,
};
use windows::Win32::System::Threading::{ALL_PROCESSOR_GROUPS, GetActiveProcessorCount};

const BYTES_PER_KB: u32 = 1024;
const HEADER_BYTES: usize = 8;
const CACHE_LEVEL_1: u8 = 1;
const CACHE_LEVEL_2: u8 = 2;
const CACHE_LEVEL_3: u8 = 3;

/// Topologia lida do sistema. Caches em KB somados por nível (todas as instâncias); 0 = sem dado.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Topology {
    pub sockets: u32,
    pub cores: u32,
    /// Classe de eficiência de cada processador lógico, ordenado por (grupo, índice).
    pub logical_classes: Vec<u8>,
    pub l1_kb: u32,
    pub l2_kb: u32,
    pub l3_kb: u32,
}

/// Topologia do sistema. Sem a API, cada processador lógico vira um núcleo de um pacote.
pub fn read() -> Topology {
    read_records().unwrap_or_else(fallback)
}

fn fallback() -> Topology {
    // ponytail: sem a API não há classes de eficiência nem SMT; tudo vira núcleo único.
    let logical = unsafe { GetActiveProcessorCount(ALL_PROCESSOR_GROUPS) };
    Topology {
        sockets: 1,
        cores: logical,
        logical_classes: vec![0; logical as usize],
        ..Default::default()
    }
}

fn read_records() -> Option<Topology> {
    let mut len = 0u32;
    // A primeira chamada só informa o tamanho; o erro esperado é de buffer insuficiente.
    let _ = unsafe { GetLogicalProcessorInformationEx(RelationAll, None, &mut len) };
    if len == 0 {
        return None;
    }
    // u64 dá o alinhamento de 8 bytes que os registros exigem.
    let mut buf = vec![0u64; (len as usize).div_ceil(size_of::<u64>())];
    if let Err(error) = unsafe {
        GetLogicalProcessorInformationEx(RelationAll, Some(buf.as_mut_ptr().cast()), &mut len)
    } {
        eprintln!("buscaultra: falha ao ler a topologia da CPU: {error}");
        return None;
    }
    // SAFETY: `len` não passa do tamanho do buffer (a API informou o que escreveu) e o buffer fica vivo até o fim da função.
    let bytes = unsafe { std::slice::from_raw_parts(buf.as_ptr().cast::<u8>(), len as usize) };
    parse(bytes)
}

fn parse(bytes: &[u8]) -> Option<Topology> {
    let mut topo = Topology::default();
    // (grupo, índice no grupo, classe de eficiência)
    let mut processors: Vec<(u16, u8, u8)> = Vec::new();
    let mut offset = 0usize;
    while let Some(size) = record_size(bytes, offset) {
        // SAFETY: o registro cabe em `bytes` (conferido por `record_size`) e começa em múltiplo de 8 no buffer alinhado.
        let rec = unsafe {
            &*(bytes.as_ptr().add(offset) as *const SYSTEM_LOGICAL_PROCESSOR_INFORMATION_EX)
        };
        if rec.Relationship == RelationProcessorCore {
            add_core(rec, &mut topo, &mut processors);
        } else if rec.Relationship == RelationProcessorPackage {
            topo.sockets += 1;
        } else if rec.Relationship == RelationCache {
            add_cache(rec, &mut topo);
        }
        offset += size;
    }
    processors.sort_unstable_by_key(|p| (p.0, p.1));
    topo.logical_classes = processors.iter().map(|p| p.2).collect();
    if topo.logical_classes.is_empty() {
        return None;
    }
    if topo.sockets == 0 {
        topo.sockets = 1;
    }
    Some(topo)
}

/// Tamanho do registro em `offset`, se o cabeçalho cabe e o registro cabe no buffer.
fn record_size(bytes: &[u8], offset: usize) -> Option<usize> {
    if offset + HEADER_BYTES > bytes.len() {
        return None;
    }
    let size_bytes: [u8; 4] = bytes[offset + 4..offset + 8].try_into().ok()?;
    let size = u32::from_le_bytes(size_bytes) as usize;
    (size >= HEADER_BYTES && offset + size <= bytes.len()).then_some(size)
}

fn add_core(
    rec: &SYSTEM_LOGICAL_PROCESSOR_INFORMATION_EX,
    topo: &mut Topology,
    processors: &mut Vec<(u16, u8, u8)>,
) {
    topo.cores += 1;
    // SAFETY: o registro é de relacionamento Processor, então a união tem esse membro.
    let p = unsafe { &rec.Anonymous.Processor };
    let masks = group_masks(rec, p.GroupMask.as_ptr(), p.GroupCount);
    for mask in masks {
        for bit in 0..usize::BITS {
            if mask.Mask & (1usize << bit) != 0 {
                processors.push((mask.Group, bit as u8, p.EfficiencyClass));
            }
        }
    }
}

fn add_cache(rec: &SYSTEM_LOGICAL_PROCESSOR_INFORMATION_EX, topo: &mut Topology) {
    // SAFETY: o registro é de relacionamento Cache, então a união tem esse membro.
    let cache = unsafe { &rec.Anonymous.Cache };
    let kb = cache.CacheSize / BYTES_PER_KB;
    match cache.Level {
        CACHE_LEVEL_1 => topo.l1_kb += kb,
        CACHE_LEVEL_2 => topo.l2_kb += kb,
        CACHE_LEVEL_3 => topo.l3_kb += kb,
        _ => {}
    }
}

/// Máscaras de grupo de um registro: `count` entradas, limitadas ao tamanho do próprio registro.
fn group_masks(
    rec: &SYSTEM_LOGICAL_PROCESSOR_INFORMATION_EX,
    start: *const GROUP_AFFINITY,
    count: u16,
) -> &[GROUP_AFFINITY] {
    let end = std::ptr::from_ref(rec) as usize + rec.Size as usize;
    let room = end.saturating_sub(start as usize) / size_of::<GROUP_AFFINITY>();
    let len = usize::from(count).min(room);
    // SAFETY: `start` aponta para a máscara dentro do registro e `len` não passa do fim dele.
    unsafe { std::slice::from_raw_parts(start, len) }
}
