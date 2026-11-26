#requires -Version 7.0
<#
.SYNOPSIS
Runs formatting, Clippy, runtime tests and the Verus proof for Riot Switcher.

.DESCRIPTION
-Full adds native debug and release builds. Pass -ReleaseTag vX.Y.Z to check a planned release.
#>
[CmdletBinding()]
param([switch]$Full, [string]$ReleaseTag)

$ErrorActionPreference = "Stop"
$root = Split-Path -Parent $PSScriptRoot
Set-Location $root

$toolchain = "1.99.1-x86_64-pc-windows-msvc"
$verified = Join-Path $root "verified"

if ($ReleaseTag) {
    if (-not $Full) { throw '-ReleaseTag requires -Full.' }
    $manifest = Get-Content -Raw -LiteralPath (Join-Path $verified 'desktop/Cargo.toml')
    if ($manifest -notmatch '(?m)^version = "([^"]+)"\s*$') {
        throw 'Cannot read the version from verified/desktop/Cargo.toml.'
    }
    $expected = "v$($Matches[1])"
    if ($ReleaseTag -cne $expected) { throw "Expected release tag $expected, got $ReleaseTag." }
}

function Invoke-Check {
    param(
        [string]$Label,
        [string]$WorkingDirectory,
        [string]$Command,
        [string[]]$Arguments
    )
    Write-Host "`n== $Label ==" -ForegroundColor Cyan
    Push-Location $WorkingDirectory
    try {
        & $Command @Arguments
        $code = $LASTEXITCODE
    }
    finally {
        Pop-Location
    }
    if ($code -ne 0) {
        throw "$Label failed with exit code $code."
    }
}

Invoke-Check "rustfmt --check" $verified "cargo" @("+$toolchain", "fmt", "--all", "--", "--check")
Invoke-Check "clippy (warnings are errors)" $verified "cargo" @("+$toolchain", "clippy", "--locked", "--workspace", "--all-targets", "--", "-D", "warnings")
Invoke-Check "runtime regression tests" $verified "cargo" @("+$toolchain", "test", "--locked", "--workspace")

if ($Full) {
    Write-Host "`n== Verus proof + debug/release builds ==" -ForegroundColor Cyan
    & (Join-Path $verified "verify.ps1") -Release
} else {
    Write-Host "`n== Verus proof ==" -ForegroundColor Cyan
    & (Join-Path $verified "verify.ps1") -ProofOnly
}

Write-Host "`nAll checks passed." -ForegroundColor Green
