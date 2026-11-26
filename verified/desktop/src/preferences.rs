use crate::{
    file_change::{FileChange, apply_changes, exists_as},
    session,
    store::{Profile, Store, read_json, write_json},
    video::sync_enabled,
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

const LEAGUE_FILES: [(&str, bool); 5] = [
    ("game.cfg", false),
    ("PersistedSettings.json", false),
    ("input.ini", false),
    ("ItemSets.json", false),
    ("Champions", true),
];
const SHARED_DIR: &str = "shared_game_settings";
const SHARED_RIOT_DIR: &str = "shared_riot_client_settings";

fn find_league(store: &Store, riot_install: &Path, profile: &Profile) -> Option<PathBuf> {
    let pbe = profile.is_pbe(store.config("UsePbe").as_bool().unwrap_or(false));
    league_directory(riot_install, pbe)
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
    for registry in [
        r"HKCU\Software\Microsoft\Windows\CurrentVersion\Uninstall",
        r"HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall",
        r"HKLM\SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall",
    ] {
        let key = format!(r"{registry}\Riot Game {product}");
        if let Ok(output) = session::system_command("reg.exe")
            .args(["query", &key, "/v", "InstallLocation"])
            .output()
            && output.status.success()
            && let Some(path) = String::from_utf8_lossy(&output.stdout)
                .lines()
                .filter_map(|line| {
                    line.split_once("REG_SZ")
                        .map(|(_, value)| Path::new(value.trim()))
                })
                .find(|path| expected(path))
        {
            return Some(path.to_owned());
        }
    }
    let folders: &[&str] = if pbe {
        &["League of Legends (PBE)", "League of Legends PBE"]
    } else {
        &["League of Legends"]
    };
    riot_install
        .parent()
        .into_iter()
        .flat_map(|parent| folders.iter().map(move |folder| parent.join(folder)))
        .chain(['C', 'D', 'E', 'F', 'G'].into_iter().flat_map(|drive| {
            folders
                .iter()
                .map(move |folder| PathBuf::from(format!("{drive}:/Riot Games/{folder}")))
        }))
        .find(|path| expected(path))
}

pub fn source_profile(store: &Store) -> Option<&Profile> {
    let directory = store
        .config("SharedSettingsSourceDirectory")
        .as_str()
        .filter(|value| !value.is_empty());
    let name = store.config("SharedSettingsSourceProfile").as_str();
    store.profiles().iter().find(|profile| match directory {
        Some(directory) => profile.directory_name == directory,
        None => Some(profile.profile_name.as_str()) == name,
    })
}

fn league_rules<'a>(store: &'a Store, profile: &Profile) -> (LeagueRole, Option<&'a Profile>) {
    let source = source_profile(store);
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
    for (name, directory) in LEAGUE_FILES {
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

fn stage_league(source: &Path, destination: &Path) -> io::Result<Vec<FileChange>> {
    let mut changes = Vec::new();
    for (name, directory) in LEAGUE_FILES {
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

fn verify_master(master: &Path) -> io::Result<bool> {
    if !valid_league_config(master)? {
        return Ok(false);
    }
    let Some(metadata) = read_json::<Value>(&contained_path(master, "metadata.json", false)?)?
    else {
        return Ok(false);
    };
    if metadata["schema_version"].as_f64() != Some(2.0) {
        return Ok(false);
    }
    let Some(hashes) = metadata["file_hashes"].as_object() else {
        return Ok(false);
    };
    for (name, directory) in LEAGUE_FILES {
        if directory {
            continue;
        }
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

pub fn capture_league(store: &Store, riot_install: &Path, profile: &Profile) -> io::Result<()> {
    let Some(league) = find_league(store, riot_install, profile) else {
        return Ok(());
    };
    let config = contained_path(&league, "Config", false)?;
    let (role, _) = league_rules(store, profile);
    if matches!(role, LeagueRole::Follower | LeagueRole::Unconfigured)
        || !valid_league_config(&config)?
    {
        return Ok(());
    }
    let profile_dir = store.profile_directory(&profile.directory_name)?;
    let mut changes = stage_league(&config, &profile_dir)?;
    if matches!(role, LeagueRole::Source) {
        let master = contained_path(store.root(), SHARED_DIR, false)?;
        let metadata = read_json::<Value>(&master.join("metadata.json"))?.unwrap_or_default();
        let staging = tempfile::tempdir_in(store.root())?;
        apply_changes(&mut stage_league(&config, staging.path())?)?;
        let mut hashes = serde_json::Map::new();
        let mut sizes = serde_json::Map::new();
        let mut files = Vec::new();
        for (name, directory) in LEAGUE_FILES {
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

pub fn deploy_league(store: &Store, riot_install: &Path, profile: &Profile) -> io::Result<()> {
    let Some(league) = find_league(store, riot_install, profile) else {
        return Ok(());
    };
    let config = contained_path(&league, "Config", false)?;
    unlock_existing(&config)?;
    let (role, source) = league_rules(store, profile);
    let from = match (role, source) {
        (LeagueRole::Personal, _) => store.profile_directory(&profile.directory_name)?,
        (LeagueRole::Source | LeagueRole::Follower, Some(source)) => {
            let master = contained_path(store.root(), SHARED_DIR, false)?;
            if verify_master(&master)? {
                master
            } else {
                store.profile_directory(&source.directory_name)?
            }
        }
        _ => return Ok(()),
    };
    if valid_league_config(&from)? {
        apply_changes(&mut stage_league(&from, &config)?)?;
    }
    Ok(())
}

pub fn riot_preferences(
    store: &Store,
    local: &Path,
    install: &Path,
    deploy: bool,
) -> io::Result<()> {
    if !sync_enabled(store, "SyncRiotClientSettings") {
        return Ok(());
    }
    let master = contained_path(store.root(), SHARED_RIOT_DIR, false)?;
    let mut changes = Vec::new();
    for (name, root, relative) in [
        (
            "RiotClientSettings.yaml",
            local,
            "Riot Games/Riot Client/Config/RiotClientSettings.yaml",
        ),
        (
            "client.settings.yaml",
            install,
            "Config/client.settings.yaml",
        ),
    ] {
        let live = contained_path(root, relative, true)?;
        let saved = contained_path(&master, name, false)?;
        let (source, dest) = if deploy { (saved, live) } else { (live, saved) };
        if exists_as(&source, false)?
            && let Some(change) = FileChange::stage(&source, dest, true, false)?
        {
            changes.push(change);
        }
    }
    apply_changes(&mut changes)
}
