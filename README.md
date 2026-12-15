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
| Packaging | [`packaging/`](packaging/): AUR PKGBUILDs, local Arch PKGBUILD template, `.desktop` file, tarball and CLI staging scripts; NSIS installer hooks in `src-tauri/windows/`; one-shot local Linux release ([`scripts/release-linux.sh`](scripts/release-linux.sh)); GitHub Actions: [`release-artifacts.yml`](.github/workflows/release-artifacts.yml) builds Windows and Linux artifacts on demand, [`release.yml`](.github/workflows/release.yml) builds a draft release on a tag |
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
packaging/              AUR PKGBUILDs (rustash, rustash-bin), local Arch PKGBUILD template, .desktop file, tarball + CLI staging scripts
scripts/                local Linux release: release-linux.sh (verify → build → package → makepkg), package-linux.sh
tools/gui-shots/        Hyprland screenshot harness (headless output, fake clouds)
tools/perf/             100k-file performance script
site/                   static website (deployed to the VPS under /rustash/)
docs/                   user guide, CLI guide, troubleshooting, release checklist, runbooks, live checks
secrets/                git-ignored: google-client-secret.txt, google-device-client-secret.txt (never committed)
.github/workflows/      ci.yml, rclone-sidecar.yml, installer-check.yml, release-artifacts.yml, release.yml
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
Desktop, tray, close-to-tray, recorded notifications): `GUI_SHOTS=desktop`. Dashboard source order (drag and keyboard) and changing a destination folder: `GUI_SHOTS=order`. Release bundles with the
CLI: `packaging/stage-cli.sh` before the bundle build; tarball: `packaging/linux/make-tarball.sh`.
Performance: `python3 tools/perf/perf.py --work target/perf`.

## Build, package and install on Arch Linux / Omarchy

