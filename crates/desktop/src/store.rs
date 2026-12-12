//! Session files stay per-profile under the data root (containment via `storage`).
//! Clone-on-write: next DB replaces live one only after JSON write succeeds (see `commit`).

use crate::session::OWNER_KEY;
use crate::storage::{allocate_profile_directory, contained_path, reject_reparse_point};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Map, Value};
use std::{
    collections::HashSet,
    env, fs,
    fs::{File, OpenOptions},
    io::{self, BufWriter, ErrorKind, Write},
    path::{Path, PathBuf},
};

type Config = Map<String, Value>;
const BACKGROUND_PREFIX: &str = "backgrounds/";
const MAX_JSON: u64 = 16 * 1024 * 1024;

/// Explicit per-profile channel wins over the global `UsePbe` default for older profiles.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Patchline {
    #[default]
    Live,
    Pbe,
}

impl Patchline {
    pub fn resolve(profile: &Profile, default_pbe: bool) -> Self {
        if profile.is_pbe(default_pbe) {
            Self::Pbe
        } else {
            Self::Live
        }
    }

    pub const fn is_pbe(self) -> bool {
        matches!(self, Self::Pbe)
    }

    pub const fn launch_arg(self) -> &'static str {
        match self {
            Self::Live => "--launch-patchline=live",
            Self::Pbe => "--launch-patchline=pbe",
        }
    }
}

const fn default_true() -> bool {
    true
}

const fn default_text_scale() -> f64 {
    1.0
}

const fn default_window_size() -> [f64; 2] {
    [960.0, 540.0]
}

/// Persisted app configuration; unknown keys round-trip through `extra`.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(default)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "serde mirror of persisted config keys; any bool grouping still trips the threshold or fragments the config schema"
)]
pub struct AppConfig {
    #[serde(rename = "RiotClientLocation")]
    pub riot_client_location: Option<String>,
    #[serde(rename = "UsePbe")]
    pub use_pbe: bool,
    #[serde(rename = "LastRunningProfile")]
    pub last_running_profile: String,
    #[serde(rename = "AppearOffline")]
    pub appear_offline: bool,
    #[serde(rename = "CheckForUpdates", default = "default_true")]
    pub check_for_updates: bool,
    #[serde(rename = "CloseToTray")]
    pub close_to_tray: bool,
    #[serde(rename = "AppAudioEnabled", default = "default_true")]
    pub app_audio_enabled: bool,
    #[serde(rename = "SelectedLanguage")]
    pub selected_language: Option<String>,
    #[serde(rename = "UIStyle")]
    pub ui_style: Option<String>,
    #[serde(rename = "ThemeMode")]
    pub theme_mode: Option<String>,
    #[serde(rename = "TextScale", default = "default_text_scale")]
    pub text_scale: f64,
    #[serde(rename = "WindowSize", default = "default_window_size")]
    pub window_size: [f64; 2],
    #[serde(rename = "SyncSettingsEnabled")]
    pub sync_settings_enabled: Option<bool>,
    #[serde(rename = "SyncGameSettings")]
    pub sync_game_settings: bool,
    #[serde(rename = "SyncRiotClientSettings")]
    pub sync_riot_client_settings: bool,
    #[serde(rename = "SyncTftSettings")]
    pub sync_tft_settings: bool,
    #[serde(rename = "SyncValorantSettings")]
    pub sync_valorant_settings: bool,
    #[serde(rename = "SharedSettingsSourceDirectory")]
    pub league_source_directory: Option<String>,
    #[serde(rename = "RiotSettingsSourceDirectory")]
    pub riot_source_directory: Option<String>,
    #[serde(rename = "TftSettingsSourceDirectory")]
    pub tft_source_directory: Option<String>,
    #[serde(rename = "ValorantSettingsSourceDirectory")]
    pub valorant_source_directory: Option<String>,
    #[serde(rename = "SharedSettingsSourceProfile")]
    pub legacy_source_profile: Option<String>,
    #[serde(flatten)]
    pub extra: Config,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            riot_client_location: None,
            use_pbe: false,
            last_running_profile: String::new(),
            appear_offline: false,
            check_for_updates: true,
            close_to_tray: false,
            app_audio_enabled: true,
            selected_language: None,
            ui_style: None,
            theme_mode: None,
            text_scale: 1.0,
            window_size: [960.0, 540.0],
            sync_settings_enabled: None,
            sync_game_settings: false,
            sync_riot_client_settings: false,
            sync_tft_settings: false,
            sync_valorant_settings: false,
            league_source_directory: None,
            riot_source_directory: None,
            tft_source_directory: None,
            valorant_source_directory: None,
            legacy_source_profile: None,
            extra: Config::new(),
        }
    }
}

