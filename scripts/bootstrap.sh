#!/usr/bin/env bash
# One-time setup. Run from anywhere:  ./scripts/bootstrap.sh
set -euo pipefail
cd "$(dirname "$0")/.."

need() { command -v "$1" >/dev/null || { echo "Missing tool: $1 ($2)"; exit 1; }; }
need rustup "https://rustup.rs"
need cargo  "https://rustup.rs"
need flutter "https://docs.flutter.dev/get-started/install"

echo "==> Rust toolchain & codegen"
rustup show >/dev/null            # installs the toolchain from rust-toolchain.toml
cargo install flutter_rust_bridge_codegen --version 2.11.1 --locked

echo "==> Flutter platform folders (only creates what is missing)"
( cd apps/converter_app && flutter create --platforms=windows,linux,android --org dev.fileconv --project-name converter_app . )

echo "==> Dart workspace dependencies"
flutter pub get

echo "==> Native build plugin (cargokit)"
./scripts/setup_native.sh

./scripts/codegen.sh

echo "==> Rust checks"
cargo test --workspace
echo "Done. See README.md for the native-build (cargokit) step."
