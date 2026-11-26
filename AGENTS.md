# Agent guide

Follow the AI Usage and build requirements in [README.md](README.md). The human
reviews and owns changes. Commit, push or open a PR only when asked. Run
`./scripts/check.ps1` before handing work back and use `-Full` for release or
build changes. Keep Rust and Verus on the Windows x64 pins. Build, check and
Clippy use `--locked`. Build from the workspace root with Cargo defaults so
binaries, intermediates and the Verus cache stay in `target/`.

## Invariants

- **Profile ownership.** Session files are per profile. They include `Sessions`,
  `RiotGamesPrivateSettings.yaml`, `RiotClientSettings.yaml`, `client.config.yaml`
  and `client.settings.yaml`. Share only the preference files named by
  `preferences.rs`. Keep tokens and private settings inside the profile.
- **Allocation.** Allocate new profile directories through `riot_storage` and
  the proved selector. Reserve new directories with exclusive creation. Keep a
  profile's directory stable when its display name changes.
- **Containment.** Use `riot_storage::contained_path` for app data and archive
  paths. Its caller supplies a trusted absolute root. The filesystem checks run
  separately from the lexical Verus predicate.
- **Lifecycle.** `session.rs` drives the Verus state machine. Stop Riot, save a
  trusted previous session, clear the owner, restore the next session, record its
  owner and launch. On failure stop advancing. Treat a recovered owner as
  untrusted for capture until this app launches the account.
- **Patchlines.** A profile's explicit `use_pbe` takes precedence over `UsePbe`.
  PBE has its own League install, preferences and lockfile.
- **Release.** Keep the version in `crates/desktop/Cargo.toml` aligned with the
  release tag. Preserve LFS-managed source assets and the pinned Rune revision.

## Where to work

- `crates/desktop/src/ui.rs` holds Rune views and input handling. `main.rs`
  coordinates background work and owns native app state.
- `crates/desktop/src/store.rs` owns persisted profiles and configuration.
  `file_change.rs` stages replacements and rolls back failed publications.
- `session.rs`, `preferences.rs`, `video.rs`, `lcu.rs`, `presence.rs` and
  `backup.rs` implement the named desktop features.
- [Verified contracts](crates/verified-core/README.md) lists the exact guarantee of each
  executable policy. Read it before changing a proof or describing coverage.
  Run Verus through `scripts/verify.ps1`. Keep the pre-commit checks enabled.
