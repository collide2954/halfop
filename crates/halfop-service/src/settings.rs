//! The settings file. The user can edit it, so a change keeps comments and the order of the entries.
//!
//! A mistake in the file does not stop Halfop. The last good settings stay in use, and nothing writes to
//! the file until the user has repaired it.

use std::collections::BTreeMap;
use std::io::{self, ErrorKind, Write as _};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::time::SystemTime;
use std::{fs, mem};

use halfop_link::{
    ChatSettings, ConnectionSettings, MessageSettings, Mistake, NetworkSettings,
    NotificationSettings, Place, Preferences, PreferencesMistake, PrivacySettings, WindowSettings,
    is_nick,
};
use serde::{Deserialize, Serialize};
use toml_edit::{ArrayOfTables, Document, DocumentMut, Item, Table, TableLike};

#[derive(Debug)]
pub struct SettingsFile {
    path: PathBuf,
    /// A copy of the last good file.
    copy: PathBuf,
    /// The content of the file, as Halfop read or wrote it last.
    text: String,
    stamp: Option<Stamp>,
    document: DocumentMut,
    networks: Vec<NetworkSettings>,
    preferences: Preferences,
    mistake: Option<Mistake>,
}

/// A file with the same time and length was most likely not changed.
type Stamp = (SystemTime, u64);

#[derive(Debug, Default)]
struct Good {
    document: DocumentMut,
    networks: Vec<NetworkSettings>,
    preferences: Preferences,
}

/// The file as it stands on the disk.
#[derive(Debug, Deserialize)]
struct Content {
    #[serde(default)]
    network: Vec<NetworkSettings>,
    // Each part of `Preferences` stands here, because `flatten` loses the lines of mistakes.
    #[serde(default)]
    window: WindowSettings,
    #[serde(default)]
    messages: MessageSettings,
    #[serde(default)]
    notifications: NotificationSettings,
    #[serde(default)]
    privacy: PrivacySettings,
    #[serde(default)]
    connections: ConnectionSettings,
    #[serde(default)]
    shortcuts: BTreeMap<String, String>,
    #[serde(default)]
    chat: Vec<ChatSettings>,
}

impl SettingsFile {
    /// Reads the file. A missing file counts as an empty one, and a wrong one as its last good copy.
    pub fn open(path: &Path, copy: &Path) -> Self {
        let mut file = Self {
            path: path.to_owned(),
            copy: copy.to_owned(),
            text: String::new(),
            stamp: None,
            document: DocumentMut::new(),
            networks: Vec::new(),
            preferences: Preferences::default(),
            mistake: None,
        };
        file.read();
        if file.mistake.is_some() {
            let copy = fs::read_to_string(copy).ok().and_then(|text| parse(&text).ok());
            file.take(copy.unwrap_or_default());
        }
        file
    }

    /// Reads the file again if someone changed it. The result is whether something is different now.
    pub fn refresh(&mut self) -> bool {
        if stamp(&self.path) == self.stamp {
            return false;
        }
        let before = (self.networks.clone(), self.preferences.clone(), self.mistake.clone());
        self.read();
        before != (self.networks.clone(), self.preferences.clone(), self.mistake.clone())
    }

    /// What is wrong in the file.
    pub const fn mistake(&self) -> Option<&Mistake> {
        self.mistake.as_ref()
    }

    fn read(&mut self) {
        self.stamp = stamp(&self.path);
        let wrong = |line, text| Mistake { path: self.path.display().to_string(), line, text };
        let text = match fs::read_to_string(&self.path) {
            Ok(text) => text,
            Err(error) if error.kind() == ErrorKind::NotFound => String::new(),
            Err(error) => {
                self.mistake = Some(wrong(None, error.to_string()));
                return;
            }
        };
        match parse(&text) {
            Ok(good) => {
                self.take(good);
                self.mistake = None;
                self.text = text;
                self.save_copy();
            }
            Err((place, problem)) => {
                let line = place.map(|place| {
                    let before = text.as_bytes().iter().take(place.start);
                    let breaks = before.filter(|byte| **byte == b'\n').count();
                    u32::try_from(breaks + 1).unwrap_or(u32::MAX)
                });
                self.mistake = Some(wrong(line, problem));
            }
        }
    }

