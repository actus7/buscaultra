🇧🇷 [Leia em português](pt-BR/ARQUITETURA.md)

# Architecture

## Overview

Main executables:

1. **`buscaultra-service.exe`**: Windows service (LocalSystem). Keeps the index in memory, answers searches and runs the privileged task manager operations.
2. **`BuscaUltra.exe`**: unprivileged egui/eframe app, 100% Rust (no WebView). Interface, tray icon, global hotkey and file actions.
3. **`bu.exe`**: command-line client. `bu mcp` runs an MCP server for AI agents, with file search and code navigation.

Clients and the service talk over the named pipe `\\.\pipe\buscaultra` (JSON with a u32 length prefix; see `crates/core/src/protocol.rs`).

## Name index (`core::index`)

- One `Volume` per drive or folder. Each is a flat table of `Entry` values (48 bytes: parent, name offsets, attributes, size, dates).
- On NTFS volumes, the table index is the MFT record number, so USN Journal events (which carry the FRN) are applied in O(1), without a hash table.
- Names live in a single `String` arena. The lowercase version is stored separately only when it differs from the original. The arena is compacted when garbage is at least 1 MiB and at least half of the arena.
- `DirCache`: lowercase paths of all folders, computed lazily and invalidated when any folder changes. Used for path searches, `parent:`, `depth:`, sorting by folder and exclusions.
- Exclusions (folders, hidden, system) are applied at search time, so changing the setting does not require a reindex.

## Reading the MFT (`core::mft`)

1. Reads the boot sector (`\\.\C:`): cluster size, record size and the LCN of `$MFT`.
2. Reads record 0 (`$MFT`) and decodes the data runs of its `$DATA` attribute. That is where all records are.
3. Reads the runs in 8 MB blocks. Each block is processed in parallel (rayon): fixups (update sequence array), `$STANDARD_INFORMATION` (dates and attributes), `$FILE_NAME` (name and parent, preferring the long name over the 8.3 name) and `$DATA` (size).
4. Extension records (attributes that did not fit in the base record) are merged into the base record.
5. Removes NTFS metadata (records below 24) and anything that does not reach the root (`$Extend\...`).

The parser works on any `Read + Seek`, so it is tested against a real NTFS image built under WSL (`scripts/mk-ntfs-image.sh`).

## Live updates (`core::usn`, `service::manager`)

- Before reading the MFT, the service records the next USN. It then reads the journal from that point, so nothing that changes during the read is lost.
- Every 400 ms it reads the journal (`FSCTL_READ_USN_JOURNAL`), applies creates, renames and deletes, and refreshes size and dates with `stat` for the changed items. The `stat` runs without the volume lock. Writes and long reads (name order, Space totals) take turns in `Index::exclusive`, so a writer queued on the `RwLock` does not hold up searches.
- Any journal failure after that reads the MFT again. If the volume cannot be opened, the service tries twice more (after 1 s and 2 s) and then uses the folder scan, trying to return to the MFT every 10 minutes.
- **Ejecting** (`service/src/removal.rs`): a hidden window registers every drive except the system one. On a removal or volume lock notice, the service stops the drive's thread and closes its handles; if the removal fails, it indexes the drive again.
- If the journal was recreated or records were dropped, the volume is reindexed. If the MFT or the journal is unavailable, the service monitors the volume by scanning.
- Non-NTFS volumes (FAT/exFAT), extra folders and the non-administrator mode use a parallel scan (`core::walker`) plus file system watching through the `notify` crate (`ReadDirectoryChangesW` on Windows).
- Every 4 s the service re-evaluates the drives (USB drives plugged in or removed, configuration changes).

## Content index (`crates/content`, `service::content`)

- A trigram index of the normalized text of files (lowercase, no accents). Postings are Roaring bitmaps, stored in immutable segments on disk under `%ProgramData%\BuscaUltra\content`. Segments are memory-mapped.
- It only proposes candidates (a superset). The match is confirmed by reading the file, with the permissions of the user who searched.
- Only files up to 1 MiB are indexed. Binary files, encrypted files, offline or cloud-only files (`ATTR_DONT_OPEN`) and minified text are skipped.
- Only volumes read through the MFT are covered. The service reconciles the index when a volume is mounted and keeps it updated through the USN Journal. Writes are batched and flushed periodically.

