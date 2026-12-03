# Rustash — Implementation Plan

> **Status:** Revision 3: Athy's 2026-12-02 decisions plus the Phase 0 iCloud spike results (2026-12-03) · **Author:** Zoe (Senior Frontend Developer) · **Date:** 2026-12-03
> **Scope of this document:** architecture, technology choices, and a phased roadmap. No application code exists yet. The clickable HTML mockup lives separately in `mockup/`.
> **Platforms:** **Windows and Linux only** (Arch Linux primary). macOS is out of scope.

---

## 0. Decision log

| # | Date | Decision (Athy) | Where it shows up in this plan |
|---|---|---|---|
| D1 | 2026-12-02 | Mirror deletions go to a **trash folder on the target**, kept **30 days** by default | §5.4, §9 |
| D2 | 2026-12-02 | **iCloud Drive must work on Linux in v1** (and on Windows) | §9.4: rclone sidecar managed by Rustash |
| D3 | 2026-12-02 | The app may be **shared with others**, so onboarding must be simple. Athy registers the Google/Microsoft OAuth apps and end users just click *Sign in*. Each provider (iCloud, Google Drive, OneDrive) can be **enabled/disabled globally**. Disabled providers are hidden everywhere except the toggle in Settings | §7.3, §7.4, §9.1–9.3, §15 |
| D4 | 2026-12-02 | The vault unlocks by default through the **OS keyring** (Windows Credential Manager / Secret Service). The recovery passphrase is kept | §8 |
| D5 | 2026-12-02 | **Deletion limit** is set in Settings. When it is hit, Rustash **asks once**. After confirmation, all remaining deletes in that run proceed. The CLI prompts on a TTY; non-interactive runs need `--yes`/`--force-deletes`, otherwise they exit 5 | §4.4, §5.4 |
| D6 | 2026-12-02 | **One account per cloud provider** | §2, §7.3, §8.1 |
| D7 | 2026-12-02 | **Scheduling is out of scope.** Users schedule runs with their own scripts (PowerShell, bash, fish) and OS tools | §4.4, §10.1 |
| D8 | 2026-12-02 | **Windows + Linux only.** macOS removed | throughout; §11, §12 |
| D9 | 2026-12-02 | UI layout approved. Each source gets an **"Include in Run all" toggle (default on)**. *Run all* / *Dry run all* only process included sources. **Light, dark and system** theme | §4.4, §7.3, §15 |
| D10 | 2026-12-02 | **Advanced Data Protection is OFF** on Athy's Apple ID, so the iCloud path is viable for Athy. The ADP check at sign-in stays for other users | §9.4, §17 |
| D11 | 2026-12-02 (updated 2026-12-03) | **A static site on Athy's own VPS and domain** (homepage, privacy policy, terms) is used for Google/Microsoft brand verification; GitHub Pages dropped. Site root `https://static.scdevspace.com/rustash/` (`privacy.html`, `terms.html`); Google authorized domain `scdevspace.com` (Search Console Domain property, DNS TXT). Public support/privacy contact: `athy.scdev@gmail.com`. Publisher name: **"Rustash"** | §9.3, §16 Phase 0, `docs/site-deploy.md` |
| D12 | 2026-12-02 | **Windows ships unsigned for now** (as RecallStack does). User docs explain SmartScreen's *More info → Run anyway*. Code signing remains a future option | §9.4, §11, §16, §17 |
| D13 | 2026-12-03 | **iCloud via the slim rclone sidecar is GO on Linux** (Arch spike passed all checks). Windows run pending | §9.4, §16 Phase 0, `spike/icloud/README.md` |
| D14 | 2026-12-03 | **Two Google OAuth clients** in one Cloud project: the Desktop client (replaced; `515114636516-douq9b1usk4ene3ick2b0vuti95j4ovr…`) for browser PKCE sign-in and a **TVs and Limited Input** client (`515114636516-qsklua0f4hgejhlbigdrrps6kfjfk5un…`) for device-code sign-in. Secrets never committed (`secrets/`, `RUSTASH_GOOGLE_CLIENT_SECRET`, `RUSTASH_GOOGLE_DEVICE_CLIENT_SECRET`). Tokens remember their issuing client for refresh | §9.3, `docs/oauth-runbook.md` §2.5–2.7 |
| D15 | 2026-12-03 | **Vault auto-lock after inactivity: no** | §8 |

---

## 1. Executive summary

Rustash is a small, cross-platform (Windows, Arch Linux) desktop app for **one-way mirror backups**. A user keeps a list of **sources** (folders). Each source mirrors to one or more **targets**: local/external folders, iCloud Drive, Google Drive and OneDrive, in any combination (at least one per source). Each source has its own **exclusion rules**. Every backup can also run **headless from a terminal** (PowerShell, fish, bash) with clear progress, a summary and meaningful exit codes. Rustash is meant to be shareable, so a new user should get from install to first backup with nothing more than "pick a folder, pick a destination, sign in".

**Recommendations at a glance**

| Decision | Recommendation | One-line why |
|---|---|---|
| GUI stack | **Tauri 2** + **Vite + TypeScript (vanilla, no framework)** | The approved mockup becomes the real UI. Small binaries and mature plugins. Same stack as RecallStack. |
| Code layout | Cargo workspace: `rustash-core` (engine) shared by a **separate CLI binary** (`rustash`) and the **GUI app** (`rustash-gui`) | One engine with two front-ends. A console binary avoids Windows GUI-subsystem console problems and runs on headless Linux. |
| Sync engine | Own Rust engine: scan → plan → confirm → execute. Size+mtime comparison (optional BLAKE3), atomic temp+rename copies, trash-folder deletions, a deletion limit that asks once per run, per-source locks | Backups depend on correctness. One planner and one set of guards for every destination. |
| Storage | **Hybrid:** **TOML** config + **SQLite** state + **encrypted vault file** | Each kind of data gets the format that fits it (§7). |
| Credentials | App-managed vault encrypted with **XChaCha20-Poly1305**. The random data key is wrapped by an **OS-keyring** key (default) and a **recovery passphrase** (Argon2id) | Encryption and decryption happen inside Rustash. The keyring only removes prompts for scripted runs. |
| Google Drive / OneDrive | **Native Rust backends**, OAuth 2.0 PKCE with loopback redirect (device code for the CLI). **Client IDs registered by Athy and shipped in the app.** Scopes `drive.file` and `Files.ReadWrite.AppFolder` | End users just click *Sign in*. Least-privilege scopes keep Google verification light. |
| iCloud Drive | **Bundled, Rustash-managed `rclone` sidecar using only its `iclouddrive` backend**, on **both Windows and Linux**. Apple ID + 2FA sign-in happens in Rustash's UI. Rustash's own planner drives rclone as a storage driver | The only way to meet D2 without writing and maintaining our own reverse-engineered Apple client. Unofficial and fragile by nature; the risks are spelled out in §9.4. |

---

## 2. Requirements recap

**Functional**

1. Manage a list of sources. Each source has 1..N targets: any number of `local` targets (external SSD, NAS mount, …) plus at most one each of `icloud`, `gdrive`, `onedrive`.
2. **One account per cloud provider (D6).** A provider is either *connected* (one account) or not. Several sources can mirror into the same account, each into its own subfolder.
3. Cloud providers can be **globally enabled/disabled** (D3). A disabled provider disappears from destination pickers and the rest of the UI. Only its toggle in Settings stays visible.
4. One-way **mirror**. The target matches the source minus exclusions. Deletions go to a **30-day trash folder on the target** (D1), guarded by a **deletion limit that asks once** (D5).
5. Per-source exclusions: files, subfolders, extensions, glob patterns, plus size and hidden options, with a live "what is excluded" preview.
6. **Include in Run all** toggle per source (D9). Single-source runs ignore it.
7. Headless CLI with readable progress, per-source results, a summary, exit codes and JSON output. No built-in scheduler (D7).
8. Simple onboarding for other people: no OAuth setup, no rclone setup, no config editing required.
9. Light / dark / system theme.

**Non-functional:** no data loss (including from our own bugs), predictable behaviour, low resource use, correct behaviour on case-insensitive (NTFS, cloud) and case-sensitive (Linux) filesystems, Windows long paths, and clean resume after an interrupted run.

---

## 3. Stack recommendation and alternatives

### 3.1 GUI framework

| Option | Pros | Cons | Verdict |
|---|---|---|---|
| **Tauri 2** (Rust backend + system webview) | The HTML/CSS mockup carries straight over. Small bundles. Stable since late 2024 with official plugins: dialog, notification, updater, single-instance, opener, log, shell (sidecars). Built-in tray icon. Capability-based IPC permissions. The team has shipped RecallStack with it | Two webviews to test: **WebView2** (Windows) and **WebKitGTK 4.1** (Linux). WebKitGTK on Wayland/NVIDIA has rendering quirks; the known workaround is `WEBKIT_DISABLE_DMABUF_RENDERER=1`. Two languages in the codebase | **Recommended** |
| Slint | Pure Rust, declarative, small, native-feeling | Mockup would have to be rewritten. Royalty-free licence terms need reading before redistribution | Runner-up |
| iced | Pure Rust, Elm architecture | Pre-1.0 with breaking changes between releases. Styling takes work | Not now |
| egui | Fast to build with | Looks like a developer tool, not a simple consumer app | No |
| Dioxus desktop | React-like Rust | Still a webview underneath, with a younger ecosystem | No |

### 3.2 Frontend inside Tauri

- **Vite + TypeScript, no framework**, laid out like RecallStack (`src/app`, `src/features`, `src/services`, `src/ui`). About six screens; a small typed store plus a few Web Components is enough. **Svelte 5** is the fallback if state gets complicated.
- **Typed IPC:** generate TypeScript types from Rust structs with **`ts-rs`**. `tauri-specta` (v2 has been in RC) is an alternative; check its status first.
- **Streaming progress:** Tauri 2 **`ipc::Channel`** per run.
- **Theme (D9):** CSS custom properties with `[data-theme="light"|"dark"]`. The *System* option follows `prefers-color-scheme` and Tauri's window theme events. On Linux, WebKitGTK gets the system preference through GTK settings or the XDG desktop portal, which some tiling Wayland setups don't provide reliably. That is why an explicit Light/Dark override is a first-class setting, not a hidden one.

---

## 4. Architecture

### 4.1 Repository / workspace layout

```
rustash/
├── Cargo.toml                 # [workspace] members, shared deps, lints
├── crates/
│   ├── rustash-core/          # model, config, exclusions, scanner, planner, guards,
│   │                          # executor, state DB, locking, events, Backend trait
│   ├── rustash-backends/      # local, onedrive, gdrive, icloud (rclone-driven)
│   ├── rustash-rclone/        # sidecar lifecycle: spawn rcd, rc client, private
│   │                          # encrypted rclone config, iCloud sign-in state machine
│   ├── rustash-vault/         # encryption, keyslots, OS keyring, secret store
│   ├── rustash-auth/          # OAuth 2.0 PKCE loopback + device code; shipped client IDs
│   └── rustash-cli/           # bin "rustash": clap, terminal UI, completions
├── src-tauri/                 # bin "rustash-gui": Tauri commands (thin wrappers over core)
├── ui/                        # Vite + TS frontend (evolved from mockup/)
├── mockup/                    # approved clickable mockup (reference)
├── shell/                     # Rustash.psm1, rustash.fish, rustash.bash helpers
├── tools/rclone-build/        # pinned-tag slim rclone build (local + iclouddrive only)
├── packaging/{arch,windows,appimage}/
├── docs/                      # incl. OAuth app registration runbook for the distributor
└── .github/workflows/
```

