# Builds the BuscaUltra installer.
#   powershell -ExecutionPolicy Bypass -File scripts\build.ps1
# Output: target\release\bundle\BuscaUltra_<version>_x64-setup.exe, SHA256SUMS.txt and THIRD_PARTY_LICENSES.html
# Requires NSIS 3 (makensis on PATH or in %LOCALAPPDATA%\tauri\NSIS-3.13) and cargo-about.
$ErrorActionPreference = "Stop"
$root = Split-Path -Parent $PSScriptRoot
Push-Location $root
try {
  $triple = "x86_64-pc-windows-msvc"
  $hostLine = rustc -vV | Select-String '^host: '
  if ($LASTEXITCODE -or $hostLine.Line -ne "host: $triple") { throw "Use the $triple Rust toolchain to build the x64 installer." }

  $makensis = (Get-Command makensis -ErrorAction SilentlyContinue).Source
  if (-not $makensis) { $makensis = Join-Path $env:LOCALAPPDATA "tauri\NSIS-3.13\makensis.exe" }
  if (-not (Test-Path $makensis)) { throw "NSIS 3 not found (install with: winget install NSIS.NSIS)." }
  if (-not (Get-Command cargo-about -ErrorAction SilentlyContinue)) { throw "cargo-about not found (install with: cargo install cargo-about --locked --features cli)." }

  Write-Host "==> Tests" -ForegroundColor Cyan
  cargo test --workspace --release --locked
  if ($LASTEXITCODE) { throw "tests failed" }

  Write-Host "==> Binaries" -ForegroundColor Cyan
  cargo build --release --locked -p buscaultra-service -p bu -p buscaultra -p buscaultra-handles
  if ($LASTEXITCODE) { throw "build failed" }

  $version = (cargo metadata --format-version 1 --no-deps | ConvertFrom-Json).packages |
    Where-Object name -eq "buscaultra" | Select-Object -ExpandProperty version
  $out = "target\release\bundle"
  New-Item -ItemType Directory -Force $out | Out-Null
  $setup = Join-Path $root "$out\BuscaUltra_${version}_x64-setup.exe"
  $licenses = Join-Path $root "$out\THIRD_PARTY_LICENSES.html"

  Write-Host "==> Third-party licenses" -ForegroundColor Cyan
  cargo about generate about.hbs -o $licenses
  if ($LASTEXITCODE) { throw "cargo about failed" }

  Write-Host "==> Installer" -ForegroundColor Cyan
  & $makensis /V2 "/DVERSION=$version" "/DSRC=$root\target\release" "/DLICENSES=$licenses" "/DOUTFILE=$setup" installer\buscaultra.nsi
  if ($LASTEXITCODE) { throw "makensis failed" }
  $hash = (Get-FileHash -Algorithm SHA256 $setup).Hash.ToLowerInvariant()
  "$hash  $(Split-Path -Leaf $setup)" | Set-Content -Encoding ascii (Join-Path $root "$out\SHA256SUMS.txt")
  Write-Host "Installer: $setup" -ForegroundColor Green
  Write-Host "SHA-256:   $hash" -ForegroundColor Green
} finally {
  Pop-Location
}