    fn take(&mut self, good: Good) {
        self.document = good.document;
        self.networks = good.networks;
        self.preferences = good.preferences;
    }

    fn save_copy(&self) {
        if fs::read_to_string(&self.copy).is_ok_and(|text| text == self.text) {
            return;
        }
        // The program works without it until the next mistake.
        if let Err(error) = replace(&self.copy, &self.text) {
            tracing::warn!(%error, "the copy of the settings cannot be written");
        }
    }

    pub const fn preferences(&self) -> &Preferences {
        &self.preferences
    }

    /// Writes the parts that have changed. The others can still be missing in the file.
    pub fn set_preferences(&mut self, preferences: Preferences) -> io::Result<()> {
        self.check_writable()?;
        let old = to_table(&self.preferences)?;
        for (part, new) in to_table(&preferences)? {
            let is_same = old.get(&part).is_some_and(|old| old.to_string() == new.to_string());
            // The serializer writes each part in one line.
            let Some(new) = new.into_table().ok().filter(|_| !is_same) else { continue };
            let place = self.document.entry(&part).or_insert_with(|| Item::Table(Table::new()));
            let place = place.as_table_like_mut().ok_or_else(|| {
                io::Error::new(ErrorKind::InvalidData, format!("`{part}` is not a table"))
            })?;
            merge(place, new);
        }
        if self.preferences.chats != preferences.chats {
            self.write_chats(&preferences.chats)?;
        }
        self.preferences = preferences;
        self.write()
    }

    /// Puts the settings of single chats in the document. The tables that stay keep their comments.
    fn write_chats(&mut self, chats: &[ChatSettings]) -> io::Result<()> {
        let old = self.document.remove("chat");
        let old = old.as_ref().and_then(Item::as_array_of_tables);
        let mut tables = ArrayOfTables::new();
        for chat in chats {
            let is_same =
                |other: &ChatSettings| (&other.network, &other.name) == (&chat.network, &chat.name);
            let place = self.preferences.chats.iter().position(is_same);
            let mut table = place.and_then(|place| old?.get(place)).cloned().unwrap_or_default();
            merge(&mut table, to_table(chat)?);
            tables.push(table);
        }
        if !tables.is_empty() {
            self.document.insert("chat", Item::ArrayOfTables(tables));
        }
        Ok(())
    }

    pub fn networks(&self) -> &[NetworkSettings] {
        &self.networks
    }

    pub fn network(&self, name: &str) -> Option<&NetworkSettings> {
        self.networks.iter().find(|network| network.name == name)
    }

    /// Adds a network, or replaces the one with the same name.
    pub fn set_network(&mut self, settings: NetworkSettings) -> io::Result<()> {
        self.change_network(&settings.name.clone(), settings)
    }

