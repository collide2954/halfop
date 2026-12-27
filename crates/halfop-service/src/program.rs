//! The files of the two programs.

use std::io;
use std::os::unix::fs::MetadataExt as _;
use std::path::PathBuf;

/// A program at its start. An update puts another file in its place.
#[derive(Debug)]
pub struct Program {
    path: PathBuf,
    file: (u64, u64),
}

impl Program {
    /// The program that runs, or nothing if the system does not tell its file.
    pub fn running() -> Option<Self> {
        std::env::current_exe().and_then(Self::new).ok()
    }

    pub fn new(path: PathBuf) -> io::Result<Self> {
        let file = std::fs::metadata(&path)?;
        Ok(Self { path, file: (file.dev(), file.ino()) })
    }

    /// The program of the window, which is beside this one or where an installation puts it.
    pub fn window(&self) -> PathBuf {
        let beside = self.path.with_file_name("halfop");
        if beside.is_file() { beside } else { installed_window() }
    }

    /// Whether another file has the place of the program. After a removal, there is nothing to start instead.
    pub fn is_replaced(&self) -> bool {
        std::fs::metadata(&self.path).is_ok_and(|file| (file.dev(), file.ino()) != self.file)
    }
}

pub fn installed_window() -> PathBuf {
    PathBuf::from("/usr/bin/halfop")
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::Path;

    use super::*;

    #[test]
    fn an_update_is_noticed_and_a_removal_is_not_one() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("program");
        fs::write(&path, "old").unwrap();
        let program = Program::new(path.clone()).unwrap();
        assert!(!program.is_replaced());
        fs::write(folder.path().join("new"), "new").unwrap();
        fs::rename(folder.path().join("new"), &path).unwrap();
        assert!(program.is_replaced());
        fs::remove_file(&path).unwrap();
        assert!(!program.is_replaced());
    }

    #[test]
    fn the_window_is_beside_the_program_or_installed() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("halfop-service");
        fs::write(&path, "").unwrap();
        let program = Program::new(path).unwrap();
        assert_eq!(program.window(), Path::new("/usr/bin/halfop"));
        let beside = folder.path().join("halfop");
        fs::write(&beside, "").unwrap();
        assert_eq!(program.window(), beside);
    }
}
