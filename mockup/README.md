# Rustash: clickable UI mockup (v2)

This is a clickable mockup of the Rustash desktop GUI for **Windows and Linux**. **Nothing in it works for real.** All data is fake and kept in memory, and reloading the page resets it. Nothing reads or writes disk, and nothing touches the network.

v2 applies Athy's decisions from 2026-12-02: no macOS, iCloud on Windows and Linux, cloud providers you can switch on and off, a deletion limit that asks once, no scheduling, a per-source "Include in Run all" switch, and simpler first-run onboarding.

## Open it

Double-click `index.html`, or run:

```sh
xdg-open mockup/index.html      # Linux
start mockup\index.html         # Windows
```

You don't need a build step, a server or an internet connection. The mockup is plain HTML, CSS and JS with system fonts and inline SVG icons.

Click **Mockup notes** in the bottom-left corner. It has jump links to every screen, plus simulation switches:
- First run
- Restore sample data
- iCloud needs re-verify
- Expire Google sign-in
- Lock vault
- **Windows / Linux** window frame. Paths, the keyring name and the default shell follow the frame.

## Files

| File | Purpose |
|---|---|
| `index.html` | Window shell: fake title bar, sidebar, main area, modal and toast roots |
| `styles.css` | Design tokens (light/dark), layout and components |
| `app.js` | Fake data, views, modals, run simulator and event wiring (one IIFE, no deps) |

## Screens and flows

1. **First run**: three steps.
   1. A short welcome.
   2. **Where should backups go?** Local folders are always on. iCloud Drive, Google Drive and OneDrive have switches (the same ones as in Settings) and one-click "Sign in with …" buttons.
   3. **Add your first folder**, which opens the folder picker and then the source editor.
2. **Dashboard**: stats, banners (vault locked, expired sign-in or iCloud re-verify) and the source list. Each row has:
   - health, last run, destination count, and icons for enabled providers only
   - a **"Run all" switch**, on by default
   - Run, Dry run, Edit and a ⋯ menu (duplicate, history, copy CLI command, reveal, delete)

   **Run all (n)** and **Dry run all (n)** process only switched-on sources and are disabled when n = 0. A source that uses a provider you've disabled shows a subtle "OneDrive disabled in settings: skipped" note. Its setting is kept, not deleted.
3. **Source editor** has three tabs:
   - *General*: name, folder, "Include in Run all", a "how mirroring works" note and an optional per-source override.
   - *Destinations*: only enabled providers appear, in any combination, and Local can hold several folders. With none selected you get a red banner and **Save is disabled**.
   - *Exclusions*: presets, extension chips, a list of paths and globs, a folder tree, "skip hidden", Advanced options (collapsed), and a live included/excluded preview with the reason for each excluded file.
4. **Run view**: animated progress per destination. When a run reaches the **deletion limit** (try *Projects*: 1,240 pending deletions against a limit of 500), progress pauses and **one dialog** asks:
   - **Delete and continue**: every remaining deletion in that run proceeds without further prompts.
   - **Skip deletions**: new and changed files are still copied; nothing is deleted this run.
   - **Review in dry run**: a secondary link.

   Expired sign-ins fail partway through, e.g. OneDrive on Photos.
5. **Dry-run preview**: planned adds, updates and deletions for each destination. Runs over the limit get a note that a real run will ask once.
6. **History**: search, filters and expandable logs.
7. **Accounts**: cards for enabled providers only, one account each.
   - **iCloud Drive**: Apple ID + password, then a 6-digit 2FA code. A "Re-verify needed" state (Apple periodically asks for a new code) has a **Re-verify** button. A note says Advanced Data Protection must be off.
   - **Google / Microsoft**: one click, then "finish in your browser". It completes automatically in the mock.
   - **Vault**: unlocks automatically through Windows Credential Manager or Secret Service (the default). The recovery passphrase is optional, and lock/unlock and auto-lock are included.
8. **Automation**: a script builder for PowerShell, bash/zsh, fish and `.cmd`.
   - `rustash run` runs the sources included in Run all. `--all-sources` runs every source and ignores the switch. `--source "Name"` runs one source regardless.
   - Options: `--dry-run`, `--output human|json|ndjson`, `--quiet`, `--no-progress`, `--verbose` and `--force-deletes` (alias `--yes`).
   - The fake terminal preview (Replay animates it) has two modes. **In a terminal** shows `Proceed with 1,240 deletions? [y/N]`. **Unattended script** skips only the deletions for those sources, while copies still run. It exits with code 5 unless `--force-deletes` / `--yes` is passed.
   - An exit-code table is included.
9. **Settings**:
   - theme: light, dark or system
   - **Cloud providers**: switches that really hide a provider everywhere
   - **Deletion limit**: a number field
   - removed files go to the trash folder (`.rustash-trash`, 30 days) or are deleted permanently
   - checksums, parallel transfers, upload limit, notifications
   - config file (`config.toml` preview) and import/export
   - About, which includes a subtle "Cloud transfers powered by rclone"

## Removed in v2

- macOS: window frame, paths, Keychain and launchd.
- Scheduling: the Schedule tab, next-run fields, OS-scheduler snippets, `schedule install`, start-at-login and tray scheduling.
- The iCloud "pick the synced folder" flow and the Linux "not available / experimental rclone" opt-in.
- The separate Disable/Enable menu item. It is merged into the "Run all" switch.

## Intentionally fake

- Folder pickers. The real app would use the native dialog.
- Sign-in flows, 2FA, quotas and tokens.
- File counts, the exclusion preview sample, run progress, logs and CLI output.
- Copy uses the clipboard. Export, import and open buttons only show a toast.

## Notes for the real frontend (Tauri 2)

- Views are plain functions that render HTML from state, and actions live in one `A` map. These map cleanly onto Tauri `invoke()` commands.
- Paths are stored Linux-style in the mock and shown Windows-style by `PP()` when the Windows frame is on.
- CLI flags and exit codes live in `cliArgs()`, `EXIT_CODES` and `termLines()`. Sync them with `implementation_plan.md` §4.4 if the plan changes.
