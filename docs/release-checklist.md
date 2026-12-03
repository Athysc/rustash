# Release checklist: cutting v0.1.0 (Athy)

Everything in the repository is ready to build a release, but several steps need a person, real
accounts, a Windows machine or publishing rights. Work through this list in order. Steps marked
**(external)** change something outside the repository. Nothing here has been done yet.

Estimated time: half a day spread over a few days (Google verification has its own lead time).

## 1. Merge the phase branches

The work is on local branches `phase-1` → `phase-1b` → `phase-2` → `phase-3` → `phase-4`, each
built on the previous one. Review, then fast-forward or merge `phase-4` into `main` and push.
CI (`ci.yml`, `rclone-sidecar.yml`) must be green on `main`, **including the Windows jobs**: they
have never run for Phases 2–4.

## 2. Live checks from Phases 2 and 3

Follow [`phase-2-live-checks.md`](phase-2-live-checks.md) and
[`phase-3-live-checks.md`](phase-3-live-checks.md) with your own accounts (test folders first).
New in Phase 4 to check at the same time:

- [ ] Google **browser** sign-in with the new Desktop client (`515114636516-douq9b1…`).
- [ ] Google **device-code** sign-in with the TVs client (`515114636516-qsklua0f…`):
      `rustash account login gdrive --device-code`; then a `run` must **not** re-upload what the
      browser sign-in uploaded (both clients are in one project; phase-2 checks §3 step 6).
      A refresh the next day must work (device client secret).
- [ ] OneDrive browser + device code, revocation → exit 3 + "sign in again" **notification**.
- [ ] iCloud sign-in, a run, re-verify; with the sign-in aged ≥ 25 days the dashboard banner
      **and** a system notification appear (window in the background).
- [ ] `rustash run --notify` shows a notification on your desktop (mako on Hyprland).
- [ ] Tray icon shows in Waybar (needs the `tray` module); *Run all* from the tray opens the window
      and runs; *Quit* quits.
- [ ] Log files appear in `~/.local/share/rustash/logs`; grep them for your tokens/passwords:
      `grep -riE 'ya29\.|GOCSPX-|refresh_token=[^[]' ~/.local/share/rustash/logs` prints nothing.

## 3. Google OAuth consent screen: production **(external)**

Testing-mode refresh tokens expire after **7 days** and only listed test users can sign in, so the
release needs the app *In production*:

- [ ] Site deployed and checked ([`site-deploy.md`](site-deploy.md) §5).
- [ ] Brand verification submitted and approved ([`oauth-runbook.md`](oauth-runbook.md) §2.6).
- [ ] Audience → **Publish app**.
- [ ] Both clients (Desktop + TVs) belong to this project; never delete or replace them after
      release (`drive.file` visibility, runbook §2.5).

## 4. Windows test (on a real Windows 10 or 11 PC) **(external machine)**

Build or download the NSIS installer from a CI run of `release.yml` (step 6 creates a draft; you
can also run the workflow with *Run workflow* on an existing tag) and check:

- [ ] SmartScreen shows *More info → Run anyway*; the installer runs without admin rights.
- [ ] Installed: `rustash-gui.exe`, `rustash.exe`, `rustash-rclone.exe`, `licenses\…`;
      Start menu entry.
- [ ] New PowerShell: `rustash --version` works (user PATH updated by the installer hook,
      `src-tauri/windows/installer-hooks.nsh`, never compiled before this release).
- [ ] `rustash doctor` finds the iCloud helper.
- [ ] A local backup, a cloud sign-in in the browser, the Windows Credential Manager entry
      `dev.rustash.vault`.
- [ ] A toast notification after a run with the window in the background; tray icon in the
      notification area (white glyph on the dark taskbar); close-to-tray.
- [ ] Task Scheduler example from the user guide runs and exits 0.
- [ ] Uninstall from *Installed apps*: files gone, PATH entry removed, settings kept in AppData.
- [ ] Long-path and read-only file cases from the Phase 1 notes (Windows CI covers the unit tests).

