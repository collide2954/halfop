//! The messages between the window of Halfop and its background part.
//!
//! Both sides write one JSON object on each line of a Unix socket. The window sends a [`Request`], and
//! the background part sends a [`Notice`]. The first message of each side names the [`VERSION`].

pub mod commands;
pub mod length;
pub mod shortcuts;

use std::collections::BTreeMap;
use std::fmt::{self, Debug, Formatter};
use std::path::PathBuf;

use regex::{Regex, RegexBuilder};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

/// It rises with each change that an older program cannot read.
pub const VERSION: u32 = 25;

/// Halfop counts stored messages up to this number.
pub const MOST_COUNTED: u64 = 100_000;

/// The socket of the background part, in a folder that only the user can open.
pub fn socket_path() -> Option<PathBuf> {
    let folder = std::env::var_os("XDG_RUNTIME_DIR").filter(|folder| !folder.is_empty())?;
    Some(PathBuf::from(folder).join("halfop").join("socket"))
}

/// Writes a message with its line break.
pub fn encode<M: Serialize>(message: &M) -> serde_json::Result<String> {
    let mut line = serde_json::to_string(message)?;
    line.push('\n');
    Ok(line)
}

pub fn decode<M: DeserializeOwned>(line: &str) -> serde_json::Result<M> {
    serde_json::from_str(line)
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Request {
    Hello {
        version: u32,
    },
    AddNetwork {
        settings: NetworkSettings,
        password: Option<Password>,
    },
    /// Removes a network with its password. The history stays, unless the user deletes it too.
    RemoveNetwork {
        network: String,
        #[serde(default)]
        deletes_history: bool,
    },
    /// Requests the settings of a network for a form.
    Settings {
        network: String,
    },
    /// Replaces the settings of a network. Without a password, the stored one stays.
    ChangeNetwork {
        network: String,
        settings: NetworkSettings,
        password: Option<Password>,
    },
    /// Connects a network. A network that is connected leaves and comes back, for example with a new server.
    Connect {
        network: String,
    },
    /// Joins the channels of a network that does not confirm the login.
    JoinAnyway {
        network: String,
    },
    /// Connects with another account or password after the server refused the login.
    LogIn {
        network: String,
        account: String,
        password: Password,
    },
    /// Ends the connection until this time in seconds since 1970, or until the user connects again.
    Disconnect {
        network: String,
        #[serde(default)]
        until: Option<i64>,
    },
    ChangePreferences {
        preferences: Preferences,
    },
    /// Leaves all networks until [`Request::GoOnline`].
    GoOffline,
    /// Returns to the networks that [`Request::GoOffline`] left, or to all of them if there are none.
    GoOnline,
    Join {
        network: String,
        channel: String,
        /// The one that the user typed for this channel. Halfop knows an earlier one by itself.
        password: Option<Password>,
    },
    /// Joins a list of channels, for which [`Notice::Joined`] follows.
    JoinAll {
        network: String,
        channels: Vec<String>,
    },
    /// Leaves a channel or closes a conversation. The history stays.
    Close {
        network: String,
        chat: String,
    },
    /// Sends a message, or runs a command such as `/me waves`. Each line is a message of its own.
    Say {
        network: String,
        chat: String,
        text: String,
        /// The text is no command, although it can start with a slash.
        #[serde(default)]
        is_plain: bool,
    },
    /// The user writes a message in this chat, or its text is gone. The background part tells others only if the user
    /// wants that, and it keeps the times. So the window can send this for each letter.
    Typing {
        network: String,
        chat: String,
        is_active: bool,
    },
    /// Removes all messages of a chat that still wait.
    StopSending {
        network: String,
        chat: String,
    },
    /// Sends a line again whose [`Delivery`] failed.
    SendAgain {
        network: String,
        chat: String,
        line: i64,
    },
    /// Removes a line that was never sent.
    Discard {
        network: String,
        chat: String,
        line: i64,
    },
    /// Removes a message from the history of the user. All others keep theirs.
    Delete {
        network: String,
        chat: String,
        line: i64,
    },
    /// Keeps a message in the list of saved ones, or gives it another note. The chat can be closed.
    Save {
        network: String,
        chat: String,
        line: i64,
        note: String,
    },
    /// Removes a message from the list of saved ones. It stays in its chat.
    Unsave {
        network: String,
        chat: String,
        line: i64,
    },
    /// Opens a private chat, which can be empty.
    Talk {
        network: String,
        nick: String,
    },
    /// Requests the newest lines, or for those before a line.
    History {
        network: String,
        chat: String,
        before: Option<Position>,
        limit: u32,
    },
    /// Requests a line with those around it, for example a line that a search found.
    Around {
        network: String,
        chat: String,
        line: i64,
        limit: u32,
    },
    /// Requests the lines after a position.
    Newer {
        network: String,
        chat: String,
        after: Position,
        limit: u32,
    },
    Members {
        network: String,
        chat: String,
    },
    /// Requests the list of all channels that the server shows. An old list comes first, if there is one.
    Channels {
        network: String,
        /// The user wants a new list from the server.
        is_new: bool,
    },
    /// Requests what Halfop knows about a person. The answer comes again when the server has said more.
    Person {
        network: String,
        nick: String,
    },
    /// Asks the program of a person for its name. The person can notice this.
    AskProgram {
        network: String,
        nick: String,
    },
    /// Notes something about a person. The account is the one of the last [`Notice::Person`].
    ChangePerson {
        network: String,
        nick: String,
        account: Option<String>,
        change: PersonChange,
    },
    /// Moves the first messages of someone new into a private chat, as an answer does.
    AcceptPerson {
        network: String,
        chat: String,
    },
    /// Removes the first messages of someone new from the history.
    DeleteRequest {
        network: String,
        chat: String,
    },
    /// Looks for lines in the history. A new search of a window ends its search before.
    Search {
        /// The answer has the same number.
        number: u64,
        query: Query,
        /// Continues a search before the line with this ID.
        before: Option<i64>,
        limit: u32,
    },
    /// Asks what the history has, for [`Notice::Stored`].
    Stored,
    /// Counts the messages in a part of the history, for [`Notice::Counted`].
    Count {
        extent: Extent,
    },
    /// Writes a part of the history into a new file, for [`Notice::Exported`].
    Export {
        extent: Extent,
        format: Format,
        path: String,
    },
    /// Deletes a part of the history for good, except for saved messages. All windows get [`Notice::Erased`].
    Erase {
        extent: Extent,
    },
    /// The user has seen all lines up to this one.
    Seen {
        network: String,
        chat: String,
        line: i64,
    },
    /// The user has seen all lines of a network, or of all networks without a name.
    SeeAll {
        network: Option<String>,
    },
    /// The user has not seen this line, nor those after it.
    Unsee {
        network: String,
        chat: String,
        line: i64,
    },
    /// Makes a chat quiet, or ends that with `None`.
    Mute {
        network: String,
        chat: String,
        mute: Option<Mute>,
    },
    /// Moves a chat to another part of the list. Any other pinned chats make room.
    Arrange {
        network: String,
        chat: String,
        section: Section,
    },
    /// Puts a chat before another one of its network, or at the end.
    MoveChat {
        network: String,
        chat: String,
        before: Option<String>,
    },
    /// Deletes the messages, networks, passwords and settings, and then ends the background part. If something stays, a
    /// [`Notice::Problem`] says so.
    DeleteEverything,
    /// Ends the connections and the background part.
    Quit,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Notice {
    Hello {
        version: u32,
        program: String,
        /// An update replaced the program on the disk, so an older one still runs. Version 1 does not say it.
        #[serde(default)]
        is_replaced: bool,
        /// The window crashed several times in a row, so this one opens without a chat.
        #[serde(default)]
        crashes_often: bool,
    },
    /// The settings that belong to no network. They follow the greeting, and come again after each change.
    Preferences {
        preferences: Preferences,
    },
    /// All networks with their chats. They follow the preferences.
    Networks {
        networks: Vec<Network>,
    },
    /// The number of messages that the user saved. It follows the networks, and comes again after each change.
    Saved {
        count: u32,
    },
    /// A network is new, or its nick or its state has changed.
    Network {
        network: Network,
    },
    /// The bytes that a message on this network has for its text and the name of its chat together, as
    /// [`length::limit`] wants it. They depend on the nick and the address of the user.
    Room {
        network: String,
        bytes: usize,
    },
    NetworkRemoved {
        network: String,
    },
    /// A chat is new or has changed.
    Chat {
        network: String,
        chat: Chat,
    },
    ChatClosed {
        network: String,
        chat: String,
    },
    /// A new line at the end of a chat.
    Line {
        network: String,
        chat: String,
        line: Line,
    },
    /// Who writes a message in a chat at this moment, in the order in which they started.
    Typing {
        network: String,
        chat: String,
        nicks: Vec<String>,
    },
    /// A line has another [`Delivery`] than before, or its sender deleted it.
    LineChanged {
        network: String,
        chat: String,
        line: Line,
    },
    LineRemoved {
        network: String,
        chat: String,
        line: i64,
    },
    /// The background part did not take the text of a [`Request::Say`], so the user gets it back.
    Returned {
        network: String,
        chat: String,
        text: String,
        reason: String,
    },
    /// The answer to [`Request::Settings`].
    Settings {
        settings: NetworkSettings,
        /// The number of stored messages, for the question before a removal. It is never more than
        /// [`MOST_COUNTED`], because a longer count would take too long.
        messages: u64,
    },
    /// The settings file has a mistake, or is right again. The last good settings stay in use, and nothing
    /// writes to the file until the user repairs it.
    SettingsFile {
        mistake: Option<Mistake>,
    },
    /// Something happened while no window was open, and the user has to know it.
    Report {
        title: String,
        text: String,
    },
    /// The answer to [`Request::History`], from the oldest line to the newest.
    History {
        network: String,
        chat: String,
        lines: Vec<Line>,
        has_more: bool,
    },
    /// The answer to [`Request::Around`]. Without the line, there are no lines.
    Around {
        network: String,
        chat: String,
        line: i64,
        lines: Vec<Line>,
        has_older: bool,
        has_newer: bool,
    },
    /// The answer to [`Request::Newer`].
    Newer {
        network: String,
        chat: String,
        lines: Vec<Line>,
        has_newer: bool,
    },
    /// The answer to [`Request::Search`], with the newest line first.
    Found {
        number: u64,
        hits: Vec<Hit>,
        /// Older lines can fit too, and the search continues before this ID.
        next: Option<i64>,
    },
    /// The network and the name of each chat with messages, also of closed ones, and the bytes that they need.
    Stored {
        chats: Vec<(String, String)>,
        bytes: u64,
    },
    Counted {
        extent: Extent,
        messages: u64,
        /// The saved ones of them.
        saved: u64,
    },
    Exported {
        path: String,
        messages: u64,
        /// Why there is no file.
        problem: Option<String>,
    },
    /// A part of the history is gone. The window that asked gets the number of messages.
    Erased {
        extent: Extent,
        messages: Option<u64>,
    },
    /// The answer to [`Request::Members`]. It comes again after each change while the window shows them.
    Members {
        network: String,
        chat: String,
        members: Vec<Member>,
    },
    /// A part of the answer to [`Request::Channels`].
    Channels {
        network: String,
        /// The channels before this part belong to another list.
        is_first: bool,
        channels: Vec<ListedChannel>,
    },
    /// The end of [`Request::JoinAll`].
    Joined {
        network: String,
        /// The number of channels that let the user in.
        count: u32,
        refusals: Vec<Refusal>,
    },
    /// The window asks its user for the password of a channel, and then sends [`Request::Join`] with it.
    AskPassword {
        network: String,
        channel: String,
        /// The channel did not take the last one.
        is_wrong: bool,
    },
    /// The window opens the list of channels with this search, because its user asked for it.
    ShowChannels {
        network: String,
        search: String,
    },
    /// What the window can say about the list of channels. It follows the parts.
    ListState {
        network: String,
        /// When the list came from the server, in seconds since 1970.
        time: Option<i64>,
        is_loading: bool,
        /// Halfop waits for the word of the user, because the connection is metered.
        is_metered: bool,
        /// Why the server gives no new list.
        problem: Option<String>,
    },
    /// The answer to [`Request::Person`]. It comes to all windows after each change.
    Person {
        network: String,
        person: Box<Person>,
    },
    /// Everyone whom the user ignores. It comes to a new window and after each change.
    Ignored {
        people: Vec<Ignored>,
    },
    /// Other lines are visible in the chats of this network now, because the user ignores someone or no longer does. A
    /// window asks again for those that it shows.
    LinesChanged {
        network: String,
    },
    /// The window opens this chat, because its user asked for it.
    Open {
        network: String,
        chat: String,
    },
    /// Something that the user asked for did not work.
    Problem {
        network: Option<String>,
        chat: Option<String>,
        text: String,
    },
}

/// A channel in the list of all channels of a server.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct ListedChannel {
    pub name: String,
    pub members: u32,
    /// The topic without styles and colors.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub topic: String,
}

/// A mistake in the settings file.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct Mistake {
    pub path: String,
    /// The first line is 1.
    pub line: Option<u32>,
    pub text: String,
}

