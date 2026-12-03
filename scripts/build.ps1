# Gera o instalador do BuscaUltra.
#   powershell -ExecutionPolicy Bypass -File scripts\build.ps1
# Saída: target\release\bundle\nsis\BuscaUltra_<versão>_x64-setup.exe
$ErrorActionPreference = "Stop"
$root = Split-Path -Parent $PSScriptRoot
Push-Location $root
try {
  $triple = "x86_64-pc-windows-msvc"
  $hostLine = rustc -vV | Select-String '^host: '
  if ($LASTEXITCODE -or $hostLine.Line -ne "host: $triple") { throw "Use o toolchain Rust $triple para gerar o instalador x64." }

  Write-Host "==> Testes do núcleo" -ForegroundColor Cyan
  cargo test --workspace --exclude buscaultra --release --locked
  if ($LASTEXITCODE) { throw "testes falharam" }

  Write-Host "==> Serviço e CLI" -ForegroundColor Cyan
  cargo build --release --locked -p buscaultra-service -p bu
  if ($LASTEXITCODE) { throw "build do serviço falhou" }

  $bin = "app\src-tauri\binaries"
  New-Item -ItemType Directory -Force $bin | Out-Null
  Copy-Item target\release\buscaultra-service.exe "$bin\buscaultra-service-$triple.exe" -Force
  Copy-Item target\release\bu.exe "$bin\bu-$triple.exe" -Force

  Write-Host "==> Aplicativo + instalador" -ForegroundColor Cyan
  Set-Location app
  $tauri = ".\node_modules\.bin\tauri.cmd"
  if (-not (Test-Path $tauri)) {
    npm ci
    if ($LASTEXITCODE) { throw "falha ao instalar dependências da interface" }
  }
  & $tauri build -- --locked
  if ($LASTEXITCODE) { throw "tauri build falhou" }
  Set-Location $root
  Get-ChildItem target\release\bundle\nsis\*.exe | ForEach-Object { Write-Host "Instalador: $($_.FullName)" -ForegroundColor Green }
} finally {
  Pop-Location
}