impl AppConfig {
    fn opt(value: Option<&str>) -> Value {
        value.map_or(Value::Null, |text| Value::String(text.to_owned()))
    }

    pub fn value(&self, key: &str) -> Value {
        match key {
            "RiotClientLocation" => Self::opt(self.riot_client_location.as_deref()),
            "UsePbe" => Value::Bool(self.use_pbe),
            "LastRunningProfile" => Value::String(self.last_running_profile.clone()),
            "AppearOffline" => Value::Bool(self.appear_offline),
            "CheckForUpdates" => Value::Bool(self.check_for_updates),
            "CloseToTray" => Value::Bool(self.close_to_tray),
            "AppAudioEnabled" => Value::Bool(self.app_audio_enabled),
            "SelectedLanguage" => Self::opt(self.selected_language.as_deref()),
            "UIStyle" => Self::opt(self.ui_style.as_deref()),
            "ThemeMode" => Self::opt(self.theme_mode.as_deref()),
            "TextScale" => serde_json::json!(self.text_scale),
            "WindowSize" => serde_json::json!(self.window_size),
            "SyncSettingsEnabled" => self.sync_settings_enabled.map_or(Value::Null, Value::Bool),
            "SyncGameSettings" => Value::Bool(self.sync_game_settings),
            "SyncRiotClientSettings" => Value::Bool(self.sync_riot_client_settings),
            "SyncTftSettings" => Value::Bool(self.sync_tft_settings),
            "SyncValorantSettings" => Value::Bool(self.sync_valorant_settings),
            "SharedSettingsSourceDirectory" => Self::opt(self.league_source_directory.as_deref()),
            "RiotSettingsSourceDirectory" => Self::opt(self.riot_source_directory.as_deref()),
            "TftSettingsSourceDirectory" => Self::opt(self.tft_source_directory.as_deref()),
            "ValorantSettingsSourceDirectory" => {
                Self::opt(self.valorant_source_directory.as_deref())
            }
            "SharedSettingsSourceProfile" => Self::opt(self.legacy_source_profile.as_deref()),
            _ => self.extra.get(key).cloned().unwrap_or(Value::Null),
        }
    }

    pub fn set(&mut self, key: &str, value: Value) {
        let text = |slot: &mut Option<String>, value: &Value| {
            *slot = value.as_str().map(str::to_owned);
        };
        match key {
            "RiotClientLocation" => text(&mut self.riot_client_location, &value),
            "UsePbe" => self.use_pbe = value.as_bool().unwrap_or(false),
            "LastRunningProfile" => {
                self.last_running_profile.clear();
                self.last_running_profile
                    .push_str(value.as_str().unwrap_or_default());
            }
            "AppearOffline" => self.appear_offline = value.as_bool().unwrap_or(false),
            "CheckForUpdates" => self.check_for_updates = value.as_bool().unwrap_or(false),
            "CloseToTray" => self.close_to_tray = value.as_bool().unwrap_or(false),
            "AppAudioEnabled" => self.app_audio_enabled = value.as_bool().unwrap_or(false),
            "SelectedLanguage" => text(&mut self.selected_language, &value),
            "UIStyle" => text(&mut self.ui_style, &value),
            "ThemeMode" => text(&mut self.theme_mode, &value),
            "TextScale" => self.text_scale = value.as_f64().unwrap_or(1.0),
            "WindowSize" => {
                if let (Some(width), Some(height)) = (
                    value.get(0).and_then(Value::as_f64),
                    value.get(1).and_then(Value::as_f64),
                ) {
                    self.window_size = [width, height];
                }
            }
            "SyncSettingsEnabled" => self.sync_settings_enabled = value.as_bool(),
            "SyncGameSettings" => self.sync_game_settings = value.as_bool().unwrap_or(false),
            "SyncRiotClientSettings" => {
                self.sync_riot_client_settings = value.as_bool().unwrap_or(false);
            }
            "SyncTftSettings" => self.sync_tft_settings = value.as_bool().unwrap_or(false),
            "SyncValorantSettings" => {
                self.sync_valorant_settings = value.as_bool().unwrap_or(false);
            }
            "SharedSettingsSourceDirectory" => text(&mut self.league_source_directory, &value),
            "RiotSettingsSourceDirectory" => text(&mut self.riot_source_directory, &value),
            "TftSettingsSourceDirectory" => text(&mut self.tft_source_directory, &value),
            "ValorantSettingsSourceDirectory" => text(&mut self.valorant_source_directory, &value),
            "SharedSettingsSourceProfile" => text(&mut self.legacy_source_profile, &value),
            _ => {
                self.extra.insert(key.to_owned(), value);
            }
        }
    }

