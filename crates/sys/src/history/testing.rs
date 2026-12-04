//! Apoio aos testes do histórico: pasta temporária própria e amostras de exemplo.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use super::frame::{Frame, TopProcess};
use super::sample::Sample;

/// Pasta temporária única, apagada ao sair do escopo.
pub struct TempDir(PathBuf);

impl TempDir {
    pub fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let name = format!(
            "buscaultra-hist-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        );
        let path = std::env::temp_dir().join(name);
        // A pasta pode não existir ainda; a criação abaixo é que precisa dar certo.
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).expect("pasta temporária");
        Self(path)
    }

    pub fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// Quadro de teste: memória 40 %, disco e rede fixos, sem GPU nem processos.
pub fn frame(unix_secs: i64, cpu: f32) -> Frame {
    Frame {
        unix_secs,
        cpu_percent: cpu,
        memory_percent: 40.0,
        disk_bytes_per_sec: 1_000,
        net_bytes_per_sec: 2_000,
        gpu_percent: None,
        top: Vec::new(),
    }
}

/// Amostra de teste com a CPU dada.
pub fn sample_at(unix_secs: i64, cpu: f32) -> Sample {
    Sample::from_frame(&frame(unix_secs, cpu))
}

pub fn process(key: u64, name: &str, cpu: f32) -> TopProcess {
    TopProcess {
        key,
        pid: 1,
        name: name.to_string(),
        cpu_percent: cpu,
        memory_bytes: 1 << 20,
        disk_bytes_per_sec: 0,
    }
}
