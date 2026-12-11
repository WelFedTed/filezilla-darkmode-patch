#Requires -Version 7
<#
.SYNOPSIS
    Builds, tests and publishes a GitHub release from this machine.

.DESCRIPTION
    Publishes the version in Cargo.toml ([workspace.package] version) as tag
    v<version>. Steps:
      1. checks the working tree is clean, on main, and in sync with origin;
      2. checks the tag does not already exist locally or on GitHub;
      3. takes the release notes from the version's section of CHANGELOG.md
         (see release-notes.ps1), refusing to go on if there is none;
      4. runs scripts/build.ps1 (format check, tests, release build, smoke test);
      5. tags the commit, pushes the tag, and creates the GitHub release with
         those notes, dist\filezilla-darkmode-patcher.exe and its .sha256 file.
    Before running this: bump the version in Cargo.toml, rename CHANGELOG.md's
    "## Unreleased" heading to "## <version> — <date>", and commit both.

.EXAMPLE
    ./scripts/release.ps1 -DryRun   # do every check and the build, publish nothing
    ./scripts/release.ps1           # publish
#>
[CmdletBinding()]
param(
    # Run every check and the build, but create no tag and no release.
    [switch]$DryRun
)

$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot -Parent
Push-Location $root
try {
    function Assert-Ok([string]$What) {
        if ($LASTEXITCODE) { throw "$What failed (exit code $LASTEXITCODE)" }
    }

    $version = (Select-String -Path Cargo.toml -Pattern '^version\s*=\s*"([^"]+)"').Matches[0].Groups[1].Value
    $tag = "v$version"
    Write-Host "==> Releasing $tag$(if ($DryRun) { ' (dry run)' })" -ForegroundColor Cyan

    # 1. Clean tree, on main, in sync with origin.
    $dirty = git status --porcelain
    Assert-Ok 'git status'
    if ($dirty) { throw "working tree has uncommitted changes:`n$dirty" }
    $branch = git branch --show-current
    if ($branch -ne 'main') { throw "on branch '$branch'; releases are made from main" }
    git fetch --quiet origin main
    Assert-Ok 'git fetch'
    $local = git rev-parse HEAD
    $remote = git rev-parse origin/main
    if ($local -ne $remote) { throw "main is not in sync with origin/main; push or pull first" }

    # 2. Tag must be new.
    git rev-parse -q --verify "refs/tags/$tag" | Out-Null
    if ($LASTEXITCODE -eq 0) { throw "tag $tag already exists locally; bump the version in Cargo.toml" }
    $remoteTag = git ls-remote --tags origin "refs/tags/$tag"
    Assert-Ok 'git ls-remote'
    if ($remoteTag) { throw "tag $tag already exists on GitHub; bump the version in Cargo.toml" }
    $global:LASTEXITCODE = 0

    # 3. Release notes, from CHANGELOG.md. Checked before the slow build, and
    #    written as UTF-8 so characters such as '…' reach GitHub intact.
    $previous = git describe --tags --abbrev=0 HEAD 2>$null
    $global:LASTEXITCODE = 0
    $notesFile = Join-Path ([IO.Path]::GetTempPath()) "filezilla-darkmode-notes-$tag.md"
    & (Join-Path $PSScriptRoot 'release-notes.ps1') -Version $version -PreviousTag $previous |
        Set-Content -Path $notesFile -Encoding utf8NoBOM

    # 4. Build and test.
    & (Join-Path $PSScriptRoot 'build.ps1')

    $assets = @('dist/filezilla-darkmode-patcher.exe', 'dist/filezilla-darkmode-patcher.exe.sha256')
    foreach ($a in $assets) { if (-not (Test-Path $a)) { throw "missing build output $a" } }

    if ($DryRun) {
        Write-Host "==> Dry run: would tag $local as $tag and publish:" -ForegroundColor Yellow
        $assets | ForEach-Object { Write-Host "    $_" }
        Write-Host "==> with these notes:" -ForegroundColor Yellow
        Get-Content $notesFile -Encoding utf8 | ForEach-Object { Write-Host "    $_" }
        return
    }

    # 5. Tag and publish.
    git tag -a $tag -m "Release $tag"
    Assert-Ok 'git tag'
    git push origin $tag
    Assert-Ok 'git push tag'
    gh release create $tag @assets --title "FileZilla Dark Mode Patcher $tag" --notes-file $notesFile
    Assert-Ok 'gh release create'
    Write-Host "==> Published $tag" -ForegroundColor Green
}
finally {
    Pop-Location
}
