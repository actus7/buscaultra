# Changelog

All notable changes to BuscaUltra are documented here.
The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/) and versions follow [Semantic Versioning](https://semver.org/).

## [Unreleased]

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

[Unreleased]: https://github.com/actus7/buscaultra/compare/v1.1.0...HEAD
[1.1.0]: https://github.com/actus7/buscaultra/releases/tag/v1.1.0
