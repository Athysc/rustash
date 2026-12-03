# Rustash

Rustash is a small desktop app for **Windows and Linux** that keeps **one-way mirror backups** of your
folders. Each folder (a *source*) mirrors to one or more *targets*: local or external drives, iCloud Drive,
Google Drive and OneDrive. Every backup can also run headless from PowerShell, bash or fish, with progress,
a summary and meaningful exit codes. Deletions go to a 30-day trash folder on the target, and a deletion limit
asks once before large deletes.

- Repository: https://github.com/Athysc/rustash
- Design and roadmap: [`implementation_plan.md`](implementation_plan.md)
- Approved UI mockup: [`mockup/`](mockup/) (open `mockup/index.html` in a browser)

## Status: Phase 4 (packaging and polish), on branch `phase-4`

Rustash backs up folders to local and mounted folders (external drives, NAS mounts), **iCloud
Drive** (through a bundled, feature-trimmed rclone helper), **OneDrive** (the `Apps/Rustash`
app folder) and **Google Drive** (`drive.file`), from the terminal or the desktop app; both
share the same config, history, locks and encrypted credential vault. Verified on Arch Linux;
Windows is untested so far. The cloud code is tested end to end against local fakes: the
Microsoft and Google services, and for iCloud the real slim rclone writing to a local folder
plus a fake of Apple's side of the sign-in. Nobody has signed in to a real account yet; the
live checks are in [`docs/phase-2-live-checks.md`](docs/phase-2-live-checks.md) and
[`docs/phase-3-live-checks.md`](docs/phase-3-live-checks.md). Google sign-in needs the client
secrets (Desktop client for the browser, "TVs and Limited Input" client for `--device-code`)
supplied at build time from git-ignored files ([`docs/oauth-runbook.md`](docs/oauth-runbook.md) §2.7).

Phase 4 adds installers and packages (Windows NSIS, AppImage, .deb, portable tarball, AUR
`rustash` / `rustash-bin`; nothing is published yet), a tray icon, system notifications, log
files, a user guide and troubleshooting page. Installing and using Rustash:
[`docs/user-guide.md`](docs/user-guide.md); problems: [`docs/troubleshooting.md`](docs/troubleshooting.md);
cutting a release: [`docs/release-checklist.md`](docs/release-checklist.md). The Windows
installer has not been built or tried on Windows yet.

| Engine (`rustash-core`) | Scan → plan → guards → one confirmation → execute. Exclusions with live preview, case/Unicode-aware planner, atomic copies, trash folder with 30-day pruning, deletion limit, empty-source guard, per-source locks, cancellation, SQLite history |
| Local backend (`rustash-backends`) | Atomic temp+rename writes, mtime and permissions kept, case-sensitivity probe, BLAKE3 for `checksum` mode |
| OneDrive / Google Drive (`rustash-backends::cloud`) | Microsoft Graph app folder (upload sessions, quickXorHash, delta listing) and Drive v3 `drive.file` (path↔id cache, resumable uploads, md5); server-side trash moves; retries with backoff and `Retry-After`; uploads resume after an interruption (SQLite); hashes verified after upload |
| iCloud Drive (`rustash-rclone`, `rustash-backends::cloud::icloud`) | Slim rclone `rcd` on loopback with random rc credentials, its config encrypted with a key from the vault, user `RCLONE_*` variables stripped, restarted if it crashes; Apple ID + password + 2FA (or SMS) sign-in, re-verify, ~30-day countdown with reminders, 412/421/expired/ADP explained; size+mtime comparison, folder tree created once, parallel transfers and trash moves, whole folders trashed in one move |
| Vault + sign-in (`rustash-vault`, `rustash-auth`) | XChaCha20-Poly1305 `vault.bin`, key in the OS keyring (Windows Credential Manager / Secret Service) and/or an Argon2id recovery passphrase, `--passphrase-command` for headless runs, encrypted export; OAuth PKCE with a loopback redirect or device code, automatic refresh, tokens only in the vault |
| `rustash` CLI | `run`, `preview`, `list`, `status`, `history`, `doctor`, `config` (comment-preserving edits), `account login/logout/status` (incl. iCloud), `vault …`, `completions`; human/json/ndjson output; exit codes 0–6, 130 (3 = sign-in needed). Guide: [`docs/cli.md`](docs/cli.md) |
| Desktop integration | Tray (status, Open, Run all, Dry run all, Quit), close-to-tray, system notifications (run finished/failed, deletion confirmation, iCloud re-verify, sign-in expired), daily log files with secrets redacted, `--log-file`, CLI `--notify`; updater wired but off until signing keys exist |
| Packaging | [`packaging/`](packaging/): AUR PKGBUILDs, `.desktop` file, tarball and CLI staging scripts; NSIS installer hooks in `src-tauri/windows/`; [`release.yml`](.github/workflows/release.yml) builds a draft release on a tag |
| Shell helpers | [`shell/`](shell/): PowerShell module, bash and fish functions |
| `rustash-gui` | Tauri 2 app on the engine: onboarding, sources with Run-all switches, local and cloud destinations, exclusion editor with live preview, run view with progress/cancel and the single deletion confirmation, dry runs, history, Accounts (sign-in in the browser, iCloud Apple ID + code dialog with re-verify, sign out, re-auth, quota) and the vault card, re-verify reminder on the dashboard, settings (light/dark/system), automation script builder; shows sources a CLI run is holding |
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
  rustash-backends/     local, OneDrive, Google Drive and iCloud Drive backends
  rustash-rclone/       rclone sidecar lifecycle, rc client, iCloud sign-in, trust countdown
  rustash-vault/        encrypted credential vault (keyring + recovery passphrase)
  rustash-auth/         OAuth PKCE loopback / device code; shipped public client IDs
  rustash-fakecloud/    test-only fakes: Microsoft identity + Graph, Google OAuth + Drive, iCloud rc
