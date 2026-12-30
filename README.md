<p align="center">🇧🇷 <a href="README.pt-BR.md">Leia em português</a></p>

<p align="center">
  <img src="docs/assets/banner.png" alt="BuscaUltra: find any file on Windows the instant you type" width="100%">
</p>

<p align="center">
  <a href="https://github.com/actus7/buscaultra/releases/latest"><img alt="Release" src="https://img.shields.io/github/v/release/actus7/buscaultra?color=0067c0"></a>
  <a href="https://github.com/actus7/buscaultra/releases"><img alt="Downloads" src="https://img.shields.io/github/downloads/actus7/buscaultra/total?color=6f42c1"></a>
  <a href="https://github.com/actus7/buscaultra/actions/workflows/ci.yml"><img alt="CI" src="https://img.shields.io/github/actions/workflow/status/actus7/buscaultra/ci.yml?branch=main&label=CI"></a>
  <img alt="Windows 10 and 11" src="https://img.shields.io/badge/Windows-10%20%7C%2011-0078d4?logo=windows&logoColor=white">
  <img alt="100% Rust" src="https://img.shields.io/badge/100%25-Rust-b7410e?logo=rust&logoColor=white">
  <a href="LICENSE"><img alt="License: PolyForm Noncommercial" src="https://img.shields.io/badge/license-PolyForm%20Noncommercial-2ea44f"></a>
</p>

<p align="center">
  <b>Instant file search for Windows</b>, with a modern interface, search inside files and built-in support for AI agents.<br>
  Free for personal use. Source code open to read, learn from and improve.
</p>

<p align="center">
  <a href="https://github.com/actus7/buscaultra/releases/latest"><b>⬇ Download the installer</b></a>
  &nbsp;·&nbsp;
  <a href="https://actus7.github.io/buscaultra/">Website</a>
  &nbsp;·&nbsp;
  <a href="#features">Features</a>
  &nbsp;·&nbsp;
  <a href="docs/SYNTAX.md">Search syntax</a>
  &nbsp;·&nbsp;
  <a href="#ai-agents-mcp">AI agents</a>
  &nbsp;·&nbsp;
  <a href="#building-from-source">Build</a>
</p>

<p align="center">
  <img src="docs/assets/demo.gif" alt="Typing in BuscaUltra: results update on every keystroke, with a photo preview in the side panel" width="92%">
</p>

> [!NOTE]
> The app interface is in Brazilian Portuguese today. An English interface is on the roadmap.

## Why BuscaUltra

Windows Search walks folders and relies on an index that is never quite complete. BuscaUltra reads the NTFS **Master File Table (MFT)** directly and follows every change through the **USN Journal**. The result is an index of every file on the computer, always current, that answers while you type.

| | |
|---|---|
| ⚡ **Instant** | 6.8 million items across three drives, answers in 30 to 100 ms. |
| 🔄 **Always current** | Files created, renamed or deleted show up or disappear right away, no reindexing. |
| 🔎 **Inside files** | Content mode searches text files and code, with the match highlighted in the preview. |
| 🧭 **Powerful syntax** | `*.pdf`, `size:>1gb`, `dm:today`, `ext:`, `regex:`, `dupe:`… plus Portuguese aliases. |
| 🤖 **Made for AI agents** | Built-in MCP server with code navigation: definitions, references, blast radius and grep with line numbers, in any project on disk, with nothing to index. |
| 🗺️ **See what fills your disk** | Space mode: a shaded treemap of any drive, instantly and live, straight from the index. No scan. |
| 🦀 **100% Rust** | Service, interface, command line and MCP server: all Rust. No embedded browser, no runtime. |
| 🚀 **Updates itself** | Tells you when a new version is out: one click on **Atualizar** (Update) and you're done. |

<sub>Measured with `bu.exe` (process startup included) on a computer with 6,804,396 indexed items, release build.</sub>

## Features

### Search as you type

- Every word must appear in the name: `report 2026` finds "Annual report 2026.pdf".
- **Em:** (In:) limits the search to a folder. Pick it from the menu, drop a folder on the window or use "Search this folder with BuscaUltra" in File Explorer.
- Quick filters by type (documents, images, audio, video…), date and size.
- Favorites, history and export of the results (CSV, TXT or EFU).

### Search inside files

<p align="center">
  <img src="docs/assets/content.png" alt="Content mode: searching 'prazo de entrega' with the match highlighted in the file preview" width="88%">
</p>

In **Content** mode (`Alt+T`), BuscaUltra looks for text inside files. A content index built in the background speeds it up, and anything not indexed yet is read on demand, in parallel, with the permissions of the person searching.

