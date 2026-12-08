use crate::storage::contained_path;
use crate::{
    file_change::{FileChange, apply_changes, exists_as},
    store::{Profile, Store, read_json, write_json},
};
use riot_verified_core::settings::{LeagueRole, league_role};
use riot_verified_core::video::decimal_token;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    env,
    fmt::Write as _,
    fs, io,
    path::{Path, PathBuf},
};

const SHARED_LEAGUE_FILES: [(&str, bool); 3] = [
    ("game.cfg", false),
    ("PersistedSettings.json", false),
    ("input.ini", false),
];
// Per-account preference files: captured and restored whole, never shared.
// Item sets (`ItemSets.json`, `Champions`) and rune pages
// (`PerksPreferences.yaml`) are deliberately left untouched.
// LCULocalPreferences/LeagueClientSettings are scalar-merged instead (below)
// because they carry account ids / an RSO id token for the skins viewer.
const PERSONAL_LEAGUE_FILES: [(&str, bool); 4] = [
    ("LCUAccountPreferences.yaml", false),
    ("TFTPreferences.yaml", false),
    ("TFTUPreferences.yaml", false),
    ("TFTTeamPlansPreferences.yaml", false),
];
const SHARED_DIR: &str = "shared_game_settings";
const LEGACY_SHARED_DIR: &str = "shared_game_settings";

fn shared_dir(pbe: bool) -> String {
    format!("{SHARED_DIR}-{}", if pbe { "pbe" } else { "live" })
}

/// Scalar kinds allowed through the YAML merge; anything else is refused.
#[derive(Clone, Copy)]
enum YamlKind {
    Locale,
    Word,
    Bool,
    BoolOrNull,
    Number,
}

impl YamlKind {
    fn accepts(self, value: &str) -> bool {
        match self {
            Self::Locale => {
                let code = value
                    .strip_prefix('"')
                    .and_then(|value| value.strip_suffix('"'))
                    .map(str::as_bytes);
                code.is_some_and(|code| {
                    code.len() == 5
                        && code[2] == b'_'
                        && code[..2].iter().all(u8::is_ascii_lowercase)
                        && code[3..].iter().all(u8::is_ascii_uppercase)
                })
            }
            Self::Word => value
                .strip_prefix('"')
                .and_then(|value| value.strip_suffix('"'))
                .is_some_and(|word| {
                    !word.is_empty()
                        && word.len() <= 24
                        && word.bytes().all(|b| {
                            b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-'
                        })
                }),
            Self::Bool => value == "true" || value == "false",
            Self::BoolOrNull => value == "true" || value == "false" || value == "null",
            Self::Number => {
                decimal_token(value.as_bytes(), true)
                    && value
                        .parse::<f64>()
                        .is_ok_and(|number| (-1_000_000.0..=1_000_000.0).contains(&number))
            }
        }
    }
}

