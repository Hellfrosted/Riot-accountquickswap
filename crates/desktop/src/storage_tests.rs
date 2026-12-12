use crate::storage::{allocate_profile_directory, contained_path};
use crate::store::{Profile, Store, preferred_existing};
use std::{fs, io, os::windows::fs::OpenOptionsExt, process::Command};

#[test]
fn containment_checks_existing_windows_paths() -> io::Result<()> {
    let temp = tempfile::tempdir()?;
    let outside = tempfile::tempdir()?;
    let root = temp.path();
    assert_eq!(
        contained_path(root, "new/nested", true)?,
        root.join("new").join("nested")
    );
    assert!(!root.join("new").try_exists()?);
    for (path, nested) in [
        ("../escape", true),
        ("new/nested", false),
        ("NuL.txt", false),
    ] {
        assert_eq!(
            contained_path(root, path, nested).unwrap_err().kind(),
            io::ErrorKind::InvalidInput
        );
    }

    let junction = root.join("junction");
    let status = Command::new("cmd.exe")
        .args(["/D", "/C", "mklink", "/J"])
        .arg(&junction)
        .arg(outside.path())
        .output()?;
    assert!(
        status.status.success(),
        "could not create a junction: {status:?}"
    );
    let results = [
        contained_path(root, "junction", false),
        contained_path(root, "junction/child", true),
        contained_path(&junction, "child", false),
    ];
    fs::remove_dir(junction)?;
    for result in results {
        assert_eq!(result.unwrap_err().kind(), io::ErrorKind::InvalidInput);
    }
    Ok(())
}

#[test]
fn allocator_respects_disk_and_reserved_names() -> io::Result<()> {
    let temp = tempfile::tempdir()?;
    let root = temp.path();
    let occupied = "PROFILE_A_B";
    let reserved = "PROFILE_A_B_2";
    fs::write(root.join(occupied), b"occupied by a file")?;
    let first = allocate_profile_directory("A B", root, [reserved])?;
    let second = allocate_profile_directory("A B", root, [reserved])?;
    for name in [&first, &second] {
        assert!(!name.eq_ignore_ascii_case(occupied));
        assert!(!name.eq_ignore_ascii_case(reserved));
        assert!(root.join(name).is_dir());
    }
    assert!(!first.eq_ignore_ascii_case(&second));
    assert_eq!(fs::read(root.join(occupied))?, b"occupied by a file");
    Ok(())
}

#[test]
fn rename_preserves_profile_directory_and_patchline_after_reopen() -> io::Result<()> {
    let temp = tempfile::tempdir()?;
    let mut store = Store::open(temp.path().to_owned())?;
    let mut profile = Profile::empty();
    profile.profile_name = "Before".into();
    profile.use_pbe = Some(false);
    store.save_profile(None, profile)?;
    let mut profile = store.profiles()[0].clone();
    let directory = profile.directory_name.clone();
    let saved = store
        .profile_directory(&directory)?
        .join("client.config.yaml");
    fs::write(&saved, b"profile-owned data")?;
    profile.profile_name = "After".into();
    store.save_profile(Some(0), profile)?;
    drop(store);
    let store = Store::open(temp.path().to_owned())?;
    let reopened = &store.profiles()[0];
    assert_eq!(reopened.profile_name, "After");
    assert_eq!(reopened.directory_name, directory);
    assert!(!reopened.is_pbe(true));
    let session = store
        .profile_directory(&reopened.directory_name)?
        .join("client.config.yaml");
    assert_eq!(fs::read(session)?, b"profile-owned data");
    Ok(())
}

#[test]
fn second_store_on_the_same_root_is_refused() -> io::Result<()> {
    let temp = tempfile::tempdir()?;
    let first = Store::open(temp.path().to_owned())?;
    assert!(Store::open(temp.path().to_owned()).is_err());
    drop(first);
    assert!(Store::open(temp.path().to_owned()).is_ok());
    Ok(())
}

#[test]
fn preferred_existing_prefers_folder_with_data() -> io::Result<()> {
    let temp = tempfile::tempdir()?;
    let empty = temp.path().join("empty");
    let with_data = temp.path().join("with-data");
    let other = temp.path().join("other");
    fs::create_dir_all(&empty)?;
    fs::create_dir_all(&other)?;
    fs::create_dir_all(with_data.join("data"))?;
    fs::write(with_data.join("data").join("profiles_data.json"), b"{}")?;
    // Folder with data wins over an earlier merely-existing empty folder.
    assert_eq!(
        preferred_existing(&[empty.clone(), with_data.clone()]),
        Some(with_data)
    );
    // Neither has data: first existing wins.
    let expected = empty.clone();
    assert_eq!(preferred_existing(&[empty, other]), Some(expected));
    // None exist.
    assert_eq!(
        preferred_existing(&[
            temp.path().join("missing"),
            temp.path().join("also-missing")
        ]),
        None
    );
    Ok(())
}

#[test]
fn corrupt_profiles_file_is_quarantined_and_store_opens() -> io::Result<()> {
    let temp = tempfile::tempdir()?;
    let data = temp.path().join("data");
    fs::create_dir_all(&data)?;
    let profiles_file = data.join("profiles_data.json");
    fs::write(&profiles_file, b"not json")?;
    let mut store = Store::open(temp.path().to_owned())?;
    assert!(store.profiles().is_empty());
    assert!(store.quarantined_data_file());
    assert_eq!(store.load_warnings().len(), 1);
    assert!(
        store
            .load_warnings()
            .iter()
            .any(|warning| warning.contains("profiles_data.json.corrupt"))
    );
    assert!(data.join("profiles_data.json.corrupt").is_file());
    assert!(!profiles_file.exists());
    let mut profile = Profile::empty();
    profile.profile_name = "Recovered".into();
    store.save_profile(None, profile)?;
    assert_eq!(store.profiles().len(), 1);
    Ok(())
}

#[test]
fn activate_backup_reports_undeletable_old_folder_but_commits_new_profiles() -> io::Result<()> {
    let live_root = tempfile::tempdir()?;
    let mut live = Store::open(live_root.path().to_owned())?;
    let mut old = Profile::empty();
    old.profile_name = "Old".into();
    live.save_profile(None, old)?;
    let old_dir = live.profile_directory(&live.profiles()[0].directory_name.clone())?;
    let held_path = old_dir.join("held.txt");
    fs::write(&held_path, b"session")?;
    // No-share handle blocks remove_dir_all on Windows.
    let held = fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(&held_path)?;

    let candidate_root = tempfile::tempdir()?;
    let mut candidate = Store::open(candidate_root.path().to_owned())?;
    let mut new = Profile::empty();
    new.profile_name = "New".into();
    candidate.save_profile(None, new)?;

    let error = live.activate_backup(&candidate).unwrap_err();
    assert!(
        error.to_string().contains("could not be deleted"),
        "unexpected error: {error}"
    );
    assert_eq!(live.profiles().len(), 1);
    assert_eq!(live.profiles()[0].profile_name, "New");
    drop(held);
    Ok(())
}
