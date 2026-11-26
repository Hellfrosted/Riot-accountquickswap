#requires -Version 7.0
<#
.SYNOPSIS
Runs formatting, Clippy, runtime tests and the Verus proof for Riot Switcher.

.DESCRIPTION
-Full adds debug and release Cargo builds. Pass -ReleaseTag vX.Y.Z to check a planned release.
#>
[CmdletBinding()]
param([switch]$Full, [string]$ReleaseTag)

$ErrorActionPreference = 'Stop'

function Invoke-Cargo {
    param([string]$Label, [string[]]$Arguments)
    Write-Host "`n== $Label ==" -ForegroundColor Cyan
    & cargo @Arguments
    if ($LASTEXITCODE -ne 0) { throw "$Label failed with exit code $LASTEXITCODE." }
}

Push-Location (Split-Path -Parent $PSScriptRoot)
try {
    if ($ReleaseTag) {
        if (-not $Full) { throw '-ReleaseTag requires -Full.' }
        $manifest = Get-Content -Raw -LiteralPath 'crates/desktop/Cargo.toml'
        if ($manifest -notmatch '(?m)^version = "([^"]+)"\s*$') {
            throw 'Cannot read the version from crates/desktop/Cargo.toml.'
        }
        $expected = "v$($Matches[1])"
        if ($ReleaseTag -cne $expected) { throw "Expected release tag $expected, got $ReleaseTag." }
    }

    $toolchain = Get-Content -Raw -LiteralPath 'rust-toolchain.toml'
    if ($toolchain -notmatch '(?m)^channel = "([^"]+)"\s*$') {
        throw 'Cannot read the Rust toolchain pin from rust-toolchain.toml.'
    }
    $pinned = $Matches[1]
    $active = rustup show active-toolchain
    if ($LASTEXITCODE -ne 0 -or ($active -split '\s+')[0] -cne $pinned) {
        throw "Select $pinned before running the checks (active: $active)."
    }

    $metadata = cargo metadata --locked --no-deps --format-version 1
    if ($LASTEXITCODE -ne 0) { throw 'Could not read Cargo workspace metadata.' }
    $workspace = $metadata | ConvertFrom-Json
    $target = Join-Path $workspace.workspace_root 'target'
    if ($workspace.target_directory -ne $target -or $workspace.build_directory -ne $target) {
        throw "Use Cargo's default build and target directories ($target) for the checks."
    }

    Invoke-Cargo 'rustfmt --check' @('fmt', '--all', '--', '--check')
    Invoke-Cargo 'Clippy (warnings are errors)' @('clippy', '--locked', '--workspace', '--all-targets', '--', '-D', 'warnings')
    Invoke-Cargo 'Runtime regression tests' @('test', '--locked', '--workspace')

    Write-Host "`n== Verus proof ==" -ForegroundColor Cyan
    & (Join-Path $PSScriptRoot 'verify.ps1')

    if ($Full) {
        Invoke-Cargo 'Debug build' @('build', '--locked')
        Invoke-Cargo 'Release build' @('build', '--locked', '--release')
    }

    Write-Host "`nAll checks passed." -ForegroundColor Green
} finally {
    Pop-Location
}
