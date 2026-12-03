# Rustash PowerShell helpers. Import with:  Import-Module "$PSScriptRoot\Rustash.psm1"
# (or copy Invoke-Rustash into your $PROFILE). Requires `rustash` on PATH.

function Invoke-Rustash {
    [CmdletBinding()]
    param(
        [string[]]$Source,
        [switch]$AllSources,
        [switch]$DryRun,
        [switch]$Yes,
        [switch]$Json
    )
    $argv = @('run')
    foreach ($s in $Source) { $argv += @('--source', $s) }
    if ($AllSources) { $argv += '--all-sources' }
    if ($DryRun) { $argv += '--dry-run' }
    if ($Yes)    { $argv += '--yes' }
    $result = $null
    if ($Json) {
        $result = & rustash @argv --output json | ConvertFrom-Json
    } else {
        & rustash @argv
    }
    switch ($LASTEXITCODE) {
        0   { Write-Host 'Backup complete.' -ForegroundColor Green }
        1   { Write-Warning 'Backup finished, but some files failed: rustash history --run <id>' }
        3   { Write-Warning 'Sign-in needed: run "rustash auth status".' }
        4   { Write-Warning 'A backup is already running.' }
        5   { Write-Warning 'Safety stop (deletion limit or empty source). Review with -DryRun, then rerun with -Yes.' }
        6   { Write-Warning 'Nothing could run: is the backup drive connected?' }
        130 { Write-Warning 'Interrupted.' }
        default { Write-Error "Rustash exited with code $LASTEXITCODE" }
    }
    if ($Json) { return $result }
}

Set-Alias backup Invoke-Rustash
Export-ModuleMember -Function Invoke-Rustash -Alias backup
