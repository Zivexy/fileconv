#!/usr/bin/env bash
# Connects the Flutter app to crates/converter_bridge through cargokit
# (flutter_rust_bridge's rust_builder plugin). Safe to re-run.
set -euo pipefail
cd "$(dirname "$0")/../apps/converter_app"

if [ ! -d rust_builder ]; then
  echo "==> flutter_rust_bridge_codegen integrate"
  backup="$(mktemp -d)"
  cp -r lib "$backup/lib"
  flutter_rust_bridge_codegen integrate
  # integrate overwrites our lib/ and adds a template crate we do not use
  rm -rf lib rust flutter_rust_bridge.yaml
  cp -r "$backup/lib" lib
  rm -rf "$backup"
fi

echo "==> pointing cargokit at crates/converter_bridge"
CRATE='../../../../crates/converter_bridge'
for f in rust_builder/linux/CMakeLists.txt rust_builder/windows/CMakeLists.txt; do
  [ -f "$f" ] && sed -i -E "s#apply_cargokit\(\\\$\{PROJECT_NAME\} [^ ]+ [^ ]+ \"\"\)#apply_cargokit(\${PROJECT_NAME} ${CRATE} converter_bridge \"\")#" "$f"
done
if [ -f rust_builder/android/build.gradle ]; then
  sed -i -E "s#manifestDir = [\"'][^\"']+[\"']#manifestDir = \"${CRATE}\"#; s#libname = [\"'][^\"']+[\"']#libname = \"converter_bridge\"#" rust_builder/android/build.gradle || true
fi
grep -n "apply_cargokit" rust_builder/linux/CMakeLists.txt rust_builder/windows/CMakeLists.txt || true

../../scripts/patch_cargokit_gradle.sh
flutter pub get
echo "Done. Run: flutter run -d linux"
