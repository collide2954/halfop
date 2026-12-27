//! The settings file. The user can edit it, so a change keeps comments and the order of the entries.

use std::io::{self, ErrorKind, Write as _};
use std::path::{Path, PathBuf};
use std::{fs, mem};

use halfop_link::NetworkSettings;
use serde::Deserialize;
use toml_edit::{ArrayOfTables, DocumentMut, Item};

#[derive(Debug)]
pub struct SettingsFile {
    path: PathBuf,
    document: DocumentMut,
    networks: Vec<NetworkSettings>,
    notifications: NotificationSettings,
}

#[derive(Default, Deserialize)]
struct Content {
    #[serde(default)]
    network: Vec<NetworkSettings>,
    #[serde(default)]
    notifications: NotificationSettings,
}

/// The settings for all notifications.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case", default, deny_unknown_fields)]
pub struct NotificationSettings {
    /// Without the text, a notification has only the person and the channel.
    pub show_text: bool,
    pub sound: bool,
}

impl Default for NotificationSettings {
    fn default() -> Self {
        Self { show_text: true, sound: false }
    }
}

impl SettingsFile {
    /// Reads the file. A missing file counts as an empty one.
    pub fn open(path: &Path) -> io::Result<Self> {
        let text = match fs::read_to_string(path) {
            Ok(text) => text,
            Err(error) if error.kind() == ErrorKind::NotFound => String::new(),
            Err(error) => return Err(error),
        };
        let invalid = |error: String| {
            io::Error::new(ErrorKind::InvalidData, format!("{}: {error}", path.display()))
        };
        let document: DocumentMut =
            text.parse().map_err(|error: toml_edit::TomlError| invalid(error.to_string()))?;
        let content: Content =
            toml_edit::de::from_str(&text).map_err(|error| invalid(error.to_string()))?;
        let Content { network: networks, notifications } = content;
        Ok(Self { path: path.to_owned(), document, networks, notifications })
    }

    pub const fn notifications(&self) -> &NotificationSettings {
        &self.notifications
    }

    pub fn networks(&self) -> &[NetworkSettings] {
        &self.networks
    }

    pub fn network(&self, name: &str) -> Option<&NetworkSettings> {
        self.networks.iter().find(|network| network.name == name)
    }

    /// Adds a network, or replaces the one with the same name.
    pub fn set_network(&mut self, settings: NetworkSettings) -> io::Result<()> {
        let table = toml_edit::ser::to_document(&settings)
            .map_err(|error| io::Error::new(ErrorKind::InvalidInput, error.to_string()))?
            .as_table()
            .clone();
        let tables = self
            .document
            .entry("network")
            .or_insert_with(|| Item::ArrayOfTables(ArrayOfTables::new()))
            .as_array_of_tables_mut()
            .ok_or_else(|| io::Error::new(ErrorKind::InvalidData, "`network` is not a list"))?;
        let place = self.networks.iter().position(|network| network.name == settings.name);
        if let Some(index) = place {
            if let Some(old) = tables.get_mut(index) {
                // The keys of the old table keep their comments.
                old.retain(|key, _| table.contains_key(key));
                for (key, item) in table {
                    let value = old.entry(&key).or_insert(Item::None);
                    let decor = value.as_value().map(|value| value.decor().clone());
                    *value = item;
                    if let (Some(value), Some(decor)) = (value.as_value_mut(), decor) {
                        *value.decor_mut() = decor;
                    }
                }
            }
            self.networks[index] = settings;
        } else {
            tables.push(table);
            self.networks.push(settings);
        }
        self.write()
    }

    pub fn remove_network(&mut self, name: &str) -> io::Result<()> {
        let Some(index) = self.networks.iter().position(|network| network.name == name) else {
            return Ok(());
        };
        self.networks.remove(index);
        if let Some(tables) = self.document["network"].as_array_of_tables_mut() {
            tables.remove(index);
        }
        self.write()
    }

    /// Changes the channels that a network joins at each start.
    pub fn set_channels(&mut self, name: &str, channels: &[String]) -> io::Result<()> {
        let Some(mut settings) = self.network(name).cloned() else { return Ok(()) };
        if mem::replace(&mut settings.channels, channels.to_vec()) == channels {
            return Ok(());
        }
        self.set_network(settings)
    }

    /// Writes a new file and then puts it in place, so a crash never leaves half of one.
    fn write(&self) -> io::Result<()> {
        let folder = self.path.parent().ok_or(ErrorKind::InvalidInput)?;
        fs::create_dir_all(folder)?;
        // A link to a file elsewhere stays a link.
        let path = fs::canonicalize(&self.path).unwrap_or_else(|_| self.path.clone());
        let new = path.with_extension("toml.new");
        let mut file = fs::File::create(&new)?;
        file.write_all(self.document.to_string().as_bytes())?;
        file.sync_all()?;
        fs::rename(new, path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn network(name: &str) -> NetworkSettings {
        halfop_link::decode(&format!(r#"{{"name": "{name}", "host": "irc.test", "nick": "ada"}}"#))
            .unwrap()
    }

    #[test]
    fn a_missing_file_is_empty_and_a_change_creates_it() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("halfop").join("settings.toml");
        let mut file = SettingsFile::open(&path).unwrap();
        assert_eq!(file.networks(), []);
        file.set_network(network("One")).unwrap();
        file.set_network(network("Two")).unwrap();
        file.set_channels("Two", &["#rust".to_owned()]).unwrap();
        file.remove_network("One").unwrap();
        let file = SettingsFile::open(&path).unwrap();
        let two = NetworkSettings { channels: vec!["#rust".to_owned()], ..network("Two") };
        assert_eq!(file.networks(), [two]);
        assert_eq!(fs::read_dir(folder.path().join("halfop")).unwrap().count(), 1);
    }

    #[test]
    fn a_change_keeps_the_comments() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("settings.toml");
        let text = "# My networks\n[[network]]\nname = \"Test\" # at home\nhost = \"irc.test\"\nnick = \"ada\"\n";
        fs::write(&path, text).unwrap();
        let mut file = SettingsFile::open(&path).unwrap();
        file.set_channels("Test", &["#rust".to_owned()]).unwrap();
        let text = fs::read_to_string(&path).unwrap();
        assert!(
            text.starts_with("# My networks\n[[network]]\nname = \"Test\" # at home\n"),
            "{text}"
        );
        assert!(text.contains("channels = [\"#rust\"]"), "{text}");
    }

    #[test]
    fn notifications_have_defaults_and_stay_after_a_change() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("settings.toml");
        let file = SettingsFile::open(&path).unwrap();
        assert_eq!(*file.notifications(), NotificationSettings { show_text: true, sound: false });
        fs::write(&path, "[notifications]\nshow-text = false # at work\n").unwrap();
        SettingsFile::open(&path).unwrap().set_network(network("Test")).unwrap();
        let file = SettingsFile::open(&path).unwrap();
        assert_eq!(*file.notifications(), NotificationSettings { show_text: false, sound: false });
        assert_eq!(file.networks(), [network("Test")]);
        assert!(fs::read_to_string(&path).unwrap().contains("# at work"));
    }

    #[test]
    fn a_wrong_file_is_never_overwritten() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("settings.toml");
        for text in [
            "[[network]\n",
            "[[network]]\nname = \"Test\"\n",
            "network = 3\n",
            // Without an error, the user would believe that the text is hidden.
            "[notifications]\nshow-txt = false\n",
        ] {
            fs::write(&path, text).unwrap();
            let error = SettingsFile::open(&path).unwrap_err().to_string();
            assert!(error.contains("settings.toml"), "{error}");
        }
    }
}