/// Whether a nick has only the characters that each server allows.
pub fn is_nick(nick: &str) -> bool {
    let is_sign = |letter: char| "[]\\`_^{|}".contains(letter);
    nick.starts_with(|first: char| first.is_ascii_alphabetic() || is_sign(first))
        && nick
            .chars()
            .all(|letter| letter.is_ascii_alphanumeric() || letter == '-' || is_sign(letter))
}

/// The settings of a network, as they are in the settings file.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub struct NetworkSettings {
    /// The name in the sidebar. No other network has it.
    pub name: String,
    pub host: String,
    #[serde(default = "tls_port")]
    pub port: u16,
    #[serde(default = "yes")]
    pub tls: bool,
    pub nick: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub second_nick: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub real_name: Option<String>,
    /// The account for the login. The keyring has its password.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account: Option<String>,
    #[serde(default)]
    pub channels: Vec<String>,
    /// Connects by itself when the background part starts.
    #[serde(default = "yes")]
    pub connect: bool,
}

const fn tls_port() -> u16 {
    6697
}

const fn yes() -> bool {
    true
}

/// The settings that belong to no network. Each part is a table in the settings file.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct Preferences {
    pub window: WindowSettings,
    pub messages: MessageSettings,
    pub notifications: NotificationSettings,
    pub privacy: PrivacySettings,
    pub connections: ConnectionSettings,
    /// The keys that the user chose for the actions in [`shortcuts::ACTIONS`]. An empty text means none.
    pub shortcuts: BTreeMap<String, String>,
    /// The chats with settings of their own. In the settings file, each one is a table.
    #[serde(rename = "chat", skip_serializing_if = "Vec::is_empty")]
    pub chats: Vec<ChatSettings>,
}

