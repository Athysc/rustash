#!/usr/bin/env bash
# Assemble the portable Linux release tarball used by the AUR `rustash-bin`
# package (plan §11):
#
#   rustash-<ver>-<arch>-linux/
#     bin/rustash  bin/rustash-gui
#     lib/rustash/rustash-rclone                      (found via ../lib/rustash)
#     share/applications/rustash.desktop
#     share/icons/hicolor/<size>/apps/rustash.png, scalable + symbolic SVGs
#     share/bash-completion/completions/rustash
#     share/fish/vendor_completions.d/rustash.fish
#     share/zsh/site-functions/_rustash
#     share/licenses/rustash/  LICENSE-MIT LICENSE-APACHE rclone-COPYING.txt
#                              rclone-THIRD-PARTY-NOTICES.txt
#     share/doc/rustash/       README.md user-guide.md cli.md troubleshooting.md
#
# Needs: a release GUI build (npx tauri build --no-bundle, or a bundle build),
# target/release/rustash, the staged sidecar + notices in src-tauri/binaries/
# (tools/rclone-build/stage-sidecar.sh).
#
# Usage: packaging/linux/make-tarball.sh [--out DIR]   (default: target/dist)
# Prints the tarball path and its SHA-256.
set -euo pipefail
repo="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
out="$repo/target/dist"
while [[ $# -gt 0 ]]; do
  case "$1" in
    --out) out="$2"; shift 2 ;;
    -h|--help) sed -n '2,24p' "${BASH_SOURCE[0]}"; exit 0 ;;
    *) echo "unknown argument: $1" >&2; exit 2 ;;
  esac
done
ver="$(sed -n 's/^version = "\(.*\)"/\1/p' "$repo/Cargo.toml" | head -1)"
arch="$(uname -m)"
triple="$(rustc -vV | sed -n 's/^host: //p')"
rel="$repo/target/release"
side="$repo/src-tauri/binaries"
for f in "$rel/rustash" "$rel/rustash-gui" "$side/rustash-rclone-$triple"; do
  [[ -x "$f" ]] || { echo "error: $f missing (see the header of this script)" >&2; exit 1; }
done
[[ -f "$side/licenses/rclone-THIRD-PARTY-NOTICES.txt" ]] || {
  echo "error: rclone notices missing; run tools/rclone-build/stage-sidecar.sh (without --no-notices)" >&2
  exit 1
}

name="rustash-$ver-$arch-linux"
stage="$(mktemp -d)"
trap 'rm -rf "$stage"' EXIT
d="$stage/$name"
install -Dm755 "$rel/rustash" "$d/bin/rustash"
install -Dm755 "$rel/rustash-gui" "$d/bin/rustash-gui"
install -Dm755 "$side/rustash-rclone-$triple" "$d/lib/rustash/rustash-rclone"
install -Dm644 "$repo/packaging/linux/rustash.desktop" "$d/share/applications/rustash.desktop"
(cd "$repo/src-tauri/icons/hicolor" && find . -type f) | while read -r f; do
  install -Dm644 "$repo/src-tauri/icons/hicolor/$f" "$d/share/icons/hicolor/$f"
done
"$rel/rustash" completions bash | install -Dm644 /dev/stdin "$d/share/bash-completion/completions/rustash"
"$rel/rustash" completions fish | install -Dm644 /dev/stdin "$d/share/fish/vendor_completions.d/rustash.fish"
"$rel/rustash" completions zsh | install -Dm644 /dev/stdin "$d/share/zsh/site-functions/_rustash"
for f in LICENSE-MIT LICENSE-APACHE; do install -Dm644 "$repo/$f" "$d/share/licenses/rustash/$f"; done
for f in rclone-COPYING.txt rclone-THIRD-PARTY-NOTICES.txt; do
  install -Dm644 "$side/licenses/$f" "$d/share/licenses/rustash/$f"
done
install -Dm644 "$repo/README.md" "$d/share/doc/rustash/README.md"
for f in user-guide.md cli.md troubleshooting.md; do
  [[ -f "$repo/docs/$f" ]] && install -Dm644 "$repo/docs/$f" "$d/share/doc/rustash/$f"
done
mkdir -p "$out"
tarball="$out/$name.tar.gz"
# Reproducible-ish: fixed owner and sorted names.
tar --sort=name --owner=0 --group=0 --numeric-owner -C "$stage" -czf "$tarball" "$name"
echo "$tarball"
sha256sum "$tarball" | tee "$tarball.sha256"
