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

#[derive(Clone, Debug, PartialEq, Eq)]
struct Target {
    root: String,
    kind: Kind,
    label: String,
    fs: String,
    serial: Option<u32>,
}

struct Worker {
    stop: Arc<AtomicBool>,
    volume: Arc<Mutex<Option<u32>>>,
    target: Target,
    thread: std::thread::JoinHandle<()>,
}

impl Worker {
    fn stop(&self, index: &Index) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(id) = self.volume.lock().unwrap_or_else(|p| p.into_inner()).take() {
            index.remove_volume(id);
        }
    }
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
        let elevated = system_drive().and_then(|c| usn::open_volume(c).ok()).is_some();
        Self::with_config(ServiceConfig::load(), elevated)
    }

    pub(crate) fn with_config(config: ServiceConfig, elevated: bool) -> Arc<Manager> {
        let index = Arc::new(Index::new());
        index.set_filters(&config.exclude_paths, config.exclude_hidden, config.exclude_system);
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
            crate::space::evict_idle();
            std::thread::sleep(Duration::from_secs(4));
        }
    }

    pub fn config(&self) -> ServiceConfig {
        index::read(&self.config).clone()
    }

    pub fn set_config(self: &Arc<Self>, cfg: ServiceConfig) -> std::io::Result<()> {
        let cfg = cfg.sanitized();
        let mut current = index::write(&self.config);
        cfg.save()?;
        self.index.set_filters(&cfg.exclude_paths, cfg.exclude_hidden, cfg.exclude_system);
        *current = cfg;
        Ok(())
    }

    pub fn request_rescan(&self) {
        self.rescan.fetch_add(1, Ordering::Relaxed);
    }

    pub fn status(&self, can_manage_index: bool) -> StatusResponse {
        StatusResponse {
            version: env!("CARGO_PKG_VERSION").to_string(),
            total: self.index.total(),
            generation: self.index.generation(),
            volumes: self.status.lock().unwrap_or_else(|p| p.into_inner()).values().cloned().collect(),
            elevated: self.elevated,
            can_manage_index,
            content: crate::content::get().map(|c| c.status()),
        }
    }

    fn set_status(&self, t: &Target, stop: &AtomicBool, method: Method, state: VolumeState, (entries, scan_ms): (usize, u64), error: Option<String>) {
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
        let mut status = self.status.lock().unwrap_or_else(|p| p.into_inner());
        if !stop.load(Ordering::Relaxed) {
            status.insert(t.root.clone(), st);
        }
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
            let Some((label, fs, serial)) = volume_info(&wroot) else { continue };
            let kind = if fs.eq_ignore_ascii_case("NTFS") && self.elevated { Kind::Ntfs(letter) } else { Kind::Walk };
            out.push(Target { root, kind, label, fs, serial: Some(serial) });
        }
        for f in &cfg.folders {
            let root = f.trim_end_matches('\\').to_string();
            if !out.iter().any(|target| target.root.eq_ignore_ascii_case(&root))
                && std::path::Path::new(&format!("{root}\\")).is_dir()
            {
                out.push(Target { root, kind: Kind::Walk, label: "Pasta".into(), fs: String::new(), serial: None });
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
                w.stop(&self.index);
                self.status.lock().unwrap_or_else(|p| p.into_inner()).remove(root);
            }
            keep
        });
        for t in targets {
            if workers.get(&t.root).is_some_and(|w| w.target == t && !w.thread.is_finished()) {
                continue;
            }
            if let Some(old) = workers.remove(&t.root) {
                old.stop(&self.index);
                self.status.lock().unwrap_or_else(|p| p.into_inner()).remove(&t.root);
            }
            let stop = Arc::new(AtomicBool::new(false));
            let me = self.clone();
            let target = t.clone();
            let worker_stop = stop.clone();
            let volume = Arc::new(Mutex::new(None));
            let worker_volume = volume.clone();
            match std::thread::Builder::new()
                .name(format!("vol {}", t.root))
                .spawn(move || me.worker(t, worker_stop, worker_volume))
            {
                Ok(thread) => { workers.insert(target.root.clone(), Worker { stop, volume, target, thread }); }
                Err(e) => log(&format!("Não foi possível iniciar o indexador de {}: {e}", target.root)),
            }
        }
    }

    fn worker(self: Arc<Self>, t: Target, stop: Arc<AtomicBool>, volume: Arc<Mutex<Option<u32>>>) {
        while !stop.load(Ordering::Relaxed) {
            let rescan_at = self.rescan.load(Ordering::Relaxed);
            let result = match t.kind {
                Kind::Ntfs(letter) => self.run_ntfs(&t, letter, &stop, rescan_at, &volume).or_else(|e| {
                    log(&format!("{}: MFT/USN indisponível ({e}), usando varredura", t.root));
                    if stop.load(Ordering::Relaxed) { return Ok(()); }
                    self.run_walk(&t, &stop, rescan_at, &volume)
                }),
                Kind::Walk => self.run_walk(&t, &stop, rescan_at, &volume),
            };
            if let Err(e) = result {
                log(&format!("{}: {e}", t.root));
                let method = if matches!(t.kind, Kind::Ntfs(_)) { Method::Mft } else { Method::Walk };
                self.set_status(&t, &stop, method, VolumeState::Error, (0, 0), Some(e.to_string()));
                sleep_unless(&stop, Duration::from_secs(15));
            }
        }
        if let Some(id) = volume.lock().unwrap_or_else(|p| p.into_inner()).take() {
            self.index.remove_volume(id);
        };
    }

    fn install(&self, vol: Volume, stop: &AtomicBool, active: &Mutex<Option<u32>>) -> Option<Arc<RwLock<Volume>>> {
        let mut active = active.lock().unwrap_or_else(|p| p.into_inner());
        if stop.load(Ordering::Relaxed) { return None; }
        let old = active.replace(vol.id);
        let arc = Arc::new(RwLock::new(vol));
        self.index.replace_volume(arc.clone(), old);
        Some(arc)
    }

    fn run_ntfs(&self, t: &Target, letter: char, stop: &AtomicBool, rescan_at: u64, active: &Mutex<Option<u32>>) -> std::io::Result<()> {
        self.set_status(t, stop, Method::Mft, VolumeState::Scanning, (0, 0), None);
        let t0 = Instant::now();
        let h = usn::open_volume(letter)?;
        let (journal, mut next) = usn::query_journal(&h)?;
        let reader = usn::open_volume(letter)?;
        let vol = mft::scan(reader, &t.root)?;
        if stop.load(Ordering::Relaxed) { return Ok(()); }
        let ms = t0.elapsed().as_millis() as u64;
        log(&format!("{}: {} itens via MFT em {ms} ms", t.root, vol.len()));
        let Some(arc) = self.install(vol, stop, active) else { return Ok(()) };
        if let Some(c) = crate::content::get() {
            c.attach(&arc);
        }
        let mut buf = vec![0u8; 1 << 20];
        let mut last_count = None;
        while !stop.load(Ordering::Relaxed) && self.rescan.load(Ordering::Relaxed) == rescan_at {
            let mut any = false;
            for _ in 0..16 {
                if stop.load(Ordering::Relaxed) || self.rescan.load(Ordering::Relaxed) != rescan_at { break; }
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
                if !changes.is_empty() {
                    let turn = self.index.exclusive();
                    let mut vol = index::write(&arc);
                    let content = crate::content::get();
                    const RENAME_NEW_NAME: u32 = 0x2000;
                    let moved: HashSet<u32> = changes.iter()
                        .filter(|c| c.attrs & index::ATTR_DIRECTORY != 0 && c.reason & RENAME_NEW_NAME != 0)
                        .map(|c| c.recno).collect();
                    // Antes de aplicar: a exclusão das pastas movidas depende dos pais antigos.
                    let was_excluded = content.map(|_| crate::content::excluded_dirs(&vol, &moved)).unwrap_or_default();
                    if let Some(c) = content {
                        c.changed(letter.to_ascii_uppercase(), changes.iter().map(|c| c.recno));
                    }
                    let (changed, stale) = usn::apply(&mut vol, &changes);
                    if changed {
                        self.index.bump();
                        any = true;
                    }
                    if let Some(c) = content {
                        c.dirs_moved(letter.to_ascii_uppercase(), &vol, &moved, &was_excluded);
                    }
                    // O disco é lido sem travas: as buscas seguem enquanto isso.
                    drop(vol);
                    drop(turn);
                    let measured = usn::measure(stale);
                    let _turn = self.index.exclusive();
                    if usn::apply_measured(&mut index::write(&arc), &measured) {
                        self.index.bump();
                        any = true;
                    }
                }
            }
            let count = index::read(&arc).len();
            if Some(count) != last_count || any {
                last_count = Some(count);
                self.set_status(t, stop, Method::Mft, VolumeState::Ready, (count, ms), None);
            }
            std::thread::sleep(POLL);
        }
        Ok(())
    }

    fn run_walk(&self, t: &Target, stop: &AtomicBool, rescan_at: u64, active: &Mutex<Option<u32>>) -> std::io::Result<()> {
        self.set_status(t, stop, Method::Walk, VolumeState::Scanning, (0, 0), None);
        // Observa antes de varrer para não perder mudanças feitas durante a varredura.
        let (tx, rx) = mpsc::sync_channel(4096);
        let overflow = Arc::new(AtomicBool::new(false));
        let sender_overflow = overflow.clone();
        let mut watcher = notify::recommended_watcher(move |event: notify::Result<notify::Event>| {
            if let Err(mpsc::TrySendError::Full(_)) = tx.try_send(event) {
                sender_overflow.store(true, Ordering::Relaxed);
            }
        }).map_err(std::io::Error::other)?;
        let root_path = PathBuf::from(format!("{}\\", t.root));
        let watching = watcher.watch(&root_path, RecursiveMode::Recursive).is_ok();
        let t0 = Instant::now();
        let Some((mut walker, vol)) = Walker::scan_until(&t.root, stop)? else { return Ok(()); };
        let ms = t0.elapsed().as_millis() as u64;
        log(&format!("{}: {} itens via varredura em {ms} ms (monitorando: {watching})", t.root, vol.len()));
        let Some(arc) = self.install(vol, stop, active) else { return Ok(()) };
        self.set_status(t, stop, Method::Walk, VolumeState::Ready, (index::read(&arc).len(), ms), None);
        let started = Instant::now();
        while !stop.load(Ordering::Relaxed) && self.rescan.load(Ordering::Relaxed) == rescan_at {
            if overflow.load(Ordering::Relaxed) {
                return Ok(());
            }
            // Sem monitoramento (ex.: rede), revarre a cada 10 minutos.
            if !watching && started.elapsed() > Duration::from_secs(600) {
                return Ok(());
            }
            let mut paths: HashSet<PathBuf> = HashSet::new();
            let deadline = Instant::now() + POLL;
            while let Some(wait) = deadline.checked_duration_since(Instant::now()) {
                let ev = match rx.recv_timeout(wait) {
                    Ok(ev) => ev,
                    Err(mpsc::RecvTimeoutError::Timeout) => break,
                    Err(mpsc::RecvTimeoutError::Disconnected) => {
                        return Err(std::io::Error::other("monitor de diretórios desconectado"));
                    }
                };
                match ev {
                    Ok(ev) if ev.need_rescan() => return Ok(()),
                    Ok(ev) => paths.extend(ev.paths),
                    Err(e) => return Err(std::io::Error::other(e)),
                }
                if paths.len() > 50_000 {
                    break;
                }
            }
            if paths.is_empty() {
                continue;
            }
            {
                // shortcut: a varredura ainda lê o disco com a trava; separar como no USN se
                // pastas de rede grandes travarem a busca.
                let _turn = self.index.exclusive();
                let mut vol = index::write(&arc);
                let mut paths: Vec<_> = paths.into_iter().collect();
                paths.sort_unstable_by_key(|path| path.components().count());
                let mut changed = false;
                for p in paths {
                    changed |= walker.sync_path(&mut vol, &p);
                }
                if changed { self.index.bump(); }
            }
            self.set_status(t, stop, Method::Walk, VolumeState::Ready, (index::read(&arc).len(), ms), None);
        }
        Ok(())
    }
}

const MIN_PENDING_NAMES: usize = 50_000;

/// Mantém a ordem global por nome atualizada: recalcula quando muitos itens
/// mudaram (ou alguns, depois de um tempo). Itens novos funcionam mesmo antes disso.
fn name_order_loop(index: &Index) {
    let mut last = Instant::now();
    loop {
        std::thread::sleep(Duration::from_secs(3));
        let pending = index.unranked();
        // Cada recálculo custa ~13 CPU-s em 7 milhões de itens: só vale depois de uma fração grande mudar.
        let threshold = (index.total() / 10).max(MIN_PENDING_NAMES);
        if pending > threshold || (pending > 0 && last.elapsed() > Duration::from_secs(180)) {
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

fn volume_info(wroot: &[u16]) -> Option<(String, String, u32)> {
    let mut label = [0u16; 261];
    let mut fs = [0u16; 261];
    let mut serial = 0;
    // SAFETY: buffers com o tamanho informado; wroot termina em zero.
    let ok = unsafe {
        GetVolumeInformationW(
            wroot.as_ptr(),
            label.as_mut_ptr(),
            label.len() as u32,
            &mut serial,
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
    Some((s(&label), s(&fs), serial))
}