## Search (`core::query`, `core::search`)

1. `query::parse` turns the text into a tree (`And`/`Or`/`Not`/`Leaf`), applying modifiers and functions.
2. The private `compile` function in `core::search` builds the matcher: substring search with `memchr::memmem` (SIMD), regex for wildcards, `ww:` and `regex:`, numeric comparisons for size and dates.
3. Entries from all volumes are filtered in parallel (rayon).
4. `content:` runs last, only on candidates. It reads the files while impersonating the pipe client, so access checks use the user's rights.
5. `dupe:` groups results by name, then sorts in parallel (natural order for names).
6. The service keeps the last result per connection and returns an identifier for the next pages. The interface runs the search again if the connection or the index generation changes. The CLI and export report an interruption if the index changes while pages are being read.

## Code navigation (`crates/code`, `cli::tools`)

The MCP tools run inside `bu.exe`, as the user who started the agent. Queries answer right away. **Actions** (`cli/src/tools/actions*`) only run through `tools/access.rs::guarded`:

1. `bu.exe` validates the request and resolves the target (path checked by `sys::protect`, PID with creation time), then opens an `AccessOpen` in the service with that target as JSON.
2. The service (`service/src/agent_access.rs`) applies the agent's level. In "confirm", the request goes into an in-memory queue (valid for 5 minutes) and `bu.exe` calls `BuscaUltra.exe --approvals`, which shows the window (`gui/src/app/approvals.rs`). Only the interface installed next to the service can decide or change levels.
3. Once approved, `bu.exe` checks the target again, runs with the user's rights and falls back to the service when Windows denies access. The outcome goes to `access.log`.

Without the service, or with an old one, the action is denied. The code tools work like this:

1. **Project.** The folder the agent passes is resolved up to the repository root (the folder with `.git`). The `.gitignore` files are found through the name index (no folder walk) and matched with the `ignore` crate (from ripgrep), case-insensitive as on Windows. The highest ignored folders become `!"folder\"` exclusions in the query itself, so the service never returns `target\` or `node_modules\`. The opened project is reused for 30 seconds, because agents make several calls in a row.
2. **Candidates.** A name becomes `content:"name"` in a normal search: the content index (trigrams) narrows the project down to the few files that can contain it, and the service confirms by reading them with the permissions of whoever searched.
3. **Parsing.** Only those files are read (`grep::read_text`: UTF-8/UTF-16, binary and minified files skipped) and parsed with tree-sitter, in parallel. Definitions come from the `tags.scm` query shipped with each grammar (the same one GitHub code navigation uses). References are every whole-word occurrence that the syntax tree says is code, not a comment or a string. The tree also tells calls apart from other uses (`a::f()`, `obj.f()`, `new F()`) and finds the function that contains each one.
4. **Impact.** `impact` repeats the reference search from the functions that contain each use. A method is only followed in files that also mention its class, which cuts most namesakes. The link is by name, without type resolution.

Languages: Rust, TypeScript, TSX, JavaScript, Python, C#, Go and Java. Other text files (Markdown, JSON, YAML, TOML…) take part in `find_references` and `grep` as plain lines.

## Disk space (`core::space`, `service::space`, `gui::treemap`)

1. **Totals.** The index only stores each entry's parent. Sparse and compressed files count the bytes they occupy (`Volume::on_disk`, read from the MFT and refreshed through the USN), kept apart so `Entry` stays at 48 bytes. `Sizes::build` computes each entry's depth (memoized), walks the entries from the deepest to the shallowest adding each one to its parent, and builds every folder's children as a CSR array sorted by size (one parallel sort of `(parent, size)` pairs). The category of each file (video, image, archive, system…) is computed once, in parallel. Around 0.4 s for 6.8 million entries; the result is cached per volume, rebuilt at most every 2 s while the index changes, and dropped after 5 minutes without use.
2. **Request.** `Request::Space { path, budget }` answers with the tree below a folder, always expanding the largest folder still closed (priority queue) until `budget` nodes (20,000). What does not fit becomes an "N smaller items" node. Exact totals by category come with it.
3. **Treemap.** The GUI lays the tree out with the *squarified* algorithm (Bruls, Huizing and van Wijk) and shades it as a *cushion treemap* (van Wijk and van de Wetering): each level adds a parabola in x and y, and each pixel is lit by an oblique light. The image is computed on the CPU only when the data or the size changes and shown as a texture; labels, hover and selection are drawn on top.
4. **Live.** In Space mode, when the status poll brings a new `generation`, the GUI asks again (at most every 2 s), keeping the folder, the selection and the expanded tree.

## Task manager (`crates/sys`, `crates/view`)

- **`sys`** reads the system and runs the actions, with no UI. A sampler thread takes snapshots of CPU, memory, disks, network, GPUs, NPU, battery and processes. Its cadence follows the visible tab; rules keep running while the tab is hidden. Modules: `process` (model, identity, collection, I/O rates, network per process), `hardware` (CPU topology, memory, disk, GPU, NVML loaded at runtime from `System32`, battery), `connections`, `services`, `startup`, `filelock`, `history` and `actions`.
- **`view`** has pure logic with no Windows calls: formatting, the process model (groups by apps, background and Windows; tree by PPID with cycle protection; per-user views; natural-order sort; selection by `ProcessKey`, not by row index) and the connection grouping. It is tested without a real system.
- **Process identity.** Every action carries `ProcessRef { pid, birth }`. The action opens the process and checks the start time; a reused PID returns `Changed` instead of acting on the wrong process. Critical processes, the PID 0 and 4 and the app itself are refused (`Refused`).
- **Network per process** (`sys/src/process/net_meter.rs`): a meter with an injected clock. It keeps a lease of 15 s, coalesces requests (at least 250 ms apart, 2 s TTL) and turns byte counters into rates per PID. The service and the elevated app share it.
- **Rules** (`rules.json`) apply priority and efficiency mode to processes by name. The sampler applies them on each cycle.
- **History.** One file per day under the data folder, with corrupt-tail recovery. Every 5 s the record holds the CPU, memory, disk, network, GPU and the heaviest processes. Minute summaries replace the detailed samples after 7 days; the 30-day and 2 GiB limits are enforced.

## Privileged service (`crates/service`, `crates/core/src/privileged.rs`)

The same service now also runs the task manager operations (protocol version 2).

- **Authorization.** The pipe checks the caller by impersonation: an elevated administrator or the account that installed the service. The client verifies the server PID before it sends requests.
- **Calls.** Task manager switches are sent to the service through `call_action` (`gui/src/service/action.rs`), only over a connection whose server PID the SCM confirmed. Calls run off the UI thread.
- **Operations** (`service/src/ops.rs`): end process or tree, priority, efficiency mode, suspend, rules, service control and start type, close TCP connection, disk model, temperature and health, machine-wide startup items, handle search for "who is using" and sensor status, driver status and install, and the per-process network snapshot. The network snapshot uses a global ETW session that the service closes when its lease ends (`service/src/network.rs`). It is not validated against a real ETW session yet.
- **Force delete** (`service/src/force_delete.rs`). Resolves the real path first (`..`, short names and junctions), refuses protected folders before and after resolving, and holds each folder open without delete sharing so nobody can swap it for a link. Order: close the handles (or end the holders), POSIX delete, take ownership and retry, schedule for the next restart. Links are removed without touching their target. There is no undo.
- **Hardware drivers** (`service/src/driver/`). The six PawnIO modules are embedded in the service binary (`include_bytes!`). Their SHA-256 is checked against `manifest.json` before each load. `DriverInstall` runs only after the user clicks the button in System, with a warning first. It downloads the installer from a fixed HTTPS URL with `curl.exe`, checks size and SHA-256 from `installer.json`, and runs it with `-install -silent` in a new folder inside the service data folder (protected for SYSTEM and Administrators) that is removed afterwards. The installer stays open with read-only sharing from the hash check until it finishes. Nothing is installed by the installer script or by tests.
- **Sensors** (`service/src/sensors/`). CPU identity by CPUID, temperatures per core and package (Intel DTS, AMD Tctl via SMN), power (RAPL), clock, fans (13-bit format), and Nuvoton NCT67xx through LpcIO. Reads are cached (minimum 500 ms, TTL 3 s). The reader is released after 65 s without requests. The Super I/O board driver only changes bank selectors and the I/O lock, and never touches PWM. It reads the chip ID before sending any key and leaves unknown chips that already answer alone; a mark on disk stops a probe that hung the computer from running again in the same version.
- **Task manager replacement.** Optional replacement of `taskmgr.exe` through IFEO, with a journaled restore (`buscaultra-taskmgr-recover.exe`). Administrator start uses a per-account scheduled task. Both are opt-in in the settings.

## Interface (`crates/gui`)

egui/eframe (OpenGL, `glow` backend), calling the service and the shell directly, with no IPC bridge.

Tabs: Search, Space, Processes, Performance, History, Connections, Services and Startup. Each tab is a module under `crates/gui/src/app/` (for example `processes`, `performance`, `history`, `connections`, `services`, `startup`). `--tab <nome>` opens a tab directly. Ctrl+1..8 switch tabs. The top search box filters every tab. Search, Processes, Connections, Services and Startup export to CSV.

- **Performance and processes.** The Performance tab shows a "Sensors" section in the CPU panel, fed every 2 s by `SensorFeed` only while that tab is open. The Processes tab fills the Network column from `NetFeed` (`processes/net_data.rs`), which asks the service or, when the app is elevated, measures locally. Without data, the column shows `—`.
- **System (Settings).** The System page shows the service state (running, version, protocol, authorization for this account), the PawnIO driver state with "Install PawnIO…", the Task Manager replacement, and "Start as administrator without UAC". The Run new task dialog keeps a history of up to 10 entries and can run as administrator.
- **Shell.** `shell/` holds the tray icon (live CPU), the desktop and taskbar monitors (never take focus) and the Ctrl+Alt+Esc hotkey, which shows or hides the window.

- **List:** custom and virtualized. The scroll position is kept in `f64` rows, because `f32` loses precision with millions of rows. Pages of 200 rows are requested on demand from a worker thread, which discards stale responses and coalesces searches (`service.rs`, `results.rs`, `list.rs`).
- **Icons and thumbnails:** shell icons in batches (`SHGetFileInfo`); thumbnails through `IShellItemImageFactory`, the same ones Explorer uses. Both load on threads and arrive as RGBA textures.
- **Status:** the interface polls the service status every 1.5 s, only while the window is visible, and refreshes results when the index changes.
- **System integration:** tray icon (`tray-icon`), global hotkey (`global-hotkey`) and drag to Explorer (`drag`).
- **Single instance:** the local pipe `\\.\pipe\BuscaUltra-ui-<session>` acts as the lock (`FILE_FLAG_FIRST_PIPE_INSTANCE`) and forwards `--folder` and `--search` from new launches.
- **Preferences:** stored in `%APPDATA%\BuscaUltra\prefs.json`. "Start with Windows" writes `HKCU\...\Run` with `--hidden`.
- **Update check (`update.rs`):** queries the latest GitHub release about 10 s after start and then every 30 minutes, through the Windows `curl.exe`. If the version is newer, the interface shows an Update button. Clicking it downloads the `*_x64-setup.exe` asset from `github.com`, checks its size and its SHA-256 against the release's `SHA256SUMS.txt`, keeps it open without sharing writes or deletes, and runs it elevated with `/S /RELAUNCH` (silent install, then the app reopens). Nothing is installed without the click.

## Configuration and security

- Service settings: `%ProgramData%\BuscaUltra\config.json`. They are global. Only elevated clients can change them or request a reindex (`SetConfig`, `Rescan`).
- The service data folder must be owned by SYSTEM or Administrators, and must not be a reparse point.
- Clients check the owner of the pipe before sending requests.

## Known limits and next steps

- Hard links: only one name per MFT record is indexed.
- Queries that return the whole index sort millions of items. Searches reuse the name order while it matches the index generation.
- Folder sizes are not computed.
- The name index is rebuilt when the service starts (reading the MFT takes a few seconds). It is not stored on disk. Only the content index is persisted.
- Sensors are implemented but not validated on real hardware. Without the PawnIO driver, every value shows `—`. AMD clock is `None` (no per-model PPT tables). Intel clock is approximate (ratio from `PERF_STATUS`, no APERF/MPERF). Only processor group 0 is read (up to 64 logical processors). There is no iGPU reading through MCHBAR. There is no `Global\Access_PCI` lock for concurrent SMN access.
- Per-process network uses only the PID as the key (`ProcessNetwork` has no start time on the wire). Counters are deltas, so a reused PID does not inherit old traffic. It is not validated against real ETW.
- CPU P/E classification depends on topology data that not every machine provides; without it, all cores are one type.
