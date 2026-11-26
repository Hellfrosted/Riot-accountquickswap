use riot_storage::{allocate_profile_directory, contained_path, reject_reparse_point};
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

#[derive(Clone, Deserialize, Serialize)]
pub struct Profile {
    pub profile_name: String,
    #[serde(default)]
    pub directory_name: String,
    #[serde(default)]
    pub custom_background_image: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub first_time_opened: bool,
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
            first_time_opened: false,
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

pub struct Store {
    root: PathBuf,
    profiles_root: PathBuf,
    config_file: PathBuf,
    profiles_file: PathBuf,
    config: Config,
    database: Profiles,
    _lock: File,
}

impl Store {
    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn default_root() -> io::Result<PathBuf> {
        let appdata = env::var_os("APPDATA").ok_or_else(|| invalid("APPDATA is unavailable"))?;
        Ok(PathBuf::from(appdata).join("Godot/app_userdata/Riot Switcher"))
    }

    pub fn open(root: PathBuf) -> io::Result<Self> {
        if !root.is_absolute() {
            return Err(invalid("the data folder must be absolute"));
        }
        reject_reparse_point(&root)?;
        fs::create_dir_all(&root)?;
        let lock_path = contained_path(&root, "riotswitcher.lock", false)?;
        let lock = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(lock_path)?;
        lock.try_lock().map_err(io::Error::from)?;

        let data = contained_path(&root, "data", false)?;
        let profiles_root = contained_path(&root, "profiles", false)?;
        let config_file = contained_path(&data, "configs.json", false)?;
        let profiles_file = contained_path(&data, "profiles_data.json", false)?;
        let config = read_json(&config_file)?.unwrap_or_default();
        let database = read_json(&profiles_file)?.unwrap_or_default();
        let mut store = Self {
            root,
            profiles_root,
            config_file,
            profiles_file,
            config,
            database,
            _lock: lock,
        };
        store.normalize_profiles()?;
        Ok(store)
    }

    pub fn profiles(&self) -> &[Profile] {
        &self.database.profiles
    }

    pub fn encode_profiles(&self) -> io::Result<Vec<u8>> {
        serde_json::to_vec(&self.database).map_err(io::Error::from)
    }

    pub fn config(&self, key: &str) -> &Value {
        self.config.get(key).unwrap_or(&Value::Null)
    }

    pub fn config_snapshot(&self) -> Config {
        self.config.clone()
    }

    pub fn mark_opened(&mut self, name: &str) -> io::Result<()> {
        let mut database = self.database.clone();
        let profile = database
            .profiles
            .iter_mut()
            .find(|profile| profile.profile_name == name)
            .ok_or_else(|| invalid("Profile has changed."))?;
        if profile.first_time_opened {
            return Ok(());
        }
        profile.first_time_opened = true;
        self.commit(database)
    }

    pub fn update_stats(&mut self, directory: &str, stats: Config) -> io::Result<bool> {
        let mut database = self.database.clone();
        let Some(profile) = database
            .profiles
            .iter_mut()
            .find(|profile| profile.directory_name == directory)
        else {
            return Ok(false);
        };
        let previous = profile.extra.clone();
        profile.extra.extend(stats);
        if previous == profile.extra {
            return Ok(false);
        }
        self.commit(database)?;
        Ok(true)
    }

    pub fn set_config(&mut self, key: &str, value: Value) -> io::Result<()> {
        let mut config = self.config.clone();
        config.insert(key.to_owned(), value);
        write_json(&self.config_file, &config)?;
        self.config = config;
        Ok(())
    }

    pub fn profile_directory(&self, name: &str) -> io::Result<PathBuf> {
        contained_path(&self.profiles_root, name, false)
    }

    pub fn local_background(&self, location: &str) -> io::Result<Option<PathBuf>> {
        let Some(name) = location
            .strip_prefix("user://backgrounds/")
            .or_else(|| location.strip_prefix("user://UserBackground/"))
        else {
            return Ok(None);
        };
        let dir = if location.starts_with("user://UserBackground/") {
            "UserBackground"
        } else {
            "backgrounds"
        };
        let dir = contained_path(&self.root, dir, false)?;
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
        Ok(format!("user://backgrounds/{name}"))
    }