/// What one chat does otherwise than the others. A missing value follows the general setting, also after a change.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub struct ChatSettings {
    pub network: String,
    /// The channel or the person.
    pub name: String,
    /// See [`MessageSettings::monospace`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub monospace: Option<bool>,
    /// See [`PrivacySettings::send_typing`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub send_typing: Option<bool>,
    /// Each message in the channel notifies, as in a conversation.
    #[serde(default, skip_serializing_if = "is_false")]
    pub notify_always: bool,
    /// What a screen reader says of the new messages while the chat is open.
    #[serde(default, skip_serializing_if = "Reading::is_usual")]
    pub read_aloud: Reading,
}

/// The new messages that a screen reader says by itself.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Reading {
    /// Mentions in a channel, and all of a conversation.
    #[default]
    ForUser,
    All,
    Nothing,
}

impl Reading {
    #[expect(clippy::trivially_copy_pass_by_ref, reason = "serde wants it")]
    fn is_usual(&self) -> bool {
        *self == Self::default()
    }
}

impl ChatSettings {
    fn is_for(&self, network: &str, name: &str) -> bool {
        self.network == network && self.name.eq_ignore_ascii_case(name)
    }

    /// The chat does the same as all others.
    fn is_empty(&self) -> bool {
        let Self { network, name, .. } = self;
        *self == Self { network: network.clone(), name: name.clone(), ..Self::default() }
    }
}

