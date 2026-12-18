# Rustash user guide

Rustash keeps **one-way mirror backups** of your folders on Windows and Linux. Each folder you
back up is a *source*; each place it is copied to is a *destination* (also called a *target*): an
external drive or any local folder, iCloud Drive, Google Drive or OneDrive. The desktop app and
the `rustash` command share the same settings and history, so you can set things up in the app
and run them from a script.

What "mirror" means here: after a run, each destination looks like the source. Files you deleted
from the source are not destroyed on the destination; they are moved to a **trash folder** on that
destination and kept 30 days. If a run would delete a lot at once, Rustash **asks first**.

Contents: [Install on Windows](#install-on-windows) · [Install on Arch Linux](#install-on-arch-linux) ·
[AppImage (other Linux)](#appimage-other-linux) · [First run](#first-run) · [Sources and destinations](#sources-and-destinations) ·
[Exclusions](#exclusions) · [Running backups](#running-backups) · [Cloud sign-in](#cloud-sign-in) ·
[Scripting and scheduling](#scripting-and-scheduling) · [Notifications, tray and logs](#notifications-tray-and-logs) ·
[Updates and uninstalling](#updates-and-uninstalling) · [Where things are stored](#where-things-are-stored)

Problems? See [troubleshooting](troubleshooting.md). Command reference: [cli.md](cli.md).

---

## Install on Windows

Requirements: Windows 10 or 11, 64-bit. No administrator rights are needed.

1. Download `Rustash_<version>_x64-setup.exe` from the
   [releases page](https://github.com/Athysc/rustash/releases).
2. Run it. Rustash is not code-signed yet, so Windows shows a blue box:
   **"Windows protected your PC — Microsoft Defender SmartScreen prevented an unrecognized app
   from starting."**
   - Click **More info** (the small link under the text).
   - Check that the publisher reads *Unknown publisher* and the app name is the file you
     downloaded, then click **Run anyway**.

   This appears because the installer has no paid code-signing certificate, not because anything
   was found in it. Your browser may also say the file "isn't commonly downloaded": choose
   **Keep** (Edge: *…* → *Keep* → *Show more* → *Keep anyway*). If you want to check the download,
   compare its SHA-256 with `SHA256SUMS.txt` on the release page:
   ```powershell
   Get-FileHash .\Rustash_0.1.0_x64-setup.exe -Algorithm SHA256
   ```
3. The installer puts Rustash in a folder of your own user profile (it shows the folder; by
   default `%LOCALAPPDATA%\Rustash`) and adds it to the Start menu. On Windows 10 without WebView2 it downloads Microsoft's WebView2 runtime first.
4. The installer also adds that folder to **your** `PATH`, so `rustash` works in any **new**
   PowerShell or Command Prompt window: `rustash --version`. (If your `PATH` is unusually long the
   installer leaves it alone and says so; add the install folder yourself under
   *Settings → System → About → Advanced system settings → Environment Variables*.)

Three programs are installed: `rustash-gui.exe` (the app), `rustash.exe` (the command line) and
`rustash-rclone.exe` (a helper used only for iCloud Drive). Antivirus tools sometimes flag new,
unsigned programs; if that happens, please report it with the tool's name.

## Install on Arch Linux

From the AUR, with your AUR helper of choice:

```sh
paru -S rustash-bin     # prebuilt from the release (fastest)
# or
paru -S rustash         # built from source (needs Rust, Node.js and Go; takes a while)
```

Both install `/usr/bin/rustash-gui` (the app, also in your application launcher as *Rustash*),
`/usr/bin/rustash` (the command line), `/usr/lib/rustash/rustash-rclone` (the iCloud helper), icons,
and shell completions for bash, fish and zsh.

- To unlock the credential vault without typing a passphrase, Rustash uses your desktop's
  **Secret Service** keyring: GNOME Keyring, KWallet or KeePassXC (with Secret Service enabled).
  On minimal setups (e.g. Hyprland) install `gnome-keyring` and make sure it starts with your
  session. Without one, Rustash asks for the vault's recovery passphrase instead.
- Google Drive sign-in in the **source** package (`rustash`) needs Google's client secrets at build
  time (see the comment at the top of its PKGBUILD); `rustash-bin` includes them.
- Updates come with your normal system updates (`paru -Syu`).

## AppImage (other Linux)

1. Download `Rustash_<version>_amd64.AppImage` from the releases page.
2. `chmod +x Rustash_*_amd64.AppImage && ./Rustash_*_amd64.AppImage`
3. To have it in your launcher, use a tool such as Gear Lever or AppImageLauncher, or add a
   `.desktop` file yourself.

The AppImage contains the command line too. To use it from scripts, extract it once:
```sh
./Rustash_*_amd64.AppImage --appimage-extract >/dev/null
mkdir -p ~/.local/opt && mv squashfs-root ~/.local/opt/rustash
ln -s ~/.local/opt/rustash/usr/bin/rustash ~/.local/bin/rustash
```
or use the portable tarball `rustash-<version>-x86_64-linux.tar.gz` from the release page
(`bin/`, `lib/`, `share/`: unpack it anywhere and run `bin/rustash`). A `.deb` for Debian and
Ubuntu is on the release page as well.

If the window stays blank on Wayland with an NVIDIA card, start it with
`WEBKIT_DISABLE_DMABUF_RENDERER=1`.

---

## First run

The app opens with a short setup:

1. **Which cloud services do you use?** Tick iCloud Drive, Google Drive and/or OneDrive. The ones
   you leave off disappear from the app (you can turn them on later in *Settings → Cloud
   providers*). Local folders and external drives are always available.
2. **Add your first source**: pick a folder, give it a name, choose where it goes (next section).

Then:

- Do a **Dry run** first. It shows exactly what would be copied and what would go to the trash,
  and changes nothing.
- Click **Run**. The *Activity* page shows progress per destination; you can cancel at any time
  (files in progress are discarded cleanly, and the next run continues).

## Sources and destinations

On the *Dashboard*, each source is a card with its destinations, last result and two buttons,
**Run** and **Dry run**. The switch on each card decides whether the source is part of **Run
all** (on by default). *Run all* at the top only processes sources whose switch
is on; the label shows how many ("Run all (3)"). When more than one kind of destination is switched
on (local folders are always on; cloud services in *Settings → Cloud providers*), a coloured
button for each kind sits next to *Run all*: *Local (3)*, *iCloud (1)*, *Google Drive (2)*,
*OneDrive (1)*. Each one runs all those sources to that kind of destination only; the count is
how many have such a destination (a kind none of them uses is greyed out). Tick **Dry run** first
and *Run all* and these buttons do a dry run instead: it shows what would be copied and moved to the
trash, and changes nothing. The tick lasts until you untick it or close the app. The tray's *Run
all* always goes to every destination. From a terminal: `rustash run --target icloud`,
`rustash run --dry-run`.

The destination icons on a card are buttons too: click one to back up just that source to that
kind of destination (the local icon covers all of the source's local folders). With **Dry run**
ticked, it does a dry run. From a terminal: `rustash run --source Photos --target icloud`.

**Arrange the sources** in any order: drag a card by its handle (⠿, at its left edge). Or focus
the handle with *Tab* and press ↑ / ↓ to move the card one place, *Home* / *End* to move it to the
top or bottom. The order is saved in `config.toml`, so `rustash list` and *Run all* use it too.

Edit a source with its menu (*…* → *Edit*):

- **General**: name and what to back up. **Folder…** picks a folder (the whole folder, or the
  parts of it you choose); **File…** picks a single file. Each destination folder then keeps an
  up-to-date copy of that one file, and Rustash never moves or deletes anything else in it (other
  files or folders already there, or added later, are left alone). If the file goes missing, the
  run stops and the copy on the destination is left as it is. For a folder, **What to back up** shows its folders and files with checkboxes:
  everything is checked at first (the whole folder). Untick what you do not need; a folder with
  some items unticked shows a partly-checked box. Use the mouse, or *Tab* into the tree and use
  ↑ ↓ to move, → / ← to open or close a folder, and *Space* to tick or untick. Checked folders are
  backed up with everything in them, including files added later. The tree shows two levels
  below the folder; change that with **Settings → Source tree depth** (1–8). A folder at the
  last level is one item for everything inside it. Unticked items are no longer copied, and
  copies of them already on a destination are **moved to the trash there on the next run**
  (`.rustash/trash`, or deleted outright if *Settings → Mirror behaviour* is set to permanent),
  exactly like files you delete from the source: they count toward the deletion limit, so if
  that is more than the limit allows, Rustash asks you once first (see *Running backups*). A dry
  run lists them under *trash*. This differs from the rules on the *Exclusions* tab, whose
  matches are left in place on the destination. The dashboard card says what each source backs
  up ("whole folder", "3 of 7 items", "single file", "3 items, everything in them").

  **Several folders and files in one source.** Once something is chosen, *Back up more in this
  source* adds another **Folder…** or **File…**, from anywhere on the computer. The source then
  lists its items (drag one by its handle ⠿, or focus the handle and press ↑ / ↓ / *Home* /
  *End*, to arrange them; the order is only for display), and each one is backed up **under its
  own name** on every destination: a
  folder becomes a subfolder (`Backup/Personal/Documents/…`, `Backup/Personal/Pictures/…`), a file
  sits next to them. *What to back up* then shows the items at the top, and the same rule holds
  inside each folder: anything added to it later is backed up unless you untick it. Anything next
  to an item (a new sibling folder, say) is not part of the source, so to back up only some
  folders of a parent, add those folders rather than the parent with the rest unticked. Two
  items cannot have the same name (they would be the same folder on the destination), and one
  cannot be inside another. If an item goes missing or is suddenly empty while its copy on a
  destination still holds files, the run stops safely, as it does for a missing source folder.
  Going from one folder to several items (or back) changes the layout on the destinations: the
  next run moves the copies already there to the trash and copies everything again, and the
  editor warns you before you save.

  *Upgrading:* folders and files unticked with an earlier version of Rustash keep their old
  behaviour (copies kept on the destination). The tree shows them as unticked with a *copies
  kept* label. Tick and untick one again to have its copies removed too.
- **Destinations**: as many local folders as you like (an external drive, a NAS mount, another
  disk), plus at most one folder on each cloud service you enabled and signed in to. Arrange the
  local folders by dragging their handle (⠿) or with ↑ / ↓ on it; the order is kept when you save.
  A folder
  source's destination folder belongs to that source alone: Rustash writes a small `.rustash-job`
  file there and refuses to mirror into a folder that holds someone else's files without asking
  first.
  **Single-file sources can share a destination folder**: several of them (for example your tax
  return and your budget) can back up into the same folder. Each adds or updates only its own
  file. If two of them have a file with the same name, the one that ran last wins. Folder sources
  and file sources never share: a folder source's mirror would move the other files to the
  trash, so Rustash refuses a folder source in a folder that file sources use, and a file source
  in a folder that a folder source mirrors. The editor says so when you pick such a folder, and
  the run fails without changing anything. Folders set up by earlier versions keep working.
  To move a local destination to another folder, click **Change…** next to it. The new folder
  counts as a new destination: the old folder and its files are left as they are, and the
  first-run check applies to the new one.
  To back up into a folder that does not exist yet, click **New folder in…**, pick the folder to
  put it in (for example the root of your external drive), and press **Add** (or Enter). The
  name starts out as the source folder's name; type over it to choose another. The first run
  creates the folder.
  Each cloud destination has a **Parent folder** (optional; leave it empty for the top level)
  and a **New folder** name, which starts out as the source folder's name. The line underneath shows the full path, for example
  `My Drive / Backups / 2026 / Documents`; any of those folders that are missing are created on
  the first run.
- **Exclusions**: see below.

An external drive that is not plugged in is simply reported as *not available*; the other
destinations still run.

## Exclusions

*Edit → Exclusions* has four lists and a live preview of the folder tree:

| List | Example | Matches |
|---|---|---|
| Folders | `node_modules`, `.git`, `Archive/2019` | a folder name anywhere, or a path from the source root |
| Files | `Thumbs.db`, `desktop.ini` | a file name anywhere |
| Extensions | `tmp`, `log` | files ending in `.tmp`, `.log` |
| Patterns | `**/*.bak`, `build/`, `!keep.log` | gitignore-style patterns (`!` re-includes a file) |

Files and folders matched by these rules are not copied, and copies already on a destination
are **left there** (never trashed or counted as deletions); delete them on the destination
yourself if you no longer need them. Items unticked in *General → What to back up* are
different: they are stored separately in `config.toml`, as paths from the source root,

```toml
[sources.deselected]
folders = ["Archive/Old"]
files = ["Work/draft.txt"]
```

and their copies on a destination are moved to the trash on the next run (see above). The
preview marks every excluded file and folder with the rule that excluded it (or "unchecked in
What to back up"), and shows how many files each rule hits, so you can see the effect before
saving. Global defaults (applied to every source) are in `config.toml` under
`[defaults.exclude]`.

From a terminal: `rustash preview --source Documents --excluded-only`.

## Running backups

- **Destinations run side by side.** Local folders, iCloud, Google Drive and OneDrive each get
  their own lane, and the lanes run at the same time, so a run takes about as long as its slowest
  destination. Within a lane, destinations still go one after another (two iCloud folders never
  upload at once, and local copies do not compete for the same disk). The status bar names the
  destinations working alongside (*also:*) and those waiting their turn (*next:*).
- **Skipped symbolic links** are reported as one warning with a count. They are skipped on
  purpose (`symlinks = "skip"`, the default); `rustash preview <source>` lists them.
- **Deletion limit.** If a run would move more than 1000 files, or more than 25 % of a
  destination's files, to the trash, Rustash stops before deleting anything and asks **once** for
  the whole run: *Move to trash* (all deletions in this run go ahead) or *Skip deletions this run*
  (new and changed files are still copied). Change the limits in *Settings → Mirror behaviour*,
  or switch the limit off there: runs then never stop to ask, however many files they would
  delete (deleted files still go to the trash folder unless deletions are set to permanent, and
  the empty source protection below still applies).
- **Empty source protection.** If a source folder is missing or empty while its backup has files
  (for example an unmounted disk), Rustash refuses to mirror it.
- **Trash.** Deleted files go to `.rustash/trash/<date>/` inside each destination folder and are
  removed after 30 days (configurable). To get a file back, copy it out of that folder.
- **History** lists every run, from the app or the terminal, with per-destination results; click a
  run for its warnings and errors.
- A run started from the terminal shows up in the app as running, and the app will not start a
  second run of the same source at the same time.

## Cloud sign-in

Sign in on the *Accounts* page. You need one account per service. Your sign-ins are kept in an
encrypted **vault** on this computer, unlocked by your system keyring (Windows Credential Manager
or the Linux Secret Service). Set a **recovery passphrase** on the vault card too: it is the only
way to open the vault if the keyring is lost (new computer, reinstalled system), and it lets
scripts unlock the vault on machines without a keyring.

**OneDrive** (personal Microsoft accounts): *Sign in* opens your browser at Microsoft; approve
Rustash. Backups go to `OneDrive/Apps/Rustash/<folder>`. Rustash can only see its own app
folder.

**Google Drive**: *Sign in* opens your browser at Google; approve Rustash. Backups go to the folder
you choose in *My Drive*, for example `Rustash/Documents`. Rustash can only see files it created
itself (Google's `drive.file` permission), never the rest of your Drive. While Rustash's Google
verification is pending, Google may show "Google hasn't verified this app": choose *Advanced* →
*Go to Rustash*.

On a computer without a browser (a server, an SSH session), sign in with a code instead:
```sh
rustash account login onedrive --device-code
rustash account login gdrive --device-code
```
It prints an address and a code to enter on your phone or another computer.

**iCloud Drive** (Windows and Linux): *Sign in* asks for your Apple ID, your password and the
six-digit code Apple sends to your devices (or by text message). Requirements on your Apple ID:
**Advanced Data Protection off** and **"Access iCloud Data on the Web" on** (iPhone: *Settings →
your name → iCloud*). Your password goes only to the helper program running on this computer,
which talks to Apple directly. Apple asks for a new code about **every 30 days**: Rustash reminds
you from 5 days before (dashboard banner and, if enabled, a notification); click **Re-verify** and
enter the new code. Until then, iCloud destinations are skipped and scripted runs exit with code 3.

Signing out (*Accounts → Sign out*, or `rustash account logout <service>`) removes the tokens from
the vault. Files already backed up stay where they are.

---

## Scripting and scheduling

Rustash never runs on its own: it has no scheduler. Use your system's tools and the `rustash`
command. The *Automation* page in the app builds ready-to-paste commands for your sources.

Basics:
```sh
rustash run                      # every source in "Run all"
rustash run --source Photos      # just one (even if it is not in "Run all")
rustash run --target icloud      # "Run all", to iCloud Drive destinations only (local, gdrive, onedrive)
rustash run --dry-run            # show what would happen
rustash run --quiet --notify     # for schedulers: short output, desktop notification at the end
```
**Exit codes** tell scripts what happened: 0 ok, 1 some files or destinations failed, 2 config
error, 3 sign-in needed, 4 already running, 5 safety stop (deletion limit not confirmed, empty
source), 6 nothing could run (drive not connected), 130 interrupted. A scheduled run has nobody to
ask, so deletions over the limit are **skipped** (exit 5) unless you add `--yes`. Add `--yes` only
if you are comfortable with large deletions happening unattended (they still go to the trash).

Ready-made helpers that print a friendly line per exit code are in
[`shell/`](../shell/) (`backup` for bash, fish and PowerShell).

### PowerShell (Windows)

```powershell
# backup.ps1: run all included sources, report problems
rustash run --quiet --notify
switch ($LASTEXITCODE) {
  0 { "Backup complete." }
  3 { Write-Warning "Sign-in needed: open Rustash > Accounts." }
  5 { Write-Warning "Safety stop: open Rustash and run a Dry run to see why." }
  6 { Write-Warning "Backup drive not connected." }
  default { Write-Warning "Backup finished with exit code $LASTEXITCODE (rustash history)." }
}
exit $LASTEXITCODE
```
JSON for further processing:
```powershell
$r = rustash run --output json | ConvertFrom-Json
$r.targets | Where-Object status -ne 'ok' | Select-Object source, kind, status, message
```
Schedule it daily at 01:30 with **Task Scheduler**:
```powershell
$action  = New-ScheduledTaskAction -Execute 'powershell.exe' `
           -Argument '-NoProfile -WindowStyle Hidden -File "C:\Users\me\backup.ps1"'
$trigger = New-ScheduledTaskTrigger -Daily -At 1:30am
$settings = New-ScheduledTaskSettingsSet -StartWhenAvailable -DontStopIfGoingOnBatteries
Register-ScheduledTask -TaskName 'Rustash backup' -Action $action -Trigger $trigger -Settings $settings
```
(`-StartWhenAvailable` runs a missed backup when the computer wakes up.) The task runs as you, so
it can use your keyring.

### bash (Linux)

```bash
#!/usr/bin/env bash
# ~/bin/backup-now: back up when the drive is there, tell me if something is off
rustash run --quiet --notify
code=$?
case $code in
  0) ;;
  6) echo "backup drive not connected" >&2 ;;
  *) echo "rustash exited with $code; see: rustash history" >&2 ;;
esac
exit $code
```
Only one source, only the local destinations, JSON summary:
```bash
rustash run --source Documents --target local --output json | jq '.summary'
```

### fish (Linux)

```fish
# ~/.config/fish/functions/backup-all.fish
function backup-all --description 'Rustash: run all, notify'
    rustash run --quiet --notify $argv
    set -l code $status
    test $code -eq 0; or echo "rustash exited with $code (rustash history)" >&2
    return $code
end
```

### Scheduling on Linux

A **systemd user timer** (recommended: it catches up after the computer was off):

`~/.config/systemd/user/rustash.service`
```ini
[Unit]
Description=Rustash backup

[Service]
Type=oneshot
ExecStart=/usr/bin/rustash run --quiet --notify
```
`~/.config/systemd/user/rustash.timer`
```ini
[Unit]
Description=Daily Rustash backup

[Timer]
OnCalendar=*-*-* 01:30
Persistent=true

[Install]
WantedBy=timers.target
```
```sh
systemctl --user daemon-reload
systemctl --user enable --now rustash.timer
systemctl --user list-timers rustash.timer     # next run
journalctl --user -u rustash.service           # output of past runs
```
Or **cron**: `30 1 * * * /usr/bin/rustash run --quiet --notify`.

Scheduled jobs run without a graphical session on some systems. If the keyring is not unlocked at
that time, give Rustash the vault's recovery passphrase through a command, e.g. from `pass`:
`rustash --passphrase-command 'pass show rustash' run --quiet`.

---

## Notifications, tray and logs

*Settings → Desktop*:

- **Notifications** (on by default): while the Rustash window is in the background you get a
  system notification when a run finishes or fails, when deletions are waiting for your answer,
  when a cloud sign-in expired, and before iCloud needs re-verifying. Command-line runs notify
  only with `--notify`.
- **Tray icon**: *Open Rustash*, the last run's result, *Run all*, *Dry run all* and *Quit*. On
  Linux it needs a tray in your panel (Waybar's `tray` module, KDE, GNOME with the AppIndicator
  extension). Rustash works the same without it.
- **Keep running when the window is closed**: closing the window hides it to the tray. Quit from
  the tray menu.
- **Log files**: one file per day for the app (`rustash-gui.*.log`) and for terminal runs
  (`rustash-cli.*.log`), kept 14 days. *Open folder* shows them. They never contain passwords or
  tokens. Attach the relevant day's file when reporting a problem.

## Updates and uninstalling

- **Windows**: install the new version over the old one (same steps as above); settings, history
  and sign-ins are kept. Builds with the self-updater show *Settings → About → Check for
  updates*. Uninstall from *Settings → Apps → Installed apps → Rustash*; this also removes Rustash
  from your `PATH`. Your settings and history stay in `%APPDATA%\rustash` and
  `%LOCALAPPDATA%\rustash`; delete those folders to remove everything.
- **Arch**: updates arrive with `paru -Syu`. Uninstall with `paru -R rustash-bin` (or `rustash`);
  remove `~/.config/rustash` and `~/.local/share/rustash` to delete settings, history and the vault.
- **AppImage**: replace the file with the new one.

Your backups themselves are ordinary files and folders on the destinations; you can open them
without Rustash.

## Where things are stored

| What | Linux | Windows |
|---|---|---|
| Settings (`config.toml`, no secrets) | `~/.config/rustash/` | `%APPDATA%\rustash\Rustash\config\` |
| History, vault (`vault.bin`), logs | `~/.local/share/rustash/` | `%LOCALAPPDATA%\rustash\Rustash\data\` |
| iCloud helper's private data | `…/rustash/rclone/` (inside the data folder) | same |

`RUSTASH_CONFIG` and `RUSTASH_DATA_DIR` move them (for example to a USB stick). Export your
settings in *Settings → Configuration → Export*; back up your sign-ins with the vault card's
*Back up…* (encrypted with a passphrase you choose).