Rule: **all behaviour lives in `rustash-core` and the backend crates.** The CLI and `src-tauri` are thin adapters, so the GUI and CLI always behave the same.

### 4.2 Single binary vs two binaries

**Recommendation: two binaries, shipped together, plus the rclone sidecar.**

| | One binary (GUI if no args, CLI with args) | **Two binaries (`rustash` + `rustash-gui`)** |
|---|---|---|
| Windows console | A GUI-subsystem exe has no console. `AttachConsole` workarounds are unreliable: output can appear after the prompt, and PowerShell does not wait | Each binary uses the correct subsystem |
| Linux headless | The CLI would link WebKitGTK/GTK | The CLI has no webview dependency |
| Distribution | One file | Tauri `externalBin` bundles `rustash` (and `rustash-rclone`) beside the GUI. The NSIS installer adds the install dir to the user `PATH`. The Arch package installs to `/usr/bin` |

### 4.3 Runtime model

```
           ┌──────────────── rustash-core ─────────────────┐
 Config ──►│ Scanner ─► Exclusions ─► Planner ─► Guards ───┼─► one confirmation per run
 (TOML)    │                             ▲          │      │
 State  ◄─►│ StateDb (SQLite) ───────────┘          ▼      │
 (SQLite)  │                     Executor ─► Backend trait │──► local / onedrive / gdrive
 Vault ───►│ (secrets on demand)                     │     │──► icloud ─► rclone rcd (sidecar)
           │ EventBus ─► SyncEvent stream ───────────┼─────┼─► CLI renderer / Tauri Channel
           └───────────────────────────────────────────────┘
```

- Async runtime: **tokio**. Cloud I/O uses `reqwest` (rustls). Local file I/O runs on a bounded blocking pool.
- Each source is **scanned once**, and one plan is built per target.
- **Every job in a run is planned before anything executes** (§5.2). This is what makes "ask once per run" (D5) natural: all guard results are known up front.
- The core emits typed `SyncEvent`s (`ScanProgress`, `PlanReady`, `ConfirmationRequired`, `FileStarted`, `BytesProgress`, `FileDone`, `FileSkipped{reason}`, `Warning`, `TargetDone{stats}`, `RunDone`). Both front-ends consume the same stream.

### 4.4 CLI design (`rustash`)

Built with **clap 4** (derive). Completions come from `clap_complete` (bash, fish, zsh, PowerShell).

```
rustash run [--source <NAME|ID>]... [--all-sources] [--target <local|icloud|gdrive|onedrive|ID>]...
            [--dry-run] [-y|--yes|--force-deletes] [--allow-empty-source]
            [--output human|json|ndjson] [--no-progress] [--notify] [-q|--quiet] [-v|--verbose]
rustash preview --source <NAME> [--excluded-only] [--max-depth N]
rustash list [sources|targets|providers] [--output json]
rustash status [--source <NAME>] [--output json]     # last run per job, lock state, health
rustash history [--limit N] [--source <NAME>]
rustash doctor                                        # config, targets, sign-ins, keyring, rclone
rustash auth login <gdrive|onedrive|icloud> [--device-code] | logout <provider> | status
rustash vault set-passphrase | change-passphrase | add-keyring-slot | remove-keyring-slot
rustash config path | validate | edit | export [--with-secrets] | import <file>
rustash completions <bash|fish|zsh|powershell>
```

**Which sources does `run` process? (D9)**