Nothing is on the AUR yet and there is no `v0.1.0` tag, so `paru -S rustash` does not work yet.
Until it does, build a pacman package from your checkout. The build writes a
portable tarball, its checksum, an artifact manifest and a generated `PKGBUILD` to `release/`,
and `makepkg -si` installs from there. pacman tracks every installed file, so `pacman -R` removes
them all. To skip the local build, download the `rustash-linux` artifact from GitHub Actions
instead ([below](#windows-and-linux-builds-on-github-actions)) and run `makepkg -si` in it.

**1. Install the tools and libraries (once).** Omarchy already ships `mise`, so
`mise install` in the repo gets the pinned Node and Go:

```sh
sudo pacman -S --needed base-devel git rustup webkit2gtk-4.1 librsvg libayatana-appindicator gnome-keyring
rustup default stable                    # skip if rustup is already installed; rust-toolchain.toml pins the version
mise install                             # Node 26 + Go 1.27 (or: sudo pacman -S nodejs npm go)
go install github.com/google/go-licenses/v2@latest   # rclone licence notices for the package
```

`go-licenses` is installed per Go version under mise. After mise updates Go, `stage-sidecar.sh`
reinstalls it automatically for the new version (or run the `go install` line again).

**2. Optional: Google Drive client secrets.** Put the Desktop and "TVs and Limited Input" secrets
on the first line of `secrets/google-client-secret.txt` and `secrets/google-device-client-secret.txt`,
or export `RUSTASH_GOOGLE_CLIENT_SECRET` / `RUSTASH_GOOGLE_DEVICE_CLIENT_SECRET`. Without them
the build still works, but Google Drive shows "not configured in this build". OneDrive and iCloud
work either way.

**3. Build and install in one go:**

```sh
scripts/release-linux.sh                 # or: npm run release:linux
```

It runs these steps, which you can also run one at a time:

```sh
npm ci
npm run release:verify      # versions agree (Cargo.toml, tauri.conf.json, package.json), typecheck, tests
npm run release:clean       # remove release/
npm run build:linux         # slim rclone + licence notices, release GUI and CLI
npm run package:linux:tar   # release/: tarball, .sha256, artifact-manifest.json, PKGBUILD
cd release && makepkg -si   # build rustash-bin-<version>-1-x86_64.pkg.tar.zst and install it
```

`scripts/release-linux.sh --no-install` stops before `makepkg`. The generated `PKGBUILD`
(from `packaging/arch/PKGBUILD.template`) pins the exact local tarball by its SHA-256, so keep the
two files together. If you rebuild the tarball, run `npm run package:linux:tar` again to get a
matching `PKGBUILD`.

This installs `/usr/bin/rustash-gui` (the app), `/usr/bin/rustash` (the CLI),
`/usr/lib/rustash/rustash-rclone` (the iCloud helper), the `.desktop` entry and icons, and
bash/fish/zsh completions. You can copy the `.pkg.tar.zst` in `release/` to another Arch machine
and install it there with `sudo pacman -U rustash-bin-*.pkg.tar.zst`.

To upgrade, bump `version` in `Cargo.toml`, `src-tauri/tauri.conf.json` and `package.json`
(`release:verify` checks they match), then run `scripts/release-linux.sh` again. To reinstall the same
version, `cd release && makepkg -sif`. To uninstall: `sudo pacman -R rustash-bin`. Your config, history and vault in
`~/.config/rustash` and `~/.local/share/rustash` stay.

**Building from source with makepkg instead.** `packaging/aur/rustash/PKGBUILD` builds
everything inside makepkg, but it downloads the `v$pkgver` tag from GitHub. Once that tag is
pushed, run `cd packaging/aur/rustash && makepkg -si`.

**On Omarchy (Hyprland):**

- Launch it from the app launcher (<kbd>Super</kbd>+<kbd>Space</kbd> → *Rustash*) or run
  `rustash-gui`. If it does not show up in the launcher straight away, log out and back in.
- The vault is unlocked through the Secret Service keyring. Omarchy uses `gnome-keyring`; check it
  is running with `busctl --user list | grep secrets`. If it is not running, Rustash asks for the
  recovery passphrase instead ([troubleshooting](docs/troubleshooting.md#the-vault-and-the-keyring)).
- The tray icon appears in the tray on the Omarchy bar. Closing the window keeps Rustash in the tray when
  close-to-tray is on (*Settings → Desktop*).
- If the window is blank (NVIDIA on Wayland), start it with `WEBKIT_DISABLE_DMABUF_RENDERER=1 rustash-gui`.
  To make that permanent, add `hl.env("WEBKIT_DISABLE_DMABUF_RENDERER", "1")` to `~/.config/hypr/hyprland.lua`
  (older Omarchy with `.conf` files: `env = WEBKIT_DISABLE_DMABUF_RENDERER,1`).
- Scheduled headless backups: see [`docs/cli.md`](docs/cli.md) (systemd user timers) and use
  `--passphrase-command` when the keyring is locked.

**Publishing to the AUR** (after a GitHub release exists): [`docs/release-checklist.md`](docs/release-checklist.md) §7.

## Windows and Linux builds on GitHub Actions

| Workflow | When it runs | What it produces |
|---|---|---|
| [`ci.yml`](.github/workflows/ci.yml) | every push to `main`, manual | fmt, clippy and tests on Linux and Windows, plus an Arch Linux container build with a PKGBUILD check |
| [`release-artifacts.yml`](.github/workflows/release-artifacts.yml) | manual, on any branch | **`rustash-windows`**: NSIS installer + `SHA256SUMS-windows.txt`. **`rustash-linux`**: the same `release/` folder as the local build (tarball, `.sha256`, `artifact-manifest.json`, `PKGBUILD`) plus the AppImage and `.deb`. Nothing is published |
| [`release.yml`](.github/workflows/release.yml) | push of a `v*` tag, or manual with a tag | the same builds attached to a **draft** GitHub release, plus ready-to-push AUR files |
| [`installer-check.yml`](.github/workflows/installer-check.yml) | manual, `ci-fixes-*` branches | silently installs and uninstalls the Windows installer on the runner |
| [`rclone-sidecar.yml`](.github/workflows/rclone-sidecar.yml) | changes to the sidecar | slim rclone size, harness self-test, bundle check |

**One-time setup.** Add the Google client secrets as repository secrets. Without them the builds still
work, but Google Drive sign-in is off. `release.yml` requires the first one:

```sh
gh secret set RUSTASH_GOOGLE_CLIENT_SECRET < secrets/google-client-secret.txt
gh secret set RUSTASH_GOOGLE_DEVICE_CLIENT_SECRET < secrets/google-device-client-secret.txt
```

The optional updater signing keys are in [`docs/release-checklist.md`](docs/release-checklist.md) §5.

**Build artifacts for review** (like a local build, but on GitHub's Windows and Ubuntu 22.04 runners):

```sh
gh workflow run release-artifacts.yml --ref main          # or: Actions → "Build reviewed release artifacts" → Run workflow
gh run watch                                              # pick the run; takes ~20–30 min
gh run download --name rustash-linux --dir ~/Downloads/rustash-linux
gh run download --name rustash-windows --dir ~/Downloads/rustash-windows
```

Install the Linux build on Arch / Omarchy: `cd ~/Downloads/rustash-linux && makepkg -si`. The
`PKGBUILD` is pinned to the tarball next to it. On Windows, run `Rustash_<version>_x64-setup.exe`
(SmartScreen: *More info* → *Run anyway*, see the [user guide](docs/user-guide.md#install-on-windows)).
Workflow artifacts expire after 90 days.

**Cut a release.** Bump the version in `Cargo.toml`, `src-tauri/tauri.conf.json` and `package.json`,
commit, then `git tag v0.1.0 && git push origin v0.1.0`. `release.yml` builds everything into a
draft release that you review and publish by hand ([`docs/release-checklist.md`](docs/release-checklist.md)).

## Licence

Licensed under either of [Apache License, Version 2.0](LICENSE-APACHE) or [MIT licence](LICENSE-MIT) at your
option. Unless you explicitly state otherwise, any contribution intentionally submitted for inclusion in Rustash
shall be dual licensed as above, without any additional terms or conditions.

The bundled iCloud sidecar is a modified (feature-trimmed) build of [rclone](https://rclone.org), which is MIT licensed.
App bundles ship its licence and the notices of every Go module linked into it
(`licenses/rclone-COPYING.txt`, `licenses/rclone-THIRD-PARTY-NOTICES.txt`).
