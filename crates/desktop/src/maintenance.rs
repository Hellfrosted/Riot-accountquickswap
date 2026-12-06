use crate::{preferences, session, store::Store};
use riot_storage::{contained_path, reject_reparse_point};
use std::{
    collections::HashSet,
    env, fs,
    io::{self, ErrorKind},
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

pub fn clean_logs(store: &Store) -> io::Result<String> {
    // Purging while Riot is writing logs invites torn files and half-deleted
    // crash bundles; refuse until the client is closed.
    if session::process_snapshot().is_ok_and(|processes| {
        processes
            .iter()
            .any(|(image, _)| image.eq_ignore_ascii_case("RiotClientServices.exe"))
    }) {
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
    if let Some(riot) = session::installation(store) {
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
    let status = session::system_command("sc.exe")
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
        if let Ok(processes) = session::process_snapshot_with_paths() {
            for (_, pid, _) in processes.iter().filter(|(image, _, path)| {
                image.eq_ignore_ascii_case("vgtray.exe")
                    && path.components().any(|c| {
                        c.as_os_str()
                            .to_str()
                            .is_some_and(|t| t.eq_ignore_ascii_case("Riot Vanguard"))
                    })
            }) {
                let _ = session::system_command("taskkill.exe")
                    .args(["/F", "/PID", &pid.to_string()])
                    .output();
            }
        }
        Ok("Vanguard stopped".into())
    }
}