src-tauri/              binary "rustash-gui" (Tauri 2)
ui/                     frontend (Vite + TypeScript, no framework); styles copied from mockup/
mockup/                 approved clickable mockup (reference, do not edit)
tools/rclone-build/     pinned slim rclone build (local + iclouddrive only), bundle staging + notices
spike/icloud/           Phase 0 iCloud spike: harness + run instructions
shell/                  PowerShell, bash and fish helpers
packaging/              AUR PKGBUILDs (rustash, rustash-bin), .desktop file, tarball + CLI staging scripts
tools/gui-shots/        Hyprland screenshot harness (headless output, fake clouds)
tools/perf/             100k-file performance script
site/                   static website (deployed to the VPS under /rustash/)
docs/                   user guide, CLI guide, troubleshooting, release checklist, runbooks, live checks
secrets/                git-ignored: google-client-secret.txt, google-device-client-secret.txt (never committed)
.github/workflows/      ci.yml, rclone-sidecar.yml, release.yml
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

Slim rclone sidecar (needed for iCloud; development builds find it in `target/rclone-slim/`):
`tools/rclone-build/build-slim-rclone.sh` (Linux) or `.ps1` (Windows). Its tests skip without it
unless `RUSTASH_REQUIRE_RCLONE=1`. App bundle with the sidecar and its licence notices:
`tools/rclone-build/stage-sidecar.sh` then `npx tauri build --config src-tauri/tauri.bundle.conf.json`;
see [`tools/rclone-build/README.md`](tools/rclone-build/README.md). iCloud GUI screenshots against the
fake: `GUI_SHOTS=icloud tools/gui-shots/run.sh <work-dir> <out-dir>`; desktop features (Settings →
Desktop, tray, close-to-tray, recorded notifications): `GUI_SHOTS=desktop`. Release bundles with the
CLI: `packaging/stage-cli.sh` before the bundle build; tarball: `packaging/linux/make-tarball.sh`.
Performance: `python3 tools/perf/perf.py --work target/perf`.

## Licence

Licensed under either of [Apache License, Version 2.0](LICENSE-APACHE) or [MIT licence](LICENSE-MIT) at your
option. Unless you explicitly state otherwise, any contribution intentionally submitted for inclusion in Rustash
shall be dual licensed as above, without any additional terms or conditions.

The bundled iCloud sidecar is a modified (feature-trimmed) build of [rclone](https://rclone.org), which is MIT licensed.
App bundles ship its licence and the notices of every Go module linked into it
(`licenses/rclone-COPYING.txt`, `licenses/rclone-THIRD-PARTY-NOTICES.txt`).
