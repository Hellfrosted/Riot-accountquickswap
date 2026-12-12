//! Verified-lifecycle order; a failed effect aborts, owner advances only
//! after restore, and no capture comes from an untrusted owner.

use crate::{
    file_change::{FileChange, apply_changes, exists_as, recover_orphans},
    preferences,
    storage::{contained_path, reject_reparse_point},
    store::{Patchline, Profile, Store, invalid},
};
pub use riot_processes::{
    authenticode_signer_is, process_snapshot_matching, process_snapshot_with_paths_matching,
    terminate_pids, wait_processes_exited,
};
use riot_verified_core::lifecycle::{Stage, after_success, begin};
use std::{
    collections::HashSet,
    env, fs,
    io::{self, ErrorKind},
    os::windows::process::CommandExt,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{
        Mutex,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

const CLIENT_EXE: &str = "RiotClientServices.exe";
pub const OWNER_KEY: &str = "LastRunningProfile";
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// Clients/lobbies may be closed; actual games never killed — a mid-match
/// switch is refused instead.
const PROCESSES: &[&str] = &[
    CLIENT_EXE,
    "Riot Client.exe",
    "RiotClientUx.exe",
    "RiotClientUxRender.exe",
    "LeagueClient.exe",
    "LeagueClientUx.exe",
    "LeagueClientUxRender.exe",
];
const GAME_PROCESSES: &[&str] = &[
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
    launch: fn(&Self, Patchline, Option<&crate::presence::Proxy>) -> io::Result<()>,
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
        let pbe = Patchline::resolve(profile, store.app().use_pbe).is_pbe();
        (self.league)(&self.install, pbe)
    }

    fn launch(
        &self,
        patchline: Patchline,
        proxy: Option<&crate::presence::Proxy>,
    ) -> io::Result<()> {
        let executable = self.install.join(CLIENT_EXE);
        verify_riot_signature(&executable)?;
        let mut launcher = Command::new(executable);
        // Strip inherited NODE_*/ELECTRON_* env: hooks must not reach Riot's Electron UI.
        for (key, _) in env::vars_os() {
            let key = key.to_string_lossy();
            if key.starts_with("ELECTRON_") || key == "NODE_OPTIONS" || key == "NODE_PATH" {
                launcher.env_remove(key.as_ref());
            }
        }
        launcher
            .current_dir(&self.install)
            .args(["--launch-product=league_of_legends", patchline.launch_arg()]);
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

    /// Token files are strict (failure aborts before publication); game
    /// settings are best-effort warnings.
    fn capture(
        &self,
        store: &Store,
        profile: &Profile,
        directory: &Path,
    ) -> io::Result<Vec<String>> {
        let mut warnings = self.session_files(directory, false)?;
        if let Some(league) = self.league_for(store, profile)
            && let Err(error) = crate::preferences::capture_league(store, &league, profile)
        {
            warnings.push(format!("League settings were not saved. {error}"));
        }
        if let Err(error) = crate::game_settings::capture(store, &self.local, profile) {
            warnings.push(format!("Game settings were not saved. {error}"));
        }
        Ok(warnings)
    }

    /// Hard errors for session files; settings failures are warnings (see capture).
    fn restore(
        &self,
        store: &Store,
        profile: Option<&Profile>,
        directory: &Path,
    ) -> io::Result<(Vec<String>, Option<crate::presence::Proxy>)> {
        let mut warnings = self.session_files(directory, true)?;
        if let Some(profile) = profile {
            if let Some(league) = self.league_for(store, profile)
                && let Err(error) = crate::preferences::deploy_league(store, &league, profile)
            {
                warnings.push(format!("League settings were not applied. {error}"));
            }
            if let Err(error) = crate::preferences::deploy_riot(store, &self.local, profile) {
                warnings.push(format!("Riot settings were not applied. {error}"));
            }
        }
        if let Err(error) = crate::game_settings::deploy(store, &self.local) {
            warnings.push(format!("Game settings were not applied. {error}"));
        }
        let proxy = if store.app().appear_offline {
            Some(crate::presence::Proxy::start()?)
        } else {
            None
        };
        Ok((warnings, proxy))
    }

    fn session_files(&self, profile: &Path, restoring: bool) -> io::Result<Vec<String>> {
        let mut warnings = Vec::new();
        let mut staged = Vec::new();
        let mut recovered_parents: Vec<PathBuf> = Vec::new();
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
            // Undo crash-interrupted publication before reading/replacing these files.
            if let Some(parent) = destination.parent()
                && !recovered_parents.iter().any(|seen| seen == parent)
            {
                recover_orphans(parent);
                recovered_parents.push(parent.to_path_buf());
            }
            let present = exists_as(&source, directory)?;
            if !present && !restoring {
                warnings.push(format!(
                    "{name} was not found in the running client, so the saved copy was kept."
                ));
                continue;
            }
            if !restoring
                && !directory
                && present
                && fs::metadata(&source).is_ok_and(|metadata| metadata.len() == 0)
            {
                warnings.push(format!(
                    "{name} is empty in the running client, so the saved copy was kept."
                ));
                continue;
            }
            if let Some(change) = FileChange::stage(&source, destination, present, directory)? {
                staged.push(change);
            }
        }
        apply_changes(&mut staged)?;
        Ok(warnings)
    }
}

/// World-writable install + JSON discovery in same ACL domain, so filename
/// check is not authentication; refuse exe not signed by Riot Games, Inc.: any doubt refuses.
fn verify_riot_signature(executable: &Path) -> io::Result<()> {
    if !authenticode_signer_is(executable, "Riot Games, Inc.") {
        return Err(invalid(
            "RiotClientServices.exe is not signed by Riot Games, Inc., so it was not started. \
             Reinstall the Riot Client or set its folder in Settings.",
        ));
    }
    Ok(())
}

pub fn installation(store: &Store) -> Option<PathBuf> {
    store
        .app()
        .riot_client_location
        .as_deref()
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
    trusted_owner: Option<&str>,
    presence: &Mutex<Option<crate::presence::Proxy>>,
    cancel: &AtomicBool,
    progress: impl Fn(&'static str),
) -> io::Result<(Option<String>, Vec<String>)> {
    let client = RiotClient::from_store(store)?;
    change_with(
        &client,
        store,
        next,
        trusted_owner,
        presence,
        cancel,
        progress,
    )
}

fn change_with(
    client: &RiotClient,
    store: &mut Store,
    next: Option<Profile>,
    trusted_owner: Option<&str>,
    presence: &Mutex<Option<crate::presence::Proxy>>,
    cancel: &AtomicBool,
    progress: impl Fn(&'static str),
) -> io::Result<(Option<String>, Vec<String>)> {
    let saved_owner = store.app().last_running_profile.as_str();
    let previous_profile = trusted_owner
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
    // Recover pre-switch files before treating the live session as truth.
    let previous_session = previous_profile.zip(previous);
    let next_session = next.as_ref().zip(next_directory.as_deref());
    for parent in [
        client.local.join("Riot Games/Riot Client/Data"),
        client.local.join("Riot Games/Riot Client/Config"),
        client.install.join("Config"),
    ] {
        recover_orphans(&parent);
    }
    let mut stage = begin();
    let mut incoming_proxy = None;
    let mut warnings = Vec::new();
    let mut restore_started = false;
    loop {
        // Cancellation honored only before restoration; afterwards must finish
        // or live files stay hybrid.
        if !restore_started && cancel.load(Ordering::Relaxed) {
            return Err(invalid("Switch cancelled."));
        }
        match stage {
            Stage::StopProcesses => {
                progress("Closing games and clients…");
                (client.stop)()?;
                match presence.lock() {
                    Ok(mut guard) => {
                        guard.take();
                    }
                    Err(poisoned) => {
                        poisoned.into_inner().take();
                    }
                }
            }
            Stage::SavePrevious => {
                progress("Saving the current session…");
                let (profile, directory) = previous_session
                    .as_ref()
                    .ok_or_else(|| invalid("Missing current session folder."))?;
                warnings.extend(client.capture(store, profile, directory)?);
            }
            Stage::ClearOwner => store.set_owner("")?,
            Stage::RestoreNext => {
                restore_started = true;
                progress("Restoring the selected session…");
                let (profile, directory) =
                    next_session.ok_or_else(|| invalid("Missing next session folder."))?;
                let (mut restored, proxy) = client.restore(store, Some(profile), directory)?;
                warnings.append(&mut restored);
                incoming_proxy = proxy;
            }
            Stage::RecordOwner => {
                let (profile, _) = next_session.ok_or_else(|| invalid("Missing next profile."))?;
                store.set_owner(&profile.profile_name)?;
            }
            Stage::Launch => {
                progress("Launching Riot Client…");
                let (profile, _) = next_session.ok_or_else(|| invalid("Missing next profile."))?;
                let patchline = Patchline::resolve(profile, store.app().use_pbe);
                if let Err(error) = (client.launch)(client, patchline, incoming_proxy.as_ref()) {
                    store.set_owner("")?;
                    return Err(error);
                }
                match presence.lock() {
                    Ok(mut guard) => {
                        *guard = incoming_proxy.take();
                    }
                    Err(poisoned) => {
                        *poisoned.into_inner() = incoming_proxy.take();
                    }
                }
            }
            Stage::Finished => {
                return Ok((next.map(|profile| profile.profile_name), warnings));
            }
        }
        stage = after_success(stage, previous_session.is_some(), next.is_some());
    }
}

// No exit-time capture: capture only in lifecycle after stop, under trusted owner;
// closing while Riot runs must not snapshot a possibly manual-swapped session.

/// Counts as Riot only if the exe lives under a "Riot Games" folder.
fn under_riot_games(path: &Path) -> bool {
    path.components().any(|component| {
        component
            .as_os_str()
            .to_str()
            .is_some_and(|text| text.eq_ignore_ascii_case("Riot Games"))
    })
}

fn riot_targets(processes: &[(String, u32, PathBuf, u32)], images: &[&str]) -> Vec<u32> {
    processes
        .iter()
        .filter(|(image, _, path, _)| {
            images.iter().any(|name| image.eq_ignore_ascii_case(name)) && under_riot_games(path)
        })
        .map(|(_, pid, _, _)| *pid)
        .collect()
}

fn riot_snapshot() -> io::Result<Vec<(String, u32, PathBuf, u32)>> {
    let mut images = PROCESSES.to_vec();
    images.extend(GAME_PROCESSES);
    process_snapshot_with_paths_matching(&images)
}

fn stop_riot() -> io::Result<()> {
    let processes = riot_snapshot()?;
    if !riot_targets(&processes, GAME_PROCESSES).is_empty() {
        return Err(invalid(
            "Close League of Legends or VALORANT before switching accounts.",
        ));
    }
    // Graceful close first (WM_CLOSE); survivors force-killed by PID in confirm_shutdown.
    let mut closing = Vec::new();
    for pid in riot_targets(&processes, PROCESSES) {
        if let Ok(child) = system_command("taskkill.exe")
            .args(["/T", "/PID", &pid.to_string()])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
        {
            closing.push(child);
        }
    }
    for mut child in closing {
        let _ = child.wait();
    }
    let grace_deadline = Instant::now() + Duration::from_millis(1500);
    let mut consecutive_clear = 0;
    loop {
        if riot_targets(&riot_snapshot()?, PROCESSES).is_empty() {
            consecutive_clear += 1;
            if consecutive_clear >= 2 {
                return Ok(());
            }
        } else {
            consecutive_clear = 0;
        }
        if Instant::now() >= grace_deadline {
            break;
        }
        thread::sleep(Duration::from_millis(10));
    }
    confirm_shutdown(
        PROCESSES,
        || process_snapshot_with_paths_matching(PROCESSES),
        under_riot_games,
        kill_process_trees,
        |targets, timeout| {
            let pids: Vec<u32> = targets.iter().map(|(pid, _)| *pid).collect();
            wait_processes_exited(&pids, timeout)
        },
    )
}

fn kill_process_trees(targets: &[(u32, u32)]) -> io::Result<()> {
    // Direct PID kill avoids taskkill spawn; access-denied falls back to taskkill.
    // Descendants use same-snapshot parent links.
    let mut children: std::collections::HashMap<u32, Vec<u32>> = std::collections::HashMap::new();
    for &(pid, parent) in targets {
        children.entry(parent).or_default().push(pid);
    }
    let mut order = Vec::with_capacity(targets.len());
    let mut stack: Vec<u32> = targets.iter().map(|(pid, _)| *pid).collect();
    while let Some(pid) = stack.pop() {
        if pid == 0 {
            continue;
        }
        if let Some(kids) = children.get(&pid) {
            stack.extend(kids.iter().copied());
        }
        order.push(pid);
    }
    if terminate_pids(&order).is_ok() {
        return Ok(());
    }
    for &(_, pid) in targets {
        let _ = system_command("taskkill.exe")
            .args(["/F", "/T", "/PID", &pid.to_string()])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()?;
    }
    Ok(())
}

fn confirm_shutdown(
    images: &[&str],
    snapshot: impl Fn() -> io::Result<Vec<(String, u32, PathBuf, u32)>>,
    validate_path: impl Fn(&Path) -> bool,
    kill: impl Fn(&[(u32, u32)]) -> io::Result<()>,
    wait_killed: impl Fn(&[(u32, u32)], Duration) -> bool,
) -> io::Result<()> {
    const CONFIRM_INTERVAL: Duration = Duration::from_millis(25);
    const FAST_CONFIRM_INTERVAL: Duration = Duration::from_millis(5);
    const RETRY_INTERVAL: Duration = Duration::from_millis(250);
    let started = Instant::now();
    let deadline = started + Duration::from_secs(6);
    let mut clear = false;
    // Handle-wait proved PIDs gone, so the next clean snapshot suffices.
    let mut waited = false;
    let mut next_kill = Instant::now();
    while Instant::now() < deadline {
        let processes = snapshot()?;
        let running: Vec<(u32, u32)> = processes
            .iter()
            .filter(|(image, _, path, _)| {
                images.iter().any(|name| image.eq_ignore_ascii_case(name)) && validate_path(path)
            })
            .map(|(_, pid, _, parent)| (*pid, *parent))
            .collect();
        if running.is_empty() {
            if clear || waited {
                return Ok(());
            }
            clear = true;
        } else {
            clear = false;
            waited = false;
            if Instant::now() >= next_kill {
                kill(&running)?;
                next_kill = Instant::now() + RETRY_INTERVAL;
                waited = wait_killed(&running, RETRY_INTERVAL);
                continue;
            }
        }
        thread::sleep(if started.elapsed() < Duration::from_secs(1) {
            FAST_CONFIRM_INTERVAL
        } else {
            CONFIRM_INTERVAL
        });
    }
    Err(invalid(
        "Could not verify that Riot games and the client closed. Close them manually and retry.",
    ))
}

pub fn system_command(program: &str) -> Command {
    // A relative or hostile SystemRoot must not redirect System32 tooling.
    let system = env::var_os("SystemRoot")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .unwrap_or_else(|| PathBuf::from(r"C:\Windows"));
    let mut command = Command::new(system.join("System32").join(program));
    command.creation_flags(CREATE_NO_WINDOW);
    command
}

pub fn clean_logs(store: &Store) -> io::Result<String> {
    // Purging while Riot writes logs invites torn files; refuse until closed.
    if process_snapshot_matching(&["RiotClientServices.exe"])
        .is_ok_and(|processes| !processes.is_empty())
    {
        return Err(io::Error::new(
            ErrorKind::InvalidData,
            "Close the Riot Client before cleaning its logs.",
        ));
    }
    let mut roots = HashSet::new();
    if let Some(local) = env::var_os("LOCALAPPDATA").map(PathBuf::from) {
        for relative in [
            "Riot Games/Riot Client/Logs",
            "Riot Games/Riot Client/Crashes",
            "Riot Games/League of Legends/Logs",
            "Riot Games/League of Legends/Crashes",
        ] {
            roots.insert(contained_path(&local, relative, true)?);
        }
        let riot = contained_path(&local, "Riot Games", false)?;
        if let Ok(entries) = fs::read_dir(&riot) {
            for entry in entries {
                let entry = entry?;
                if let Some(name) = entry
                    .file_name()
                    .to_str()
                    .filter(|name| name.starts_with("Install League of Legends"))
                    && let Ok(path) = contained_path(&riot, &format!("{name}/Logs"), true)
                {
                    roots.insert(path);
                }
            }
        }
    }
    if let Some(riot) = installation(store) {
        roots.insert(contained_path(&riot, "Logs", false)?);
        for pbe in [false, true] {
            if let Some(league) = preferences::league_directory(&riot, pbe) {
                roots.insert(contained_path(&league, "Logs", false)?);
            }
        }
    }
    let mut count = 0;
    let mut bytes = 0_u64;
    let mut skipped = 0;
    for root in roots {
        if root.is_dir() {
            purge(&root, &mut count, &mut bytes, &mut skipped)?;
        }
    }
    let mib = bytes / (1024 * 1024);
    let tenths = (bytes % (1024 * 1024)) * 10 / (1024 * 1024);
    Ok(format!(
        "Removed {count} log files · {mib}.{tenths} MiB freed · {skipped} skipped"
    ))
}

fn purge(dir: &Path, count: &mut usize, bytes: &mut u64, skipped: &mut usize) -> io::Result<()> {
    reject_reparse_point(dir)?;
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        if reject_reparse_point(&path).is_err() {
            *skipped += 1;
            continue;
        }
        let metadata = entry.metadata()?;
        if metadata.is_dir() {
            purge(&path, count, bytes, skipped)?;
        } else if metadata.is_file() {
            match fs::remove_file(path) {
                Ok(()) => {
                    *count += 1;
                    *bytes = bytes.saturating_add(metadata.len());
                }
                Err(error) if error.kind() == ErrorKind::NotFound => {}
                Err(_) => *skipped += 1,
            }
        }
    }
    Ok(())
}

pub fn vanguard(start: bool) -> io::Result<String> {
    let action = if start { "start" } else { "stop" };
    let status = system_command("sc.exe")
        .args([action, "vgc"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()?;
    let already_set = if start { 1056 } else { 1062 };
    if !status.success() && status.code() != Some(already_set) {
        return Err(io::Error::other(format!(
            "Windows could not {action} Vanguard. {status}"
        )));
    }
    if start {
        let program_files = env::var_os("ProgramFiles")
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
            .unwrap_or_else(|| PathBuf::from(r"C:\Program Files"));
        let tray = program_files.join("Riot Vanguard/vgtray.exe");
        if tray.is_file() {
            Command::new(tray)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()?;
        }
        Ok("Vanguard started".into())
    } else {
        if let Ok(processes) = process_snapshot_with_paths_matching(&["vgtray.exe"]) {
            for (_, pid, _, _) in processes.iter().filter(|(image, _, path, _)| {
                image.eq_ignore_ascii_case("vgtray.exe")
                    && path.components().any(|c| {
                        c.as_os_str()
                            .to_str()
                            .is_some_and(|t| t.eq_ignore_ascii_case("Riot Vanguard"))
                    })
            }) {
                let _ = system_command("taskkill.exe")
                    .args(["/F", "/PID", &pid.to_string()])
                    .output();
            }
        }
        Ok("Vanguard stopped".into())
    }
}

#[cfg(test)]
#[path = "session_tests.rs"]
mod tests;