type ScalarKeys = &'static [(&'static [&'static str], YamlKind)];

// RiotClientSettings.yaml: user preferences only. Player affinity (login
// region), cohorts, telemetry, dice rolls and install ids stay per-account.
const RIOT_SCALARS: ScalarKeys = &[
    (&["install", "globals", "locale"], YamlKind::Locale),
    (&["install", "localization", "locale"], YamlKind::Locale),
    (
        &["install", "auto-update", "league_of_legends.live"],
        YamlKind::Bool,
    ),
    (
        &["install", "auto-update", "league_of_legends.pbe"],
        YamlKind::Bool,
    ),
    (
        &["install", "auto-update", "teamfighttactics.live"],
        YamlKind::Bool,
    ),
    (&["install", "auto-update", "valorant.live"], YamlKind::Bool),
    (
        &["install", "background_running_notification_displayed"],
        YamlKind::Bool,
    ),
    (&["install", "mfa_notification_dismissed"], YamlKind::Bool),
    (&["install", "stay-signed-in-modal-shown"], YamlKind::Bool),
    (
        &["install", "keystone.launch_splash_screen.multigame"],
        YamlKind::Word,
    ),
    (
        &[
            "install",
            "lifecycle.enable_launch_on_computer_start_set_by_player",
        ],
        YamlKind::Bool,
    ),
    (
        &[
            "install",
            "lifecycle.enable_run_in_background_set_by_player",
        ],
        YamlKind::BoolOrNull,
    ),
    (&["install", "launcher_server.enabled"], YamlKind::Bool),
    (
        &[
            "install",
            "startup-config.launch_on_computer_set_by_default",
        ],
        YamlKind::Bool,
    ),
    (
        &[
            "install",
            "create-tft-shortcut-tooltip-dismissed.league_of_legends",
        ],
        YamlKind::Bool,
    ),
    (
        &[
            "install",
            "create-tft-shortcut-tooltip-dismissed.teamfighttactics",
        ],
        YamlKind::Bool,
    ),
    (
        &["install", "last-selected-patchlines.teamfighttactics"],
        YamlKind::Word,
    ),
];

// LCULocalPreferences.yaml is machine-local client preference (audio, voice,
// replay tips, potato mode). The lol-skins-viewer section holds an RSO id
// token and is deliberately absent here.
const LCU_LOCAL_SCALARS: ScalarKeys = &[
    (&["lol-audio", "data", "ambientSfxEnabled"], YamlKind::Bool),
    (
        &["lol-audio", "data", "clientAmbienceMusicEnabled"],
        YamlKind::Bool,
    ),
    (&["lol-audio", "data", "loginMusicEnabled"], YamlKind::Bool),
    (&["lol-audio", "data", "masterVolume"], YamlKind::Number),
    (&["lol-audio", "data", "musicEnabled"], YamlKind::Bool),
    (&["lol-audio", "data", "sfxEnabled"], YamlKind::Bool),
    (&["lol-audio", "data", "sfxVolume"], YamlKind::Number),
    (&["lol-audio", "data", "voiceEnabled"], YamlKind::Bool),
    (&["lol-audio", "data", "voiceVolume"], YamlKind::Number),
    (
        &["lol-parties", "data", "permanentHideAutofillModal"],
        YamlKind::Bool,
    ),
    (
        &["lol-premade-voice", "data", "inputVolume"],
        YamlKind::Number,
    ),
    (
        &["lol-premade-voice", "data", "noiseSuppressionEnabled"],
        YamlKind::Bool,
    ),
    (&["lol-premade-voice", "data", "vadAuto"], YamlKind::Bool),
    (
        &["lol-premade-voice", "data", "vadSensitivity"],
        YamlKind::Number,
    ),
    (
        &["lol-replays", "data", "dontShowEogUsageTip"],
        YamlKind::Bool,
    ),
    (
        &["lol-user-experience", "data", "abilityPreviewsDisabled"],
        YamlKind::Bool,
    ),
    (
        &["lol-user-experience", "data", "closeLeagueClientDuringGame"],
        YamlKind::Bool,
    ),
    (
        &[
            "lol-user-experience",
            "data",
            "hasBeenPromptedForPotatoMode",
        ],
        YamlKind::Bool,
    ),
    (
        &["lol-user-experience", "data", "motionEffectsDisabled"],
        YamlKind::Bool,
    ),
    (
        &["lol-user-experience", "data", "potatoModeEnabled"],
        YamlKind::Bool,
    ),
    (&["video", "data", "ZoomScale"], YamlKind::Number),
];

// LeagueClientSettings.yaml carries per-account section markers and an
// rso-auth install identifier; only locale and crash reporting merge.
const LEAGUE_CLIENT_SCALARS: ScalarKeys = &[
    (&["install", "globals", "locale"], YamlKind::Locale),
    (&["install", "crash_reporting", "enabled"], YamlKind::Bool),
];

const SCALAR_LEAGUE_FILES: [(&str, ScalarKeys); 2] = [
    ("LCULocalPreferences.yaml", LCU_LOCAL_SCALARS),
    ("LeagueClientSettings.yaml", LEAGUE_CLIENT_SCALARS),
];
pub const LEAGUE_SOURCE: &str = "SharedSettingsSourceDirectory";
pub const RIOT_SOURCE: &str = "RiotSettingsSourceDirectory";

pub fn sync_enabled(store: &Store, key: &str) -> bool {
    let app = store.app();
    let master = app.sync_settings_enabled.unwrap_or_else(|| {
        [
            app.sync_game_settings,
            app.sync_riot_client_settings,
            app.sync_tft_settings,
            app.sync_valorant_settings,
        ]
        .into_iter()
        .any(|enabled| enabled)
    });
    master && app.sync_flag(key)
}

pub fn league_directory(riot_install: &Path, pbe: bool) -> Option<PathBuf> {
    let channel = if pbe { "pbe" } else { "live" };
    let product = format!("league_of_legends.{channel}");
    let expected = |path: &Path| path.is_absolute() && path.is_dir();
    if let Some(program_data) = env::var_os("PROGRAMDATA").map(PathBuf::from) {
        let riot = program_data.join("Riot Games");
        let installs = riot.join("RiotClientInstalls.json");
        if let Ok(Some(data)) = read_json::<Value>(&installs)
            && let Some(clients) = data["associated_client"].as_object()
            && let Some(path) = clients.keys().map(Path::new).find(|path| {
                path.file_name()
                    .and_then(|name| name.to_str())
                    .is_some_and(|name| {
                        let name = name.to_ascii_lowercase();
                        name.contains("league of legends") && name.contains("pbe") == pbe
                    })
                    && expected(path)
            })
        {
            return Some(path.to_owned());
        }
        let metadata = riot
            .join("Metadata")
            .join(&product)
            .join(format!("{product}.product_settings.yaml"));
        if let Ok(data) = fs::read_to_string(metadata)
            && let Some(path) = data
                .lines()
                .filter_map(|line| line.trim_start().strip_prefix("product_install_full_path:"))
                .map(|value| Path::new(value.trim().trim_matches(['"', '\''])))
                .find(|path| expected(path))
        {
            return Some(path.to_owned());
        }
    }
    // No registry probing/blind scan (stale/planted installs); trust Riot's own
    // records plus sibling fallback under the trusted install.
    let folders: &[&str] = if pbe {
        &["League of Legends (PBE)", "League of Legends PBE"]
    } else {
        &["League of Legends"]
    };
    riot_install
        .parent()
        .into_iter()
        .flat_map(|parent| folders.iter().map(move |folder| parent.join(folder)))
        .find(|path| expected(path))
}

pub fn source_profile<'a>(store: &'a Store, key: &str) -> Option<&'a Profile> {
    if let Some(directory) = store.app().source_directory(key) {
        return store
            .profiles()
            .iter()
            .find(|profile| profile.directory_name == directory);
    }
    if key == LEAGUE_SOURCE {
        let name = store.app().legacy_source_profile.as_deref()?;
        return store
            .profiles()
            .iter()
            .find(|profile| profile.profile_name == name);
    }
    None
}

