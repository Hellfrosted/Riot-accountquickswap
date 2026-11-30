use crate::{
    file_change::{FileChange, apply_changes, exists_as},
    store::{Profile, Store},
};
pub use riot_processes::process_snapshot;
use riot_storage::contained_path;
use riot_verified_core::lifecycle::{Stage, after_success, begin};
use serde_json::json;
use std::{
    env, fs,
    io::{self, ErrorKind},
    os::windows::process::CommandExt,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::Mutex,
    thread,
    time::{Duration, Instant},
};

const CLIENT_EXE: &str = "RiotClientServices.exe";
pub const OWNER_KEY: &str = "LastRunningProfile";
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

const PROCESSES: &[&str] = &[
    CLIENT_EXE,
    "Riot Client.exe",
    "RiotClientUx.exe",
    "RiotClientUxRender.exe",
    "LeagueClient.exe",
    "LeagueClientUx.exe",
    "LeagueClientUxRender.exe",
    "LeagueofLegends.exe",
    "VALORANT.exe",
    "VALORANT-Win64-Shipping.exe",
];

const SESSION_FILES: [(&str, &str, bool); 5] = [
    (
        "RiotGamesPrivateSettings.yaml",
        "Riot Games/Riot Client/Data/RiotGamesPrivateSettings.yaml",
        false,
    ),
    ("Sessions", "Riot Games/Riot Client/Data/Sessions", true),
    (
        "RiotClientSettings.yaml",
        "Riot Games/Riot Client/Config/RiotClientSettings.yaml",
        false,
    ),
    ("client.config.yaml", "Config/client.config.yaml", false),
    ("client.settings.yaml", "Config/client.settings.yaml", false),
];

struct RiotClient {
    install: PathBuf,
    local: PathBuf,
    league: fn(&Path, bool) -> Option<PathBuf>,
    stop: fn() -> io::Result<()>,
    launch: fn(&Self, bool, Option<&crate::presence::Proxy>) -> io::Result<()>,
}

impl RiotClient {
    fn from_store(store: &Store) -> io::Result<Self> {
        let install = installation(store)
            .ok_or_else(|| invalid("Set the Riot Client folder in Settings."))?;
        let local = env::var_os("LOCALAPPDATA")
            .map(PathBuf::from)
            .ok_or_else(|| invalid("LOCALAPPDATA is unavailable."))?;
        if !install.is_absolute() || !local.is_absolute() || !install.join(CLIENT_EXE).is_file() {
            return Err(invalid(
                "Set the folder containing RiotClientServices.exe in Settings.",
            ));
        }
        Ok(Self {
            install,
            local,
            league: crate::preferences::league_directory,
            stop: stop_riot,
            launch: Self::launch,
        })
    }

    fn league_for(&self, store: &Store, profile: &Profile) -> Option<PathBuf> {
        let pbe = profile.is_pbe(store.config("UsePbe").as_bool().unwrap_or(false));
        (self.league)(&self.install, pbe)
    }

    fn launch(&self, pbe: bool, proxy: Option<&crate::presence::Proxy>) -> io::Result<()> {
        let mut launcher = Command::new(self.install.join(CLIENT_EXE));
        // Electron-based hosts can pass this to us; Riot's Electron UI needs normal app mode.
        launcher.env_remove("ELECTRON_RUN_AS_NODE");
        launcher.current_dir(&self.install).args([
            "--launch-product=league_of_legends",
            if pbe {
                "--launch-patchline=pbe"
            } else {
                "--launch-patchline=live"
            },
        ]);
        if let Some(proxy) = proxy {
            launcher.arg(proxy.launch_arg());
        }
        launcher
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()?;
        Ok(())
    }

    fn session_files(&self, profile: &Path, restoring: bool) -> io::Result<()> {
        let mut staged = Vec::new();
        for (name, relative, directory) in SESSION_FILES {
            let live_root = if relative.starts_with("Config/") {
                &self.install
            } else {
                &self.local
            };
            let live = contained_path(live_root, relative, true)?;
            let saved = contained_path(profile, name, false)?;
            let (source, destination) = if restoring {
                (saved, live)
            } else {
                (live, saved)
            };
            let present = exists_as(&source, directory)?;
            if !present && !restoring {
                continue;
            }
            if let Some(change) = FileChange::stage(&source, destination, present, directory)? {
                staged.push(change);
            }
        }
        apply_changes(&mut staged)
    }
}

