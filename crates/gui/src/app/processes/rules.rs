//! Regras de processo (prioridade e modo de eficiência por executável): edição pura da lista,
//! formulário e gravação em `rules.json`. A aplicação é feita pela amostragem (`buscaultra_sys::rules`).

use std::fs;
use std::path::Path;

use buscaultra_sys::process::PriorityClass;
use buscaultra_sys::rules::Rule;

use super::menu::priority_label;

/// Dados digitados no formulário de regra. `image` vazio = regra nova.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct RuleForm {
    pub image: String,
    pub priority: Option<PriorityClass>,
    pub efficiency: bool,
}

/// Regra pronta para gravar, ou o motivo de não poder gravar (texto para o usuário).
pub fn from_form(form: &RuleForm) -> Result<Rule, &'static str> {
    let image = form.image.trim().to_ascii_lowercase();
    if image.is_empty() || image.contains(['\\', '/']) {
        return Err("Informe o nome do executável, sem caminho (ex.: chrome.exe).");
    }
    if form.priority.is_none() && !form.efficiency {
        return Err("Escolha uma prioridade ou o modo de eficiência.");
    }
    Ok(Rule { image, priority: form.priority, efficiency: form.efficiency })
}

/// Formulário preenchido com uma regra existente, para editá-la.
pub fn form_of(rule: &Rule) -> RuleForm {
    RuleForm { image: rule.image.clone(), priority: rule.priority, efficiency: rule.efficiency }
}

/// Insere a regra ou troca a que já existe para o mesmo executável (sem diferenciar maiúsculas).
pub fn upsert(rules: &mut Vec<Rule>, rule: Rule) {
    match rules.iter_mut().find(|r| r.image == rule.image) {
        Some(slot) => *slot = rule,
        None => rules.push(rule),
    }
}

/// Remove a regra do executável `image`. Devolve se havia alguma.
pub fn remove(rules: &mut Vec<Rule>, image: &str) -> bool {
    let before = rules.len();
    rules.retain(|r| !r.image.eq_ignore_ascii_case(image));
    rules.len() != before
}

/// Grava a lista em `path` (cria a pasta se preciso). Erros voltam como texto para o aviso.
pub fn save_to(path: &Path, rules: &[Rule]) -> Result<(), String> {
    let json = serde_json::to_string_pretty(rules).map_err(|e| e.to_string())?;
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    fs::write(path, json).map_err(|e| e.to_string())
}

/// Rótulo da prioridade de uma regra (`Sem alteração` quando a regra não mexe nela).
pub fn priority_text(priority: Option<PriorityClass>) -> &'static str {
    match priority {
        Some(class) => priority_label(class),
        None => "Sem alteração",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("buscaultra-regras-gui-{}", std::process::id()));
        dir.join(name)
    }

    fn rule(image: &str, efficiency: bool) -> Rule {
        Rule { image: image.to_owned(), priority: Some(PriorityClass::Idle), efficiency }
    }

    #[test]
    fn upsert_adds_then_replaces_the_rule_of_the_same_image() {
        let mut rules = Vec::new();
        upsert(&mut rules, rule("chrome.exe", false));
        upsert(&mut rules, rule("chrome.exe", true));
        assert_eq!(rules.len(), 1);
        assert!(rules[0].efficiency);
    }

    #[test]
    fn remove_drops_the_rule_and_reports_whether_it_existed() {
        let mut rules = vec![rule("a.exe", false), rule("b.exe", false)];
        assert!(remove(&mut rules, "A.EXE"));
        assert!(!remove(&mut rules, "a.exe"));
        assert_eq!(rules.len(), 1);
        assert_eq!(rules[0].image, "b.exe");
    }

    #[test]
    fn saved_rules_load_back_the_same() {
        let path = scratch("ida-e-volta.json");
        let rules = vec![rule("notepad.exe", true)];
        save_to(&path, &rules).expect("grava");
        assert_eq!(buscaultra_sys::rules::load_from(&path), rules);
        let _ = fs::remove_file(&path);
    }

    #[test]
    fn form_needs_a_bare_image_name_and_one_setting() {
        let ok = RuleForm { image: " Chrome.EXE ".into(), priority: None, efficiency: true };
        assert_eq!(from_form(&ok).map(|r| r.image), Ok("chrome.exe".to_owned()));
        let no_setting = RuleForm { image: "a.exe".into(), ..RuleForm::default() };
        assert!(from_form(&no_setting).is_err());
        let with_path = RuleForm { image: r"C:\a.exe".into(), efficiency: true, ..RuleForm::default() };
        assert!(from_form(&with_path).is_err());
        assert!(from_form(&RuleForm { efficiency: true, ..RuleForm::default() }).is_err());
    }

    #[test]
    fn form_round_trips_an_existing_rule() {
        let r = rule("a.exe", true);
        assert_eq!(from_form(&form_of(&r)), Ok(r));
    }

    #[test]
    fn blank_priority_reads_as_no_change() {
        assert_eq!(priority_text(None), "Sem alteração");
        assert_eq!(priority_text(Some(PriorityClass::Idle)), "Baixa");
    }
}
