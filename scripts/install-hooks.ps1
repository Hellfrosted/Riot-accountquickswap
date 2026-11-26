#requires -Version 7.0
<#
.SYNOPSIS
Enables or disables the tracked pre-commit hook for Riot Switcher.

.DESCRIPTION
Sets core.hooksPath to the tracked .githooks directory so the fence is shared
with the repository instead of living only in one clone's .git/hooks folder.
#>
[CmdletBinding()]
param(
    [switch]$Uninstall,
    [switch]$Force
)

$ErrorActionPreference = "Stop"
$root = Split-Path -Parent $PSScriptRoot
Set-Location $root

$current = git config --local --get core.hooksPath

if ($Uninstall) {
    if ($current -eq ".githooks") {
        git config --local --unset core.hooksPath
        Write-Host "Disabled the pre-commit hook (removed core.hooksPath)." -ForegroundColor Green
    }
    else {
        Write-Host "core.hooksPath was not set to .githooks; nothing to disable."
    }
    exit 0
}

if (-not (Test-Path (Join-Path $root ".githooks/pre-commit"))) {
    throw "Tracked hook .githooks/pre-commit is missing."
}

if ($current -and $current -ne ".githooks" -and -not $Force) {
    throw "core.hooksPath is already '$current'. Re-run with -Force to replace it."
}

git config --local core.hooksPath .githooks
Write-Host "Enabled the pre-commit hook (core.hooksPath=.githooks)." -ForegroundColor Green
Write-Host "The pre-commit check includes runtime tests and the Verus proof. Use scripts/check.ps1 -Full for build or release changes."
