#Requires -Version 7
<#
.SYNOPSIS
    Checks, tests and builds the patcher locally.

.DESCRIPTION
    Runs the formatting check and the test suite, builds the release exe,
    smoke-tests it, and copies it to dist\ with a SHA-256 checksum file.
    This replaces CI: run it before every commit and before releasing.

.EXAMPLE
    ./scripts/build.ps1
#>
[CmdletBinding()]
param(
    # Skip `cargo test` (the formatting check and smoke test still run).
    [switch]$SkipTests
)

$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot -Parent
Push-Location $root
try {
    function Invoke-Step([string]$Name, [scriptblock]$Command) {
        Write-Host "==> $Name" -ForegroundColor Cyan
        & $Command
        if ($LASTEXITCODE) { throw "$Name failed (exit code $LASTEXITCODE)" }
    }

    $version = (Select-String -Path Cargo.toml -Pattern '^version\s*=\s*"([^"]+)"').Matches[0].Groups[1].Value

    Invoke-Step 'Check formatting' { cargo fmt --all --check }
    if (-not $SkipTests) {
        Invoke-Step 'Run tests' { cargo test --workspace }
    }
    # Build the add-on DLL and the zlib proxy first, then stage both so the
    # patcher embeds the real DLLs (not the build.rs placeholders).
    Invoke-Step 'Build add-on DLL' { cargo build -p filezilla-darkmode-addon --release }
    Invoke-Step 'Build zlib proxy' { & (Join-Path $PSScriptRoot 'build-proxy.ps1') -OutDir (Join-Path $root 'target\release') }
    $embedded = Join-Path $root 'patcher\embedded'
    New-Item -ItemType Directory -Force $embedded | Out-Null
    Copy-Item (Join-Path $root 'target\release\filezilla_darkmode.dll') (Join-Path $embedded 'filezilla_darkmode.dll') -Force
    Copy-Item (Join-Path $root 'target\release\zlib1.dll') (Join-Path $embedded 'zlib1.dll') -Force
    Invoke-Step 'Build patcher' { cargo build -p filezilla-darkmode-patcher --release }

    $dist = Join-Path $root 'dist'
    New-Item -ItemType Directory -Force $dist | Out-Null
    $exe = Join-Path $dist 'filezilla-darkmode-patcher.exe'
    Copy-Item target/release/filezilla-darkmode-patcher.exe $exe -Force

    Write-Host '==> Smoke test' -ForegroundColor Cyan
    $reported = & $exe --version
    if ($LASTEXITCODE -or $reported -ne "filezilla-darkmode-patcher $version") {
        throw "smoke test: --version printed '$reported' (exit $LASTEXITCODE), expected 'filezilla-darkmode-patcher $version'"
    }
    $json = & $exe status --json
    switch ($LASTEXITCODE) {
        0 { $st = $json | ConvertFrom-Json; Write-Host "    found FileZilla $($st.version) at $($st.dir)" }
        3 { Write-Host '    no FileZilla installed here; status check skipped' }
        default { throw "smoke test: status --json failed (exit $LASTEXITCODE)" }
    }

    $hash = (Get-FileHash $exe -Algorithm SHA256).Hash.ToLowerInvariant()
    "$hash  filezilla-darkmode-patcher.exe" | Set-Content "$exe.sha256" -Encoding ascii -NoNewline
    $size = '{0:N1} MB' -f ((Get-Item $exe).Length / 1MB)
    Write-Host "==> Built dist\filezilla-darkmode-patcher.exe v$version ($size)" -ForegroundColor Green
    Write-Host "    sha256 $hash"
}
finally {
    Pop-Location
}
