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
    # The toolchain file's channel cannot carry a host tuple; rustup expands
    # the bare channel with the host for the installed toolchain name.
    $expected = @($pinned, "$pinned-x86_64-pc-windows-msvc")
    $active = rustup show active-toolchain
    if ($LASTEXITCODE -ne 0 -or ($active -split '\s+')[0] -cnotin $expected) {
        throw "Select $pinned (installed as $($expected[-1])) before running the checks (active: $active)."
    }

    $metadata = cargo metadata --locked --no-deps --format-version 1
    if ($LASTEXITCODE -ne 0) { throw 'Could not read Cargo workspace metadata.' }
    $workspace = $metadata | ConvertFrom-Json
    $target = Join-Path $workspace.workspace_root 'target'
    if ($workspace.target_directory -ne $target -or $workspace.build_directory -ne $target) {
        throw "Use Cargo's default build and target directories ($target) for the checks."
    }

    # Rune monoculture guard: Cargo only warns when a [patch] stops applying,
    # and every other gate would stay green while the forked crates silently
    # revert to crates.io. Fail loudly instead.
    $lock = Get-Content -Raw -LiteralPath 'Cargo.lock'
    $revs = [regex]::Matches($lock, 'git\+https://github\.com/anomalyco/rune\?rev=([0-9a-f]+)') |
        ForEach-Object { $_.Groups[1].Value } | Sort-Object -Unique
    if ($revs.Count -ne 1) {
        throw "Rune git pins must share exactly one revision (found: $($revs -join ', '))."
    }
    $fullMetadata = cargo metadata --locked --format-version 1 | ConvertFrom-Json
    if ($LASTEXITCODE -ne 0) { throw 'Could not read full Cargo metadata.' }
    # accesskit_atspi_common is intentionally unpatched (Unix-only; the fork
    # lags upstream's version requirement and this workspace is Windows-only).
    $patchedNames = @('winit', 'sctk-adwaita', 'parley_engine', 'wgpu-hal', 'naga', 'accesskit_windows', 'accesskit_macos')
    foreach ($name in $patchedNames) {
        $selected = @($fullMetadata.packages | Where-Object { $_.name -eq $name })
        foreach ($package in $selected) {
            if ($package.source -notlike 'git+https://github.com/anomalyco/rune*') {
                throw "Patch for $name is not applied (source: $($package.source))."
            }
        }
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
