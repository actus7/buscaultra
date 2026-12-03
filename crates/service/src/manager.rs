//! Gerência dos volumes: descobre unidades/pastas, indexa cada uma numa thread
//! própria e mantém o índice atualizado (USN Journal ou eventos de diretório).

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{mpsc, Arc, Mutex, RwLock};
use std::time::{Duration, Instant};

use buscaultra_core::config::ServiceConfig;
use buscaultra_core::index::{self, Index, Method, Volume};
use buscaultra_core::protocol::{StatusResponse, VolumeState, VolumeStatus};
use buscaultra_core::walker::Walker;
use buscaultra_core::{mft, usn};
use notify::{RecursiveMode, Watcher};
use windows_sys::Win32::Storage::FileSystem::{GetDriveTypeW, GetLogicalDrives, GetVolumeInformationW};

use crate::log;

const DRIVE_REMOVABLE: u32 = 2;
const DRIVE_FIXED: u32 = 3;
const POLL: Duration = Duration::from_millis(400);

#[derive(Clone, PartialEq, Eq, Debug)]
enum Kind {
    Ntfs(char),
    Walk,
}

#[derive(Clone, Debug)]
struct Target {
    root: String,
    kind: Kind,
    label: String,
    fs: String,
}

struct Worker {
    stop: Arc<AtomicBool>,
    kind: Kind,
}

pub struct Manager {
    pub index: Arc<Index>,
    config: RwLock<ServiceConfig>,
    status: Mutex<BTreeMap<String, VolumeStatus>>,
    workers: Mutex<HashMap<String, Worker>>,
    rescan: AtomicU64,
    pub elevated: bool,
}

impl Manager {
    pub fn new() -> Arc<Manager> {
        let config = ServiceConfig::load();
        let index = Arc::new(Index::new());
        index.set_filters(&config.exclude_paths, config.exclude_hidden, config.exclude_system);
        let elevated = system_drive().and_then(|c| usn::open_volume(c).ok()).is_some();
        Arc::new(Manager {
            index,
            config: RwLock::new(config),
            status: Mutex::new(BTreeMap::new()),
            workers: Mutex::new(HashMap::new()),
            rescan: AtomicU64::new(0),
            elevated,
        })
    }

    /// Laço principal: reavalia as unidades a cada poucos segundos (pendrives entrando/saindo).
    pub fn run(self: &Arc<Self>) {
        let index = self.index.clone();
        std::thread::spawn(move || name_order_loop(&index));
        loop {
            self.refresh();
            std::thread::sleep(Duration::from_secs(4));
        }
    }

    pub fn config(&self) -> ServiceConfig {
        index::read(&self.config).clone()
    }

    pub fn set_config(self: &Arc<Self>, cfg: ServiceConfig) -> std::io::Result<()> {
        let cfg = cfg.sanitized();
        cfg.save()?;
        self.index.set_filters(&cfg.exclude_paths, cfg.exclude_hidden, cfg.exclude_system);
        *index::write(&self.config) = cfg;
        self.refresh();
        Ok(())
    }

    pub fn request_rescan(&self) {
        self.rescan.fetch_add(1, Ordering::Relaxed);
    }

    pub fn status(&self) -> StatusResponse {
        StatusResponse {
            version: env!("CARGO_PKG_VERSION").to_string(),
            total: self.index.total(),
            generation: self.index.generation(),
            volumes: self.status.lock().unwrap_or_else(|p| p.into_inner()).values().cloned().collect(),
            elevated: self.elevated,
        }
    }

    fn set_status(&self, t: &Target, method: Method, state: VolumeState, entries: usize, scan_ms: u64, error: Option<String>) {
        let st = VolumeStatus {
            root: t.root.clone(),
            label: t.label.clone(),
            filesystem: t.fs.clone(),
            method,
            state,
            entries,
            scan_ms,
            error,
        };
        self.status.lock().unwrap_or_else(|p| p.into_inner()).insert(t.root.clone(), st);
    }

