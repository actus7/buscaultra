//! Leituras de sensores de CPU e ventoinhas feitas pelo serviço, via PawnIO.
//! Sem driver, todos os campos ficam sem valor (sem erro). A única escrita é a de seletores
//! do Super I/O e do monitor de ventoinhas, para ler o chip (ver `board.rs`); nada toca PWM.

mod board;
mod cpu;
mod fans;
mod guard;
mod monitor;

use std::sync::{Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::Instant;

use buscaultra_core::privileged::SensorSnapshot;

use crate::driver;
use monitor::Monitor;

fn monitor() -> MutexGuard<'static, Monitor> {
    static MONITOR: OnceLock<Mutex<Monitor>> = OnceLock::new();
    MONITOR
        .get_or_init(|| Mutex::new(Monitor::default()))
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
}

/// Fotografia dos sensores para o cliente. Chamada barata: o cache limita as leituras reais.
pub fn sensor_snapshot() -> SensorSnapshot {
    let state = driver::status().state;
    monitor().snapshot(Instant::now(), state)
}
