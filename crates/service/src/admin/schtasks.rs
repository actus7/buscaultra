//! Tarefa do Agendador que abre o BuscaUltra como administrador sem UAC.
//! Usa `schtasks.exe` com XML (sem COM). O trait `Scheduler` deixa os testes
//! trocarem o Agendador real por um mock.

use std::fs;
use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::process::Command;

pub const TASK_NAME: &str = "BuscaUltra Administrador";
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

pub trait Scheduler {
    fn exists(&self) -> Result<bool, String>;
    /// Cria (ou substitui) a tarefa com este XML.
    fn create(&self, xml: &str) -> Result<(), String>;
    fn delete(&self) -> Result<(), String>;
}

/// Agendador real. O XML passa por um arquivo temporário em `scratch_dir`.
pub struct Schtasks {
    pub scratch_dir: PathBuf,
}

impl Scheduler for Schtasks {
    fn exists(&self) -> Result<bool, String> {
        let output = run(&["/Query", "/TN", TASK_NAME])?;
        Ok(output.status.success())
    }

    fn create(&self, xml: &str) -> Result<(), String> {
        fs::create_dir_all(&self.scratch_dir).map_err(|e| e.to_string())?;
        let path = self.scratch_dir.join("admin-task.xml");
        // schtasks /XML espera UTF-16 com BOM quando o XML se declara UTF-16.
        let bytes: Vec<u8> = std::iter::once(0xFEFFu16)
            .chain(xml.encode_utf16())
            .flat_map(u16::to_le_bytes)
            .collect();
        fs::write(&path, bytes).map_err(|e| e.to_string())?;
        let path_text = path.display().to_string();
        let result = run(&["/Create", "/TN", TASK_NAME, "/XML", &path_text, "/F"]);
        let _ = fs::remove_file(&path);
        check(result?)
    }

    fn delete(&self) -> Result<(), String> {
        check(run(&["/Delete", "/TN", TASK_NAME, "/F"])?)
    }
}

fn run(args: &[&str]) -> Result<std::process::Output, String> {
    Command::new("schtasks.exe")
        .args(args)
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map_err(|e| format!("não foi possível executar o schtasks: {e}"))
}

fn check(output: std::process::Output) -> Result<(), String> {
    if output.status.success() {
        return Ok(());
    }
    let text = String::from_utf8_lossy(&output.stderr).trim().to_owned();
    Err(if text.is_empty() { format!("schtasks saiu com {}", output.status) } else { text })
}

/// XML da tarefa: roda `command` para o usuário `sid` com o token elevado,
/// só por demanda (sem gatilho), com a conta interativa.
pub fn task_xml(sid: &str, command: &str) -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-16"?>
<Task version="1.2" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task">
  <RegistrationInfo>
    <Description>Abre o BuscaUltra como administrador sem pedido do UAC, por ação do usuário.</Description>
  </RegistrationInfo>
  <Triggers />
  <Principals>
    <Principal id="Author">
      <UserId>{sid}</UserId>
      <LogonType>InteractiveToken</LogonType>
      <RunLevel>HighestAvailable</RunLevel>
    </Principal>
  </Principals>
  <Settings>
    <MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy>
    <DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>
    <StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>
    <ExecutionTimeLimit>PT0S</ExecutionTimeLimit>
    <AllowStartOnDemand>true</AllowStartOnDemand>
    <Enabled>true</Enabled>
    <Hidden>false</Hidden>
  </Settings>
  <Actions Context="Author">
    <Exec>
      <Command>{command}</Command>
    </Exec>
  </Actions>
</Task>
"#,
        sid = escape(sid),
        command = escape(command),
    )
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn xml_asks_for_highest_level_for_the_interactive_user_only() {
        let xml = task_xml("S-1-5-21-1-2-3-1001", r"C:\Program Files\BuscaUltra\Privileged\BuscaUltra.exe");
        assert!(xml.contains("<UserId>S-1-5-21-1-2-3-1001</UserId>"));
        assert!(xml.contains("<LogonType>InteractiveToken</LogonType>"));
        assert!(xml.contains("<RunLevel>HighestAvailable</RunLevel>"));
        assert!(xml.contains("<Triggers />"));
        assert!(xml.contains(r"<Command>C:\Program Files\BuscaUltra\Privileged\BuscaUltra.exe</Command>"));
    }

    #[test]
    fn xml_escapes_markup_in_the_command_path() {
        let xml = task_xml("S-1-5-21-1", r"C:\a&b<c>\x.exe");
        assert!(xml.contains("<Command>C:\\a&amp;b&lt;c&gt;\\x.exe</Command>"));
        assert!(!xml.contains("a&b<c>"));
    }
}