    pub fn sync_flag(&self, key: &str) -> bool {
        match key {
            "SyncGameSettings" => self.sync_game_settings,
            "SyncRiotClientSettings" => self.sync_riot_client_settings,
            "SyncTftSettings" => self.sync_tft_settings,
            "SyncValorantSettings" => self.sync_valorant_settings,
            _ => false,
        }
    }

    pub fn source_directory(&self, key: &str) -> Option<&str> {
        let slot = match key {
            "SharedSettingsSourceDirectory" => &self.league_source_directory,
            "RiotSettingsSourceDirectory" => &self.riot_source_directory,
            "TftSettingsSourceDirectory" => &self.tft_source_directory,
            "ValorantSettingsSourceDirectory" => &self.valorant_source_directory,
            _ => return None,
        };
        slot.as_deref()
    }
}

#[derive(Clone, Deserialize, Serialize)]
#[expect(
    clippy::struct_field_names,
    reason = "field names mirror the persisted JSON schema; renaming would churn 100+ access sites for a cosmetic lint"
)]
pub struct Profile {
    pub profile_name: String,
    pub directory_name: String,
    #[serde(default)]
    pub custom_background_image: String,
    #[serde(default)]
    pub description: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub use_pbe: Option<bool>,
    #[serde(flatten)]
    pub extra: Config,
}

impl Profile {
    pub fn empty() -> Self {
        Self {
            profile_name: String::new(),
            directory_name: String::new(),
            custom_background_image: String::new(),
            description: String::new(),
            use_pbe: None,
            extra: Config::new(),
        }
    }

    pub fn is_pbe(&self, default_pbe: bool) -> bool {
        self.use_pbe.unwrap_or(default_pbe)
    }

    pub fn display_name(&self) -> &str {
        if self.extra.get("has_custom_name").and_then(Value::as_bool) == Some(false)
            && let Some(name) = self.extra.get("summoner_name").and_then(Value::as_str)
            && !name.is_empty()
        {
            return name;
        }
        &self.profile_name
    }
}

#[derive(Clone, Default, Deserialize, Serialize)]
struct Profiles {
    profiles: Vec<Profile>,
    #[serde(flatten)]
    extra: Config,
}

