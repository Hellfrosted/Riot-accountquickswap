# Riot-accountquickswap
A fork and reimplementation of [RiotSwitcher](https://github.com/arthiee4/RiotSwitcher)
Switch between your League of Legends alts and back without ever signing in again. 
One-time setup, Play forever!

![Accounts screen with LIVE and PBE profiles](.github/assets/accounts.png)

Sample profiles are shown. A first run has none until you add them.

Windows only. Currently only tested with Riot accounts.

Only download the app from
[GitHub Releases](https://github.com/Hellfrosted/Riot-accountquickswap/releases/latest).
Do not download copies from other sites. Unofficial copies can contain
malware, and the app's update check links back to the releases above.

## How switching works

Riot Client stays signed in using files it stores on your computer. This app
keeps a separate copy of those files for each profile and swap them in and out as needed.

Pressing Play closes the current Riot Client, puts the selected profile's files in place,
and starts Riot Client. Pressing Play on another profile saves the
current profile's sign-in, then swaps. Switching is refused while a
match is running, so a swaps never close your game.

## Get started

1. Choose **Add account**. Give profile a name. It does not have to be your Riot ID. Choose LIVE or PBE(mostly cosmetic), pick a card
   background if you like, and choose **Save account**.
2. Press Play on the new profile. Riot Client opens signed out. Sign in to the
   account you want and REMEMBER to tick **Stay signed in**.
3. Come back to the app and press **Stop** on that profile. The app closes Riot
   Client and saves your signed-in state into the profile.
4. From now on, press Play on a profile to open Riot Client already signed in
   to that account.

![Add account editor with card backgrounds](.github/assets/add-account.png)

![Stay signed in](.github/assets/stay_signed_in.gif)

The tick in step 2 is mandatory. Without it, Riot Client discards your sign-in when
it closes. There is then nothing for this app to save in step 3, and the next
Play opens Riot Client signed out again.

## Features

- **LIVE or PBE, per profile.** Each profile remembers the channel you chose
  for it. PBE accounts use a separate League install, so choose LIVE and PBE correctly for settings to go where it should.
- **Card backgrounds.** Choose artwork for a profile card from the hand preselected
  League of Legends, VALORANT, Teamfight Tactics and 2XKO galleries, or just upload
  your own PNG, JPEG, WebP or SVG image up to 16 MiB.
- **Themes, language and window size.** Nine hand crafted themes and six
  languages supported under Settings → Appearance. Fully featured window resizes support.
- **Shared settings.** Turn on Sync settings under Settings → Shared settings
  and pick a source profile for each game. Later switches then apply these
  settings from the source: League video, hotkeys, audio, display and client
  preferences; audio mixer, display, social options and keybinds for the
  separate Teamfight Tactics app; VALORANT display, graphics quality, audio,
  sensitivity, volumes and crosshair settings; and Riot Client language and
  preferences. League account preferences are restored per account instead
  of shared, as are VALORANT saved crosshair profiles and keybinds.
- **Encrypted backups.** Export your profiles and backgrounds to a backup file
  protected by a password of at least 12 characters. Keep that password safe:
  a backup is impossible to be opened without it, and there is no recovery mechanism.
  Restoring a backup replaces the profiles and backgrounds currently in the
  app. App settings such as theme and language are not in the backup for now.
- **Update checks.** With Check for updates on under Settings → General (it is
  on by default), the app should™ check GitHub for a newer version and show you a
  link to it.

![Appearance settings with theme cards](.github/assets/appearance.png)

## Good to know

Closing the window quits the app by default. If you want, turn on **Close to tray**
under Settings → General so closing the window instead keeps the app running in
the background for faster startup times. Use **Exit** in the tray menu to 
close the app completely.

Your profiles, saved sign-ins and uploaded backgrounds are stored locally
in `%LOCALAPPDATA%\Riot-accountquickswap`. I don't do telemetry thus the app 
does not upload any data.

## For developers

Windows x64. Install Git, [Git LFS](https://git-lfs.com/), PowerShell 7,
[Rustup](https://rustup.rs/), sccache (required by `.cargo/config.toml` as
the Cargo rustc wrapper and checked by `setup.ps1`), and Visual Studio
Build Tools with the **Desktop development with C++** workload. Then, from
the repository root:

```powershell
./scripts/setup.ps1
cargo build --locked                         # target/debug/riot-accountquickswap.exe
cargo build --locked --profile fast-release  # target/fast-release/riot-accountquickswap.exe
cargo build --locked --release               # target/release/riot-accountquickswap.exe
```

`./scripts/check.ps1` runs formatting, Clippy, the runtime tests and the Verus
proofs(yes, I saw the twitter hype and like hell what if I try that, but by hand instead XD). Remember to pass `--locked` to every Cargo command so builds use the exact
dependency versions pinned in `Cargo.lock`. Run Cargo from the repository
root. Binaries and other build output go under `target/`.

Preview mode opens sample accounts from a temporary folder. Nothing you change
is kept:

```powershell
$env:RIOT_ACCOUNTQUICKSWAP_PREVIEW = '1'
./target/debug/riot-accountquickswap.exe
Remove-Item Env:RIOT_ACCOUNTQUICKSWAP_PREVIEW
```

Use `RIOT_ACCOUNTQUICKSWAP_DATA_DIR` with an absolute path to store profiles
and settings in a different folder. Preset artwork credits are in
[SOURCES.md](crates/desktop/assets/backgrounds/profiles_bg/SOURCES.md).

Contributors: AI tools may help with research, debugging, documentation and
writing code. A person still has to read, understand and maintain whatever
they submit. Do not submit code you cannot explain.

## License and disclaimer

The MIT license in [LICENSE](LICENSE) covers this project's code. It does not
cover the bundled Riot artwork, fonts and sounds. Those remain under Riot's
fan content policies: see
[SOURCES.md](crates/desktop/assets/backgrounds/profiles_bg/SOURCES.md).

Riot-accountquickswap is not affiliated with, endorsed by, or connected to
Riot Games, Inc. or its subsidiaries. League of Legends, VALORANT, Teamfight
Tactics and 2XKO are trademarks of their respective owners.

You use this app at your own risk, including any account penalties or bans.
Made with Rust and Rune.
