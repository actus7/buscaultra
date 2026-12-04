//! Chamadas D3DKMT de leitura para GPU e NPU. Nenhuma altera o adaptador.
//! Quem chama decide antes se o adaptador pode ser consultado (ver `device.rs`).

use windows::Wdk::Graphics::Direct3D::{
    D3DKMTCloseAdapter, D3DKMTEnumAdapters2, D3DKMTQueryAdapterInfo, D3DKMTQueryStatistics,
    D3DKMT_ADAPTERINFO, D3DKMT_ADAPTERREGISTRYINFO, D3DKMT_ADAPTERTYPE, D3DKMT_ADAPTER_PERFDATA,
    D3DKMT_CLOSEADAPTER, D3DKMT_ENUMADAPTERS2, D3DKMT_NODEMETADATA, D3DKMT_NODE_PERFDATA,
    D3DKMT_QUERYADAPTERINFO, D3DKMT_QUERYSTATISTICS, D3DKMT_QUERYSTATISTICS_ADAPTER,
    D3DKMT_QUERYSTATISTICS_NODE, D3DKMT_QUERYSTATISTICS_SEGMENT, D3DKMT_QUERYSTATISTICS_TYPE,
    D3DKMT_SEGMENTGROUPSIZEINFO, D3DKMT_SEGMENTSIZEINFO, DXGK_ENGINE_TYPE,
    KMTQAITYPE_ADAPTERPERFDATA, KMTQAITYPE_ADAPTERREGISTRYINFO, KMTQAITYPE_ADAPTERTYPE,
    KMTQAITYPE_GETSEGMENTGROUPSIZE, KMTQAITYPE_GETSEGMENTSIZE, KMTQAITYPE_NODEMETADATA,
    KMTQAITYPE_NODEPERFDATA, KMTQUERYADAPTERINFOTYPE,
};
use windows::Win32::Foundation::LUID;

/// Bits de `D3DKMT_ADAPTERTYPE`.
const ADAPTER_RENDER: u32 = 0x1;
const ADAPTER_SOFTWARE: u32 = 0x4;
/// Bits de `D3DKMT_ADAPTERTYPE` de adaptador que o Windows desliga quando ocioso.
const HYBRID_DISCRETE: u32 = 0x10;
const RUNTIME_POWER_MANAGEMENT: u32 = 0x2000;

/// Um adaptador aberto. Quem recebe deve fechar o `handle` com `close` quando não usar mais.
pub(crate) struct KmtAdapter {
    pub handle: u32,
    pub luid: LUID,
    pub adapter_type: u32,
}

impl KmtAdapter {
    pub fn key(&self) -> u64 {
        luid_key(self.luid)
    }

    /// Renderiza e não é software: o que o Gerenciador de Tarefas mostra como GPU.
    pub fn is_hardware_renderer(&self) -> bool {
        self.adapter_type & ADAPTER_RENDER != 0 && self.adapter_type & ADAPTER_SOFTWARE == 0
    }

    /// O Windows pode desligar este adaptador (D3) quando está ocioso.
    pub fn powers_down(&self) -> bool {
        powers_down(self.adapter_type)
    }
}

pub(crate) fn powers_down(adapter_type: u32) -> bool {
    adapter_type & (HYBRID_DISCRETE | RUNTIME_POWER_MANAGEMENT) != 0
}

/// Texto UTF-16, cortado no primeiro NUL, para `String`.
fn from_wide(buf: &[u16]) -> String {
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..end])
}

pub(crate) fn luid_key(luid: LUID) -> u64 {
    (u64::from(luid.HighPart as u32) << 32) | u64::from(luid.LowPart)
}

