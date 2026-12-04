# One-time setup (Windows PowerShell):  .\scripts\bootstrap.ps1
$ErrorActionPreference = 'Stop'
Set-Location (Join-Path $PSScriptRoot '..')

foreach ($t in 'rustup', 'cargo', 'flutter') {
  if (-not (Get-Command $t -ErrorAction SilentlyContinue)) { throw "Missing tool: $t" }
}

rustup show | Out-Null
cargo install flutter_rust_bridge_codegen --version 2.11.1 --locked

Push-Location apps/converter_app
flutter create --platforms=windows,linux,android --org dev.fileconv --project-name converter_app .
Pop-Location

flutter pub get
& "$PSScriptRoot\codegen.ps1"
cargo test --workspace
Write-Host 'Done. See README.md for the native-build (cargokit) step.'
