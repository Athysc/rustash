# Phase 2: live checks (Athy)

Everything in Phase 2 is tested automatically against a local **fake** of the Microsoft
identity platform + Graph and Google OAuth + Drive (`crates/rustash-fakecloud`). Nobody has
signed in to a real account yet. These are the steps that need a person, a browser and real
accounts. Expect about 30 minutes. Do them on a test folder first, not on real data.

Notes for each step: what you run, what you should see, what to report if it differs.

## 0. Prepare

1. Use a throwaway source folder with a few files, including one larger than 10 MB (it uses a
   resumable upload) and one with an awkward name (e.g. `it's #1 ü.txt`):
   ```sh
   mkdir -p ~/rustash-live/src/sub && cd ~/rustash-live
   echo hello > src/a.txt; echo odd > "src/it's #1 ü.txt"; head -c 30000000 /dev/urandom > src/sub/big.bin
   ```
2. Keep these checks away from your normal config and history:
   ```sh
   export RUSTASH_CONFIG=~/rustash-live/config.toml RUSTASH_DATA_DIR=~/rustash-live/data
   ```
   (In the GUI, start it from the same shell: `npm run tauri dev`, or the debug binary
   `target/debug/rustash-gui`.)
3. Make sure none of the test-only variables are set: `env | grep RUSTASH_TEST` must print
   nothing. (They only exist in debug builds and point Rustash at the fake cloud.)

## 1. Supply the Google client secrets (local only, never committed)

Rustash uses **two Google clients** in the same Cloud project (decisions 21 and 22):

| Sign-in | Client type | Client ID | Secret file | Variable |
|---|---|---|---|---|
| Browser (PKCE) | Desktop app | `515114636516-douq9b1usk4ene3ick2b0vuti95j4ovr…` | `secrets/google-client-secret.txt` | `RUSTASH_GOOGLE_CLIENT_SECRET` |
| `--device-code` | TVs and Limited Input | `515114636516-qsklua0f4hgejhlbigdrrps6kfjfk5un…` | `secrets/google-device-client-secret.txt` | `RUSTASH_GOOGLE_DEVICE_CLIENT_SECRET` |

Google's token endpoint wants each client's secret even with PKCE / device code. Neither is in
the repository. Pick one way per secret:

- **File (recommended for local builds):**
  ```sh
  mkdir -p secrets && chmod 700 secrets
  printf '%s\n' 'GOCSPX-…desktop secret…' > secrets/google-client-secret.txt
  printf '%s\n' 'GOCSPX-…device secret…'  > secrets/google-device-client-secret.txt
  chmod 600 secrets/*.txt
  git status --short --ignored secrets/   # shows them as ignored ("!!"), never as untracked
  ```
  Then rebuild: `cargo build -p rustash-cli` (and `npx tauri build --debug --no-bundle` for the GUI).
- **Environment at build time:** `RUSTASH_GOOGLE_CLIENT_SECRET='GOCSPX-…' RUSTASH_GOOGLE_DEVICE_CLIENT_SECRET='GOCSPX-…' cargo build -p rustash-cli`
- **Environment at run time (no rebuild):** `RUSTASH_GOOGLE_CLIENT_SECRET='GOCSPX-…' rustash account login gdrive`
  (and `RUSTASH_GOOGLE_DEVICE_CLIENT_SECRET='GOCSPX-…' rustash account login gdrive --device-code`)

Never save a secret anywhere else in the repository: `.gitignore` also ignores any
`*client-secret*` / `*client_secret*` file, but `secrets/` is the intended place.