    fn targets(&self) -> Vec<Target> {
        let cfg = self.config();
        let mut out = Vec::new();
        // SAFETY: chamada sem parâmetros.
        let mask = unsafe { GetLogicalDrives() };
        for i in 0..26u32 {
            if mask & (1 << i) == 0 {
                continue;
            }
            let letter = (b'A' + i as u8) as char;
            let root = format!("{letter}:");
            if cfg.excluded_drives.iter().any(|d| d.eq_ignore_ascii_case(&root)) {
                continue;
            }
            let wroot: Vec<u16> = format!("{root}\\").encode_utf16().chain([0]).collect();
            // SAFETY: string terminada em zero.
            let ty = unsafe { GetDriveTypeW(wroot.as_ptr()) };
            if !(ty == DRIVE_FIXED || (ty == DRIVE_REMOVABLE && cfg.include_removable)) {
                continue;
            }
            let Some((label, fs)) = volume_info(&wroot) else { continue };
            let kind = if fs.eq_ignore_ascii_case("NTFS") && self.elevated { Kind::Ntfs(letter) } else { Kind::Walk };
            out.push(Target { root, kind, label, fs });
        }
        for f in &cfg.folders {
            let root = f.trim_end_matches('\\').to_string();
            if std::path::Path::new(&format!("{root}\\")).is_dir() {
                out.push(Target { root, kind: Kind::Walk, label: "Pasta".into(), fs: String::new() });
            }
        }
        out
    }

    /// Sincroniza workers com os alvos desejados.
    pub fn refresh(self: &Arc<Self>) {
        let targets = self.targets();
        let wanted: HashSet<&str> = targets.iter().map(|t| t.root.as_str()).collect();
        let mut workers = self.workers.lock().unwrap_or_else(|p| p.into_inner());
        workers.retain(|root, w| {
            let keep = wanted.contains(root.as_str());
            if !keep {
                log(&format!("removendo {root}"));
                w.stop.store(true, Ordering::Relaxed);
                self.status.lock().unwrap_or_else(|p| p.into_inner()).remove(root);
            }
            keep
        });
        for t in targets {
            if workers.get(&t.root).is_some_and(|w| w.kind == t.kind) {
                continue;
            }
            if let Some(old) = workers.remove(&t.root) {
                old.stop.store(true, Ordering::Relaxed);
            }
            let stop = Arc::new(AtomicBool::new(false));
            workers.insert(t.root.clone(), Worker { stop: stop.clone(), kind: t.kind.clone() });
            let me = self.clone();
            std::thread::Builder::new()
                .name(format!("vol {}", t.root))
                .spawn(move || me.worker(t, stop))
                .ok();
        }
    }

    fn worker(self: Arc<Self>, t: Target, stop: Arc<AtomicBool>) {
        let mut vol_id: Option<u32> = None;
        while !stop.load(Ordering::Relaxed) {
            let rescan_at = self.rescan.load(Ordering::Relaxed);
            let result = match t.kind {
                Kind::Ntfs(letter) => self.run_ntfs(&t, letter, &stop, rescan_at, &mut vol_id),
                Kind::Walk => self.run_walk(&t, &stop, rescan_at, &mut vol_id),
            };
            if let Err(e) = result {
                log(&format!("{}: {e}", t.root));
                let method = if matches!(t.kind, Kind::Ntfs(_)) { Method::Mft } else { Method::Walk };
                self.set_status(&t, method, VolumeState::Error, 0, 0, Some(e.to_string()));
                sleep_unless(&stop, Duration::from_secs(15));
            }
        }
        if let Some(id) = vol_id {
            self.index.remove_volume(id);
        }
    }

    fn install(&self, vol: Volume, vol_id: &mut Option<u32>) -> Arc<RwLock<Volume>> {
        let vol = match vol_id {
            Some(id) => vol.with_id(*id),
            None => vol,
        };
        *vol_id = Some(vol.id);
        let arc = Arc::new(RwLock::new(vol));
        self.index.put_volume(arc.clone());
        arc
    }

    fn run_ntfs(&self, t: &Target, letter: char, stop: &AtomicBool, rescan_at: u64, vol_id: &mut Option<u32>) -> std::io::Result<()> {
        self.set_status(t, Method::Mft, VolumeState::Scanning, 0, 0, None);
        let t0 = Instant::now();
        let h = usn::open_volume(letter)?;
        let (journal, mut next) = usn::query_journal(&h)?;
        let reader = usn::open_volume(letter)?;
        let vol = mft::scan(reader, &t.root)?;
        let ms = t0.elapsed().as_millis() as u64;
        log(&format!("{}: {} itens via MFT em {ms} ms", t.root, vol.len()));
        let arc = self.install(vol, vol_id);
        let mut buf = vec![0u8; 1 << 20];
        let mut last_count = 0;
        while !stop.load(Ordering::Relaxed) && self.rescan.load(Ordering::Relaxed) == rescan_at {
            let mut any = false;
            loop {
                let (n, changes) = match usn::read_changes(&h, journal, next, &mut buf) {
                    Ok(r) => r,
                    Err(e) if usn::needs_rescan(&e) => {
                        log(&format!("{}: journal reiniciado, reindexando", t.root));
                        return Ok(());
                    }
                    Err(e) => return Err(e),
                };
                if changes.is_empty() && n == next {
                    break;
                }
                next = n;
                if !changes.is_empty() && usn::apply(&mut index::write(&arc), &changes) {
                    any = true;
                }
            }
            if any {
                self.index.bump();
            }
            let count = index::read(&arc).len();
            if count != last_count || any {
                last_count = count;
                self.set_status(t, Method::Mft, VolumeState::Ready, count, ms, None);
            }
            std::thread::sleep(POLL);
        }
        Ok(())
    }

