# Rustash from the terminal

`rustash` is the command-line half of Rustash. It uses the same `config.toml`, the same state
database and the same engine as the desktop app, so a backup started here shows up in the app's
history and vice versa. Targets can be local and mounted folders, OneDrive, Google Drive and
iCloud Drive. New to Rustash? Start with the [user guide](user-guide.md).

## First backup in five commands

```sh
rustash config init                                   # commented starter config
rustash config add-source Documents ~/Documents
rustash config add-target Documents /run/media/$USER/Backup/Documents
rustash preview --source Documents --excluded-only    # what will be left out, and why
rustash run --dry-run                                 # what would happen
rustash run                                           # do it
```

On Windows, use paths such as `D:\Backup\Documents`. `rustash config path` prints where the config
lives (`~/.config/rustash/config.toml` on Linux, `%APPDATA%\rustash\Rustash\config\config.toml` on
Windows). `RUSTASH_CONFIG` and `RUSTASH_DATA_DIR` move the config and the state/locks, which also
gives a portable setup on a USB stick.

## What a run does

1. Picks sources: `rustash run` runs every source with *Include in Run all* on.
   `--source NAME` (repeatable) runs that source even if it is off. `--all-sources` runs everything.
   `--target local|icloud|gdrive|onedrive|<target id>` restricts the destinations; a source with
   none of them is left out of the run (not locked or scanned).
2. Scans each source once, applying its exclusions (`rustash preview` shows them).
3. Plans every job before changing anything.
4. **Safety checks, once per run.**
   - A source folder that is **missing or empty** while its backup holds files is a hard stop
     (exit 5). Nothing is touched. Only `--allow-empty-source` overrides it; `--yes` does not.
   - If a job would move more files to the trash than the **deletion limit** allows
     (`settings.safety.max_delete_count`, default 1000, or `max_delete_percent`, default 25 % of the
     files at the target once more than 10 files are involved; `deletion_limit = false` switches
     this check off), or if the target folder already
     holds files that Rustash did not put there, Rustash **asks once** for the whole run:

     ```
     ⚠ Deletion limit exceeded
       Documents → Local  /run/media/me/Backup/Documents  1,240 files to trash (41% of target)
     ? Move these 1,240 files to the target trash folders? [y/N]
     ```

     *y* lets every deletion in this run proceed. *N* (the default) skips them; copies still happen
     and the exit code is 5. Without a terminal (scripts, schedulers, `--output json|ndjson`) there is
     no prompt: deletions over the limit are skipped and the exit code is 5, unless you pass
     `--yes` (alias `--force-deletes`).
5. Copies new and changed files atomically (temporary file, then rename), keeping modification
   times and permissions, then moves deleted files to the target's trash folder,
   `<target>/.rustash/trash/<timestamp>/…`. Trash older than `trash_retention_days` (30) is removed
   at the start of a later run.

**What counts as deleted.** Anything at the target that is no longer in the source. Two cases
differ:

- Files matched by an exclusion rule (`[sources.exclude]`, `[defaults.exclude]`) are **kept** at
  the target, not trashed. `rustash preview` lists them as "now excluded (left in place)".
- Items unchecked in the app's *What to back up* tree, stored as `[sources.deselected]`
  (`folders = ["Archive/Old"]`, `files = ["Work/draft.txt"]`, paths from the source root), are
  **trashed** at the target like deleted files, and count toward the deletion limit above.
  `rustash preview` lists them as "unchecked … the next run moves them to the trash", and a dry
  run counts them under *to trash*. Older configs that stored unchecks as anchored exclusion
  entries (`folders = ["/Archive/Old"]`) keep the old behaviour: those copies are kept.

