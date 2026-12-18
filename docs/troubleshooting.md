# Troubleshooting

Start with **`rustash doctor`**: it checks the config, source folders, destinations, sign-ins,
the iCloud helper, the state database, locks and the log folder, and says what is wrong. The
**log files** (*Settings → Desktop → Log files → Open folder*, or the `logs` line of `rustash
doctor`) record every run; `RUSTASH_LOG=debug` adds detail. Logs never contain passwords or tokens,
so you can attach them to a bug report.

## Installing

| Symptom | What to do |
|---|---|
| Windows: "Windows protected your PC" | Rustash is not code-signed yet. Click **More info → Run anyway** (see the [user guide](user-guide.md#install-on-windows)). Compare the file's SHA-256 with `SHA256SUMS.txt` on the release page if in doubt |
| Windows: the browser blocks the download | Edge: *…* → *Keep* → *Show more* → *Keep anyway*. Chrome: *Keep* |
| Windows: antivirus quarantines `rustash-rclone.exe` | A false positive on an unsigned Go program (the iCloud helper). Restore it, add an exception for the Rustash folder, and please report the antivirus name. Without it, only iCloud Drive is unavailable |
| Windows: `rustash` is "not recognized" in a terminal | Open a **new** terminal (PATH changes apply to new windows). If it still fails, the installer did not change a very long PATH: add the Rustash install folder to your user PATH yourself |
| Windows 10: the installer stops at WebView2 | It needs internet access to download Microsoft's WebView2 runtime once; or install "Microsoft Edge WebView2 Runtime" yourself |
| Linux: blank or black window | `WEBKIT_DISABLE_DMABUF_RENDERER=1 rustash-gui` (NVIDIA + Wayland). On X11 with old drivers also try `WEBKIT_DISABLE_COMPOSITING_MODE=1` |
| Linux: AppImage does not start | `chmod +x` it. On distributions without FUSE 2: install `fuse2`/`libfuse2`, or run it with `--appimage-extract-and-run` |
| AUR source build: Google Drive "not configured in this build" | The source package cannot include Google's client secrets. Use `rustash-bin`, or build with `RUSTASH_GOOGLE_CLIENT_SECRET` set (see the PKGBUILD header) |

## Running backups

| Symptom / exit code | Meaning and fix |
|---|---|
| **Exit 5**, "deletions skipped (not confirmed)" | A run would delete more than the deletion limit and nobody was there to confirm (scheduled run, `--output json`). Run `rustash run --dry-run` to see what would go to the trash. If it is expected: `rustash run --yes` once, or confirm in the app |
| **Exit 5**, "source folder missing or empty" | The source folder is gone or empty while its backup has files (e.g. a disk not mounted). Nothing was touched. Mount/restore the folder. Only if you really emptied it on purpose: `--allow-empty-source` |
| **Exit 5**, "target folder holds entries not created by Rustash" | You pointed a destination at a folder that already had files. Rustash asks before mirroring over them; choose another (empty) folder or confirm |
| **Exit 6**, "not available" | The destination is not reachable: external drive not plugged in, network share not mounted |
| **Exit 4**, "locked" | Another run (app or terminal) is already backing up this source. Wait for it, or check *Activity* in the app |
| **Exit 3** | A cloud sign-in is missing or expired, or the vault could not be unlocked. `rustash account status --check` says which; sign in again in *Accounts* or with `rustash account login <service>` |
| **Exit 1**, some files failed | `rustash history --run <id>` (or *History* → the run) lists each file and why: permission denied, file in use (Windows), name not allowed on the destination, … |
| Files "changed during backup" | A program was writing to the file while it was copied; it is copied again next run |
| Two files differing only in case (`Photo.jpg`, `photo.jpg`) | Case-insensitive destinations (Windows drives, iCloud, OneDrive) cannot hold both. One is reported as a *case conflict* and skipped; rename one of them |
| "N symbolic links skipped" warning | Links are skipped on purpose with the default `symlinks = "skip"`; the warning only counts them. `rustash preview <source>` lists each one. Set `symlinks = "copy-link"` (local destinations) or `"follow"` to back them up |
| A run looks stuck at "creating folders" on iCloud | iCloud creates folders slowly (about a second each, one at a time). Folders that hold files are created by the uploads themselves, so files start arriving right away; only empty folders are created in a separate step at the end. The first backup of a large tree still takes a while; later runs only touch changes |
| Every run re-copies everything on a FAT/exFAT drive | Normal for the first run after a timezone or DST change on FAT. `mtime_tolerance_s` (default 2) covers FAT's 2-second timestamps |

## Cloud accounts

| Symptom | What to do |
|---|---|
| Browser sign-in never returns to Rustash | The browser must reach `http://127.0.0.1:<port>` / `http://localhost:<port>` on the same computer. Strict firewalls or a browser on another machine break this: use `rustash account login <service> --device-code` instead |
| Google: "Google hasn't verified this app" | Expected until Rustash's Google verification completes. *Advanced → Go to Rustash* |
| Google: "Access blocked: Rustash has not completed the Google verification process" | While the app is in Google's testing mode only listed test users can sign in. Ask the distributor to add your Google account, or wait for verification |
| Google `--device-code` says it is not configured | The build lacks the device client's secret. Use the browser sign-in, or a release build |
| OneDrive: "need admin approval" | Work/school accounts are not supported in v1; use a personal Microsoft account |
| "sign in again" after a while | The provider revoked the sign-in (password change, you removed the app's access, Google testing-mode tokens expire after 7 days). Sign in again in *Accounts* |
| Duplicate names in Google Drive | Drive allows two files with the same name; Rustash leaves both alone and reports it. Delete or rename one in Drive |
| iCloud: "Turn on Access iCloud Data on the Web" | iPhone: *Settings → your name → iCloud → Access iCloud Data on the Web* (on), then sign in again |
| iCloud: sign-in times out after the code | Usually Advanced Data Protection is on. Rustash cannot use iCloud Drive with ADP on; it is your choice whether to change that |
| iCloud: "re-verify needed" | Apple asks for a new code about monthly. *Accounts → iCloud Drive → Re-verify*, or `rustash account login icloud` |
| iCloud: "iCloud helper not found" | `rustash-rclone` is missing next to `rustash` (or in `/usr/lib/rustash/`). Reinstall; on Windows check the antivirus quarantine |

## The vault and the keyring

| Symptom | What to do |
|---|---|
| Linux: "no keyring available" / asked for a passphrase every time | No Secret Service is running. Install and start `gnome-keyring` (or enable Secret Service in KeePassXC/KWallet), log out and in. Or keep using the recovery passphrase |
| Scheduled runs exit 3 "vault is locked" | The keyring is not unlocked without a login session. Use `--passphrase-command` (or `RUSTASH_PASSPHRASE_COMMAND`) with a command that prints the recovery passphrase, e.g. `pass show rustash` |
| "wrong passphrase" | Passphrases are case-sensitive. If both the keyring and the passphrase are lost, the vault cannot be opened: delete `vault.bin` and sign in to each service again (backups are not affected) |
| Moving to a new computer | Export the vault (*Accounts → vault card → Back up…*, or `rustash vault export`) and import it there, or simply sign in again |

## The desktop app

| Symptom | What to do |
|---|---|
| No tray icon (Linux) | Your panel needs a StatusNotifierItem tray: Waybar's `tray` module, KDE, GNOME with the AppIndicator extension. Rustash works without it |
| No notifications | *Settings → Desktop → Notifications* must be on; notifications only appear while the Rustash window is in the background. Linux needs a notification daemon (mako, dunst, your desktop's own); Windows: *Settings → System → Notifications* must allow Rustash and Focus/Do-not-disturb must be off |
| Closing the window does not quit | *Keep running when the window is closed* is on: quit from the tray menu, or turn the setting off |
| "Settings changed outside the app; reloaded" | `config.toml` was edited by hand or by `rustash config`. Nothing to do |

## Reporting a problem

Open an issue at <https://github.com/Athysc/rustash/issues> with: your OS and version, how you
installed Rustash, `rustash --version`, the output of `rustash doctor`, and the day's log file
(check it first; it should contain no personal data beyond folder names).
