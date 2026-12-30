# Changelog

All notable changes to BuscaUltra are documented here.
The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/) and versions follow [Semantic Versioning](https://semver.org/).

## [2.2.0] - 2026-12-30

### Added
- MCP: `disk_usage` shows the size of each folder of a drive or folder, with no scan. `find_junk` points out what usually just takes up space: what can be rebuilt (Rust `target`, `node_modules`, package caches), what needs a look first (temporary files, Recycle Bin, browser caches) and the largest files. Both only read; nothing is deleted.
- MCP: agents can now use the whole app. New queries: processes, performance (now and history), connections, services, startup items, who is using a file, duplicate files, app settings and the action log. New actions: delete, force delete, move, copy, rename, create folder, open, end and tune processes, process rules, memory dump, run a program, services, connections, startup items, index settings and BuscaUltra features.
- **Permission level per agent** (Settings › AI agents): read only, confirm each action (default) or full access. In "confirm", a window shows the full request and waits for your decision. Every action is logged.
- Disk health (Performance, disk page): state and wear reported by NVMe drives, and failure prediction on SATA.

### Changed
- Space mode counts what sparse and compressed files really occupy, not their declared size. On folders indexed by scanning instead of the MFT, the declared size still applies.
- Updating no longer ends the MCP sessions of AI agents: the running `bu.exe` is set aside and the next session opens the new one.
- The account that installed BuscaUltra can change index settings and rebuild the index without reopening the app as administrator.

### Fixed
- Search no longer freezes while many files change at once (builds, extractions, mass deletes): sizes and dates are read from disk without holding the index, and long calculations no longer make new searches wait.
- USB drives can be ejected: the service lets go of the drive when Windows asks, and indexes it again if the removal fails. Not yet validated with a physical drive.
- A failure in the USN Journal no longer leaves the drive in slow scan mode: the MFT is read again, and a drive that did fall back returns to it on its own.
- The disk model no longer shows a stray `(` when the drive reports no vendor.
- Folders indexed by scanning (network shares, non-NTFS drives) no longer hold up searches while their changes are read from disk.
- Long lists in `bu` and exports no longer fail when a file is deleted while they run.
- The installer waits for the old service to really exit before replacing it. Updating could leave old and new programs mixed and the service stopped.

## [2.1.0] - 2026-12-23

First public release of the 2.x line. If you are coming from 1.3.1, it also brings everything listed under 2.0.0 below: BuscaUltra is now a task manager as well as a search tool.

### Added
- **Force delete**: when a file or folder is in use or access is denied, BuscaUltra shows who is holding it and offers to delete it permanently, optionally ending those processes. What still cannot be removed is scheduled for the next restart. Windows, program, user profile and boot folders are refused.
- **Delete permanently** in the Search and Space context menus.
- **Connections**: separate Upload and Download columns, and a line that rotates through the apps with the most traffic.
- **Sorting by several columns** in every table, and Processes details in a panel below the table.
- **Sensors** (Performance, CPU section): temperature per core and for the package, power, clock and fan speed. The service reads them through the PawnIO driver, whose modules are embedded and checked by SHA-256. Without the driver, values show `—`. Not yet validated on real hardware.
- **Network per process** (Processes, Network column): rates per process, read by the service through ETW or, when the app runs elevated, measured locally. Not yet validated against a real ETW session.
- **System page** (Settings): service state, PawnIO driver installation, Task Manager replacement and administrator start without UAC.
- **Run new task**: runs a program, folder, document or address, optionally as administrator, and keeps the last 10 entries.
- **Task hotkey** editor in Settings (default Ctrl+Alt+Esc).

### Changed
- Dialogs share one layout, with a fixed title bar and the buttons always visible.
- The installer no longer copies the PawnIO `.bin` modules loose; they are embedded in the service. The PawnIO license is still installed.

### Fixed
- The fan sensor probe reads the chip ID before writing anything. Some ITE chips can hang the computer when their configuration mode is entered or left. A probe that does not return is not repeated by the same version.

### Security
- The updater checks the installer's SHA-256 against the release's `SHA256SUMS.txt` and keeps the file locked until it runs. It used to check only the size.

## [2.0.0] - 2026-12-04

Not published separately; it ships as part of 2.1.0.

BuscaUltra becomes a task manager as well as a search tool. The Argus task manager (AGPL-3.0) was used as a reference for the process, performance, history and service features; see `NOTICE`.

### Added
- **Tabs**: Search, Space, Processes, Performance, History, Connections, Services and Startup replace the old Name/Content/Space switch. `--tab <nome>` opens a tab directly; Ctrl+1..8 switch between them. Old preferences migrate automatically.
- **Processes**: live list grouped by apps, background and Windows processes, with tree, flat and per-user views, filter, sort, details panel and process icons with friendly names. Actions: end process or tree, priority, efficiency mode, suspend and resume, dump, and persistent rules. Each action checks PID and start time and refuses critical processes. Search results can jump to the running process.
- **Performance**: CPU (per-core grid with P and E cores, speeds), memory, disks, network adapters, GPUs, NPU and battery, with live charts and a device sidebar. Spun-down disks and sleeping GPUs are not queried.
- **History**: CPU, memory, disk, network, GPU and the heaviest processes are recorded every 5 seconds, one file per day. The tab charts any range. Retention is 30 days and 2 GiB, with minute summaries after 7 days.
- **Connections**: TCP and UDP endpoints per process, with the ability to close a TCP connection.
- **Services**: start, stop, restart and change the start type. Without administrator rights, the tab asks to reopen as administrator.
- **Startup**: Run keys, Startup folders and scheduled logon tasks, toggled the way Windows does.
- **Who is using**: finds the processes that hold a file or folder, from Search and Space.
- **Tray and monitors**: the tray icon shows live CPU. Ctrl+Alt+Esc shows or hides the window. Optional desktop and taskbar monitors never take focus.
- **Export**: CSV export in Search, Processes, Connections, Services and Startup.
- **Privileged service**: one service runs the search index and the task manager operations. Administrators and the account that installed the service are authorized by impersonation; the client verifies the server PID.
- **CLI**: `bu ps [filtro]`, `bu kill <pid|nome> [--tree]` and `bu who`.
- Drag a file onto the window to search for it.

### Changed
- The pipe protocol has a `Hello` handshake and is now at version 2. Older clients and services still work; the GUI falls back to local operations when the service is unavailable or too old.
- Danger buttons are more readable.
- Preferences are saved with a BOM.

### Fixed
- The desktop monitor no longer freezes.
- History reads for 7 and 30 days use the per-minute summaries.

### Known limits
- Hardware sensors (CPU temperature, power, clock and fan speed) depend on the PawnIO driver, which is installed only after explicit approval. The System tab does not show sensor readings yet.
- Per-process network (ETW) is not connected to the service yet, so the column shows a dash.
- CPU P/E core classification depends on topology data that is not available on every machine; in that case all cores are shown as one type.

## [1.3.1] - 2026-12-03

### Fixed
- Space mode: when another drive or folder cannot be opened, a message now says why, instead of leaving the previous map on screen without notice.

## [1.3.0] - 2026-12-03

### Added
- **Space mode** (`Nome | Conteúdo | Espaço`): any drive or folder as a shaded treemap, sized by file size and colored by type, with a 3D cushion relief.
  - Opens with no scan: folder totals come from the in-memory index (about 0.4 s for 6.8 million items, then cached).
  - Updates live while files change, at most every 2 seconds.
  - Folder tree sorted by size, totals by type, drive capacity, breadcrumb and Back (Backspace).
  - Double-click a folder to zoom in; typing in the search box highlights matching files and folders on the map.
  - Right-click actions: open, show in folder, copy, copy path, Recycle Bin, delete.
- Service request `Space` with the tree below a folder (largest items first, within a node budget) and totals by category.

## [1.2.0] - 2026-12-03

Code navigation for AI agents.

### Added
- MCP tools that let an agent map a project and trace what a change touches, in any project on the disk and with nothing to index:
  - `project_overview`: file types, manifests, folder tree with counts, largest and most recently changed files.
  - `find_symbol`: where something is defined, with `file:line`, kind and signature.
  - `find_references`: every use of an identifier, with the kind (`call`, `implementation`, `use`) and the function or class that contains it.
  - `impact`: blast radius, as a tree of callers.
  - `file_outline`: skeleton of a file, with line ranges.
  - `grep`: matching lines with context, for text or regex.
  - `recent_changes`: files changed since a moment.
- Parsing with tree-sitter for Rust, TypeScript, TSX, JavaScript, Python, C#, Go and Java. The content index picks the candidate files first, so only a handful are parsed.
- `search_files` accepts `project`, which skips what `.gitignore` ignores.

### Changed
- `bu.exe` grows from 1.4 MB to about 16 MB because of the embedded grammars.

## [1.1.0] - 2026-12-03

First public release.

### Added
- Source code published under the [PolyForm Noncommercial 1.0.0](LICENSE) license: free for personal and noncommercial use.
- Automatic updates: every 30 minutes BuscaUltra checks GitHub for a new version. When there is one, the **Atualizar** (Update) button glows in the toolbar; one click downloads and installs it and reopens the app. Settings › About lets you check right away or turn the check off.
- MCP: `search_files` accepts `folder` (search only inside a folder) and `content` (text inside files). `query` is now optional.
- The context menu opens from the keyboard (Shift+F10), right below the selected row.
- Keyboard focus ring on filter pills, type capsules and the Name/Content switch, which now also toggles with Space.
- "Modo administrador" (administrator mode) badge in Settings when opened through "Desbloquear…" (Unlock).
- The About tab shows the license, the source code link and third-party licenses.
- The installer shows the license and installs `LICENSE.txt` and `THIRD_PARTY_LICENSES.html`.

### Changed
- A new search cancels the content scan of the previous, now stale, search. Typing fast in Content mode no longer queues useless reads.
- After "Desbloquear…", closing Settings returns BuscaUltra to normal (non-elevated) mode. In an elevated window, Windows blocks drag and drop with File Explorer.
- MCP: `index_status` answers in readable text ("C: · NTFS · tempo real (MFT) · pronto · 4431181 itens") and shows the content index progress.
- Context menu with a fixed width and "Excluir" (Delete) aligned with the other items.

### Fixed
- The "Em:" (In:) folder scope is no longer highlighted in the results as if it were the search term.

## [1.0.0] - 2026-12-02

Initial private version.

### Added
- Real-time index read from the NTFS MFT and kept current by the USN Journal, with a directory walker for other file systems.
- Full search syntax (wildcards, `ext:`, `size:`, `dm:`, `regex:`, `content:`, `dupe:`) with Portuguese aliases.
- egui interface with light and dark themes, Windows accent color, quick filters, "Em:" scope, details panel with thumbnail and preview, favorites and history.
- Search inside files with a background content index.
- Windows integration: drag and drop, clipboard, Recycle Bin, rename, properties, "Open with", terminal, global hotkey, tray icon and a "Search this folder with BuscaUltra" entry in File Explorer.
- `bu.exe` command line and MCP server (`bu mcp`) for AI agents.
- NSIS installer with a Windows service.

[Unreleased]: https://github.com/actus7/buscaultra/compare/v2.2.0...HEAD
[2.2.0]: https://github.com/actus7/buscaultra/compare/v2.1.0...v2.2.0
[2.1.0]: https://github.com/actus7/buscaultra/compare/v1.3.1...v2.1.0
[2.0.0]: https://github.com/actus7/buscaultra/compare/v1.3.1...v2.1.0
[1.3.1]: https://github.com/actus7/buscaultra/compare/v1.3.0...v1.3.1
[1.3.0]: https://github.com/actus7/buscaultra/compare/v1.2.0...v1.3.0
[1.2.0]: https://github.com/actus7/buscaultra/compare/v1.1.0...v1.2.0
[1.1.0]: https://github.com/actus7/buscaultra/releases/tag/v1.1.0
