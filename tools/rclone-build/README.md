# Slim rclone sidecar build

Rustash ships `rustash-rclone`, a feature-trimmed rclone used only for iCloud
Drive (plan §9.4). This folder pins the upstream release and builds it.

| File | Purpose |
|---|---|
| `rclone-pin.env` | `RCLONE_TAG` + `RCLONE_COMMIT`. The scripts refuse to build if the tag no longer points at that commit |
| `slim/main.go` | Replacement `main` that imports only `backend/local`, `backend/iclouddrive` and the `rcd`, `config`, `version` commands |
| `build-slim-rclone.sh` / `.ps1` | Clone the pinned tag into `target/rclone-build/`, copy `slim/main.go` in as `./rustash/slim`, `go build` it |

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

TODO(phase-3): Tauri `externalBin` naming (`rustash-rclone-<target-triple>`), THIRD-PARTY-NOTICES from `go-licenses`.
