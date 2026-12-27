//! Deletes the files of Halfop.

use std::fs;
use std::io::{self, ErrorKind};
use std::path::Path;

use crate::run::Paths;

/// Deletes everything that Halfop has written, and returns what stays with the reason.
///
/// The folders go only if they are empty then, because the user can have files of their own there.
pub fn delete(paths: &Paths) -> Vec<String> {
    let mut problems = Vec::new();
    let mut note = |path: &Path, result: io::Result<()>| match result {
        Err(error) if error.kind() != ErrorKind::NotFound => {
            problems.push(format!("{} is still there: {error}", path.display()));
        }
        _ => {}
    };
    // The state of the window, with drafts and the last chat.
    let window = paths.good_settings.with_file_name("window.json");
    for file in [&paths.history, &paths.settings, &paths.good_settings, &window] {
        let (Some(folder), Some(name)) = (file.parent(), file.file_stem()) else { continue };
        // Damaged copies of the history and files of the database have the same start, such as "history.db-wal".
        let start = format!("{}.", name.to_string_lossy());
        for entry in fs::read_dir(folder).into_iter().flatten().flatten() {
            if entry.file_name().to_string_lossy().starts_with(&start) {
                note(&entry.path(), fs::remove_file(entry.path()));
            }
        }
    }
    for folder in [&paths.reports(), &paths.lists] {
        note(folder, fs::remove_dir_all(folder));
    }
    for file in [&paths.history, &paths.settings, &paths.good_settings, &paths.lists] {
        // It fails if something else is there, which then stays.
        let _ = file.parent().map(fs::remove_dir);
    }
    problems
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_files_go_except_those_of_the_user() {
        let folder = tempfile::tempdir().unwrap();
        let (data, config, state) =
            (folder.path().join("data"), folder.path().join("config"), folder.path().join("state"));
        let paths = Paths {
            socket: folder.path().join("socket"),
            history: data.join("history.db"),
            settings: config.join("settings.toml"),
            good_settings: state.join("settings.toml"),
            lists: folder.path().join("cache/channels"),
        };
        for path in [&data, &config, &state, &paths.reports(), &paths.lists] {
            fs::create_dir_all(path).unwrap();
        }
        for file in ["history.db", "history.db-wal", "history.damaged-2026-12-27.db", "notes.txt"] {
            fs::write(data.join(file), "").unwrap();
        }
        fs::write(&paths.settings, "").unwrap();
        fs::write(&paths.good_settings, "").unwrap();
        fs::write(paths.reports().join("1.txt"), "").unwrap();
        fs::write(state.join("window.json"), "").unwrap();
        fs::write(paths.lists.join("irc.test.list"), "").unwrap();

        assert_eq!(delete(&paths), [""; 0]);
        let left: Vec<_> =
            fs::read_dir(&data).unwrap().map(|entry| entry.unwrap().file_name()).collect();
        assert_eq!(left, ["notes.txt"]);
        assert!(!config.exists() && !state.exists() && !folder.path().join("cache").exists());
        assert_eq!(delete(&paths), [""; 0], "nothing is there any more");
    }
}
