//! Ações sobre processos (fachada). Toda ação passa por `guard::open_checked`: recusa por PID
//! e imagem, confere PID + horário de criação e recusa processo crítico, antes de chamar o Windows.

mod debugger;
mod dump;
mod end;
mod guard;
mod nt;
mod priority;
mod shell;
mod suspend;
mod win;

pub use debugger::attach_debugger;
pub use dump::{dump, dump_path};
pub use end::{terminate, terminate_tree};
pub use guard::{image_refusal, SERVICE_IMAGE};
pub use priority::{set_efficiency, set_io_priority, set_memory_priority, set_priority};
pub use shell::restart_explorer;
pub use suspend::{resume, suspend};

/// Resultado de encerrar a árvore: quem foi encerrado e quem foi pulado (protegido ou já sumiu).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct TreeReport {
    pub ended: Vec<crate::process::ProcessKey>,
    pub skipped: Vec<crate::process::ProcessKey>,
}

/// Filho de teste: só processos criados pelo próprio teste são alvo de ação.
#[cfg(test)]
pub(crate) mod testing {
    use std::fs;
    use std::path::PathBuf;
    use std::process::{Child, Command, Stdio};

    use crate::process::collect::ProcessCollector;
    use crate::process::ProcessKey;

    /// `ping` de ~60 s criado pelo teste. Ao sair de escopo (mesmo com panic) é encerrado e a
    /// cópia que ele usou, se houver, é removida.
    pub(crate) struct Sleeper {
        child: Child,
        pub(crate) key: ProcessKey,
        copy: Option<PathBuf>,
    }

    impl Sleeper {
        /// Espera o processo terminar (depois de uma ação sobre ele).
        pub(crate) fn wait_exit(&mut self) {
            let _ = self.child.wait();
        }
    }

    impl Drop for Sleeper {
        fn drop(&mut self) {
            let _ = self.child.kill();
            let _ = self.child.wait();
            if let Some(copy) = &self.copy {
                let _ = fs::remove_file(copy);
            }
        }
    }

    /// Inicia um `ping` e devolve o filho com a chave dele, lida da coleta.
    pub(crate) fn spawn_sleeper() -> Sleeper {
        start(Command::new("ping"), None)
    }

    /// Cópia do `ping` com outro nome: uma regra por imagem casa só com este processo.
    pub(crate) fn spawn_sleeper_named(image: &str) -> Sleeper {
        let copy = std::env::temp_dir().join(image);
        fs::copy(ping_source(), &copy).expect("copia o ping de teste");
        start(Command::new(&copy), Some(copy))
    }

    fn ping_source() -> PathBuf {
        std::env::var_os("SystemRoot")
            .map_or_else(|| PathBuf::from(r"C:\Windows"), PathBuf::from)
            .join("System32")
            .join("ping.exe")
    }

    fn start(mut command: Command, copy: Option<PathBuf>) -> Sleeper {
        let child = command
            .args(["-n", "60", "127.0.0.1"])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("inicia o processo de teste");
        let pid = child.id();
        // O filho já está em `sleeper`: se a busca abaixo falhar, o Drop ainda o encerra.
        let mut sleeper = Sleeper { child, key: ProcessKey { pid, birth: 0 }, copy };
        sleeper.key = key_of(pid);
        sleeper
    }

    /// Chave (PID + horário) de um processo vivo, lida da coleta.
    pub(crate) fn key_of(pid: u32) -> ProcessKey {
        ProcessCollector::new()
            .sample()
            .expect("lista os processos")
            .iter()
            .find(|p| p.key.pid == pid)
            .map(|p| p.key)
            .expect("o processo de teste aparece na coleta")
    }
}
