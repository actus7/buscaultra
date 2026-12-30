//! Ferramentas que alteram algo. Cada uma monta uma [`Acao`] (o que o dono lê, o alvo exato e a
//! execução), e o único caminho para executá-la é `access::guarded`, que aplica o nível do agente.
//! O alvo vai no pedido já resolvido (PID com horário de criação, caminho absoluto): a aprovação
//! de um não serve para outro.

mod files;
mod machine;
mod processes;

use buscaultra_core::agent_access::Class;
use serde_json::{json, Value};

use super::system::process_prop;
use super::{access, acts, tool};

type Resultado = Result<String, String>;

/// Uma ação validada e pronta para pedir permissão.
struct Acao {
    resumo: String,
    alvo: Value,
    executar: Box<dyn FnOnce() -> Resultado>,
}

impl Acao {
    fn new(resumo: impl Into<String>, alvo: Value, executar: impl FnOnce() -> Resultado + 'static) -> Self {
        Self { resumo: resumo.into(), alvo, executar: Box::new(executar) }
    }
}

type Montar = fn(&Value) -> Result<Acao, String>;

const ACOES: &[(&str, Montar)] = &[
    ("delete_files", files::delete),
    ("force_delete", files::force_delete),
    ("move_files", files::move_to),
    ("copy_files", files::copy_to),
    ("rename_files", files::rename),
    ("create_folder", files::create_folder),
    ("open_file", files::open),
    ("end_process", processes::end),
    ("set_process", processes::set),
    ("dump_process", processes::dump),
    ("set_process_rule", processes::rule),
    ("run_program", processes::run_program),
    ("restart_explorer", processes::restart_explorer),
    ("control_service", machine::control_service),
    ("close_connection", machine::close_connection),
    ("set_startup_item", machine::startup_item),
    ("rescan_index", machine::rescan),
    ("set_index_settings", machine::index_settings),
    ("set_app_feature", machine::app_feature),
];

pub const NOMES: &[&str] = &[
    "delete_files", "force_delete", "move_files", "copy_files", "rename_files", "create_folder", "open_file", "end_process", "set_process",
    "dump_process", "set_process_rule", "run_program", "restart_explorer", "control_service", "close_connection", "set_startup_item",
    "rescan_index", "set_index_settings", "set_app_feature",
];