**Sources with several items** (`paths = ["/home/me/Documents", "/data/Pictures",
"/home/me/todo.txt"]` instead of `path`) back up each folder or file under its own name at the
target: `Documents/…`, `Pictures/…`, `todo.txt`. Anything else at the top of the target folder is
trashed, as for a folder source. `[sources.deselected]` and anchored rules (`/Documents/Old`)
then start with the item's name. Items must have different names and must not overlap. A missing
item, or one that is empty while its copy at the target holds files, is a safety stop (exit 5)
like a missing source folder. A one-item source is written with `path` (the contents go directly
into the target folder), so going from one item to several changes the layout at the target.

**File sources** (`kind = "file"`) manage only their own file at the target: Rustash copies or
updates that one file and never trashes or deletes anything else in the target folder. A missing
source file is a safety stop (exit 5); even with `--allow-empty-source` the copy at the target
is left alone. A folder with the file's name at the target is not replaced (the job fails).

**Sharing a target folder.** Any number of file sources, from the same or different sources'
jobs, may back up into the same target folder. Each adds or updates only its own file; if two of
them have a file with the same name, the one that ran last wins (no error). Folder sources do
not share: a folder source mirrors its folder and would trash anything else there. The marker
file `.rustash-job` at the root of the target folder says which kind of folder it is:

| Marker | Written by | Who may use the folder |
|---|---|---|
| `job = "<source id>/<target id>"` | a folder source (and file sources before shared folders existed) | that job only; another folder source asks first (`--yes` adopts it) |
| `shared = "files"` | a file source | any file source; a folder source is refused (the job fails, even with `--yes`) |

- A file source pointed at a folder source's mirror is refused (the job fails, even with `--yes`):
  the mirror's next run would move the file to the trash.
- Old markers keep working. A `job = …` marker of a file source counts as a shared folder: its
  owner runs as before, a second file source joins and rewrites the marker as `shared = "files"`,
  and a folder source is refused. A marker of a job that is not in your config asks first, as
  before.
- Two runs at the same time (for example the app and a terminal) are safe. A run takes a lock
  per target folder on this machine while it checks and writes the marker, reads the marker
  again just before writing it and reads it back afterwards, so a folder claimed by another run
  in the meantime is not overwritten (the job fails and nothing is copied). The shared marker
  has the same content whoever writes it, so file sources writing it together lose nothing.
- `rustash doctor` reports a shared folder, and reports the conflicts above as errors.

Press **Ctrl-C** once to stop: nothing new is started, transfers in progress are abandoned
(temporary files are removed; on iCloud the rclone request in flight is stopped), nothing is
trashed or deleted after that point, the run is recorded as cancelled and exits 130. Ctrl-C also
answers a waiting deletion question with "no". Press it twice to quit at once. The next run picks
up where it stopped.

## Output

| Option | Effect |
|---|---|
| *(default)* | Progress bars and colours on a terminal; plain lines when piped. `NO_COLOR` turns colours off |
| `--no-progress` | Plain lines on a terminal too |
| `-q`, `--quiet` | Only problems and the summary |
| `-v` | Every file operation; `-vv` adds debug logging on stderr (`RUSTASH_LOG` also works) |
| `--output json` | One JSON document at the end (`.targets[]`, `.summary`, `.exit_code`) |
| `--output ndjson` | One JSON event per line while running (`run_started`, `job_planned`, `file_done`, `target_done`, `run_finished`, …) |
| `--notify` | A desktop notification when the run ends ("Backup finished", "finished with problems", "sign-in needed", "could not start") and when iCloud needs re-verifying soon. Meant for scheduled runs; it never changes the exit code |

Results go to stdout, diagnostics to stderr.

### Log files

`rustash run` and `rustash account …` also write a log file: one per day,
`rustash-cli.YYYY-MM-DD.log`, kept 14 days, in the log folder (`rustash doctor` prints it):
`~/.local/share/rustash/logs` on Linux, `%LOCALAPPDATA%\rustash\Rustash\data\logs` on Windows (or
`<RUSTASH_DATA_DIR>/logs`). The desktop app writes `rustash-gui.YYYY-MM-DD.log` to the same folder.

