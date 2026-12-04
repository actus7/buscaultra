//! Menus da aba Processos. `process_menu` e `more_menu` são funções puras sobre o estado da
//! seleção: devolvem `MenuEntry` (desenhado por `widgets::entries_ui`) e `processes.rs` aplica a
//! ação escolhida.

use buscaultra_sys::process::{PriorityClass, ProcessKey};

use super::commands::Verb;
use crate::theme::icon;
use crate::widgets::MenuEntry;

/// Prioridades oferecidas, na ordem do menu. O rótulo é o de Gerenciador de Tarefas.
pub(super) const PRIORITIES: [(PriorityClass, &str); 6] = [
    (PriorityClass::Realtime, "Tempo real"),
    (PriorityClass::High, "Alta"),
    (PriorityClass::AboveNormal, "Acima do normal"),
    (PriorityClass::Normal, "Normal"),
    (PriorityClass::BelowNormal, "Abaixo do normal"),
    (PriorityClass::Idle, "Baixa"),
];

/// Rótulo de uma prioridade (`—` quando desconhecida).
pub(super) fn priority_label(class: PriorityClass) -> &'static str {
    PRIORITIES.iter().find(|(c, _)| *c == class).map_or("—", |(_, label)| label)
}

/// Ação escolhida num menu da aba. Sem dados: quem aplica consulta o estado da seleção.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ProcAct {
    Verb(Verb),
    /// Mostra o executável no Explorer.
    Reveal,
    /// Abre a Busca na pasta do executável.
    Locate,
    /// Abre o Espaço na pasta do executável.
    SpaceOf,
    /// Abre a janela de regras com o formulário preenchido para o processo único.
    Rule,
    /// Abre a janela de regras sem um processo específico.
    RulesWindow,
    CopyPid,
    CopyName,
    CopyPath,
    RestartExplorer,
    /// Abre a caixa "Executar" do Windows.
    NewTask,
    /// Grava a lista atual em CSV.
    Export,
}

/// O que os menus precisam saber sobre a seleção.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(super) struct MenuCtx {
    /// Processos alvo (linhas clicadas, ou a seleção quando a linha já estava nela).
    pub keys: Vec<ProcessKey>,
    /// Quantos processos estão selecionados.
    pub count: usize,
    /// PID do processo único selecionado.
    pub pid: Option<u32>,
    /// Modo de eficiência atual, quando os fatos já chegaram.
    pub efficiency: Option<bool>,
    /// Caminho do executável (só com um processo selecionado e fatos prontos).
    pub image: Option<String>,
    /// Nome do executável do processo único.
    pub name: Option<String>,
}

impl MenuCtx {
    fn single(&self) -> bool {
        self.count == 1
    }

    fn has_folder(&self) -> bool {
        self.single() && self.image.as_deref().and_then(parent_dir).is_some()
    }
}

fn item(id: ProcAct, label: &'static str, icon: &'static str, enabled: bool) -> MenuEntry<ProcAct> {
    MenuEntry::Item { id, label, icon, shortcut: None, danger: false, enabled }
}

/// Menu de contexto da seleção (clique direito ou Menu/Shift+F10).
pub(super) fn process_menu(m: &MenuCtx) -> Vec<MenuEntry<ProcAct>> {
    let any = m.count > 0;
    let (eco_label, eco_on) = if m.efficiency == Some(true) {
        ("Desativar modo de eficiência", false)
    } else {
        ("Ativar modo de eficiência", true)
    };
    let priorities = PRIORITIES
        .iter()
        .map(|&(class, label)| MenuEntry::Item {
            id: ProcAct::Verb(Verb::Priority(class)),
            label,
            icon: "",
            shortcut: None,
            danger: class == PriorityClass::Realtime,
            enabled: any,
        })
        .collect();
    vec![
        MenuEntry::Item {
            id: ProcAct::Verb(Verb::Terminate),
            label: "Encerrar processo",
            icon: icon::CLEAR,
            shortcut: Some("Del"),
            danger: true,
            enabled: any,
        },
        item(ProcAct::Verb(Verb::TerminateTree), "Encerrar árvore", "", any),
        MenuEntry::Separator,
        item(ProcAct::Verb(Verb::Suspend), "Suspender", "", any),
        item(ProcAct::Verb(Verb::Resume), "Retomar", "", any),
        MenuEntry::Submenu { label: "Prioridade", icon: icon::OPTIONS, items: priorities },
        item(ProcAct::Verb(Verb::Efficiency(eco_on)), eco_label, "", any),
        MenuEntry::Separator,
        item(ProcAct::Reveal, "Abrir local do arquivo", icon::FOLDER_OPEN, m.image.is_some() && m.single()),
        item(ProcAct::Locate, "Localizar na Busca", icon::SEARCH, m.has_folder()),
        item(ProcAct::SpaceOf, "Espaço da pasta", icon::DRIVE, m.has_folder()),
        MenuEntry::Separator,
        item(ProcAct::CopyPid, "Copiar PID", icon::COPY, m.pid.is_some()),
        item(ProcAct::CopyName, "Copiar nome", icon::COPY, m.name.is_some()),
        item(ProcAct::CopyPath, "Copiar caminho", icon::COPY, m.image.is_some() && m.single()),
        MenuEntry::Separator,
        item(ProcAct::Rule, "Criar regra para este processo…", icon::OPTIONS, m.name.is_some()),
        item(ProcAct::Verb(Verb::Dump), "Criar arquivo de despejo", "", m.single()),
    ]
}

