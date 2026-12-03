# Phase 3: live checks (Athy)

Phase 3 is tested automatically with the **real slim rclone sidecar** against a local folder
standing in for iCloud Drive, and with a **fake rclone rc server** that plays Apple's side of
the sign-in (2FA, SMS, re-verify, and the 412 / 421 / expired-trust / ADP failures):
`crates/rustash-fakecloud/src/icloud.rs`. Nobody has signed in to a real Apple ID yet. These
steps need you, your Apple ID, a trusted device and about 45 minutes (more if the first upload
is large). Do them on a test folder first, not on real data.

For each step: what you run, what you should see, what to report if it differs.

## 0. Prepare

1. Apple ID settings (iPhone: **Settings → [your name] → iCloud**; Mac: **System Settings →
   [your name] → iCloud**):
   - **Advanced Data Protection: OFF.** With ADP on, Apple waits for a device approval that
     rclone cannot give and sign-in times out (Rustash says so; see step 7).
   - **Access iCloud Data on the Web: ON.**
   - Have a trusted device (iPhone, iPad or Mac) next to you for the 6-digit code.
2. Build the sidecar and Rustash (Linux; Windows is in step 9):
   ```sh
   tools/rclone-build/build-slim-rclone.sh          # target/rclone-slim/rustash-rclone-linux-amd64
   cargo build -p rustash-cli && npx tauri build --debug --no-bundle
   target/debug/rustash doctor                       # "iCloud helper (rclone)" must be ✔ with that path
   ```
3. A throwaway source and private config/state:
   ```sh
   mkdir -p ~/rustash-live/src/sub/gone && cd ~/rustash-live
   echo hello > src/a.txt; echo odd > "src/it's #1 ü.txt"; echo bye > src/sub/gone/c.txt
   head -c 30000000 /dev/urandom > src/sub/big.bin
   export RUSTASH_CONFIG=~/rustash-live/config.toml RUSTASH_DATA_DIR=~/rustash-live/data
   ```
   (Start the GUI from the same shell: `target/debug/rustash-gui`.)
4. `env | grep -E 'RUSTASH_TEST|RCLONE_'` must print nothing. `RUSTASH_TEST_ICLOUD_RC` would
   point Rustash at the fake; `RCLONE_*` variables are stripped from the sidecar anyway.

## 1. Sign in from the terminal

1. `target/debug/rustash config init && target/debug/rustash config add-source Live ~/rustash-live/src`
2. `target/debug/rustash config add-target Live Rustash/Live --kind icloud`
3. `target/debug/rustash account login icloud`
   - Asks for the Apple ID and the password (hidden).
   - Apple shows a sign-in alert on your trusted device; allow it and type the 6-digit code.
   - Expected: `✔ Signed in to iCloud Drive as <you> · re-verify in 29 days`.
   - Rustash lists your iCloud Drive root before saying "signed in". If this step fails, the
     message names the cause; copy it exactly.
4. Try the SMS path once (sign out first: `rustash account logout icloud`): at the code
   prompt type `sms`, pick the number, enter the texted code. Report whether the phone list
   looked right (Apple masks most digits).
5. Check the files Rustash keeps:
   ```sh
   ls -la ~/rustash-live/data/rclone/                 # drwx------; icloud.rclone.conf is -rw-------
   head -c 18 ~/rustash-live/data/rclone/icloud.rclone.conf; echo   # RCLONE_ENCRYPT_V0:
   grep -c "$USER" ~/rustash-live/data/rclone/icloud.rclone.conf     # 0: nothing readable
   target/debug/rustash vault status                 # the vault exists (it holds the config key)
   ```
   The Apple ID password and session live only inside that encrypted file; its key is in the
   vault. Report anything readable.

## 2. A real mirror

1. `target/debug/rustash run` → exit 0. The progress line shows bytes moving; iCloud is slow
   (metadata calls take seconds), so a 30 MB file can take a minute or more.
2. In iCloud Drive (Finder, Files app or icloud.com): **Rustash → Live** holds `a.txt`,
   `it's #1 ü.txt`, `sub/big.bin`, `sub/gone/c.txt` and `.rustash-job`.
3. `target/debug/rustash run` again → `0 copied`. **This is the key check for iCloud**: it keeps
   no checksums, so Rustash compares size and modification time (1 s tolerance). If the second
   run re-uploads anything, report the file names and `target/debug/rustash run -v` output.
4. `echo changed >> src/a.txt && target/debug/rustash run` → 1 updated.
5. Rename case only: `mv src/a.txt src/A.txt && target/debug/rustash run`. iCloud is
   case-insensitive: expect one rename, not a delete + copy loop. Run again → nothing to do.

## 3. Trash

1. `rm -r src/sub/gone && rm "src/it's #1 ü.txt" && target/debug/rustash run`
   - Terminal: `moving 2 items (2 files) to the trash folder…` before it finishes.
   - In iCloud Drive: `Rustash/Live/.rustash/trash/<run timestamp>…/sub/gone/c.txt` and the ü file are
     there; `sub/gone` is gone from the mirror. The folder was moved in one server-side move
     (fast), not file by file. Report the time it took.
2. Delete more than the limit (e.g. 30 files) and check the confirmation prompt still appears
   (same as Phase 1/2).

## 4. Re-verify and the countdown

