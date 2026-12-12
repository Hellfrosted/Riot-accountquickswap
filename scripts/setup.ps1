#requires -Version 7.0
<#
.SYNOPSIS
Prepares a Windows x64 checkout after installing the prerequisites in README.md.
#>
[CmdletBinding()]
param([switch]$Hooks, [switch]$NoHooks)

$ErrorActionPreference = 'Stop'
if (-not $IsWindows -or [Runtime.InteropServices.RuntimeInformation]::OSArchitecture -ne 'X64') {
    throw 'Riot Account Quickswap development requires Windows x64.'
}
foreach ($program in 'git', 'git-lfs', 'rustup', 'sccache') {
    if (-not (Get-Command $program -CommandType Application -ErrorAction SilentlyContinue)) {
        throw "Install $program and add it to PATH. See README.md#for-developers."
    }
}

Push-Location (Split-Path -Parent $PSScriptRoot)
try {
    git lfs pull
    if ($LASTEXITCODE -ne 0) { throw 'Git LFS could not hydrate the assets.' }
    # No explicit toolchain: rustup reads pin/components from rust-toolchain.toml.
    rustup toolchain install --no-self-update
    if ($LASTEXITCODE -ne 0) { throw 'Could not install the pinned Rust toolchain.' }
    if (-not $NoHooks) { & (Join-Path $PSScriptRoot 'install-hooks.ps1') }
} finally {
    Pop-Location
}