fn league_rules<'a>(store: &'a Store, profile: &Profile) -> (LeagueRole, Option<&'a Profile>) {
    let source = source_profile(store, LEAGUE_SOURCE);
    let role = league_role(
        sync_enabled(store, "SyncGameSettings"),
        source.is_some(),
        source.is_some_and(|source| source.directory_name == profile.directory_name),
    );
    (role, source)
}

fn valid_league_config(path: &Path) -> io::Result<bool> {
    let persisted = contained_path(path, "PersistedSettings.json", false)?;
    let has_json = exists_as(&persisted, false)?;
    if has_json && !read_json::<Value>(&persisted)?.is_some_and(|value| value["files"].is_array()) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "League’s PersistedSettings.json is invalid.",
        ));
    }
    Ok(has_json
        || contained_path(path, "game.cfg", false)?.is_file()
        || contained_path(path, "input.ini", false)?.is_file())
}

#[expect(
    clippy::permissions_set_readonly_false,
    reason = "clearing the readonly attribute is the point on Windows"
)]
fn unlock_existing(dir: &Path) -> io::Result<()> {
    for (name, directory) in SHARED_LEAGUE_FILES
        .into_iter()
        .chain(PERSONAL_LEAGUE_FILES)
        .chain(SCALAR_LEAGUE_FILES.iter().map(|(name, _)| (*name, false)))
    {
        let path = contained_path(dir, name, false)?;
        if exists_as(&path, directory)? {
            let mut permissions = fs::metadata(&path)?.permissions();
            if permissions.readonly() {
                permissions.set_readonly(false);
                fs::set_permissions(&path, permissions)?;
            }
        }
    }
    Ok(())
}

fn stage_league(
    source: &Path,
    destination: &Path,
    files: &[(&str, bool)],
) -> io::Result<Vec<FileChange>> {
    let mut changes = Vec::new();
    for &(name, directory) in files {
        let source = contained_path(source, name, false)?;
        let destination = contained_path(destination, name, false)?;
        if exists_as(&source, directory)?
            && let Some(change) = FileChange::stage(&source, destination, true, directory)?
        {
            changes.push(change);
        }
    }
    Ok(changes)
}

