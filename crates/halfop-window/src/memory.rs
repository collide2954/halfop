//! The state of the window that stays after a restart, such as folded lists.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::{fs, io};

use gtk::glib;
use serde::{Deserialize, Serialize};

#[derive(Debug, Default, Deserialize, Serialize)]
#[serde(default, rename_all = "kebab-case")]
pub struct Memory {
    #[serde(skip)]
    path: PathBuf,
    pub shows_members: bool,
    /// The networks whose chats are hidden.
    pub folded_networks: BTreeSet<String>,
    /// The roles whose members are hidden, in each channel.
    pub folded_roles: BTreeSet<String>,
}

impl Memory {
    pub fn of_user() -> Self {
        let given = std::env::var_os("XDG_STATE_HOME").map(PathBuf::from);
        let folder = given.filter(|path| path.is_absolute());
        let folder = folder.unwrap_or_else(|| glib::home_dir().join(".local/state"));
        Self::load(folder.join("halfop/window.json"))
    }

    /// Reads the file. Without a readable one, the window looks as at the first start.
    fn load(path: PathBuf) -> Self {
        let text = fs::read(&path).unwrap_or_default();
        Self { path, ..serde_json::from_slice(&text).unwrap_or_default() }
    }

    pub fn save(&self) -> io::Result<()> {
        fs::create_dir_all(self.path.parent().unwrap_or_else(|| Path::new("/")))?;
        fs::write(&self.path, serde_json::to_vec_pretty(self)?)
    }
}

/// Adds a name, or removes it if it is there.
pub fn toggle(names: &mut BTreeSet<String>, name: &str) {
    if !names.remove(name) {
        names.insert(name.to_owned());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_window_looks_the_same_after_a_restart() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("state").join("window.json");
        let mut memory = Memory::load(path.clone());
        assert!(!memory.shows_members && memory.folded_networks.is_empty());
        memory.shows_members = true;
        toggle(&mut memory.folded_networks, "Libera \"Chat\"");
        toggle(&mut memory.folded_networks, "OFTC");
        toggle(&mut memory.folded_roles, "voiced");
        toggle(&mut memory.folded_roles, "voiced");
        memory.save().unwrap();
        let memory = Memory::load(path.clone());
        assert!(memory.shows_members && memory.folded_roles.is_empty());
        assert!(memory.folded_networks.iter().eq(["Libera \"Chat\"", "OFTC"]));
        fs::write(&path, "{").unwrap();
        assert!(!Memory::load(path).shows_members, "a broken file is no problem");
    }
}
