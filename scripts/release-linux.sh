#!/usr/bin/env bash
# Full Linux release: verify, build, package, then install the Arch package.
# Pass --no-install to stop after packaging (release/ then holds the tarball and PKGBUILD).
set -euo pipefail

cd "$(dirname "$0")/.."

npm ci
npm run release:verify
npm run release:clean
npm run build:linux
npm run package:linux:tar

[[ "${1:-}" == "--no-install" ]] && exit 0
cd release
makepkg -si