impl Preferences {
    /// The own settings of a chat, if it has some.
    pub fn chat(&self, network: &str, name: &str) -> Option<&ChatSettings> {
        self.chats.iter().find(|chat| chat.is_for(network, name))
    }

    /// The same for a change. A chat without own settings gets empty ones, which [`Preferences::tidy`] removes again.
    pub fn chat_mut(&mut self, network: &str, name: &str) -> &mut ChatSettings {
        let place = self.chats.iter().position(|chat| chat.is_for(network, name));
        let place = place.unwrap_or_else(|| {
            let (network, name) = (network.to_owned(), name.to_owned());
            self.chats.push(ChatSettings { network, name, ..ChatSettings::default() });
            self.chats.len() - 1
        });
        &mut self.chats[place]
    }

    /// Removes the chats that do the same as all others.
    pub fn tidy(&mut self) {
        self.chats.retain(|chat| !chat.is_empty());
    }

    pub fn is_monospace(&self, network: &str, name: &str) -> bool {
        let own = self.chat(network, name).and_then(|chat| chat.monospace);
        own.unwrap_or(self.messages.monospace)
    }

    /// Whether others in this chat see that the user writes.
    pub fn sends_typing(&self, network: &str, name: &str) -> bool {
        let own = self.chat(network, name).and_then(|chat| chat.send_typing);
        own.unwrap_or(self.privacy.send_typing)
    }

    /// The first mistake, for which these settings cannot be used.
    pub fn mistake(&self) -> Option<PreferencesMistake> {
        let keywords = self.notifications.keywords.iter().enumerate();
        let keyword = keywords
            .filter_map(|(index, keyword)| Some((index, keyword.compile().err()?)))
            .map(|(index, text)| PreferencesMistake { place: Place::Keyword(index), text })
            .next();
        keyword.or_else(|| {
            let wrong = shortcuts::all(&self.shortcuts).err()?;
            Some(PreferencesMistake { place: Place::Shortcut(wrong.action), text: wrong.text })
        })
    }
}

/// A mistake in the settings that belong to no network.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PreferencesMistake {
    pub place: Place,
    pub text: String,
}

/// The setting with a mistake.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Place {
    /// The number of the keyword.
    Keyword(usize),
    /// The name of the action.
    Shortcut(String),
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default, deny_unknown_fields)]
pub struct WindowSettings {
    /// What happens when the user closes the window. Without an answer, the window asks.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub when_closed: Option<WhenClosed>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum WhenClosed {
    StayConnected,
    Quit,
}

/// How messages look, and what a copy of them has.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default, deny_unknown_fields)]
pub struct MessageSettings {
    /// Shows messages in the font for code.
    pub monospace: bool,
    /// Few colors for nicks, which stay different for people who see red or green poorly.
    pub few_colors: bool,
    /// The size of the messages in percent of the usual one.
    pub text_size: u16,
    /// Shows typed signs such as `:)` as emoji.
    pub emoji: bool,
    pub copy: CopyFormat,
}

impl Default for MessageSettings {
    fn default() -> Self {
        Self {
            monospace: false,
            few_colors: false,
            text_size: 100,
            emoji: true,
            copy: CopyFormat::default(),
        }
    }
}

/// The sizes of the text that the user can go through.
pub const TEXT_SIZES: [u16; 9] = [70, 80, 90, 100, 110, 125, 150, 175, 200];

