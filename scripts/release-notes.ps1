#Requires -Version 7
<#
.SYNOPSIS
    Prints the GitHub release notes for one version, taken from CHANGELOG.md.

.DESCRIPTION
    Finds the section headed "## <version>" in CHANGELOG.md and prints it,
    followed by a "Full Changelog" link (comparing with -PreviousTag when
    given). Fails if the changelog has no notes for that version, so a release
    is never published without them. Used by release.ps1.

.EXAMPLE
    ./scripts/release-notes.ps1 -Version 0.1.2 -PreviousTag v0.1.1
#>
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$Version,
    [string]$PreviousTag
)

$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot -Parent
$lines = Get-Content (Join-Path $root 'CHANGELOG.md')

$heading = "^##\s+v?$([regex]::Escape($Version))(\s|$)"
$start = -1
for ($i = 0; $i -lt $lines.Count; $i++) {
    if ($lines[$i] -match $heading) { $start = $i; break }
}
if ($start -lt 0) {
    throw "CHANGELOG.md has no section for $Version. Rename '## Unreleased' to '## $Version — $(Get-Date -Format yyyy-MM-dd)' (or add one), commit, and try again."
}
$body = for ($i = $start + 1; $i -lt $lines.Count -and $lines[$i] -notmatch '^##\s'; $i++) { $lines[$i] }
# GitHub shows a single line break as a break, so rejoin the lines the
# changelog wraps for readability: an indented line continues the one above.
$joined = [System.Collections.Generic.List[string]]::new()
foreach ($line in $body) {
    if ($line -match '^\s{2,}\S' -and $joined.Count -and $joined[-1].Trim()) {
        $joined[-1] = "$($joined[-1]) $($line.Trim())"
    } else {
        $joined.Add($line)
    }
}
$body = ($joined -join "`n").Trim()
if (-not $body) { throw "CHANGELOG.md's section for $Version is empty" }

# owner/repo from the origin remote (https or ssh form).
$url = git -C $root remote get-url origin
$repo = [regex]::Match($url, 'github\.com[:/](.+?)(\.git)?$').Groups[1].Value
$tag = "v$Version"
$link = if ($PreviousTag) {
    "https://github.com/$repo/compare/$PreviousTag...$tag"
} else {
    "https://github.com/$repo/commits/$tag"
}
"$body`n`n**Full Changelog**: $link"
