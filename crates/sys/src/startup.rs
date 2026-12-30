//! Itens de inicialização do Windows: chaves Run/RunOnce, pasta Inicializar e tarefas do
//! Agendador com gatilho de logon ou boot. O habilitar/desabilitar grava em StartupApproved
//! (como o Gerenciador de Tarefas faz), e tarefas usam o próprio estado da tarefa.
//! Pacotes MSIX ficam de fora por enquanto.

mod folder;
mod registry;
mod tasks;

use std::path::PathBuf;

use crate::elevation::is_elevated;
use crate::error::SysError;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StartupSource {
    /// Chave Run ou RunOnce; `machine` = HKLM (exige admin para escrever).
    Registry {
        machine: bool,
        once: bool,
        wow64: bool,
    },
    /// Pasta Inicializar; `all_users` = ProgramData (exige admin para escrever).
    StartupFolder { all_users: bool },
    /// Tarefa do Agendador com gatilho de logon ou boot.
    ScheduledTask,
    /// Tarefa de inicialização de aplicativo MSIX.
    MsixTask,
}

impl StartupSource {
    /// Identificador estável da origem (protocolo do serviço e MCP).
    pub fn id(self) -> &'static str {
        match self {
            Self::Registry { machine: true, once: false, wow64: false } => "maquina_run",
            Self::Registry { machine: true, once: false, wow64: true } => "maquina_run32",
            Self::Registry { machine: true, once: true, .. } => "maquina_runonce",
            Self::Registry { machine: false, once: false, .. } => "usuario_run",
            Self::Registry { machine: false, once: true, .. } => "usuario_runonce",
            Self::StartupFolder { all_users: true } => "maquina_pasta",
            Self::StartupFolder { all_users: false } => "usuario_pasta",
            Self::ScheduledTask => "tarefa",
            Self::MsixTask => "aplicativo",
        }
    }

    /// Vale para a máquina toda: o serviço pode mudar no lugar do usuário.
    pub fn is_machine_wide(self) -> bool {
        needs_admin(self) || self == Self::ScheduledTask
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StartupEntry {
    /// Nome do valor (Run), nome do arquivo com extensão (pasta) ou caminho completo da tarefa.
    pub name: String,
    /// Comando ou caminho do executável.
    pub command: String,
    pub source: StartupSource,
    /// Estado de StartupApproved (habilitado por padrão quando não há registro).
    pub enabled: bool,
}

/// Coletor das fontes de inicialização. Cada `sample` lê tudo de novo.
#[derive(Default)]
pub struct StartupCollector;

impl StartupCollector {
    pub fn sample(&mut self) -> Vec<StartupEntry> {
        let _com = ComGuard::enter();
        let mut out = registry::entries();
        out.extend(folder::entries(false));
        out.extend(folder::entries(true));
        out.extend(tasks::entries());
        out
    }
}

/// Muda o estado de um item. HKLM e a pasta de todos os usuários exigem administrador: sem ele,
/// `AccessDenied` antes de qualquer escrita. RunOnce não tem chave de estado: `Unsupported`.
pub fn set_enabled(entry: &StartupEntry, enabled: bool) -> Result<(), SysError> {
    if needs_admin(entry.source) && !is_elevated() {
        return Err(SysError::AccessDenied);
    }
    let _com = ComGuard::enter();
    match entry.source {
        StartupSource::Registry { once: true, .. } => Err(SysError::Unsupported),
        StartupSource::Registry { machine, wow64, .. } => {
            registry::write_approval(machine, registry::run_subkey(wow64), &entry.name, enabled)
        }
        StartupSource::StartupFolder { all_users } => {
            registry::write_approval(all_users, registry::FOLDER_SUBKEY, &entry.name, enabled)
        }
        StartupSource::ScheduledTask => tasks::set_enabled(&entry.name, enabled),
        StartupSource::MsixTask => Err(SysError::Unsupported),
    }
}

/// Lugar do item no disco: o arquivo na pasta Inicializar, ou o executável do comando.
pub fn location(entry: &StartupEntry) -> Option<PathBuf> {
    match entry.source {
        StartupSource::StartupFolder { all_users } => {
            folder::dir(all_users).map(|dir| dir.join(&entry.name))
        }
        _ => exe_path(&entry.command),
    }
}

fn needs_admin(source: StartupSource) -> bool {
    matches!(
        source,
        StartupSource::Registry { machine: true, .. }
            | StartupSource::StartupFolder { all_users: true }
    )
}

/// Caminho do executável dentro de um comando: entre aspas, até `.exe` ou até o primeiro espaço.
/// Variáveis `%NOME%` são expandidas. `None` quando o comando está vazio.
pub fn exe_path(command: &str) -> Option<PathBuf> {
    let command = command.trim();
    let raw = if let Some(rest) = command.strip_prefix('"') {
        rest.split('"').next().unwrap_or_default()
    } else {
        let lower = command.to_ascii_lowercase();
        match lower.find(".exe") {
            Some(at) => &command[..at + 4],
            None => command.split_whitespace().next().unwrap_or_default(),
        }
    };
    (!raw.is_empty()).then(|| PathBuf::from(expand_vars(raw)))
}

/// Troca `%NOME%` pelo valor da variável de ambiente; variável ausente fica como está.
fn expand_vars(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find('%') {
        let after = &rest[start + 1..];
        let Some(end) = after.find('%') else { break };
        out.push_str(&rest[..start]);
        let name = &after[..end];
        match std::env::var(name) {
            Ok(value) if !name.is_empty() => out.push_str(&value),
            _ => out.push_str(&rest[start..start + end + 2]),
        }
        rest = &after[end + 1..];
    }
    out.push_str(rest);
    out
}

/// Texto UTF-16 terminado em nulo, para as APIs do Windows.
pub(super) fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Inicializa COM na thread e desfaz ao sair, se a inicialização foi feita por esta chamada.
struct ComGuard(bool);

impl ComGuard {
    fn enter() -> Self {
        use windows::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED};
        // SAFETY: inicialização de COM da thread atual; o resultado diz se precisa desfazer.
        let hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        Self(hr.is_ok())
    }
}

