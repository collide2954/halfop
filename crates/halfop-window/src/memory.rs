//! The state of the window that stays after a restart, such as folded lists.

use std::collections::BTreeSet;
use std::io::Write as _;
use std::os::unix::fs::OpenOptionsExt as _;
use std::path::{Path, PathBuf};
use std::{fs, io};

use gtk::glib;
use serde::{Deserialize, Serialize};

use crate::drafts::Drafts;
use crate::model::Place;

#[derive(Debug, Default, Deserialize, Serialize)]
#[serde(default, rename_all = "kebab-case")]
pub struct Memory {
    #[serde(skip)]
    path: PathBuf,
    pub shows_members: bool,
    /// The width of the list of chats, after the user has changed it.
    pub list_width: Option<f64>,
    /// The networks whose chats are hidden.
    pub folded_networks: BTreeSet<String>,
    /// The networks whose detached channels are visible.
    pub open_detached: BTreeSet<String>,
    /// The roles whose members are hidden, in each channel.
    pub folded_roles: BTreeSet<String>,
    pub drafts: Drafts,
    /// The chat that the window opens with.
    pub open: Option<Place>,
}

impl Memory {
    pub fn of_user() -> Self {
        let given = std::env::var_os("XDG_STATE_HOME").map(PathBuf::from);
        let folder = given.filter(|path| path.is_absolute());
        let folder = folder.unwrap_or_else(|| glib::home_dir().join(".local/state"));
        Self::load(folder.join("halfop/window.json"))
    }

    /// Reads the file. Without a readable one, the window looks as at the first start.
    pub fn load(path: PathBuf) -> Self {
        let text = fs::read(&path).unwrap_or_default();
        Self { path, ..serde_json::from_slice(&text).unwrap_or_default() }
    }

    /// Keeps what belongs to a network when it gets another name, and says whether there was something.
    pub fn rename_network(&mut self, old: &str, new: &str) -> bool {
        let mut is_known = self.drafts.rename(old, new);
        for names in [&mut self.folded_networks, &mut self.open_detached] {
            if names.remove(old) {
                names.insert(new.to_owned());
                is_known = true;
            }
        }
        let open = self.open.as_mut().filter(|place| place.network == old);
        let is_open = open.map(|place| new.clone_into(&mut place.network)).is_some();
        is_known || is_open
    }

    /// Takes note of the open chat, and says whether it is another one.
    pub fn set_open(&mut self, place: Option<&Place>) -> bool {
        let is_new = self.open.as_ref() != place;
        if is_new {
            self.open = place.cloned();
        }
        is_new
    }

    /// Leaves the disk alone from now on.
    pub fn stop_saving(&mut self) {
        self.path = PathBuf::new();
    }

    /// Replaces the file as a whole, so that it is never half written. The drafts in it are private.
    pub fn save(&self) -> io::Result<()> {
        if self.path.as_os_str().is_empty() {
            return Ok(());
        }
        fs::create_dir_all(self.path.parent().unwrap_or_else(|| Path::new("/")))?;
        let new = self.path.with_extension("new");
        // A file that is left over can have other rights.
        let _ = fs::remove_file(&new);
        let mut file =
            fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&new)?;
        file.write_all(&serde_json::to_vec_pretty(self)?)?;
        fs::rename(&new, &self.path)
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
    use std::fs::Permissions;
    use std::os::unix::fs::PermissionsExt as _;

    use halfop_link::Notice;

    use super::*;
    use crate::model::Pane;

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
        let place = Place { network: "OFTC".to_owned(), chat: "#debian".to_owned() };
        assert!(memory.set_open(Some(&place)) && !memory.set_open(Some(&place)));
        memory.save().unwrap();
        let memory = Memory::load(path.clone());
        assert_eq!(memory.open, Some(place));
        assert!(memory.shows_members && memory.folded_roles.is_empty());
        assert!(memory.folded_networks.iter().eq(["Libera \"Chat\"", "OFTC"]));
        fs::write(&path, "{").unwrap();
        assert!(!Memory::load(path).shows_members, "a broken file is no problem");
    }

    #[test]
    fn a_network_with_another_name_keeps_its_drafts_and_stays_folded() {
        let place = |network: &str| Place { network: network.to_owned(), chat: "#gtk".to_owned() };
        let mut memory = Memory::default();
        assert!(!memory.rename_network("Test", "Work"), "nothing to keep");
        toggle(&mut memory.folded_networks, "Test");
        memory.drafts.set_current(Pane::Chat, Some(&place("Test")));
        memory.drafts.keep(Pane::Chat, "a word");
        assert!(memory.rename_network("Test", "Work"));
        assert!(memory.folded_networks.iter().eq(["Work"]));
        assert!(
            memory.drafts.is_current(Pane::Chat, &place("Work")),
            "the field has the same chat"
        );
        // The old name goes away after the new one has come.
        memory.drafts.follow(&Notice::NetworkRemoved { network: "Test".to_owned() }, &[]);
        assert_eq!(memory.drafts.of(&place("Work")), "a word");

        let mut memory = Memory { open: Some(place("Test")), ..Memory::default() };
        assert!(!memory.rename_network("OFTC", "Work") && memory.rename_network("Test", "Work"));
        assert_eq!(memory.open, Some(place("Work")));
    }

    #[test]
    fn drafts_stay_after_a_restart_and_are_private() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("window.json");
        // An older version wrote a file that everyone could read.
        fs::write(&path, r#"{"shows-members": true}"#).unwrap();
        fs::set_permissions(&path, Permissions::from_mode(0o644)).unwrap();
        fs::write(folder.path().join("window.new"), "left over").unwrap();
        let mut memory = Memory::load(path.clone());
        assert!(memory.shows_members && memory.drafts == Drafts::default());
        let place = |chat: &str| Place { network: "Test".to_owned(), chat: chat.to_owned() };
        memory.drafts.set(&place("#fedora"), "a private word");
        memory.drafts.set(&place("#gtk"), "/msg NickServ identify hunter2");
        memory.save().unwrap();
        assert_eq!(fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
        assert!(!fs::read_to_string(&path).unwrap().contains("hunter2"));
        assert_eq!(fs::read_dir(folder.path()).unwrap().count(), 1, "only one file is there");
        let memory = Memory::load(path);
        assert_eq!(memory.drafts.of(&place("#fedora")), "a private word");
        assert_eq!(memory.drafts.of(&place("#gtk")), "");
    }
}
