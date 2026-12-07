use super::*;
use riot_processes::process_snapshot;
use serde_json::json;
use tempfile::TempDir;

const SESSION: &str = "RiotGamesPrivateSettings.yaml";
const LIVE: &str = "Riot Games/Riot Client/Data/RiotGamesPrivateSettings.yaml";

struct Fixture {
    store: Store,
    client: RiotClient,
    next: Profile,
    saved_previous: PathBuf,
    _temp: TempDir,
}

impl Fixture {
    fn new() -> io::Result<Self> {
        let temp = tempfile::tempdir()?;
        let root = temp.path();
        let mut store = Store::open(root.join("store"))?;
        for name in ["Previous", "Next"] {
            let mut profile = Profile::empty();
            profile.profile_name = name.into();
            profile.use_pbe = Some(name == "Next");
            store.save_profile(None, profile)?;
        }
        store.set_config(OWNER_KEY, json!("Previous"))?;
        store.set_config("UsePbe", json!(false))?;
        let saved_previous = store.profile_directory(&store.profiles()[0].directory_name)?;
        let next = store.profiles()[1].clone();
        let saved_next = store.profile_directory(&next.directory_name)?;
        fs::write(saved_previous.join(SESSION), b"old snapshot")?;
        fs::write(
            saved_previous.join("client.settings.yaml"),
            b"keep if absent",
        )?;
        fs::write(saved_next.join(SESSION), b"next snapshot")?;
        for (directory, token) in [
            (&saved_previous, b"previous token" as &[u8]),
            (&saved_next, b"next token"),
        ] {
            fs::create_dir(directory.join("Sessions"))?;
            fs::write(directory.join("Sessions/token"), token)?;
        }

        let client = RiotClient {
            install: root.join("install"),
            local: root.join("local"),
            league: |_, _| None,
            stop: || Ok(()),
            launch: |_, _, _| Ok(()),
        };
        let live = client.local.join(LIVE);
        fs::create_dir_all(live.parent().unwrap())?;
        fs::write(live, b"running session")?;
        let live_sessions = client.local.join("Riot Games/Riot Client/Data/Sessions");
        fs::create_dir_all(&live_sessions)?;
        fs::write(live_sessions.join("token"), b"running token")?;
        fs::create_dir_all(client.install.join("Config"))?;
        fs::write(client.install.join("Config/client.config.yaml"), b"stale")?;
        Ok(Self {
            store,
            client,
            next,
            saved_previous,
            _temp: temp,
        })
    }

    fn switch(&mut self, trusted: Option<&str>) -> io::Result<Option<String>> {
        change_with(
            &self.client,
            &mut self.store,
            Some(self.next.clone()),
            trusted.map(str::to_owned),
            &Mutex::new(None),
            &AtomicBool::new(false),
            |_| {},
        )
        .map(|(owner, _warnings)| owner)
    }
}

#[test]
fn native_snapshot_includes_our_process() -> io::Result<()> {
    let executable = env::current_exe()?;
    let name = executable
        .file_name()
        .ok_or_else(|| invalid("Missing executable name."))?
        .to_string_lossy();
    assert!(
        process_snapshot()?.iter().any(|(image, pid)| {
            *pid == std::process::id() && image.eq_ignore_ascii_case(&name)
        })
    );
    Ok(())
}

