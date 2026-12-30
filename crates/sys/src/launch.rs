//! Iniciar programas e abrir arquivos como o "Executar" do Windows. Usado pela interface e pelo MCP.

use windows::core::PCWSTR;
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

/// Comando maior que isso é recusado (limite do `ShellExecute` e da caixa Executar).
const COMMAND_MAX: usize = 8192;

/// Separa `"programa" argumentos` ou `programa argumentos`. Os argumentos seguem como digitados.
/// Caminho com espaços precisa de aspas: sem elas, o primeiro espaço separa o programa.
pub fn split_command(command: &str) -> Result<(String, String), String> {
    let command = command.trim();
    if command.is_empty() {
        return Err("Digite um programa, pasta, documento ou endereço.".into());
    }
    if command.contains(['\0', '\r', '\n']) || command.chars().count() > COMMAND_MAX {
        return Err("Comando inválido.".into());
    }
    if let Some(rest) = command.strip_prefix('"') {
        let end = rest.find('"').ok_or("Falta a aspa de fechamento.")?;
        let file = &rest[..end];
        if file.trim().is_empty() {
            return Err("Digite um programa, pasta, documento ou endereço.".into());
        }
        return Ok((file.to_string(), rest[end + 1..].trim().to_string()));
    }
    let (file, args) = command.split_once(char::is_whitespace).unwrap_or((command, ""));
    Ok((file.to_string(), args.trim().to_string()))
}

/// `ShellExecuteW` com argumentos. `verb`: `None` abre; `runas` pede o UAC.
pub fn shell_open(file: &str, args: &str, verb: Option<&str>) -> Result<(), String> {
    let wide = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<u16>>();
    let (file_w, args_w, verb_w) = (wide(file), wide(args), verb.map(wide));
    let verb_ptr = verb_w.as_ref().map_or(PCWSTR::null(), |v| PCWSTR(v.as_ptr()));
    // SAFETY: todas as strings terminam em zero e vivem durante a chamada.
    let code = unsafe { ShellExecuteW(None, verb_ptr, PCWSTR(file_w.as_ptr()), PCWSTR(args_w.as_ptr()), PCWSTR::null(), SW_SHOWNORMAL) }.0 as isize;
    if code > 32 {
        Ok(())
    } else {
        Err(format!("Não foi possível executar \"{file}\" (código {code})"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn split_command_separates_program_from_arguments() {
        assert_eq!(split_command("notepad  a.txt -x").unwrap(), ("notepad".into(), "a.txt -x".into()));
        assert_eq!(split_command("  cmd").unwrap(), ("cmd".into(), String::new()));
        assert_eq!(split_command(r#""C:\Program Files\app.exe" --flag x"#).unwrap(), (r"C:\Program Files\app.exe".into(), "--flag x".into()));
    }

    #[test]
    fn split_command_refuses_empty_unclosed_and_multiline_input() {
        assert!(split_command("   ").is_err());
        assert!(split_command(r#""C:\a.exe"#).is_err());
        assert!(split_command("\"\" x").is_err());
        assert!(split_command("a\nb").is_err());
        assert!(split_command(&"x".repeat(COMMAND_MAX + 1)).is_err());
    }
}
