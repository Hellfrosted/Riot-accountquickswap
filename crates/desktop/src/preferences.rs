use crate::{
    file_change::{FileChange, apply_changes, exists_as},
    store::{Profile, Store, read_json, write_json},
};
use riot_storage::contained_path;
use riot_verified_core::settings::{LeagueRole, league_role};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    env, fs, io,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

const SHARED_LEAGUE_FILES: [(&str, bool); 3] = [
    ("game.cfg", false),
    ("PersistedSettings.json", false),
    ("input.ini", false),
];
const PERSONAL_LEAGUE_FILES: [(&str, bool); 2] = [("ItemSets.json", false), ("Champions", true)];
const SHARED_DIR: &str = "shared_game_settings";
pub const LEAGUE_SOURCE: &str = "SharedSettingsSourceDirectory";
pub const RIOT_SOURCE: &str = "RiotSettingsSourceDirectory";

pub fn sync_enabled(store: &Store, key: &str) -> bool {
    let enabled = |key| store.config(key).as_bool().unwrap_or(false);
    let master = store
        .config("SyncSettingsEnabled")
        .as_bool()
        .unwrap_or_else(|| {
            [
                "SyncGameSettings",
                "SyncRiotClientSettings",
                "SyncTftSettings",
                "SyncValorantSettings",
            ]
            .into_iter()
            .any(enabled)
        });
    master && enabled(key)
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
    // No registry probing and no blind drive scan: both can silently select a
    // stale or planted install. The associated-client entry and the product
    // metadata above are Riot's own records; the sibling-folder fallback only
    // extends the already-trusted Riot install location.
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
    if let Some(directory) = store.config(key).as_str() {
        return store
            .profiles()
            .iter()
            .find(|profile| profile.directory_name == directory);
    }
    if key == LEAGUE_SOURCE {
        let name = store.config("SharedSettingsSourceProfile").as_str()?;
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

// This adapter is built on Windows, where this operation clears the file attribute.
#[allow(clippy::permissions_set_readonly_false)]
fn unlock_existing(dir: &Path) -> io::Result<()> {
    for (name, directory) in SHARED_LEAGUE_FILES.into_iter().chain(PERSONAL_LEAGUE_FILES) {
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

fn verify_master(master: &Path, source: &Profile, pbe: bool) -> io::Result<bool> {
    if !valid_league_config(master)? {
        return Ok(false);
    }
    let Some(metadata) = read_json::<Value>(&contained_path(master, "metadata.json", false)?)?
    else {
        return Ok(false);
    };
    // The master is shared, but patchlines are not: LIVE settings must never
    // deploy into a PBE install (or vice versa). Masters captured before this
    // field existed fail verification and fall back to the source profile.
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
            let actual = format!("{:x}", Sha256::digest(fs::read(path)?));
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
    if matches!(role, LeagueRole::Follower) {
        // Keep this profile's own snapshot current without touching the
        // shared master, so disabling sync later cannot resurrect settings
        // frozen at whatever they were when sync was turned on.
        let mut changes = stage_league(&config, &profile_dir, &SHARED_LEAGUE_FILES)?;
        return apply_changes(&mut changes);
    }
    let mut changes = stage_league(&config, &profile_dir, &SHARED_LEAGUE_FILES)?;
    if matches!(role, LeagueRole::Personal) {
        changes.extend(stage_league(&config, &profile_dir, &PERSONAL_LEAGUE_FILES)?);
    }
    if matches!(role, LeagueRole::Source) {
        let master = contained_path(store.root(), SHARED_DIR, false)?;
        let metadata = read_json::<Value>(&contained_path(&master, "metadata.json", false)?)?
            .unwrap_or_default();
        let staging = tempfile::tempdir_in(store.root())?;
        apply_changes(&mut stage_league(
            &config,
            staging.path(),
            &SHARED_LEAGUE_FILES,
        )?)?;
        let mut hashes = serde_json::Map::new();
        let mut sizes = serde_json::Map::new();
        let mut files = Vec::new();
        for (name, directory) in SHARED_LEAGUE_FILES {
            let path = contained_path(staging.path(), name, false)?;
            if !exists_as(&path, directory)? {
                continue;
            }
            files.push(name);
            if !directory {
                let bytes = fs::read(path)?;
                hashes.insert(name.into(), json!(format!("{:x}", Sha256::digest(&bytes))));
                sizes.insert(name.into(), json!(bytes.len()));
            }
        }
        write_json(
            &staging.path().join("metadata.json"),
            &json!({
                "schema_version": 2,
                "patchline": if crate::store::Patchline::resolve(profile, store.config("UsePbe").as_bool().unwrap_or(false)).is_pbe() { "pbe" } else { "live" },
                "source_directory": profile.directory_name,
                "source_display_name": profile.profile_name,
                "captured_at_unix": SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs_f64(),
                "generation": metadata["generation"].as_u64().unwrap_or(0).saturating_add(1),
                "files_present": files, "file_hashes": hashes, "file_sizes": sizes,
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
    let from = match (&role, source) {
        (LeagueRole::Personal, _) => store.profile_directory(&profile.directory_name)?,
        (LeagueRole::Source | LeagueRole::Follower, Some(source)) => {
            let master = contained_path(store.root(), SHARED_DIR, false)?;
            let pbe = crate::store::Patchline::resolve(
                profile,
                store.config("UsePbe").as_bool().unwrap_or(false),
            )
            .is_pbe();
            if verify_master(&master, source, pbe)? {
                master
            } else {
                store.profile_directory(&source.directory_name)?
            }
        }
        _ => return Ok(()),
    };
    if valid_league_config(&from)? {
        unlock_existing(&config)?;
        let mut changes = stage_league(&from, &config, &SHARED_LEAGUE_FILES)?;
        if matches!(role, LeagueRole::Personal) {
            changes.extend(stage_league(&from, &config, &PERSONAL_LEAGUE_FILES)?);
        }
        apply_changes(&mut changes)?;
    }
    Ok(())
}

// RiotClientSettings.yaml also contains account and telemetry state. Only merge
// the two locale scalars in Riot's emitted block format, never the whole file.
fn riot_locale<'a>(yaml: &'a str, group: &str) -> Option<(usize, &'a str)> {
    let mut install = false;
    let mut inside = false;
    let mut result = None;
    let mut offset = 0;
    for line in yaml.split_inclusive('\n') {
        let start = offset;
        offset += line.len();
        let line = line.trim_end();
        if line.is_empty() || line.trim_start().starts_with('#') {
            continue;
        }
        let indent = line.len() - line.trim_start().len();
        if indent == 0 {
            install = line.trim_start_matches('\u{feff}') == "install:";
            inside = false;
        } else if indent <= 4 {
            inside = install && indent == 4 && line[4..].strip_suffix(':') == Some(group);
        } else if inside
            && indent == 8
            && let Some(tail) = line.strip_prefix("        locale:")
        {
            let value = tail.trim_start_matches(' ');
            let code = value.strip_prefix('"')?.strip_suffix('"')?.as_bytes();
            if result.is_some()
                || code.len() != 5
                || code[2] != b'_'
                || !code[..2].iter().all(u8::is_ascii_lowercase)
                || !code[3..].iter().all(u8::is_ascii_uppercase)
            {
                return None;
            }
            result = Some((start + line.len() - value.len(), value));
        }
    }
    result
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
    let live = contained_path(
        local,
        "Riot Games/Riot Client/Config/RiotClientSettings.yaml",
        true,
    )?;
    let (Some(source), Some(original)) = (
        crate::game_settings::read_settings(&saved)?,
        crate::game_settings::read_settings(&live)?,
    ) else {
        return Ok(());
    };
    if let Some(updated) = merge_riot_locale(&original, &source) {
        crate::game_settings::write_settings(&live, &updated, || Ok(true))?;
    }
    Ok(())
}

fn merge_riot_locale(original: &str, source: &str) -> Option<String> {
    let mut updates = Vec::new();
    for group in ["globals", "localization"] {
        if let Some((start, value)) = riot_locale(original, group)
            && let Some((_, replacement)) = riot_locale(source, group)
            && value != replacement
        {
            updates.push((start, value.len(), replacement));
        }
    }
    if updates.is_empty() {
        return None;
    }
    updates.sort_unstable_by_key(|update| update.0);
    let mut updated = original.to_owned();
    for (start, len, value) in updates.into_iter().rev() {
        updated.replace_range(start..start + len, value);
    }
    Some(updated)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn riot_language_sync_does_not_copy_other_yaml() {
        let original = "install:\r\n    globals:\r\n        locale: \"en_US\"\r\n        region: NA\r\n    localization:\r\n        locale: \"en_US\"\r\n    auth:\r\n        locale: \"en_US\"\r\n";
        let source = "install:\n    globals:\n        locale: \"vi_VN\"\n        region: VN\n    localization:\n        locale: \"vi_VN\"\n";
        assert_eq!(
            merge_riot_locale(original, source),
            Some(original.replacen("en_US", "vi_VN", 2))
        );
        assert!(
            merge_riot_locale(original, &source.replace("vi_VN", "x\nother: injected")).is_none()
        );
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
}
