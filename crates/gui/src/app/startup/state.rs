//! Estado da aba Inicialização, guardado na memória do egui e compartilhado com as threads de
//! coleta e de ação (a interface só desenha o último snapshot).

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use buscaultra_sys::error::SysError;
use buscaultra_sys::startup::{self, StartupCollector, StartupEntry};
use buscaultra_view::action_text::action_error;
use buscaultra_view::sort::SortSpec;
use eframe::egui;

use super::rows::Order;
use crate::table::TableState;

const STATE_ID: &str = "inicializacao";
/// Mensagem para ações que exigem administrador (HKLM e pasta de todos os usuários).
pub(super) const ADMIN_MSG: &str =
    "Esta ação exige administrador. Reabra o BuscaUltra como administrador.";

#[derive(Default)]
pub(super) struct StartupState {
    /// `None` até a primeira coleta terminar.
    pub entries: Option<Vec<StartupEntry>>,
    /// Índices em `entries` dos itens escolhidos (em ordem crescente).
    pub selected: Vec<usize>,
    /// Âncora do Shift+clique: último item clicado sem Shift.
    pub anchor: Option<usize>,
    pub table: TableState,
    /// Colunas ordenadas, em ordem de prioridade (clicar cicla a coluna).
    pub sort: SortSpec<&'static str>,
    /// Ordem exibida; zerada a cada coleta nova.
    pub order: Option<Order>,
    /// Uma coleta ou ação está em andamento.
    pub busy: bool,
    /// Itens aguardando confirmação para serem desabilitados.
    pub confirm: Option<Vec<StartupEntry>>,
    /// Item cujas propriedades estão abertas.
    pub props: Option<StartupEntry>,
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

/// Habilita ou desabilita todos os itens; depois recoleta e guarda o resultado para o aviso.
pub(super) fn set_enabled(ctx: &egui::Context, shared: &Shared, items: Vec<StartupEntry>, enabled: bool) {
    run(ctx, shared, move || Some(apply(&items, enabled)));
}

/// Aplica a todos, parando no primeiro erro. O aviso traz a contagem ou o motivo.
fn apply(items: &[StartupEntry], enabled: bool) -> (String, bool) {
    for item in items {
        if let Err(error) = startup::set_enabled(item, enabled) {
            return (message(error), true);
        }
    }
    (done_text(items.len(), enabled), false)
}

/// "Item habilitado" ou "3 itens desabilitados".
fn done_text(count: usize, enabled: bool) -> String {
    let base = if enabled { "habilitado" } else { "desabilitado" };
    match count {
        1 => format!("Item {base}"),
        n => format!("{n} itens {base}s"),
    }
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
        st.order = None;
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