type BackupLeftovers = (Vec<PathBuf>, HashSet<PathBuf>, Vec<(&'static str, String)>);

pub struct Store {
    root: PathBuf,
    profiles_root: PathBuf,
    config_file: PathBuf,
    profiles_file: PathBuf,
    config: AppConfig,
    database: Profiles,
    _lock: Vec<File>,
    _session_lock: Vec<File>,
    load_warnings: Vec<String>,
    data_file_quarantined: bool,
}

/// Folder for new installs. Existing installs keep their previous folder (see
/// [`Store::default_root`]), so an upgrade never looks like a fresh install.
const DATA_FOLDER: &str = "Riot-accountquickswap";
const LEGACY_DATA_FOLDER: &str = "Riot Switcher";

/// New environment names win; the `RIOT_SWITCHER_*` names from before the
/// rename keep working as aliases.
pub fn env_value(new: &str, legacy: &str) -> Option<std::ffi::OsString> {
    env::var_os(new).or_else(|| env::var_os(legacy))
}

pub fn env_enabled(new: &str, legacy: &str) -> bool {
    env_value(new, legacy).is_some_and(|value| value == "1")
}

/// First candidate holding real data wins over a merely existing (possibly
/// just-created, empty) folder, so a stray new-name folder created beside a
/// legacy install can never shadow the legacy data on the next launch.
pub fn preferred_existing(candidates: &[PathBuf]) -> Option<PathBuf> {
    candidates
        .iter()
        .find(|path| {
            path.join("data").join("profiles_data.json").is_file()
                || path.join("data").join("configs.json").is_file()
        })
        .cloned()
        .or_else(|| candidates.iter().find(|path| path.exists()).cloned())
}

impl Store {
    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn default_root() -> io::Result<PathBuf> {
        // Tokens are machine-local secrets: prefer LOCALAPPDATA so they never roam.
        // The first candidate that already exists wins, across both the current
        // and legacy folder names, so existing installs stay in place. A fresh
        // install gets the current name under LOCALAPPDATA.
        let local = env::var_os("LOCALAPPDATA");
        let roaming = env::var_os("APPDATA");
        let mut candidates = Vec::new();
        if let Some(value) = &local {
            candidates.push(PathBuf::from(value).join(DATA_FOLDER));
            candidates.push(PathBuf::from(value).join(LEGACY_DATA_FOLDER));
        }
        if let Some(value) = &roaming {
            candidates.push(PathBuf::from(value).join(DATA_FOLDER));
            candidates.push(PathBuf::from(value).join(LEGACY_DATA_FOLDER));
        }
        if let Some(existing) = preferred_existing(&candidates) {
            return Ok(existing);
        }
        candidates
            .into_iter()
            .next()
            .ok_or_else(|| invalid("LOCALAPPDATA is unavailable"))
    }

    pub fn load_warnings(&self) -> &[String] {
        &self.load_warnings
    }

    pub const fn quarantined_data_file(&self) -> bool {
        self.data_file_quarantined
    }

    pub fn open(root: PathBuf) -> io::Result<Self> {
        if !root.is_absolute() {
            return Err(invalid("the data folder must be absolute"));
        }
        reject_reparse_point(&root)?;
        fs::create_dir_all(&root)?;
        // The per-directory lock only excludes same-root instances; the single live
        // Riot session also needs the machine-wide per-user lock.
        let is_default_root = Self::default_root().is_ok_and(|default| default == root);
        let session_lock = if is_default_root {
            acquire_session_locks()?
        } else {
            Vec::new()
        };
        if is_default_root {
            harden_data_acl(&root);
        }
        // The legacy lock name is also held when present, so a pre-rename copy
        // running on the same folder still excludes this one (and vice versa).
        let mut lock = vec![open_lock(contained_path(
            &root,
            "riot-accountquickswap.lock",
            false,
        )?)?];
        let legacy_lock = contained_path(&root, "riotswitcher.lock", false)?;
        if legacy_lock.exists() {
            lock.push(open_lock(legacy_lock)?);
        }

        let data = contained_path(&root, "data", false)?;
        let profiles_root = contained_path(&root, "profiles", false)?;
        let config_file = contained_path(&data, "configs.json", false)?;
        let profiles_file = contained_path(&data, "profiles_data.json", false)?;
        let mut load_warnings = Vec::new();
        let mut data_file_quarantined = false;
        let config: AppConfig =
            read_json_or_quarantine(&config_file, &mut load_warnings, &mut data_file_quarantined)?;
        let database: Profiles = read_json_or_quarantine(
            &profiles_file,
            &mut load_warnings,
            &mut data_file_quarantined,
        )?;
        let mut store = Self {
            root,
            profiles_root,
            config_file,
            profiles_file,
            config,
            database,
            _lock: lock,
            _session_lock: session_lock,
            load_warnings,
            data_file_quarantined: false,
        };
        store.data_file_quarantined = data_file_quarantined;
        store.quarantine_invalid_profiles();
        Ok(store)
    }

    pub fn profiles(&self) -> &[Profile] {
        &self.database.profiles
    }

    pub fn encode_profiles(&self) -> io::Result<Vec<u8>> {
        serde_json::to_vec(&self.database).map_err(io::Error::from)
    }

    pub const fn app(&self) -> &AppConfig {
        &self.config
    }

    pub fn config(&self, key: &str) -> Value {
        self.config.value(key)
    }

    pub fn config_snapshot(&self) -> AppConfig {
        self.config.clone()
    }

    pub fn update_stats(&mut self, directory: &str, stats: Config) -> io::Result<bool> {
        let Some((index, profile)) = self
            .profiles()
            .iter()
            .enumerate()
            .find(|(_, profile)| profile.directory_name == directory)
        else {
            return Ok(false);
        };
        if stats
            .iter()
            .all(|(key, value)| profile.extra.get(key) == Some(value))
        {
            return Ok(false);
        }
        let mut database = self.database.clone();
        database.profiles[index].extra.extend(stats);
        self.commit(database)?;
        Ok(true)
    }

    pub fn set_owner(&mut self, owner: &str) -> io::Result<()> {
        self.set_config(OWNER_KEY, Value::String(owner.to_owned()))
    }

    pub fn set_config(&mut self, key: &str, value: Value) -> io::Result<()> {
        let mut config = self.config.clone();
        config.set(key, value);
        write_json(&self.config_file, &config)?;
        self.config = config;
        Ok(())
    }

    pub fn profile_directory(&self, name: &str) -> io::Result<PathBuf> {
        contained_path(&self.profiles_root, name, false)
    }

    pub fn local_background(&self, location: &str) -> io::Result<Option<PathBuf>> {
        Self::local_background_at(&self.root, location)
    }

    pub fn local_background_at(root: &Path, location: &str) -> io::Result<Option<PathBuf>> {
        let Some(name) = location.strip_prefix(BACKGROUND_PREFIX) else {
            return Ok(None);
        };
        let dir = contained_path(root, "backgrounds", false)?;
        contained_path(&dir, name, false).map(Some)
    }

    pub fn import_background(&self, mut bytes: &[u8], extension: &str) -> io::Result<String> {
        self.save_background(&mut bytes, extension)
    }

    fn save_background(&self, source: &mut impl io::Read, extension: &str) -> io::Result<String> {
        let root = contained_path(&self.root, "backgrounds", false)?;
        fs::create_dir_all(&root)?;
        let mut file = tempfile::Builder::new()
            .prefix("background-")
            .suffix(&format!(".{extension}"))
            .tempfile_in(root)?;
        io::copy(source, &mut file)?;
        file.as_file().sync_all()?;
        let (_, path) = file.keep().map_err(|error| error.error)?;
        let name = path
            .file_name()
            .and_then(|name| name.to_str())
            .ok_or_else(|| invalid("Invalid generated background name."))?;
        Ok(format!("{BACKGROUND_PREFIX}{name}"))
    }

    fn backup_leftovers(&self) -> io::Result<BackupLeftovers> {
        use crate::{
            game_settings::Target,
            preferences::{LEAGUE_SOURCE, RIOT_SOURCE, source_profile},
        };
        let old_directories = self
            .profiles()
            .iter()
            .map(|profile| self.profile_directory(&profile.directory_name))
            .collect::<io::Result<Vec<_>>>()?;
        let old_backgrounds: HashSet<_> = self
            .profiles()
            .iter()
            .filter_map(|profile| {
                self.local_background(&profile.custom_background_image)
                    .ok()
                    .flatten()
            })
            .collect();
        let old_sources = [
            LEAGUE_SOURCE,
            RIOT_SOURCE,
            Target::Tft.source_key(),
            Target::ValorantHost.source_key(),
        ]
        .into_iter()
        .filter_map(|key| {
            source_profile(self, key).map(|profile| (key, profile.profile_name.clone()))
        })
        .collect::<Vec<_>>();
        Ok((old_directories, old_backgrounds, old_sources))
    }

    /// Write failure is reported, but the caller has already committed the backup.
    fn restore_source_settings(
        &mut self,
        old_sources: Vec<(&'static str, String)>,
    ) -> io::Result<()> {
        let mut config = self.config.clone();
        for (key, name) in old_sources {
            let source = self
                .profiles()
                .iter()
                .find(|profile| profile.profile_name == name)
                .map_or_else(String::new, |profile| profile.directory_name.clone());
            config.set(key, Value::String(source));
        }
        write_json(&self.config_file, &config).map_err(|error| {
            io::Error::other(format!(
                "Backup restored. Settings sources could not be updated. {error}"
            ))
        })?;
        self.config = config;
        Ok(())
    }

    pub fn activate_backup(&mut self, candidate: &Self) -> io::Result<usize> {
        let (old_directories, old_backgrounds, old_sources) = self.backup_leftovers()?;
        let mut directories = Vec::new();
        let mut images = std::collections::HashMap::new();
        let mut database = candidate.database.clone();
        let result = (|| {
            for profile in &mut database.profiles {
                let source = candidate.profile_directory(&profile.directory_name)?;
                profile.directory_name = self.allocate(&profile.profile_name)?;
                let destination = self.profile_directory(&profile.directory_name)?;
                directories.push(destination.clone());
                if source.is_dir() {
                    crate::file_change::copy_contents(&source, &destination)?;
                }
                let location = &profile.custom_background_image;
                if let Some(image) = candidate.local_background(location)? {
                    let saved = if let Some(saved) = images.get(location) {
                        saved
                    } else {
                        let saved = if image.is_file() {
                            let extension = image
                                .extension()
                                .and_then(|name| name.to_str())
                                .filter(|name| {
                                    !name.is_empty()
                                        && name.len() < 12
                                        && name.bytes().all(|c| c.is_ascii_alphanumeric())
                                })
                                .unwrap_or("image");
                            self.save_background(&mut File::open(&image)?, extension)?
                        } else {
                            String::new()
                        };
                        images.entry(location.clone()).or_insert(saved)
                    };
                    profile.custom_background_image.clone_from(saved);
                }
            }
            self.commit(database)
        })();
        if let Err(error) = result {
            for path in directories {
                let _ = fs::remove_dir_all(path);
            }
            for location in images.values() {
                if let Ok(Some(path)) = self.local_background(location) {
                    let _ = fs::remove_file(path);
                }
            }
            return Err(error);
        }
        let mut deletion_failures = 0usize;
        let mut first_deletion_error: Option<String> = None;
        for path in old_directories {
            if let Err(error) = fs::remove_dir_all(path)
                && error.kind() != ErrorKind::NotFound
            {
                deletion_failures += 1;
                if first_deletion_error.is_none() {
                    first_deletion_error = Some(error.to_string());
                }
            }
        }
        for path in old_backgrounds {
            if let Err(error) = fs::remove_file(path)
                && error.kind() != ErrorKind::NotFound
            {
                deletion_failures += 1;
                if first_deletion_error.is_none() {
                    first_deletion_error = Some(error.to_string());
                }
            }
        }
        if !old_sources.is_empty() {
            self.restore_source_settings(old_sources)?;
        }
        if deletion_failures > 0 {
            return Err(io::Error::other(format!(
                "Backup restored, but {deletion_failures} old session folder(s)/background(s) \
                 could not be deleted. {}",
                first_deletion_error.as_deref().unwrap_or_default()
            )));
        }
        Ok(self.profiles().len())
    }

    pub fn save_profile(
        &mut self,
        existing: Option<usize>,
        mut profile: Profile,
    ) -> io::Result<()> {
        trim_in_place(&mut profile.profile_name);
        trim_in_place(&mut profile.description);
        if profile.profile_name.is_empty() {
            profile.profile_name = existing
                .and_then(|index| self.profiles().get(index))
                .map_or_else(
                    || self.next_account_name(),
                    |profile| profile.profile_name.clone(),
                );
            profile
                .extra
                .insert("has_custom_name".into(), Value::Bool(false));
        } else {
            profile
                .extra
                .insert("has_custom_name".into(), Value::Bool(true));
        }
        if self
            .profiles()
            .iter()
            .enumerate()
            .any(|(index, old)| Some(index) != existing && old.profile_name == profile.profile_name)
        {
            return Err(invalid("A profile with that name already exists."));
        }
        let mut database = self.database.clone();
        if let Some(index) = existing {
            let old = database
                .profiles
                .get_mut(index)
                .ok_or_else(|| invalid("Profile has changed."))?;
            if self.app().last_running_profile == old.profile_name {
                return Err(invalid("Stop this profile before editing it."));
            }
            profile.directory_name.clone_from(&old.directory_name);
            *old = profile;
            return self.commit(database);
        }

        profile.directory_name = self.allocate(&profile.profile_name)?;
        let directory = self.profile_directory(&profile.directory_name)?;
        database.profiles.push(profile);
        if let Err(error) = self.commit(database) {
            let _ = fs::remove_dir(directory);
            return Err(error);
        }
        Ok(())
    }

    pub fn next_account_name(&self) -> String {
        let mut index = 1u64;
        loop {
            let name = format!("Account {index}");
            if !self
                .profiles()
                .iter()
                .any(|profile| profile.profile_name == name)
            {
                return name;
            }
            index = index
                .checked_add(1)
                .expect("at least one account name is available");
        }
    }

    pub fn delete_profile(&mut self, index: usize) -> io::Result<()> {
        let mut database = self.database.clone();
        let profile = database
            .profiles
            .get(index)
            .ok_or_else(|| invalid("Profile has changed."))?;
        if self.app().last_running_profile == profile.profile_name {
            return Err(invalid("Stop this profile before deleting it."));
        }
        let directory = self.profile_directory(&profile.directory_name)?;
        database.profiles.remove(index);
        self.commit(database)?;
        match fs::remove_dir_all(directory) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == ErrorKind::NotFound => Ok(()),
            Err(error) => Err(io::Error::new(
                error.kind(),
                format!(
                    "Profile removed from the list, but its session folder could not be deleted. {error}"
                ),
            )),
        }
    }

    pub fn delete_all_profiles(&mut self) -> io::Result<()> {
        if !self.app().last_running_profile.is_empty() {
            return Err(invalid(
                "Stop the running profile before deleting your accounts.",
            ));
        }
        let directories = self
            .profiles()
            .iter()
            .map(|p| self.profile_directory(&p.directory_name))
            .collect::<io::Result<Vec<_>>>()?;
        let mut database = self.database.clone();
        database.profiles.clear();
        self.commit(database)?;
        let mut remaining = 0;
        for directory in directories {
            if let Err(error) = fs::remove_dir_all(directory)
                && error.kind() != ErrorKind::NotFound
            {
                remaining += 1;
            }
        }
        if remaining > 0 {
            return Err(io::Error::other(format!(
                "Accounts removed from the list. {remaining} saved session folders could not be deleted."
            )));
        }
        Ok(())
    }

    pub fn move_profile(&mut self, from: usize, to: usize) -> io::Result<()> {
        let mut database = self.database.clone();
        if from >= database.profiles.len() || to >= database.profiles.len() {
            return Err(invalid("Profile order has changed."));
        }
        let profile = database.profiles.remove(from);
        database.profiles.insert(to, profile);
        self.commit(database)
    }

    /// One corrupt or colliding profile must never brick the store: drop it from
    /// the in-memory list (its folder stays on disk).
    fn quarantine_invalid_profiles(&mut self) {
        let mut seen = HashSet::new();
        let mut actual = HashSet::new();
        let profiles = std::mem::take(&mut self.database.profiles);
        let mut kept = Vec::with_capacity(profiles.len());
        for profile in profiles {
            let reason = if seen.insert(profile.directory_name.to_lowercase()) {
                match self
                    .profile_directory(&profile.directory_name)
                    .and_then(|path| {
                        fs::canonicalize(&path).map(|path| (path.clone(), path.is_dir()))
                    }) {
                    Ok((path, true)) if actual.insert(path.clone()) => None,
                    Ok(_) => Some("its session folder is shared or invalid".to_owned()),
                    Err(error) if error.kind() == ErrorKind::NotFound => None,
                    Err(error) => Some(error.to_string()),
                }
            } else {
                Some("another profile uses the same session folder".to_owned())
            };
            match reason {
                None => kept.push(profile),
                Some(reason) => self.load_warnings.push(format!(
                    "Skipped account {} while opening: {reason}. Its files were left on disk.",
                    profile.profile_name
                )),
            }
        }
        self.database.profiles = kept;
    }

    fn allocate(&self, name: &str) -> io::Result<String> {
        allocate_profile_directory(
            name,
            &self.profiles_root,
            self.profiles().iter().map(|p| p.directory_name.as_str()),
        )
    }

    fn commit(&mut self, database: Profiles) -> io::Result<()> {
        write_json(&self.profiles_file, &database)?;
        self.database = database;
        Ok(())
    }
}

fn trim_in_place(text: &mut String) {
    let leading = text.len() - text.trim_start().len();
    if leading > 0 {
        text.drain(..leading);
    }
    let kept = text.trim_end().len();
    text.truncate(kept);
}

pub fn invalid(message: &'static str) -> io::Error {
    io::Error::new(ErrorKind::InvalidData, message)
}

fn open_lock(path: PathBuf) -> io::Result<File> {
    let lock = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(path)?;
    lock.try_lock().map_err(io::Error::from)?;
    Ok(lock)
}

/// Machine-wide per-user session lock under the current folder name. When a
/// legacy folder from before the rename is present, its lock is held too, so
/// an old copy and this copy cannot run at the same time. Fresh installs never
/// create the legacy folder.
fn acquire_session_locks() -> io::Result<Vec<File>> {
    let Some(local) = env::var_os("LOCALAPPDATA") else {
        return Err(invalid("LOCALAPPDATA is unavailable"));
    };
    let new_dir = PathBuf::from(&local).join(DATA_FOLDER);
    let legacy_dir = PathBuf::from(&local).join(LEGACY_DATA_FOLDER);
    let legacy_present = legacy_dir.exists();
    let mut locks = Vec::new();
    // Never create the new-name folder beside a legacy install: `default_root`
    // would pick the empty folder next launch and the legacy profiles would
    // look gone. Fresh installs (no legacy folder) still create it.
    if new_dir.exists() || !legacy_present {
        locks.push(session_lock_in(&new_dir)?);
    }
    if legacy_present {
        locks.push(session_lock_in(&legacy_dir)?);
    }
    Ok(locks)
}

fn session_lock_in(dir: &Path) -> io::Result<File> {
    fs::create_dir_all(dir)?;
    let lock = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(dir.join("session.lock"))?;
    lock.try_lock().map_err(|error| match error {
        std::fs::TryLockError::WouldBlock => invalid(
            "Riot Account Quickswap is already running. Close it before opening another copy.",
        ),
        std::fs::TryLockError::Error(error) => error,
    })?;
    Ok(lock)
}

/// Restrict the data root to SYSTEM + the current user. Explicit inheritable
/// grants by SID over existing children must be applied and verified before
/// stripping inheritance, so the owner cannot be locked out.
#[cfg(not(test))]
fn harden_data_acl(root: &Path) {
    if env_enabled("RIOT_ACCOUNTQUICKSWAP_PREVIEW", "RIOT_SWITCHER_PREVIEW") {
        return;
    }
    let Some(sid) = current_user_sid() else {
        return;
    };
    let granted = crate::session::system_command("icacls.exe")
        .arg(root)
        .args([
            "/grant:r",
            "*S-1-5-18:(OI)(CI)(F)",
            &format!("*{sid}:(OI)(CI)(F)"),
            "/T",
        ])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|status| status.success());
    if !granted {
        return;
    }
    let _ = crate::session::system_command("icacls.exe")
        .arg(root)
        .args(["/inheritance:r"])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status();
}

#[cfg(not(test))]
fn current_user_sid() -> Option<String> {
    let output = crate::session::system_command("whoami.exe")
        .args(["/user", "/fo", "csv", "/nh"])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&output.stdout);
    let start = text.find("S-1-5-")?;
    let sid: String = text[start..]
        .chars()
        .take_while(|c| c.is_ascii_digit() || *c == '-')
        .collect();
    (!sid.is_empty()).then_some(sid)
}