    /// Replaces the network with this name, which can be another one than in the new settings.
    pub fn change_network(&mut self, name: &str, settings: NetworkSettings) -> io::Result<()> {
        self.check_writable()?;
        let table = to_table(&settings)?;
        let tables = self
            .document
            .entry("network")
            .or_insert_with(|| Item::ArrayOfTables(ArrayOfTables::new()))
            .as_array_of_tables_mut()
            .ok_or_else(|| io::Error::new(ErrorKind::InvalidData, "`network` is not a list"))?;
        let place = self.networks.iter().position(|network| network.name == name);
        if let Some(index) = place {
            if let Some(old) = tables.get_mut(index) {
                merge(old, table);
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
        self.check_writable()?;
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

    /// The changes of the user in a wrong file would be lost.
    fn check_writable(&self) -> io::Result<()> {
        let Some(mistake) = &self.mistake else { return Ok(()) };
        let line = mistake.line.map_or_default(|line| format!(" in line {line}"));
        let text = format!("The settings file has a mistake{line}, so Halfop cannot change it");
        Err(io::Error::new(ErrorKind::InvalidData, text))
    }

    fn write(&mut self) -> io::Result<()> {
        // A link to a file elsewhere stays a link.
        let path = fs::canonicalize(&self.path).unwrap_or_else(|_| self.path.clone());
        self.text = self.document.to_string();
        replace(&path, &self.text)?;
        self.stamp = stamp(&self.path);
        self.save_copy();
        Ok(())
    }
}

fn to_table(settings: &impl Serialize) -> io::Result<Table> {
    let document = toml_edit::ser::to_document(settings)
        .map_err(|error| io::Error::new(ErrorKind::InvalidInput, error.to_string()))?;
    Ok(document.as_table().clone())
}

/// Gives a table new values. The keys that stay keep their comments.
fn merge(old: &mut dyn TableLike, new: Table) {
    let keys: Vec<_> = old.iter().map(|(key, _)| key.to_owned()).collect();
    for key in keys.iter().filter(|key| !new.contains_key(key)) {
        old.remove(key);
    }
    for (key, item) in new {
        let value = old.entry(&key).or_insert(Item::None);
        let decor = value.as_value().map(|value| value.decor().clone());
        *value = item;
        if let (Some(value), Some(decor)) = (value.as_value_mut(), decor) {
            *value.decor_mut() = decor;
        }
    }
}

fn stamp(path: &Path) -> Option<Stamp> {
    let data = fs::metadata(path).ok()?;
    Some((data.modified().ok()?, data.len()))
}

/// Writes a new file and then puts it in place, so a crash never leaves half of one.
fn replace(path: &Path, text: &str) -> io::Result<()> {
    fs::create_dir_all(path.parent().ok_or(ErrorKind::InvalidInput)?)?;
    let new = path.with_extension("toml.new");
    let mut file = fs::File::create(&new)?;
    file.write_all(text.as_bytes())?;
    file.sync_all()?;
    fs::rename(new, path)
}

/// A problem with its place in the text.
type Wrong = (Option<Range<usize>>, String);

fn parse(text: &str) -> Result<Good, Wrong> {
    let document =
        Document::parse(text).map_err(|error| (error.span(), first_line(error.message())))?;
    let content: Content = toml_edit::de::from_str(text)
        .map_err(|error| (error.span(), first_line(error.message())))?;
    let tables = document.get("network").and_then(Item::as_array_of_tables);
    for (index, network) in content.network.iter().enumerate() {
        let is_known = content.network[..index].iter().any(|other| other.name == network.name);
        let problem = check(network).or_else(|| {
            is_known.then(|| ("name", format!("Another network has the name \"{}\"", network.name)))
        });
        if let Some((key, problem)) = problem {
            let table = tables.and_then(|tables| tables.get(index));
            let place = table.and_then(|table| table.get(key)).and_then(Item::span);
            return Err((place, problem));
        }
    }
    let Content {
        network,
        window,
        messages,
        notifications,
        privacy,
        connections,
        shortcuts,
        chat: chats,
    } = content;
    let preferences =
        Preferences { window, messages, notifications, privacy, connections, shortcuts, chats };
    if let Some(PreferencesMistake { place, text }) = preferences.mistake() {
        let item = match place {
            Place::Keyword(index) => {
                document.get("notifications").and_then(|part| part.get("keywords")?.get(index))
            }
            Place::Shortcut(action) => document.get("shortcuts").and_then(|part| part.get(&action)),
        };
        return Err((item.and_then(Item::span), text));
    }
    let document = text
        .parse()
        .map_err(|error: toml_edit::TomlError| (error.span(), first_line(error.message())))?;
    Ok(Good { document, networks: network, preferences })
}

/// The first problem in the settings of a network, with the key that has it.
pub fn check(settings: &NetworkSettings) -> Option<(&'static str, String)> {
    if settings.name.trim().is_empty() {
        return Some(("name", "A network needs a name".to_owned()));
    }
    if settings.host.trim().is_empty() || settings.host.contains(char::is_whitespace) {
        return Some(("host", "A network needs the address of a server".to_owned()));
    }
    let wrong =
        |nick: &str| format!("\"{nick}\" has a character that IRC does not allow in a nick");
    if !is_nick(&settings.nick) {
        return Some(("nick", wrong(&settings.nick)));
    }
    let second = settings.second_nick.as_ref().filter(|nick| !is_nick(nick))?;
    Some(("second-nick", wrong(second)))
}

/// A message of the library can explain more in further lines, which a window has no space for.
fn first_line(text: &str) -> String {
    text.lines().next().unwrap_or_default().to_owned()
}

#[cfg(test)]
mod tests {
    use halfop_link::{Reading, WhenClosed};

    use super::*;

    fn open(folder: &tempfile::TempDir) -> SettingsFile {
        SettingsFile::open(&folder.path().join("settings.toml"), &folder.path().join("copy.toml"))
    }

    fn network(name: &str) -> NetworkSettings {
        halfop_link::decode(&format!(r#"{{"name": "{name}", "host": "irc.test", "nick": "ada"}}"#))
            .unwrap()
    }

    #[test]
    fn a_missing_file_is_empty_and_a_change_creates_it() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("halfop").join("settings.toml");
        let copy = folder.path().join("copy.toml");
        let mut file = SettingsFile::open(&path, &copy);
        assert_eq!(file.networks(), []);
        file.set_network(network("One")).unwrap();
        file.set_network(network("Two")).unwrap();
        file.set_channels("Two", &["#rust".to_owned()]).unwrap();
        file.remove_network("One").unwrap();
        assert!(!file.refresh(), "nobody else changed it");
        let file = SettingsFile::open(&path, &copy);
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
        let mut file = open(&folder);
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
        let notifications =
            |show_text| NotificationSettings { show_text, ..NotificationSettings::default() };
        assert_eq!(open(&folder).preferences().notifications, notifications(true));
        fs::write(&path, "[notifications]\nshow-text = false # at work\n").unwrap();
        open(&folder).set_network(network("Test")).unwrap();
        let file = open(&folder);
        assert_eq!(file.preferences().notifications, notifications(false));
        assert_eq!(file.networks(), [network("Test")]);
        assert!(fs::read_to_string(&path).unwrap().contains("# at work"));
    }

    #[test]
    fn the_example_of_the_manual_is_right() {
        let manual = include_str!("../../../docs/settings.md");
        let example = manual.split("```toml\n").nth(1).unwrap().split("```").next().unwrap();
        let folder = tempfile::tempdir().unwrap();
        fs::write(folder.path().join("settings.toml"), example).unwrap();
        let file = open(&folder);
        assert_eq!(file.mistake(), None);
        let preferences = file.preferences();
        assert!(preferences.messages.monospace && !preferences.connections.start_at_login);
        assert_eq!(preferences.notifications.keywords.len(), 2);
        assert!(preferences.chat("Libera.Chat", "#Rust").unwrap().notify_always);
    }

    #[test]
    fn each_chat_with_own_settings_has_a_table() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("settings.toml");
        let text = "[[chat]]\nnetwork = \"One\" # at home\nname = \"#rust\"\nmonospace = true\n";
        fs::write(&path, text).unwrap();
        let mut file = open(&folder);
        let mut preferences = file.preferences().clone();
        preferences.chat_mut("One", "beth").send_typing = Some(false);
        preferences.chat_mut("One", "#RUST").read_aloud = Reading::Nothing;
        file.set_preferences(preferences.clone()).unwrap();
        let new = fs::read_to_string(&path).unwrap();
        let beth = "[[chat]]\nnetwork = \"One\"\nname = \"beth\"\nsend-typing = false\n";
        assert_eq!(new, format!("{text}read-aloud = \"nothing\"\n\n{beth}"));
        assert_eq!(*open(&folder).preferences(), preferences);

        *preferences.chat_mut("One", "beth") =
            ChatSettings { network: "One".to_owned(), name: "beth".to_owned(), ..<_>::default() };
        preferences.chats.remove(0);
        preferences.tidy();
        file.set_preferences(preferences).unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap().trim(), "");
    }

    #[test]
    fn a_new_preference_changes_only_its_own_part_of_the_file() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("settings.toml");
        let text = "# Mine\n[window]\n# At home\nwhen-closed = \"quit\" # for now\n";
        fs::write(&path, text).unwrap();
        let mut file = open(&folder);
        let mut preferences = file.preferences().clone();
        assert_eq!(preferences.window.when_closed, Some(WhenClosed::Quit));
        preferences.window.when_closed = Some(WhenClosed::StayConnected);
        file.set_preferences(preferences.clone()).unwrap();
        let new = text.replace("quit", "stay-connected");
        assert_eq!(fs::read_to_string(&path).unwrap(), new);

        preferences.notifications.sound = true;
        file.set_preferences(preferences.clone()).unwrap();
        let new = format!("{new}\n[notifications]\nshow-text = true\nsound = true\n");
        assert_eq!(fs::read_to_string(&path).unwrap(), new);
        assert_eq!(*open(&folder).preferences(), preferences);

        // Without an answer, the window asks again.
        preferences.window.when_closed = None;
        file.set_preferences(preferences.clone()).unwrap();
        assert!(!fs::read_to_string(&path).unwrap().contains("when-closed"));
        assert_eq!(*open(&folder).preferences(), preferences);
        fs::write(&path, "[window]\nwhen-closed = \"maybe\"\n").unwrap();
        assert!(file.refresh());
        assert_eq!(file.mistake().unwrap().line, Some(2));
        file.set_preferences(Preferences::default()).unwrap_err();
        assert_eq!(*file.preferences(), preferences);
    }

    #[test]
    fn a_mistake_has_its_line_and_the_last_good_settings_stay() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("settings.toml");
        let entry = |name: &str| format!("[[network]]\nname = \"{name}\"\nhost = \"irc.test\"\n");
        let good = format!("{}nick = \"ada\"\n", entry("Test"));
        fs::write(&path, &good).unwrap();
        assert_eq!(open(&folder).mistake(), None);
        for (line, text) in [
            (1, "[[network]\n".to_owned()),
            (1, entry("Test")),
            (1, "network = 3\n".to_owned()),
            // Without an error, the user would believe that the text is hidden.
            (3, "# Mine\n[notifications]\nshow-txt = false\n".to_owned()),
            (6, format!("{good}{good}")),
            (2, format!("{}nick = \"ada\"\n", entry(" "))),
            (4, format!("{}nick = \"a da\"\n", entry("Test"))),
            (5, format!("{good}second-nick = \"José\"\n")),
        ] {
            fs::write(&path, &text).unwrap();
            let mut file = open(&folder);
            let mistake = file.mistake().unwrap().clone();
            assert_eq!(mistake.line, Some(line), "{text}{}", mistake.text);
            assert!(mistake.path.ends_with("settings.toml") && !mistake.text.contains('\n'));
            assert_eq!(file.networks(), [network("Test")]);
            let error = file.set_network(network("Two")).unwrap_err().to_string();
            assert!(error.contains(&format!("line {line}")), "{error}");
            assert!(file.remove_network("Test").is_err());
            assert_eq!(fs::read_to_string(&path).unwrap(), text, "the text of the user stays");
            assert!(!file.refresh());

            fs::write(&path, format!("{good}# repaired\n")).unwrap();
            assert!(file.refresh());
            assert_eq!(file.mistake(), None);
            file.set_network(network("Two")).unwrap();
            assert!(fs::read_to_string(&path).unwrap().contains("# repaired"));
            fs::write(&path, &good).unwrap();
            assert!(file.refresh());
            assert_eq!(file.networks(), [network("Test")]);
        }
    }

    #[test]
    fn a_network_can_have_another_name() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("settings.toml");
        let text = "[[network]]\nname = \"Old\" # at home\nhost = \"irc.test\"\nnick = \"ada\"\n";
        fs::write(&path, text).unwrap();
        let mut file = open(&folder);
        file.change_network("Old", network("New")).unwrap();
        assert_eq!(open(&folder).networks(), [network("New")]);
        assert!(fs::read_to_string(&path).unwrap().contains("name = \"New\" # at home"));
    }
}
