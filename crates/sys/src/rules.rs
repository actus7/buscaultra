//! Regras persistentes por nome de executável, aplicadas a cada processo novo que a amostragem
//! vê. A amostragem só coleta o roster com a aba Processos visível: processos que nascem e morrem
//! com outra aba aberta não recebem regra (limitação deliberada, para não amostrar em segundo plano).
//! Arquivo: %APPDATA%\BuscaUltra\rules.json.

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::actions;
use crate::process::{PriorityClass, Process, ProcessKey};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rule {
    /// Nome do executável em minúsculas, ex.: `chrome.exe`.
    pub image: String,
    pub priority: Option<PriorityClass>,
    pub efficiency: bool,
}

/// Quais processos já foram vistos. A primeira chamada só registra (não aplica regra a quem já
/// estava rodando); as seguintes aplicam a regra a cada chave nova.
#[derive(Default)]
pub struct RuleTracker {
    seen: HashSet<ProcessKey>,
    primed: bool,
}

impl RuleTracker {
    /// Aplica as regras a processos novos. Chamada pela thread de amostragem.
    pub fn apply(&mut self, procs: &[Process], rules: &[Rule]) {
        let was_primed = std::mem::replace(&mut self.primed, true);
        if was_primed && !rules.is_empty() {
            for proc in procs.iter().filter(|p| !self.seen.contains(&p.key)) {
                for rule in rules.iter().filter(|r| r.image.eq_ignore_ascii_case(&proc.name)) {
                    apply_rule(proc.key, rule);
                }
            }
        }
        self.seen = procs.iter().map(|p| p.key).collect();
    }
}

/// Erros não são propagados (a amostragem não pode parar): ficam no log.
/// Eficiência vem antes da prioridade: o modo eficiência força a classe ociosa, e a regra deve prevalecer.
fn apply_rule(key: ProcessKey, rule: &Rule) {
    if rule.efficiency {
        if let Err(error) = actions::set_efficiency(key, true) {
            eprintln!("regra de {}: eficiência não aplicada ({error:?})", rule.image);
        }
    }
    if let Some(class) = rule.priority {
        if let Err(error) = actions::set_priority(key, class) {
            eprintln!("regra de {}: prioridade não aplicada ({error:?})", rule.image);
        }
    }
}

/// Caminho do arquivo de regras, a partir de %APPDATA%.
pub fn default_path() -> Option<PathBuf> {
    std::env::var_os("APPDATA").map(|dir| PathBuf::from(dir).join("BuscaUltra").join("rules.json"))
}

/// Regras salvas; arquivo ausente ou inválido vira lista vazia.
pub fn load() -> Vec<Rule> {
    default_path().map_or_else(Vec::new, |path| load_from(&path))
}

pub fn load_from(path: &Path) -> Vec<Rule> {
    let Ok(text) = fs::read_to_string(path) else {
        return Vec::new();
    };
    match serde_json::from_str::<Vec<Rule>>(&text) {
        Ok(rules) => normalize(rules),
        Err(error) => {
            eprintln!("regras inválidas em {}: {error}", path.display());
            Vec::new()
        }
    }
}

fn normalize(rules: Vec<Rule>) -> Vec<Rule> {
    rules
        .into_iter()
        .map(|rule| Rule {
            image: rule.image.trim().to_ascii_lowercase(),
            ..rule
        })
        .filter(|rule| !rule.image.is_empty())
        .collect()
}

/// Regra pronta para gravar, ou o motivo de não poder gravar (texto para o usuário).
pub fn checked(image: &str, priority: Option<PriorityClass>, efficiency: bool) -> Result<Rule, &'static str> {
    let image = image.trim().to_ascii_lowercase();
    if image.is_empty() || image.contains(['\\', '/']) {
        return Err("Informe o nome do executável, sem caminho (ex.: chrome.exe).");
    }
    if priority.is_none() && !efficiency {
        return Err("Escolha uma prioridade ou o modo de eficiência.");
    }
    Ok(Rule { image, priority, efficiency })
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

#[cfg(test)]
mod tests {
    use super::*;

    fn rule(image: &str) -> Rule {
        Rule {
            image: image.to_owned(),
            priority: Some(PriorityClass::BelowNormal),
            efficiency: true,
        }
    }

    fn scratch_file(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("buscaultra-rules-{}", std::process::id()));
        fs::create_dir_all(&dir).expect("cria pasta temporária");
        dir.join(name)
    }

    #[test]
    fn loads_saved_rules_and_lowercases_names() {
        let path = scratch_file("loads.json");
        fs::write(&path, r#"[{"image":"Chrome.EXE","priority":"above_normal","efficiency":false}]"#)
            .expect("escreve");
        let loaded = load_from(&path);
        assert_eq!(loaded.len(), 1);
        assert_eq!(loaded[0].image, "chrome.exe");
        assert_eq!(loaded[0].priority, Some(PriorityClass::AboveNormal));
        assert!(!loaded[0].efficiency);
        let _ = fs::remove_file(&path);
    }

    #[test]
    fn missing_or_invalid_file_loads_as_empty() {
        assert!(load_from(&scratch_file("nao-existe.json")).is_empty());
        let path = scratch_file("invalido.json");
        fs::write(&path, "{ não é json").expect("escreve");
        assert!(load_from(&path).is_empty());
        let _ = fs::remove_file(&path);
    }

    #[test]
    fn normalize_drops_blank_image_names() {
        let kept = normalize(vec![rule("  "), rule("Notepad.exe")]);
        assert_eq!(kept.len(), 1);
        assert_eq!(kept[0].image, "notepad.exe");
    }

    #[test]
    fn json_uses_snake_case_priority_names() {
        let json = serde_json::to_string(&rule("a.exe")).expect("serializa");
        assert!(json.contains("\"below_normal\""), "{json}");
    }
}

#[cfg(test)]
mod process_tests {
    use super::*;
    use crate::actions::testing::spawn_sleeper_named;
    use crate::process::collect::ProcessCollector;
    use crate::process::facts::facts;

    #[test]
    fn rule_lowers_the_priority_of_a_process_that_starts_after_the_first_sample() {
        // Cópia do ping com nome único: a regra casa só com o filho deste teste.
        let image = format!("buscaultra-teste-{}.exe", std::process::id());
        let rules = [Rule {
            image: image.clone(),
            priority: Some(PriorityClass::BelowNormal),
            efficiency: false,
        }];
        let mut tracker = RuleTracker::default();
        let sample = || ProcessCollector::new().sample().expect("lista os processos");
        tracker.apply(&sample(), &rules);
        let sleeper = spawn_sleeper_named(&image);
        tracker.apply(&sample(), &rules);
        let found = facts(sleeper.key).expect("fatos do filho de teste");
        assert_eq!(found.priority, Some(PriorityClass::BelowNormal));
    }
}
