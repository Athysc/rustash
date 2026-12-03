#!/usr/bin/env bash
# Build the `rustash` CLI in release mode and stage it as a Tauri externalBin
# next to the rclone sidecar, so app bundles ship both (plan §11):
#   NSIS: <install dir>\rustash.exe (put on the user PATH by the installer)
#   deb:  /usr/bin/rustash      AppImage: usr/bin/rustash inside the image
#
# Usage: packaging/stage-cli.sh [--target <rust-triple>]
# Then:  npx tauri build --config src-tauri/tauri.bundle.conf.json
# Writes src-tauri/binaries/rustash-<triple>[.exe] (git-ignored).
set -euo pipefail
repo="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
triple=""
while [[ $# -gt 0 ]]; do
  case "$1" in
    --target) triple="$2"; shift 2 ;;
    -h|--help) sed -n '2,10p' "${BASH_SOURCE[0]}"; exit 0 ;;
    *) echo "unknown argument: $1" >&2; exit 2 ;;
  esac
done
args=(build --release --locked -p rustash-cli)
if [[ -n "$triple" ]]; then
  args+=(--target "$triple")
  dir="$repo/target/$triple/release"
else
  triple="$(rustc -vV | sed -n 's/^host: //p')"
  dir="$repo/target/release"
fi
(cd "$repo" && cargo "${args[@]}")
ext=""; [[ "$triple" == *windows* ]] && ext=".exe"
mkdir -p "$repo/src-tauri/binaries"
cp "$dir/rustash$ext" "$repo/src-tauri/binaries/rustash-$triple$ext"
echo "staged: src-tauri/binaries/rustash-$triple$ext"
