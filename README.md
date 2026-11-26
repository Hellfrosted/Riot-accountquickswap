# Riot Switcher

**IMPORTANT SECURITY NOTICE**

Always download Riot Switcher from the official source only. Do not trust unknown links or unofficial websites. Downloading from untrusted sources may compromise your computer's security.

---

<p align="center">
  <img src=".github/assets/example-vANA.webp" alt="Riot Switcher">
</p>

## What is Riot Switcher

A custom launcher for League of Legends that makes managing multiple accounts simple. It stores the login session of each account and switches between them in one click.

Only League of Legends is supported for now. Valorant support is planned for future updates.

## How It Works

Each account lives in its own profile with its own session files. When you launch a profile, Riot Switcher swaps the Riot Client session to that account and opens the client already signed in.

## How to Use

Create a profile and log in once on the Riot Client with "Stay signed in" checked. From then on, just press play on the profile you want.

<p align="center">
  <img src=".github/assets/example2-vANA.webp" alt="Create a profile">
</p>

**IMPORTANT:** always check "Stay signed in" on the Riot login screen. Without it, automatic login will not work.

![Stay signed in](.github/assets/stay_signed_in.gif)

## Resizable window

Riot Switcher uses a standard resizable Windows window. Drag any edge or corner
to choose a practical size; the app remembers the last window size when it
reopens. Settings → Window size also keeps 16:9, 21:9 and 32:9 presets as quick
shortcuts, including **3440 × 1440**, 2560 × 1080, 3840 × 1600 and 5120 × 2160.
The interface scales from a 1280 × 720 reference size. On large windows it adds
columns instead of continuing to enlarge the cards.

## PBE (Public Beta Environment)

Choose **LIVE** or **PBE** when adding or editing an account. Profiles without an
explicit choice follow **Settings → Default channel**. Each account card shows
its launch channel. PBE has its own install folder, config and LCU lockfile;
login sessions remain per profile.

## Settings sync

Turn on **Sync settings**, then choose what to share across accounts:

- **Riot Client:** client preferences such as language, volume and UI.
- **League of Legends:** hotkeys, video and audio from the selected source profile.
- **TFT:** video settings from the standalone Windows client.
- **VALORANT:** video settings from the Windows machine-level config only. Account-specific settings, crosshairs and keybinds are not copied.

TFT and VALORANT sync skips unavailable files and running games. Login sessions
and tokens are never shared.

## Close to tray and updates

- Closing the native window exits the app by default. Enable **Close to tray**
  in Settings if you want the window's X button to hide the launcher instead;
  use the tray icon's **Exit** entry to quit.
- **Check for updates** is notification only. It never downloads or installs
  anything; it just shows a link to the latest release. It is safe to leave on.

## Building

Install [Git LFS](https://git-lfs.com/) before cloning this repository. Images,
fonts, audio, and vendored addon DLLs are stored in LFS. For an existing clone,
run these commands before opening Godot:

```powershell
git lfs install
git lfs pull
```

Build the Windows x64 Rust extension **before opening the project in Godot**:

```powershell
rustup toolchain install 1.99.1-x86_64-pc-windows-msvc --profile minimal --component clippy
./verified/verify.ps1 -Release
```

This checks the Verus proofs and builds both debug and release DLLs. See
[`verified/README.md`](verified/README.md) for requirements and the exact proof
boundary. The verified core covers directory-slot selection and a restricted
filename-component check, not the whole application. Profile allocation has no
GDScript fallback when the native extension is missing.

Then open the project in the Godot editor. The Catui Builder addon adds a panel at the bottom of the editor: pick the engine modules you want and press Build. The result is a lightweight Godot template used to export Riot Switcher. The template must retain GDExtension support. Release exports also require the release DLL built above.

## Development checks

From the repository root, in PowerShell 7+:

```powershell
./scripts/check.ps1          # formatting, clippy, headless tests
./scripts/check.ps1 -Full    # also runs the Verus proof and debug/release builds
```

The tests in `tests/run_tests.gd` are dependency-free and run through Godot's headless script mode. They cover the pure path helpers that the Verus proof does not reach. `scripts/install-hooks.ps1` is opt-in: it points `core.hooksPath` at the tracked `.githooks` directory so the fast checks run before each commit. See `AGENTS.md` for agent-facing rules, invariants and the profile lifecycle.

## AI Usage

Generative AI is strictly prohibited. AI assisted tools are allowed for development tasks such as research, debugging, documentation and code assistance. Contributions must always be understood, reviewed and maintained by the person submitting them. Be efficient, but not dumb. Vibe coded contributions are not accepted.

## License and Disclaimer

This is a personal project created for educational and organizational purposes only.

Riot Switcher is not affiliated, associated, authorized, endorsed by, or in any way officially connected with Riot Games, Inc., or any of its subsidiaries or affiliates.

All product and company names are trademarks or registered trademarks of their respective holders. The use of these names and brands does not imply endorsement.

Use of Riot Switcher is at your own risk. The developer is not responsible for any consequences, including penalties or bans, resulting from its use.

Made with Godot Engine.