### See what fills your disk

<p align="center">
  <img src="docs/assets/space.png" alt="Space mode: a shaded treemap of a drive, with folders sorted by size on the left and totals by file type at the bottom" width="88%">
</p>

**Space** mode shows any drive as a treemap: every file is a block sized by its size, colored by type, with a 3D cushion relief so folders stand out as bumps inside bumps.

- Opens in a fraction of a second, with no scan: the folder totals come from the index that is already in memory.
- Updates by itself while files are created or deleted (USN Journal).
- Folder tree sorted by size, totals by type (videos, images, archives, system…) and drive capacity.
- Double-click a folder to zoom in; the breadcrumb and Backspace go back. Typing in the search box highlights matching files and folders on the map.
- Right-click for the usual actions: open, show in folder, copy path, Recycle Bin.

### Light and dark, the Windows way

<p align="center">
  <img src="docs/assets/themes.png" alt="The same search in light and dark themes, with the photo thumbnail in the details panel" width="88%">
</p>

Follows the system theme and accent color. The details panel shows the Windows thumbnail, a text preview and the file information.

### Task manager

Eight tabs in the top bar: Search, Space, Processes, Performance, History, Connections, Services and Startup. Processes are grouped by apps, background and Windows, with a tree view and per-user views. Each action (end, priority, efficiency mode, suspend, rules) checks that the process is the same one you saw and refuses critical processes. Performance shows CPU (P and E cores), memory, disks, network, GPUs, NPU and battery with live charts. History keeps 30 days of usage. Services and startup entries can be changed the way Windows does it, and every list exports to CSV.

Administrator-only actions go through the BuscaUltra service, which checks who is calling it. Hardware sensors (temperature, power, fan speed) depend on the PawnIO driver, which is installed only after you approve it.

### Built into Windows

Drag to other apps, copy and cut files, Recycle Bin, rename, properties, "Open with", terminal in the folder, run as administrator, global hotkey, tray icon and start with Windows.

| Action | Shortcut |
|---|---|
| Show or hide from anywhere | `Ctrl+Alt+Space` (configurable) |
| Open / show in folder | `Enter` / `Ctrl+Enter` |
| Copy / cut files | `Ctrl+C` / `Ctrl+X` |
| Copy full path | `Ctrl+Shift+C` |
| Rename / Recycle Bin / delete permanently | `F2` / `Del` / `Shift+Del` |
| Context menu / properties | `Shift+F10` / `Alt+Enter` |
| Save search / export | `Ctrl+D` / `Ctrl+E` |
| Details panel / Content mode | `Alt+P` / `Alt+T` |
| Match case, whole word, path, regex | `Alt+C`, `Alt+W`, `Alt+U`, `Alt+R` |
| Syntax help | `F1` |

### Search syntax

```text
*.iso size:>1gb                     large disk images
dm:today !ext:tmp;log               what changed today, without temp files
folder: node_modules depth:<4       node_modules folders near the root
ext:txt content:"contract"          text files that mention "contract"
dupe: pic:                          photos with repeated names
regex:"^IMG_\d{8}"                  phone photos
```

Full reference in [docs/SYNTAX.md](docs/SYNTAX.md).

### Command line

```text
bu report *.pdf               full paths, one per line
bu -n 20 -s size -d ext:iso   the 20 largest .iso images
bu --size dm:today            with size and date
bu --status                   index status
```

## AI agents (MCP)

