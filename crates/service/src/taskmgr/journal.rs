//! Diário em disco (`taskmgr-recovery.json`) e a ligação entre o estado puro
//! (`state.rs`) e o registro (`ifeo.rs`). Usado pelo serviço e pelo bin
//! `buscaultra-taskmgr-recover`, por isso não usa `crate::`.

use std::fs;
use std::path::{Path, PathBuf};

use super::ifeo::Ifeo;
use super::state::{self, Error, Journal, Observation, Result, Store};

const FILE: &str = "taskmgr-recovery.json";

/// Registro real + pasta de dados do diário.
pub struct Machine {
    pub ifeo: Ifeo,
    pub dir: PathBuf,
}

impl Store for Machine {
    fn observe(&mut self) -> Result<Observation> {
        self.ifeo.observe()
    }

    fn write_debugger(&mut self, value: Option<&str>) -> Result<()> {
        self.ifeo.write_debugger(value)
    }

    fn save(&mut self, journal: &Journal) -> Result<()> {
        save(&self.dir, journal)
    }
}

/// Diário ausente ou ilegível vira "sem diário": o registro é então conferido pelo
/// `is_ours` (só remove o que é nosso). O arquivo ilegível vai para `.corrupt`.
pub fn load(dir: &Path) -> Result<Option<Journal>> {
    let path = dir.join(FILE);
    match fs::read(&path) {
        Ok(bytes) => match serde_json::from_slice(&bytes) {
            Ok(journal) => Ok(Some(journal)),
            Err(_) => {
                let _ = fs::rename(&path, dir.join(format!("{FILE}.corrupt")));
                Ok(None)
            }
        },
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error.into()),
    }
}

/// Grava em arquivo temporário e troca em seguida: o diário nunca fica pela metade.
pub fn save(dir: &Path, journal: &Journal) -> Result<()> {
    let bytes = serde_json::to_vec_pretty(journal).map_err(|error| Error::Io {
        denied: false,
        message: error.to_string(),
    })?;
    fs::create_dir_all(dir)?;
    let temp = dir.join(format!("{FILE}.tmp"));
    fs::write(&temp, bytes)?;
    fs::rename(&temp, dir.join(FILE))?;
    Ok(())
}

/// Conclui um diário pendente (queda no meio de ativar ou restaurar).
/// Sem diário, nada a fazer.
pub fn recover(store: &mut Machine) -> Result<()> {
    match load(&store.dir)? {
        Some(mut journal) => state::settle(store, &mut journal),
        None => Ok(()),
    }
}

/// Desativa a troca. Com diário, restaura por ele. Sem diário, só remove um
/// valor que seja exatamente o nosso; qualquer outro valor fica intocado.
pub fn disable(store: &mut Machine, replacement: &str) -> Result<()> {
    if let Some(mut journal) = load(&store.dir)? {
        return state::settle(store, &mut journal);
    }
    if !store.observe()?.is_ours(replacement) {
        return Ok(());
    }
    state::restore(store, &mut Journal::new(replacement))
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::state::Phase;

    fn scratch_dir(tag: &str) -> PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        std::env::temp_dir().join(format!("buscaultra-taskmgr-{tag}-{}-{nanos}", std::process::id()))
    }

    #[test]
    fn journal_round_trips_through_disk() {
        let dir = scratch_dir("roundtrip");
        assert!(load(&dir).unwrap().is_none());
        let journal = Journal { phase: Phase::Active, ..Journal::new("\"x.exe\"") };
        save(&dir, &journal).unwrap();
        assert_eq!(load(&dir).unwrap(), Some(journal));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn corrupt_journal_is_set_aside_and_treated_as_absent() {
        let dir = scratch_dir("corrupt");
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join(FILE), b"{ nao e json").unwrap();
        assert!(load(&dir).unwrap().is_none());
        assert!(!dir.join(FILE).exists());
        assert!(dir.join(format!("{FILE}.corrupt")).exists());
        let _ = fs::remove_dir_all(&dir);
    }
}
