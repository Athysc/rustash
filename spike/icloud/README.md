# Phase 0 iCloud spike

Goal (plan §9.4, §16 Phase 0): prove that Rustash can drive a **slim rclone**
sidecar to sign in to iCloud Drive (Apple ID + 2FA) and list / upload / move /
delete files, on **Arch Linux and Windows**, and record a go/no-go.

What is here:

| Path | What |
|---|---|
| `../../tools/rclone-build/` | Pinned rclone tag + build scripts for the slim binary (`local` + `iclouddrive` backends only) |
| `harness/` | `rustash-icloud-spike`: starts `rclone rcd` the way Rustash will and runs the checks |

## What the harness does

1. Creates a private state directory (outside the repo) holding an **encrypted** rclone config
   (rclone's own config encryption; random 256-bit key in a user-only file `config.key`).
   Your normal rclone setup is never read: all `RCLONE_*` variables are removed from the child process.
2. Starts `rustash-rclone rcd` on `127.0.0.1:<random port>` with random rc credentials passed by environment (not argv).
3. **Sign-in:** asks for Apple ID, password (hidden) and the 2FA code in the terminal, and feeds them to
   rclone's non-interactive `config/create` / `config/update` state machine. Typing `sms` at the 2FA prompt
   switches to a text-message code. The harness never prints, logs or stores your credentials itself;
   rclone keeps the session (Apple ID, obscured password, cookies, trust token) inside the encrypted config.
4. In iCloud Drive `Rustash-spike/run-<timestamp>/`: reports capabilities, uploads a file with a known
   sub-second mtime, checks size + mtime, tests a Unicode name, does an async 8 MiB upload while polling
   progress, downloads and compares bytes, re-copies an unchanged file, moves a file into
   `.rustash/trash/<ts>/` (server-side), deletes it, then purges the run folder.
5. Prints a Markdown results table to paste below.

**Never paste your Apple ID, password, 2FA codes, `config.key`, `icloud.rclone.conf` or `rclone.log` into
the repo or a chat.** The results table contains none of them.

State directory (delete with `clean`):
- Linux: `~/.local/share/rustash-spike/icloud/`
- Windows: `%LOCALAPPDATA%\rustash\Rustash-spike\data\icloud\`

## Before you start

- Advanced Data Protection must be **off** (it is for Athy, D10).
- iCloud settings → **Access iCloud Data on the Web** must be **on**.
- Have a trusted Apple device nearby for the 2FA code.

## Run on Arch Linux

```sh
cd ~/Documents/repos/rustash
# Go: if mise manages Go, make sure its go is first on PATH (the script checks for a GOROOT mismatch)
tools/rclone-build/build-slim-rclone.sh --full     # builds target/rclone-slim/rustash-rclone-linux-amd64
cargo run -p rustash-icloud-spike -- selftest      # no Apple account: checks the sidecar + harness
cargo run -p rustash-icloud-spike -- run           # signs in (Apple ID, password, 2FA), then runs the checks
```

## Run on Windows (PowerShell)

Needs Git, Go 1.27+, and Rust (rustup, MSVC toolchain) on PATH.

```powershell
cd $HOME\path\to\rustash
.\tools\rclone-build\build-slim-rclone.ps1 -Full   # builds target\rclone-slim\rustash-rclone-windows-amd64.exe
cargo run -p rustash-icloud-spike -- selftest
cargo run -p rustash-icloud-spike -- run
```

If PowerShell refuses to run the script, use
`powershell -ExecutionPolicy Bypass -File .\tools\rclone-build\build-slim-rclone.ps1 -Full`.
A Windows binary can also be cross-built on Linux with
`tools/rclone-build/build-slim-rclone.sh --target windows-amd64` and copied over with `--rclone <path>`.

## Other commands

| Command | Purpose |
|---|---|
| `signin` | Force a fresh sign-in (replaces the saved session) |
| `check` | Use the saved session **without** signing in. Run it every few days to see when Apple expires the trust token (expected ~30 days). Exit 3 = re-verify needed |
| `run --keep` | Leave the run folder in iCloud Drive to inspect it on icloud.com or a device |
| `purge-remote` | Delete `Rustash-spike/` in iCloud Drive |
| `clean` | Delete the local state directory (saved session, key, log) |
| `--rclone <path>` | Use a different rclone binary |
| `--debug` | rclone DEBUG log to `<state dir>/rclone.log` (cookie values are fingerprinted only; still review before sharing) |

## Troubleshooting

| Error (from `fsinfo` / `mkdir` / `check`) | Meaning | Fix |
|---|---|---|
| `requestPCS(iclouddrive): HTTP error 412 ... "User has not disabled iCloud DRS."` | Apple marked iCloud Drive web access as needing per-service keys (`pcsRequired`). With ADP **off** (iCloud Data Recovery Service still on), Apple will not issue them, so this means **"Access iCloud Data on the Web" is OFF** | Turn it ON (iPhone: Settings > [name] > iCloud > Access iCloud Data on the Web), then `signin` |
| `requestPCS(iclouddrive): HTTP error 421 ... {"success":false,"error":1}` | Stale saved session. rclone reuses the cached account `webservices` map (incl. `pcsRequired`) and old cookies without revalidating; `/requestPCS` has no re-auth retry | `signin` (also clears rclone's cache), or `clean` then `run` |
| `Missing PCS cookies` / other `requestPCS` errors | ADP-on account and the trusted-device approval did not complete | Approve the prompt on a trusted device, then `signin` |

The harness recognises these and prints the fix. `signin` checks that iCloud Drive is
reachable right after the 2FA step, so these surface at sign-in time.

### Findings for plan §9.4 (sign-in checks)

- Observed on Athy's account (2026-12-02, rclone v1.76.0): **2FA sign-in succeeds even when
  "Access iCloud Data on the Web" is OFF**; the failure only appears on the first Drive call.
  Rustash's sign-in must therefore probe Drive (e.g. list the root) before reporting success, and map
  the 412 "User has not disabled iCloud DRS" response to "Turn on Access iCloud Data on the Web".
- After any account-setting change the saved session must be discarded (re-sign-in + clear rclone's
  `--cache-dir`), otherwise rclone keeps using cached `pcsRequired` and fails with 421.
- rclone ≥ v1.75.0 (commit 2dbad62a1) requests PCS cookies for Drive whenever Apple reports
  `pcsRequired`; stock rclone 1.75.2 behaves the same as our slim build.

## Results

Already measured by Zoe on Arch (2026-12-02, Go 1.27.4, `-trimpath -ldflags -s`, `CGO_ENABLED=0`):

| Build (rclone v1.76.0) | linux-amd64 | windows-amd64 (cross-built) |
|---|---|---|
| Full rclone | 85,754,016 B (81.8 MiB) | 86,244,352 B (82.2 MiB) |
| **Slim** (`local` + `iclouddrive`; `crypt` is also linked because `fs/operations/lsjson.go` imports it) | **19,447,968 B (18.5 MiB)**, 23 % of full | **19,928,064 B (19.0 MiB)** |
| Slim, gzip -9 (installer estimate) | 7.5 MB | 7.7 MB |

`selftest` (local remote) passed on Arch: rcd start/stop, encrypted config, rc auth, all operations,
mtime preserved to the nanosecond, async progress via `core/stats`.

### To fill in (Athy)

Paste the harness output tables under each heading, then answer the questions.

#### Arch Linux

Run by Athy, 2026-12-03 04:41 UTC, after turning on "Access iCloud Data on the Web" and running a fresh `signin`
(the first attempt with web access OFF failed; see Troubleshooting).

#### Harness run: iCloud Drive (2026-12-03 04:41 UTC)

- rclone: `v1.76.0-rustash-slim`
- OS: linux x86_64

| Step | Result | Time | Detail |
|---|---|---|---|
| fsinfo (capabilities) | ok | 2.5s | 8 features on |
| mkdir run folder | ok | 10.5s | Rustash-spike/run-… |
| upload small file | ok | 3.3s | hello.txt |
| list + size + mtime | ok | 1.3s | ModTime preserved, truncated by 123456789 ns |
| unicode (NFC) file name | ok | 3.2s | NFC (unchanged) |
| async upload 8 MiB + progress | ok | 3.5s | 15 core/stats samples, 2.27 MiB/s |
| download + verify content | ok | 3.1s | hello.txt and big.bin match |
| re-copy unchanged file is skipped | ok | 0.3s | skipped (size+mtime matched) |
| move into .rustash/trash (server-side) | ok | 11.0s | moved; mtime kept |
| delete file | ok | 3.7s | gone |
| purge run folder | ok | 3.3s | Rustash-spike/run-… |

| Finding | Value |
|---|---|
| Reported mtime precision | 1 s (1000000000 ns) |
| Hashes | [] (none) |
| CaseInsensitive | true |
| Server-side Move | true |
| mtime after upload | preserved, truncated to whole seconds |
| Listed form of an NFC name | NFC (unchanged) |
| Upload throughput (8 MiB, single file) | 2.27 MiB/s |
| Unchanged file on re-copy | skipped (size+mtime matched) |
| mtime after move | kept |

#### Windows

<!-- paste `selftest` and `run` output tables here -->

#### Questions

| Question | Arch | Windows |
|---|---|---|
| Did the 2FA code arrive on a trusted device? (or did you need `sms`?) | | |
| How many question rounds did sign-in take? | | |
| Any Apple security email/notification after sign-in? | | |
| mtime after upload (from the table) | preserved, truncated to 1 s | |
| Listed form of an NFC name | NFC (unchanged) | |
| Upload throughput (8 MiB) | 2.27 MiB/s | |
| `check` still works after N days (record each check: date → ok/expired) | | |
| Anything confusing or broken? | Failed until "Access iCloud Data on the Web" was ON and a fresh `signin` was done (see Troubleshooting) | |

#### Go / no-go on plan §9.4

| OS | Verdict | Date |
|---|---|---|
| Arch Linux | **GO**: all 11 steps pass with a fresh session | 2026-12-03 |
| Windows | **Pending**: run `selftest` + `run` | |

- [ ] Go: sign-in + list/upload/move/delete work on both OSes (Linux done, Windows pending)
- [ ] No-go: reason, and which fallback (plan §9.4 options b/c) to evaluate
