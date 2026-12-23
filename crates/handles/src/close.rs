//! Fecha, nos processos indicados, só os handles de arquivo que apontam para o alvo (exclusão
//! forçada). Roda só no helper, que pode ser morto pelo prazo. Cada processo precisa ainda ter
//! o horário de criação informado: PID reutilizado não é alvo.

use std::path::Path;

use buscaultra_sys::actions::image_refusal;

use super::ntapi;
use super::scan::{comparable, file_type_index, matches, Process, SYSTEM_PIDS};

/// Imagens críticas (lsass, csrss, o próprio serviço...) nunca têm handles fechados.
fn is_protected_image(image: &str) -> bool {
    let name = Path::new(image).file_name().map(|n| n.to_string_lossy().into_owned());
    name.is_some_and(|n| image_refusal(&n).is_some())
}

/// Processo a limpar: PID e horário de criação (o PID sozinho pode ter sido reutilizado).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Victim {
    pub pid: u32,
    pub birth: u64,
}

/// Fecha os handles de arquivo de `target` nos `victims` que ainda têm o mesmo horário.
/// Devolve quantos handles foram fechados. Processos de sistema e o próprio helper são ignorados.
// ponytail: entre achar o handle e fechá-lo, o dono pode reusar o número; sem suspender o
// processo (mais invasivo) a janela fica. Se virar problema, suspender cada vítima antes.
pub fn close_handles(target: &Path, victims: &[Victim]) -> Result<usize, String> {
    let canonical = std::fs::canonicalize(target).map_err(|e| format!("caminho inválido: {e}"))?;
    let key = comparable(&canonical.to_string_lossy());
    let is_dir = target.is_dir();
    let file_type = file_type_index(target)?;
    let table = ntapi::entries()?;
    let me = std::process::id();
    let mut closed = 0;
    for victim in victims {
        if SYSTEM_PIDS.contains(&victim.pid) || victim.pid == me {
            continue;
        }
        let Some(process) = Process::open(victim.pid) else {
            continue;
        };
        let Some((birth, image)) = process.identity() else {
            continue;
        };
        if birth != victim.birth || is_protected_image(&image) {
            continue;
        }
        for entry in table
            .iter()
            .filter(|e| e.pid == victim.pid as usize && e.type_index == file_type)
        {
            let Some(path) = process.file_path(entry.handle) else {
                continue;
            };
            if matches(&comparable(&path), &key, is_dir) && process.close_source(entry.handle) {
                closed += 1;
            }
        }
    }
    Ok(closed)
}