#[test]
#[ignore = "launches and stops a disposable Windows process to time switching"]
fn benchmark_switch() -> io::Result<()> {
    fn baseline_stop(image: &str) -> io::Result<()> {
        let _ = system_command("taskkill.exe")
            .args(["/F", "/T", "/IM", image])
            .output()?;
        let deadline = Instant::now() + Duration::from_secs(6);
        let mut clear = false;
        while Instant::now() < deadline {
            let now_clear = !process_snapshot()?
                .iter()
                .any(|(running, _)| running.eq_ignore_ascii_case(image));
            if clear && now_clear {
                return Ok(());
            }
            clear = now_clear;
            thread::sleep(Duration::from_millis(250));
        }
        Err(invalid("Baseline did not confirm shutdown."))
    }
    fn fixture_image() -> String {
        format!("RS_perf_{}.exe", std::process::id())
    }
    for run in 0..20 {
        for mode in [run % 2, 1 - run % 2] {
            let mut fixture = Fixture::new()?;
            fixture.client.stop = if mode == 0 {
                || baseline_stop(&fixture_image())
            } else {
                || {
                    confirm_shutdown(
                        &[&fixture_image()],
                        || {
                            let image = fixture_image();
                            process_snapshot_with_paths_matching(&[&image])
                        },
                        |_| true,
                        kill_process_trees,
                        |targets, timeout| {
                            let pids: Vec<u32> = targets.iter().map(|(_, pid, _)| *pid).collect();
                            wait_processes_exited(&pids, timeout)
                        },
                    )
                }
            };
            let exe = fixture._temp.path().join(fixture_image());
            fs::copy(system_command("ping.exe").get_program(), &exe)?;
            let mut child = Command::new(&exe)
                .args(["-t", "127.0.0.1"])
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .creation_flags(CREATE_NO_WINDOW)
                .spawn()?;
            // Keep child startup outside the switch measurement.
            thread::sleep(Duration::from_millis(100));
            let start = Instant::now();
            let result = fixture.switch(Some("Previous"));
            let elapsed_ms = start.elapsed().as_secs_f64() * 1000.0;
            let stopped = child.try_wait();
            let _ = child.kill();
            let _ = child.wait();
            assert!(
                stopped?.is_some(),
                "fixture process should already be stopped"
            );
            let owner = result.unwrap_or_else(|error| panic!("run {run}, mode {mode}: {error}"));
            assert_eq!(owner.as_deref(), Some("Next"));
            assert_eq!(
                fs::read(fixture.saved_previous.join(SESSION))?,
                b"running session"
            );
            assert_eq!(fs::read(fixture.client.local.join(LIVE))?, b"next snapshot");
            println!("switch,{run},{mode},{elapsed_ms:.3}");
        }
    }
    Ok(())
}

#[test]
fn clean_shutdown_does_not_spawn_taskkill() -> io::Result<()> {
    confirm_shutdown(
        &["fixture.exe"],
        || Ok(vec![("unrelated.exe".into(), 1, PathBuf::new(), 0)]),
        |_| true,
        |_| panic!("nothing to stop"),
        |_, _| false,
    )
}

#[test]
fn shutdown_retries_when_a_process_reappears_between_clean_samples() -> io::Result<()> {
    let scans = std::cell::Cell::new(0);
    let kills = std::cell::Cell::new(0);
    confirm_shutdown(
        &["fixture.exe", "not-running.exe"],
        || {
            let scan = scans.get();
            scans.set(scan + 1);
            if scan == 1 || (scan >= 3 && kills.get() < 2) {
                Ok(vec![("Fixture.EXE".into(), 1, PathBuf::new(), 0)])
            } else {
                Ok(Vec::new())
            }
        },
        |_| true,
        |running| {
            let names: Vec<String> = running
                .iter()
                .map(|(name, _, _)| name.to_ascii_lowercase())
                .collect();
            assert_eq!(names, ["fixture.exe"]);
            kills.set(kills.get() + 1);
            Ok(())
        },
        |_, _| false,
    )?;
    assert_eq!(kills.get(), 2);
    Ok(())
}

#[test]
fn same_named_process_outside_a_riot_folder_is_not_a_target() {
    let processes = vec![
        (
            "LeagueClient.exe".into(),
            7,
            PathBuf::from(r"C:\Temp\LeagueClient.exe"),
            0,
        ),
        (
            "LeagueClient.exe".into(),
            9,
            PathBuf::from(r"C:\Riot Games\League of Legends\LeagueClient.exe"),
            0,
        ),
    ];
    assert_eq!(
        riot_targets(&processes, PROCESSES),
        [("LeagueClient.exe".to_owned(), 9)]
    );
}