#[cfg(test)]
const fn harden_data_acl(_root: &Path) {}

/// Reads at most `max + 1` bytes so oversize rejection never loads an unbounded file.
pub fn read_bounded(source: impl io::Read, max: u64) -> io::Result<Vec<u8>> {
    use io::Read as _;
    let mut bytes = Vec::new();
    source.take(max + 1).read_to_end(&mut bytes)?;
    Ok(bytes)
}

/// Parse error / oversize (`InvalidData`) quarantines the file instead of
/// bricking the store; the caller substitutes the default and the set-aside
/// copy stays on disk. Other errors propagate, and if the rename itself
/// fails the original error is propagated.
fn read_json_or_quarantine<T: DeserializeOwned + Default>(
    path: &Path,
    load_warnings: &mut Vec<String>,
    data_file_quarantined: &mut bool,
) -> io::Result<T> {
    match read_json(path) {
        Ok(value) => Ok(value.unwrap_or_default()),
        Err(error) if error.kind() == ErrorKind::InvalidData => {
            let Ok(aside) = quarantine_corrupt_file(path) else {
                return Err(error);
            };
            *data_file_quarantined = true;
            let aside_name = aside
                .file_name()
                .and_then(|name| name.to_str())
                .unwrap_or("quarantined file");
            load_warnings.push(format!(
                "Could not read {}: {error} The file was set aside as {aside_name} \
                 and defaults were loaded instead.",
                path.file_name()
                    .and_then(|name| name.to_str())
                    .unwrap_or("data file")
            ));
            Ok(T::default())
        }
        Err(error) => Err(error),
    }
}