pub fn definitions() -> Vec<Value> {
    let paths = json!({ "type": "array", "minItems": 1, "maxItems": files::MAX_PATHS, "items": { "type": "string" }, "description": "Caminhos absolutos de arquivos ou pastas." });
    let destination = json!({ "type": "string", "description": "Pasta existente (caminho absoluto) que recebe os itens." });
    let priority = json!({ "type": "string", "enum": processes::PRIORITIES });
    vec![
        tool("delete_files", "Excluir arquivos", "Move arquivos ou pastas para a Lixeira. Pastas do Windows, de perfis e do BuscaUltra são recusadas.", &["paths"], json!({
            "paths": paths,
            "permanent": { "type": "boolean", "default": false, "description": "Apagar de vez, sem Lixeira. Só se o usuário pediu exatamente isso." }
        }), acts(true)),
        tool("force_delete", "Forçar exclusão", "Apaga para sempre o que está em uso ou sem permissão, pelo serviço; o que não sair agora sai no próximo reinício. \
Use só quando delete_files falhar por arquivo em uso (veja who_uses).", &["paths"], json!({
            "paths": paths,
            "kill_holders": { "type": "boolean", "default": false, "description": "Encerrar antes os processos que usam os itens." }
        }), acts(true)),
        tool("move_files", "Mover arquivos", "Move itens para uma pasta. Se já houver um item com o mesmo nome no destino, nada é movido.", &["paths", "destination"],
            json!({ "paths": paths, "destination": destination }), acts(false)),
        tool("copy_files", "Copiar arquivos", "Copia itens para uma pasta. Se já houver um item com o mesmo nome no destino, nada é copiado.", &["paths", "destination"],
            json!({ "paths": paths, "destination": destination }), acts(false)),
        tool("rename_files", "Renomear arquivos", "Renomeia um ou vários itens, sem mudar de pasta nem sobrescrever.", &["items"], json!({
            "items": { "type": "array", "minItems": 1, "maxItems": files::MAX_PATHS, "items": { "type": "object", "required": ["path", "new_name"], "properties": {
                "path": { "type": "string", "description": "Caminho absoluto." },
                "new_name": { "type": "string", "description": "Só o nome novo, com extensão." }
            } } }
        }), acts(false)),
        tool("create_folder", "Criar pasta", "Cria uma pasta e as que faltarem acima dela.", &["path"], json!({ "path": { "type": "string", "description": "Caminho absoluto." } }), acts(false)),
        tool("open_file", "Abrir para o usuário", "Abre um arquivo ou pasta no programa padrão, na tela do usuário. Abrir um programa ou script o executa.", &["path"], json!({
            "path": { "type": "string", "description": "Caminho absoluto." },
            "reveal": { "type": "boolean", "default": false, "description": "Só mostrar o item selecionado no Explorador." }
        }), acts(true)),
        tool("end_process", "Encerrar processo", "Encerra um processo. Trabalho não salvo se perde. Processos críticos do Windows são recusados.", &["process"], json!({
            "process": process_prop(),
            "tree": { "type": "boolean", "default": false, "description": "Encerrar também os processos filhos." }
        }), acts(true)),
        tool("set_process", "Ajustar processo", "Muda prioridade, modo de eficiência ou suspensão de um processo que está rodando.", &["process"], json!({
            "process": process_prop(),
            "priority": priority,
            "efficiency": { "type": "boolean", "description": "Modo de eficiência (EcoQoS)." },
            "suspended": { "type": "boolean", "description": "true suspende, false retoma." }
        }), acts(false)),
        tool("dump_process", "Despejo de memória", "Grava um arquivo .dmp do processo para diagnóstico e devolve o caminho.", &["process"], json!({ "process": process_prop() }), acts(false)),
        tool("set_process_rule", "Regra de processo", "Regra permanente por executável: prioridade ou eficiência aplicada sempre que ele iniciar (com o BuscaUltra aberto).", &["image"], json!({
            "image": { "type": "string", "description": "Nome do executável, sem caminho, ex.: chrome.exe." },
            "priority": priority,
            "efficiency": { "type": "boolean", "default": false },
            "remove": { "type": "boolean", "default": false, "description": "Apagar a regra deste executável." }
        }), acts(false)),
        tool("run_program", "Executar programa", "Inicia um programa, documento ou endereço na tela do usuário, como o Executar do Windows. Não devolve a saída.", &["command"], json!({
            "command": { "type": "string", "description": "Programa e argumentos; caminho com espaços entre aspas." },
            "admin": { "type": "boolean", "default": false, "description": "Como administrador (o Windows pede a confirmação do UAC)." }
        }), acts(true)),
        tool("restart_explorer", "Reiniciar o Explorador", "Reinicia o Explorador do Windows (barra de tarefas e janelas de pasta).", &[], json!({}), acts(true)),
        tool("control_service", "Controlar serviço", "Inicia, para ou reinicia um serviço do Windows, ou muda o tipo de início. Serviços essenciais são recusados.", &["name", "action"], json!({
            "name": { "type": "string", "description": "Nome interno (veja list_services)." },
            "action": { "type": "string", "enum": machine::SERVICE_ACTIONS, "description": "start, stop, restart, ou o novo tipo de início." }
        }), acts(true)),
        tool("close_connection", "Fechar conexão", "Fecha uma conexão TCP IPv4 (o programa pode reconectar).", &["local", "remote"], json!({
            "local": { "type": "string", "description": "Endereço local como em list_connections, ex.: 192.168.0.10:51234." },
            "remote": { "type": "string", "description": "Endereço remoto, ex.: 203.0.113.5:443." }
        }), acts(true)),
        tool("set_startup_item", "Item de inicialização", "Liga ou desliga algo que inicia com o Windows, sem remover o item.", &["name", "enabled"], json!({
            "name": { "type": "string", "description": "Nome exato (veja list_startup)." },
            "source": { "type": "string", "description": "Origem, se houver mais de um item com este nome." },
            "enabled": { "type": "boolean" }
        }), acts(false)),
        tool("rescan_index", "Reindexar", "Refaz o índice de arquivos do zero. Só se index_status ou uma busca mostrar algo errado: o índice já se atualiza sozinho.", &[], json!({}), acts(false)),
        tool("set_index_settings", "Configurar o índice", "Muda o que é indexado e o que as buscas ignoram. Só os campos enviados mudam; cada lista substitui a atual (veja app_settings).", &[], json!({
            "excluded_drives": { "type": "array", "items": { "type": "string" }, "description": "Unidades fora do índice, ex.: [\"D:\"]." },
            "include_removable": { "type": "boolean", "description": "Indexar pendrives e HDs externos." },
            "folders": { "type": "array", "items": { "type": "string" }, "description": "Pastas extras, ex.: compartilhamentos de rede." },
            "exclude_paths": { "type": "array", "items": { "type": "string" }, "description": "Pastas ignoradas nas buscas; aceita curingas." },
            "exclude_hidden": { "type": "boolean" },
            "exclude_system": { "type": "boolean" }
        }), acts(false)),
        tool("set_app_feature", "Recursos do BuscaUltra", "Liga ou desliga recursos que mudam o Windows. sensor_driver só pode ser ligado: instala o driver PawnIO, que roda no kernel.", &["feature", "enabled"], json!({
            "feature": { "type": "string", "enum": machine::FEATURES },
            "enabled": { "type": "boolean" }
        }), acts(true)),
    ]
}

/// Classe da ferramenta, pelas mesmas annotations que o agente vê.
fn class_of(name: &str) -> Class {
    let defs = definitions();
    let hint = |key: &str| defs.iter().find(|d| d["name"] == name).and_then(|d| d["annotations"][key].as_bool());
    Class::from_hints(hint("readOnlyHint").unwrap_or(false), hint("destructiveHint").unwrap_or(true))
}

pub fn call(name: &str, args: &Value, agente: &str) -> Option<Resultado> {
    let (_, montar) = ACOES.iter().find(|(n, _)| *n == name)?;
    Some(montar(args).and_then(|acao| access::guarded(agente, name, class_of(name), &acao.resumo, &acao.alvo, acao.executar)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_declared_action_has_its_builder() {
        assert_eq!(ACOES.iter().map(|(n, _)| *n).collect::<Vec<_>>(), NOMES);
    }

    #[test]
    fn class_follows_the_annotations_and_unknown_is_the_strictest() {
        assert_eq!(class_of("delete_files"), Class::DestructiveAction);
        assert_eq!(class_of("move_files"), Class::ReversibleAction);
        assert_eq!(class_of("nao_existe"), Class::DestructiveAction);
        assert!(NOMES.iter().all(|n| class_of(n) != Class::Query), "ação nunca passa por consulta");
    }

    #[test]
    fn missing_arguments_are_refused_before_asking_the_owner() {
        for (name, montar) in ACOES.iter().filter(|(n, _)| !["restart_explorer", "rescan_index"].contains(n)) {
            assert!(montar(&json!({})).is_err(), "{name}");
        }
    }
}
