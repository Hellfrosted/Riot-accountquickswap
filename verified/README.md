# Verification and native build

The workspace builds the Windows x64 Riot Switcher executable. The application
links the same `riot_verified_core` source that Verus checks. `cargo build`
compiles the executable. `verify.ps1` runs the proof checker.

## Toolchain

- Rust `1.99.1-x86_64-pc-windows-msvc` with `rustfmt` and `clippy`
- Verus `0.2026.11.02.8bf68ee` and `vstd` `0.0.0-2026-11-01-0251`
- PowerShell 7, Visual Studio C++ build tools, Windows SDK and Git LFS

Use the native Cargo target and output directory, and pass `--locked` to build,
check and Clippy. Keep `Cargo.lock` versioned. Rune and its upstream patches
share a revision in the workspace manifest and desktop manifest.

```powershell
./verified/verify.ps1 -ProofOnly # proof
./verified/verify.ps1            # proof and debug build
./verified/verify.ps1 -Release   # proof plus debug and release builds
./scripts/check.ps1 -Full       # the same proof and builds, with formatting and Clippy
```

`verify.ps1` runs Verus with `--no-cheating`. It checks the Windows archive
against SHA256 `221f471d5925c4b55362cbd20a1bb15333338962902c2283b3f2b4d4c8930456`
before extracting it in `build/`. Pass `-VerusPath` to use a trusted local Verus
installation whose reported version matches the pin. CI uses the same scripts.

## Proof coverage

| Executable policy | Contract |
| --- | --- |
| `choose_slot` | Returns the first vacant index or the snapshot length. Every earlier index is occupied. |
| `safe_component` | Recognizes 1–128 bytes drawn from ASCII letters, digits, `_` and `-`. |
| `paths::is_relative_path` | Recognizes relative paths with nonempty components, excludes forbidden filename bytes and excludes components ending in a dot or a space. The single-component mode excludes separators. |
| `lifecycle::begin` and `after_success` | Start with process shutdown. Each successful transition advances. A previous session can be saved only after shutdown. Restore follows owner clearance. Launch follows restoration and recording the new owner. |
| `settings::league_role` | Distinguishes personal, source, follower and unconfigured settings. Only the selected profile receives the source role when sharing is enabled. |
| `video::decimal_token` and `replace_value` | Accepted numbers include at least one ASCII digit and at most one permitted dot. Splicing preserves the exact bytes before and after the selected range. |
| `backup::ciphertext_range` and `allowed_kdf_iterations` | Recognize the v1 and v2 ciphertext ranges, AES block alignment, tag space and accepted PBKDF2 work factors. |

The proof input for allocation is an occupancy snapshot. The Windows adapter
constructs candidates, checks reparse points and reserved names, then reserves a
new directory with exclusive creation. The app holds a single-instance lock for
the data directory and serializes file publication through its worker. Those
checks depend on Windows path resolution and filesystem behavior.

The Rust adapters implement process discovery and launch, JSON and INI parsing,
allowed settings keys, archive extraction, cryptography, rendering and audio.
Verus establishes the contracts in the table. Runtime verification of the
adapters uses disposable data, headless Rune scripts, and live integration with
Riot or League where available.

## Workspace

- `core/` contains executable Verus policies and their contracts.
- `storage/` joins validated Windows paths and allocates profile directories.
- `desktop/` contains the Rune UI and the Windows and Riot adapters.

Run the debug executable against a disposable data folder to inspect it using
Rune's `--snap`, `--tree` and `--script` flags. Use the release build for manual
Windows window, tray and audio checks.