fn stage_scalar_files(source: &Path, destination: &Path) -> io::Result<Vec<FileChange>> {
    let mut changes = Vec::new();
    for &(name, _) in &SCALAR_LEAGUE_FILES {
        let source = contained_path(source, name, false)?;
        let destination = contained_path(destination, name, false)?;
        if exists_as(&source, false)?
            && let Some(change) = FileChange::stage(&source, destination, true, false)?
        {
            changes.push(change);
        }
    }
    Ok(changes)
}

/// Patchline masters live side by side; the pre-split directory still counts
/// when its metadata patchline matches (`verify_master` enforces that).
fn verified_master(store: &Store, source: &Profile, pbe: bool) -> io::Result<Option<PathBuf>> {
    for name in [shared_dir(pbe), LEGACY_SHARED_DIR.to_owned()] {
        let dir = contained_path(store.root(), &name, false)?;
        if verify_master(&dir, source, pbe)? {
            return Ok(Some(dir));
        }
    }
    Ok(None)
}

fn hex_sha256(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut hex = String::with_capacity(64);
    for byte in digest {
        let _ = write!(hex, "{byte:02x}");
    }
    hex
}

fn verify_master(master: &Path, source: &Profile, pbe: bool) -> io::Result<bool> {
    if !valid_league_config(master)? {
        return Ok(false);
    }
    let Some(metadata) = read_json::<Value>(&contained_path(master, "metadata.json", false)?)?
    else {
        return Ok(false);
    };
    // Patchline isolation: LIVE master never deploys to PBE (or vice versa);
    // pre-field masters fail verification and fall back to the source profile.
    if metadata["schema_version"].as_f64() != Some(2.0)
        || metadata["source_directory"].as_str() != Some(source.directory_name.as_str())
        || metadata["patchline"].as_str() != Some(if pbe { "pbe" } else { "live" })
    {
        return Ok(false);
    }
    let Some(hashes) = metadata["file_hashes"].as_object() else {
        return Ok(false);
    };
    for (name, _) in SHARED_LEAGUE_FILES {
        let path = contained_path(master, name, false)?;
        if path.is_file() {
            let actual = hex_sha256(&fs::read(path)?);
            if hashes.get(name).and_then(Value::as_str) != Some(&actual) {
                return Ok(false);
            }
        } else if hashes.contains_key(name) {
            return Ok(false);
        }
    }
    Ok(!hashes.is_empty())
}

pub fn capture_league(store: &Store, league: &Path, profile: &Profile) -> io::Result<()> {
    let config = contained_path(league, "Config", false)?;
    let (role, _) = league_rules(store, profile);
    if matches!(role, LeagueRole::Unconfigured) || !valid_league_config(&config)? {
        return Ok(());
    }
    let profile_dir = store.profile_directory(&profile.directory_name)?;
    // Every role keeps a complete own snapshot (shared + personal + scalar
    // files), so turning sync off never resurrects settings frozen earlier.
    let mut changes = stage_league(&config, &profile_dir, &SHARED_LEAGUE_FILES)?;
    changes.extend(stage_league(&config, &profile_dir, &PERSONAL_LEAGUE_FILES)?);
    changes.extend(stage_scalar_files(&config, &profile_dir)?);
    if matches!(role, LeagueRole::Source) {
        let pbe = crate::store::Patchline::resolve(profile, store.app().use_pbe).is_pbe();
        let master = contained_path(store.root(), &shared_dir(pbe), false)?;
        let staging = tempfile::tempdir_in(store.root())?;
        apply_changes(&mut stage_league(
            &config,
            staging.path(),
            &SHARED_LEAGUE_FILES,
        )?)?;
        let mut hashes = serde_json::Map::new();
        for (name, directory) in SHARED_LEAGUE_FILES {
            let path = contained_path(staging.path(), name, false)?;
            if !exists_as(&path, directory)? || directory {
                continue;
            }
            hashes.insert(name.into(), json!(hex_sha256(&fs::read(path)?)));
        }
        write_json(
            &staging.path().join("metadata.json"),
            &json!({
                "schema_version": 2,
                "patchline": if crate::store::Patchline::resolve(profile, store.app().use_pbe).is_pbe() { "pbe" } else { "live" },
                "source_directory": profile.directory_name,
                "file_hashes": hashes,
            }),
        )?;
        if let Some(change) = FileChange::stage(staging.path(), master, true, true)? {
            changes.push(change);
        }
    }
    apply_changes(&mut changes)
}