pub fn installation(store: &Store) -> Option<PathBuf> {
    store
        .config("RiotClientLocation")
        .as_str()
        .filter(|path| !path.is_empty())
        .map(PathBuf::from)
        .or_else(discover_install)
        .filter(|path| path.is_absolute() && path.join(CLIENT_EXE).is_file())
}

pub fn discover_install() -> Option<PathBuf> {
    let program_data = PathBuf::from(env::var_os("PROGRAMDATA")?);
    let contents = fs::read(program_data.join("Riot Games/RiotClientInstalls.json")).ok()?;
    let data: serde_json::Value = serde_json::from_slice(&contents).ok()?;
    ["rc_live", "rc_default"]
        .into_iter()
        .filter_map(|key| data[key].as_str())
        .map(Path::new)
        .find(|path| {
            path.is_absolute()
                && path
                    .file_name()
                    .is_some_and(|file| file.eq_ignore_ascii_case(CLIENT_EXE))
                && path.is_file()
        })
        .and_then(Path::parent)
        .map(Path::to_path_buf)
}

pub fn change(
    store: &mut Store,
    next: Option<Profile>,
    trusted_owner: Option<String>,
    presence: &Mutex<Option<crate::presence::Proxy>>,
    progress: impl Fn(&'static str),
) -> io::Result<Option<String>> {
    let client = RiotClient::from_store(store)?;
    change_with(&client, store, next, trusted_owner, presence, progress)
}

// The same lifecycle and filesystem code runs with fake process calls in tests.
fn change_with(
    client: &RiotClient,
    store: &mut Store,
    next: Option<Profile>,
    trusted_owner: Option<String>,
    presence: &Mutex<Option<crate::presence::Proxy>>,
    progress: impl Fn(&'static str),
) -> io::Result<Option<String>> {
    let saved_owner = store.config(OWNER_KEY).as_str().unwrap_or_default();
    let previous_profile = trusted_owner
        .as_deref()
        .filter(|name| *name == saved_owner)
        .and_then(|name| {
            store
                .profiles()
                .iter()
                .find(|profile| profile.profile_name == name)
        })
        .cloned();
    let previous = previous_profile
        .as_ref()
        .map(|profile| store.profile_directory(&profile.directory_name))
        .transpose()?;
    let next_directory = next
        .as_ref()
        .map(|profile| store.profile_directory(&profile.directory_name))
        .transpose()?;
    let mut stage = begin();
    let mut incoming_proxy = None;
    loop {
        match stage {
            Stage::StopProcesses => {
                progress("Closing Riot games and client…");
                (client.stop)()?;
                presence
                    .lock()
                    .map_err(|_| invalid("The presence worker is unavailable."))?
                    .take();
            }
            Stage::SavePrevious => {
                progress("Saving the current session…");
                let directory = previous
                    .as_deref()
                    .ok_or_else(|| invalid("Missing current session folder."))?;
                client.session_files(directory, false)?;
                if let Some(profile) = &previous_profile {
                    if let Some(league) = client.league_for(store, profile) {
                        crate::preferences::capture_league(store, &league, profile)?;
                    }
                    crate::game_settings::capture(store, &client.local, profile)?;
                }
            }
            Stage::ClearOwner => store.set_config(OWNER_KEY, json!(""))?,
            Stage::RestoreNext => {
                progress("Restoring the selected session…");
                let directory = next_directory
                    .as_deref()
                    .ok_or_else(|| invalid("Missing next session folder."))?;
                client.session_files(directory, true)?;
                if let Some(profile) = &next {
                    if let Some(league) = client.league_for(store, profile) {
                        crate::preferences::deploy_league(store, &league, profile)?;
                    }
                    crate::preferences::deploy_riot(store, &client.local, profile)?;
                }
                crate::game_settings::deploy(store, &client.local)?;
                if store.config("AppearOffline").as_bool() == Some(true) {
                    incoming_proxy = Some(crate::presence::Proxy::start()?);
                }
            }
            Stage::RecordOwner => {
                let profile = next
                    .as_ref()
                    .ok_or_else(|| invalid("Missing next profile."))?;
                store.set_config(OWNER_KEY, json!(profile.profile_name))?;
            }
            Stage::Launch => {
                progress("Launching Riot Client…");
                let profile = next
                    .as_ref()
                    .ok_or_else(|| invalid("Missing next profile."))?;
                let pbe = profile.is_pbe(store.config("UsePbe").as_bool().unwrap_or(false));
                if let Err(error) = (client.launch)(client, pbe, incoming_proxy.as_ref()) {
                    store.set_config(OWNER_KEY, json!(""))?;
                    return Err(error);
                }
                *presence
                    .lock()
                    .map_err(|_| invalid("The presence worker is unavailable."))? =
                    incoming_proxy.take();
            }
            Stage::Finished => return Ok(next.map(|profile| profile.profile_name)),
        }
        stage = after_success(stage, previous.is_some(), next.is_some());
    }
}

pub fn save_running(store: &Store, owner: Option<&str>) -> io::Result<()> {
    if let Some(owner) = owner
        && store.config(OWNER_KEY).as_str() == Some(owner)
        && let Some(profile) = store
            .profiles()
            .iter()
            .find(|profile| profile.profile_name == owner)
    {
        let client = RiotClient::from_store(store)?;
        client.session_files(&store.profile_directory(&profile.directory_name)?, false)?;
        if let Some(league) = client.league_for(store, profile) {
            crate::preferences::capture_league(store, &league, profile)?;
        }
        crate::game_settings::capture(store, &client.local, profile)?;
    }
    Ok(())
}

fn stop_riot() -> io::Result<()> {
    stop_processes(PROCESSES, process_snapshot)
}

fn stop_processes(
    images: &[&str],
    snapshot: impl Fn() -> io::Result<Vec<(String, u32)>>,
) -> io::Result<()> {
    confirm_shutdown(images, snapshot, kill_process_trees)
}

fn kill_process_trees(images: &[&str]) -> io::Result<()> {
    let mut kill = system_command("taskkill.exe");
    kill.args(["/F", "/T"]);
    for image in images {
        kill.args(["/IM", image]);
    }
    // A process can exit between the snapshot and taskkill. Verify the actual
    // result with another snapshot rather than trusting the command's status.
    let _ = kill.stdout(Stdio::null()).stderr(Stdio::null()).status()?;
    Ok(())
}

fn confirm_shutdown(
    images: &[&str],
    snapshot: impl Fn() -> io::Result<Vec<(String, u32)>>,
    kill: impl Fn(&[&str]) -> io::Result<()>,
) -> io::Result<()> {
    const CONFIRM_INTERVAL: Duration = Duration::from_millis(100);
    const RETRY_INTERVAL: Duration = Duration::from_millis(500);
    let deadline = Instant::now() + Duration::from_secs(6);
    let mut clear = false;
    let mut next_kill = Instant::now();
    let mut running = Vec::with_capacity(images.len());
    while Instant::now() < deadline {
        let processes = snapshot()?;
        running.clear();
        running.extend(images.iter().copied().filter(|name| {
            processes
                .iter()
                .any(|(image, _)| image.eq_ignore_ascii_case(name))
        }));
        if running.is_empty() {
            if clear {
                return Ok(());
            }
            clear = true;
        } else {
            clear = false;
            if Instant::now() >= next_kill {
                kill(&running)?;
                next_kill = Instant::now() + RETRY_INTERVAL;
                continue;
            }
        }
        thread::sleep(CONFIRM_INTERVAL);
    }
    Err(invalid(
        "Could not verify that Riot games and the client closed. Close them manually and retry.",
    ))
}

pub fn system_command(program: &str) -> Command {
    let system =
        env::var_os("SystemRoot").map_or_else(|| PathBuf::from(r"C:\Windows"), PathBuf::from);
    let mut command = Command::new(system.join("System32").join(program));
    command.creation_flags(CREATE_NO_WINDOW);
    command
}

fn invalid(message: &'static str) -> io::Error {
    io::Error::new(ErrorKind::InvalidData, message)
}

#[cfg(test)]
#[path = "session_tests.rs"]
mod tests;
