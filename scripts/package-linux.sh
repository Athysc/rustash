#!/usr/bin/env bash
# Local Linux release steps, used by the npm scripts and scripts/release-linux.sh.
#
# Usage: scripts/package-linux.sh <command>
#   check-versions  Cargo.toml, src-tauri/tauri.conf.json and package.json agree
#   verify          check-versions, typecheck, frontend tests, Rust tests
#   clean           remove release/
#   build           slim rclone sidecar + notices, release GUI, release CLI
#   tar             portable tarball, checksums, manifest and a PKGBUILD in release/
#
# After `tar`: cd release && makepkg -si
set -euo pipefail
repo="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
release="$repo/release"
cd "$repo"

version() { sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1; }

check_versions() {
  local v; v="$(version)"
  grep -q "\"version\": \"$v\"" src-tauri/tauri.conf.json || { echo "error: src-tauri/tauri.conf.json version differs from Cargo.toml ($v)" >&2; exit 1; }
  grep -q "\"version\": \"$v\"" package.json || { echo "error: package.json version differs from Cargo.toml ($v)" >&2; exit 1; }
  echo "versions agree: $v"
}

case "${1:-}" in
  check-versions) check_versions ;;
  verify)
    check_versions
    npm run typecheck
    npm test
    cargo test --workspace --locked
    ;;
  clean)
    rm -rf "$release"
    echo "removed release/"
    ;;
  build)
    unset GOROOT   # a version manager's stale GOROOT breaks the rclone build
    tools/rclone-build/build-slim-rclone.sh
    tools/rclone-build/stage-sidecar.sh
    npx tauri build --no-bundle -- --locked
    cargo build --release --locked -p rustash-cli
    ;;
  tar)
    ver="$(version)"; arch="$(uname -m)"
    name="rustash-$ver-$arch-linux.tar.gz"
    mkdir -p "$release"
    packaging/linux/make-tarball.sh --out "$release" >/dev/null
    sum="$(sha256sum "$release/$name" | cut -d' ' -f1)"
    echo "$sum  $name" > "$release/$name.sha256"
    sed -e "s/@VERSION@/$ver/g" -e "s/@ARCH@/$arch/g" -e "s/@SHA256@/$sum/g" \
      packaging/arch/PKGBUILD.template > "$release/PKGBUILD"
    cat > "$release/artifact-manifest.json" <<JSON
{
  "version": "$ver",
  "generatedAt": "$(date -u +%Y-%m-%dT%H:%M:%SZ)",
  "commit": "$(git rev-parse --short HEAD 2>/dev/null || echo unknown)",
  "artifacts": [
    { "name": "$name", "size": $(stat -c %s "$release/$name"), "sha256": "$sum" }
  ]
}
JSON
    echo "tarball:  $release/$name"
    echo "sha256:   $sum"
    echo "PKGBUILD: $release/PKGBUILD   (install: cd release && makepkg -si)"
    ;;
  -h|--help|"") sed -n '2,12p' "${BASH_SOURCE[0]}" ;;
  *) echo "unknown command: $1" >&2; exit 2 ;;
esac
