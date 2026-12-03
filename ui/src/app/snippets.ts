// Automation → script builder (D7: users schedule runs with their own
// scripts). Flags and exit codes are the real CLI's (crates/rustash-cli,
// docs/cli.md, plan §4.4).

export type ShellKind = "pwsh" | "bash" | "fish" | "cmd";
export type Output = "human" | "json" | "ndjson";

export interface AutoOpts {
  shell: ShellKind;
  /** "all" = sources in Run all, "every" = --all-sources, else a source name. */
  target: "all" | "every" | { name: string };
  dry: boolean;
  quiet: boolean;
  output: Output;
  noProgress: boolean;
  verbose: boolean;
  yes: boolean;
}

export const SHELLS: [ShellKind, string][] = [
  ["pwsh", "PowerShell"],
  ["bash", "bash / zsh"],
  ["fish", "fish"],
  ["cmd", "Windows .cmd"],
];

export const SCRIPT_NAME: Record<ShellKind, string> = { pwsh: "Backup.ps1", bash: "backup.sh", fish: "backup.fish", cmd: "backup.cmd" };

export const EXIT_CODES: [number, string][] = [
  [0, "All selected jobs succeeded (warnings and disabled-provider skips allowed)"],
  [1, "Completed, but some files or destinations failed"],
  [2, "Usage or config error"],
  [3, "Sign-in needed: a cloud account must be signed in (again), or the credential vault is locked"],
  [4, "Another run (the app or another terminal) holds the lock for a requested source"],
  [5, "Safety guard: deletion limit hit and not confirmed (copies still ran; deletions were skipped), or the source folder is missing or empty"],
  [6, "Nothing could run: every selected destination unavailable (drive not mounted, provider disabled)"],
  [130, "Interrupted (Ctrl-C). Temp files are cleaned up and state stays consistent"],
];

/** Quote one argument for a shell (only when needed). */
export function quote(shell: ShellKind, v: string): string {
  if (/^[A-Za-z0-9_./:\\=-]+$/.test(v)) return v;
  if (shell === "pwsh") return `'${v.replace(/'/g, "''")}'`;
  if (shell === "cmd") return `"${v.replace(/"/g, '""')}"`;
  if (shell === "fish") return `'${v.replace(/\\/g, "\\\\").replace(/'/g, "\\'")}'`;
  return `'${v.replace(/'/g, "'\\''")}'`;
}

/** Arguments after the program name. */
export function cliArgs(a: AutoOpts): string[] {
  const parts = ["run"];
  if (a.target === "every") parts.push("--all-sources");
  else if (a.target !== "all") parts.push("--source", a.target.name);
  if (a.dry) parts.push("--dry-run");
  if (a.output !== "human") parts.push("--output", a.output);
  if (a.noProgress) parts.push("--no-progress");
  if (a.quiet) parts.push("--quiet");
  if (a.verbose) parts.push("--verbose");
  if (a.yes) parts.push("--yes");
  return parts;
}

/** The command line, with the program quoted for the shell. */
export function oneLiner(a: AutoOpts, program: string): string {
  const prog = quote(a.shell, program);
  const head = a.shell === "pwsh" && prog.startsWith("'") ? `& ${prog}` : prog;
  return [head, ...cliArgs(a).map((x) => quote(a.shell, x))].join(" ");
}

export function snippet(a: AutoOpts, program: string): string {
  const cmd = oneLiner(a, program);
  const what =
    a.target === "all" ? 'every source included in "Run all"' : a.target === "every" ? 'every source (ignores the "Run all" switch)' : `source "${a.target.name}"`;
  const jq = a.output === "json" ? ` | jq '.targets[] | select(.status != "ok")'` : a.output === "ndjson" ? ` | jq -c 'select(.event == "target_done")'` : "";
  if (a.shell === "bash")
    return `#!/usr/bin/env bash
# Rustash: mirror ${what}
${cmd}${jq}
code=${jq ? "${PIPESTATUS[0]}" : "$?"}
case $code in
  0) echo "Backup complete." ;;
  4) echo "A backup of this source is already running." >&2 ;;
  5) echo "Deletion limit hit (or source missing/empty); review with: rustash run --dry-run" >&2 ;;
  6) echo "No destination was reachable (drive not mounted?)." >&2 ;;
  *) echo "rustash exited with code $code" >&2 ;;
esac
exit $code`;
  if (a.shell === "fish")
    return `#!/usr/bin/env fish
# Rustash: mirror ${what}
${cmd}${jq}
set -l code ${jq ? "$pipestatus[1]" : "$status"}
switch $code
    case 0
        set_color green; echo 'Backup complete.'; set_color normal
    case 4
        echo 'A backup of this source is already running.' >&2
    case 5
        echo 'Deletion limit hit (or source missing/empty); try: rustash run --dry-run' >&2
    case 6
        echo 'No destination was reachable (drive not mounted?).' >&2
    case '*'
        echo "rustash exited with code $code" >&2
end
exit $code`;
  if (a.shell === "pwsh") {
    const body =
      a.output === "json"
        ? `$result = ${cmd} | ConvertFrom-Json
$result.targets | Where-Object status -ne 'ok' | Format-Table source, kind, location, status, message`
        : a.output === "ndjson"
          ? `${cmd} | ForEach-Object { $_ | ConvertFrom-Json } |
    Where-Object event -eq 'target_done'`
          : cmd;
    return `# Rustash: mirror ${what}
${body}
switch ($LASTEXITCODE) {
    0 { Write-Host 'Backup complete.' -ForegroundColor Green }
    4 { Write-Warning 'A backup of this source is already running.' }
    5 { Write-Warning 'Deletion limit hit (or source missing/empty). Review with --dry-run.' }
    6 { Write-Warning 'No destination was reachable (drive not mounted?).' }
    default { Write-Error "Rustash exited with code $LASTEXITCODE" }
}
exit $LASTEXITCODE`;
  }
  return `@echo off
rem Rustash: mirror ${what}
${cmd}
set code=%ERRORLEVEL%
if %code%==0 echo Backup complete.
if %code%==4 echo A backup of this source is already running. 1>&2
if %code%==5 echo Deletion limit hit; review with: rustash run --dry-run 1>&2
if %code%==6 echo No destination was reachable. 1>&2
exit /b %code%`;
}
