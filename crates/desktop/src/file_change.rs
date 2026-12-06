use riot_storage::reject_reparse_point;
use std::{
    fs,
    io::{self, ErrorKind},
    path::{Path, PathBuf},
};
use tempfile::TempDir;

const STAGING_PREFIX: &str = ".riot-switcher-session-";
const DEST_MARKER: &str = ".riot-switcher-dest";
const MAX_DEPTH: usize = 32;

pub struct FileChange {
    destination: PathBuf,
    staging: TempDir,
    present: bool,
    had_original: bool,
    installed: bool,
}

impl FileChange {
    pub fn stage(
        source: &Path,
        destination: PathBuf,
        present: bool,
        directory: bool,
    ) -> io::Result<Option<Self>> {
        if !present && !exists_as(&destination, directory)? {
            return Ok(None);
        }
        let parent = destination
            .parent()
            .ok_or_else(|| invalid("Session file has no parent folder."))?;
        fs::create_dir_all(parent)?;
        let staging = tempfile::Builder::new()
            .prefix(STAGING_PREFIX)
            .tempdir_in(parent)?;
        // Name the destination inside the staging dir so a later run can undo
        // an interrupted publication (see recover_orphans) instead of leaving
        // the only copy of the previous file stranded in a temp folder.
        if let Some(name) = destination.file_name().and_then(|name| name.to_str()) {
            fs::write(staging.path().join(DEST_MARKER), name)?;
        }
        if present {
            copy(source, &staging.path().join("incoming"), directory)?;
        }
        Ok(Some(Self {
            destination,
            staging,
            present,
            had_original: false,
            installed: false,
        }))
    }

    fn apply(&mut self) -> io::Result<()> {
        let backup = self.staging.path().join("previous");
        match fs::rename(&self.destination, &backup) {
            Ok(()) => self.had_original = true,
            Err(error) if error.kind() == ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
        if self.present {
            fs::rename(self.staging.path().join("incoming"), &self.destination)?;
            self.installed = true;
        }
        Ok(())
    }

    fn rollback(&mut self) -> io::Result<()> {
        if self.installed {
            fs::rename(&self.destination, self.staging.path().join("incoming"))?;
        }
        if self.had_original {
            fs::rename(self.staging.path().join("previous"), &self.destination)?;
        }
        Ok(())
    }
}

pub fn apply_changes(changes: &mut [FileChange]) -> io::Result<()> {
    for index in 0..changes.len() {
        if let Err(error) = changes[index].apply() {
            let mut rollback_errors = Vec::new();
            for change in changes[..=index].iter_mut().rev() {
                if let Err(rollback) = change.rollback() {
                    change.staging.disable_cleanup(true);
                    rollback_errors
                        .push(format!("{} ({rollback})", change.staging.path().display()));
                }
            }
            if rollback_errors.is_empty() {
                return Err(error);
            }
            return Err(io::Error::new(
                error.kind(),
                format!(
                    "{error}. Recovery files remain in {}",
                    rollback_errors.join(", "),
                ),
            ));
        }
    }
    Ok(())
}

/// Undo publications interrupted by a crash. For each orphaned staging dir in
/// `parent`: when the destination is missing but its `previous` copy survives,
/// rename it back; in every other case the destination already holds the
/// intended bytes and the staging copies are discarded. Best-effort per
/// directory — an unreadable orphan never blocks the caller. Returns how many
/// orphans were cleaned up.
pub fn recover_orphans(parent: &Path) -> usize {
    let Ok(entries) = fs::read_dir(parent) else {
        return 0;
    };
    let mut recovered = 0;
    for entry in entries.flatten() {
        let staging = entry.path();
        if !entry
            .file_name()
            .to_str()
            .is_some_and(|name| name.starts_with(STAGING_PREFIX))
            || !staging.is_dir()
        {
            continue;
        }
        let Ok(name) = fs::read_to_string(staging.join(DEST_MARKER)) else {
            continue; // Pre-marker orphan: destination unknown, leave it alone.
        };
        let destination = parent.join(name.trim());
        let previous = staging.join("previous");
        if !destination.exists() && previous.exists() {
            let _ = fs::rename(&previous, &destination);
        }
        if fs::remove_dir_all(&staging).is_ok() {
            recovered += 1;
        }
    }
    recovered
}

pub fn exists_as(path: &Path, directory: bool) -> io::Result<bool> {
    reject_reparse_point(path)?;
    match fs::metadata(path) {
        Ok(metadata) if (directory && metadata.is_dir()) || (!directory && metadata.is_file()) => {
            Ok(true)
        }
        Ok(_) => Err(invalid("Unexpected Riot session file type.")),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error),
    }
}