/// What a copy of several messages has in each line.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum CopyFormat {
    #[default]
    TimeNickAndText,
    NickAndText,
    Text,
}

/// What other people learn about the user.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default, deny_unknown_fields)]
pub struct PrivacySettings {
    /// Others see the user as away while the screen is locked or nobody uses the computer.
    pub away_when_locked: bool,
    /// What others then read. Without a text of the user, it is "Away".
    #[serde(skip_serializing_if = "Option::is_none")]
    pub away_text: Option<String>,
    /// Tells other people when the user writes, on networks that support it.
    pub send_typing: bool,
    /// The message that others see when Halfop leaves a network.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub quit_text: Option<String>,
}

impl Default for PrivacySettings {
    fn default() -> Self {
        Self { away_when_locked: true, away_text: None, send_typing: false, quit_text: None }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default, deny_unknown_fields)]
pub struct ConnectionSettings {
    /// Starts with the session of the user, if a network connects by itself.
    pub start_at_login: bool,
    pub when_metered: WhenMetered,
}

/// What happens on a connection that costs money for its data, such as the one of a phone.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum WhenMetered {
    /// Stays connected, and asks before it loads much.
    #[default]
    LoadLess,
    NoDifference,
    /// Disconnects until another connection is there, or until the user connects.
    Disconnect,
}

impl Default for ConnectionSettings {
    fn default() -> Self {
        Self { start_at_login: true, when_metered: WhenMetered::default() }
    }
}

/// The settings for all notifications.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default, deny_unknown_fields)]
pub struct NotificationSettings {
    /// Without the text, a notification has only the person and the channel.
    pub show_text: bool,
    pub sound: bool,
    /// Words that count as the nick of the user.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub keywords: Vec<Keyword>,
}

impl Default for NotificationSettings {
    fn default() -> Self {
        Self { show_text: true, sound: false, keywords: Vec::new() }
    }
}

/// A word that the user wants to hear of, in all chats, in one network or in one channel.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub struct Keyword {
    pub text: String,
    /// The text is a regular expression.
    #[serde(default, skip_serializing_if = "is_false")]
    pub is_pattern: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub network: Option<String>,
    /// A channel of that network.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub channel: Option<String>,
}

#[expect(clippy::trivially_copy_pass_by_ref, reason = "serde wants it")]
const fn is_false(value: &bool) -> bool {
    !*value
}

impl Keyword {
    /// What the keyword looks for. Upper and lower case are the same, and a word matches only as a whole.
    ///
    /// The error is the reason in a few words.
    pub fn compile(&self) -> Result<Regex, String> {
        /// A pattern above this size could need too much memory. The library has no pattern that takes very long.
        const LIMIT: usize = 1 << 20;
        let text = self.text.trim();
        if text.is_empty() {
            return Err("A keyword needs a text".to_owned());
        }
        let pattern = if self.is_pattern {
            text.to_owned()
        } else {
            // A sign such as the plus in `c++` has no edge of a word beside it.
            let is_part = |letter: Option<char>| {
                letter.is_some_and(|letter| letter.is_alphanumeric() || letter == '_')
            };
            let edge = |is_edge| if is_edge { r"\b" } else { "" };
            let (start, end) = (is_part(text.chars().next()), is_part(text.chars().next_back()));
            format!("{}{}{}", edge(start), regex::escape(text), edge(end))
        };
        let result = RegexBuilder::new(&pattern).case_insensitive(true).size_limit(LIMIT).build();
        result.map_err(|error| match error {
            regex::Error::CompiledTooBig(_) => "The pattern is too large".to_owned(),
            // The last line has the reason, and those above it show the place.
            error => {
                let text = error.to_string();
                let reason = text.lines().last().unwrap_or_default();
                format!("The pattern has a mistake: {}", reason.trim_start_matches("error: "))
            }
        })
    }
}

/// A password on its way to the keyring. Its debug text hides it.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Password(pub String);

