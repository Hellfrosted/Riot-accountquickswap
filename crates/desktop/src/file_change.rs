use riot_storage::reject_reparse_point;
use std::{
    fs,
    io::{self, ErrorKind},
    path::{Path, PathBuf},
};
use tempfile::TempDir;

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
            .prefix(".riot-switcher-session-")
            .tempdir_in(parent)?;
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
    reject_reparse_point(source)?;
    if !directory {
        let mut source = fs::File::open(source)?;
        let mut destination = fs::File::create_new(destination)?;
        io::copy(&mut source, &mut destination)?;
        destination.sync_all()?;
        return Ok(());
    }
    fs::create_dir(destination)?;
    copy_contents(source, destination)
}

pub fn copy_contents(source: &Path, destination: &Path) -> io::Result<()> {
    reject_reparse_point(source)?;
    reject_reparse_point(destination)?;
    for entry in fs::read_dir(source)? {
        let entry = entry?;
        let kind = entry.file_type()?;
        if !kind.is_file() && !kind.is_dir() {
            return Err(invalid("Unexpected file in the Riot Sessions folder."));
        }
        copy(
            &entry.path(),
            &destination.join(entry.file_name()),
            kind.is_dir(),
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
        assert_eq!(
            apply_changes(&mut changes).unwrap_err().kind(),
            ErrorKind::NotFound
        );
        assert_eq!(fs::read(first)?, b"first original");
        assert_eq!(fs::read(second)?, b"second original");
        Ok(())
    }
}
