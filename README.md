# Rustash

Rustash is a small desktop app for **Windows and Linux** that keeps **one-way mirror backups** of your
folders. Each folder (a *source*) mirrors to one or more *targets*: local or external drives, iCloud Drive,
Google Drive and OneDrive. Every backup can also run headless from PowerShell, bash or fish, with progress,
a summary and meaningful exit codes. Deletions go to a 30-day trash folder on the target, and a deletion limit
asks once before large deletes.

- Repository: https://github.com/Athysc/rustash
- Design and roadmap: [`implementation_plan.md`](implementation_plan.md)
- Approved UI mockup: [`mockup/`](mockup/) (open `mockup/index.html` in a browser)

## Status: Phase 1b (engine, CLI and desktop app; local targets)

Rustash backs up folders to local and mounted folders (external drives, NAS mounts) from the
terminal or the desktop app; both share the same config, history and locks. Cloud targets are
accepted in the config but skipped until Phase 2 (OneDrive, Google Drive) and Phase 3 (iCloud
Drive). The app is verified on Arch Linux; Windows is untested so far.

| Area | State |
|---|---|
| Engine (`rustash-core`) | Scan → plan → guards → one confirmation → execute. Exclusions with live preview, case/Unicode-aware planner, atomic copies, trash folder with 30-day pruning, deletion limit, empty-source guard, per-source locks, cancellation, SQLite history |
| Local backend (`rustash-backends`) | Atomic temp+rename writes, mtime and permissions kept, case-sensitivity probe, BLAKE3 for `checksum` mode |
| `rustash` CLI | `run`, `preview`, `list`, `status`, `history`, `doctor`, `config` (comment-preserving edits), `completions`; human/json/ndjson output; exit codes 0–6, 130. Guide: [`docs/cli.md`](docs/cli.md) |
| Shell helpers | [`shell/`](shell/): PowerShell module, bash and fish functions |
| `rustash-gui` | Tauri 2 app on the engine: onboarding, sources with Run-all switches, local destinations, exclusion editor with live preview, run view with progress/cancel and the single deletion confirmation, dry runs, history, settings (light/dark/system), automation script builder; shows sources a CLI run is holding |
| iCloud spike | GO on Arch (D13): [`spike/icloud/README.md`](spike/icloud/README.md) |
| Website | [`site/`](site/README.md): homepage, privacy policy, terms, served at <https://static.scdevspace.com/rustash/> from Athy's VPS ([`docs/site-deploy.md`](docs/site-deploy.md)) |
| OAuth | Registration steps: [`docs/oauth-runbook.md`](docs/oauth-runbook.md) |

Quick start (Linux; see [`docs/cli.md`](docs/cli.md) for Windows and scheduling):

```sh
cargo build --release -p rustash-cli          # target/release/rustash
rustash config init
rustash config add-source Documents ~/Documents
rustash config add-target Documents /run/media/$USER/Backup/Documents
rustash run --dry-run && rustash run
```

## Repository layout

```
Cargo.toml              workspace (members below), shared lints
crates/
  rustash-core/         engine: config, exclusions, scanner, planner, guards, executor, state
  rustash-cli/          binary "rustash"
  rustash-backends/     local backend (Phase 1); OneDrive / Google Drive / iCloud later
  rustash-rclone/       rclone sidecar lifecycle + rc client (Phase 3, empty now)
  rustash-vault/        encrypted credential vault (Phase 2, empty now)
  rustash-auth/         OAuth PKCE / device code; shipped client IDs (Phase 2)
src-tauri/              binary "rustash-gui" (Tauri 2)
ui/                     frontend (Vite + TypeScript, no framework); styles copied from mockup/
mockup/                 approved clickable mockup (reference, do not edit)
tools/rclone-build/     pinned slim rclone build (local + iclouddrive only)
spike/icloud/           Phase 0 iCloud spike: harness + run instructions
shell/                  PowerShell, bash and fish helpers
site/                   static website (deployed to the VPS under /rustash/)
docs/                   CLI guide, runbooks (OAuth registration, site deploy)
.github/workflows/      ci.yml, rclone-sidecar.yml
```

## Building

Toolchains: Rust 1.98 (pinned in `rust-toolchain.toml`, rustup installs it), Node 26 + npm, Go 1.27 for the
rclone sidecar (`mise.toml` pins Node and Go).

**Linux system libraries** for the GUI (Arch):
`sudo pacman -S --needed webkit2gtk-4.1 base-devel librsvg libayatana-appindicator`
(Ubuntu/Debian: `libwebkit2gtk-4.1-dev libayatana-appindicator3-dev librsvg2-dev libxdo-dev`).
Windows needs the MSVC build tools; WebView2 is preinstalled on Windows 11.

```sh
npm ci                                   # frontend dependencies (Vite, TypeScript, Tauri CLI)
cargo build --workspace                  # CLI, GUI, spike harness, libraries
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo fmt --all --check
npm test                                 # frontend unit tests (vitest)
```

Run:

```sh
cargo run -p rustash-cli -- --help       # the CLI (binary name: rustash)
cargo run -p rustash-cli -- config validate --config crates/rustash-core/fixtures/plan_sample_config.toml
cargo run -p rustash-cli -- run --dry-run  # uses ~/.config/rustash/config.toml
npm run tauri dev                        # the desktop app with hot reload
npx tauri build --no-bundle              # release GUI binary in target/release/rustash-gui
```

GUI screenshots and an end-to-end GUI backup on Hyprland: `tools/gui-shots/run.sh <work-dir> <out-dir>`
(debug build; it uses a private headless output and an isolated config).

On Wayland with NVIDIA, if the window is blank, try `WEBKIT_DISABLE_DMABUF_RENDERER=1 npm run tauri dev`.

Slim rclone sidecar: `tools/rclone-build/build-slim-rclone.sh` (Linux) or `.ps1` (Windows); see
[`tools/rclone-build/README.md`](tools/rclone-build/README.md).

## Licence

Licensed under either of [Apache License, Version 2.0](LICENSE-APACHE) or [MIT licence](LICENSE-MIT) at your
option. Unless you explicitly state otherwise, any contribution intentionally submitted for inclusion in Rustash
shall be dual licensed as above, without any additional terms or conditions.

The bundled iCloud sidecar is a modified (feature-trimmed) build of [rclone](https://rclone.org), which is MIT licensed.
