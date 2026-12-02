# Gera o instalador do BuscaUltra.
#   powershell -ExecutionPolicy Bypass -File scripts\build.ps1
# Saída: target\release\bundle\nsis\BuscaUltra_<versão>_x64-setup.exe
$ErrorActionPreference = "Stop"
$root = Split-Path -Parent $PSScriptRoot
Set-Location $root

Write-Host "==> Testes do núcleo" -ForegroundColor Cyan
cargo test -p buscaultra-core --release
if ($LASTEXITCODE) { throw "testes falharam" }

Write-Host "==> Serviço e CLI" -ForegroundColor Cyan
cargo build --release -p buscaultra-service -p bu
if ($LASTEXITCODE) { throw "build do serviço falhou" }

$triple = "x86_64-pc-windows-msvc"
$bin = "app\src-tauri\binaries"
New-Item -ItemType Directory -Force $bin | Out-Null
Copy-Item target\release\buscaultra-service.exe "$bin\buscaultra-service-$triple.exe" -Force
Copy-Item target\release\bu.exe "$bin\bu-$triple.exe" -Force

Write-Host "==> Aplicativo + instalador" -ForegroundColor Cyan
Set-Location app
if (-not (Test-Path node_modules)) { npm install }
npx tauri build
if ($LASTEXITCODE) { throw "tauri build falhou" }
Set-Location $root
Get-ChildItem target\release\bundle\nsis\*.exe | ForEach-Object { Write-Host "Instalador: $($_.FullName)" -ForegroundColor Green }