Check: `target/debug/rustash account status` lists Google Drive as "not signed in" (not "not
configured"). Without a secret, `rustash account login gdrive` must exit 2 with "not configured
in this build"; OneDrive must still work. Before any commit: `git diff --cached | grep GOCSPX-`
prints nothing.

## 2. OneDrive (personal Microsoft account)

1. `target/debug/rustash config init && target/debug/rustash config add-source Live ~/rustash-live/src`
2. `target/debug/rustash config add-target Live Live --kind onedrive`
3. `target/debug/rustash account login onedrive`
   - The browser opens Microsoft's sign-in page; the consent screen names **Rustash** and asks
     only for: its own app folder, your profile, and offline access.
   - After approving, the tab says you can close it; the terminal prints
     `Signed in to OneDrive as <you>` and the storage used/total.
   - The first time, the system keyring may ask to unlock (Linux Secret Service) or create the
     login keyring. Report what it asked.
4. `target/debug/rustash run` → exit 0, 3 files copied.
   In OneDrive (web): **Apps → Rustash → Live** holds `a.txt`, `it's #1 ü.txt`, `sub/big.bin` and
   `.rustash-job`. Report the actual app folder name if it is not `Apps/Rustash`.
5. Run again → nothing copied (no-op). Change `a.txt`, delete `it's #1 ü.txt`, run → 1 updated,
   1 moved to `.rustash/trash/<date>/` (visible in OneDrive web).
6. Interrupt test: start `target/debug/rustash run` after replacing `big.bin` with a 300 MB file,
   press Ctrl-C once after the progress passes ~30 %, wait for it to stop, run again → the upload
   continues (it does not restart from 0 % if the file is unchanged). Report roughly where it resumed.
7. `target/debug/rustash account status --check` → `signed_in`, `checked: ok`, storage numbers
   match OneDrive's own storage page.
8. Device code: `target/debug/rustash account logout onedrive`, then
   `target/debug/rustash account login onedrive --device-code`; open the shown address on your
   phone, enter the code → signed in again; `run` works.
9. Revocation: at <https://account.live.com/consent/Manage> remove Rustash's access, wait a
   minute, change a file, `target/debug/rustash run` → exit **3**, the OneDrive target reports
   "sign in again"; `account status` shows `needs_reauth`. Sign in again → runs work.

## 3. Google Drive

Requires step 1.

1. `target/debug/rustash config add-target Live Rustash/Live --kind gdrive`
2. `target/debug/rustash account login gdrive`
   - Consent screen: **Rustash**, scope "See, edit, create and delete only the specific Google
     Drive files you use with this app". If Google shows "unverified app" (before brand
     verification), note it and continue via Advanced.
   - Terminal prints `Signed in to Google Drive as <you>` with storage. **Report whether the
     email appears** (the runbook's open item: `about.get` with `drive.file` alone).
3. `target/debug/rustash run` → `My Drive/Rustash/Live/…` holds the files, modified times equal
   the local ones (Drive shows "Modified" with the source time).
4. Same as OneDrive steps 5, 6 and 7.
5. Duplicate names: in Drive web, upload a second `a.txt` into `Rustash/Live`; change local
   `a.txt`; run → exit 1 with "2 items share this name in Google Drive; left alone"; both copies
   untouched. Delete the extra one; run → normal again.
6. Device code: `target/debug/rustash account logout gdrive`, then
   `target/debug/rustash account login gdrive --device-code`. This uses the separate
   "TVs and Limited Input" client. Open the shown address (`google.com/device`) on your phone,
   enter the code, approve → signed in. Then:
   - `run` works, and **the files uploaded earlier with the browser sign-in are still seen**
     (nothing is re-uploaded). Both clients live in the same Cloud project, so `drive.file`
     access should be shared; **report if a re-upload or duplicate appears** (that would mean
     Google scopes `drive.file` per client, and device sign-in would need its own folder).
   - Wait > 1 hour (or `account status --check` the next day) → still signed in: the refresh
     uses the device client's secret.
   - Without the device secret in the build, `--device-code` exits 2 with "device-code sign-in
     is not configured in this build"; browser sign-in still works.
7. Revocation: <https://myaccount.google.com/permissions> → Rustash → Remove access; run → exit 3,
   `needs_reauth`; sign in again.

## 4. Vault and keyring

1. `target/debug/rustash vault status` → keyring slot on, "holds the key"; recovery passphrase
   not set.
2. `target/debug/rustash vault set-passphrase` (type a passphrase twice).
3. `target/debug/rustash vault remove-keyring-slot`; `target/debug/rustash run` from a terminal
   asks for the passphrase; from a script (`target/debug/rustash run < /dev/null`) it exits 3.
   `target/debug/rustash --passphrase-command 'echo <passphrase>' run` works.
4. `target/debug/rustash vault add-keyring-slot` → runs work without prompts again.
5. `target/debug/rustash vault export ~/rustash-live/vault-backup.rstx`, delete
   `~/rustash-live/data/vault.bin`, `target/debug/rustash vault import ~/rustash-live/vault-backup.rstx`
   → `account status --check` is still signed in for both.
6. Windows only: the key appears in Credential Manager → Windows Credentials as
   `dev.rustash.vault`. Linux: `secret-tool search service dev.rustash.vault` lists it.

## 5. GUI

1. Start the GUI with the same environment. **Accounts** shows both providers signed in with
   quota bars, the vault card "Unlocked".
2. Sign out of OneDrive (confirm) → card shows "Not signed in"; the dashboard row says
   "OneDrive: not signed in". Sign in again from the card: the browser opens; the dialog closes
   to "OneDrive connected".
3. Edit the source → Destinations: Google Drive and OneDrive cards are switchable, with folder
   paths; save; **Run** → both cloud destinations finish "Done".
4. Settings → turn OneDrive off → it disappears from the editor and Accounts; a run reports it
   skipped (not failed). Turn it back on.
5. Recovery passphrase / keyring switch / Back up… on the vault card behave like the CLI steps.

## 6. Clean up

```sh
target/debug/rustash account logout gdrive; target/debug/rustash account logout onedrive
rm -rf ~/rustash-live            # local test data, config, history and vault
```
Delete `Apps/Rustash/Live` (OneDrive) and `Rustash/Live` (Drive) in the web UIs, and remove the
test keyring entry if it is still there (`secret-tool clear service dev.rustash.vault` /
Credential Manager). Keep `secrets/google-*client-secret.txt` only if you build locally again.

## What to send back

For each numbered step: OK, or what happened instead (screenshot or the terminal output with
tokens/emails redacted). Especially: the OneDrive app folder name, whether Google returns the
email with `drive.file`, Google device-code behaviour, and where an interrupted large upload
resumed.
