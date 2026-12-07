# Riot Switcher

**IMPORTANT SECURITY NOTICE**

Always download Riot Switcher from the official source only. Do not trust unknown links or unofficial websites. Downloading from untrusted sources may compromise your computer's security.

---

## What is Riot Switcher

A custom launcher for League of Legends that makes managing multiple accounts simple. It stores the login session of each account and switches between them in one click.

Only League of Legends is supported for now. Valorant support is planned for future updates.

## How It Works

Each account lives in its own profile with its own session files. When you launch a profile, Riot Switcher swaps the Riot Client session to that account and opens the client already signed in.

## How to Use

Create a profile and log in once on the Riot Client with "Stay signed in" checked. From then on, just press play on the profile you want.

**IMPORTANT:** always check "Stay signed in" on the Riot login screen. Without it, automatic login will not work.

![Stay signed in](.github/assets/stay_signed_in.gif)

## Profile backgrounds

The account editor shows how your selected image will crop on a card. Browse
four built-in tabs: League of Legends (classic art and skin splashes), VALORANT
(every agent), Teamfight Tactics (Sets 1–19 and the seven mid-sets), and 2XKO
(character and duo wallpapers). You can still upload a PNG, JPEG, WebP or SVG
up to 16 MiB from any tab. Saving the account copies that image into app data.
Existing backgrounds from the old 2XKO folder picker still work; use **Upload
image** to add another.

Use Left or Right to move between gallery tabs and Enter to open one. Press
Enter on the card preview to jump to the selected artwork, even if it is in
another tab. With a
default or uploaded image, the preview jumps to the first tile in the open tab.
Use the arrow keys to move between tiles, Home or End to jump to the first or
last tile, and Enter to select it.

