# Slim rclone sidecar build

Rustash ships `rustash-rclone`, a feature-trimmed rclone used only for iCloud
Drive (plan §9.4). This folder pins the upstream release and builds it.

| File | Purpose |
|---|---|
| `rclone-pin.env` | `RCLONE_TAG` + `RCLONE_COMMIT`. The scripts refuse to build if the tag no longer points at that commit |
| `slim/main.go` | Replacement `main` that imports only `backend/local`, `backend/iclouddrive` and the `rcd`, `config`, `version` commands |
| `build-slim-rclone.sh` / `.ps1` | Clone the pinned tag into `target/rclone-build/`, copy `slim/main.go` in as `./rustash/slim`, `go build` it |
| `stage-sidecar.sh` / `.ps1` | Copy the build to `src-tauri/binaries/rustash-rclone-<rust-target-triple>[.exe]` (Tauri `externalBin`) and write rclone's licence + `rclone-THIRD-PARTY-NOTICES.txt` (go-licenses) to `src-tauri/binaries/licenses/` |

## How the trimming works

Upstream `rclone.go` blank-imports `backend/all` and `cmd/all`; each backend and
command registers itself in an `init()` function. Building a different `main`
package inside the same module that imports only the packages we need links
nothing else. The rc endpoints Rustash uses (`config/*`, `operations/*`,
`core/*`, `job/*`) are registered by core packages those imports already pull in.

Build flags match upstream release builds: `CGO_ENABLED=0 go build -trimpath -ldflags "-s -X .../fs.Version=<tag>-rustash-slim"`.

## Usage

```sh
tools/rclone-build/build-slim-rclone.sh                       # host OS/arch
tools/rclone-build/build-slim-rclone.sh --full                # also build full rclone, print size ratio
tools/rclone-build/build-slim-rclone.sh --target windows-amd64
```

```powershell
.\tools\rclone-build\build-slim-rclone.ps1 -Full
```

Output: `target/rclone-slim/rustash-rclone-<goos>-<goarch>[.exe]`.

## Bumping rclone

1. Pick the new tag; get its commit: `git ls-remote https://github.com/rclone/rclone.git 'refs/tags/vX.Y.Z^{}'`.
2. Update both lines in `rclone-pin.env`. Check `go.mod`'s `go` line against `mise.toml`.
3. Build, run `cargo run -p rustash-icloud-spike -- selftest`, and the live `run` before releasing.

## Where Rustash finds it

`rustash-rclone` crate, `locate.rs`, in order: `RUSTASH_RCLONE` (authoritative
when set), `rustash-rclone[.exe]` next to the running executable (installed
app: Tauri puts the `externalBin` there without the triple suffix; CLI
installs put it next to `rustash`), `../lib/rustash/`, then
`target/rclone-slim/rustash-rclone-<os>-<arch>` above the executable (dev
builds). `rustash doctor` prints which one is used.

## App bundle

```sh
tools/rclone-build/build-slim-rclone.sh
go install github.com/google/go-licenses/v2@latest
tools/rclone-build/stage-sidecar.sh
npx tauri build --config src-tauri/tauri.bundle.conf.json            # or --bundles deb / nsis
```

The sidecar is wired in by the separate `src-tauri/tauri.bundle.conf.json`
(not `tauri.conf.json`), so `cargo build` and `tauri dev` keep working
without a staged binary. The bundle carries `licenses/rclone-COPYING.txt`,
`licenses/rclone-THIRD-PARTY-NOTICES.txt` (every Go module linked into the
slim build plus the Go runtime) and Rustash's own licences.
`.github/workflows/rclone-sidecar.yml` builds, stages, bundles (deb on Linux,
NSIS on Windows) and checks the sidecar is inside; `ci.yml` builds the sidecar
and runs the sidecar tests with `RUSTASH_REQUIRE_RCLONE=1`.

## Tests

`crates/rustash-rclone/tests/sidecar.rs`, `crates/rustash-backends/tests/icloud.rs`
and `crates/rustash-cli/tests/icloud.rs` use the built binary (local backend
standing in for iCloud; the Apple side of sign-in is played by
`rustash-fakecloud icloud`). They skip when it is missing unless
`RUSTASH_REQUIRE_RCLONE=1`.