fn quarantine_corrupt_file(path: &Path) -> io::Result<PathBuf> {
    let file_name = path
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| invalid("missing data file name"))?;
    let parent = path
        .parent()
        .ok_or_else(|| invalid("missing data file parent"))?;
    let mut index = 0u32;
    loop {
        let name = if index == 0 {
            format!("{file_name}.corrupt")
        } else {
            format!("{file_name}.corrupt-{index}")
        };
        let candidate = parent.join(name);
        if !candidate.exists() {
            fs::rename(path, &candidate)?;
            return Ok(candidate);
        }
        index = index
            .checked_add(1)
            .ok_or_else(|| invalid("too many quarantined data files"))?;
    }
}

pub fn read_json<T: DeserializeOwned>(path: &Path) -> io::Result<Option<T>> {
    let file = match File::open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error),
    };
    let bytes = read_bounded(file, MAX_JSON)?;
    if bytes.len() as u64 > MAX_JSON {
        return Err(invalid("A Riot Account Quickswap data file is too large."));
    }
    serde_json::from_slice(&bytes).map(Some).map_err(|error| {
        io::Error::new(
            ErrorKind::InvalidData,
            format!(
                "Could not read {}. {error}",
                path.file_name()
                    .and_then(|name| name.to_str())
                    .unwrap_or("data file")
            ),
        )
    })
}

pub fn write_json(path: &Path, value: &impl Serialize) -> io::Result<()> {
    let parent = path
        .parent()
        .ok_or_else(|| invalid("missing parent directory"))?;
    fs::create_dir_all(parent)?;
    let mut file = tempfile::NamedTempFile::new_in(parent)?;
    {
        let mut writer = BufWriter::new(file.as_file_mut());
        serde_json::to_writer_pretty(&mut writer, value)?;
        writer.flush()?;
    }
    file.as_file().sync_all()?;
    file.persist(path).map_err(|error| error.error)?;
    // Best-effort directory sync so the rename itself survives power loss.
    let _ = File::open(parent).and_then(|dir| dir.sync_all());
    Ok(())
}