## 5. Updater signing keys (Windows + AppImage self-update) **(external, optional for v0.1.0)**

The self-updater is wired up but **off** until you create a key pair. Without it, Windows users
update by running the new installer, which is fine for v0.1.0. To turn it on:

1. On your own machine (never in CI, never committed):
   ```sh
   npx tauri signer generate -w ~/.tauri/rustash-updater.key
   ```
   Choose a strong password. Store the private key file and its password in your password
   manager. Losing it means existing installs can never update automatically again.
2. GitHub → repository → *Settings → Secrets and variables → Actions*:
   - Secret `TAURI_SIGNING_PRIVATE_KEY` = the **contents** of `rustash-updater.key`
   - Secret `TAURI_SIGNING_PRIVATE_KEY_PASSWORD` = its password
   - **Variable** (not secret) `TAURI_UPDATER_PUBKEY` = the contents of `rustash-updater.key.pub`
3. Nothing else changes in the repository: `release.yml` then builds with
   `--features updater --config src-tauri/tauri.updater.conf.json`, signs the NSIS installer and
   the AppImage, and attaches `latest.json`. The app checks
   `https://github.com/Athysc/rustash/releases/latest/download/latest.json` (*Settings → About →
   Check for updates*, shown only in Windows/AppImage builds that have the updater).
4. Test once: install vN, publish vN+1, *Check for updates* → installs and restarts.

AUR packages never include the updater (pacman updates them).

## 6. Tag and build **(external)**

1. Make sure the version is right everywhere (`Cargo.toml` workspace version and
   `src-tauri/tauri.conf.json` `version`; the workflow refuses a mismatch) and that `Cargo.lock` is
   committed.
2. Repository secrets `RUSTASH_GOOGLE_CLIENT_SECRET` and `RUSTASH_GOOGLE_DEVICE_CLIENT_SECRET` are
   set (the workflow fails without the first).
3. Tag and push:
   ```sh
   git tag -a v0.1.0 -m "Rustash 0.1.0"
   git push origin v0.1.0
   ```
4. `release.yml` builds Windows (NSIS) and Linux (AppImage, .deb, portable tarball), and creates a
   **draft** release with `SHA256SUMS.txt` (and `latest.json` if step 5 was done). Its `aur` job
   uploads an artifact `aur-v0.1.0` with both PKGBUILDs and `.SRCINFO` files with the real
   version and checksums.
5. Download the artifacts, smoke-test them (AppImage on Arch, the installer on Windows, step 4),
   write release notes, then **Publish** the draft.

## 7. AUR **(external)**

Needs an AUR account with your SSH key.

```sh
# once per package
git clone ssh://aur@aur.archlinux.org/rustash-bin.git aur-rustash-bin
git clone ssh://aur@aur.archlinux.org/rustash.git aur-rustash
```
Copy `PKGBUILD` and `.SRCINFO` from the `aur-v0.1.0` artifact (or from `packaging/aur/` after
updating `pkgver`/checksums yourself), then in each clone:
```sh
makepkg -si          # build and install locally once
namcap PKGBUILD *.pkg.tar.zst
git add PKGBUILD .SRCINFO && git commit -m "0.1.0" && git push
```
The source package `rustash` cannot embed the Google client secrets (they are not in the source
tarball); its PKGBUILD header explains how a user can supply them. `rustash-bin` uses the release
tarball, which has them.

## 8. Website **(external)**

- [ ] Update `site/` (download links to the release page, version, install notes: SmartScreen,
      AUR, AppImage) and redeploy to the VPS ([`site-deploy.md`](site-deploy.md)).
- [ ] Privacy policy still matches: local log files (no tokens), notifications, scopes unchanged.

## 9. After release

- [ ] Announce / share the link.
- [ ] Watch the issue tracker for SmartScreen/antivirus reports and Apple sign-in changes.
- [ ] Bump the version on `main` for the next cycle.
