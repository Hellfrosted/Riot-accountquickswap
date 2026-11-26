#requires -Version 7.0
[CmdletBinding()]
param([string]$VerusPath)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

if ([Environment]::OSVersion.Platform -ne [PlatformID]::Win32NT -or
    [System.Runtime.InteropServices.RuntimeInformation]::OSArchitecture -ne 'X64') {
    throw 'Verification supports native Windows x64 only.'
}

$version = '0.2026.11.02.8bf68ee'
# GitHub release asset 700541664, digest field (not a locally generated checksum).
$sha256 = '221f471d5925c4b55362cbd20a1bb15333338962902c2283b3f2b4d4c8930456'
$repoRoot = Split-Path -Parent $PSScriptRoot
$cache = Join-Path $repoRoot 'target/verus'

function Invoke-Checked {
    param([string]$Program, [string[]]$Arguments)
    & $Program @Arguments
    if ($LASTEXITCODE -ne 0) {
        throw "$Program failed with exit code $LASTEXITCODE"
    }
}

if (-not $VerusPath) {
    New-Item -ItemType Directory -Force -Path $cache | Out-Null
    $archive = Join-Path $cache "verus-$version-x86-win.zip"
    if (-not (Test-Path -LiteralPath $archive -PathType Leaf)) {
        $partial = "$archive.tmp"
        try {
            Invoke-WebRequest -Uri "https://github.com/verus-lang/verus/releases/download/release/$version/verus-$version-x86-win.zip" -OutFile $partial
            if ((Get-FileHash -LiteralPath $partial -Algorithm SHA256).Hash -ne $sha256) {
                throw 'Downloaded Verus archive SHA256 does not match the pinned release digest.'
            }
            Move-Item -LiteralPath $partial -Destination $archive -Force
        } finally {
            if (Test-Path -LiteralPath $partial) { Remove-Item -LiteralPath $partial -Force }
        }
    }
    if ((Get-FileHash -LiteralPath $archive -Algorithm SHA256).Hash -ne $sha256) {
        throw "Cached Verus archive SHA256 mismatch. Remove $archive and retry."
    }
    # Extract the checked archive on every run; do not trust cached executables.
    $extracted = Join-Path $cache 'verus-x86-win'
    if (Test-Path -LiteralPath $extracted) {
        $resolved = (Resolve-Path -LiteralPath $extracted).Path
        $expected = Join-Path (Resolve-Path -LiteralPath $cache).Path 'verus-x86-win'
        if ($resolved -ne $expected -or (Get-Item -LiteralPath $resolved).Attributes.HasFlag([IO.FileAttributes]::ReparsePoint)) {
            throw 'The existing Verus extraction folder is outside the expected cache path.'
        }
        Remove-Item -LiteralPath $resolved -Recurse -Force
    }
    Expand-Archive -LiteralPath $archive -DestinationPath $cache -Force
    $VerusPath = Join-Path $extracted 'verus.exe'
}
$VerusPath = (Resolve-Path -LiteralPath $VerusPath).Path
Push-Location $repoRoot
try {
    $versionOutput = & $VerusPath --version 2>&1
    if ($LASTEXITCODE -ne 0 -or
        ($versionOutput -join "`n") -notmatch "(?m)^\s*Version: $([regex]::Escape($version))\s*$") {
        throw "Expected Verus $version; got: $versionOutput"
    }
    $versionOutput | Write-Host
    Invoke-Checked 'rustc' @('--version')
    Invoke-Checked $VerusPath @('crates/verified-core/src/lib.rs', '--crate-type', 'lib', '--no-cheating')
} finally {
    Pop-Location
}
