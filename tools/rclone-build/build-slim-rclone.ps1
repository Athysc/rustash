<#
.SYNOPSIS
  Build the slim rclone sidecar (local + iclouddrive backends only) from the
  pinned upstream tag. Windows counterpart of build-slim-rclone.sh (plan §9.4).

.EXAMPLE
  pwsh tools/rclone-build/build-slim-rclone.ps1 -Full
.EXAMPLE
  pwsh tools/rclone-build/build-slim-rclone.ps1 -Target linux-amd64

  Needs git and Go (version per rclone's go.mod) on PATH, network on first run.
#>
[CmdletBinding()]
param(
    [string]$Target = "",   # GOOS-GOARCH, e.g. windows-amd64 (default: host)
    [switch]$Full,          # also build full upstream rclone for a size comparison
    [string]$OutDir = ""    # default: <repo>/target/rclone-slim
)
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest

$here = $PSScriptRoot
$repo = (Resolve-Path (Join-Path $here '..\..')).Path
$pin = @{}
foreach ($line in Get-Content (Join-Path $here 'rclone-pin.env')) {
    if ($line -match '^\s*([A-Z_]+)=(.+?)\s*$') { $pin[$Matches[1]] = $Matches[2] }
}
$tag = $pin['RCLONE_TAG']; $commit = $pin['RCLONE_COMMIT']
if (-not $OutDir) { $OutDir = Join-Path $repo 'target\rclone-slim' }

function Invoke-Native {
    param([string]$Exe, [string[]]$ArgList)
    & $Exe @ArgList
    if ($LASTEXITCODE -ne 0) { throw "$Exe $($ArgList -join ' ') failed with exit code $LASTEXITCODE" }
}

if ($Target) {
    $parts = $Target.Split('-', 2)
    $env:GOOS = $parts[0]; $env:GOARCH = $parts[1]
}
$goos = (& go env GOOS).Trim(); $goarch = (& go env GOARCH).Trim()
$ext = if ($goos -eq 'windows') { '.exe' } else { '' }

$src = Join-Path $repo "target\rclone-build\rclone-$tag"
# Read HEAD from the clone's own .git only: "git -C" would walk up to the
# Rustash repo if the clone is broken (e.g. a partial CI cache restore).
function Get-SrcHead {
    $gitDir = '--git-dir=' + (Join-Path $src '.git')
    $h = & git $gitDir rev-parse --verify --quiet HEAD 2>$null
    if ($LASTEXITCODE -eq 0 -and $h) { return "$h".Trim() }
    return $null
}
if (-not (Get-SrcHead)) {
    if (Test-Path $src) { Remove-Item -Recurse -Force $src }
    New-Item -ItemType Directory -Force -Path (Split-Path $src) | Out-Null
    # Fetch the pinned commit itself: a shallow clone of the annotated tag works
    # too, but git then warns "refs/tags/... is not a commit!".
    Invoke-Native git @('init', '--quiet', $src)
    Invoke-Native git @('-C', $src, 'fetch', '--quiet', '--depth', '1', 'https://github.com/rclone/rclone.git', $commit)
    Invoke-Native git @('-C', $src, '-c', 'advice.detachedHead=false', 'checkout', '--quiet', 'FETCH_HEAD')
}
$actual = Get-SrcHead
if ($actual -ne $commit) { throw "$tag resolved to $actual, expected $commit (pin mismatch)" }

$slimDir = Join-Path $src 'rustash\slim'
New-Item -ItemType Directory -Force -Path $slimDir, $OutDir | Out-Null
Copy-Item (Join-Path $here 'slim\main.go') (Join-Path $slimDir 'main.go') -Force

$env:CGO_ENABLED = '0'
$ldBase = '-s -X github.com/rclone/rclone/fs.Version'
$slimOut = Join-Path $OutDir "rustash-rclone-$goos-$goarch$ext"
Write-Host "Building slim rclone $tag for $goos/$goarch ..."
Push-Location $src
try {
    Invoke-Native go @('build', '-trimpath', '-ldflags', "$ldBase=$tag-rustash-slim", '-o', $slimOut, './rustash/slim')
    $slimSize = (Get-Item $slimOut).Length
    Write-Host ("slim: {0}  {1} bytes ({2:N1} MiB)" -f $slimOut, $slimSize, ($slimSize / 1MB))
    if ($Full) {
        $fullOut = Join-Path $OutDir "rclone-full-$goos-$goarch$ext"
        Write-Host "Building full rclone $tag for $goos/$goarch (comparison only) ..."
        Invoke-Native go @('build', '-trimpath', '-ldflags', "$ldBase=$tag", '-o', $fullOut, '.')
        $fullSize = (Get-Item $fullOut).Length
        Write-Host ("full: {0}  {1} bytes ({2:N1} MiB)" -f $fullOut, $fullSize, ($fullSize / 1MB))
        Write-Host ("slim is {0:N0}% of full" -f (100 * $slimSize / $fullSize))
    }
} finally {
    Pop-Location
}