impl Debug for Password {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        f.write_str("Password(..)")
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct Network {
    pub name: String,
    pub nick: String,
    /// The account for the login, if there is one.
    pub account: Option<String>,
    pub state: State,
    /// A network that the user disconnected for a while comes back at this time, in seconds since 1970.
    #[serde(default)]
    pub offline_until: Option<i64>,
    /// The network is offline to save data, and comes back when the connection is no longer metered.
    #[serde(default)]
    pub saves_data: bool,
    /// The network did not confirm the login, so the channels wait for [`Request::JoinAnyway`].
    #[serde(default)]
    pub misses_login: bool,
    /// The name of the server, which finds the network of a link.
    #[serde(default)]
    pub host: String,
    pub chats: Vec<Chat>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum State {
    Offline,
    Connecting,
    Online,
    /// The connection is lost. The next attempt is at this time, in seconds since 1970.
    Waiting {
        until: i64,
        reason: String,
    },
    /// Another attempt needs a decision of the user.
    Refused {
        reason: String,
        #[serde(default)]
        cause: Cause,
    },
}

/// What the user can do about a refusal.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Cause {
    /// The login needs another account or password.
    #[default]
    Login,
    /// The network needs another nick.
    Nick,
    /// The network does not want the user. Another attempt with the same settings is possible.
    Ban,
}

#[expect(clippy::struct_excessive_bools, reason = "each of these facts is true or false by itself")]
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct Chat {
    /// The channel or the person. An empty name is the page of the network, with the texts of the server.
    pub name: String,
    pub is_channel: bool,
    /// The user is in the channel. For a conversation, it is always true.
    pub is_joined: bool,
    pub topic: String,
    /// The number of messages that the user has not seen.
    pub unread: u32,
    /// The number of these that mention the user.
    pub mentions: u32,
    /// The last line that the user has seen.
    pub seen: i64,
    /// While it is there, the chat reports less.
    #[serde(default)]
    pub mute: Option<Mute>,
    #[serde(default)]
    pub section: Section,
    /// Why the user is not in the channel, unless Halfop is on the way into it.
    #[serde(default)]
    pub outside: Option<Outside>,
    /// The person of this private chat is not on the network, so a message does not arrive.
    #[serde(default)]
    pub is_offline: bool,
    /// The newest message of someone new. The chat waits until the user answers or accepts it.
    #[serde(default)]
    pub request: Option<Line>,
    /// See [`ChatSettings::notify_always`].
    #[serde(default)]
    pub notifies_always: bool,
}

impl Chat {
    /// The number of unread messages for the user, which stands beside the chat. In a channel, these are the mentions,
    /// unless each message notifies.
    pub const fn count(&self) -> u32 {
        match self.mute {
            _ if self.request.is_some() => 0,
            Some(mute) if mute.has_mentions || !self.is_channel => 0,
            None if !self.is_channel || self.notifies_always => self.unread,
            _ => self.mentions,
        }
    }

    /// Whether the list marks the chat, because something in it is new.
    pub const fn is_new(&self) -> bool {
        self.count() > 0 || (self.unread > 0 && self.mute.is_none() && self.request.is_none())
    }
}

/// A quiet channel still reports mentions. A quiet conversation reports nothing.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct Mute {
    /// The end in seconds since 1970. Without it, the user ends it.
    pub until: Option<i64>,
    /// The mentions are quiet too.
    pub has_mentions: bool,
}

/// A channel of a list that did not let the user in.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct Refusal {
    pub channel: String,
    pub reason: String,
}

/// Why the user is not in a channel.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Outside {
    /// Someone removed the user, or the user left with another program.
    Left,
    /// The channel does not let the user in.
    Refused { reason: String },
    /// The channel needs a password that Halfop does not have.
    Password,
}

/// The part of the list in which a chat stands.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Section {
    /// Below its network, in the order of the user.
    #[default]
    Network,
    /// Above all networks. The first place is 0.
    Pinned { place: u32 },
    /// Hidden until a message mentions the user.
    Detached,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct Line {
    pub id: i64,
    /// Milliseconds since 1970.
    pub time: i64,
    pub nick: String,
    pub kind: Kind,
    pub text: String,
    #[serde(default)]
    pub is_own: bool,
    #[serde(default)]
    pub is_mention: bool,
    #[serde(default)]
    pub delivery: Delivery,
    /// The user saved the message with this note, which can be empty.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

/// How far a message of the user has come. A line of someone else is always `Sent`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Delivery {
    #[default]
    Sent,
    /// The message goes out by itself soon.
    Waiting,
    /// The user decides whether the message goes out again.
    Failed { reason: String },
    /// The same, but the message may have arrived. Another one could then appear twice.
    Unconfirmed,
}

impl Line {
    pub const fn position(&self) -> Position {
        Position { time: self.time, id: self.id }
    }
}

/// The part of the history that the user exports or deletes. Without any limit, this is all of it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct Extent {
    pub network: Option<String>,
    /// Only this chat of the network.
    pub chat: Option<String>,
    /// The first moment, and the first one after the end, in milliseconds since 1970.
    pub start: Option<i64>,
    pub end: Option<i64>,
}

impl Extent {
    /// Whether a line of this chat and time belongs to it.
    pub fn has(&self, network: &str, chat: &str, time: i64) -> bool {
        self.network.as_ref().is_none_or(|own| own == network)
            && self.chat.as_ref().is_none_or(|own| own == chat)
            && self.start.is_none_or(|start| time >= start)
            && self.end.is_none_or(|end| time < end)
    }
}

/// The form of an exported history.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Format {
    /// What people wrote, for reading.
    Text,
    /// Everything that is known about each line, for programs.
    Json,
}

