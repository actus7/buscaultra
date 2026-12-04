//! Aviso do menu "Exportar lista…" das abas. O CSV em si fica em `table::csv`.

use std::io;

use buscaultra_view::format;

use super::App;

/// Texto do aviso e se é erro; `None` quando o usuário cancelou (não avisa).
pub(super) fn message(result: io::Result<Option<usize>>) -> Option<(String, bool)> {
    match result {
        Ok(Some(rows)) => Some((format!("{} linhas exportadas", format::count(rows)), false)),
        Ok(None) => None,
        Err(e) => Some((format!("Não foi possível exportar a lista: {e}"), true)),
    }
}

impl App {
    pub(super) fn after_export(&mut self, result: io::Result<Option<usize>>) {
        match message(result) {
            Some((text, false)) => self.toast(text),
            Some((text, true)) => self.toast_error(text),
            None => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cancelling_the_dialog_shows_nothing() {
        assert_eq!(message(Ok(None)), None);
    }

    #[test]
    fn failure_is_an_error_message() {
        let (text, error) = message(Err(io::Error::other("disco cheio"))).expect("aviso");
        assert!(error);
        assert!(text.contains("disco cheio"));
    }
}