#[test]
fn trusted_switch_saves_previous_and_restores_next_before_launch() -> io::Result<()> {
    let mut fixture = Fixture::new()?;
    fixture.client.launch = |client, patchline, _| {
        assert!(
            patchline.is_pbe(),
            "explicit PBE must override the global Live default"
        );
        assert_eq!(fs::read(client.local.join(LIVE))?, b"next snapshot");
        let root = client.install.parent().unwrap();
        let config = fs::read(root.join("store/data/configs.json"))?;
        let config: serde_json::Value = serde_json::from_slice(&config)?;
        assert_eq!(config[OWNER_KEY], "Next");
        fs::File::create_new(client.install.join("launched"))?;
        Ok(())
    };
    assert_eq!(fixture.switch(Some("Previous"))?.as_deref(), Some("Next"));
    assert!(fixture.client.install.join("launched").is_file());
    assert_eq!(
        fs::read(fixture.saved_previous.join(SESSION))?,
        b"running session"
    );
    assert_eq!(
        fs::read(fixture.saved_previous.join("Sessions/token"))?,
        b"running token",
        "the Sessions token store must be captured"
    );
    assert_eq!(
        fs::read(
            fixture
                .client
                .local
                .join("Riot Games/Riot Client/Data/Sessions/token")
        )?,
        b"next token",
        "the Sessions token store must be restored"
    );
    assert_eq!(
        fs::read(fixture.saved_previous.join("client.settings.yaml"))?,
        b"keep if absent"
    );
    assert!(
        !fixture
            .client
            .install
            .join("Config/client.config.yaml")
            .try_exists()?
    );
    Ok(())
}

#[test]
fn recovered_owner_does_not_authorize_capture() -> io::Result<()> {
    let mut fixture = Fixture::new()?;
    assert_eq!(fixture.switch(None)?.as_deref(), Some("Next"));
    assert_eq!(
        fs::read(fixture.saved_previous.join(SESSION))?,
        b"old snapshot"
    );
    Ok(())
}

#[test]
fn failed_stop_keeps_owner_and_files_untouched() -> io::Result<()> {
    let mut fixture = Fixture::new()?;
    fixture.client.stop = || Err(io::ErrorKind::TimedOut.into());
    fixture.client.launch = |_, _, _| panic!("must not launch after failed stop");
    assert_eq!(
        fixture.switch(Some("Previous")).unwrap_err().kind(),
        io::ErrorKind::TimedOut
    );
    assert_eq!(fixture.store.config(OWNER_KEY), "Previous");
    assert_eq!(
        fs::read(fixture.saved_previous.join(SESSION))?,
        b"old snapshot"
    );
    assert_eq!(
        fs::read(fixture.client.local.join(LIVE))?,
        b"running session"
    );
    Ok(())
}

#[test]
fn failed_restore_does_not_record_owner_or_launch() -> io::Result<()> {
    let mut fixture = Fixture::new()?;
    let path = fixture
        .store
        .profile_directory(&fixture.next.directory_name)?
        .join(SESSION);
    fs::remove_file(&path)?;
    fs::create_dir(&path)?;
    fixture.client.launch = |_, _, _| panic!("must not launch after failed restore");
    assert_eq!(
        fixture.switch(None).unwrap_err().kind(),
        io::ErrorKind::InvalidData
    );
    assert_eq!(fixture.store.config(OWNER_KEY), "");
    assert_eq!(
        fs::read(fixture.client.local.join(LIVE))?,
        b"running session"
    );
    Ok(())
}

#[test]
fn failed_launch_clears_owner_without_recapturing_session() -> io::Result<()> {
    let mut fixture = Fixture::new()?;
    fixture.client.launch = |client, _, _| {
        fs::write(client.local.join(LIVE), b"changed during launch")?;
        Err(io::ErrorKind::PermissionDenied.into())
    };
    assert_eq!(
        fixture.switch(None).unwrap_err().kind(),
        io::ErrorKind::PermissionDenied
    );
    assert_eq!(fixture.store.config(OWNER_KEY), "");
    let saved_next = fixture
        .store
        .profile_directory(&fixture.next.directory_name)?;
    assert_eq!(fs::read(saved_next.join(SESSION))?, b"next snapshot");
    Ok(())
}
