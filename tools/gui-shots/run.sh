#!/usr/bin/env bash
# Screenshot + end-to-end harness for the Rustash GUI on Hyprland (Linux).
# Runs the debug build on a private headless output with an isolated config
# and data dir, drives it with drive.js, and saves PNGs.
#
#   tools/gui-shots/run.sh <work-dir> <out-dir>
#   GUI_SHOTS=cloud tools/gui-shots/run.sh <work-dir> <out-dir>
#   GUI_SHOTS=icloud tools/gui-shots/run.sh <work-dir> <out-dir>
#   GUI_SHOTS=desktop tools/gui-shots/run.sh <work-dir> <out-dir>
#   GUI_SHOTS=order tools/gui-shots/run.sh <work-dir> <out-dir>
#
# The order mode drags dashboard sources into a new order (pointer and
# keyboard), changes a local destination folder in the editor, and checks
# that the CLI sees the order the app saved in config.toml.
#
# The desktop mode (Phase 4) shows Settings → Desktop, the editor save bar,
# the deletion dialog with a long destination path, keyboard focus and the
# tray's Dry run all, and records the run notifications through the
# debug-only RUSTASH_TEST_NOTIFY hook (no real notification pops up).
#
# The cloud mode (Phase 2) drives the Accounts screen, the vault and the
# editor's cloud destinations against the local fake cloud
# (`rustash-fakecloud`), with the debug-only overrides RUSTASH_TEST_CLOUD,
# RUSTASH_TEST_BROWSER=fetch and RUSTASH_TEST_KEYRING_FILE: no real account
# or keyring is touched.
#
# The icloud mode (Phase 3) drives the iCloud Accounts card, the sign-in
# dialog, the editor and a mirror run against `rustash-fakecloud icloud`
# (RUSTASH_TEST_ICLOUD_RC): the fake plays Apple's side of the sign-in and
# forwards file operations to the real slim rclone sidecar, writing into
# <work-dir>/icloud-drive. No Apple account is used.
#
# Needs: hyprctl, grim, a debug build (`npx tauri build --debug --no-bundle`),
# for the cloud modes `cargo build -p rustash-fakecloud`, and for the icloud
# mode the slim sidecar (tools/rclone-build/build-slim-rclone.sh).
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
repo=$(cd "$here/../.." && pwd)
work=${1:?work dir}
out=${2:?output dir}
gui="$repo/target/debug/rustash-gui"
cli="$repo/target/debug/rustash"
mon=RSHOT
mkdir -p "$out"
rm -rf "$work"
mkdir -p "$work"
work=$(cd "$work" && pwd)

# ---- test data (real files) ----
docs="$work/data/Documents" projects="$work/data/Projects" bulk="$work/data/Bulk"
mkdir -p "$work/backup"
mkdir -p "$docs"/{Finance/receipts,Notes,"Archive/Old Scans",Archive/2019,Photos} \
  "$projects"/{app/src,app/node_modules/react,app/target/debug,.git} "$bulk"
for i in $(seq 1 60); do echo "note $i" >"$docs/Notes/note-$i.md"; done
for i in $(seq 1 20); do head -c 40000 /dev/urandom >"$docs/Finance/receipts/r-$i.png"; done
head -c 2500000 /dev/urandom >"$docs/Finance/2026 Taxes.pdf"
head -c 30000000 /dev/urandom >"$docs/Photos/IMG_2041.HEIC"
head -c 30000000 /dev/urandom >"$docs/Photos/IMG_2042.HEIC"
head -c 9000000 /dev/urandom >"$docs/Archive/Old Scans/scan_001.tiff"
echo old >"$docs/Archive/2019/report.bak"
echo log >"$docs/debug.log"
echo tmp >"$docs/install.tmp"
echo 'fn main() {}' >"$projects/app/src/main.rs"
echo x >"$projects/app/node_modules/react/index.js"
head -c 5000000 /dev/urandom >"$projects/app/target/debug/app"
echo ref >"$projects/.git/HEAD"
python3 - "$bulk" <<'PY'
import os, sys
root = sys.argv[1]
for d in range(40):
    p = os.path.join(root, f"dir{d:02}")
    os.makedirs(p, exist_ok=True)
    for f in range(400):
        with open(os.path.join(p, f"f{f:03}.txt"), "w") as fh:
            fh.write(f"{d}/{f}\n" * 20)
