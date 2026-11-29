use super::*;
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
            |_| {},
        )
    }
}

#[test]
fn trusted_switch_saves_previous_and_restores_next_before_launch() -> io::Result<()> {
    let mut fixture = Fixture::new()?;
    fixture.client.launch = |client, pbe, _| {
        assert!(pbe, "explicit PBE must override the global Live default");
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