/// Itens do menu ⋯ da barra da aba (ações que não dependem da seleção).
pub(super) fn more_menu() -> Vec<MenuEntry<ProcAct>> {
    vec![
        item(ProcAct::NewTask, "Executar nova tarefa…", icon::BOLT, true),
        item(ProcAct::RestartExplorer, "Reiniciar o Explorer", icon::BACK, true),
        item(ProcAct::RulesWindow, "Regras de processo…", icon::OPTIONS, true),
        item(ProcAct::Export, "Exportar lista…", icon::DOC, true),
    ]
}

/// Pasta de um caminho completo (`None` se não houver).
pub(super) fn parent_dir(path: &str) -> Option<String> {
    let (dir, _) = path.rsplit_once('\\')?;
    Some(if dir.len() == 2 { format!("{dir}\\") } else { dir.to_owned() })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn flat(entries: &[MenuEntry<ProcAct>]) -> Vec<(ProcAct, bool)> {
        let mut out = Vec::new();
        for entry in entries {
            match entry {
                MenuEntry::Item { id, enabled, .. } => out.push((*id, *enabled)),
                MenuEntry::Submenu { items, .. } => out.extend(flat(items)),
                MenuEntry::Separator => {}
            }
        }
        out
    }

    fn enabled(entries: &[MenuEntry<ProcAct>], id: ProcAct) -> bool {
        flat(entries).iter().any(|(i, on)| *i == id && *on)
    }

    fn single() -> MenuCtx {
        MenuCtx {
            keys: Vec::new(),
            count: 1,
            pid: Some(42),
            efficiency: Some(false),
            image: Some(r"C:\Apps\app.exe".into()),
            name: Some("app.exe".into()),
        }
    }

    #[test]
    fn empty_selection_disables_every_action() {
        let menu = process_menu(&MenuCtx::default());
        assert!(flat(&menu).iter().all(|(_, on)| !on), "sem seleção nada vale");
    }

    #[test]
    fn single_process_with_known_path_enables_file_and_copy_actions() {
        let menu = process_menu(&single());
        for id in [ProcAct::Reveal, ProcAct::Locate, ProcAct::SpaceOf, ProcAct::CopyPath, ProcAct::Rule] {
            assert!(enabled(&menu, id), "{id:?} deveria estar habilitado");
        }
        assert!(enabled(&menu, ProcAct::Verb(Verb::Terminate)));
    }

    #[test]
    fn several_processes_keep_kill_but_disable_single_only_actions() {
        let many = MenuCtx { count: 3, pid: None, name: None, image: None, ..single() };
        let menu = process_menu(&many);
        assert!(enabled(&menu, ProcAct::Verb(Verb::Terminate)));
        assert!(enabled(&menu, ProcAct::Verb(Verb::Priority(PriorityClass::Idle))));
        for id in [ProcAct::Locate, ProcAct::CopyPid, ProcAct::CopyPath, ProcAct::Rule] {
            assert!(!enabled(&menu, id), "{id:?} vale só para um processo");
        }
    }

    #[test]
    fn efficiency_entry_offers_the_opposite_of_current_state() {
        let off = process_menu(&single());
        assert!(enabled(&off, ProcAct::Verb(Verb::Efficiency(true))));
        let on = process_menu(&MenuCtx { efficiency: Some(true), ..single() });
        assert!(enabled(&on, ProcAct::Verb(Verb::Efficiency(false))));
    }

    #[test]
    fn parent_dir_keeps_drive_root_with_backslash() {
        assert_eq!(parent_dir(r"C:\Windows\explorer.exe").as_deref(), Some(r"C:\Windows"));
        assert_eq!(parent_dir(r"C:\explorer.exe").as_deref(), Some(r"C:\"));
        assert_eq!(parent_dir("explorer.exe"), None);
    }

    #[test]
    fn every_priority_has_a_label() {
        assert_eq!(priority_label(PriorityClass::Normal), "Normal");
        assert_eq!(priority_label(PriorityClass::Realtime), "Tempo real");
        assert_eq!(PRIORITIES.len(), 6);
    }
}
