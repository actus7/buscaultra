//! Driver PawnIO: detecção do estado e instalação por ação explícita do dono.
//! Detecção não altera nada no sistema.

mod install;
mod modules;
mod pawnio;
mod probe;

use buscaultra_core::privileged::{ActionError, DriverStatus};

pub use modules::Module;
pub use pawnio::Device;

/// Estado atual do driver. Não instala nem altera nada.
// ponytail: a versão só sai do registro/arquivo do driver; add quando a tela mostrar versão.
pub fn status() -> DriverStatus {
    DriverStatus {
        state: probe::state(),
        version: None,
    }
}

/// Baixa e instala o PawnIO oficial (URL e SHA-256 fixos). Só por ação do dono.
pub fn install() -> Result<(), ActionError> {
    install::install()
}