    fn run_walk(&self, t: &Target, stop: &AtomicBool, rescan_at: u64, vol_id: &mut Option<u32>) -> std::io::Result<()> {
        self.set_status(t, Method::Walk, VolumeState::Scanning, 0, 0, None);
        // Observa antes de varrer para não perder mudanças feitas durante a varredura.
        let (tx, rx) = mpsc::channel::<notify::Result<notify::Event>>();
        let mut watcher = notify::recommended_watcher(tx).map_err(std::io::Error::other)?;
        let root_path = PathBuf::from(format!("{}\\", t.root));
        let watching = watcher.watch(&root_path, RecursiveMode::Recursive).is_ok();
        let t0 = Instant::now();
        let (mut walker, vol) = Walker::scan(&t.root);
        let ms = t0.elapsed().as_millis() as u64;
        log(&format!("{}: {} itens via varredura em {ms} ms (monitorando: {watching})", t.root, vol.len()));
        let arc = self.install(vol, vol_id);
        self.set_status(t, Method::Walk, VolumeState::Ready, index::read(&arc).len(), ms, None);
        let started = Instant::now();
        while !stop.load(Ordering::Relaxed) && self.rescan.load(Ordering::Relaxed) == rescan_at {
            // Sem monitoramento (ex.: rede), revarre a cada 10 minutos.
            if !watching && started.elapsed() > Duration::from_secs(600) {
                return Ok(());
            }
            let mut paths: HashSet<PathBuf> = HashSet::new();
            let deadline = Instant::now() + POLL;
            while let Ok(ev) = rx.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
                match ev {
                    Ok(ev) if ev.need_rescan() => return Ok(()),
                    Ok(ev) => paths.extend(ev.paths),
                    Err(_) => return Ok(()),
                }
                if paths.len() > 50_000 {
                    break;
                }
            }
            if paths.is_empty() {
                continue;
            }
            {
                let mut vol = index::write(&arc);
                for p in &paths {
                    walker.sync_path(&mut vol, p);
                }
            }
            self.index.bump();
            self.set_status(t, Method::Walk, VolumeState::Ready, index::read(&arc).len(), ms, None);
        }
        Ok(())
    }
}

/// Mantém a ordem global por nome atualizada: recalcula quando muitos itens
/// mudaram (ou alguns, depois de um tempo). Itens novos funcionam mesmo antes disso.
fn name_order_loop(index: &Index) {
    let mut last = Instant::now();
    loop {
        std::thread::sleep(Duration::from_secs(3));
        let pending = index.unranked();
        if pending > 50_000 || (pending > 0 && last.elapsed() > Duration::from_secs(180)) {
            let t0 = Instant::now();
            index.rebuild_name_order();
            log(&format!("ordem por nome recalculada ({pending} pendentes) em {} ms", t0.elapsed().as_millis()));
            last = Instant::now();
        }
    }
}

fn sleep_unless(stop: &AtomicBool, d: Duration) {
    let end = Instant::now() + d;
    while Instant::now() < end && !stop.load(Ordering::Relaxed) {
        std::thread::sleep(Duration::from_millis(200));
    }
}

fn system_drive() -> Option<char> {
    std::env::var("SystemDrive").ok()?.chars().next()
}

fn volume_info(wroot: &[u16]) -> Option<(String, String)> {
    let mut label = [0u16; 261];
    let mut fs = [0u16; 261];
    // SAFETY: buffers com o tamanho informado; wroot termina em zero.
    let ok = unsafe {
        GetVolumeInformationW(
            wroot.as_ptr(),
            label.as_mut_ptr(),
            label.len() as u32,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            fs.as_mut_ptr(),
            fs.len() as u32,
        )
    };
    if ok == 0 {
        return None;
    }
    let s = |b: &[u16]| String::from_utf16_lossy(&b[..b.iter().position(|&c| c == 0).unwrap_or(b.len())]);
    Some((s(&label), s(&fs)))
}
