//! Lançador do Gerenciador de Tarefas substituído (IFEO de taskmgr.exe).
//! O Windows o chama no lugar do taskmgr.exe, com o token de quem pediu, e
//! ele abre o BuscaUltra na aba Processos.

#![windows_subsystem = "windows"]

/// Interface instalada ao lado deste lançador.
const GUI: &str = "BuscaUltra.exe";
/// Argumento que pede a aba Processos. A interface precisa reconhecê-lo.
const PROCESSES_TAB: &str = "--processos";

fn main() {
    if launch().is_err() {
        std::process::exit(1);
    }
}

fn launch() -> std::io::Result<()> {
    let exe = std::env::current_exe()?;
    let dir = exe.parent().ok_or_else(|| std::io::Error::other("pasta de instalação desconhecida"))?;
    std::process::Command::new(dir.join(GUI)).arg(PROCESSES_TAB).spawn()?;
    Ok(())
}