pub fn deploy_league(store: &Store, league: &Path, profile: &Profile) -> io::Result<()> {
    let config = contained_path(league, "Config", false)?;
    let (role, source) = league_rules(store, profile);
    if matches!(role, LeagueRole::Unconfigured) {
        return Ok(());
    }
    let own_dir = store.profile_directory(&profile.directory_name)?;
    let pbe = crate::store::Patchline::resolve(profile, store.app().use_pbe).is_pbe();
    unlock_existing(&config)?;
    let mut scalar_writes: Vec<(PathBuf, String)> = Vec::new();
    let mut changes = Vec::new();
    if matches!(role, LeagueRole::Personal) {
        if valid_league_config(&own_dir)? {
            changes.extend(stage_league(&own_dir, &config, &SHARED_LEAGUE_FILES)?);
            changes.extend(stage_scalar_files(&own_dir, &config)?);
        }
    } else {
        let Some(source) = source else {
            return Ok(());
        };
        let source_dir = store.profile_directory(&source.directory_name)?;
        let from = verified_master(store, source, pbe)?.unwrap_or_else(|| source_dir.clone());
        if valid_league_config(&from)? {
            changes.extend(stage_league(&from, &config, &SHARED_LEAGUE_FILES)?);
        }
        // Scalar files: base is the own snapshot when present, else the live
        // file; allowlisted source scalars win over the base.
        for (name, keys) in SCALAR_LEAGUE_FILES {
            let live = contained_path(&config, name, false)?;
            let live_text = crate::game_settings::read_settings(&live)?;
            let own_text =
                crate::game_settings::read_settings(&contained_path(&own_dir, name, false)?)?;
            let base = own_text.or_else(|| live_text.clone());
            let Some(base) = base else { continue };
            let source_text =
                crate::game_settings::read_settings(&contained_path(&source_dir, name, false)?)?;
            let merged = source_text
                .as_deref()
                .and_then(|source| merge_yaml_scalars(&base, source, keys))
                .unwrap_or(base);
            if live_text.as_deref() != Some(merged.as_str()) {
                scalar_writes.push((live, merged));
            }
        }
    }
    // Own per-account files restore for every role, so a follower never
    // inherits the previous profile's team plans or other listed prefs.
    changes.extend(stage_league(&own_dir, &config, &PERSONAL_LEAGUE_FILES)?);
    apply_changes(&mut changes)?;
    for (path, updated) in scalar_writes {
        crate::game_settings::write_settings(&path, &updated, || Ok(true))?;
    }
    Ok(())
}

/// Locates one scalar by its indentation path (e.g. install/globals/locale).
/// A duplicated path poisons the key: ambiguous files are never merged.
fn yaml_value<'a>(yaml: &'a str, path: &[&str]) -> Option<(usize, &'a str)> {
    let mut stack: Vec<(usize, &str)> = Vec::new();
    let mut result = None;
    let mut offset = 0;
    for raw in yaml.split_inclusive('\n') {
        let start = offset;
        offset += raw.len();
        let line = raw.trim_end();
        let body = if start == 0 {
            line.trim_start_matches('\u{feff}')
        } else {
            line
        };
        if body.trim().is_empty() || body.trim_start().starts_with('#') {
            continue;
        }
        let indent = body.len() - body.trim_start().len();
        let body = body.trim_start();
        let Some((key, tail)) = body.split_once(':') else {
            continue;
        };
        let key = key.trim_end();
        while stack.last().is_some_and(|(seen, _)| *seen >= indent) {
            stack.pop();
        }
        if tail.trim().is_empty() {
            stack.push((indent, key));
            continue;
        }
        let is_match = stack.len() + 1 == path.len()
            && stack
                .iter()
                .zip(path.iter())
                .all(|((_, segment), wanted)| *segment == *wanted)
            && key == path[path.len() - 1];
        if is_match {
            if result.is_some() {
                return None;
            }
            let colon = raw.find(':')?;
            let after = &raw[colon + 1..];
            let spaces = after.len() - after.trim_start_matches(' ').len();
            let token = after[spaces..].trim_end_matches(['\r', '\n']);
            result = Some((start + colon + 1 + spaces, token));
        }
    }
    result
}

