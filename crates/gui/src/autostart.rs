//! "Iniciar com o Windows": valor `BuscaUltra` em `HKCU\...\Run` com `--hidden`.
//! Mesmo nome e formato usados pela versão Tauri, para não duplicar a entrada.

use windows_registry::CURRENT_USER;

const RUN: &str = r"SOFTWARE\Microsoft\Windows\CurrentVersion\Run";
/// O Gerenciador de Tarefas guarda aqui se o usuário desativou a inicialização.
const APPROVED: &str = r"SOFTWARE\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run";
const APPROVED_ENABLED: [u8; 12] = [2, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
const NAME: &str = "BuscaUltra";

pub fn is_enabled() -> bool {
    CURRENT_USER.open(RUN).and_then(|k| k.get_string(NAME)).is_ok()
}

pub fn set(enabled: bool) -> Result<(), String> {
    let run = CURRENT_USER.create(RUN).map_err(|e| e.to_string())?;
    if !enabled {
        // Valor já ausente não é erro.
        return run.remove_value(NAME).or_else(|e| if is_enabled() { Err(e.to_string()) } else { Ok(()) });
    }
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    run.set_string(NAME, format!("\"{}\" --hidden", exe.display())).map_err(|e| e.to_string())?;
    // Reativa caso tenha sido desligado pelo Gerenciador de Tarefas.
    if let Ok(k) = CURRENT_USER.options().write().open(APPROVED) {
        let _ = k.set_bytes(NAME, windows_registry::Type::Bytes, &APPROVED_ENABLED);
    }
    Ok(())
}
