//! Janela de regras de processo: lista as regras salvas, edita e cria. Quem grava é `ProcessesState`.

use buscaultra_sys::rules::Rule;
use eframe::egui::{self, RichText};

use super::menu::PRIORITIES;
use super::rules::{self, RuleForm};
use super::state::ProcessesState;
use crate::theme;

const WINDOW_W: f32 = 460.0;
const IMAGE_FIELD_W: f32 = 200.0;

/// Ação escolhida na janela, aplicada depois de desenhar (a janela não toca no estado).
enum Action {
    Edit(Rule),
    Remove(String),
    Save,
}

/// Desenha a janela se estiver aberta. Devolve o aviso de erro da última ação, se houver.
pub(super) fn show(ctx: &egui::Context, st: &mut ProcessesState) -> Option<String> {
    if !st.rules_open {
        return None;
    }
    let mut open = st.rules_open;
    let list = st.rules().to_vec();
    let mut action = None;
    egui::Window::new("Regras de processo")
        .open(&mut open)
        .default_width(WINDOW_W)
        .collapsible(false)
        .show(ctx, |ui| {
            action = window_body(ui, &list, &mut st.rule_form);
        });
    st.rules_open = open;
    apply(st, action?)
}

fn window_body(ui: &mut egui::Ui, list: &[Rule], form: &mut RuleForm) -> Option<Action> {
    let p = theme::palette(ui.ctx());
    let mut action = None;
    if list.is_empty() {
        ui.label(RichText::new("Nenhuma regra. Ela vale para cada processo novo com o mesmo nome.").color(p.text2));
    }
    for rule in list {
        ui.horizontal(|ui| {
            ui.label(RichText::new(&rule.image).color(p.text).strong());
            let eco = if rule.efficiency { "eficiência ativa" } else { "eficiência inativa" };
            ui.label(RichText::new(format!("{} · {eco}", rules::priority_text(rule.priority))).color(p.text2));
            if ui.small_button("Editar").clicked() {
                action = Some(Action::Edit(rule.clone()));
            }
            if ui.small_button("Remover").clicked() {
                action = Some(Action::Remove(rule.image.clone()));
            }
        });
    }
    ui.separator();
    form_fields(ui, form);
    if ui.button("Salvar regra").clicked() {
        action = Some(Action::Save);
    }
    action
}

fn form_fields(ui: &mut egui::Ui, form: &mut RuleForm) {
    ui.horizontal(|ui| {
        ui.label("Executável");
        ui.add(egui::TextEdit::singleline(&mut form.image).hint_text("ex.: chrome.exe").desired_width(IMAGE_FIELD_W));
    });
    ui.horizontal(|ui| {
        ui.label("Prioridade");
        egui::ComboBox::from_id_salt("regra_prioridade").selected_text(rules::priority_text(form.priority)).show_ui(ui, |ui| {
            ui.selectable_value(&mut form.priority, None, "Sem alteração");
            for (class, label) in PRIORITIES {
                ui.selectable_value(&mut form.priority, Some(class), label);
            }
        });
    });
    ui.checkbox(&mut form.efficiency, "Modo de eficiência");
}

/// Aplica a ação. Devolve o texto do erro (validação ou gravação), se houver.
fn apply(st: &mut ProcessesState, action: Action) -> Option<String> {
    match action {
        Action::Edit(rule) => {
            st.rule_form = rules::form_of(&rule);
            None
        }
        Action::Remove(image) => st.change_rules(|rs| {
            rules::remove(rs, &image);
        }).err(),
        Action::Save => match rules::from_form(&st.rule_form) {
            Ok(rule) => {
                let result = st.change_rules(|rs| rules::upsert(rs, rule));
                if result.is_ok() {
                    st.rule_form = RuleForm::default();
                }
                result.err()
            }
            Err(text) => Some(text.to_owned()),
        },
    }
}
