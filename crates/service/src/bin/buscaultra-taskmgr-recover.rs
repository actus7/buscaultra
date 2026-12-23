//! Conclui uma troca do Gerenciador de Tarefas interrompida (queda no meio de
//! ativar ou restaurar). Usa os mesmos módulos do serviço, incluídos por caminho.

// ponytail: módulos compartilhados com o serviço; este bin usa só a recuperação.
#![allow(dead_code)]

#[path = "../taskmgr/ifeo.rs"]
mod ifeo;
#[path = "../taskmgr/journal.rs"]
mod journal;
#[path = "../taskmgr/state.rs"]
mod state;

fn main() {
    let mut store = journal::Machine {
        ifeo: ifeo::Ifeo::taskmgr(),
        dir: buscaultra_core::config::ServiceConfig::dir(),
    };
    if let Err(error) = journal::recover(&mut store) {
        eprintln!("Não foi possível concluir a restauração do Gerenciador de Tarefas: {error:?}");
        std::process::exit(1);
    }
}
