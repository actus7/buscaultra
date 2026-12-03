# Changelog

All notable changes to BuscaUltra are documented here.
The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/) and versions follow [Semantic Versioning](https://semver.org/).

## [Unreleased]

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

[Unreleased]: https://github.com/actus7/buscaultra/compare/v1.3.1...HEAD
[1.3.1]: https://github.com/actus7/buscaultra/compare/v1.3.0...v1.3.1
[1.3.0]: https://github.com/actus7/buscaultra/compare/v1.2.0...v1.3.0
[1.2.0]: https://github.com/actus7/buscaultra/compare/v1.1.0...v1.2.0
[1.1.0]: https://github.com/actus7/buscaultra/releases/tag/v1.1.0
