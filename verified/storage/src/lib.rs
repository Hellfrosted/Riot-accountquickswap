use riot_verified_core::{choose_slot, paths::is_relative_path, safe_component};
use std::{
    collections::HashSet,
    fs,
    io::{self, ErrorKind},
    os::windows::fs::MetadataExt,
    path::{Path, PathBuf},
};

const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;

/// Checks lexical structure before joining and rejects reparse points on existing descendants.
/// The caller supplies a trusted, absolute root and serializes writes.
pub fn contained_path(root: &Path, relative: &str, nested: bool) -> io::Result<PathBuf> {
    if !root.is_absolute() || !is_relative_path(relative.as_bytes(), nested) {
        return Err(invalid_path("invalid relative path"));
    }

    reject_reparse_point(root)?;
    let mut path = root.to_path_buf();
    for component in relative.split(['/', '\\']) {
        if is_device_name(component) {
            return Err(invalid_path("Windows device name"));
        }
        path.push(component);
        reject_reparse_point(&path)?;
    }
    Ok(path)
}

pub fn reject_reparse_point(path: &Path) -> io::Result<()> {
    match fs::symlink_metadata(path) {
        Ok(metadata) if metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 => {
            Err(invalid_path("reparse point in storage path"))
        }
        Ok(_) => Ok(()),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error),
    }
}

fn is_device_name(component: &str) -> bool {
    let stem = component
        .split('.')
        .next()
        .unwrap_or_default()
        .trim_end_matches(' ');
    let upper = stem.to_ascii_uppercase();
    if matches!(
        upper.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
    ) {
        return true;
    }
    matches!(
        upper
            .strip_prefix("COM")
            .or_else(|| upper.strip_prefix("LPT")),
        Some("0" | "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³")
    )
}

fn invalid_path(message: &'static str) -> io::Error {
    io::Error::new(ErrorKind::InvalidInput, message)
}

/// Uses the same naming rules for legacy and native callers. With `create`, an
/// exclusive directory creation must succeed before the name is returned.
pub fn allocate_profile_directory<'a>(
    name: &str,
    root: &Path,
    reserved: impl IntoIterator<Item = &'a str>,
    create: bool,
) -> io::Result<String> {
    if !root.is_absolute() {
        return Err(invalid_path("profile root must be absolute"));
    }
    reject_reparse_point(root)?;
    fs::create_dir_all(root)?;
    let stem: String = name
        .chars()
        .take(80)
        .map(|character| {
            if character.is_ascii_alphanumeric() {
                character.to_ascii_lowercase()
            } else {
                '_'
            }
        })
        .collect();
    let base = format!("profile_{stem}");
    let mut used: HashSet<String> = reserved.into_iter().map(str::to_ascii_lowercase).collect();
    for entry in fs::read_dir(root)? {
        if let Some(name) = entry?.file_name().to_str() {
            used.insert(name.to_ascii_lowercase());
        }
    }

    let count = used
        .len()
        .checked_add(1)
        .ok_or_else(|| invalid_path("too many reserved names"))?;
    let candidate_at = |slot| {
        if slot == 0 {
            base.clone()
        } else {
            format!("{base}_{}", slot + 1)
        }
    };
    let occupied = (0..count)
        .map(|slot| used.contains(&candidate_at(slot)))
        .collect();
    let slot = choose_slot(&occupied);
    if slot == count {
        return Err(invalid_path("no available profile directory"));
    }
    let candidate = candidate_at(slot);
    if !safe_component(&candidate.as_bytes().to_vec()) {
        return Err(invalid_path(
            "allocator produced an invalid profile directory",
        ));
    }
    if create {
        fs::create_dir(contained_path(root, &candidate, false)?)?;
    }
    Ok(candidate)
}
