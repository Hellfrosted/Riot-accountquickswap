#requires -Version 7.0
<#
.SYNOPSIS
Runs the local checks for Riot Switcher.

.DESCRIPTION
Fast checks by default: Rust formatting, Clippy with warnings denied, and the
headless GDScript tests. -Full adds the Verus proof and debug/release builds
(the same checks CI runs). -Import adds the documented Godot import smoke check.
#>
[CmdletBinding()]
param(
    [switch]$Full,
    [switch]$Import,
    [string]$Godot = "godot"
)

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

if (-not (Get-Command $Godot -ErrorAction SilentlyContinue)) {
    throw "Godot executable '$Godot' was not found. Pass -Godot with a full path."
}

Invoke-Check "rustfmt --check" $verified "cargo" @("+$toolchain", "fmt", "--all", "--", "--check")
Invoke-Check "clippy (warnings are errors)" $verified "cargo" @("+$toolchain", "clippy", "--locked", "--workspace", "--all-targets", "--", "-D", "warnings")
Invoke-Check "headless GDScript tests" $root $Godot @("--headless", "--path", ".", "--script", "res://tests/run_tests.gd")

if ($Full) {
    Write-Host "`n== Verus proof + debug/release builds ==" -ForegroundColor Cyan
    & (Join-Path $verified "verify.ps1") -Release
}

if ($Import) {
    Invoke-Check "Godot headless import" $root $Godot @("--headless", "--path", ".", "--editor", "--import")
}

Write-Host "`nAll checks passed." -ForegroundColor Green