PY

export RUSTASH_CONFIG="$work/config/config.toml" RUSTASH_DATA_DIR="$work/state"
# Never the real browser: sign-in URLs are followed without one (debug builds).
export RUSTASH_TEST_BROWSER=fetch
mode=${GUI_SHOTS:-local}
script="$here/drive.js"
fake_pid=""
if [ "$mode" = cloud ]; then
  # Debug builds hash slowly; keep the cloud upload small.
  rm -f "$docs"/Photos/*.HEIC "$docs/Archive/Old Scans/scan_001.tiff"
  head -c 3000000 /dev/urandom >"$docs/Photos/IMG_2041.HEIC"
  script="$here/drive-cloud.js"
  "$repo/target/debug/rustash-fakecloud" >"$work/fakecloud.log" 2>&1 &
  fake_pid=$!
  for _ in $(seq 1 50); do grep -q '^FAKECLOUD ' "$work/fakecloud.log" && break; sleep 0.1; done
  RUSTASH_TEST_CLOUD=$(grep '^FAKECLOUD ' "$work/fakecloud.log" | cut -d' ' -f2)
  export RUSTASH_TEST_CLOUD RUSTASH_TEST_BROWSER=fetch RUSTASH_TEST_KEYRING_FILE="$work/test-keyring.json"
  echo "fake cloud at $RUSTASH_TEST_CLOUD"
elif [ "$mode" = icloud ]; then
  rm -f "$docs"/Photos/*.HEIC "$docs/Archive/Old Scans/scan_001.tiff"
  head -c 3000000 /dev/urandom >"$docs/Photos/IMG_2041.HEIC"
  script="$here/drive-icloud.js"
  mkdir -p "$work/icloud-drive"
  "$repo/target/debug/rustash-fakecloud" icloud "$work/icloud-drive" >"$work/fakeicloud.log" 2>&1 &
  fake_pid=$!
  for _ in $(seq 1 100); do grep -q '^FAKEICLOUD ' "$work/fakeicloud.log" && break; sleep 0.1; done
  RUSTASH_TEST_ICLOUD_RC=$(grep '^FAKEICLOUD ' "$work/fakeicloud.log" | cut -d' ' -f2)
  export RUSTASH_TEST_ICLOUD_RC RUSTASH_TEST_KEYRING_FILE="$work/test-keyring.json"
  echo "fake iCloud rc ready"
fi
if [ "$mode" = order ]; then
  script="$here/drive-order.js"
  export RUSTASH_TEST_PICK_FOLDER="$work/picked-folder.txt"
  "$cli" config init >/dev/null
  for n in Documents Projects Bulk; do
    "$cli" config add-source "$n" "$work/data/$n" >/dev/null
    "$cli" config add-target "$n" "$work/backup/$n" >/dev/null
  done
fi
if [ "$mode" = desktop ]; then
  script="$here/drive-desktop.js"
  rm -f "$docs"/Photos/*.HEIC "$docs/Archive/Old Scans/scan_001.tiff"
  long="$work/backup/External drive (USB-C, 2 TB)/Rustash backups of this laptop/Documents and notes"
  mkdir -p "$(dirname "$long")" # the "drive" is mounted; the job folder is created by the run
  "$cli" config init >/dev/null
  "$cli" config add-source Documents "$docs" >/dev/null
  "$cli" config add-target Documents "$long" >/dev/null
  "$cli" config set settings.safety.max_delete_count 25 >/dev/null
  export RUSTASH_TEST_NOTIFY="$work/notifications.jsonl"
fi
fake_faults() { # $1 = JSON body for fake/faults
  curl -fsS -X POST -H 'Content-Type: application/json' -d "$1" "$RUSTASH_TEST_ICLOUD_RC/fake/faults" >/dev/null
}

# Hyprland's Lua API (0.56+). The window opens on a private headless output
# so the real desktop is left alone; focus is handed back afterwards.
real_mon=$(hyprctl monitors -j | python3 -c 'import json,sys; print([m["name"] for m in json.load(sys.stdin) if m["focused"]][0])')
real_x=$(hyprctl monitors -j | python3 -c "import json,sys; print([m['x'] for m in json.load(sys.stdin) if m['name']=='$real_mon'][0])")
real_w=$(hyprctl monitors -j | python3 -c "import json,sys; print(max(m['x']+m['width'] for m in json.load(sys.stdin)))")
real_ws=$(hyprctl monitors -j | python3 -c "import json,sys; print([m['activeWorkspace']['name'] for m in json.load(sys.stdin) if m['name']=='$real_mon'][0])")
cleanup() {
  pkill -x rustash-gui >/dev/null 2>&1 || true
  # The fake iCloud's upstream rclone is its child: stop it first (SIGTERM
  # skips the fake's destructors), then clear the fake's scratch folders.
  [ -n "${fake_pid:-}" ] && pkill -P "$fake_pid" >/dev/null 2>&1 || true
  [ -n "${fake_pid:-}" ] && kill "$fake_pid" >/dev/null 2>&1 || true
  [ -n "${fake_pid:-}" ] && find "${TMPDIR:-/tmp}" -maxdepth 1 -user "$(id -u)" -name 'rustash-fake-icloud-*' -exec rm -r -- {} + 2>/dev/null || true
  hyprctl eval 'hl.window_rule({ name = "rustash-shot", enabled = false })' >/dev/null 2>&1 || true
  hyprctl output remove "$mon" >/dev/null 2>&1 || true
  hyprctl eval "hl.dispatch(hl.dsp.focus({ monitor = \"$real_mon\" }))" >/dev/null 2>&1 || true
  # Back to the workspace that was showing before the run.
  sleep 0.3
  hyprctl eval "hl.dispatch(hl.dsp.focus({ workspace = \"$real_ws\" }))" >/dev/null 2>&1 || true
  echo "restored workspace $real_ws on $real_mon" >&2
}
trap cleanup EXIT
hyprctl eval "hl.monitor({ output = \"$real_mon\", mode = \"preferred\", position = \"${real_x}x0\", scale = 1 })" >/dev/null
hyprctl output create headless "$mon" >/dev/null
hyprctl eval "hl.dispatch(hl.dsp.focus({ monitor = \"$mon\" }))" >/dev/null
hyprctl eval "hl.dispatch(hl.dsp.focus({ workspace = \"name:rshot\" }))" >/dev/null
hyprctl eval "hl.monitor({ output = \"$mon\", mode = \"1320x920@60\", position = \"${real_w}x0\", scale = 1 })" >/dev/null
hyprctl eval "hl.window_rule({ name = \"rustash-shot\", enabled = true, match = { class = \"^(rustash-gui)\$\" }, workspace = \"name:rshot silent\" })" >/dev/null
hyprctl eval "hl.dispatch(hl.dsp.focus({ monitor = \"$real_mon\" }))" >/dev/null

shoot() { # $1 = name
  local geo
  geo=$(hyprctl clients -j | python3 -c '
import json,sys
for c in json.load(sys.stdin):
    if c.get("class")=="rustash-gui":
        x,y=c["at"]; w,h=c["size"]; print(f"{x},{y} {w}x{h}"); break')
  grim -g "$geo" "$out/$1.png"
  echo "shot $1"
}

pass() { # $1 = light|dark
  local log="$work/gui-$1.log" js="$work/drive-$1.js"
  { echo "const ENV = { pass: '$1', docs: '$docs', projects: '$projects', bulk: '$bulk', backup: '$work/backup', appleId: 'tester@icloud.example', password: 'correct horse battery', code: '123456', smsCode: '654321' };"; cat "$script"; } >"$js"
  : >"$log"
  RUSTASH_DEV_SCRIPT="$js" setsid "$gui" >"$log" 2>&1 </dev/null &
  place
  local seen=0
  while :; do
    sleep 0.15
    mapfile -t marks < <(grep -a '^RUSTASH_DEV_MARK ' "$log" | cut -d' ' -f2-)
    while ((seen < ${#marks[@]})); do
      m=${marks[$seen]}
      seen=$((seen + 1))
      case $m in
        done) cleanup_gui; return 0 ;;
        error:*) echo "$m" >&2; shoot "error-$1"; cleanup_gui; return 1 ;;
        info:*) echo "${m#info:}" ;;
        pick:*) echo "${m#pick:}" >"$RUSTASH_TEST_PICK_FOLDER"; echo "folder dialog will answer ${m#pick:}" ;;
        delete-files) # over the deletion limit (25): 40 of 60 notes
          for i in $(seq 1 40); do rm -f "$docs/Notes/note-$i.md"; done
          [ "$1" = dark ] && for i in $(seq 1 15); do echo "note $i" >"$docs/Notes/note-$i.md"; done
          # dark pass: delete again so the next run trips the limit
          [ "$1" = dark ] && rm -f "$docs/Finance/receipts/"r-{1..20}.png "$docs"/Notes/note-4{1..9}.md "$docs"/Notes/note-5*.md
          echo "deleted files" ;;
        touch-bulk) # change every Bulk file so the next run has 16,000 updates
          python3 - "$bulk" <<'PY'
import os, sys
for d, _, fs in os.walk(sys.argv[1]):
    for f in fs:
        with open(os.path.join(d, f), "a") as fh:
            fh.write("changed\n")
PY
          echo "touched bulk" ;;
        age-signin) # iCloud: last verified 27 days ago (re-verify reminder)
          python3 - "$RUSTASH_DATA_DIR/state.db" <<'PY'
import datetime, sqlite3, sys
at = (datetime.datetime.now(datetime.timezone.utc) - datetime.timedelta(days=27)).strftime("%Y-%m-%dT%H:%M:%SZ")
db = sqlite3.connect(sys.argv[1]); db.execute("UPDATE accounts SET signed_in_at=? WHERE provider='icloud'", (at,)); db.commit()
PY
          echo "aged iCloud sign-in" ;;
        expire-trust) fake_faults '{"trust_expired":true}'; echo "fake: trust token expired" ;;
        restore-trust) fake_faults '{}'; echo "fake: faults cleared" ;;
        web-access-off) fake_faults '{"web_access_off":true}'; echo "fake: web access off" ;;
        tray-check) # the tray icon is registered with the panel's StatusNotifierWatcher (Waybar, quickshell, ...)
          gp=$(pgrep -x rustash-gui | head -1 || true)
          ids=$(busctl --user list 2>/dev/null | awk -v p="$gp" '$2==p{print $1}' || true)
          items=$(busctl --user get-property org.kde.StatusNotifierWatcher /StatusNotifierWatcher \
            org.kde.StatusNotifierWatcher RegisteredStatusNotifierItems 2>/dev/null | tr ' ' '\n' || true)
          hit=""; for i in $ids; do hit="$hit$(printf '%s\n' "$items" | grep -F "\"$i/" || true)"; done
          echo "tray item registered for pid $gp: ${hit:-no}" | tee "$work/tray-items.txt" ;;
        close-window) # close-to-tray: closing hides the window, the app keeps running
          addr=$(hyprctl clients -j | python3 -c 'import json,sys; print(next((c["address"] for c in json.load(sys.stdin) if c["class"]=="rustash-gui"), ""))' || true)
          hyprctl eval "hl.dispatch(hl.dsp.window.close({ window = 'address:$addr' }))" >/dev/null 2>&1 || true
          sleep 1.5
          visible=$(hyprctl clients -j | python3 -c 'import json,sys; print(sum(1 for c in json.load(sys.stdin) if c["class"]=="rustash-gui"))')
          echo "close-to-tray: windows mapped after close: $visible; process alive: $(pgrep -x rustash-gui >/dev/null && echo yes || echo no)" | tee "$work/close-to-tray.txt" ;;
        start-cli)
          (RUSTASH_CONFIG="$RUSTASH_CONFIG" RUSTASH_DATA_DIR="$RUSTASH_DATA_DIR" "$cli" run --source Bulk --no-progress >"$work/cli.log" 2>&1; echo "cli exit $?" >>"$work/cli.log") &
          echo "cli started" ;;
        *) shoot "$m" ;;
      esac
    done
    if ! pgrep -x rustash-gui >/dev/null && ((seen > 0)); then echo "app exited" >&2; return 1; fi
  done
}
place() { # float the window at a fixed size below the bar of the headless output
  local addr="" i
  for i in $(seq 1 100); do
    addr=$(hyprctl clients -j | python3 -c 'import json,sys; print(next((c["address"] for c in json.load(sys.stdin) if c["class"]=="rustash-gui"), ""))')
    [ -n "$addr" ] && break
    sleep 0.1
  done
  read -r mx top < <(hyprctl monitors -j | python3 -c "import json,sys; m=[m for m in json.load(sys.stdin) if m['name']=='$mon'][0]; print(m['x'], m['y']+m['reserved'][1])")
  hyprctl eval "hl.dispatch(hl.dsp.window.float({ action = 'on', window = 'address:$addr' }))" >/dev/null
  hyprctl eval "hl.dispatch(hl.dsp.window.resize({ x = 1280, y = 860, window = 'address:$addr' }))" >/dev/null
  hyprctl eval "hl.dispatch(hl.dsp.window.move({ x = $((mx + 20)), y = $((top + 10)), window = 'address:$addr' }))" >/dev/null
  hyprctl eval "hl.dispatch(hl.dsp.focus({ monitor = \"$real_mon\" }))" >/dev/null
}
cleanup_gui() {
  sleep 0.3
  pkill -x rustash-gui >/dev/null 2>&1 || true
  sleep 1
}

pass light
pass dark
if [ "$mode" = order ]; then
  echo "--- CLI order after the GUI's changes (rustash list)"
  "$cli" list
  exit 0
fi
if [ "$mode" = desktop ]; then
  echo "--- notifications recorded (RUSTASH_TEST_NOTIFY)"; cat "$work/notifications.jsonl" 2>/dev/null || echo "(none)"
  echo "--- log files"; ls -l "$RUSTASH_DATA_DIR/logs" 2>/dev/null || true
  echo "--- GUI log excerpt"; grep -h "run finished\|notification\|job finished" "$RUSTASH_DATA_DIR"/logs/rustash-gui.*.log 2>/dev/null | head -12 || true
  exit 0
fi
if [ "$mode" = icloud ]; then
  echo "--- CLI account status (same files, same fake iCloud)"
  "$cli" account status || true
  echo "--- iCloud stand-in tree"; (cd "$work/icloud-drive" && find . -maxdepth 4 | sort | head -40)
  exit 0
fi
if [ "$mode" = cloud ]; then
  echo "--- CLI account status (same files, same fake cloud)"
  "$cli" account status || true
  "$cli" vault status || true
  exit 0
fi
echo "--- CLI log"; cat "$work/cli.log" || true
echo "--- backup tree"; (cd "$work/backup" && find . -maxdepth 3 | sort | head -50)