| Invocation | Sources processed |
|---|---|
| `rustash run` | Only sources with **Include in Run all = on** (same as the GUI's *Run all*) |
| `rustash run --dry-run` | Same set, plan only (the GUI's *Dry run all*) |
| `rustash run --source Photos` | **Photos, regardless of its toggle.** Naming a source is an explicit choice |
| `rustash run --all-sources` | Every source, ignoring the toggle |
| `rustash run --target onedrive` | Restricts each selected source to that destination kind (or a specific target id) |

There is **one concept**: `include_in_run_all`. There is no separate "enabled" flag. A source you don't want in bulk runs is toggled off; a source you don't want at all is deleted. Two overlapping switches would only confuse people.

**Deletion confirmation in the CLI (D5)**

- Before executing, Rustash evaluates the deletion limit across **all planned jobs**. If any job exceeds it, there is **one** prompt for the whole run:
  ```
  ⚠ Deletion limit exceeded
    Documents → SSD       1,240 files to trash (41% of target)
    Photos    → OneDrive     312 files to trash
  Move these 1,552 files to the target trash folders? [y/N]
  ```
- **On a TTY** (stdin and stdout are terminals, `--output human`): the prompt is shown, and progress bars are suspended while it waits. Answering **y** lets all remaining deletes in this run proceed. **N** (the default) skips deletes for the tripped jobs; copies still run, and the exit code is 5.
- **Non-interactive** (piped, scripted, `--output json|ndjson`): there is never a prompt. Without `--yes` / `--force-deletes`, deletes for tripped jobs are skipped and the exit code is **5**. With the flag, they proceed.
- Jobs under the limit delete (to trash) normally in both cases.

**Output modes**
- `human` (default on a TTY): colours, `indicatif` multi-progress, per-target result lines, a summary. Respects `NO_COLOR`. On a non-TTY it switches to plain line output.
- `json`: one document at the end. `ndjson`: one event per line, streamed.
- Diagnostics (`tracing`) go to **stderr**. Results go to **stdout**.

**Example human output (mock)**

```
Rustash 0.1.0 — Run all (3 of 4 sources included)

▸ Documents  ~/Documents
  scanned 12,431 files (8.2 GiB) · 214 excluded
  → SSD       /run/media/athy/Backup/Documents   ✔ 37 copied (412 MiB) · 2 to trash     0:14
  → OneDrive  Apps/Rustash/Documents             ⠼ ███████░░░░ 61%  250/410 MiB  12.4 MiB/s
  → iCloud    Rustash/Documents                  ✔ 37 copied (412 MiB)                  1:02

▸ Photos  ~/Pictures
  → SSD       /run/media/athy/Backup/Pictures    ✔ up to date                           0:03
  → Google    —                                  ⚠ skipped: Google Drive is disabled in Settings

Summary  ✔ 4 ok   ⚠ 1 skipped   ✖ 0 failed   1,204 files · 2.1 GiB · 3m12s
```

**Exit codes**

| Code | Meaning |
|---|---|
| 0 | All selected jobs succeeded (warnings and provider-disabled skips allowed) |
| 1 | Completed, but some files/targets failed |
| 2 | Usage or config error (clap also uses 2) |
| 3 | Sign-in needed: expired/revoked token, Apple ID re-verification, or vault locked |
| 4 | Another run holds the lock for a requested source |
| 5 | Safety guard: deletion limit hit and not confirmed, or source root missing/empty |
| 6 | Nothing could run: every selected target unavailable (drive not mounted, provider disabled) |
| 130 | Interrupted (Ctrl-C). Temp files are cleaned up and state is consistent |

When several apply, the highest priority wins: 2 > 3 > 5 > 1 > 4 > 6 > 0.

**Scheduling (D7):** Rustash has no scheduler. Users call the CLI from whatever they already use: Windows Task Scheduler, a systemd user timer, cron, or a shell alias. The docs give one copy-paste example for each, and that is all.

**Shell integration examples**

PowerShell (`shell/Rustash.psm1`):

```powershell
function Invoke-Rustash {
    [CmdletBinding()]
    param([string[]]$Source, [switch]$DryRun, [switch]$Yes, [switch]$Json)
    $argv = @('run')
    foreach ($s in $Source) { $argv += @('--source', $s) }
    if ($DryRun) { $argv += '--dry-run' }
    if ($Yes)    { $argv += '--yes' }
    if ($Json) {
        $result = & rustash @argv --output json | ConvertFrom-Json
    } else {
        & rustash @argv
    }
    switch ($LASTEXITCODE) {
        0 { Write-Host 'Backup complete.' -ForegroundColor Green }
        3 { Write-Warning 'Sign-in needed: run "rustash auth status".' }
        4 { Write-Warning 'A backup is already running.' }
        5 { Write-Warning 'Deletion limit hit. Review with -DryRun, then rerun with -Yes.' }
        default { Write-Error "Rustash exited with code $LASTEXITCODE" }
    }
    if ($Json) { return $result }
}
Set-Alias backup Invoke-Rustash
```

fish (`~/.config/fish/functions/backup.fish`):

```fish
function backup --description 'Run Rustash backups'
    rustash run $argv
    set -l code $status
    switch $code
        case 0
            set_color green; echo 'Backup complete.'; set_color normal
        case 3
            echo 'Sign-in needed: rustash auth status' >&2
        case 4
            echo 'A backup is already running.' >&2
        case 5
            echo 'Deletion limit hit — review: backup --dry-run, then: backup --yes' >&2
    end
    return $code
end
```

bash:

```bash
backup() {
  rustash run "$@"
  local code=$?
  case $code in
    0) echo "Backup complete." ;;
    3) echo "Sign-in needed: rustash auth status" >&2 ;;
    4) echo "A backup is already running." >&2 ;;
    5) echo "Deletion limit hit — review with --dry-run, rerun with --yes" >&2 ;;
  esac
  return $code
}
# JSON example: rustash run --output json | jq '.targets[] | select(.status != "ok")'
```

---

## 5. Sync engine design

### 5.1 Mirror semantics

For each **(source, target)** job, after a successful run:

- every non-excluded file and folder in the source exists at the target with the same relative path, size and mtime (content equal under the chosen comparison mode);
- anything at the target under the job's root that is not in the filtered source is **moved to the target's trash folder** (D1);
- **excluded paths already at the target are left alone by default.** The preview shows "N files at the target are now excluded" with an explicit **Purge excluded** action (opt-in, and those files also go to trash).

Rustash **only manages its own job root at the target.** Every job root holds a marker file, `.rustash-job` (job id + source id). Rustash refuses to mirror into a non-empty folder without a marker unless the user confirms. This prevents "pointed it at the wrong folder and it got wiped".

### 5.2 Pipeline: scan → plan → guard → confirm → execute

1. **Scan** each selected source with `ignore::WalkBuilder`, using the compiled exclusion matcher. Excluded directories are pruned and never read.
2. **Load the target view.**
   - *Local targets:* stat the target tree directly.
   - *Cloud targets:* read the **SQLite file index** of what Rustash uploaded. A periodic or on-demand **verify** pass lists the remote tree and reconciles drift.
3. **Plan** each job: `MkDir`, `Copy`, `Update`, `SetMeta`, `Trash`, `CaseRename`. Plans are pure data. A dry-run prints them and stops.
4. **Guards** across all jobs (§5.4). Any confirmation is collected **once**, in the GUI dialog or the CLI prompt.
5. **Execute** with bounded concurrency. Directories first, then copies, then **trash moves last** per job, only if no fatal error happened earlier. Before each trash move, Rustash re-checks that the file is still absent from the source, which protects against plans going stale during long runs.
6. **Commit** index updates in batched transactions as files complete.

### 5.3 Change detection

| Mode | How | Default |
|---|---|---|
| `size-mtime` | Equal if size equals and \|mtime diff\| ≤ tolerance (default 2 s, which covers FAT/exFAT on external drives) | **Yes** |
| `checksum` | BLAKE3 for local. Cloud compares with provider hashes where available: Drive `md5Checksum`, OneDrive `quickXorHash`. iCloud via rclone exposes **no hashes at all** (spike-confirmed: `Hashes []`), so iCloud targets always use `size-mtime` against the index, even when the source is set to `checksum` | Opt-in per source |
| `verify-after-copy` | Re-read the written file and compare hashes (local targets) | Opt-in |

Mtime precision is normalised per backend through `capabilities()`. All mtimes are compared as UTC nanoseconds.

- **iCloud (spike, 2026-12-03):** rclone reports **1 s** mtime precision and stores uploads truncated to whole seconds (sub-second part dropped). The effective tolerance for an iCloud target is therefore `max(mtime_tolerance_s, 1 s)`; with the default 2 s nothing changes, but a user-set tolerance of 0 must not cause endless re-uploads. Size + mtime is the only comparison available for iCloud.

### 5.4 Deletion safety (D1, D5)

1. **Trash folder on every target (default).** Files removed from the source are **moved** to `<target job root>/.rustash/trash/<run-timestamp>/<rel_path>`. Old trash folders are pruned after `trash_retention_days` (default **30**) at the start of the next run against that target. This is consistent across all four destination kinds:
   - local: a rename within the same filesystem, so it's instant;
   - OneDrive/Google Drive: a server-side move (change parent), so nothing is re-uploaded;
   - iCloud: rclone `operations/movefile` within the remote.

   Provider-side "recycle bins" are not relied on, so retention is predictable and the same everywhere. A `permanent` mode exists in Settings → Advanced only.
2. **Missing or empty source root ⇒ hard stop for that source** (exit 5). If the source path is missing, empty, or an unmounted mount point while the index says it held files, nothing is trashed. The run-level deletion confirmation does **not** override this guard. Only `--allow-empty-source`, or a separate, explicit GUI dialog ("This source is now empty. Mirror the empty folder?"), does.
3. **Deletion limit (Settings → Safety, global):** `max_delete_percent` (default **25%** of the target's files) and `max_delete_count` (default **1000**). A job that exceeds **either** limit is *tripped*.
   - The limit is **global only in v1**, to keep Settings simple. The schema reserves an optional per-source `[sources.safety]` override for later, but v1 neither honours nor exposes it.
   - **Ask once per run:** all jobs are planned first. If any are tripped, the GUI shows **one** dialog listing every tripped job with counts (expandable file lists). The CLI shows one y/N prompt (§4.4).
   - **Confirm** ⇒ every delete in this run proceeds: tripped and untripped jobs alike, with no further prompts.
   - **Decline** ⇒ deletes in tripped jobs are skipped for this run (copies still happen, and the run reports exit 5 / "needs review"). Untripped jobs trash normally. There is no second prompt.
   - Non-interactive CLI without `--yes`/`--force-deletes` behaves like Decline.
4. **First run of a new job** always shows a preview (GUI) / requires a run without `--dry-run` that the user started explicitly. Nothing destructive happens silently.

### 5.5 Atomic writes and metadata

- **Copy to a temp file in the same directory** (`.name.ext.rustash-part-<rand>`), then `fsync`, set mtime and attributes, and **rename over** the final name. On Windows, `std::fs::rename` replaces existing files (`MoveFileExW` with replace). Leftover part files are cleaned up at the start of the next run.
- `std::fs::copy` uses `copy_file_range` on Linux and `CopyFileExW` on Windows. Large files use a chunked copy so progress callbacks work.
- **Timestamps:** set mtime/atime with `filetime`. **Permissions:** Unix mode bits are copied on Linux→Linux, and the Windows read-only attribute is kept. **ACLs, xattrs and ownership are not copied in v1** (documented).
- **Files that change during a copy:** stat before and after. Retry once, then warn "changed during backup".
- **Locked files (Windows):** files opened exclusively by another process are skipped with a warning. VSS is out of scope.
- **Online-only placeholders in a source** (e.g. a OneDrive or iCloud for Windows folder used as a source): reading them would force downloads. Rustash detects Windows cloud-placeholder attributes and by default skips online-only files with a warning.

### 5.6 Symlinks, special files

| Setting | Behaviour | Default |
|---|---|---|
| `skip` | Ignore symlinks (listed in preview) | **Yes** |
| `copy-link` | Recreate the link. Local Linux targets only; Windows needs Developer Mode or privilege, so Rustash falls back to skip with a warning | |
| `follow` | Copy the link's target, with cycle detection | |

Sockets, FIFOs and device files are always skipped. Cloud targets support `skip` and `follow` only.

### 5.7 Cross-platform path issues

- **Windows long paths:** Rust's std automatically uses the `\\?\` form for long paths in `std::fs`. Both exes are marked `longPathAware`, and `dunce` is used for display.
- **Case sensitivity:** Linux sources can hold `Report.txt` and `report.txt`, but NTFS, OneDrive, Google Drive (by name lookup), iCloud and FAT/exFAT drives are case-insensitive. Keys are normalised (Unicode NFC + case-fold) per target capability. **Collisions** are detected (first file copied, others reported). Case-only renames go through a two-step rename via a temp name.
- **Unicode:** compare in NFC (`unicode-normalization`) and write the source's exact name. This matters for iCloud, which may return decomposed names.
- **Invalid names per target:** Windows reserved names, trailing dot/space, `<>:"|?*`, and OneDrive/iCloud restrictions are reported at plan time as "skipped: name not allowed". Nothing is silently renamed in v1.

### 5.8 Concurrency, resumability, locking

- **Concurrency:** default 4 parallel file operations per local target and 3–4 per cloud target. Throttling (`429`/`503`, `Retry-After`, Google `userRateLimitExceeded`) is handled with exponential backoff plus jitter inside each backend.
- **Resumability:** the index updates per file, so a rerun only does what's left. Resumable upload sessions (Drive, Graph) are stored in SQLite and resumed if the source file is unchanged.
- **Locking:** one **per-source advisory lock file** (`fs4` / `fd-lock`), released by the OS if the process dies. If the lock is held, the CLI exits 4, or waits with `--wait`. The GUI shows "Running from terminal…" and **watches progress** by polling `runs`/`run_events` (SQLite WAL + `busy_timeout`).
- **Single GUI instance:** `tauri-plugin-single-instance`.
- **Cancellation:** `CancellationToken`. Temp files are removed, the run is marked `cancelled`, exit 130. The rclone sidecar is stopped gracefully.

---

## 6. Exclusion model

### 6.1 Data shape (per source, plus optional global defaults)

```toml
[sources.exclude]
folders     = ["node_modules", "Archive/Old", "/build"]
files       = ["secrets.txt", "/notes/scratch.md"]
extensions  = ["iso", "tmp", "part"]                      # no leading dot needed
patterns    = ["*.log", "**/.cache/", "!important.log"]   # gitignore syntax
max_file_size     = "4 GiB"   # optional
exclude_hidden    = false     # dotfiles on Linux, Hidden attribute on Windows
exclude_junk      = true      # Thumbs.db, desktop.ini, .DS_Store, ._*, ~$* Office lock files
respect_gitignore = false
case_insensitive  = "auto"    # auto = true on Windows, false on Linux
```

The GUI shows four friendly lists (Folders, Files, Extensions, Advanced patterns) plus toggles. Pickers write **source-relative** paths.

### 6.2 Matching semantics

Everything compiles into **one ordered gitignore-style matcher** (`ignore::gitignore::GitignoreBuilder`, built on `globset`).

| UI field | Compiled to | Notes |
|---|---|---|
| `folders: "node_modules"` | `node_modules/` | No slash: matches that folder name **anywhere** |
| `folders: "Archive/Old"` / `"/build"` | `/Archive/Old/`, `/build/` | Contains a slash or starts with `/`: **anchored** to the source root |
| `files: "secrets.txt"` | `secrets.txt` (files only) | Same anchoring rule |
| `extensions: "iso"` | `*.iso` | Case-insensitive by default |
| `patterns` | verbatim | Full gitignore syntax incl. `**`, `!` |

**Evaluation order** (later wins, as in gitignore): built-in junk → global defaults → source extensions → folders → files → source patterns (last, so `!` can re-include) → non-path filters (size, hidden, symlink policy).

**Documented gotcha (same as git):** a file inside an **excluded directory** cannot be re-included, because the walker never enters that directory. The preview flags negations that can never match.

Paths are matched as source-relative and `/`-separated on both OSes.

### 6.3 Live preview

- **GUI:** as rules are edited (debounced ~300 ms), a scan-only pass streams a tree: included, excluded (greyed out, with the reason, e.g. *"rule `*.log` (Patterns #1)"*), and **per-rule hit counts**. Zero-hit rules are highlighted as likely typos. There is a time/entry budget with partial results, and the work can be cancelled.
- **CLI:** `rustash preview --source Documents [--excluded-only]`.
- The preview also lists target files that are **now excluded** (for the opt-in purge).

---

## 7. Storage: config, state and secrets

### 7.1 Recommendation: hybrid, three files with three jobs

| Data | Format | Why |
|---|---|---|
| **Configuration** | **TOML** (`config.toml`) | Small, hierarchical, occasionally hand-edited. Supports comments and has excellent serde support. **`toml_edit` preserves comments/formatting**, so GUI saves don't destroy hand edits. Diff-friendly. |
| **State** (file index, remote id cache, runs, events, upload sessions) | **SQLite** (`state.db`, `rusqlite` with `bundled`) | Large, written incrementally while running, needs transactions, crash safety, queries, and concurrent GUI-reader / CLI-writer (WAL). |
| **Secrets** | **Encrypted vault** (`vault.bin`) + Rustash's private, rclone-encrypted `icloud.rclone.conf` (§9.4) | Kept out of config so config can be exported or shared safely. |

**Why not one format for everything:** JSON has no comments and is unpleasant to hand-edit. YAML has whitespace and type-coercion pitfalls, and the long-standing `serde_yaml` has been unmaintained since 2024. SQLite-only makes config opaque to users. TOML-only can't hold a crash-safe 200k-row index.

**Coordination:** the GUI writes `config.toml` atomically via `toml_edit`. The core watches it (`notify`) and reloads on hand edits, with a validation banner if an edit is invalid. The CLI reads it fresh on every invocation. Sources and targets have **stable generated ids** (short ULIDs), so renames don't orphan history.

### 7.2 File locations (`directories` crate)

| | Linux (XDG) | Windows |
|---|---|---|
| Config | `~/.config/rustash/config.toml` | `%APPDATA%\rustash\Rustash\config\config.toml` |
| State DB, vault, rclone conf | `~/.local/share/rustash/` (vault and rclone conf `0600`) | `%LOCALAPPDATA%\rustash\Rustash\data\` |
| Logs | `~/.local/state/rustash/logs/` | `%LOCALAPPDATA%\rustash\Rustash\data\logs\` |
| Locks | `$XDG_RUNTIME_DIR/rustash/` (fallback: data dir) | data dir |

`ProjectDirs` qualifiers are `dev` / `rustash` / `Rustash` (confirmed in Phase 1). `RUSTASH_CONFIG` / `--config` override the config path and `RUSTASH_DATA_DIR` the state/lock directory, which together give a portable mode.

### 7.3 Sample `config.toml`

```toml
# Rustash configuration — safe to edit by hand; the app preserves comments.
version = 1

[settings]
theme              = "system"       # system | light | dark
compare            = "size-mtime"   # or "checksum"
mtime_tolerance_s  = 2
concurrency        = 4
symlinks           = "skip"         # skip | copy-link | follow

[settings.safety]
max_delete_percent   = 25           # deletion limit (D5) — ask once per run when exceeded
max_delete_count     = 1000
trash_retention_days = 30           # D1
deletion_mode        = "trash"      # trash | permanent (advanced)

# Global provider switches (D3). When false, the provider is hidden everywhere
# except this toggle in Settings, and its existing targets are skipped (see §7.4).
# One account per provider (D6): sign-in state/tokens live only in the vault.
[providers.icloud]
enabled = true

[providers.gdrive]
enabled = true

[providers.onedrive]
enabled = false

[defaults.exclude]
exclude_junk = true
patterns     = ["*.tmp", "~$*"]

[[sources]]
id                  = "src_01JE8R2K"
name                = "Documents"
path                = "/home/athy/Documents"
include_in_run_all  = true          # D9 — the only per-source on/off concept

  [sources.exclude]
  folders    = ["node_modules", ".venv", "Archive/Old"]
  extensions = ["iso"]
  patterns   = ["*.log", "!keep.log"]

  [[sources.targets]]
  id   = "tgt_01JE8R7A"
  kind = "local"
  path = "/run/media/athy/Backup/Documents"

  [[sources.targets]]
  id   = "tgt_01JE8R7B"
  kind = "icloud"
  path = "Rustash/Documents"        # relative to iCloud Drive root

  [[sources.targets]]
  id   = "tgt_01JE8R7C"
  kind = "onedrive"                 # provider disabled → kept, skipped, flagged
  path = "Documents"                # relative to Apps/Rustash/
```

Advanced (not in the UI): `[providers.gdrive] client_id = "…"` overrides the shipped OAuth client, for people building from source with their own registration.

**Validation** (on load and in `rustash doctor`):
- each source has ≥ 1 target;
- at most one target per cloud kind per source;
- ids are unique;
- no target lies inside its own source, and no source lies inside its target;
- paths are absolute.

Errors are friendly, include line numbers (`toml_edit` spans), and use exit 2.

### 7.4 Disabling a provider: what happens to existing targets

When a provider is switched off in Settings:

1. **Config is not rewritten.** Existing targets of that kind stay in `config.toml` untouched, so switching the provider back on restores everything exactly, including the file index and remote ids.
2. **Runs skip them.** They are reported as `skipped: <provider> disabled`, which is not a failure (exit 0 if nothing else went wrong). If a run ends up with *no* runnable targets at all, the exit code is 6.
3. **UI hides them** per D3: they disappear from destination pickers and target lists. Because a backup tool must not silently stop backing something up, the evidence lives in two places only:
   - the **Settings toggle** itself, which says *"Disabled — 2 sources have OneDrive destinations that will be skipped"*;
   - the **run summary** line.

   If a source is left with **zero active targets**, its card shows one neutral line, *"No active destinations"*, and Run all skips it. That line is about the source being unrunnable, not about the hidden provider.
4. **Sign-in is kept.** Disabling does not delete the provider's tokens. The toggle dialog offers an optional **"Also sign out and remove saved credentials"** checkbox.
5. Turning a provider off **never deletes anything at the remote**.

### 7.5 SQLite schema (initial)

```sql
PRAGMA journal_mode = WAL;
PRAGMA foreign_keys = ON;

CREATE TABLE runs (
  id            INTEGER PRIMARY KEY,
  trigger       TEXT NOT NULL CHECK (trigger IN ('gui','cli')),
  scope         TEXT NOT NULL,             -- run_all | selected | all_sources
  dry_run       INTEGER NOT NULL DEFAULT 0,
  deletes_confirmed INTEGER,               -- NULL = not asked, 0 = declined, 1 = confirmed
  started_at    TEXT NOT NULL,             -- RFC 3339 UTC
  finished_at   TEXT,
  status        TEXT NOT NULL,             -- running|ok|partial|failed|cancelled|guarded
  pid           INTEGER, host TEXT, app_version TEXT
);

CREATE TABLE run_jobs (
  run_id        INTEGER NOT NULL REFERENCES runs(id) ON DELETE CASCADE,
  source_id     TEXT NOT NULL,
  target_id     TEXT NOT NULL,
  status        TEXT NOT NULL,             -- ok|partial|failed|skipped_disabled|unavailable|guarded
  files_copied  INTEGER DEFAULT 0, bytes_copied INTEGER DEFAULT 0,
  files_updated INTEGER DEFAULT 0, files_trashed INTEGER DEFAULT 0,
  files_skipped INTEGER DEFAULT 0, files_failed  INTEGER DEFAULT 0,
  excluded      INTEGER DEFAULT 0, duration_ms   INTEGER,
  error         TEXT,
  PRIMARY KEY (run_id, source_id, target_id)
);

CREATE TABLE run_events (
  id        INTEGER PRIMARY KEY,
  run_id    INTEGER NOT NULL REFERENCES runs(id) ON DELETE CASCADE,
  ts        TEXT NOT NULL,
  level     TEXT NOT NULL,                 -- info|warn|error
  source_id TEXT, target_id TEXT,
  kind      TEXT NOT NULL,                 -- copy_failed, name_invalid, case_conflict, …
  rel_path  TEXT, message TEXT
);

CREATE TABLE file_index (
  target_id   TEXT NOT NULL,
  rel_path    TEXT NOT NULL,               -- NFC, '/'-separated
  size        INTEGER NOT NULL,
  mtime_ns    INTEGER NOT NULL,
  blake3      BLOB,
  remote_id   TEXT,
  remote_hash TEXT,
  synced_at   TEXT NOT NULL,
  PRIMARY KEY (target_id, rel_path)
) WITHOUT ROWID;

CREATE TABLE remote_dirs (                 -- path → folder id cache (Drive/OneDrive)
  target_id TEXT NOT NULL, rel_path TEXT NOT NULL, remote_id TEXT NOT NULL,
  PRIMARY KEY (target_id, rel_path)
) WITHOUT ROWID;

CREATE TABLE trash_batches (               -- for 30-day pruning (D1)
  target_id TEXT NOT NULL, batch_path TEXT NOT NULL, created_at TEXT NOT NULL,
  PRIMARY KEY (target_id, batch_path)
);

CREATE TABLE upload_sessions (
  target_id TEXT NOT NULL, rel_path TEXT NOT NULL,
  session_url TEXT NOT NULL, expires_at TEXT NOT NULL,
  bytes_confirmed INTEGER NOT NULL, src_size INTEGER NOT NULL, src_mtime_ns INTEGER NOT NULL,
  PRIMARY KEY (target_id, rel_path)
);
```

Upload session URLs are pre-authenticated. They are **never logged**, and their rows are deleted on completion or expiry.

**Migrations:** `rusqlite_migration` (tracked with `PRAGMA user_version`). The DB is backed up to `state.db.bak-<v>` before any migration. Config migrations are keyed on the top-level `version` (old file kept as `config.toml.bak-v<n>`). History retention defaults to 200 runs, and `run_events` is capped in size.

### 7.6 Import / export

- **Export:** TOML (or JSON). **Secrets are excluded by default.** With `--with-secrets`, the vault entries are re-encrypted under a separate export passphrase (Argon2id + XChaCha20-Poly1305). The iCloud session is never exported; the user signs in again on the new machine.
- **Import:** validates, shows a diff, and flags paths that don't exist on this machine so they can be remapped (useful for Windows ↔ Linux).

---

## 8. Credential security: the vault

### 8.1 What is secret

- **Google Drive** and **OneDrive**: one OAuth refresh token (+ cached access token) each (D6). Rustash never sees Google or Microsoft passwords; sign-in happens in the system browser.
- **iCloud**: the Apple ID session that rclone's `iclouddrive` backend needs: Apple ID, password, and session cookies/**trust token**. These live in Rustash's **private rclone config, encrypted with rclone's config encryption**. The **random 256-bit key for that file is stored in Rustash's vault** and handed only to the sidecar process (§9.4).
- Shipped OAuth client IDs are **not** secrets (§9.1).

### 8.2 Options compared

| Approach | Unattended CLI? | Protects stolen vault/backup copy | Protects against malware running as the user | Notes |
|---|---|---|---|---|
| Secrets directly in OS keyring | Yes, while the session/keyring is unlocked | Yes | No | The OS does the crypto, not the app |
| **App vault + data key wrapped by OS keyring** | **Yes** | **Yes** | No | **Default (D4)** |
| App vault + Argon2id passphrase only | Via prompt / `--passphrase-command` | Yes | Weak once unlocked | Fallback where no keyring exists |
| Plaintext + file permissions | Yes | No | No | Rejected |

Honest limit: nothing here protects against malware running as the same user while Rustash can decrypt without a prompt. The vault defends against the common leaks: copied home folders, backups of the app data dir, stolen disks, committed dotfiles.

### 8.3 Design (LUKS-style keyslots)

```
vault.bin
├── header (plaintext, authenticated as AAD)
│   ├── magic "RSTV", format version, vault uuid
│   └── keyslots[]
│        ├── { type: "keyring", wrapped_dek, nonce }                # KEK = 32 random bytes in OS keyring
│        └── { type: "passphrase", kdf: argon2id{m,t,p}, salt, wrapped_dek, nonce }
└── payload: nonce (24 B) ‖ XChaCha20-Poly1305(DEK, secrets map, AAD=header)
```

- **DEK:** 256-bit random from `getrandom`. Each keyslot wraps the same DEK, so slots can be added or removed without re-encrypting the payload.
- **Cipher:** **XChaCha20-Poly1305** (`chacha20poly1305`, RustCrypto) with a fresh random 192-bit nonce per write.
- **KDF:** **Argon2id** (`argon2`), starting around m = 64 MiB, t = 3, p = 1. Parameters are stored in the header and tuned to about 0.5 s on the slowest target machine.
- **Keyring slot (D4):** via `keyring`, service `dev.rustash.vault`, account `kek-<vault-uuid>`. Backends: **Windows Credential Manager**, and **Linux Secret Service** over D-Bus (gnome-keyring, KWallet, KeePassXC). The kernel keyutils backend is not used, because it doesn't persist across reboots.
- **Atomic writes**, file mode `0600` on Linux.
- **In memory:** `secrecy::SecretBox`/`SecretString`, `zeroize::Zeroizing` for keys, redacted `Debug`. Decrypted values live only as long as an operation needs them.
- **Never log secrets:** redacted `Debug` impls, no header-level HTTP logging, and a unit test that scans captured logs for token-shaped strings.
- **The webview never receives secrets.** Tauri commands return status only ("Connected as …", "Needs sign-in"). OAuth and Apple sign-in run in Rust. The webview only collects the Apple ID, password and 2FA code and passes them straight through to Rust, never storing them in JS state longer than a single submit.

### 8.4 Default and the unattended tradeoff

- **Default (D4):** the vault is created with a **keyring slot**, and onboarding asks the user to set a **recovery passphrase**. A user can skip this, with a clear warning that losing the OS keyring means signing in again. Since the only secrets are re-obtainable sign-ins, skipping is safe, just inconvenient.
- **No keyring available** (minimal Linux, SSH/TTY session): use passphrase mode. Scripts can use `--passphrase-command "pass show rustash"` / `RUSTASH_PASSPHRASE_COMMAND`. An env-var passphrase is supported but documented as weaker.
- **Runs triggered by the user's own schedulers (D7):** on Linux, a systemd user timer or cron job can reach the Secret Service only while the login keyring is unlocked (i.e. after login). On Windows, a Task Scheduler task set to *"Run only when user is logged on"* can use Credential Manager. `rustash doctor` checks this and explains how to fix it. The other options (*run whether logged on or not*, or headless boxes) should use the passphrase command.

---

## 9. Destinations (backends)

### 9.1 Backend abstraction and provider registry

```rust
#[async_trait]
pub trait Backend: Send + Sync {
    fn kind(&self) -> BackendKind;               // Local | ICloud | GDrive | OneDrive
    fn capabilities(&self) -> Capabilities;      // case_insensitive, mtime_precision, hash_kind,
                                                 // server_side_move, max_file_size, invalid_names
    async fn probe(&self) -> Result<Health>;     // reachable? signed in? quota?
    async fn list(&self, root: &RelPath) -> Result<BoxStream<RemoteEntry>>;
    async fn mkdir_all(&self, path: &RelPath) -> Result<RemoteId>;
    async fn put(&self, path: &RelPath, src: &LocalFile, meta: &Meta,
                 progress: ProgressSink, resume: Option<ResumeToken>) -> Result<PutResult>;
    async fn set_meta(&self, path: &RelPath, meta: &Meta) -> Result<()>;
    async fn move_to(&self, from: &RelPath, to: &RelPath) -> Result<()>; // trash + case renames
    async fn remove(&self, path: &RelPath) -> Result<()>;               // trash pruning / permanent
}
```

A small **provider registry** in core combines `[providers.*].enabled`, the sign-in state and platform support. It answers two questions, *which destination kinds can the UI offer* and *which targets are runnable*, so neither the CLI nor the UI re-implements that logic.

**Shipping OAuth clients for a shared app (D3).** Athy, as the distributor, registers one Google OAuth client and one Microsoft Entra app. Their **client IDs are compiled into Rustash** (kept in `crates/rustash-auth/src/clients.rs`, overridable in config).

- **Public clients, no secret:** native-app OAuth (RFC 8252) treats installed apps as *public clients*. Security comes from **PKCE** plus the loopback redirect, not from a secret.
  - **Microsoft:** registered as a "Mobile and desktop" public client with no secret at all.
  - **Google:** the "Desktop app" client type still issues a `client_secret` value. Google's own docs say it is not treated as confidential for installed apps, so it is embedded like the client ID. We should check whether the token endpoint still needs it with PKCE.
- **Consequence:** anyone can copy these IDs. The worst case is someone else consuming our project's API quota or showing our app name in their consent screen. That is accepted practice for desktop apps and the reason the IDs are not kept secret.
- `docs/oauth-registration.md` is a runbook for Athy (step-by-step registration, consent-screen text, redirect URIs, scopes).

### 9.2 OneDrive (Microsoft Graph)

- **Registration (Athy, once):** Entra ID app registration (a free Entra tenant is enough).
  - Supported account types: **personal Microsoft accounts** (optionally also work/school).
  - Platform: *Mobile and desktop applications*, redirect `http://localhost` (any loopback port is allowed for public clients).
  - **Allow public client flows** = Yes (for device code).
- **Publisher verification** (linking a verified Microsoft partner account) removes the "unverified" label on the consent screen. For **work/school** accounts, many organisations block user consent to unverified multi-tenant apps. Personal accounts are unaffected. Recommendation: target personal accounts in v1 and do publisher verification only if work/school support is wanted.
- **Flow:** auth code + **PKCE** through the system browser and a one-shot loopback listener on `127.0.0.1:<random>`. The CLI also offers **device code** (`rustash auth login onedrive --device-code`). Uses the `oauth2` crate.
- **Scopes:** **`Files.ReadWrite.AppFolder offline_access User.Read`**. Rustash only sees **`Apps/Rustash`**, so the consent screen is less alarming and the risk is lower. Work/school app-folder behaviour needs verification if that is ever enabled.
- **Tokens:** refresh tokens can **rotate**. The newest one is persisted to the vault *before* using the access token. `invalid_grant` ⇒ "Needs sign-in", exit 3.
- **Uploads:** simple `PUT …:/content` for small files. **Upload sessions** (chunks that are multiples of **320 KiB**, resumable) above ~4 MiB. Set `fileSystemInfo.lastModifiedDateTime`.
- **Integrity:** `quickXorHash` (small algorithm; use a crate if a maintained one exists, else implement from Microsoft's reference).
- **Trash moves:** `PATCH` with a new `parentReference`, which is server-side. **Verify:** `delta`. **Throttling:** `429`/`503` + `Retry-After`.

### 9.3 Google Drive (Drive API v3)

- **Registration (Athy, once):** a Google Cloud project with the Drive API enabled, an OAuth consent screen (External), and an OAuth client of type **Desktop app**. Loopback redirect `http://127.0.0.1:<port>` + **PKCE**.
- **Scope: `https://www.googleapis.com/auth/drive.file`.** This is a **non-sensitive** scope: Rustash only sees files and folders it created, which is exactly a backup target's needs. The broad `drive` scope is **restricted**, and distributing with it requires Google's full verification **including an annual third-party security assessment**. That is not viable for this project, so we don't use it.
- **What distribution with `drive.file` requires (to verify against Google's current rules at Phase 2):**
  - The consent screen must be set to **"In production"**. Apps left in **Testing** are limited to listed test users, and their **refresh tokens expire after 7 days**.
  - With only non-sensitive scopes, the sensitive-scope review and the 100-user cap for unverified apps should not apply. Google does run **brand verification**, which needs an app name, support email, **homepage URL, privacy policy URL**, and a verified **authorized domain**. Brand verification is needed to show the app logo, and Google increasingly expects it for production apps. It is a short review, not a security audit. **Per D11**, the homepage, privacy policy and terms are hosted as a static site on Athy's VPS at `https://static.scdevspace.com/rustash/`, with `scdevspace.com` verified in Google Search Console (Domain property) as the authorized domain. Support/privacy contact: `athy.scdev@gmail.com`. Consent screens show the publisher name **"Rustash"**.
  - API quota is **per Cloud project**, shared by every Rustash user. Default quotas are generous; request increases if usage grows.
- **`drive.file` ties visibility to the client ID.** If the client ID ever changes (new Cloud project), existing uploads become invisible to Rustash. **The shipped client ID must stay stable for the app's lifetime.** The verify pass warns ("remote empty but index has 40k files") instead of silently re-uploading.
- **Drive is ID-based** and allows duplicate names in one folder. Rustash keeps `remote_dirs` + `file_index`, always updates by file id, and verify reports duplicates rather than guessing.
- **Uploads:** multipart for small files, **resumable sessions** for large ones. Set `modifiedTime`. Integrity: `md5Checksum` (newer `sha256Checksum` may exist; check). **Trash moves:** `files.update` with `addParents`/`removeParents`, which is server-side.
- **Quotas:** backoff on `403 userRateLimitExceeded`/`429`. There is a **~750 GB/day upload cap per user**; a huge first backup becomes "quota reached — resumes next run", not a failure.
- **Device code:** Google allows only a limited scope list for device flow. As far as I know it includes `drive.file`; verify before relying on it for headless Linux.

### 9.4 iCloud Drive on Windows and Linux (D2)

**Constraint:** Apple publishes **no public API** for iCloud Drive outside Apple platforms. CloudKit Web Services covers an app's own containers, not the user's iCloud Drive. Every option below except (c) is unofficial.

| | (a) **Bundled rclone sidecar, `iclouddrive` backend, managed by Rustash** | (b) Native Rust client for iCloud's private web API | (c) iCloud for Windows synced folder |
|---|---|---|---|
| Windows | ✅ | ✅ | ✅ (official client) |
| Linux | ✅ | ✅ | ❌ none exists |
| Who maintains the Apple reverse engineering | rclone project (large, active community) | **Us**: Apple sign-in (SRP-based auth, 2FA, trust/session tokens) plus undocumented drive/upload endpoints, which other projects have needed emergency fixes for when Apple changed them | Apple |
| Robustness | Medium: unofficial, but fixes land upstream and we ship them by updating the pinned sidecar | Low–medium, and every Apple change becomes our incident | High |
| Effort | Moderate: sidecar lifecycle + rc client + sign-in UI | High, with indefinite maintenance | Low (it's just a local folder) |
| Consistency | **Same path on both OSes**, same engine semantics as other targets | Same on both OSes | Windows only, so Linux would need a second approach anyway |

**Recommendation for v1: (a), one approach on both Windows and Linux.**
- (b) means building and maintaining our own reverse-engineered Apple client, which is the most expensive and most fragile thing in the project.
- (c) cannot satisfy D2 on Linux, and running two different iCloud implementations would double the testing and support.
- Windows users who already run iCloud for Windows can simply add their `iCloudDrive` folder as a **plain Local target**. That needs no extra feature, and the docs mention it as the fallback if Apple breaks the web path.

**How (a) works**

1. **Sidecar:** Rustash ships `rustash-rclone`, a **slim rclone build** made in CI from a **pinned upstream release tag**, containing only the `local` and `iclouddrive` backends. rclone supports custom builds that import only selected backends. It is started on demand with `rclone rcd`:
   - `--config <data_dir>/icloud.rclone.conf`, Rustash's private config. The user's own rclone setup is never read or touched;
   - an rc listener on `127.0.0.1` with a random port and random per-launch `--rc-user/--rc-pass`;
   - the sidecar is killed when the run ends.
2. **Rustash's engine stays in charge.** Rustash does **not** call `rclone sync`. The `ICloudBackend` implements our `Backend` trait over rclone's remote-control API: `operations/lsjson`, `operations/mkdir`, `operations/copyfile` (local → `icloud:`), `operations/movefile` (trash), `operations/deletefile` (pruning), with `_async` jobs and `core/stats` for byte progress. Exclusions, planning, deletion limit, trash, history and exit codes are therefore identical to every other target.
3. **Sign-in inside Rustash's UI.** rclone's config system has a non-interactive, step-by-step mode: `config/create` / `config/update` over rc with `nonInteractive`, `continue`, `state`, `result`. Rustash drives it:
   - Settings → iCloud → *Sign in*: the user enters Apple ID and password;
   - Apple sends a code to the user's trusted device; Rustash asks for the **6-digit 2FA code**;
   - rclone exchanges it and stores the session cookies + **trust token** in the private config.

   The user never sees rclone, a terminal, or a config file. The CLI equivalent is `rustash auth login icloud`, which prompts on a TTY.
4. **Encryption at rest:** the private rclone config uses **rclone's built-in config encryption**. Its password is a random 256-bit value stored in **Rustash's vault** and passed to the sidecar only through the child's environment (`RCLONE_CONFIG_PASS`), never through argv or disk. When rclone refreshes cookies or tokens, it rewrites its own encrypted file, so session refresh needs no round-trip through our vault.
   - *Candid note:* the iCloud secrets are encrypted with rclone's scheme (NaCl secretbox, key derived from that random password), not directly with our XChaCha20 vault. The key is ours and lives in our vault, so the at-rest guarantee is equivalent. We accept this to avoid fighting rclone over who owns refreshed session state.
5. **Re-auth cadence (be upfront in the UI):**
   - Apple's trust token for this kind of "trusted browser/session" sign-in expires after **about 30 days** (rclone documents it as roughly a month; Apple doesn't publish a guarantee). After that, rclone must sign in again, which **requires a fresh 2FA code** from a trusted device.
   - Rustash tracks the token's age. It shows *"iCloud sign-in expires in 5 days"* in Settings and in `rustash status`, and sends a desktop notification near expiry. Once expired, iCloud targets fail with exit **3** and a one-click *Re-verify* action.
   - **Scripted/unattended iCloud backups will stop working roughly monthly until the user re-verifies.** This cannot be engineered away while Apple offers no API.
   - Apple can also invalidate sessions earlier, e.g. after a password change, security events, or many sign-ins.
6. **Incompatible account settings (checked at sign-in with a clear message):**
   - **Advanced Data Protection (ADP) must be OFF.** With ADP on, iCloud Drive data is end-to-end encrypted and not reachable through the web endpoints rclone uses.
   - **"Access iCloud Data on the Web" must be ON** (Apple ID / iCloud settings). **Spike lesson (2026-12-02):** with it OFF, Apple ID + 2FA sign-in still *succeeds*; only the first Drive call fails, with `requestPCS(iclouddrive): HTTP 412 "User has not disabled iCloud DRS."` (DRS = iCloud Data Recovery Service, i.e. ADP is off, so Apple refuses the ADP-only `/requestPCS` key request). Therefore:
     - sign-in is only reported as successful after a **Drive probe** (list the root) passes;
     - the 412 DRS response is mapped to the message *"Turn on Access iCloud Data on the Web"* (iPhone: Settings > [name] > iCloud);
     - after any account-setting change the saved session is **discarded**: re-sign-in **and** clear the sidecar's `--cache-dir`. rclone caches the account's `webservices` map (incl. `pcsRequired`) and reuses it without revalidating, so a stale session fails with `requestPCS ... HTTP 421` (`/requestPCS` has no re-auth retry upstream). *Re-verify* in Settings does both.
   - The Apple ID must have **2FA** (standard today). Managed Apple IDs (school/work) may be restricted.
7. **Capabilities (spike-confirmed on Arch, 2026-12-03, rclone v1.76.0):**
   - mtime is **preserved on upload at 1 s precision** and kept by server-side moves; unchanged files are skipped by size+mtime. The index still records the source mtime per upload as a safety net.
   - **No content hashes** (§5.3): size+mtime only.
   - **Case-insensitive** (`CaseInsensitive: true`). A case-sensitive Linux source can hold `Report.txt` and `report.txt`: the planner must detect these **case-only collisions** (copy the first, report the rest) and turn case-only renames into the two-step rename of §5.7.
   - NFC names come back unchanged (no NFD rewriting observed); keep NFC comparison anyway.
   - Server-side `movefile` works (trash moves need no re-upload).
8. **Throughput and latency (spike-measured):**
   - Single-stream upload ≈ **2.3 MiB/s** (8 MiB file). Parallel transfers matter: start iCloud at concurrency 2–3 and tune with live tests (iCloud is less tolerant of parallelism than Graph/Drive; back off on throttling).
   - **Metadata operations are slow:** `mkdir` ≈ 10 s, server-side move ≈ 11 s, delete ≈ 4 s, small upload ≈ 3 s, list ≈ 1–3 s. Consequences:
     - create the directory tree **once per run** from the plan, in parallel where independent, and **cache known directories** (`remote_dirs`) instead of `mkdir`-before-every-file;
     - **trash moves cost real time** (~10 s each): run them in parallel at the end of the job, prefer moving a whole deleted directory over its files one by one, and show trash progress separately so a large delete does not look hung;
     - avoid per-file listings; list each directory at most once per verify pass.

**Bundling, size and licensing**
- **Size:**
  - A full rclone release binary is roughly **50–70 MB** uncompressed, depending on version and platform.
  - The **slim `local` + `iclouddrive` build** measured **18.5 MiB** on linux-amd64 and **19.0 MiB** on windows-amd64 (rclone v1.76.0; full build 81.8 / 82.2 MiB), about 7.5 MB gzipped.
  - The installer compresses it further. The Tauri GUI and CLI themselves add roughly ~10–15 MB.
- **Licensing:** rclone is **MIT**, and its Go dependencies are permissive (BSD/MIT/Apache-2.0; we'll confirm with `go-licenses`). Bundling an MIT binary as a separate process is straightforward: ship rclone's licence plus a generated `THIRD-PARTY-NOTICES` file in the installer and *About* screen, and state that it is a modified (feature-trimmed) build of rclone vX.Y.Z.
- **Updates:** the rclone tag is pinned in `tools/rclone-build/`. If Apple breaks something and rclone fixes it upstream, we bump the tag and ship a Rustash update (Windows auto-updater; AUR/AppImage releases on Linux).
- **Arch packaging:** use the bundled slim build too, rather than depending on the system `rclone` package. That keeps behaviour identical across platforms and avoids drift when Arch ships a version we haven't tested.
- **Windows:** v1 ships unsigned (D12). Unsigned Go binaries sometimes trigger antivirus heuristics, so false positives will be reported to vendors if they appear. If signing is adopted later, sign the sidecar along with the app.

### 9.5 Native backends vs rclone for Google Drive/OneDrive

The sidecar now ships anyway, so it is fair to ask whether it should handle Drive and OneDrive too. **Recommendation: no, keep those native.**
- Our own OAuth with shipped public clients gives the simplest *Sign in* experience and least-privilege scopes.
- Refresh tokens stay in our vault. OneDrive's rotating refresh tokens would otherwise live inside rclone's state.
- We get exact typed progress and provider hashes.

rclone stays scoped to the one job only it can do (iCloud). If native Drive/OneDrive slips, the rclone `drive`/`onedrive` backends are a fallback behind the same trait, at the cost of a bigger sidecar build.

---

## 10. Logging, notifications, tray, updates

### 10.1 Scheduling: out of scope (D7)

Rustash has no scheduler and creates no timers, launch agents or scheduled tasks. Users run `rustash run` from their own scripts and OS schedulers (§4.4). The docs contain one example each for Task Scheduler, systemd user timers and cron.

### 10.2 Logging and history

- `tracing` + `tracing-subscriber` with a rolling file appender (`tracing-appender`) keeping 7–14 days. `-v`/`-vv` raise CLI stderr verbosity. rclone sidecar output is captured into the same log at a filtered level, with its auth-related lines redacted.
- **History** UI from SQLite: per-run status, per-target counts, and whether the deletion confirmation was asked and answered. Drill-down shows warnings and errors.

### 10.3 Notifications and tray

- **Notifications:** `tauri-plugin-notification` for GUI runs and iCloud sign-in expiry. The CLI's opt-in `--notify` (`notify-rust`) is useful for scripted runs.
- **Tray** (Phase 4, optional): Run all, last status, Open. Linux tray support depends on the desktop's StatusNotifierItem support (e.g. Waybar's tray module on Hyprland); the app must work fully without it.

### 10.4 Auto-update

- **Windows:** `tauri-plugin-updater` with signed manifests on GitHub Releases. It updates GUI, CLI and rclone sidecar together.
- **Linux:** the updater is disabled for the AUR package (pacman/AUR handles updates). For **AppImage**, either enable the updater or rely on AppImageUpdate; decide in Phase 4.

---

## 11. Packaging and distribution (Windows + Linux, D8)

| Platform | Artifacts | Notes |
|---|---|---|
| Windows 10/11 x64 | **NSIS** installer (per-user, no admin) as primary. MSI optional (for managed deployment) | Installs `rustash-gui.exe`, `rustash.exe`, `rustash-rclone.exe` and adds the CLI to the user `PATH`. WebView2 is preinstalled on Win 11; the bootstrapper handles Win 10. **Ships unsigned (D12).** SmartScreen will show *"Windows protected your PC"*, and the user guide shows how to continue with *More info → Run anyway*. Code signing (e.g. a cloud signing service) remains a future option and would cover all three binaries. |
| Arch Linux (primary) | **AUR**: `rustash` (build from source; also builds the slim rclone via Go) and/or `rustash-bin` (release tarball) | Installs `/usr/bin/rustash`, `/usr/bin/rustash-gui`, `/usr/lib/rustash/rustash-rclone`, `.desktop`, icons, completions. Depends on `webkit2gtk-4.1`; Secret Service provider optional. |
| Other Linux | **AppImage** (portable). `.deb` optional via tauri-bundler | Build the AppImage in CI on an **older Ubuntu LTS** for glibc compatibility. Building AppImages on rolling Arch has known linuxdeploy/strip problems (seen in RecallStack). |

---

## 12. CI (GitHub Actions)

- **Matrix:** `ubuntu-22.04` (Linux tests + AppImage), `windows-latest`, plus an **`archlinux` container job** that builds the PKGBUILD with `makepkg` to catch packaging breakage early.
- **Every PR:** `cargo fmt --check`, `cargo clippy --workspace --all-targets -D warnings`, `cargo test --workspace` (Linux + Windows, because path, case and long-path behaviour differ), `cargo deny check` (licences + RustSec), and frontend `npm ci && npm run typecheck && npm test`.
- **rclone sidecar job:** builds the slim rclone from the pinned tag with the pinned Go toolchain for both targets, records its size, and runs `go-licenses` to regenerate third-party notices. The result is cached by tag.
- **On tag:** `tauri-action` builds release artifacts, the updater manifest is signed, and the AUR PKGBUILD version/checksums are updated by a script.
- Toolchains pinned via `rust-toolchain.toml` and `mise.toml` (Node, Go).

---

## 13. Testing strategy

| Layer | What | Tools |
|---|---|---|
| Unit | Config parsing/validation/migrations, provider registry (enabled/disabled/unsupported), planner, deletion-limit math, ask-once state machine, `include_in_run_all` selection rules, name validation, NFC/case-fold, vault keyslots, redaction | std test, `insta` |
| Property | **Exclusions:** excluded dir ⇒ descendants excluded; separator independence; negation never re-includes under a pruned dir. **Planner:** applying the plan to an in-memory FS ⇒ target == filter(source); the second plan is empty | `proptest` |
| Differential | Our rules vs `git check-ignore` on generated corpora (Linux CI) | harness |
| Integration (local) | Real temp dirs: mirror / modify / rename / delete / re-mirror; trash folder contents + 30-day pruning (with a fake clock); limit tripped → confirm/decline paths; empty-source guard; case collisions; long paths (Windows CI); kill mid-copy ⇒ no partial files | `tempfile`, `assert_fs` |
| Backends | `FakeBackend` with injectable failures/latency/throttling; Graph/Drive HTTP clients against recorded responses; **rclone integration test** using the real sidecar against a **local** remote (exercises rcd lifecycle, rc calls, async jobs, encrypted config) | `wiremock`, sidecar |
| Live cloud (manual) | Opt-in tests against real accounts incl. iCloud (`RUSTASH_LIVE_TESTS=1`), run before each release; never in public CI | — |
| CLI | Output snapshots (`NO_COLOR`, non-TTY), JSON schema stability, exit codes, prompt behaviour on TTY vs non-TTY (`rexpect`/pty on Linux) | `assert_cmd`, `insta` |
| Frontend | Store logic, theme switching, hidden-provider rendering | `vitest`; WebDriver E2E later (RecallStack setup as reference) |
| Crypto | Known-answer, tamper (flipped header byte ⇒ fail), wrong passphrase ⇒ clean error | std test |

---

## 14. Key crates

Versions are deliberately not pinned here; pick current stable versions at scaffold time and lock them.

| Crate / tool | Purpose | Why |
|---|---|---|
| `tauri` v2 + `dialog`, `opener`, `notification`, `single-instance`, `updater`, `shell` (sidecar) plugins | GUI shell | §3.1 |
| `clap` v4 + `clap_complete` | CLI + completions | Standard |
| `dialoguer` (or a hand-rolled prompt) | The single y/N deletion prompt | Works with `indicatif` suspend |
| `tokio`, `tokio-util` | Async runtime, cancellation | HTTP, sidecar I/O, concurrency |
| `reqwest` (rustls) | Graph/Drive HTTP, rclone rc client | No OpenSSL packaging pain |
| `oauth2` | PKCE, code exchange, device flow, refresh | Provider-agnostic |
| `serde`, `serde_json` | Serialization | — |
| `toml`, `toml_edit` | Config read / comment-preserving write | §7.1 |
| `rusqlite` (`bundled`) + `rusqlite_migration` | State DB | Same as RecallStack |
| `ignore` (+ `globset`) | Walker + gitignore matcher | Fast, correct |
| `blake3`, `md-5` | Hashing; Drive checksum | — |
| *(QuickXorHash)* | OneDrive checksum | Crate status unverified; small to implement |
| `filetime` | Set mtimes | Cross-platform |
| `fs4` or `fd-lock` | Advisory locks | Released on crash |
| `directories` | Per-OS dirs | §7.2 |
| `notify` | Config file watcher | — |
| `unicode-normalization`, `dunce` | NFC; Windows path display | — |
| `chacha20poly1305`, `argon2`, `getrandom` | Vault crypto | RustCrypto |
| `keyring` | Windows Credential Manager / Secret Service | v3 needs explicit per-platform features, and a restructured next major has been in development; check at scaffold time |
| `zeroize`, `secrecy` | Wipe and redact secrets | — |
| `indicatif`, `anstream`/`owo-colors`, `comfy-table` | Terminal UX | `NO_COLOR`/TTY aware |
| `tracing`, `tracing-subscriber`, `tracing-appender` | Logging | Redactable |
| `thiserror`, `anyhow` | Errors (libs / bins) | — |
| `ulid`, `bytesize`, `humantime` | Ids, readable units | — |
| `notify-rust` | CLI notifications | Optional |
| `ts-rs` | Rust → TS types | §3.2 |
| `proptest`, `tempfile`, `assert_fs`, `assert_cmd`, `insta`, `wiremock` | Testing | §13 |
| **rclone** (Go, pinned tag, slim build) | iCloud Drive sidecar | §9.4; MIT |
| `cargo-deny`, `go-licenses` (tools) | Licence/advisory gates | CI |

---

## 15. UI outline (layout approved; functional checklist)

The mockup in `mockup/` is authoritative for look and layout. The real UI must cover:

1. **First-run onboarding (keep it short):**
   - Welcome.
   - *"Which cloud services do you use?"*: three checkboxes that set `[providers.*].enabled`. Unchecked providers never appear again outside Settings.
   - Set a recovery passphrase (skippable, with a warning).
   - Add your first source.
2. **Sources list:** cards with name, path, destination badges (only enabled providers), last run status/time, the **"Include in Run all" toggle** (default on), and per-card *Run* and *Dry run*.
   - The toolbar has **Run all** and **Dry run all**. Both act only on included sources, and their labels show the count ("Run all (3)").
   - Excluded cards are visually quieter but fully usable.
3. **Source detail:**
   - Destinations: add local folders; add iCloud / Google Drive / OneDrive only if enabled, at most one each, with sign-in inline if not yet connected. Validation requires at least one active destination.
   - **Exclusions** tab: four lists + toggles, a **live preview tree** with reasons and per-rule hit counts.
4. **Run view:**
   - per-target progress, current file, throughput, ETA, cancel;
   - the **single deletion-limit dialog** when guards trip (list of tripped jobs, expandable files, *Move to trash* / *Skip deletions this run*);
   - the separate empty-source dialog.
5. **History:** runs table with drill-down. Shows whether deletions were confirmed.
6. **Settings:**
   - **Appearance:** Theme System / Light / Dark.
   - **Cloud providers:**
     - each provider has an enable toggle, a *Sign in / Signed in as … / Sign out* control, and a note of how many destinations will be skipped if it's off;
     - iCloud additionally shows trust-token expiry and *Re-verify*, plus the ADP/web-access requirements.
   - **Safety:** deletion limit (percent + count), trash retention days, advanced permanent-delete mode.
   - **Backup behaviour:** compare mode, concurrency, symlinks.
   - **Security:** recovery passphrase, keyring status.
   - **Command line:** shows the CLI path and copy-paste examples for PowerShell / bash / fish.
   - **Logs** folder, **About** with third-party notices (incl. rclone).

---

## 16. Phased roadmap

Effort figures are rough focused-dev estimates, not commitments. **v1 = Phases 0–4.**

| Phase | Goal | Scope | Exit criteria |
|---|---|---|---|
| **0 — Decisions & iCloud spike** (~1–1.5 wks) | Remove the biggest unknown early | Scaffold the workspace, CI skeleton (Linux + Windows + Arch container), toolchains, licence. **iCloud spike:** build slim rclone from a pinned tag on both OSes, drive `rcd` + non-interactive `config/create` with Apple ID + 2FA from a test harness, list/upload/move/delete a file, measure binary size and mtime support, observe token expiry handling. **Web presence (D11):** static site on Athy's VPS (`https://static.scdevspace.com/rustash/`) with homepage, privacy policy and terms; `scdevspace.com` verified in Google Search Console; publisher name "Rustash". Then start the OAuth registrations (Google brand verification can take days) | Spike works on Windows **and** Arch; go/no-go on §9.4 recorded. **Status 2026-12-03:** scaffold, CI skeleton, licence, site and OAuth runbook done; iCloud spike **GO on Arch** (D13), Windows pending; site URLs and contact email set for `static.scdevspace.com/rustash`, GitHub Pages workflow removed, VPS deploy guide added; `scdevspace.com` verified in Search Console (Domain property); Google Desktop OAuth client created (Testing mode); VPS deployment, Google brand verification and Microsoft registration pending |
| **1 — Engine + CLI, local targets** (~3–4 wks) | Trustworthy local mirror from the terminal | Config (TOML + validation + provider registry), exclusions + `preview`, scanner, planner, **plan-all-then-confirm-once guards**, trash folder + 30-day pruning, atomic copies, SQLite state/history, locking, cancellation. CLI `run` (with `include_in_run_all` / `--source` / `--all-sources` semantics, TTY prompt vs `--yes`), `preview/list/status/history/doctor/config/completions`, json/ndjson, exit codes. Shell helpers. Unit + property + integration tests on both OSes | Daily-driver CLI backups to an external drive on Linux and Windows. **Status 2026-12-03:** implemented on branch `phase-1`; unit, property and integration tests pass on Linux (Arch). Windows code paths (long paths, read-only files, Hidden/placeholder attributes, NTFS case handling) are written but untested until the Windows CI job runs. Implementation notes: the `Backend` trait is synchronous (cloud backends wrap their async clients; §9.1 sketch was `async_trait`); the percentage deletion rule only applies above 10 files (the count rule always applies); an unavailable target counts as exit 1 when other targets ran, exit 6 only when nothing ran; a non-empty target folder without a `.rustash-job` marker (or with another job's marker) joins the single confirmation and is left untouched if declined; `RUSTASH_DATA_DIR` relocates state and locks. `--notify` and log files are Phase 4 |
| **1b — GUI (local)** (~2–3 wks) | The mockup becomes the app | Tauri app from the approved layout: onboarding, sources with Run-all toggle, local destinations, exclusion editor + live preview, run view with the single confirmation dialog, history, settings incl. **light/dark/system theme**, "watch CLI run" | Everything from Phase 1 is possible in the GUI. **Status 2026-12-03:** implemented on branch `phase-1b` (Linux/Arch verified, Windows untested). Onboarding, dashboard (Run-all switches, Run all / Dry run all, per-source menu), source editor (multiple local destinations, cloud shown only when enabled and not saveable until its phase, exclusions with a real folder tree and a live engine preview), run view with streamed progress, speed, Cancel, dry-run modal and the single deletion-limit dialog, history from SQLite, settings (theme persisted + follows the OS, limits, providers, config import/export), accounts placeholder, automation script builder. A real local backup, the confirmation (both answers), cancellation and a concurrent CLI run were exercised end-to-end through the GUI by `tools/gui-shots/run.sh`. Notes: "watch CLI run" shows the source as running from the terminal (lock holder + running-runs banner, polled every 3 s) rather than live per-file progress, because the engine writes job rows at the end; per-source mirror/symlink overrides from the mockup are omitted (global-only in v1, §5.4); "Duplicate" opens a prefilled editor without destinations |
| **2 — Vault + OneDrive + Google Drive** (~4–6 wks) | Native cloud mirroring with one-click sign-in | `rustash-vault` (keyring default + recovery passphrase, export). `rustash-auth` with shipped public client IDs (PKCE loopback + device code). OneDrive (AppFolder, upload sessions, quickXorHash, server-side trash moves, delta verify). Google Drive (`drive.file`, path↔id cache, resumable uploads, md5, server-side trash moves). Provider enable/disable end-to-end (hidden in UI, skipped in runs). Google consent screen in production + brand verification | 50k-file source mirrored to both clouds; a mid-run kill resumes cleanly; a re-run is a no-op; a fresh user can sign in without any setup **Status 2026-12-03:** implemented on branch `phase-2` (Linux/Arch; Windows untested), verified against a local fake of the Microsoft identity platform + Graph and Google OAuth + Drive (`crates/rustash-fakecloud`); **no real account has been signed in yet**: the live checks are in `docs/phase-2-live-checks.md`. Done: `rustash-vault` (XChaCha20-Poly1305 `vault.bin` with a random data key wrapped by keyslots: OS keyring (default) and Argon2id recovery passphrase; rotation, tamper detection, encrypted export/import, `--passphrase-command` / `RUSTASH_PASSPHRASE_COMMAND`, `RUSTASH_NO_KEYRING=1`); `rustash-auth` (PKCE S256 loopback redirect, device code, refresh incl. Microsoft refresh-token rotation, tokens only in the vault; Google client secret read at build/run time from `RUSTASH_GOOGLE_CLIENT_SECRET` or git-ignored `secrets/google-client-secret.txt`, else "not configured in this build"; Phase 4 added the separate Google device client, D14); OneDrive backend (app folder, simple PUT ≤4 MiB, upload sessions in 320 KiB multiples, quickXorHash verify, `PATCH` trash moves, delta listing, 429/503 `Retry-After` + backoff); Google Drive backend (`drive.file`, path↔id cache + `remote_dirs`, multipart/resumable uploads, md5 verify, `addParents/removeParents` trash moves, duplicate names reported and left alone, serialised folder creation); resumable uploads stored in SQLite `upload_sessions`; accounts table (email, quota, needs-reauth) so status works without unlocking; exit 3 when a sign-in is missing/revoked or the vault is locked; CLI `account login/logout/status [--check]` (`--device-code`, `--no-browser`) and `vault status/set-/change-/remove-passphrase/add-/remove-keyring-slot/export/import`; GUI Accounts screen (browser sign-in, cancel, sign out, test, re-auth, quota bars) and vault card (unlock, recovery passphrase, keyring switch, backup), editor cloud destinations (enabled + signed in), dashboard sign-in notes. Notes: the `Backend` trait stays synchronous (ureq, no async runtime); test-only endpoint/browser/keyring overrides exist only in debug builds; the 50k-file run, Google consent-screen production status and brand verification remain open (live) |
| **3 — iCloud (Windows + Linux)** (~3–4 wks) | D2 delivered | `rustash-rclone` crate (sidecar lifecycle, rc client, encrypted private config with key in vault). `ICloudBackend` over rc. Sign-in UI with 2FA, ADP/web-access checks, trust-token expiry tracking + notifications + re-verify. CI slim-build job + notices | iCloud mirror works on Windows and Arch from the GUI and CLI. Expiry and re-auth paths are tested live. **Status 2026-12-03:** implemented on branch `phase-3` (Linux/Arch; Windows untested). Verified with the **real slim rclone sidecar** writing to a local folder that stands in for iCloud Drive, and a **fake rc server** playing Apple's side of the sign-in (`rustash-fakecloud icloud`: 2FA, SMS, re-verify, 412 / 421 / expired trust / ADP); **no Apple ID has been signed in yet**: the live checks are in `docs/phase-3-live-checks.md`. Done: `rustash-rclone` (rcd on 127.0.0.1 with a random port and random rc user/pass, config/cache/log in a private 0700 `<data>/rclone/`, config encrypted in rclone's own format with a random key kept in the vault and passed only via `RCLONE_CONFIG_PASS`, user `RCLONE_*` variables stripped, health check, `core/quit` + kill on stop, restart after a crash, a process-wide registry stops sidecars on hard exits; sidecar found next to the executable (Tauri `externalBin`), in `../lib/rustash/`, via `RUSTASH_RCLONE`, or in `target/rclone-slim/` for dev builds); sign-in with non-interactive `config/create`/`config/update` (code, `sms` + phone choice, wrong code keeps the session, Drive root listed before success), re-verify reuses the saved password, 412 → "Turn on Access iCloud Data on the Web", 421/stale → session discarded + cache cleared, ADP time-out explained, `needs_reauth` recorded on any failure that leaves no usable session; `ICloudBackend` (no hashes, 1 s mtime, case-insensitive, recursive list once per job, cached mkdir, folder tree created level by level in parallel, 3 parallel transfers as rc jobs with `core/stats` progress and `job/stop` on cancel, trash folders created first then parallel server-side `movefile`, whole deleted folders moved with one `sync/move`, never `rclone sync`); trust countdown (30 days, reminder from 5 days, `account status` exit 3 when re-verify is needed, stderr reminder before runs, GUI `reminders` hook → dashboard banner); CLI `account login icloud` (`--apple-id`, `--new-session`, `--password-command` with codes on stdin), `logout icloud`, `status [--check]`, `doctor` shows the helper; GUI Accounts card and sign-in dialog per the mockup (Apple ID + password, 6 code boxes with paste, Text me instead, phone choice, Connected / Re-verify soon / Re-verify needed, Test, Re-verify, Disconnect), iCloud editor destination, trash progress line; provider enable/disable end to end; CI builds the sidecar on Linux + Windows and runs its tests with `RUSTASH_REQUIRE_RCLONE=1`; `rclone-sidecar.yml` writes rclone's licence + THIRD-PARTY-NOTICES (go-licenses, blocking) and builds a deb / NSIS bundle with the sidecar via `src-tauri/tauri.bundle.conf.json` (deb verified locally). Notes: desktop notifications are the dashboard banner + CLI reminder for now (a system notification needs `tauri-plugin-notification`, Phase 4 with the tray); Apple's real trust-token lifetime, the Windows run and the NSIS bundle are unverified; if the app is killed with SIGKILL the sidecar can outlive it until logout/reboot (no `unsafe` parent-death hook) |
| **4 — Polish & packaging** (~3 wks) | Shareable release | NSIS (+ optional MSI), unsigned (D12) with a SmartScreen *More info → Run anyway* section in the user guide, updater (Windows), AUR `rustash`/`rustash-bin`, AppImage, tray (optional), notifications, docs (user guide, OAuth runbook, scripting examples incl. scheduling snippets), accessibility pass, 100k+-file performance tuning | A new user on Windows or Arch can install, sign in, and back up without help **Status 2026-12-03:** implemented on branch `phase-4` (Linux/Arch verified; Windows packaging written but never built or installed). Done: Google clients split (Desktop for the browser, TVs/Limited Input for `--device-code`, D14), refresh uses the client that issued the token; packaging: NSIS per-user (`currentUser`, unsigned, WebView2 bootstrapper) with installer hooks that put `rustash.exe` on the user PATH (skipped for PATH ≥ 1000 characters), CLI and rclone sidecar as Tauri `externalBin`, deb + AppImage (built and inspected locally), portable tarball, `rustash.desktop`, hicolor icons, AUR `rustash` (source, rclone pinned by commit) and `rustash-bin` (tarball), both built with `makepkg` locally; MSI not done (optional); updater (`--features updater` + `tauri.updater.conf.json`) wired for Windows and AppImage but off until signing keys exist (`docs/release-checklist.md` §5), never in AUR builds; tray (status, Open, Run all, Dry run all, Quit; theme-matched icon), close-to-tray, system notifications (run finished/failed, deletion confirmation, iCloud re-verify, sign-in expired) only while the window is in the background; log files (daily rotation, 14 kept, secrets redacted, `--log-file`, `RUSTASH_LOG`/`RUSTASH_LOG_DIR`, shown in Settings and `doctor`); CLI `--notify`; docs: user guide, troubleshooting, release checklist; accessibility (tabs pattern with arrow keys, focus-visible rings, skip link, alert toasts, reduced motion, contrast to WCAG AA); performance: 100k files (512 B, warm cache, btrfs on LUKS) preview 0.12 s, dry run 0.17 s, no-op run 0.37 s, incremental 0.37 s, first copy 36.7 s after giving small files on local targets up to 4× workers (was 144.7 s; fsync-bound); `release.yml` (tag / dispatch → draft release, never publishes) and CI AUR checks; editor save bar and deletion-dialog polish. Open: Windows build/install test, MSI, real updater keys, AUR/website publishing, live sign-ins (release checklist) |
| Later | — | Restore browser, versioned retention UI, per-source deletion-limit override, more rclone-backed remotes, bandwidth limits, work/school Microsoft accounts with publisher verification | — |

---

## 17. Risks

| Risk | Impact | Mitigation |
|---|---|---|
| **Engine bug deletes data** | Critical | Trash folder by default (30 days), deletion limit with confirmation, empty-source hard guard, `.rustash-job` marker, mandatory first-run preview, property + idempotence tests, trash moves last and re-validated per file |
| **iCloud web path breaks** (Apple changes auth/endpoints; rclone needs a fix) | High: iCloud targets stop working until an update ships | Pinned + slim rclone, quick update pipeline (bump tag, release); live pre-release tests; clear in-app status. Windows fallback documented: add the iCloud for Windows folder as a Local target |
| **iCloud needs 2FA re-verification about monthly** | Medium: unattended iCloud backups stop until the user acts | Expiry countdown, notifications, exit 3 with a clear message, one-click re-verify. Set expectations in onboarding |
| **iCloud blocked by ADP** or "Access iCloud Data on the Web" off | Medium: iCloud unusable for those users (not Athy: ADP is off, D10; web access had to be switched on during the spike) | Drive probe at sign-in; map `requestPCS` 412 "User has not disabled iCloud DRS" to "Turn on Access iCloud Data on the Web"; explain plainly, never suggest weakening security silently; the user decides |
| Stale iCloud session after an account change (cached `pcsRequired`, `requestPCS` 421) | Medium: iCloud fails until re-sign-in | *Re-verify* discards the session and clears the sidecar cache; map 421 from `requestPCS` to "sign in again" |
| **iCloud is slow** (≈2.3 MiB/s per stream; mkdir/move ≈10 s each) | Medium: first backups and large deletes take long; runs may look hung | Directory cache + one-time tree creation, parallel transfers and trash moves, directory-level trash moves, separate progress for metadata phases, honest ETAs |
| Case-only name collisions on case-insensitive iCloud from a Linux source | Low–Medium: one of the colliding files is not backed up | Planner detects and reports collisions (§5.7, §9.4 item 7); preview lists them |
| Apple account security heuristics (repeated sign-ins from a new client) | Low–Medium | Reuse the trust token, never sign in more often than needed, back off on auth errors |
| Google production/brand verification needs a homepage, privacy policy, domain | Medium: blocks sharing Drive support | Phase 0 task (D11): static site on Athy's VPS (`static.scdevspace.com/rustash`) + Search Console domain verification (`scdevspace.com`); publisher name "Rustash" |
| `drive.file` + client ID change ⇒ uploads invisible | Medium | Client ID frozen for the app's lifetime; verify warns before re-uploading |
| Shared OAuth project quota (all users on Athy's project) | Low–Medium | Backoff, request quota increases, `client_id` override for power users |
| Microsoft work/school tenants block unverified apps | Low (personal accounts are the v1 target) | Publisher verification later if needed |
| OneDrive refresh-token rotation lost on crash | Medium | Persist the new token atomically before use; re-auth path |
| Drive 750 GB/day cap; throttling everywhere | Medium | Backoff, resumable sessions, "resumes next run" status |
| WebKitGTK quirks (Wayland/NVIDIA); system theme detection on tiling WMs | Low–Medium | `WEBKIT_DISABLE_DMABUF_RENDERER=1` note; explicit Light/Dark override; test on Athy's Hyprland early |
| Keyring unavailable for scripted runs on Linux | Medium | Passphrase-command fallback; `doctor` diagnosis |
| Windows SmartScreen / antivirus flags (unsigned exe, Go sidecar) | Medium for a shared app | Ship unsigned (D12) with clear *More info → Run anyway* docs; report AV false positives; code signing as a future option |
| Hiding disabled providers makes users forget a target is being skipped | Low–Medium | Skip count shown on the Settings toggle and in every run summary; "No active destinations" on sources left with nothing |

---

## 18. Open questions for Athy

None. All questions are answered (D1–D12).

---

*Prepared by Zoe for Diana / Athy. Next step: Phase 0, starting with the iCloud spike and the OAuth registrations, since both have external lead time.*
