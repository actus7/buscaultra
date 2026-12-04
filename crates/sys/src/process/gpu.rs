//! Uso de GPU e memória de GPU por processo (TIME GPU). PDH GPU Engine / GPU Process Memory.
//! Não coleta enquanto todas as GPUs estão em D1 a D3: os contadores acordariam a placa.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use windows::core::{w, PCWSTR};
use windows::Win32::System::Performance::{
    PdhAddEnglishCounterW, PdhCloseQuery, PdhCollectQueryData, PdhGetFormattedCounterArrayW,
    PdhOpenQueryW, PDH_FMT, PDH_FMT_COUNTERVALUE_ITEM_W, PDH_FMT_DOUBLE, PDH_HCOUNTER, PDH_HQUERY,
    PDH_MORE_DATA,
};

use super::Process;
use crate::hardware::gpu::device::adapters_by_luid;

const ENGINE_COUNTER: PCWSTR = w!("\\GPU Engine(*)\\Utilization Percentage");
const MEMORY_COUNTER: PCWSTR = w!("\\GPU Process Memory(*)\\Dedicated Usage");
/// Intervalo entre consultas ao estado de energia das GPUs.
const GATE_EVERY: Duration = Duration::from_secs(5);
const MAX_PERCENT: f64 = 100.0;
const PDH_OK: u32 = 0;
/// Formato PDH sem limite de 100%: o contador por engine pode passar de 100.
const PDH_FMT_NOCAP100: u32 = 0x0000_8000;
/// `CStatus` de PDH: 0 válido, 1 dado novo. Outros valores são instâncias indisponíveis.
const CSTATUS_MAX_VALID: u32 = 1;

/// Sessão PDH com os dois contadores. Fecha a consulta ao sair de escopo.
struct Session {
    query: PDH_HQUERY,
    engine: Option<PDH_HCOUNTER>,
    memory: Option<PDH_HCOUNTER>,
}

impl Drop for Session {
    fn drop(&mut self) {
        // SAFETY: `query` veio de `PdhOpenQueryW` e não é fechado em outro lugar.
        unsafe { PdhCloseQuery(self.query) };
    }
}

/// Uso de GPU e memória por processo, de contadores PDH.
#[derive(Default)]
pub struct ProcessGpu {
    session: Option<Session>,
    /// Último estado conhecido das GPUs e quando foi consultado.
    gate: Option<(Instant, bool)>,
}

impl ProcessGpu {
    /// Preenche `gpu_percent` e `gpu_memory_bytes`. Sem dado: `None`.
    pub fn apply(&mut self, procs: &mut [Process]) {
        let now = Instant::now();
        if !self.awake(now) {
            clear(procs);
            return;
        }
        if self.session.is_none() {
            self.session = open_session();
        }
        let Some(session) = self.session.as_ref() else {
            clear(procs);
            return;
        };
        // SAFETY: `session.query` está aberta; a coleta não recebe ponteiros.
        if unsafe { PdhCollectQueryData(session.query) } != PDH_OK {
            clear(procs);
            return;
        }
        let engine = session.engine.map(|c| aggregate_engines(items(c)));
        let memory = session.memory.map(|c| aggregate_memory(items(c)));
        for proc in procs.iter_mut() {
            let pid = proc.key.pid;
            proc.gpu_percent = engine
                .as_ref()
                .map(|by_pid| by_pid.get(&pid).copied().unwrap_or(0.0) as f32);
            proc.gpu_memory_bytes = memory
                .as_ref()
                .map(|by_pid| by_pid.get(&pid).copied().unwrap_or(0));
        }
    }

    /// `true` se alguma GPU está em D0 com certeza. Estado desconhecido não conta: os contadores
    /// por processo acordariam uma dGPU em D3. Consulta a cada tanto.
    fn awake(&mut self, now: Instant) -> bool {
        if let Some((at, awake)) = self.gate {
            if now.saturating_duration_since(at) < GATE_EVERY {
                return awake;
            }
        }
        let devices = adapters_by_luid();
        let awake = devices.values().any(|a| a.device.working() == Some(true));
        self.gate = Some((now, awake));
        awake
    }
}

fn clear(procs: &mut [Process]) {
    for proc in procs {
        proc.gpu_percent = None;
        proc.gpu_memory_bytes = None;
    }
}

fn open_session() -> Option<Session> {
    let mut query = PDH_HQUERY::default();
    // SAFETY: `query` é local; sem fonte de dados, PDH usa o contador da máquina atual.
    if unsafe { PdhOpenQueryW(PCWSTR::null(), 0, &mut query) } != PDH_OK {
        return None;
    }
    let engine = add_counter(query, ENGINE_COUNTER);
    let memory = add_counter(query, MEMORY_COUNTER);
    Some(Session {
        query,
        engine,
        memory,
    })
}

fn add_counter(query: PDH_HQUERY, path: PCWSTR) -> Option<PDH_HCOUNTER> {
    let mut counter = PDH_HCOUNTER::default();
    // SAFETY: `path` é literal estático; `counter` é local.
    (unsafe { PdhAddEnglishCounterW(query, path, 0, &mut counter) } == PDH_OK).then_some(counter)
}

