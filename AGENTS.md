# Agent guide

This file is for coding agents working in this repository. It supplements
[`README.md`](README.md); when they disagree, README and
[`verified/README.md`](verified/README.md) win.

The human owns every change. The README's **AI Usage** rule is binding: AI is an
assistive tool for research, debugging, documentation and code assistance. A
person must understand, review and maintain the result. Do not commit, push, or
open a PR unless asked. Do not "vibe code": explain what you changed and how you
checked it.

## Ground rules

- Stay on Windows x64 with the pinned toolchain. Do not change pins casually.
- Keep `verified/Cargo.lock` committed and always pass `--locked` to Cargo.
- Do not override `CARGO_BUILD_TARGET` or `CARGO_TARGET_DIR`, or add local Cargo
  config that changes the target/output directory.
- Build the native extension before opening or importing the project in Godot.
  Profile allocation has **no GDScript fallback**.
- Only `verified/verify.ps1` runs the Verus proof. `cargo build` does not.
  Never claim a proof from a successful build.
- Never bypass checks: no `git commit --no-verify`, `git commit -n`,
  `LEFTHOOK=0`, or disabling a hook. If a check is wrong, say so and get the
  change reviewed; do not route around it.
- Do not edit `export_presets.cfg` absolute paths or rewrite binary/LFS assets
  as part of an unrelated change. Git LFS is required (see README).

## Commands

Run from the repository root in PowerShell 7+:

| Command | What it does |
| --- | --- |
| `./scripts/check.ps1` | Fast fence: rustfmt check, Clippy (`-D warnings`), headless GDScript tests |
| `./scripts/check.ps1 -Full` | Fast fence plus the Verus proof and debug/release builds (the CI checks) |
| `./scripts/check.ps1 -Import` | Also runs the Godot headless import smoke check |
| `./verified/verify.ps1 -Release` | Proof and builds only; see [`verified/README.md`](verified/README.md) |
| `godot --headless --path . --script res://tests/run_tests.gd` | Tests alone |
| `./scripts/install-hooks.ps1` / `-Uninstall` | Enable/disable the tracked pre-commit hook |

The hook is opt-in: `scripts/install-hooks.ps1` sets `core.hooksPath` to the
tracked `.githooks` directory. It is a local convenience, not a claim that CI
runs Godot; CI deliberately does not download an unpinned engine.

## Invariants — do not break these

- **Session data is per profile.** `Sessions/`, `RiotGamesPrivateSettings.yaml`,
  `RiotClientSettings.yaml`, `client.config.yaml` and `client.settings.yaml`
  are switched by `ProfileManager.save_profile_session` /
  `restore_profile_session` (`src/managers/profile_manager.gd`). Login tokens
  are never shared; only preferences are, via
  `src/utils/riot_client_settings_sync.gd`.
- **Directory allocation goes through the native allocator.** New profile
  directories are resolved by `VerifiedProfileAllocator.resolve_directory`
  through `_resolve_unique_directory_name` (`src/managers/profile_manager.gd`).
  Do not add a GDScript fallback or a second allocation path. Add uses an
  exclusive `create_dir`; rename and legacy normalization do **not** reserve
  their target, so callers must serialize profile mutations.
- **Paths stay contained.** Use the `AppPaths` helpers in `src/utils/paths.gd`.
  They are covered by `tests/run_tests.gd`; the Verus proof does not cover them.
- **Patchline choice is layered.** A profile's `use_pbe` wins; otherwise the
  global `UsePbe` setting applies (`src/ui/profile_grid_controller.gd`). PBE has
  its own install folder, config and LCU lockfile.
- **Version strings must match the release tag** (`src/utils/constants.gd`).

## Profile lifecycle (the state machine that is currently implicit)

The flow is spread across a few callbacks; treat it as one machine and keep the
transitions in this order:

1. **Idle** — no running profile.
2. **Starting** — `_begin_start` validates the client executable, records
   `LastRunningProfile`, stops proxies and spawns the swap worker.
3. **Swapping** — `_session_swap_worker` kills Riot processes, saves the current
   session, restores the next one and applies shared settings.
4. **Running** — `_on_swap_finished` builds launch args (including patchline),
   starts the client, marks the profile opened and starts the LCU watchdog.
5. **Stopping / Saving** — `_begin_stop` and `_session_save_worker` /
   `_on_save_finished` persist the session and return to Idle.

Crash path: `LastRunningProfile` survives the exit. On boot,
`_adopt_running_profile_from_config` re-adopts it when the client or
`LeagueClient` is still alive. Close-to-tray saves the running session but keeps
the app alive (`src/main.gd`). When adding a transition, update this list and
add a test or an explicit guard instead of another scattered flag.

## Proof boundary

The Verus proof covers exactly two pure functions: `choose_slot` (first vacancy
or vector length) and `safe_component` (1–128 ASCII bytes from
`A-Z a-z 0-9 _ -`). It says nothing about Windows reserved device names, path
containment, filesystem safety, candidate construction, snapshots, suffixes,
sanitization, Godot bindings, GDScript, JSON persistence or profile operations.
Read the exact boundary in [`verified/README.md`](verified/README.md) before
changing the allocator or describing what is proven.

## Map

- `src/main.gd`, `src/boot.gd` — app entry and shutdown/tray behaviour.
- `src/managers/` — config, profile allocation and session switching.
- `src/utils/` — paths, LCU access, settings sync, backups, process helpers.
- `src/ui/` — controllers for grids, dialogs and settings.
- `src/presence/` — chat/proxy presence integration.
- `verified/` — pinned Verus/Rust core, native GDExtension, proof script.
- `tests/` — dependency-free headless tests for unproven pure helpers.
- `.githooks/`, `scripts/` — opt-in fence and check commands.
- `rules/` — reserved for ast-grep rules; currently empty and cannot lint
  GDScript via the Zed extension. Do not assume it enforces anything.