fn merge_yaml_scalars(original: &str, source: &str, keys: ScalarKeys) -> Option<String> {
    let mut updates = Vec::new();
    for (path, kind) in keys {
        if let Some((start, value)) = yaml_value(original, path)
            && let Some((_, replacement)) = yaml_value(source, path)
            && kind.accepts(value)
            && kind.accepts(replacement)
            && value != replacement
        {
            updates.push((start, value.len(), replacement));
        }
    }
    if updates.is_empty() {
        return None;
    }
    updates.sort_unstable_by_key(|update| update.0);
    let mut merged = original.to_owned();
    for (start, len, value) in updates.into_iter().rev() {
        merged.replace_range(start..start + len, value);
    }
    Some(merged)
}

pub fn deploy_riot(store: &Store, local: &Path, next: &Profile) -> io::Result<()> {
    if !sync_enabled(store, "SyncRiotClientSettings") {
        return Ok(());
    }
    let Some(source) = source_profile(store, RIOT_SOURCE)
        .filter(|source| source.directory_name != next.directory_name)
    else {
        return Ok(());
    };
    let saved = contained_path(
        &store.profile_directory(&source.directory_name)?,
        "RiotClientSettings.yaml",
        false,
    )?;
    let Some(source) = crate::game_settings::read_settings(&saved)? else {
        return Ok(());
    };
    // The League product keeps its own RiotClientSettings copy with a locale;
    // the VALORANT/TFT copies carry no allowlisted keys and merge to nothing.
    for relative in [
        "Riot Games/Riot Client/Config/RiotClientSettings.yaml",
        "Riot Games/League of Legends/Config/RiotClientSettings.yaml",
        "Riot Games/League of Legends PBE/Config/RiotClientSettings.yaml",
    ] {
        let live = contained_path(local, relative, true)?;
        let Some(original) = crate::game_settings::read_settings(&live)? else {
            continue;
        };
        if let Some(updated) = merge_yaml_scalars(&original, &source, RIOT_SCALARS) {
            crate::game_settings::write_settings(&live, &updated, || Ok(true))?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn riot_language_sync_does_not_copy_other_yaml() {
        let original = "install:\r\n    globals:\r\n        locale: \"en_US\"\r\n        region: NA\r\n    localization:\r\n        locale: \"en_US\"\r\n    auth:\r\n        locale: \"en_US\"\r\n    auto-update:\r\n        valorant.live: false\r\n    player-affinity:\r\n        product:\r\n            valorant:\r\n                live: \"na\"\r\n";
        let source = "install:\n    globals:\n        locale: \"vi_VN\"\n        region: VN\n    localization:\n        locale: \"vi_VN\"\n    auto-update:\n        valorant.live: true\n    player-affinity:\n        product:\n            valorant:\n                live: \"eu\"\n";
        let merged = merge_yaml_scalars(original, source, RIOT_SCALARS).expect("merge");
        assert_eq!(merged.matches("vi_VN").count(), 2);
        assert!(merged.contains("valorant.live: true"));
        assert!(merged.contains("region: NA"));
        assert!(merged.contains("live: \"na\""));
        assert_eq!(merged.matches("en_US").count(), 1, "auth locale untouched");
        // A structurally corrupted source refuses the whole merge.
        assert!(
            merge_yaml_scalars(
                original,
                &source.replace("vi_VN", "x\nother: injected"),
                RIOT_SCALARS,
            )
            .is_none()
        );
    }

    #[test]
    fn league_local_scalars_never_copy_the_skins_session_token() {
        let original = "lol-audio:\n    data:\n        masterVolume: 50\nlol-skins-viewer:\n    data:\n        lastSessionId: \"ORIGINALTOKEN\"\n";
        let source = "lol-audio:\n    data:\n        masterVolume: 80\nlol-skins-viewer:\n    data:\n        lastSessionId: \"SOURCETOKEN\"\n";
        let merged = merge_yaml_scalars(original, source, LCU_LOCAL_SCALARS).expect("merge");
        assert!(merged.contains("masterVolume: 80"));
        assert!(merged.contains("ORIGINALTOKEN"));
        assert!(!merged.contains("SOURCETOKEN"));
    }

    #[test]
    fn changing_league_source_cannot_deploy_the_old_shared_snapshot() -> io::Result<()> {
        let root = tempfile::tempdir()?;
        let mut store = Store::open(root.path().join("store"))?;
        for name in ["Old", "New"] {
            let mut profile = Profile::empty();
            profile.profile_name = name.into();
            store.save_profile(None, profile)?;
        }
        let old = store.profiles()[0].clone();
        let new = store.profiles()[1].clone();
        let league = root.path().join("league");
        let config = league.join("Config");
        fs::create_dir_all(&config)?;
        fs::write(config.join("game.cfg"), "old source")?;
        fs::write(config.join("ItemSets.json"), "personal item sets")?;
        store.set_config("SyncGameSettings", json!(true))?;
        store.set_config(LEAGUE_SOURCE, json!(old.directory_name))?;
        capture_league(&store, &league, &old)?;
        fs::write(config.join("game.cfg"), "follower settings")?;
        fs::write(config.join("ItemSets.json"), "follower item sets")?;
        deploy_league(&store, &league, &new)?;
        assert_eq!(fs::read_to_string(config.join("game.cfg"))?, "old source");
        assert_eq!(
            fs::read_to_string(config.join("ItemSets.json"))?,
            "follower item sets"
        );
        fs::write(
            store
                .profile_directory(&new.directory_name)?
                .join("game.cfg"),
            "new source",
        )?;
        store.set_config(LEAGUE_SOURCE, json!(new.directory_name))?;
        deploy_league(&store, &league, &old)?;
        assert_eq!(fs::read_to_string(config.join("game.cfg"))?, "new source");
        Ok(())
    }

    #[test]
    fn follower_restores_own_personal_files_and_merges_source_local_scalars() -> io::Result<()> {
        let root = tempfile::tempdir()?;
        let mut store = Store::open(root.path().join("store"))?;
        for name in ["Source", "Follower"] {
            let mut profile = Profile::empty();
            profile.profile_name = name.into();
            store.save_profile(None, profile)?;
        }
        let source = store.profiles()[0].clone();
        let follower = store.profiles()[1].clone();
        let league = root.path().join("league");
        let config = league.join("Config");
        fs::create_dir_all(&config)?;
        let local = |volume: u32, token: &str| {
            format!(
                "lol-audio:\n    data:\n        masterVolume: {volume}\nlol-skins-viewer:\n    data:\n        lastSessionId: \"{token}\"\n"
            )
        };
        fs::write(config.join("game.cfg"), "source game")?;
        fs::write(
            config.join("LCULocalPreferences.yaml"),
            local(80, "SOURCE-TOKEN"),
        )?;
        fs::write(
            config.join("LCUAccountPreferences.yaml"),
            "source account prefs",
        )?;
        fs::write(config.join("ItemSets.json"), "source item sets")?;
        fs::write(config.join("PerksPreferences.yaml"), "source rune pages")?;
        store.set_config("SyncGameSettings", json!(true))?;
        store.set_config(LEAGUE_SOURCE, json!(source.directory_name))?;
        capture_league(&store, &league, &source)?;
        // The follower's own last session left its own files behind.
        fs::write(
            config.join("LCULocalPreferences.yaml"),
            local(10, "FOLLOWER-TOKEN"),
        )?;
        fs::write(
            config.join("LCUAccountPreferences.yaml"),
            "follower account prefs",
        )?;
        fs::write(config.join("ItemSets.json"), "follower item sets")?;
        fs::write(config.join("PerksPreferences.yaml"), "follower rune pages")?;
        capture_league(&store, &league, &follower)?;
        // A later profile's leftovers sit in Config at deploy time.
        fs::write(config.join("LCUAccountPreferences.yaml"), "stale leftovers")?;
        fs::write(config.join("ItemSets.json"), "stale item sets")?;
        fs::write(config.join("PerksPreferences.yaml"), "stale rune pages")?;
        deploy_league(&store, &league, &follower)?;
        assert_eq!(
            fs::read_to_string(config.join("LCUAccountPreferences.yaml"))?,
            "follower account prefs"
        );
        assert_eq!(
            fs::read_to_string(config.join("ItemSets.json"))?,
            "stale item sets"
        );
        assert_eq!(
            fs::read_to_string(config.join("PerksPreferences.yaml"))?,
            "stale rune pages"
        );
        let merged = fs::read_to_string(config.join("LCULocalPreferences.yaml"))?;
        assert!(merged.contains("masterVolume: 80"), "{merged}");
        assert!(merged.contains("FOLLOWER-TOKEN"), "{merged}");
        assert!(!merged.contains("SOURCE-TOKEN"), "{merged}");
        Ok(())
    }
}
