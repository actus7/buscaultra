//! Ferramentas de consulta do sistema. Ainda não há nenhuma: as próximas frentes declaram
//! aqui as suas (`NOMES`, `definitions` e o despacho em `call`).

pub const NOMES: &[&str] = &[];

pub fn definitions() -> Vec<serde_json::Value> {
    Vec::new()
}

pub fn call(_name: &str, _args: &serde_json::Value, _agente: &str) -> Option<Result<String, String>> {
    None
}