/// What a search looks for.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct Query {
    /// Only this chat of this network.
    pub place: Option<(String, String)>,
    /// A line has each of the texts, and one of the nicks, networks and chats.
    pub wanted: Vec<Term>,
    /// A line has none of these.
    pub excluded: Vec<Term>,
    /// The first time, in milliseconds since 1970.
    pub start: Option<i64>,
    /// The time after the last one, in milliseconds since 1970.
    pub end: Option<i64>,
    /// Each hit has the messages above and below it.
    pub has_neighbors: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Term {
    /// A part of the text, in small or capital letters.
    Text(String),
    Nick(String),
    Network(String),
    /// A channel, also without its sign, or a person.
    Chat(String),
    /// The line has a link.
    Link,
    Mention,
    /// The line is in a private chat.
    Private,
    /// The user saved the line. A text can be in the note too.
    Saved,
    /// The user has not read the line, and its chat is open.
    Unread,
}

/// A line that a search found.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct Hit {
    pub network: String,
    pub chat: String,
    pub line: Line,
    /// The messages above and below the line, if the query wants them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub before: Option<Line>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub after: Option<Line>,
}

/// The place of a line in a chat. Lines are in the order of their time, and then of their ID.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Position {
    pub time: i64,
    pub id: i64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Kind {
    Message,
    Action,
    Notice,
    Join,
    Leave,
    Quit,
    Nick,
    Kick {
        who: String,
    },
    Mode,
    Topic,
    /// A notice from the server on the page of the network.
    Server,
    /// A line between the user and a service of the network, such as `NickServ`.
    Service,
    /// Someone offers a file, which Halfop does not take. The text is its name.
    File,
    /// A message whose text is gone, because its sender or an operator deleted it for everyone.
    Deleted {
        by: String,
    },
    /// The user was not in the channel until the time of the line.
    Absence {
        /// Milliseconds since 1970.
        since: i64,
        /// Without a line in between, several absences share one.
        is_one: bool,
    },
}

