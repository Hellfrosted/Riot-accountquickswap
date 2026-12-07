use crate::storage::{allocate_profile_directory, contained_path};
use crate::store::{Profile, Store};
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
