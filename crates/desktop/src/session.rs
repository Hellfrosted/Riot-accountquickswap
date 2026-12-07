use crate::{
    file_change::{FileChange, apply_changes, exists_as, recover_orphans},
    preferences,
    storage::{contained_path, reject_reparse_point},
    store::{Patchline, Profile, Store, invalid},
};
pub use riot_processes::{
    authenticode_signer_contains, process_snapshot_matching, process_snapshot_with_paths_matching,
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

/// Clients and lobbies the switcher may close. Actual games are never killed:
/// a switch attempted mid-match is refused instead (see GAME_PROCESSES).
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
        // Electron-based hosts can pass these to us; Riot's Electron UI needs
        // normal app mode, and inherited NODE_* hooks must not reach it either.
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

    /// Save the live session into `directory`. Token files are strict — any
    /// failure aborts before publication. Game settings are best-effort: a
    /// settings-format drift must never wedge account switching, so those
    /// failures come back as warnings instead.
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
            // Undo any publication a crash interrupted here before reading or
            // replacing these files (parents are few; scan each once).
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

/// The install directory is writable by every local user on a default Riot
/// install, and discovery trusts paths from a JSON file in that same ACL
/// domain. A filename check is therefore not authentication: refuse to run
/// anything that is not a validly Riot-signed executable.
fn verify_riot_signature(executable: &Path) -> io::Result<()> {
    // Direct WinVerifyTrust instead of spawning PowerShell per launch
    // (~0.5s). Any doubt (bad chain, revocation, wrong signer) refuses.
    if !authenticode_signer_contains(executable, "Riot Games") {
        return Err(invalid(
            "RiotClientServices.exe is not signed by Riot Games, so it was not started. \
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
    trusted_owner: Option<String>,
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

// The same lifecycle and filesystem code runs with fake process calls in tests.
fn change_with(
    client: &RiotClient,
    store: &mut Store,
    next: Option<Profile>,
    trusted_owner: Option<String>,
    presence: &Mutex<Option<crate::presence::Proxy>>,
    cancel: &AtomicBool,
    progress: impl Fn(&'static str),
) -> io::Result<(Option<String>, Vec<String>)> {
    let saved_owner = store.app().last_running_profile.as_str();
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
    // A previous run may have died mid-publication: put the pre-switch files
    // back before anything reads the live session as a source of truth.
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
        // Cancellation is only honored before restoration begins; afterwards
        // the switch must finish or the live files stay a hybrid.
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
                let (profile, directory) = previous_profile
                    .as_ref()
                    .zip(previous.as_deref())
                    .ok_or_else(|| invalid("Missing current session folder."))?;
                warnings.extend(client.capture(store, profile, directory)?);
            }
            Stage::ClearOwner => store.set_owner("")?,
            Stage::RestoreNext => {
                restore_started = true;
                progress("Restoring the selected session…");
                let directory = next_directory
                    .as_deref()
                    .ok_or_else(|| invalid("Missing next session folder."))?;
                warnings.extend(client.session_files(directory, true)?);
                if let Some(profile) = &next {
                    if let Some(league) = client.league_for(store, profile)
                        && let Err(error) =
                            crate::preferences::deploy_league(store, &league, profile)
                    {
                        warnings.push(format!("League settings were not applied. {error}"));
                    }
                    if let Err(error) =
                        crate::preferences::deploy_riot(store, &client.local, profile)
                    {
                        warnings.push(format!("Riot settings were not applied. {error}"));
                    }
                }
                if let Err(error) = crate::game_settings::deploy(store, &client.local) {
                    warnings.push(format!("Game settings were not applied. {error}"));
                }
                if store.app().appear_offline {
                    incoming_proxy = Some(crate::presence::Proxy::start()?);
                }
            }
            Stage::RecordOwner => {
                let profile = next
                    .as_ref()
                    .ok_or_else(|| invalid("Missing next profile."))?;
                store.set_owner(&profile.profile_name)?;
            }
            Stage::Launch => {
                progress("Launching Riot Client…");
                let profile = next
                    .as_ref()
                    .ok_or_else(|| invalid("Missing next profile."))?;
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
        stage = after_success(stage, previous.is_some(), next.is_some());
    }
}

// There is deliberately no exit-time capture here: refreshing the saved
// session happens only inside the lifecycle machine (SavePrevious, after the
// processes stop and the live account is the trusted one). Closing the
// switcher while Riot keeps running leaves the last switched-in snapshot
// untouched rather than capturing a live, possibly manual-swapped session
// through a side door.

/// A process only counts as a Riot process when its executable actually lives
/// under a "Riot Games" folder — a renamed binary must neither be killed nor
/// block switching.
fn under_riot_games(path: &Path) -> bool {
    path.components().any(|component| {
        component
            .as_os_str()
            .to_str()
            .is_some_and(|text| text.eq_ignore_ascii_case("Riot Games"))
    })
}

fn riot_targets(processes: &[(String, u32, PathBuf, u32)], images: &[&str]) -> Vec<(String, u32)> {
    processes
        .iter()
        .filter(|(image, _, path, _)| {
            images.iter().any(|name| image.eq_ignore_ascii_case(name)) && under_riot_games(path)
        })
        .map(|(image, pid, _, _)| (image.clone(), *pid))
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
    // Graceful first (WM_CLOSE via taskkill without /F); survivors are
    // force-killed by PID in confirm_shutdown. The grace window polls instead
    // of sleeping blind: a client that exits at once lets the switch proceed
    // immediately, while one that is still closing keeps the full grace
    // before any force-kill is considered.
    let mut closing = Vec::new();
    for (_, pid) in riot_targets(&processes, PROCESSES) {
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
                // Two path-validated clean snapshots: the same evidence the
                // confirmation below would collect, without re-polling.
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
            let pids: Vec<u32> = targets.iter().map(|(_, pid, _)| *pid).collect();
            wait_processes_exited(&pids, timeout)
        },
    )
}

fn kill_process_trees(targets: &[(String, u32, u32)]) -> io::Result<()> {
    // Direct termination avoids a taskkill process spawn per PID. Access can
    // still be denied (an elevated client), so keep taskkill as the fallback;
    // the caller verifies the result with another snapshot either way.
    // Descendants come from the same snapshot's parent links (children
    // before parents); a namesake survivor is retried by the caller loop.
    let mut children: std::collections::HashMap<u32, Vec<u32>> = std::collections::HashMap::new();
    for (_, pid, parent) in targets {
        children.entry(*parent).or_default().push(*pid);
    }
    let mut order = Vec::with_capacity(targets.len());
    let mut stack: Vec<u32> = targets.iter().map(|(_, pid, _)| *pid).collect();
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
    for (_, pid, _) in targets {
        // A process can exit between the snapshot and taskkill. The caller
        // verifies the actual result with another snapshot rather than
        // trusting the command's status.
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
    kill: impl Fn(&[(String, u32, u32)]) -> io::Result<()>,
    wait_killed: impl Fn(&[(String, u32, u32)], Duration) -> bool,
) -> io::Result<()> {
    const CONFIRM_INTERVAL: Duration = Duration::from_millis(25);
    const FAST_CONFIRM_INTERVAL: Duration = Duration::from_millis(5);
    const RETRY_INTERVAL: Duration = Duration::from_millis(250);
    let started = Instant::now();
    let deadline = started + Duration::from_secs(6);
    let mut clear = false;
    // Set when the wait after a kill saw every targeted PID exit: the next
    // clean snapshot then suffices on its own (the handle wait already
    // proved those PIDs gone; the snapshot covers a same-image respawn).
    let mut waited = false;
    let mut next_kill = Instant::now();
    while Instant::now() < deadline {
        let processes = snapshot()?;
        let running: Vec<(String, u32, u32)> = processes
            .iter()
            .filter(|(image, _, path, _)| {
                images.iter().any(|name| image.eq_ignore_ascii_case(name)) && validate_path(path)
            })
            .map(|(image, pid, _, parent)| (image.clone(), *pid, *parent))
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
        // Exits land within the first second after a kill; poll fast then,
        // and ease off to the cheaper cadence for a lingering process.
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
    // Purging while Riot is writing logs invites torn files and half-deleted
    // crash bundles; refuse until the client is closed.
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
    let mb = bytes as f64 / (1024.0 * 1024.0);
    Ok(format!(
        "Removed {count} log files · {mb:.1} MiB freed · {skipped} skipped"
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
