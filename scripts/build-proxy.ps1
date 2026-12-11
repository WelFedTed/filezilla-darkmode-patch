#Requires -Version 7
<#
.SYNOPSIS
    Build the zlib1.dll proxy that loads the dark-mode add-on into FileZilla.

.DESCRIPTION
    FileZilla has no plugin interface, so the add-on is loaded by replacing
    FileZilla's bundled zlib1.dll with a proxy. The proxy forwards every zlib
    export to the renamed original (zlib1_filezilla_darkmode.dll), except crc32 and adler32,
    which it routes through filezilla_darkmode.dll — resolving one of those at start-up
    pulls filezilla_darkmode.dll into the process, which starts the theming, and the
    wrappers there hand the call on to the real zlib (see addon/src/shim.rs).

    The proxy is a pure forwarder DLL (no code of its own), built directly with
    the MSVC linker because a Rust cdylib cannot both forward exports and carry
    code. Export names come from addon/zlib1-exports.txt.

.OUTPUTS
    <OutDir>\zlib1.dll  (default OutDir: target\release)
#>
[CmdletBinding()]
param(
    [string]$OutDir
)

$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot -Parent
if (-not $OutDir) { $OutDir = Join-Path $root 'target\release' }

# Symbols routed through the add-on instead of straight to the real zlib.
$throughAddon = @('crc32', 'adler32')

# Locate the MSVC linker via vswhere.
$vswhere = "${env:ProgramFiles(x86)}\Microsoft Visual Studio\Installer\vswhere.exe"
if (-not (Test-Path $vswhere)) { throw "vswhere not found; install Visual Studio 2022 build tools" }
$vsPath = & $vswhere -latest -products * -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath
if (-not $vsPath) { throw "no Visual Studio with the C++ build tools found" }
$link = Get-ChildItem "$vsPath\VC\Tools\MSVC\*\bin\Hostx64\x64\link.exe" |
    Sort-Object FullName | Select-Object -Last 1
if (-not $link) { throw "link.exe not found under $vsPath" }

$names = Get-Content (Join-Path $root 'addon\zlib1-exports.txt') |
    ForEach-Object { $_.Trim() } |
    Where-Object { $_ -and -not $_.StartsWith('#') }

$def = Join-Path $OutDir 'zlib1.def'
New-Item -ItemType Directory -Force $OutDir | Out-Null
$lines = @('EXPORTS')
foreach ($n in $names) {
    $target = if ($throughAddon -contains $n) { "filezilla_darkmode.$n" } else { "zlib1_filezilla_darkmode.$n" }
    $lines += "    $n=$target"
}
Set-Content $def ($lines -join "`n") -Encoding ascii

$out = Join-Path $OutDir 'zlib1.dll'
& $link.FullName /DLL /NOENTRY "/DEF:$def" "/OUT:$out" /MACHINE:X64 /NOLOGO
if ($LASTEXITCODE) { throw "link.exe failed (exit $LASTEXITCODE)" }
Write-Host "==> Built $out (forwarder proxy)" -ForegroundColor Green
