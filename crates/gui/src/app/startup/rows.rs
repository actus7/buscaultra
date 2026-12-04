//! Linhas da tabela de inicialização: colunas, rótulos em pt-BR e filtro.

use std::path::Path;

use buscaultra_sys::startup::{StartupEntry, StartupSource};
use eframe::egui::FontId;

use crate::table::{simple_job, Cell, Column, TableSource};
use crate::theme::Palette;

const TEXT_SIZE: f32 = 13.0;

pub(super) const COLS: [Column; 4] = [
    Column {
        key: "name",
        title: "Nome",
        default: 240.0,
        numeric: false,
    },
    Column {
        key: "source",
        title: "Origem",
        default: 200.0,
        numeric: false,
    },
    Column {
        key: "state",
        title: "Estado",
        default: 110.0,
        numeric: false,
    },
    Column {
        key: "command",
        title: "Comando",
        default: 460.0,
        numeric: false,
    },
];

/// Nome exibido: sem extensão na pasta, último trecho na tarefa, o próprio valor no registro.
pub(super) fn display_name(entry: &StartupEntry) -> String {
    match entry.source {
        StartupSource::StartupFolder { .. } => Path::new(&entry.name).file_stem().map_or_else(
            || entry.name.clone(),
            |stem| stem.to_string_lossy().into_owned(),
        ),
        StartupSource::ScheduledTask => entry
            .name
            .rsplit('\\')
            .next()
            .unwrap_or(&entry.name)
            .to_owned(),
        _ => entry.name.clone(),
    }
}

pub(super) fn source_label(source: StartupSource) -> &'static str {
    match source {
        StartupSource::Registry {
            machine: false,
            once: false,
            ..
        } => "Registro do usuário",
        StartupSource::Registry {
            machine: true,
            once: false,
            ..
        } => "Registro (todos os usuários)",
        StartupSource::Registry {
            machine: false,
            once: true,
            ..
        } => "RunOnce do usuário",
        StartupSource::Registry {
            machine: true,
            once: true,
            ..
        } => "RunOnce (todos os usuários)",
        StartupSource::StartupFolder { all_users: false } => "Pasta do usuário",
        StartupSource::StartupFolder { all_users: true } => "Pasta (todos os usuários)",
        StartupSource::ScheduledTask => "Tarefa agendada",
        StartupSource::MsixTask => "Aplicativo da Store",
    }
}

/// Habilitar e desabilitar não se aplica a RunOnce (roda uma vez) nem a pacotes MSIX.
pub(super) fn can_toggle(source: StartupSource) -> bool {
    !matches!(
        source,
        StartupSource::Registry { once: true, .. } | StartupSource::MsixTask
    )
}

/// Índices de `entries` que casam com o filtro (nome, origem ou comando), sem diferenciar maiúsculas.
pub(super) fn order(entries: &[StartupEntry], filter: &str) -> Vec<usize> {
    let needle = filter.trim().to_lowercase();
    entries
        .iter()
        .enumerate()
        .filter(|(_, entry)| {
            needle.is_empty()
                || [
                    display_name(entry),
                    source_label(entry.source).to_owned(),
                    entry.command.clone(),
                ]
                .iter()
                .any(|text| text.to_lowercase().contains(&needle))
        })
        .map(|(index, _)| index)
        .collect()
}

/// Fonte de linhas para a tabela genérica: `order` aponta para `entries`.
pub(super) struct StartupRows<'a> {
    pub entries: &'a [StartupEntry],
    pub order: &'a [usize],
    pub selected: Option<usize>,
}

impl StartupRows<'_> {
    fn entry(&self, row: usize) -> Option<&StartupEntry> {
        self.entries.get(*self.order.get(row)?)
    }
}

impl TableSource for StartupRows<'_> {
    fn total(&self) -> usize {
        self.order.len()
    }

    fn loaded(&self, _row: usize) -> bool {
        true
    }

    fn selected(&self, row: usize) -> bool {
        self.order
            .get(row)
            .is_some_and(|index| Some(*index) == self.selected)
    }

    fn cursor(&self) -> Option<usize> {
        let selected = self.selected?;
        self.order.iter().position(|index| *index == selected)
    }

    fn cell(&self, row: usize, key: &str, p: &Palette) -> Option<Cell> {
        let entry = self.entry(row)?;
        let (text, color) = match key {
            "name" => (display_name(entry), p.text),
            "source" => (source_label(entry.source).to_owned(), p.text2),
            "state" if entry.enabled => ("Habilitado".to_owned(), p.ok),
            "state" => ("Desabilitado".to_owned(), p.text3),
            _ => (entry.command.clone(), p.text2),
        };
        Some(Cell {
            job: simple_job(&text, FontId::proportional(TEXT_SIZE), color),
            right: false,
            lead: None,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(name: &str, command: &str, source: StartupSource) -> StartupEntry {
        StartupEntry {
            name: name.into(),
            command: command.into(),
            source,
            enabled: true,
        }
    }

    #[test]
    fn filter_matches_name_source_or_command_ignoring_case() {
        let run = StartupSource::Registry {
            machine: false,
            once: false,
            wow64: false,
        };
        let entries = [
            item("Discord", r"C:\Discord\Update.exe", run),
            item("Outro", r"C:\x\y.exe", run),
        ];
        assert_eq!(order(&entries, "DISCORD"), vec![0]);
        assert_eq!(order(&entries, "x\\y"), vec![1]);
        assert_eq!(order(&entries, "registro"), vec![0, 1]);
        assert_eq!(order(&entries, "  "), vec![0, 1]);
    }

    #[test]
    fn folder_name_drops_the_extension_and_task_name_keeps_the_last_segment() {
        let folder = item(
            "Atalho.lnk",
            "",
            StartupSource::StartupFolder { all_users: false },
        );
        assert_eq!(display_name(&folder), "Atalho");
        let task = item(r"\Meu\Backup", "", StartupSource::ScheduledTask);
        assert_eq!(display_name(&task), "Backup");
    }

    #[test]
    fn run_once_and_msix_cannot_be_toggled() {
        assert!(!can_toggle(StartupSource::Registry {
            machine: false,
            once: true,
            wow64: false
        }));
        assert!(!can_toggle(StartupSource::MsixTask));
        assert!(can_toggle(StartupSource::ScheduledTask));
    }
}