impl Drop for ComGuard {
    fn drop(&mut self) {
        if self.0 {
            // SAFETY: par de CoInitializeEx bem-sucedido acima, na mesma thread.
            unsafe { windows::Win32::System::Com::CoUninitialize() };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exe_path_reads_quoted_and_bare_commands() {
        assert_eq!(
            exe_path(r#""C:\Program Files\App\app.exe" --minimized"#),
            Some(PathBuf::from(r"C:\Program Files\App\app.exe"))
        );
        assert_eq!(
            exe_path(r"C:\Apps\tool.exe -x"),
            Some(PathBuf::from(r"C:\Apps\tool.exe"))
        );
        assert_eq!(
            exe_path(r"C:\Program Files\Foo\bar.exe /q"),
            Some(PathBuf::from(r"C:\Program Files\Foo\bar.exe"))
        );
        assert_eq!(exe_path("   "), None);
    }

    #[test]
    fn exe_path_expands_known_variables_and_keeps_unknown_ones() {
        // SAFETY-free: a variável só existe dentro do teste.
        let name = "BU_TESTE_STARTUP_VAR";
        std::env::set_var(name, r"C:\Dir");
        assert_eq!(
            exe_path(&format!("%{name}%\\a.exe")),
            Some(PathBuf::from(r"C:\Dir\a.exe"))
        );
        std::env::remove_var(name);
        assert_eq!(
            exe_path("%BU_NAO_EXISTE_123%\\b.exe"),
            Some(PathBuf::from("%BU_NAO_EXISTE_123%\\b.exe"))
        );
    }

    #[test]
    fn admin_is_needed_only_for_machine_wide_sources() {
        assert!(needs_admin(StartupSource::Registry {
            machine: true,
            once: false,
            wow64: false
        }));
        assert!(needs_admin(StartupSource::StartupFolder {
            all_users: true
        }));
        assert!(!needs_admin(StartupSource::Registry {
            machine: false,
            once: false,
            wow64: false
        }));
        assert!(!needs_admin(StartupSource::ScheduledTask));
    }

    #[test]
    fn machine_entry_without_admin_is_refused_before_any_write() {
        if is_elevated() {
            return; // com admin o teste não tem o que provar
        }
        let entry = StartupEntry {
            name: "BU_TESTE_NAO_EXISTE".into(),
            command: String::new(),
            source: StartupSource::Registry {
                machine: true,
                once: false,
                wow64: false,
            },
            enabled: true,
        };
        assert_eq!(set_enabled(&entry, false), Err(SysError::AccessDenied));
    }

    #[test]
    fn collector_runs_without_panicking() {
        let _ = StartupCollector.sample();
    }
}
