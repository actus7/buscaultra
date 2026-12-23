//! Processos: roster, CPU, memória, identidade, fatos sob demanda e sessões.
//! Tipos públicos em `model`; cada time edita os próprios submódulos.

pub mod collect;
pub mod facts;
pub mod gpu;
pub mod io;
pub mod meta;
pub mod identity;
pub mod model;

mod cpu;
pub mod net;
pub mod net_meter;
mod list;
pub(crate) mod priority;
mod users;
mod version;
mod visible;

pub use model::*;
