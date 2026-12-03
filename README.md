# Rustash

Rustash is a small desktop app for **Windows and Linux** that keeps **one-way mirror backups** of your
folders. Each folder (a *source*) mirrors to one or more *targets*: local or external drives, iCloud Drive,
Google Drive and OneDrive. Every backup can also run headless from PowerShell, bash or fish, with progress,
a summary and meaningful exit codes. Deletions go to a 30-day trash folder on the target, and a deletion limit
asks once before large deletes.

- Repository: https://github.com/Athysc/rustash
- Design and roadmap: [`implementation_plan.md`](implementation_plan.md)
- Approved UI mockup: [`mockup/`](mockup/) (open `mockup/index.html` in a browser)

## Status: Phase 0 (scaffold and iCloud spike)

Nothing backs up files yet. What exists:

| Area | State |
|---|---|
| Cargo workspace | Builds on Linux; CI configured for Linux, Windows and an Arch container |
| `rustash-core` | `config.toml` schema with validation (tested against the plan's sample), exit-code model, per-OS paths |
| `rustash` CLI | Full planned command surface in `--help`. Working: `--version`, `config path`, `config validate`, `completions`. Everything else exits 2 with "not implemented yet (planned for Phase N)" |
| `rustash-gui` | Tauri 2 + Vite + TypeScript. Shows the approved shell (sidebar + empty dashboard, light/dark from the system) |
| iCloud spike | Slim rclone build (18.5 MiB vs 81.8 MiB full) and a harness for the live Apple ID + 2FA test: [`spike/icloud/README.md`](spike/icloud/README.md) |
| Website | `site/`: homepage, privacy policy, terms, served at <https://static.scdevspace.com/rustash/> from Athy's VPS ([`docs/site-deploy.md`](docs/site-deploy.md)) |
| OAuth | Registration steps: [`docs/oauth-runbook.md`](docs/oauth-runbook.md) |

## Repository layout

```
Cargo.toml              workspace (members below), shared lints
crates/
  rustash-core/         engine: config, model, exit codes, paths (planner etc. in Phase 1)
  rustash-cli/          binary "rustash"
  rustash-backends/     local / OneDrive / Google Drive / iCloud backends (Phase 1-3, empty now)
  rustash-rclone/       rclone sidecar lifecycle + rc client (Phase 3, empty now)
  rustash-vault/        encrypted credential vault (Phase 2, empty now)
  rustash-auth/         OAuth PKCE / device code; shipped client IDs (Phase 2)
src-tauri/              binary "rustash-gui" (Tauri 2)
ui/                     frontend (Vite + TypeScript, no framework); styles copied from mockup/
mockup/                 approved clickable mockup (reference, do not edit)
tools/rclone-build/     pinned slim rclone build (local + iclouddrive only)
spike/icloud/           Phase 0 iCloud spike: harness + run instructions
site/                   static website (deployed to the VPS under /rustash/)
docs/                   runbooks (OAuth registration, site deploy)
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
```

Run:

```sh
cargo run -p rustash-cli -- --help       # the CLI (binary name: rustash)
cargo run -p rustash-cli -- config validate --config crates/rustash-core/fixtures/plan_sample_config.toml
npm run tauri dev                        # the desktop app with hot reload
npx tauri build --no-bundle              # release GUI binary in target/release/rustash-gui
```

On Wayland with NVIDIA, if the window is blank, try `WEBKIT_DISABLE_DMABUF_RENDERER=1 npm run tauri dev`.

Slim rclone sidecar: `tools/rclone-build/build-slim-rclone.sh` (Linux) or `.ps1` (Windows); see
[`tools/rclone-build/README.md`](tools/rclone-build/README.md).

## Licence

Licensed under either of [Apache License, Version 2.0](LICENSE-APACHE) or [MIT licence](LICENSE-MIT) at your
option. Unless you explicitly state otherwise, any contribution intentionally submitted for inclusion in Rustash
shall be dual licensed as above, without any additional terms or conditions.

The bundled iCloud sidecar is a modified (feature-trimmed) build of [rclone](https://rclone.org), which is MIT licensed.