See the [preset artwork credits](crates/desktop/assets/backgrounds/profiles_bg/SOURCES.md).
For more options, Riot publishes images on its
[Wild Rift wallpapers](https://wildrift.leagueoflegends.com/en-sg/news/community/wild-rift-desktop-and-mobile-wallpapers/)
and [VALORANT media](https://playvalorant.com/en-us/media/) pages.

## Appearance and language

In **Settings → Appearance**, the League, VALORANT, Teamfight Tactics and 2XKO
interface themes have their own colors, button shapes, fonts and sound cues,
with dark and light modes. They all use the same layout: controls stay where
the Teamfight Tactics theme puts them when you switch themes. Select a theme
card to preview it live. **Settings → General → App
audio** turns the cues off. Changing themes does not change an account’s artwork
or launch channel. The VALORANT, TFT and 2XKO cues use clips from
[Kenney's CC0 UI SFX set](https://opengameart.org/content/51-ui-sound-effects-buttons-switches-and-clicks):

| Theme | Select | Confirm |
| --- | --- | --- |
| VALORANT | `switch12.wav` | `switch3.wav` |
| Teamfight Tactics | `rollover2.wav` | `switch33.wav` |
| 2XKO | `click3.wav` | `switch23.wav` |

Choose the interface language in the same settings tab. English, Brazilian
Portuguese, Spanish (Spain), Simplified Chinese, Korean and Vietnamese are
built in. The interface updates immediately, with English as a fallback.
To edit a translation, update the matching [Fluent catalog](crates/desktop/localization)
and keep its message IDs and variables in sync with `en_US.ftl`.

## Resizable window

Riot Switcher uses a standard resizable Windows window. Drag any edge or corner
to choose a practical size; the app remembers the last window size when it
reopens. Settings → Appearance → Window size also keeps 16:9, 21:9 and 32:9 presets as quick
shortcuts, including **3440 × 1440**, 2560 × 1080, 3840 × 1600 and 5120 × 2160.
The interface scales from a 1280 × 720 reference size. On large windows it adds
columns instead of continuing to enlarge the cards.

## PBE (Public Beta Environment)

Choose **LIVE** or **PBE** when adding or editing an account. New accounts start
with **LIVE** selected. Older profiles without a saved channel follow
**Settings → General → Channel for older accounts** until you save them with an
explicit channel. Each account card shows its launch channel. PBE has its own install folder, config and LCU lockfile;
login sessions remain per profile.

## Settings sync

In **Settings → Shared settings**, turn on **Sync settings**, then enable each
game you want to share and pick its source account. The games can use different
sources. Launch a source profile through Riot Switcher, set its preferences, and
close the game normally before switching accounts. If a source has no saved
settings yet, there's nothing to apply. Old TFT and VALORANT snapshots aren't
reused because they didn't record a source account.

- **League of Legends:** local gameplay, hotkeys, audio and display settings.
  The source profile uses its configured Live or PBE install. Item sets and the
  champion data directory aren't shared.
- **Standalone TFT:** local mixer volumes and display settings. This is separate
  from settings for TFT played through League.
- **VALORANT:** audio quality and display settings already present in the local
  machine config. Crosshairs, keybinds and other account-scoped settings aren't copied.
- **Riot Client:** language, without copying the whole client settings file.

TFT and VALORANT use machine-local settings files; Riot Switcher does not
identify or manage their account-specific config. Sync skips missing settings and
running standalone games. It does not copy videos, recordings, sessions or tokens.

## Close to tray and updates

- Closing the native window exits the app by default. Enable **Close to tray**
  in Settings if you want the window's X button to hide the launcher instead;
  use the tray icon's **Exit** entry to quit. Saved sessions refresh when you
  switch or stop a profile in the app; closing the switcher itself does not
  capture a session from a running Riot Client.
- **Check for updates** is notification only. It never downloads or installs
  anything; it just shows a link to the latest release. It is safe to leave on.

## Building

Use Windows x64. Install Git, [Git LFS](https://git-lfs.com/), PowerShell 7
(`pwsh`), [Rustup](https://rustup.rs/), and Visual Studio Build Tools with the
**Desktop development with C++** workload (MSVC and a Windows SDK). From a
PowerShell 7 prompt at the repository root:

```powershell
./scripts/setup.ps1
cargo build --locked                         # target/debug/riot-switcher.exe
cargo build --locked --profile fast-release  # target/fast-release/riot-switcher.exe
cargo build --locked --release               # target/release/riot-switcher.exe
```

Use `fast-release` for local testing with an optimized binary. It uses
incremental compilation and skips link-time optimization. Run it from the same
checkout to reuse build artifacts. Keep using `--release` for shipping builds.

Cargo builds from the repository root. The desktop app, Windows storage adapter
and verified policies live in `crates/`; source assets live beside the desktop
crate. All build outputs and the Verus download live under `target/`.
The first check downloads the locked dependencies and checksum-pinned Verus;
later checks reuse the cache. If the build reports missing assets,
rerun `./scripts/setup.ps1`. If `link.exe` is missing, install the C++ workload
and reopen PowerShell. Use `./scripts/setup.ps1 -Hooks` to opt into the local
pre-commit check, or `./scripts/install-hooks.ps1` if you already ran setup.

The native application uses [Rune](https://github.com/anomalyco/rune). The fonts,
images and UI sounds are embedded in the executable. The workspace pins Rune
and its upstream patches to a single Git revision.

## App data and backups

Riot Switcher stores profiles, saved Riot sessions, preferences and uploaded
backgrounds in `%LOCALAPPDATA%\Riot Switcher` (an existing `%APPDATA%` install
keeps being used in place). When upgrading from an older build,
expect a fresh account list. This version does not migrate old data or import
old backups. Existing data is left in place. Fully exit the old launcher
before starting this one: both versions manage the same live Riot session.

Use `RIOT_SWITCHER_DATA_DIR` with an absolute path to open a separate data
folder. This does **not** isolate Riot Client or Vanguard. Use preview mode
for UI work.

Account backups are encrypted with a password of at least 12 characters.
Restoring a backup replaces the account list, saved profiles and uploaded
backgrounds. Current app settings stay in place.

## Development checks

`./scripts/check.ps1` runs rustfmt, Clippy (warnings are errors), Windows
runtime regressions and the Verus proof. The runtime tests use temporary files
and a fake Riot client; they don't require a Riot install or login. To focus on
switching behavior, run this from the repository root:

```powershell
cargo test --locked -p riot-switcher session::tests
```

| Working on | Start here |
| --- | --- |
| Views, input and native app lifecycle | [`ui.rs`](crates/desktop/src/ui.rs), [`main.rs`](crates/desktop/src/main.rs) |
| Profiles, Windows path containment and publication rollback | [`store.rs`](crates/desktop/src/store.rs), [`storage.rs`](crates/desktop/src/storage.rs), [`file_change.rs`](crates/desktop/src/file_change.rs) |
| Switching, patchlines and shared preferences | [`session.rs`](crates/desktop/src/session.rs), [`preferences.rs`](crates/desktop/src/preferences.rs) |
| Proof guarantees and what still requires Windows integration testing | [Verified contracts](crates/verified-core/README.md) |

### Safe UI reproduction

After a full build, start the debug app with fresh sample Live and PBE profiles:

```powershell
$env:RIOT_SWITCHER_PREVIEW = '1'
$env:RIOT_SWITCHER_DIAGNOSTICS = '1'  # optional: app failure stages and I/O kinds on stderr
./target/debug/riot-switcher.exe
Remove-Item Env:RIOT_SWITCHER_PREVIEW, Env:RIOT_SWITCHER_DIAGNOSTICS
```

Preview ignores the normal data directory and throws away profile edits on exit.
It disables session switching, Riot log cleanup, Vanguard, updates, and account
backup import/export. Debug command-line tooling also uses preview data by
default. For a screenshot, run
`./target/debug/riot-switcher.exe --snap target/accounts.png`. Diagnostics
from the app omit raw errors, paths, account names and tokens; the UI still
shows detailed errors, so check screenshots for private data outside preview.

### Performance measurements

Save the baseline release executable before building the candidate. Run both on
the same Windows machine, display scale, and power plan without a build or game
running. Use several fresh launches of each executable, alternating their order:

```powershell
./scripts/measure-idle.ps1 -Executable ./target/riot-switcher-baseline.exe -Runs 1
./scripts/measure-idle.ps1 -Executable ./target/release/riot-switcher.exe -Runs 1
```

The output includes the executable hash and byte size, process CPU time, private
bytes, and working set for the visible preview accounts screen. Report the
median of the per-run medians for private bytes and working set separately.
Compare the same idle scenario on each build. Pass `-Tray` to measure a separate
scenario: the app closed to the notification area using an
empty, isolated data directory. Neither scenario exercises a signed-in Riot
client.

`cargo test --locked -p riot-switcher benchmark_switch -- --ignored --nocapture`
compares two shutdown strategies using a disposable process and temporary profiles.
It times the session transaction through a fake launch, not Riot Client readiness.

Measure click-to-ready separately with signed-in test profiles. Use the same
saved sessions, patchlines, client version and starting conditions for both
builds. In a local recording, mark the first Play click in Riot Switcher and
the first frame where Riot Client is usable on the expected account and
patchline. League itself does not need to open. Count wrong accounts, login
prompts, additional clicks, and
attempts that exceed the agreed timeout as failures. Keep those attempts in the
success-rate denominator and report timing only for successful attempts. Use at
least 150 attempts per build and alternate builds to account for client and
network variation. Zero failures in 150 independent attempts puts the exact
one-sided 95% lower confidence bound just above 98%. Report the median (p50),
nearest-rank p95, sample counts, and timeout together. A process launch or a
switcher status message does not count as ready.

### Local release gate

Update the version in [`crates/desktop/Cargo.toml`](crates/desktop/Cargo.toml)
and the workspace lockfile together. Before tagging, run
`./scripts/check.ps1 -Full -ReleaseTag vX.Y.Z` with the intended tag, then smoke
check `target/release/riot-switcher.exe` with `RIOT_SWITCHER_PREVIEW=1`.
The real Riot login and session round trip still needs a separate manual check
with a test account when changing that integration.

CI runs the same gate on pushes and pull requests, plus a weekly full run
(`check.ps1 -Full`, including release builds) on a clean runner. There is no
automated publishing step; release artifacts are still produced manually.

## AI Usage

Generative AI is strictly prohibited. AI assisted tools are allowed for development tasks such as research, debugging, documentation and code assistance. Contributions must always be understood, reviewed and maintained by the person submitting them. Be efficient, but not dumb. Vibe coded contributions are not accepted.

## License and Disclaimer

This is a personal project created for educational and organizational purposes only.

Riot Switcher is not affiliated, associated, authorized, endorsed by, or in any way officially connected with Riot Games, Inc., or any of its subsidiaries or affiliates.

All product and company names are trademarks or registered trademarks of their respective holders. The use of these names and brands does not imply endorsement.

Use of Riot Switcher is at your own risk. The developer is not responsible for any consequences, including penalties or bans, resulting from its use.

Made with Rust and Rune.