impl Kind {
    /// A person sent the line, so it counts as unread.
    pub const fn is_text(&self) -> bool {
        matches!(self, Self::Message | Self::Action | Self::Notice | Self::File)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct Member {
    pub nick: String,
    /// The sign of the highest role, such as `@`, or an empty text.
    pub sign: String,
    pub is_away: bool,
    #[serde(default)]
    pub is_starred: bool,
}

/// A person on a network, for the card with all that is known.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct Person {
    pub nick: String,
    /// The account at the moment, or the one of the last message.
    pub account: Option<String>,
    pub presence: Presence,
    /// This is the user.
    pub is_own: bool,
    pub is_starred: bool,
    /// The user does not see the messages of this person, and [`Person::last`] is empty.
    pub is_ignored: bool,
    /// The text that the user wrote about the person.
    pub note: String,
    /// The channels in which both are.
    pub channels: Vec<String>,
    /// The last messages, with the newest first.
    pub last: Vec<Hit>,
    pub details: Details,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Presence {
    /// The server has not said anything about the person.
    #[default]
    Unknown,
    Online,
    /// The text can be empty.
    Away {
        text: String,
    },
    Offline,
}

/// What the server and the program of a person say. Each part can be missing.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct Details {
    pub real_name: Option<String>,
    /// The user and the host, such as `~ada@example.org`.
    pub address: Option<String>,
    pub server: Option<String>,
    /// The answer to [`Request::AskProgram`].
    pub program: Option<String>,
    /// The person connects with TLS.
    pub is_encrypted: bool,
}

/// Someone whom the user ignores on a network.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct Ignored {
    pub network: String,
    pub name: String,
    /// The name is an account, and otherwise the nick of someone without one.
    pub is_account: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum PersonChange {
    Note(String),
    Star(bool),
    /// The messages of the person are stored and hidden until the user ends this.
    Ignore(bool),
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_message_is_one_line() {
        let request = Request::Say {
            network: "Test".to_owned(),
            chat: "#rust".to_owned(),
            text: "one\ntwo".to_owned(),
            is_plain: false,
        };
        let line = encode(&request).unwrap();
        assert_eq!(line.matches('\n').count(), 1);
        assert_eq!(decode::<Request>(&line).unwrap(), request);
    }

    #[test]
    fn a_password_stays_out_of_the_debug_text() {
        let password = Some(Password("secret".to_owned()));
        assert!(!format!("{password:?}").contains("secret"));
    }

    #[test]
    fn settings_need_only_a_name_a_host_and_a_nick() {
        let json = r#"{"name": "Test", "host": "irc.test", "nick": "ada"}"#;
        let settings: NetworkSettings = decode(json).unwrap();
        assert!(settings.tls && settings.connect);
        assert_eq!(settings.port, 6697);
        assert!(
            decode::<NetworkSettings>(r#"{"name": "a", "host": "b", "nick": "c", "tsl": false}"#)
                .is_err()
        );
    }

    #[test]
    fn a_quiet_chat_counts_only_what_it_still_reports() {
        let channel = Chat { is_channel: true, unread: 5, mentions: 2, ..Chat::default() };
        let person = Chat { unread: 3, ..Chat::default() };
        let quiet = |chat: &Chat, has_mentions| {
            let chat = Chat { mute: Some(Mute { until: None, has_mentions }), ..chat.clone() };
            (chat.count(), chat.is_new())
        };
        assert_eq!((channel.count(), person.count()), (2, 3));
        assert_eq!([quiet(&channel, false), quiet(&channel, true)], [(2, true), (0, false)]);
        assert_eq!([quiet(&person, false), quiet(&person, true)], [(0, false); 2]);
        let silent = Chat { mentions: 0, ..channel };
        assert!(silent.is_new());
        assert_eq!(quiet(&silent, false), (0, false));
    }

    #[test]
    fn a_nick_has_only_characters_that_each_server_allows() {
        for nick in ["ada", "[ada]", "_ada-9", "a^b`c{|}", "Ada\\"] {
            assert!(is_nick(nick), "{nick}");
        }
        for nick in ["", "José", "9ada", "-ada", "a b", "a.b", "ada!", "#ada", "a,b", "a\u{7}"] {
            assert!(!is_nick(nick), "{nick}");
        }
    }

    /// Without this, a window cannot tell the user that an older background part still runs.
    #[test]
    fn a_window_reads_the_greeting_of_each_version() {
        let first = r#"{"hello":{"version":1,"program":"Halfop 2026.12.0"}}"#;
        let later =
            r#"{"hello":{"version":9,"program":"Halfop","is_replaced":true,"mood":"good"}}"#;
        for (text, number) in [(first, 1), (later, 9)] {
            let notice = decode::<Notice>(text).unwrap();
            assert!(matches!(notice, Notice::Hello { version, .. } if version == number));
        }
        assert_eq!(encode(&Request::Quit).unwrap(), "\"quit\"\n", "each version understands this");
    }

    #[test]
    fn a_chat_keeps_only_settings_that_differ_from_the_general_ones() {
        let mut settings = Preferences::default();
        assert_eq!(settings.chat("Test", "#rust"), None);
        settings.chat_mut("Test", "#gtk").notify_always = true;
        settings.chat_mut("Test", "#Rust").read_aloud = Reading::All;
        settings.chat_mut("Other", "#rust");
        // A network does not care about the case of a name.
        settings.chat_mut("Test", "#rust").send_typing = Some(true);
        let rust = settings.chat("Test", "#RUST").unwrap();
        assert_eq!((rust.network.as_str(), rust.name.as_str()), ("Test", "#Rust"));
        assert_eq!((rust.read_aloud, rust.send_typing), (Reading::All, Some(true)));
        assert_eq!(settings.chat("Else", "#rust"), None);
        assert_eq!(settings.chats.len(), 3);
        settings.tidy();
        let names: Vec<_> = settings.chats.iter().map(|chat| chat.name.as_str()).collect();
        assert_eq!(names, ["#gtk", "#Rust"], "the one without a choice is gone");
    }

    #[test]
    fn a_setting_of_a_chat_wins_over_the_general_one() {
        for general in [false, true] {
            let mut settings = Preferences::default();
            settings.messages.monospace = general;
            settings.privacy.send_typing = general;
            let read = |settings: &Preferences, chat: &str| {
                (settings.is_monospace("Test", chat), settings.sends_typing("Test", chat))
            };
            assert_eq!(read(&settings, "#rust"), (general, general));
            let own = settings.chat_mut("Test", "#rust");
            (own.monospace, own.send_typing) = (Some(!general), Some(!general));
            assert_eq!(read(&settings, "#rust"), (!general, !general));
            assert_eq!(read(&settings, "#gtk"), (general, general));
        }
    }

    #[test]
    fn the_settings_of_a_chat_name_only_what_differs() {
        let mut own = ChatSettings {
            network: "Test".to_owned(),
            name: "#rust".to_owned(),
            ..ChatSettings::default()
        };
        assert_eq!(encode(&own).unwrap(), "{\"network\":\"Test\",\"name\":\"#rust\"}\n");
        own.notify_always = true;
        own.read_aloud = Reading::Nothing;
        let text = encode(&own).unwrap();
        assert!(text.contains(r#""notify-always":true,"read-aloud":"nothing""#), "{text}");
        assert_eq!(decode::<ChatSettings>(&text).unwrap(), own);
    }

    #[test]
    fn a_line_belongs_to_the_part_that_the_user_chose() {
        let all = Extent::default();
        assert!(all.has("Test", "#rust", 0));
        let part = Extent {
            network: Some("Test".to_owned()),
            chat: Some("#rust".to_owned()),
            start: Some(10),
            end: Some(20),
        };
        assert!(part.has("Test", "#rust", 10) && part.has("Test", "#rust", 19));
        assert!(!part.has("Test", "#rust", 9) && !part.has("Test", "#rust", 20));
        assert!(!part.has("Other", "#rust", 15) && !part.has("Test", "#gtk", 15));
    }

    #[test]
    fn only_what_a_person_sends_counts_as_text() {
        assert!([Kind::Message, Kind::Action, Kind::Notice, Kind::File].iter().all(Kind::is_text));
        assert!(!Kind::Join.is_text());
    }
}
