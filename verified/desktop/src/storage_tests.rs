use crate::store::{Profile, Store};
use riot_storage::{allocate_profile_directory, contained_path};
use std::{fs, io, process::Command};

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
        "could not create a junction: {:?}",
        status
    );
    // Unlink explicitly before either temporary directory is removed.
    let results = [
        contained_path(root, "junction", false),
        contained_path(root, "junction/child", true),
        contained_path(&junction, "child", false),
    ];
    fs::remove_dir(junction)?;
    for result in results {
        assert_eq!(
            result.unwrap_err().to_string(),
            "reparse point in storage path"
        );
    }
    Ok(())
}

#[test]
fn allocator_respects_disk_and_reserved_names() -> io::Result<()> {
    let temp = tempfile::tempdir()?;
    let root = temp.path();
    fs::write(root.join("PROFILE_A_B"), b"occupied by a file")?;
    let preview = allocate_profile_directory("A B", root, ["PROFILE_A_B_2"], false)?;
    assert_eq!(preview, "profile_a_b_3");
    assert!(!root.join(&preview).try_exists()?);
    let reserved = allocate_profile_directory("A B", root, ["PROFILE_A_B_2"], true)?;
    assert_eq!(reserved, preview);
    assert!(root.join(reserved).is_dir());
    assert_eq!(
        allocate_profile_directory("A B", root, ["PROFILE_A_B_2"], true)?,
        "profile_a_b_4"
    );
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
    assert_eq!(store.profiles()[0].profile_name, "After");
    assert_eq!(store.profiles()[0].directory_name, directory);
    assert!(!store.profiles()[0].is_pbe(true));
    assert_eq!(fs::read(saved)?, b"profile-owned data");
    Ok(())
}