fn copy(source: &Path, destination: &Path, directory: bool) -> io::Result<()> {
    copy_at(source, destination, directory, 0)
}

fn copy_at(source: &Path, destination: &Path, directory: bool, depth: usize) -> io::Result<()> {
    if depth > MAX_DEPTH {
        return Err(invalid("Session folder is nested too deeply."));
    }
    reject_reparse_point(source)?;
    if !directory {
        let before = fs::metadata(source)?;
        let mut input = fs::File::open(source)?;
        let mut output = fs::File::create_new(destination)?;
        let copied = io::copy(&mut input, &mut output)?;
        output.sync_all()?;
        drop(output);
        drop(input);
        // A capture of a live, still-mutating file must never replace the last
        // known-good snapshot: refuse when the source changed or shrank under us.
        let after = fs::metadata(source)?;
        if copied != before.len()
            || after.len() != before.len()
            || after.modified().ok() != before.modified().ok()
        {
            return Err(invalid(
                "A Riot file changed while it was being saved. Nothing was overwritten.",
            ));
        }
        return Ok(());
    }
    fs::create_dir(destination)?;
    copy_contents_at(source, destination, depth)
}

pub fn copy_contents(source: &Path, destination: &Path) -> io::Result<()> {
    copy_contents_at(source, destination, 0)
}

fn copy_contents_at(source: &Path, destination: &Path, depth: usize) -> io::Result<()> {
    reject_reparse_point(source)?;
    reject_reparse_point(destination)?;
    for entry in fs::read_dir(source)? {
        let entry = entry?;
        let kind = entry.file_type()?;
        if !kind.is_file() && !kind.is_dir() {
            return Err(invalid("Unexpected file in the Riot Sessions folder."));
        }
        copy_at(
            &entry.path(),
            &destination.join(entry.file_name()),
            kind.is_dir(),
            depth + 1,
        )?;
    }
    Ok(())
}

fn invalid(message: &'static str) -> io::Error {
    io::Error::new(ErrorKind::InvalidData, message)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn failed_second_publication_restores_both_destinations() -> io::Result<()> {
        let root = tempfile::tempdir()?;
        let source = root.path().join("source");
        let first = root.path().join("first");
        let second = root.path().join("second");
        fs::write(&source, b"new")?;
        fs::write(&first, b"first original")?;
        fs::write(&second, b"second original")?;
        let mut changes = [
            FileChange::stage(&source, first.clone(), true, false)?.unwrap(),
            FileChange::stage(&source, second.clone(), true, false)?.unwrap(),
        ];
        fs::remove_file(changes[1].staging.path().join("incoming"))?;
        assert!(apply_changes(&mut changes).is_err());
        assert_eq!(fs::read(first)?, b"first original");
        assert_eq!(fs::read(second)?, b"second original");
        Ok(())
    }

    #[test]
    fn orphan_recovery_restores_the_previous_file() -> io::Result<()> {
        let root = tempfile::tempdir()?;
        let source = root.path().join("source");
        let destination = root.path().join("dest");
        fs::write(&source, b"new")?;
        fs::write(&destination, b"original")?;
        let mut change = FileChange::stage(&source, destination.clone(), true, false)?.unwrap();
        // Die after the destination was renamed aside, before the new copy lands.
        fs::rename(&destination, change.staging.path().join("previous"))?;
        change.staging.disable_cleanup(true);
        drop(change);
        assert_eq!(recover_orphans(root.path()), 1);
        assert_eq!(fs::read(destination)?, b"original");
        Ok(())
    }
}
