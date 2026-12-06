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
./scripts/verify.ps1      # proof only
./scripts/check.ps1       # formatting, Clippy, runtime tests and proof
./scripts/check.ps1 -Full # also build the debug and release executables
```

`verify.ps1` runs Verus with `--no-cheating`. It checks the Windows archive
against SHA256 `221f471d5925c4b55362cbd20a1bb15333338962902c2283b3f2b4d4c8930456`
before extracting it in `target/verus/`. Pass `-VerusPath` to use a trusted local Verus
installation whose reported version matches the pin. The optional Windows
workflow runs `./scripts/check.ps1`, the same gate as the local hook.

## Proof coverage

| Executable policy | Contract |
| --- | --- |
| `choose_slot` | Returns the first vacant index or the snapshot length. Every earlier index is occupied. |
| `safe_component` | Recognizes 1–128 bytes drawn from ASCII letters, digits, `_` and `-`. |
| `paths::is_relative_path` | Recognizes relative paths with nonempty components, excludes forbidden filename bytes and excludes components ending in a dot or a space. The single-component mode excludes separators. |
| `lifecycle::begin` and `after_success` | Pure transition table: transitions advance in order; within the switch loop, a previous session can be saved only after shutdown, restore follows owner clearance, and launch follows restoration and recording the new owner. (The exit-time `save_running` capture is a separate, deliberately limited path outside this machine; it never runs during a switch.) |
| `settings::league_role` | Distinguishes personal, source, follower and unconfigured settings. Only the selected profile receives the source role when sharing is enabled. |
| `video::decimal_token` and `replace_value` | Accepted numbers include at least one ASCII digit and at most one permitted dot (soundness only: some valid numbers may be rejected). Splicing preserves the exact bytes before and after the selected range. |
| `backup::ciphertext_range` and `allowed_kdf_iterations` | Recognize a 49-byte header followed by one or more complete AES blocks and a 32-byte tag; bound the accepted PBKDF2 work factors. |

The proof input for allocation is an occupancy snapshot. The Windows adapter
constructs candidates, checks reparse points and reserved names, then reserves a
new directory with exclusive creation. The app holds a single-instance lock for
the data directory and serializes file publication through its worker. Those
checks depend on Windows path resolution and filesystem behavior.

The Rust adapters implement process discovery and launch, JSON and INI parsing,
allowed settings keys, archive extraction, cryptography, rendering and audio.
Verus establishes the contracts in the table. The local gate also runs Windows
regressions for path containment, profile allocation and persistence, file
rollback, and session switching with fake process calls. Headless Rune checks
exercise the UI separately. Real process and login behavior still needs a
manual test with Riot or League.

## Workspace

- `crates/verified-core/` contains executable Verus policies and their contracts.
- `crates/storage/` joins validated Windows paths and allocates profile directories.
- `crates/processes/` enumerates Windows processes for shutdown checks and client discovery.
- `crates/desktop/` contains the Rune UI and the Windows and Riot adapters.

Rune's debug `--snap`, `--tree` and `--script` flags use isolated sample
profiles. See [safe UI reproduction](../../README.md#safe-ui-reproduction) for
interactive preview. Use the release build for manual Windows window, tray and
audio checks.
