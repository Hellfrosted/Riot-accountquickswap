#requires -Version 7.0
<#
.SYNOPSIS
Runs formatting, Clippy and the Verus proof for Riot Switcher.

.DESCRIPTION
-Full adds native debug and release builds, matching CI.
#>
[CmdletBinding()]
param([switch]$Full)

$ErrorActionPreference = "Stop"
$root = Split-Path -Parent $PSScriptRoot
Set-Location $root

$toolchain = "1.99.1-x86_64-pc-windows-msvc"
$verified = Join-Path $root "verified"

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

if ($Full) {
    Write-Host "`n== Verus proof + debug/release builds ==" -ForegroundColor Cyan
    & (Join-Path $verified "verify.ps1") -Release
} else {
    Write-Host "`n== Verus proof ==" -ForegroundColor Cyan
    & (Join-Path $verified "verify.ps1") -ProofOnly
}

Write-Host "`nAll checks passed." -ForegroundColor Green
