$ErrorActionPreference = 'Stop'
Set-Location (Join-Path $PSScriptRoot '..')

flutter_rust_bridge_codegen generate

Push-Location packages/converter_storage
dart run build_runner build
Pop-Location
