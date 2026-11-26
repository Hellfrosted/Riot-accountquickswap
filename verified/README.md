# Verified allocation core (Windows x64)

This workspace proves two pure Rust functions. It does **not** prove the whole
application. The native Godot wrapper and GDScript integration remain unverified.

## Requirements and pins

- Native Windows x64, PowerShell 7+, Rustup, and Visual Studio C++ build tools with
  the Windows SDK (MSVC linker).
- Rust `1.99.1-x86_64-pc-windows-msvc`, as pinned in `rust-toolchain.toml`.
- Verus `0.2026.11.02.8bf68ee`.
- `vstd = "=0.0.0-2026-11-01-0251"`, matching that Verus release.
- `godot = "=0.5.5"`, default features disabled, with the minimal `api-4-7`
  bindings. The extension configuration supports **Windows x64 only** and
  requires Godot 4.7 or newer.

Keep `Cargo.lock` committed. Cargo commands use `--locked`; a missing or stale
lockfile is a failure, not permission to resolve different dependencies.

## Verify and build

From the repository root:

```powershell
rustup toolchain install 1.99.1-x86_64-pc-windows-msvc --profile minimal --component clippy
./verified/verify.ps1
# Also build the release DLL (debug is always built first):
./verified/verify.ps1 -Release
```

The script runs Verus directly on `core/src/lib.rs` with `--crate-type lib
--no-cheating`, then builds the Cargo workspace. Verus rejects `assume`, `admit`,
`verifier::external_body`, `assume_specification`, and options that weaken checks.
The extension links the `riot_verified_core` path dependency: this is the same
source file that Verus checks, not a separate model or copied implementation.
Cargo alone compiles the executable code but does not run the proof checker.

Without `-VerusPath`, the script downloads this exact archive into the ignored
repository `build/verus-0.2026.11.02.8bf68ee/` cache:

- [Verus Windows x64 release archive](https://github.com/verus-lang/verus/releases/download/release/0.2026.11.02.8bf68ee/verus-0.2026.11.02.8bf68ee-x86-win.zip)
- SHA256: `221f471d5925c4b55362cbd20a1bb15333338962902c2283b3f2b4d4c8930456`
- Source: the `digest` field of GitHub release asset `700541664` in the
  [release API](https://api.github.com/repos/verus-lang/verus/releases/tags/release/0.2026.11.02.8bf68ee).

The archive hash is checked on every run, before extraction. A cache mismatch
fails closed; remove the archive and retry. Downloads require GitHub access.
The pinned digest protects against changed release bytes, not a compromised
machine or toolchain.

You can instead use an existing, complete Verus distribution:

```powershell
./verified/verify.ps1 -VerusPath 'C:\tools\verus-x86-win\verus.exe' -Release
```

This checks the reported Verus version but does not authenticate the supplied
executable or its adjacent libraries and solver. Use only a trusted distribution.
Keep those files together. The script selects the pinned Rust toolchain for the
child processes and restores the caller's toolchain environment afterwards.
Use the native default Cargo target and output directory; do not override them
with `CARGO_BUILD_TARGET`, `CARGO_TARGET_DIR`, or local Cargo configuration.

## Run, import, and export

**Build the debug extension before opening or importing the project in Godot.**
Its descriptor loads `verified/target/debug/riot_verified_extension.dll` for debug
runs. There is no GDScript allocation fallback when the extension is missing.
For example, after a successful build, with Godot 4.7+ on `PATH`:

```powershell
godot --headless --path . --editor --import
```

**Build with `-Release` before exporting.** Release exports load
`verified/target/release/riot_verified_extension.dll`. Building only the debug
DLL is not enough for an export.

Optional integration smoke checks: use disposable profile data to add colliding
names, names with non-ASCII characters, and names with punctuation. Check that
new directories use the native allocator, existing valid directory names remain
unchanged, and add fails rather than adopting a pre-existing destination. Also
check rename and legacy normalization. These checks exercise integration; they
are not unit tests or mathematical proofs.

The dependency-free headless tests in `tests/run_tests.gd` cover pure GDScript
path helpers outside the proof boundary. Run them from the repository root with
`godot --headless --path . --script res://tests/run_tests.gd`, or use
`./scripts/check.ps1` for the full local fence.

## Exact proof boundary

- `choose_slot(occupied)` returns `slot <= occupied.len()`. Every index before
  `slot` is occupied. If `slot < occupied.len()`, that index is vacant. Thus it
  returns the first vacancy, or exactly the vector length if all entries are
  occupied. The input is only an occupancy snapshot, not the filesystem.
- `safe_component(bytes)` returns true **if and only if** the byte length is
  `1..=128` and every byte is ASCII `A-Z`, `a-z`, `0-9`, `_`, or `-`. This does
  not by itself establish all Windows filename rules (for example, reserved
  device names), path containment, or filesystem safety.

GDScript delegates profile directory allocation to the native wrapper. Existing
valid directories are preserved. For new allocations, the unverified wrapper
uses a `profile_` prefix, a stem of at most 80 input characters mapped to lowercase
ASCII alphanumerics or `_`, and, when needed, numeric suffixes starting at `_2`.
It gathers reserved names and filesystem entries and passes an occupancy vector
to the proved selection function. It checks the selected component with the
proved predicate. Construction of candidates, snapshot completeness, case
handling, suffix bounds, and sanitization are **not** proved.

Add requests use exclusive `create_dir`: if another process takes the destination
first, allocation fails rather than adopting it. Rename and normalization resolve
against a snapshot without an exclusive reservation guarantee. Callers must
serialize profile mutations; this is not a proof of race freedom.

There is no end-to-end proof of Windows I/O, paths, symlinks/reparse points,
permissions, Godot bindings, GDScript, JSON persistence, sanitization, or profile
operations. The proof also relies on Verus, its bundled `vstd` specifications and
solver, Rust, and the compiler/toolchain behaving as intended.

## CI

`.github/workflows/verify.yml` runs on Windows: pinned toolchain installation,
proof with `--no-cheating`, locked debug and release workspace builds, then locked
Clippy with warnings denied. It does not run Godot tests or import, and claims no
runtime integration coverage. Both remain local checks so CI does not introduce
an unpinned engine download.

To run the same lint check locally:

```powershell
cd verified
cargo +1.99.1-x86_64-pc-windows-msvc clippy --locked --workspace --all-targets -- -D warnings
```
