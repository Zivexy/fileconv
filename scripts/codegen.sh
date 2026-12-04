#!/usr/bin/env bash
# Regenerates flutter_rust_bridge glue and Drift code.
set -euo pipefail
cd "$(dirname "$0")/.."

echo "==> flutter_rust_bridge"
flutter_rust_bridge_codegen generate

echo "==> Drift (build_runner)"
( cd packages/converter_storage && dart run build_runner build )