`bu.exe mcp` is an [MCP](https://modelcontextprotocol.io) server (stdio) that lets an AI agent map a project and trace what a change touches, without crawling folders or reading whole files.

How it works: the service already knows every file on the disk (MFT + USN Journal) and the trigrams of every text file, always up to date. A query narrows a project down to the few files that can contain a name in milliseconds, and only those are parsed with [tree-sitter](https://tree-sitter.github.io/) (Rust, TypeScript/TSX, JavaScript, Python, C#, Go, Java). Answers are exact from the first call, for any project on the disk, with no indexing step and no stale results after an edit. `.gitignore` is respected.

| Tool | What it does |
|---|---|
| `project_overview` | Map of a project: file types, manifests (`Cargo.toml`, `package.json`, `*.csproj`…), folder tree with counts, largest and most recently changed files. |
| `find_symbol` | Where something is defined: `file:line`, kind and signature. Accepts `*` (`run_*`). |
| `find_references` | Every use of an identifier, grouped by file, with the kind (`call`, `implementation`, `use`) and the function or class that contains it. Skips comments and strings; Markdown, JSON, YAML and TOML show up as text lines. |
| `impact` | Blast radius: who uses the symbol, who uses those, and so on, as a tree of `file:line`. |
| `file_outline` | Skeleton of a file (nested definitions with line ranges), a fraction of the cost of reading it. |
| `grep` | Lines that match a text or regex, with context, in any text file of the project. |
| `recent_changes` | Files changed since a moment (`30m`, `2h`, an ISO date), newest first. |
| `search_files` | Search by name (`query`), inside a folder or project, and by text inside files (`content`). |
| `disk_usage` | What takes up space: size per folder, by level, with free space and totals by type. |
| `find_junk` | What can be freed: rebuildable folders, caches and temporary files, and the largest files. Never deletes. |
| `find_duplicates` | Files with identical content, grouped from the most wasted space to the least. |
| `list_processes`, `process_details` | Processes with CPU, memory, disk, network and GPU right now; path, command line, parent and children of one of them. |
| `system_performance`, `system_history` | CPU, memory, disks (with health), network, GPU, sensors and battery right now; and what weighed on the computer over the last hours or days. |
| `list_connections`, `list_services`, `list_startup`, `who_uses` | Network connections, services, what starts with Windows and who is using a file. |
| `app_settings`, `action_log` | The agent's permission level, BuscaUltra settings and the action log. |
| `index_status` | Indexed drives, item counts and content index progress. |

Queries are free. **Actions** follow the level you give each agent in **Configurações › Agentes de IA** (Settings › AI agents):

| Level | What happens to an action |
|---|---|
| Só leitura (read only) | It is denied. |
| Confirmar cada ação (confirm each action, default) | A BuscaUltra window opens with the full request and waits for you to allow or deny it. |
| Acesso total (full access) | It runs right away. |

| Action | What it does |
|---|---|
| `delete_files`, `force_delete` | Sends to the Recycle Bin (or deletes for good, if asked); removes what is in use. |
| `move_files`, `copy_files`, `rename_files`, `create_folder`, `open_file` | Organizes files, never overwriting, and opens items on your screen. |
| `end_process`, `set_process`, `set_process_rule`, `dump_process`, `run_program`, `restart_explorer` | Ends, tunes, creates rules, writes dumps and starts programs. |
| `control_service`, `close_connection`, `set_startup_item` | Windows services, TCP connections and startup items. |
| `rescan_index`, `set_index_settings`, `set_app_feature` | The index and BuscaUltra features. |

At any level, every action is logged, an approval is good once and only for that target, and Windows folders, critical processes and essential services are refused. This protects you from an agent that makes a mistake or is tricked, not from malware: the agent's name is whatever it reports, and a program already running under your account does not need BuscaUltra to act.

A typical change: `project_overview` → `find_symbol` → `find_references` or `impact` → `file_outline` → edit → `recent_changes` to review everything that was touched.

```text
find_references  name=run_elevated  project=E:\projetos\buscaultra

3 references to "run_elevated" in 3 files; defined in crates\gui\src\shell.rs:74
crates\gui\src\app\mod.rs
  410 call in method install_service: shell::run_elevated(&svc.to_string_lossy(), "install")
crates\gui\src\app\settings.rs
  546 call in method elevate: .and_then(|exe| shell::run_elevated(&exe.to_string_lossy(), …));
crates\gui\src\update.rs
  152 call in function install: … crate::shell::run_elevated(&path.to_string_lossy(), "/S /RELAUNCH"));
```

The tool output is in Portuguese, like the rest of the app; agents read it either way.

The installer detects the agents on the computer (Claude Code, Claude Desktop, Cursor, Windsurf, VS Code, Gemini CLI, Codex CLI) and offers to connect them. Later, turn it on or off in **Configurações › Agentes de IA** (Settings › AI agents) or with `bu agents`. For other agents:

```json
{
  "mcpServers": {
    "buscaultra": {
      "command": "C:\\Program Files\\BuscaUltra\\bu.exe",
      "args": ["mcp"]
    }
  }
}
```

## Installation

1. Download `BuscaUltra_x.y.z_x64-setup.exe` from the [releases page](https://github.com/actus7/buscaultra/releases/latest).
2. Run it. The installer asks for administrator permission once, to install the indexing service.
3. Done: open it from the Start menu or with `Ctrl+Alt+Space`.

From then on BuscaUltra keeps itself up to date: every 30 minutes it checks for a new version and, when there is one, the **Atualizar** (Update) button shows up in the toolbar. One click downloads and installs it, and the app reopens by itself. To check right away or turn the check off, go to **Configurações › Sobre › Atualizações** (Settings › About › Updates).

> [!NOTE]
> The installer is not code-signed yet. If SmartScreen warns you, click **More info › Run anyway**. To verify the download, compare `(Get-FileHash .\BuscaUltra_x.y.z_x64-setup.exe).Hash` with the release's `SHA256SUMS.txt`.

Silent install: `BuscaUltra_x.y.z_x64-setup.exe /S`. Requires Windows 10 or 11 (x64).

The installer copies `BuscaUltra.exe`, `buscaultra-service.exe` and `bu.exe` to `C:\Program Files\BuscaUltra`, installs the **BuscaUltra** service (automatic start) and adds "Search this folder with BuscaUltra" to the folder context menu. Uninstalling from Settings › Apps removes all of it. Settings and logs live in `%ProgramData%\BuscaUltra`.

## How it works

```mermaid
flowchart LR
    subgraph User
        GUI["BuscaUltra.exe<br/>interface (egui)"]
        CLI["bu.exe<br/>command line and MCP"]
        AI["AI agents"]
    end
    subgraph Service["buscaultra-service.exe (Windows service)"]
        IDX["In-memory index<br/>names, sizes, dates"]
        CNT["Content index<br/>trigrams + Roaring bitmaps"]
    end
    NTFS[("NTFS<br/>MFT + USN Journal")]
    AI -- MCP stdio --> CLI
    GUI -- named pipe --> IDX
    CLI -- named pipe --> IDX
    IDX --- CNT
    NTFS -- direct read and live changes --> IDX
```

| Folder | Contents |
|---|---|
| `crates/core` | index, MFT reader, USN Journal, directory walker, query language, IPC protocol |
| `crates/content` | content index (trigrams, memory-mapped segments) |
| `crates/service` | Windows service: volume manager and pipe server |
| `crates/code` | code navigation: tree-sitter definitions and references, `.gitignore` rules, line search |
| `crates/cli` | `bu.exe` and the MCP server |
| `crates/gui` | desktop app in egui/eframe |
| `installer`, `scripts` | NSIS installer and build |

Details in [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md).

## Privacy and security

- Everything stays on your computer. BuscaUltra collects no data. Its only connection is the update check, which reads this repository's public releases on GitHub and can be turned off in Settings.
- The service runs as SYSTEM, but the pipe only accepts authenticated local users. Remote connections are rejected.
- Searching inside files reads content **with the permissions of the person searching**: nobody reads files they can't access.
- Changing the index requires an administrator. "Desbloquear…" (Unlock) elevates only the Settings window, and the app returns to normal mode when you close it.
- As with any NTFS indexer, file **names** on the volume are visible to local users.

Found a vulnerability? See [SECURITY.md](SECURITY.md).

## Building from source

Requirements: Windows 10 or 11, [Rust](https://rustup.rs) 1.91+ (`x86_64-pc-windows-msvc`). For the installer, also [NSIS 3](https://nsis.sourceforge.io) (`winget install NSIS.NSIS`) and `cargo install cargo-about --locked --features cli`.

```powershell
# tests and lints
cargo test --workspace --locked
cargo clippy --workspace --all-targets -- -D warnings

# development, without installing the service
# terminal 1: service in the foreground (without admin rights it walks directories instead of reading the MFT)
$env:BUSCAULTRA_DATA = "$PWD\target\dev-data"; cargo run -p buscaultra-service -- console
# terminal 2: interface
cargo run -p buscaultra

# installer
powershell -ExecutionPolicy Bypass -File scripts\build.ps1
# → target\release\bundle\BuscaUltra_<version>_x64-setup.exe + SHA256SUMS.txt
```

The MFT reader test uses a real NTFS image created by `scripts/mk-ntfs-image.sh` (WSL + ntfs-3g). Without the image, that test is skipped.

## Contributing

Bug reports, ideas and pull requests are welcome, in English or Portuguese. Read [CONTRIBUTING.md](CONTRIBUTING.md) and the [Code of Conduct](CODE_OF_CONDUCT.md). Every release is described in [CHANGELOG.md](CHANGELOG.md).

## License

BuscaUltra is **source-available** under the [PolyForm Noncommercial 1.0.0](LICENSE) license.

| ✅ You can | ❌ You can't |
|---|---|
| Use it for free at home, for study and personal projects | Sell BuscaUltra or charge for it |
| Use it in schools, charities, public bodies and research institutions | Use it for commercial purposes, such as inside a company |
| Read, modify and share the code, keeping the license and copyright notice | Ship the code in commercial products or services |

Want to use it commercially? Open an [issue](https://github.com/actus7/buscaultra/issues) and let's talk about a commercial license.

Copyright © 2026 Alex Schmitt. Third-party licenses ship with the installer (`THIRD_PARTY_LICENSES.html`).