/// Todas as instâncias de um contador curinga, como (nome, valor). Vazio se PDH falhar.
fn items(counter: PDH_HCOUNTER) -> Vec<(String, f64)> {
    let format = PDH_FMT(PDH_FMT_DOUBLE.0 | PDH_FMT_NOCAP100);
    let (mut size, mut count) = (0u32, 0u32);
    // SAFETY: a primeira chamada sem buffer só informa o tamanho necessário.
    let status =
        unsafe { PdhGetFormattedCounterArrayW(counter, format, &mut size, &mut count, None) };
    if status != PDH_MORE_DATA || size == 0 {
        return Vec::new();
    }
    // Vec<u64> garante o alinhamento dos itens; os nomes ficam dentro do mesmo buffer.
    let mut buf = vec![0u64; (size as usize).div_ceil(8)];
    let list = buf.as_mut_ptr().cast::<PDH_FMT_COUNTERVALUE_ITEM_W>();
    // SAFETY: `buf` tem `size` bytes e vive até o fim desta função.
    if unsafe { PdhGetFormattedCounterArrayW(counter, format, &mut size, &mut count, Some(list)) }
        != PDH_OK
    {
        return Vec::new();
    }
    (0..count as usize)
        .filter_map(|i| {
            // SAFETY: `i` é menor que `count`, então o item está dentro do buffer.
            let item = unsafe { &*list.add(i) };
            if item.FmtValue.CStatus > CSTATUS_MAX_VALID {
                return None;
            }
            // SAFETY: o valor é double porque o formato pedido é `PDH_FMT_DOUBLE`.
            let value = unsafe { item.FmtValue.Anonymous.doubleValue };
            // SAFETY: `szName` aponta para texto UTF-16 dentro do buffer, ainda vivo.
            let name = unsafe { item.szName.to_string() }.ok()?;
            Some((name, value))
        })
        .collect()
}

/// PID de uma instância `pid_1234_luid_...`.
fn pid_of(instance: &str) -> Option<u32> {
    instance
        .strip_prefix("pid_")?
        .split('_')
        .next()?
        .parse()
        .ok()
}

/// Soma os percentuais de todos os engines de cada processo, limitado a 100.
fn aggregate_engines(items: Vec<(String, f64)>) -> HashMap<u32, f64> {
    let mut by_pid: HashMap<u32, f64> = HashMap::new();
    for (instance, value) in items {
        if let Some(pid) = pid_of(&instance) {
            *by_pid.entry(pid).or_insert(0.0) += value.max(0.0);
        }
    }
    for value in by_pid.values_mut() {
        *value = value.min(MAX_PERCENT);
    }
    by_pid
}

/// Soma a memória dedicada de cada processo, em bytes, por instância física.
fn aggregate_memory(items: Vec<(String, f64)>) -> HashMap<u32, u64> {
    let mut by_pid: HashMap<u32, u64> = HashMap::new();
    for (instance, value) in items {
        if let Some(pid) = pid_of(&instance) {
            *by_pid.entry(pid).or_insert(0) += value.max(0.0) as u64;
        }
    }
    by_pid
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pid_comes_from_the_start_of_an_engine_instance() {
        let instance = "pid_4321_luid_0x00000000_0x0000C0D8_phys_0_eng_0_engtype_3D";
        assert_eq!(pid_of(instance), Some(4321));
    }

    #[test]
    fn pid_is_none_for_other_instances() {
        assert_eq!(pid_of("_Total"), None);
        assert_eq!(pid_of("pid_abc_luid_0"), None);
    }

    #[test]
    fn engines_of_one_process_add_up_and_stop_at_100() {
        let items = vec![
            ("pid_10_luid_0x1_phys_0_eng_0_engtype_3D".into(), 60.0),
            ("pid_10_luid_0x1_phys_0_eng_1_engtype_Copy".into(), 70.0),
            ("pid_11_luid_0x1_phys_0_eng_0_engtype_3D".into(), 5.0),
        ];
        let by_pid = aggregate_engines(items);
        assert_eq!(by_pid.get(&10), Some(&100.0));
        assert_eq!(by_pid.get(&11), Some(&5.0));
    }

    #[test]
    fn negative_engine_values_do_not_reduce_the_total() {
        let items = vec![("pid_7_luid_0x1_eng_0".into(), -3.0)];
        assert_eq!(aggregate_engines(items).get(&7), Some(&0.0));
    }

    #[test]
    fn dedicated_memory_adds_each_physical_adapter_once() {
        let items = vec![
            ("pid_20_luid_0x1_phys_0".into(), 100.0),
            ("pid_20_luid_0x1_phys_1".into(), 50.0),
        ];
        assert_eq!(aggregate_memory(items).get(&20), Some(&150));
    }

    #[test]
    fn processes_without_engine_instances_get_no_entry() {
        assert_eq!(aggregate_engines(Vec::new()).get(&99), None);
    }
}
