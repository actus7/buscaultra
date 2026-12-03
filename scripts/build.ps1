# Gera o instalador do BuscaUltra.
#   powershell -ExecutionPolicy Bypass -File scripts\build.ps1
# Saída: target\release\bundle\BuscaUltra_<versão>_x64-setup.exe
# Requer NSIS 3 (makensis no PATH ou em %LOCALAPPDATA%\tauri\NSIS-3.13).
$ErrorActionPreference = "Stop"
$root = Split-Path -Parent $PSScriptRoot
Push-Location $root
try {
  $triple = "x86_64-pc-windows-msvc"
  $hostLine = rustc -vV | Select-String '^host: '
  if ($LASTEXITCODE -or $hostLine.Line -ne "host: $triple") { throw "Use o toolchain Rust $triple para gerar o instalador x64." }

  $makensis = (Get-Command makensis -ErrorAction SilentlyContinue).Source
  if (-not $makensis) { $makensis = Join-Path $env:LOCALAPPDATA "tauri\NSIS-3.13\makensis.exe" }
  if (-not (Test-Path $makensis)) { throw "NSIS 3 não encontrado (instale com: winget install NSIS.NSIS)." }

  Write-Host "==> Testes" -ForegroundColor Cyan
  cargo test --workspace --release --locked
  if ($LASTEXITCODE) { throw "testes falharam" }

  Write-Host "==> Binários" -ForegroundColor Cyan
  cargo build --release --locked -p buscaultra-service -p bu -p buscaultra
  if ($LASTEXITCODE) { throw "build falhou" }

  $version = (cargo metadata --format-version 1 --no-deps | ConvertFrom-Json).packages |
    Where-Object name -eq "buscaultra" | Select-Object -ExpandProperty version
  $out = "target\release\bundle"
  New-Item -ItemType Directory -Force $out | Out-Null
  $setup = Join-Path $root "$out\BuscaUltra_${version}_x64-setup.exe"

  Write-Host "==> Instalador" -ForegroundColor Cyan
  & $makensis /V2 "/DVERSION=$version" "/DSRC=$root\target\release" "/DOUTFILE=$setup" installer\buscaultra.nsi
  if ($LASTEXITCODE) { throw "makensis falhou" }
  Write-Host "Instalador: $setup" -ForegroundColor Green
} finally {
  Pop-Location
}
