//! Marca em disco da sondagem do Super I/O. Uma sondagem que trava a máquina não deixa nada
//! rodar depois dela, e o serviço sondaria de novo a cada início. A marca é gravada antes e
//! apagada quando a sondagem volta; se já existe, a máquina parou no meio e esta versão do
//! BuscaUltra não sonda mais. Outra versão tenta de novo.
// shortcut: a marca sai assim que a sondagem volta, então uma trava que demore a aparecer não é
// notada; se houver relato disso, manter a marca por um minuto depois da sondagem.

use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use buscaultra_core::config::ServiceConfig;

const FILE: &str = "sonda-super-io.txt";
const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Sondagem em andamento: apaga a marca ao sair de escopo.
pub struct Armed(PathBuf);

impl Drop for Armed {
    fn drop(&mut self) {
        if let Err(e) = fs::remove_file(&self.0) {
            crate::log(&format!("sensores: a marca da sondagem não pôde ser apagada ({e})"));
        }
    }
}

/// Arma a marca. `None`: não sondar (a última sondagem travou, ou a marca não pôde ser gravada).
pub fn arm() -> Option<Armed> {
    match arm_at(&ServiceConfig::dir().join(FILE), VERSION) {
        Ok(armed) => {
            if armed.is_none() {
                crate::log("sensores: ventoinhas desligadas; a máquina parou durante a última sondagem");
            }
            armed
        }
        Err(e) => {
            crate::log(&format!("sensores: sondagem de ventoinhas cancelada, sem marca em disco ({e})"));
            None
        }
    }
}

fn arm_at(path: &Path, version: &str) -> io::Result<Option<Armed>> {
    match fs::read_to_string(path) {
        Ok(left) if left == version => return Ok(None),
        Ok(_) => {}
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => return Err(e),
    }
    let mut file = fs::File::create(path)?;
    file.write_all(version.as_bytes())?;
    file.sync_all()?;
    Ok(Some(Armed(path.to_owned())))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_mark_left_behind_blocks_only_the_same_version() {
        let path = std::env::temp_dir().join(format!("buscaultra-sonda-{}.txt", std::process::id()));
        let _ = fs::remove_file(&path);
        let armed = arm_at(&path, "1.0.0").unwrap().expect("primeira sondagem");
        assert!(path.exists(), "a marca existe durante a sondagem");
        std::mem::forget(armed); // A máquina travou: nada apagou a marca.
        assert!(arm_at(&path, "1.0.0").unwrap().is_none());
        drop(arm_at(&path, "1.0.1").unwrap().expect("outra versão tenta de novo"));
        assert!(!path.exists(), "sondagem que volta apaga a marca");
        assert!(arm_at(&path, "1.0.1").unwrap().is_some());
    }
}
