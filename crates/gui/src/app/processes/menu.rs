//! Menu de contexto da aba Processos. Só desenha e devolve a escolha; quem aplica é `processes.rs`.

use buscaultra_sys::process::PriorityClass;
use eframe::egui::{self, RichText};

use super::commands::Verb;
use crate::theme;
use crate::widgets::menu_item as item;

const MENU_W: f32 = 270.0;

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

/// O que o menu precisa saber sobre a seleção e o processo único, se houver.
pub(super) struct MenuCtx {
    pub count: usize,
    /// Modo de eficiência atual, quando os fatos já chegaram.
    pub efficiency: Option<bool>,
    /// Caminho do executável (só com um processo selecionado e fatos prontos).
    pub image: Option<String>,
    /// Nome do executável do processo único (para criar regra).
    pub name: Option<String>,
}

/// Escolha do menu.
pub(super) enum Pick {
    Verb(Verb),
    /// Abre a Busca na pasta dada.
    Locate(String),
    /// Mostra o executável no Explorer.
    Reveal(String),
    /// Abre o Espaço na pasta dada.
    SpaceOf(String),
    /// Abre a janela de regras, com o formulário preenchido para este executável (se houver).
    Rule(Option<String>),
    /// Reinicia o Explorer.
    RestartExplorer,
    /// Abre a caixa "Executar" do Windows.
    NewTask,
    /// Grava a lista atual em CSV.
    Export,
}

pub(super) fn draw(ui: &mut egui::Ui, m: &MenuCtx) -> Option<Pick> {
    let p = theme::palette(ui.ctx());
    let mut pick = None;
    ui.set_width(MENU_W);
    let single = m.count == 1;
    if item(ui, RichText::new("Encerrar processo").color(p.danger), "Del") {
        pick = Some(Pick::Verb(Verb::Terminate));
    }
    if item(ui, "Encerrar árvore", "") {
        pick = Some(Pick::Verb(Verb::TerminateTree));
    }
    ui.separator();
    ui.menu_button("Prioridade", |ui| {
        for (class, label) in PRIORITIES {
            if item(ui, label, "") {
                pick = Some(Pick::Verb(Verb::Priority(class)));
            }
        }
    });
    let (eco_label, eco_on) =
        if m.efficiency == Some(true) { ("Desativar modo de eficiência", false) } else { ("Ativar modo de eficiência", true) };
    if item(ui, eco_label, "") {
        pick = Some(Pick::Verb(Verb::Efficiency(eco_on)));
    }
    if item(ui, "Suspender", "") {
        pick = Some(Pick::Verb(Verb::Suspend));
    }
    if item(ui, "Retomar", "") {
        pick = Some(Pick::Verb(Verb::Resume));
    }
    if single && item(ui, "Criar arquivo de despejo", "") {
        pick = Some(Pick::Verb(Verb::Dump));
    }
    if single && item(ui, "Criar regra para este processo…", "") {
        pick = Some(Pick::Rule(m.name.clone()));
    }
    if let Some(image) = m.image.as_deref().filter(|_| single) {
        ui.separator();
        if item(ui, "Mostrar no Explorer", "") {
            pick = Some(Pick::Reveal(image.to_owned()));
        }
        if let Some(folder) = parent_dir(image) {
            if item(ui, "Localizar na Busca", "") {
                pick = Some(Pick::Locate(folder.clone()));
            }
            if item(ui, "Espaço da pasta", "") {
                pick = Some(Pick::SpaceOf(folder));
            }
        }
    }
    pick
}

/// Itens do menu ⋯ da barra da aba (ações que não dependem da seleção).
pub(super) fn more_items(ui: &mut egui::Ui) -> Option<Pick> {
    ui.set_width(MENU_W);
    if item(ui, "Executar nova tarefa…", "") {
        return Some(Pick::NewTask);
    }
    if item(ui, "Reiniciar o Explorer", "") {
        return Some(Pick::RestartExplorer);
    }
    if item(ui, "Regras de processo…", "") {
        return Some(Pick::Rule(None));
    }
    if item(ui, "Exportar lista…", "") {
        return Some(Pick::Export);
    }
    None
}

/// Pasta de um caminho completo (`None` se não houver).
pub(super) fn parent_dir(path: &str) -> Option<String> {
    let (dir, _) = path.rsplit_once('\\')?;
    Some(if dir.len() == 2 { format!("{dir}\\") } else { dir.to_owned() })
}

#[cfg(test)]
mod tests {
    use super::*;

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