/// Abre todos os adaptadores WDDM. Vazio se a lista não puder ser lida.
pub(crate) fn open_all() -> Vec<KmtAdapter> {
    // A contagem pode mudar entre as duas chamadas (driver atualizando); tenta de novo.
    for _ in 0..3 {
        let mut e = D3DKMT_ENUMADAPTERS2 {
            NumAdapters: 0,
            pAdapters: std::ptr::null_mut(),
        };
        // SAFETY: `e` é local; com `pAdapters` nulo a chamada só informa a contagem.
        if unsafe { D3DKMTEnumAdapters2(&mut e) }.0 < 0 {
            return Vec::new();
        }
        if e.NumAdapters == 0 {
            return Vec::new();
        }
        let mut list = vec![D3DKMT_ADAPTERINFO::default(); e.NumAdapters as usize];
        e.pAdapters = list.as_mut_ptr();
        // SAFETY: `list` fica vivo na chamada e tem a contagem devolvida pela primeira.
        if unsafe { D3DKMTEnumAdapters2(&mut e) }.0 >= 0 {
            list.truncate(e.NumAdapters as usize);
            return list.iter().map(with_type).collect();
        }
    }
    Vec::new()
}

fn with_type(info: &D3DKMT_ADAPTERINFO) -> KmtAdapter {
    let mut kind = D3DKMT_ADAPTERTYPE::default();
    let adapter_type = if query_info(info.hAdapter, KMTQAITYPE_ADAPTERTYPE, &mut kind) {
        // SAFETY: `kind` foi preenchido por `query_info` com sucesso; a união é só bits.
        unsafe { kind.Anonymous.Value }
    } else {
        0
    };
    KmtAdapter {
        handle: info.hAdapter,
        luid: info.AdapterLuid,
        adapter_type,
    }
}

pub(crate) fn close(handle: u32) {
    let close = D3DKMT_CLOSEADAPTER { hAdapter: handle };
    // SAFETY: `close` é uma struct válida com o handle devolvido pelo enumerador.
    let _ = unsafe { D3DKMTCloseAdapter(&close) };
}

pub(crate) fn query_info<T>(handle: u32, kind: KMTQUERYADAPTERINFOTYPE, data: &mut T) -> bool {
    let mut q = D3DKMT_QUERYADAPTERINFO {
        hAdapter: handle,
        Type: kind,
        pPrivateDriverData: (data as *mut T).cast(),
        PrivateDriverDataSize: size_of::<T>() as u32,
    };
    // SAFETY: `data` fica vivo na chamada e tem o tamanho informado em `PrivateDriverDataSize`.
    unsafe { D3DKMTQueryAdapterInfo(&mut q) }.0 >= 0
}

/// Nome do adaptador do registro (`AdapterString`), ou vazio.
pub(crate) fn adapter_name(handle: u32) -> String {
    let mut registry: Box<D3DKMT_ADAPTERREGISTRYINFO> = Box::new(unsafe { std::mem::zeroed() });
    // SAFETY: `D3DKMT_ADAPTERREGISTRYINFO` aceita zero como valor inicial (struct de C plana).
    if query_info(handle, KMTQAITYPE_ADAPTERREGISTRYINFO, registry.as_mut()) {
        from_wide(&registry.AdapterString)
    } else {
        String::new()
    }
}

/// Memória dedicada e compartilhada totais, em bytes.
pub(crate) fn memory_totals(handle: u32) -> (u64, u64) {
    let mut sizes = D3DKMT_SEGMENTSIZEINFO::default();
    let mut groups = D3DKMT_SEGMENTGROUPSIZEINFO::default();
    let sized = query_info(handle, KMTQAITYPE_GETSEGMENTSIZE, &mut sizes);
    let _ = query_info(handle, KMTQAITYPE_GETSEGMENTGROUPSIZE, &mut groups);
    if sized {
        (sizes.DedicatedVideoMemorySize, sizes.SharedSystemMemorySize)
    } else {
        (0, 0)
    }
}