1. `target/debug/rustash account status` → `iCloud Drive  <you> · re-verify in 29 days`.
2. `target/debug/rustash account login icloud` with a saved session re-verifies: it says
   "Re-verifying the saved iCloud session", Apple sends a new code, no password is asked.
3. `target/debug/rustash account status --check` → exit 0 and the sign-in confirmed online.
4. Report the day Apple actually stops accepting the session (rclone says
   `trust token expired`). Rustash assumes ~30 days and warns from 5 days before. When it
   happens: `rustash run` exits **3** with "re-verify", `account status` exits 3 and shows
   "re-verify", and the GUI Accounts card says **Re-verify needed**. Re-verify fixes it.

## 5. The GUI

1. `target/debug/rustash-gui` (same shell). **Accounts**: iCloud Drive shows Connected, the
   countdown bar, Test / Re-verify / Disconnect, and the ADP / "Access iCloud Data on the Web"
   note.
2. **Disconnect**, then **Sign in with Apple ID**: Apple ID + password → the 6-digit code boxes
   (pasting the whole code into the first box fills all six) → "iCloud Drive connected".
   Try **Text me instead** once.
3. Edit the source → Destinations: iCloud Drive card with the `iCloud Drive /` folder field.
4. Run it from the dashboard; watch the Activity screen (bytes, then "Moving N items to the
   trash folder…" if there is anything to trash).
5. **Re-verify** from the Accounts card: only a code is asked.
6. Compare with the screenshots in
   `openbrain/outputs/reports/zoe/2026/12/2026-12-03-rustash-phase-3-screenshots/` (taken
   against the fake) and report differences in wording or layout.

## 6. "Access iCloud Data on the Web" (412)

1. Turn **Access iCloud Data on the Web** OFF on your device; wait a minute.
2. `target/debug/rustash account login icloud` (re-verify), enter the code.
   Expected: exit 3 with "Turn on Access iCloud Data on the Web" and where the setting is.
   `rustash account status` → re-verify needed.
3. Turn it back ON and sign in again: **it should work on the first try**. Rustash discards
   the stale session and clears rclone's cache for exactly this case (Apple otherwise keeps
   answering 421). If you get "The saved iCloud session is stale: re-verify" (Apple's 421),
   report it and whether a second sign-in fixed it.

## 7. Advanced Data Protection (only if you are willing to toggle it)

Optional. Turning ADP on and off again is slow and needs your devices; skip if unsure.
With ADP **on**, `rustash account login icloud` should fail after a wait with
"Advanced Data Protection blocks web access to iCloud Drive" and how to turn it off (rclone's
`timed out waiting for device approval`). Report the exact wait and message.

## 8. Sign out

1. `target/debug/rustash account logout icloud` → "Signed out of iCloud Drive; the saved
   session and its key were removed".
2. `ls ~/rustash-live/data/rclone` → no such folder. Files in iCloud Drive are untouched.
3. `target/debug/rustash run` → exit 3, "isn't signed in".

## 9. Windows

On the Windows machine (PowerShell, Go and Rust installed):

```powershell
pwsh tools/rclone-build/build-slim-rclone.ps1          # target\rclone-slim\rustash-rclone-windows-amd64.exe
cargo build -p rustash-cli
$env:RUSTASH_CONFIG="$HOME\rustash-live\config.toml"; $env:RUSTASH_DATA_DIR="$HOME\rustash-live\data"
target\debug\rustash.exe doctor                         # iCloud helper ✔
target\debug\rustash.exe config init
target\debug\rustash.exe config add-source Live $HOME\rustash-live\src
target\debug\rustash.exe config add-target Live Rustash/LiveWin --kind icloud
target\debug\rustash.exe account login icloud
target\debug\rustash.exe run; target\debug\rustash.exe run    # second run: 0 copied
```

Check: no console window flashes when the GUI starts the helper (`npx tauri build --debug
--no-bundle`, then `target\debug\rustash-gui.exe`, Accounts → Test). Check that
`%RUSTASH_DATA_DIR%\rclone` is readable only by you (Properties → Security). If the iCloud
Drive desktop app is installed, check the mirror appears there too, and that a second run
after it has synced still copies nothing.

Optional, installer: `pwsh tools/rclone-build/stage-sidecar.ps1` (needs
`go install github.com/google/go-licenses/v2@latest`), then
`npx tauri build --config src-tauri/tauri.bundle.conf.json --bundles nsis`; install it and
check `rustash-rclone.exe` sits next to `rustash-gui.exe` and `licenses\` holds the rclone
notices. Run step 1 from the installed app.

## 10. Clean up

```sh
target/debug/rustash account logout icloud
rm -r ~/rustash-live
unset RUSTASH_CONFIG RUSTASH_DATA_DIR
```

Delete `Rustash/Live` (and `Rustash/LiveWin`) from iCloud Drive if you do not want them.

## What to send back

- Pass/fail per step, with the exact message for any failure (redact your Apple ID).
- Step 2.3: whether the second run copied 0 files (most important).
- Step 3.1: how long the trash move took.
- Step 4.4: the real trust-token lifetime, when you see it.
- Step 6.3: whether sign-in worked first time after turning web access back on.
- `~/rustash-live/data/rclone/rclone.log` only if asked: it is plain text and may contain
  paths, but no password.
