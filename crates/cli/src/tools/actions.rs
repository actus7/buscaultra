//! Ferramentas que alteram algo (ações). Ainda não há nenhuma. Cada ação declara
//! `readOnlyHint: false` e `destructiveHint` explícito, e executa dentro de
//! `access::guarded`, que aplica a permissão do agente. Ações destrutivas vão para a
//! Lixeira por padrão.

// shortcut: sem ações ainda, o módulo só existe para a lista de ferramentas; tirar o allow na primeira ação.
#![allow(dead_code)]

pub const NOMES: &[&str] = &[];

pub fn definitions() -> Vec<serde_json::Value> {
    Vec::new()
}

pub fn call(_name: &str, _args: &serde_json::Value, _agente: &str) -> Option<Result<String, String>> {
    None
}