| Option / variable | Effect |
|---|---|
| `--log-file FILE` (or `RUSTASH_LOG_FILE`) | Append to this file instead (any command); it is moved to `FILE.1` once it passes 10 MiB |
| `RUSTASH_LOG_DIR` | Another log folder |
| `RUSTASH_LOG=debug` | More detail in the file and on stderr (`EnvFilter` syntax, e.g. `rustash_core=debug`) |

Logs record what ran and how it ended (counts, durations, errors), never file contents. Tokens,
client secrets, passwords and authorization codes are replaced with `[redacted]` before a line is
written.

## Exit codes

| Code | Meaning |
|---|---|
| 0 | Every selected job succeeded (warnings and skipped disabled providers allowed) |
| 1 | Finished, but some files or targets failed (also: a target was unavailable while others ran) |
| 2 | Usage or config error |
| 3 | Sign-in needed: a cloud account must be signed in (again), or the vault is locked |
| 4 | Another run (app or terminal) is backing up a requested source |
| 5 | Safety stop: deletion limit not confirmed, missing/empty source, or a target folder that is not Rustash's |
| 6 | Nothing could run: every selected target was unavailable (drive not mounted, provider disabled) |
| 130 | Interrupted (Ctrl-C) |

When several apply, the most important wins: 2 > 3 > 5 > 1 > 4 > 6 > 0.

## Other commands

```sh
rustash preview --source Documents [--excluded-only] [--max-depth 2] [--output json]
rustash list [sources|targets|providers] [--output json]
rustash status [--source Documents] [--output json]   # last backup per target, running now?, drive present?
rustash history [--limit 20] [--source Documents]     # past runs
rustash history --run 42                              # warnings and errors of run 42
rustash doctor                                        # checks config, folders, targets, state, locks
rustash config validate | edit | export | import <file>
rustash config set settings.safety.max_delete_count 500
rustash config set settings.safety.deletion_limit false   # never ask before deleting
rustash config set providers.onedrive.enabled false
rustash config set sources.Photos.include_in_run_all false
rustash config set settings.source_tree_depth 3         # the app's "What to back up" tree (1–8)
rustash config add-source Taxes ~/Documents/taxes-2026.pdf   # an existing file becomes a file source
rustash config add-source Later ~/notes/later.md --file      # ... or force one that does not exist yet
rustash config add-source Personal ~/Documents ~/Pictures ~/todo.txt   # several items, each under its own name
rustash config remove-source Photos | remove-target <target id>
rustash completions bash|fish|zsh|powershell
```

Every `config` command keeps the comments in `config.toml` and refuses edits that would make it
invalid.

## Cloud accounts and the vault

```sh
rustash config add-target Documents Rustash/Documents --kind gdrive   # folder in My Drive
rustash config add-target Documents Documents --kind onedrive         # folder in OneDrive/Apps/Rustash
rustash account login onedrive            # opens the browser (alias: rustash auth login)
rustash account login gdrive --device-code    # no browser here: enter a code on another device
rustash account login gdrive --no-browser     # print the address instead of opening it
rustash account status [--check] [--output json]   # who is signed in, storage; --check confirms online (exit 3 if not)
rustash account logout onedrive
rustash vault status
rustash vault set-passphrase | change-passphrase | remove-passphrase
rustash vault add-keyring-slot | remove-keyring-slot
rustash vault export backup.rstx          # encrypted backup of the sign-ins, own passphrase
rustash vault import backup.rstx
```

Sign-in tokens live only in `vault.bin` (next to `state.db`), encrypted with
XChaCha20-Poly1305. The vault key is kept in the system keyring (Windows Credential Manager,
Secret Service on Linux) and, optionally, behind a **recovery passphrase** (Argon2id). With the
keyring, scripts need nothing extra. Without one (headless servers, `RUSTASH_NO_KEYRING=1`),
give the passphrase through a command, never on the command line itself:

```sh
rustash --passphrase-command 'pass show rustash' run          # or:
RUSTASH_PASSPHRASE_COMMAND='secret-tool lookup app rustash' rustash run
```

`RUSTASH_PASSPHRASE` also works but is visible to other processes of the same user; prefer the
command. A run that cannot unlock the vault, or whose sign-in was revoked or expired, stops the
cloud targets with `sign_in_needed` and exits **3**; local targets still run. `rustash doctor`
reports the vault and each account. `config export` never contains secrets; use
`rustash vault export` for those.

### iCloud Drive

```sh
rustash config add-target Documents Rustash/Documents --kind icloud   # folder in iCloud Drive
rustash account login icloud              # Apple ID, password (hidden), then the 6-digit code
                                          # (type "sms" at the code prompt for a text message)
rustash account login icloud              # again later: re-verifies the saved session (code only)
rustash account login icloud --new-session --apple-id you@icloud.com   # start over
rustash account status                    # "re-verify in N days" countdown; exit 3 once Apple wants a new code
rustash account logout icloud             # removes the session and its key
```

iCloud runs through a bundled helper (`rustash-rclone`, a feature-trimmed rclone) that Rustash
starts on `127.0.0.1` with random credentials and stops after the run. Its config, holding the
Apple session, is encrypted with a key kept in the vault. Requirements: **Advanced Data
Protection off** and **"Access iCloud Data on the Web" on**. Apple asks for a new two-factor
code about every 30 days: from 5 days before, runs print a reminder on stderr; once Apple stops
accepting the session, iCloud targets stop with `sign_in_needed` (exit **3**) until you
re-verify. iCloud keeps no checksums, so changes are found by size and modification time.
For scripts: `--password-command 'pass show apple'` gives the password, and codes are then
read from stdin.

## Shell helpers

Ready-made wrappers that turn exit codes into short messages live in [`shell/`](../shell/):

- PowerShell: [`shell/Rustash.psm1`](../shell/Rustash.psm1) (`Invoke-Rustash`, alias `backup`)
- bash: [`shell/rustash.bash`](../shell/rustash.bash) (`backup`)
- fish: [`shell/rustash.fish`](../shell/rustash.fish) (`backup`)

```powershell
Import-Module .\shell\Rustash.psm1
backup -DryRun
backup -Source Documents -Yes
(Invoke-Rustash -Json).targets | Where-Object status -ne 'ok'
```

```sh
source shell/rustash.bash      # bash
backup --dry-run
rustash run --output json | jq '.targets[] | select(.status != "ok")'
```

## Scheduling

Rustash has no scheduler of its own. Use what your system already has. Scheduled runs have no
terminal, so deletions over the limit are skipped (exit 5) unless the command includes `--yes`.
Add `--notify` to hear about problems without reading logs. More examples, including fish and a
PowerShell script with a summary, are in the [user guide](user-guide.md#scripting-and-scheduling).

**systemd user timer (Linux)** — `~/.config/systemd/user/rustash.service`:

```ini
[Unit]
Description=Rustash backup

[Service]
Type=oneshot
ExecStart=/usr/bin/rustash run --quiet --notify
```

`~/.config/systemd/user/rustash.timer`:

```ini
[Unit]
Description=Daily Rustash backup

[Timer]
OnCalendar=daily
Persistent=true

[Install]
WantedBy=timers.target
```

Then `systemctl --user enable --now rustash.timer`; see results with `journalctl --user -u rustash`.

**cron (Linux)**: `30 1 * * * /usr/bin/rustash run --quiet >> ~/.local/state/rustash/cron.log 2>&1`

**Task Scheduler (Windows)**, from PowerShell:

```powershell
$action  = New-ScheduledTaskAction -Execute 'rustash.exe' -Argument 'run --quiet --notify'
$trigger = New-ScheduledTaskTrigger -Daily -At 1:30am
Register-ScheduledTask -TaskName 'Rustash backup' -Action $action -Trigger $trigger
```