/// Número de nós (engines) e de segmentos de memória do adaptador.
pub(crate) fn adapter_counts(luid: LUID) -> Option<(u32, u32)> {
    let mut q = statistics_query(D3DKMT_QUERYSTATISTICS_ADAPTER, luid);
    // SAFETY: `q` é local e tem o tipo de consulta de adaptador.
    if unsafe { D3DKMTQueryStatistics(&raw mut q) }.0 < 0 {
        return None;
    }
    // SAFETY: a união `QueryResult` foi preenchida pela chamada bem-sucedida acima.
    let info = unsafe { &q.QueryResult.AdapterInformation };
    Some((info.NodeCount, info.NbSegments))
}

/// Tempo de execução acumulado do nó, em unidades de 100 ns.
pub(crate) fn node_running_time(luid: LUID, node: u32) -> Option<i64> {
    let mut q = statistics_query(D3DKMT_QUERYSTATISTICS_NODE, luid);
    q.Anonymous.QueryNode.NodeId = node;
    // SAFETY: `q` é local e tem o tipo de consulta de nó.
    if unsafe { D3DKMTQueryStatistics(&raw mut q) }.0 < 0 {
        return None;
    }
    // SAFETY: a união `QueryResult` foi preenchida pela chamada bem-sucedida acima.
    Some(unsafe { q.QueryResult.NodeInformation.GlobalInformation.RunningTime })
}

/// Bytes residentes do segmento e se é aperture (memória compartilhada do sistema).
pub(crate) fn segment_resident(luid: LUID, segment: u32) -> Option<(u64, bool)> {
    let mut q = statistics_query(D3DKMT_QUERYSTATISTICS_SEGMENT, luid);
    q.Anonymous.QuerySegment.SegmentId = segment;
    // SAFETY: `q` é local e tem o tipo de consulta de segmento.
    if unsafe { D3DKMTQueryStatistics(&raw mut q) }.0 < 0 {
        return None;
    }
    // SAFETY: a união `QueryResult` foi preenchida pela chamada bem-sucedida acima.
    let info = unsafe { &q.QueryResult.SegmentInformation };
    Some((info.BytesResident, info.Aperture != 0))
}

/// Tipo de engine (`DXGK_ENGINE_TYPE`) do nó, ou None.
pub(crate) fn node_engine_kind(handle: u32, node: u32) -> Option<DXGK_ENGINE_TYPE> {
    let mut meta: D3DKMT_NODEMETADATA = unsafe { std::mem::zeroed() };
    meta.NodeOrdinalAndAdapterIndex = node;
    if !query_info(handle, KMTQAITYPE_NODEMETADATA, &mut meta) {
        return None;
    }
    // SAFETY: `meta` foi preenchido por `query_info` com sucesso; o campo é um inteiro.
    Some(meta.NodeData.EngineType)
}

/// Dados de desempenho do adaptador (temperatura em décimos de °C, potência em décimos de W).
pub(crate) fn adapter_perf(handle: u32) -> Option<D3DKMT_ADAPTER_PERFDATA> {
    let mut perf = D3DKMT_ADAPTER_PERFDATA::default();
    query_info(handle, KMTQAITYPE_ADAPTERPERFDATA, &mut perf).then_some(perf)
}

/// Dados de desempenho do nó (frequência em Hz).
pub(crate) fn node_perf(handle: u32, node: u32) -> Option<D3DKMT_NODE_PERFDATA> {
    let mut perf = D3DKMT_NODE_PERFDATA {
        NodeOrdinal: node,
        ..Default::default()
    };
    query_info(handle, KMTQAITYPE_NODEPERFDATA, &mut perf).then_some(perf)
}

fn statistics_query(kind: D3DKMT_QUERYSTATISTICS_TYPE, luid: LUID) -> D3DKMT_QUERYSTATISTICS {
    // SAFETY: `D3DKMT_QUERYSTATISTICS` é uma struct C plana para a qual zero é válido.
    let mut q: D3DKMT_QUERYSTATISTICS = unsafe { std::mem::zeroed() };
    q.Type = kind;
    q.AdapterLuid = luid;
    q
}
