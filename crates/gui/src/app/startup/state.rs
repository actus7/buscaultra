//! Estado da aba Inicialização, guardado na memória do egui e compartilhado com as threads de
//! coleta e de ação (a interface só desenha o último snapshot).

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use buscaultra_sys::error::SysError;
use buscaultra_sys::startup::{self, StartupCollector, StartupEntry};
use buscaultra_view::action_text::action_error;
use eframe::egui;

use crate::table::TableState;

const STATE_ID: &str = "inicializacao";
/// Mensagem para ações que exigem administrador (HKLM e pasta de todos os usuários).
pub(super) const ADMIN_MSG: &str =
    "Esta ação exige administrador. Reabra o BuscaUltra como administrador.";

#[derive(Default)]
pub(super) struct StartupState {
    /// `None` até a primeira coleta terminar.
    pub entries: Option<Vec<StartupEntry>>,
    /// Índice em `entries` do item escolhido.
    pub selected: Option<usize>,
    pub table: TableState,
    /// Uma coleta ou ação está em andamento.
    pub busy: bool,
    /// Aviso pendente para a interface: texto e se é erro.
    pub notice: Option<(String, bool)>,
}

pub(super) type Shared = Arc<Mutex<StartupState>>;

/// Estado compartilhado desta aba (criado na primeira vez e mantido pelo egui).
pub(super) fn shared(ctx: &egui::Context) -> Shared {
    ctx.data_mut(|d| {
        d.get_temp_mut_or_default::<Shared>(egui::Id::unique(STATE_ID))
            .clone()
    })
}

pub(super) fn lock(shared: &Shared) -> MutexGuard<'_, StartupState> {
    shared.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Recoleta a lista numa thread própria (ignorada se já houver uma coleta ou ação em andamento).
pub(super) fn refresh(ctx: &egui::Context, shared: &Shared) {
    run(ctx, shared, || None);
}

/// Habilita ou desabilita o item; depois recoleta e guarda o resultado para o aviso.
pub(super) fn toggle(ctx: &egui::Context, shared: &Shared, item: StartupEntry) {
    let enabled = !item.enabled;
    run(ctx, shared, move || {
        Some(match startup::set_enabled(&item, enabled) {
            Ok(()) if enabled => ("Item habilitado".to_owned(), false),
            Ok(()) => ("Item desabilitado".to_owned(), false),
            Err(error) => (message(error), true),
        })
    });
}

/// Roda `job` (pode ser só uma recoleta) numa thread, depois recolhe a lista atual.
fn run(
    ctx: &egui::Context,
    shared: &Shared,
    job: impl FnOnce() -> Option<(String, bool)> + Send + 'static,
) {
    {
        let mut st = lock(shared);
        if st.busy {
            return;
        }
        st.busy = true;
    }
    let (ctx, shared) = (ctx.clone(), shared.clone());
    std::thread::spawn(move || {
        let notice = job();
        let entries = StartupCollector.sample();
        let mut st = lock(&shared);
        st.entries = Some(entries);
        if notice.is_some() {
            st.notice = notice;
        }
        st.busy = false;
        drop(st);
        ctx.request_repaint();
    });
}

/// Texto em pt-BR de uma falha. Falta de administrador ganha instrução própria.
fn message(error: SysError) -> String {
    match error {
        SysError::AccessDenied => ADMIN_MSG.to_owned(),
        other => action_error(other),
    }
}
