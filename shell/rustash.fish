# Rustash fish helper. Save as ~/.config/fish/functions/backup.fish
# Completions:  rustash completions fish > ~/.config/fish/completions/rustash.fish

function backup --description 'Run Rustash backups'
    rustash run $argv
    set -l code $status
    switch $code
        case 0
            set_color green; echo 'Backup complete.'; set_color normal
        case 1
            echo 'Backup finished, but some files failed: rustash history --run <id>' >&2
        case 3
            echo 'Sign-in needed: rustash auth status' >&2
        case 4
            echo 'A backup is already running.' >&2
        case 5
            echo 'Safety stop (deletion limit or empty source): backup --dry-run, then backup --yes' >&2
        case 6
            echo 'Nothing could run: is the backup drive connected?' >&2
        case 130
            echo 'Interrupted.' >&2
    end
    return $code
end
