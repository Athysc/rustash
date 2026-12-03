# Rustash bash helper. Source it from ~/.bashrc:  source /path/to/rustash.bash
# Completions:  rustash completions bash > ~/.local/share/bash-completion/completions/rustash

backup() {
  rustash run "$@"
  local code=$?
  case $code in
    0)   echo "Backup complete." ;;
    1)   echo "Backup finished, but some files failed: rustash history --run <id>" >&2 ;;
    3)   echo "Sign-in needed: rustash auth status" >&2 ;;
    4)   echo "A backup is already running." >&2 ;;
    5)   echo "Safety stop (deletion limit or empty source): review with --dry-run, rerun with --yes" >&2 ;;
    6)   echo "Nothing could run: is the backup drive connected?" >&2 ;;
    130) echo "Interrupted." >&2 ;;
  esac
  return $code
}

# JSON example: list targets that did not finish cleanly.
#   rustash run --output json | jq '.targets[] | select(.status != "ok")'