    /// Stage files under fresh names, then publish all references in one JSON replace.
    pub fn activate_backup(&mut self, candidate: &Store) -> io::Result<usize> {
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
        let old_source =
            crate::preferences::source_profile(self).map(|profile| profile.profile_name.clone());
        let mut directories = Vec::new();
        let mut images = std::collections::HashMap::new();
        let mut database = candidate.database.clone();
        let result = (|| {
            for profile in &mut database.profiles {
                let source = candidate.profile_directory(&profile.directory_name)?;
                profile.directory_name = self.allocate(&profile.profile_name, true)?;
                let destination = self.profile_directory(&profile.directory_name)?;
                directories.push(destination.clone());
                if source.is_dir() {
                    crate::file_change::copy_contents(&source, &destination)?;
                }
                let location = &profile.custom_background_image;
                if location.starts_with("user://") {
                    let saved = if let Some(saved) = images.get(location) {
                        saved
                    } else {
                        let normalized =
                            location.replace("user://UserBackground/", "user://backgrounds/");
                        let image = candidate.local_background(&normalized)?;
                        let saved = match image.filter(|file| file.is_file()) {
                            Some(image) => {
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
                            }
                            None => String::new(),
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
        for path in old_directories {
            // Orphaned directories stay reserved even if Windows denies cleanup.
            let _ = fs::remove_dir_all(path);
        }
        for path in old_backgrounds {
            let _ = fs::remove_file(path);
        }
        if let Some(old_source) = old_source {
            let source = self
                .profiles()
                .iter()
                .find(|profile| profile.profile_name == old_source)
                .map(|profile| profile.directory_name.clone())
                .unwrap_or_default();
            if let Err(error) =
                self.set_config("SharedSettingsSourceDirectory", Value::String(source))
            {
                return Err(io::Error::other(format!(
                    "Backup restored. The League settings source could not be updated. {error}"
                )));
            }
        }
        Ok(self.profiles().len())
    }

    pub fn save_profile(
        &mut self,
        existing: Option<usize>,
        mut profile: Profile,
    ) -> io::Result<()> {
        profile.profile_name = profile.profile_name.trim().to_owned();
        profile.description = profile.description.trim().to_owned();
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
            if self.config("LastRunningProfile").as_str() == Some(old.profile_name.as_str()) {
                return Err(invalid("Stop this profile before editing it."));
            }
            profile.directory_name.clone_from(&old.directory_name);
            *old = profile;
            return self.commit(database);
        }

        profile.directory_name = self.allocate(&profile.profile_name, true)?;
        let directory = self.profile_directory(&profile.directory_name)?;
        database.profiles.push(profile);
        if let Err(error) = self.commit(database) {
            let _ = fs::remove_dir(directory);
            return Err(error);
        }
        Ok(())
    }

    pub fn next_account_name(&self) -> String {
        (1..)
            .map(|index| format!("Account {index}"))
            .find(|name| {
                !self
                    .profiles()
                    .iter()
                    .any(|profile| profile.profile_name == *name)
            })
            .expect("at least one account name is available")
    }

    pub fn delete_profile(&mut self, index: usize) -> io::Result<()> {
        let mut database = self.database.clone();
        let profile = database
            .profiles
            .get(index)
            .ok_or_else(|| invalid("Profile has changed."))?;
        if self.config("LastRunningProfile").as_str() == Some(profile.profile_name.as_str()) {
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

    pub fn delete_all_profiles(&mut self) -> io::Result<usize> {
        if self
            .config("LastRunningProfile")
            .as_str()
            .is_some_and(|owner| !owner.is_empty())
        {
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
        for directory in &directories {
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
        Ok(directories.len())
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

    fn normalize_profiles(&mut self) -> io::Result<()> {
        let mut seen = HashSet::new();
        let mut actual = HashSet::new();
        for profile in self.profiles() {
            if !profile.directory_name.is_empty() {
                let path = self.profile_directory(&profile.directory_name)?;
                if !seen.insert(profile.directory_name.to_lowercase()) {
                    return Err(invalid("Two profiles point to the same session folder."));
                }
                match fs::canonicalize(&path) {
                    Ok(path) => {
                        if !path.is_dir() || !actual.insert(path) {
                            return Err(invalid(
                                "Two profiles share a session folder, or a session folder is invalid.",
                            ));
                        }
                    }
                    Err(error) if error.kind() == ErrorKind::NotFound => {}
                    Err(error) => return Err(error),
                }
            }
        }
        if self
            .profiles()
            .iter()
            .all(|profile| !profile.directory_name.is_empty())
        {
            return Ok(());
        }
        let mut database = self.database.clone();
        let mut reserved: Vec<String> = self
            .profiles()
            .iter()
            .map(|profile| profile.directory_name.clone())
            .collect();
        for profile in &mut database.profiles {
            if profile.directory_name.is_empty() {
                profile.directory_name = allocate_profile_directory(
                    &profile.profile_name,
                    &self.profiles_root,
                    reserved.iter().map(String::as_str),
                    false,
                )?;
                reserved.push(profile.directory_name.clone());
            }
        }
        self.commit(database)
    }

    fn allocate(&self, name: &str, create: bool) -> io::Result<String> {
        allocate_profile_directory(
            name,
            &self.profiles_root,
            self.profiles().iter().map(|p| p.directory_name.as_str()),
            create,
        )
    }

    fn commit(&mut self, database: Profiles) -> io::Result<()> {
        write_json(&self.profiles_file, &database)?;
        self.database = database;
        Ok(())
    }
}

fn invalid(message: &'static str) -> io::Error {
    io::Error::new(ErrorKind::InvalidData, message)
}

pub fn read_json<T: DeserializeOwned>(path: &Path) -> io::Result<Option<T>> {
    let bytes = match fs::read(path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == ErrorKind::NotFound => {
            let legacy_temp = path.with_extension("json.tmp");
            reject_reparse_point(&legacy_temp)?;
            match fs::read(legacy_temp) {
                Ok(bytes) => bytes,
                Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
                Err(error) => return Err(error),
            }
        }
        Err(error) => return Err(error),
    };
    serde_json::from_slice(bytes.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(&bytes))
        .map(Some)
        .map_err(|error| {
            io::Error::new(
                ErrorKind::InvalidData,
                format!("Could not read {}. {error}", path.display()),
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
    Ok(())
}
