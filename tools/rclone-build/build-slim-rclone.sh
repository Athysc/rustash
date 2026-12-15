#!/usr/bin/env bash
# Build the slim rclone sidecar (local + iclouddrive backends only) from the
# pinned upstream tag. See README.md in this folder and plan §9.4.
#
# Usage: tools/rclone-build/build-slim-rclone.sh [--target GOOS-GOARCH] [--full] [--out-dir DIR]
#   --target   cross-compile, e.g. windows-amd64 or linux-amd64 (default: host)
#   --full     also build upstream's full rclone from the same tag with the same
#              flags, for a size comparison
#   --out-dir  where binaries go (default: <repo>/target/rclone-slim)
#
# Needs: git, go (version per rclone's go.mod), network access on first run.
set -euo pipefail

here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
repo="$(cd "$here/../.." && pwd)"
# shellcheck source=rclone-pin.env
source "$here/rclone-pin.env"

target=""
full=0
out_dir="$repo/target/rclone-slim"
while [[ $# -gt 0 ]]; do
  case "$1" in
    --target) target="$2"; shift 2 ;;
    --full) full=1; shift ;;
    --out-dir) out_dir="$2"; shift 2 ;;
    -h|--help) sed -n '2,13p' "${BASH_SOURCE[0]}"; exit 0 ;;
    *) echo "unknown argument: $1" >&2; exit 2 ;;
  esac
done

# A stale GOROOT (e.g. left by a version manager) pointing at a different Go
# than the `go` on PATH makes every package fail with "version X does not match
# go tool version Y". Catch that early with a clear message.
goroot_go="$(go env GOROOT)/bin/go"
if [[ -x "$goroot_go" ]] && [[ "$("$goroot_go" env GOVERSION)" != "$(go env GOVERSION)" ]]; then
  echo "error: 'go' on PATH is $(go env GOVERSION) but GOROOT=$(go env GOROOT) is $("$goroot_go" env GOVERSION)." >&2
  echo "       Put \$GOROOT/bin first on PATH, or unset GOROOT." >&2
  exit 1
fi

if [[ -n "$target" ]]; then
  export GOOS="${target%-*}" GOARCH="${target#*-}"
fi
goos="$(go env GOOS)"; goarch="$(go env GOARCH)"
ext=""; [[ "$goos" == "windows" ]] && ext=".exe"

src="$repo/target/rclone-build/rclone-$RCLONE_TAG"
# Read HEAD from the clone's own .git only: "git -C" would walk up to the
# Rustash repo if the clone is broken (e.g. a partial CI cache restore).
src_head() { git --git-dir="$src/.git" rev-parse --verify --quiet HEAD 2>/dev/null; }
if ! src_head >/dev/null; then
  rm -rf "$src"
  mkdir -p "$(dirname "$src")"
  # Fetch the pinned commit itself: a shallow clone of the annotated tag works
  # too, but git then warns "refs/tags/... is not a commit!".
  git init --quiet "$src"
  git -C "$src" fetch --quiet --depth 1 https://github.com/rclone/rclone.git "$RCLONE_COMMIT"
  git -C "$src" -c advice.detachedHead=false checkout --quiet FETCH_HEAD
fi
actual="$(src_head)"
if [[ "$actual" != "$RCLONE_COMMIT" ]]; then
  echo "error: $RCLONE_TAG resolved to $actual, expected $RCLONE_COMMIT (pin mismatch)" >&2
  exit 1
fi

mkdir -p "$src/rustash/slim" "$out_dir"
cp "$here/slim/main.go" "$src/rustash/slim/main.go"

export CGO_ENABLED=0
ldflags_base="-s -X github.com/rclone/rclone/fs.Version"

slim_out="$out_dir/rustash-rclone-$goos-$goarch$ext"
echo "Building slim rclone $RCLONE_TAG for $goos/$goarch ..."
(cd "$src" && go build -trimpath -ldflags "$ldflags_base=$RCLONE_TAG-rustash-slim" -o "$slim_out" ./rustash/slim)

size() { stat -c %s "$1" 2>/dev/null || stat -f %z "$1"; }
mib() { awk -v b="$1" 'BEGIN { printf "%.1f MiB", b / 1048576 }'; }

slim_size="$(size "$slim_out")"
echo "slim: $slim_out  $slim_size bytes ($(mib "$slim_size"))"

if [[ "$full" == 1 ]]; then
  full_out="$out_dir/rclone-full-$goos-$goarch$ext"
  echo "Building full rclone $RCLONE_TAG for $goos/$goarch (comparison only) ..."
  (cd "$src" && go build -trimpath -ldflags "$ldflags_base=$RCLONE_TAG" -o "$full_out" .)
  full_size="$(size "$full_out")"
  echo "full: $full_out  $full_size bytes ($(mib "$full_size"))"
  awk -v s="$slim_size" -v f="$full_size" 'BEGIN { printf "slim is %.0f%% of full\n", 100 * s / f }'
fi
