//! The state of the networks and of the open chat.

use std::collections::HashSet;

use halfop_link::{
    Chat, Delivery, Hit, Line, Member, Mistake, Network, NetworkSettings, Notice, Position,
    Preferences, Request,
};

use crate::rows::{Clock, Item, Rows, View, is_new};

/// The number of lines in one request.
const PAGE: u32 = 200;
/// The largest answer of the background part.
const LARGEST_PAGE: u32 = 1000;

/// Names a chat in a network.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Place {
    pub network: String,
    pub chat: String,
}

/// The lines that the window waits for. Another answer belongs to a request that no longer matters.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Answer {
    History,
    /// A line with those around it.
    Around(i64),
    Newer,
}

/// The chat that the window shows.
#[derive(Debug)]
pub struct OpenChat {
    pub place: Place,
    pub items: Vec<Item>,
    /// The first item that the rows do not show as it is now.
    changed: usize,
    /// The last line that the user saw before the word "New". A chat without this word moves it on.
    pub seen: i64,
    /// A line that has the word "New" above it or further up. The word stays there until the user leaves the chat.
    new: Option<i64>,
    /// The last line that was visible since then.
    reached: i64,
    /// The rows of people whose names are visible.
    opened: HashSet<i64>,
    pub members: Vec<Member>,
    pub has_more: bool,
    /// The history has newer lines than the last one here, because the user went to an old one.
    pub has_newer: bool,
    /// An answer with lines is on its way.
    pub awaits: Option<Answer>,
    /// The first answer has come.
    pub is_ready: bool,
}

/// The part of the window that a notice changed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Change {
    /// A connection to the background part starts.
    Background(Background),
    /// The background part sent all its networks.
    Networks,
    /// Networks or chats came, went or changed.
    Sidebar,
    /// A network is new or has changed. The old name is there if the user gave it another one.
    Network {
        name: String,
        old: Option<String>,
    },
    /// The first lines of the open chat are there.
    FirstLines,
    /// The open chat has other lines.
    Lines,
    /// Older lines came above the visible ones.
    OlderLines,
    /// Newer lines came below the last one.
    NewerLines,
    /// The open chat shows this line with those around it.
    LinesAround(i64),
    /// The line that the user wants to see is no longer in the history.
    LineGone,
    Members,
    /// The user asked for this chat, and it is there now.
    Open(Place),
    /// An error without a chat of its own.
    Problem(String),
    /// The background part did not take this text, so the user gets it back.
    Returned {
        place: Place,
        text: String,
        reason: String,
    },
    /// The settings of a network for its form, with the number of its stored messages.
    Settings {
        settings: NetworkSettings,
        messages: u64,
    },
    /// The settings file has a mistake, or is right again.
    SettingsFile,
    /// The answer to a search.
    Found {
        number: u64,
        hits: Vec<Hit>,
        next: Option<i64>,
    },
    /// Something that happened while no window was open.
    Report {
        title: String,
        text: String,
    },
}

/// The program that runs in the background.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Background {
    #[default]
    Current,
    /// An update replaced it, but this window still understands it.
    Old,
    /// The window cannot read its messages.
    Foreign,
}

#[derive(Debug, Default)]
pub struct Model {
    pub networks: Vec<Network>,
    pub open: Option<OpenChat>,
    /// The user reads the newest messages of the open chat in the active window.
    pub is_read: bool,
    /// The old and the new name of a network, until the background part has removed the old one.
    pub renamed: Option<(String, String)>,
    /// The settings that belong to no network, once the background part has sent them.
    pub preferences: Option<Preferences>,
    /// What is wrong in the settings file.
    pub mistake: Option<Mistake>,
    /// The background part has sent its networks, so an empty list means that there are none.
    pub is_known: bool,
}

impl Model {
    pub fn network(&self, name: &str) -> Option<&Network> {
        self.networks.iter().find(|network| network.name == name)
    }

    pub fn chat(&self, place: &Place) -> Option<&Chat> {
        self.network(&place.network)?.chats.iter().find(|chat| chat.name == place.chat)
    }

    /// All chats in the order of the sidebar.
    pub fn places(&self) -> impl Iterator<Item = Place> {
        self.networks.iter().flat_map(|network| {
            network
                .chats
                .iter()
                .map(|chat| Place { network: network.name.clone(), chat: chat.name.clone() })
        })
    }

    /// The names of all chats without the pages of the networks. The network of the open chat is first.
    pub fn names(&self) -> Vec<String> {
        let open = self.open.as_ref().map(|open| &open.place.network);
        let mut places: Vec<_> = self.places().filter(|place| !place.chat.is_empty()).collect();
        places.sort_by_key(|place| Some(&place.network) != open);
        let mut names: Vec<String> = Vec::with_capacity(places.len());
        for Place { chat, .. } in places {
            if !names.contains(&chat) {
                names.push(chat);
            }
        }
        names
    }

    /// Opens a chat at one of its lines or at its end, and returns the requests for its content.
    pub fn open(&mut self, place: Place, line: Option<i64>) -> Vec<Request> {
        let Some(chat) = self.chat(&place) else { return Vec::new() };
        let limit = chat.unread.saturating_add(50).clamp(PAGE, LARGEST_PAGE);
        let Place { network, chat: name } = place.clone();
        let lines = match line {
            Some(line) => Request::Around { network, chat: name, line, limit: PAGE },
            None => Request::History { network, chat: name, before: None, limit },
        };
        // An answer without people for a private chat empties the list.
        let members = Request::Members { network: place.network.clone(), chat: place.chat.clone() };
        self.open = Some(OpenChat {
            seen: chat.seen,
            new: None,
            reached: chat.seen,
            place,
            items: Vec::new(),
            changed: 0,
            opened: HashSet::new(),
            members: Vec::new(),
            has_more: false,
            has_newer: false,
            awaits: Some(line.map_or(Answer::History, Answer::Around)),
            is_ready: false,
        });
        vec![lines, members]
    }

    /// Requests a line of the open chat that is not loaded.
    pub fn load_around(&mut self, line: i64) -> Option<Request> {
        let open = self.open.as_mut().filter(|open| open.awaits.is_none())?;
        open.awaits = Some(Answer::Around(line));
        let Place { network, chat } = open.place.clone();
        Some(Request::Around { network, chat, line, limit: PAGE })
    }

    /// Requests the lines below the last one.
    pub fn load_newer(&mut self) -> Option<Request> {
        let open = self.open.as_mut().filter(|open| open.has_newer && open.awaits.is_none())?;
        let after = open.lines().last()?.position();
        open.awaits = Some(Answer::Newer);
        let Place { network, chat } = open.place.clone();
        Some(Request::Newer { network, chat, after, limit: PAGE })
    }

    /// Requests the lines above the first one, and many of them while the known ones do not fill the window.
    pub fn load_older(&mut self, is_full: bool) -> Option<Request> {
        let open = self.open.as_mut().filter(|open| open.has_more && open.awaits.is_none())?;
        open.awaits = Some(Answer::History);
        Some(Request::History {
            network: open.place.network.clone(),
            chat: open.place.chat.clone(),
            before: open.first(),
            limit: if is_full { PAGE } else { LARGEST_PAGE },
        })
    }

    /// Reports the visible lines of the open chat as read.
    pub fn see(&mut self) -> Option<Request> {
        let open = self.open.as_ref()?;
        let last = open.reached;
        let place = open.place.clone();
        let network = self.networks.iter_mut().find(|network| network.name == place.network)?;
        let chat = network.chats.iter_mut().find(|chat| chat.name == place.chat)?;
        if last <= chat.seen {
            return None;
        }
        // The answer confirms it. Until then, a second report would say the same.
        chat.seen = last;
        Some(Request::Seen { network: place.network, chat: place.chat, line: last })
    }

    pub fn apply(&mut self, notice: Notice, now: i64) -> Option<Change> {
        match notice {
            Notice::Hello { version, is_replaced, .. } => {
                (self.mistake, self.is_known) = (None, false);
                Some(Change::Background(if version != halfop_link::VERSION {
                    Background::Foreign
                } else if is_replaced {
                    Background::Old
                } else {
                    Background::Current
                }))
            }
            Notice::Preferences { preferences } => {
                self.preferences = Some(preferences);
                None
            }
            Notice::Networks { networks } => {
                self.networks = networks;
                self.networks.iter_mut().for_each(|network| sort(&mut network.chats));
                self.is_known = true;
                Some(Change::Networks)
            }
            Notice::Network { network } => Some(self.add(network)),
            Notice::NetworkRemoved { network } => {
                self.renamed.take_if(|(old, _)| *old == network);
                self.networks.retain(|other| other.name != network);
                self.open.take_if(|open| open.place.network == network);
                Some(Change::Sidebar)
            }
            Notice::Chat { network, chat } => {
                let network = self.networks.iter_mut().find(|other| other.name == network)?;
                match network.chats.iter_mut().find(|other| other.name == chat.name) {
                    Some(old) => *old = chat,
                    None => network.chats.push(chat),
                }
                sort(&mut network.chats);
                Some(Change::Sidebar)
            }
            Notice::ChatClosed { network, chat } => {
                let place = Place { network, chat };
                let network = self.networks.iter_mut().find(|other| other.name == place.network)?;
                network.chats.retain(|other| other.name != place.chat);
                self.open.take_if(|open| open.place == place);
                Some(Change::Sidebar)
            }
            Notice::Line { network, chat, line } => {
                // Without the first answer, the line would be there twice.
                let is_read = self.is_read;
                let open = self.opened(&network, &chat).filter(|open| open.is_ready)?;
                // The line comes later with those between it and the last one here.
                if !open.has_newer {
                    open.mark([&line], is_read);
                    open.add(line);
                }
                Some(Change::Lines)
            }
            Notice::LineChanged { network, chat, line } => {
                self.opened(&network, &chat)?.replace(line).then_some(Change::Lines)
            }
            Notice::LineRemoved { network, chat, line } => {
                let open = self.opened(&network, &chat)?;
                let place = open.place_of(line)?;
                open.items.remove(place);
                open.change(place);
                Some(Change::Lines)
            }
            Notice::Returned { network, chat, text, reason } => {
                Some(Change::Returned { place: Place { network, chat }, text, reason })
            }
            Notice::Settings { settings, messages } => {
                Some(Change::Settings { settings, messages })
            }
            Notice::SettingsFile { mistake } => {
                self.mistake = mistake;
                // Until the networks are there, the window cannot know where to show it.
                self.is_known.then_some(Change::SettingsFile)
            }
            Notice::Report { title, text } => Some(Change::Report { title, text }),
            Notice::History { .. }
            | Notice::Around { .. }
            | Notice::Newer { .. }
            | Notice::Members { .. } => self.take_content(notice),
            Notice::Found { number, hits, next } => Some(Change::Found { number, hits, next }),
            Notice::Open { network, chat } => {
                let place = Place { network, chat };
                self.chat(&place).is_some().then_some(Change::Open(place))
            }
            Notice::Problem { network, chat, text } => {
                if let (Some(network), Some(chat)) = (network, chat)
                    && let Some(open) = self.opened(&network, &chat)
                {
                    open.change(open.items.len());
                    open.items.push(Item::Problem { time: now, text });
                    return Some(Change::Lines);
                }
                self.renamed = None;
                Some(Change::Problem(text))
            }
        }
    }

    /// Adds the lines and the members that the window asked for to the open chat.
    fn take_content(&mut self, notice: Notice) -> Option<Change> {
        match notice {
            Notice::History { network, chat, lines, has_more } => {
                let open = self.awaiting(&network, &chat, Answer::History)?;
                Some(open.add_older(lines, has_more))
            }
            Notice::Around { network, chat, line, lines, has_older, has_newer } => {
                let open = self.awaiting(&network, &chat, Answer::Around(line))?;
                if lines.is_empty() {
                    return Some(Change::LineGone);
                }
                open.show_around(lines, has_older, has_newer);
                Some(Change::LinesAround(line))
            }
            Notice::Newer { network, chat, lines, has_newer } => {
                self.awaiting(&network, &chat, Answer::Newer)?.add_newer(lines, has_newer);
                Some(Change::NewerLines)
            }
            Notice::Members { network, chat, members } => {
                self.opened(&network, &chat)?.members = members;
                Some(Change::Members)
            }
            _ => None,
        }
    }

    /// Takes note of a request that gives a network another name.
    pub fn expect_name(&mut self, old: &str, new: &str) {
        self.renamed = (old != new).then(|| (old.to_owned(), new.to_owned()));
    }

    /// Adds a network, or replaces what was known about it.
    fn add(&mut self, mut network: Network) -> Change {
        sort(&mut network.chats);
        let name = network.name.clone();
        let old = self.renamed.as_ref().filter(|(_, new)| *new == name).map(|(old, _)| old.clone());
        if let Some(old) = &old {
            self.rename(old, &name);
        }
        match self.networks.iter_mut().find(|other| other.name == name) {
            Some(old) => *old = network,
            None => self.networks.push(network),
        }
        Change::Network { name, old }
    }

    fn rename(&mut self, old: &str, new: &str) {
        if let Some(network) = self.networks.iter_mut().find(|network| network.name == old) {
            new.clone_into(&mut network.name);
        }
        if let Some(open) = self.open.as_mut().filter(|open| open.place.network == old) {
            new.clone_into(&mut open.place.network);
        }
    }

    fn opened(&mut self, network: &str, chat: &str) -> Option<&mut OpenChat> {
        self.open.as_mut().filter(|open| open.place.network == network && open.place.chat == chat)
    }

    /// The open chat, if it waits for this answer.
    fn awaiting(&mut self, network: &str, chat: &str, answer: Answer) -> Option<&mut OpenChat> {
        let open = self.opened(network, chat)?;
        open.awaits.take_if(|awaited| *awaited == answer).map(|_| open)
    }
}

impl OpenChat {
    fn lines(&self) -> impl Iterator<Item = &Line> {
        self.items.iter().filter_map(|item| match item {
            Item::Line(line) => Some(line),
            Item::Problem { .. } => None,
        })
    }

    /// The people of the chat. Those who wrote last are first, then the other members.
    pub fn people(&self) -> Vec<String> {
        let mut known = HashSet::new();
        let writers = self.lines().filter(|line| line.kind.is_text()).map(|line| &line.nick);
        let writers: Vec<_> = writers.collect();
        let all = writers.into_iter().rev().chain(self.members.iter().map(|member| &member.nick));
        all.filter(|nick| !nick.is_empty() && known.insert((*nick).clone())).cloned().collect()
    }

    /// Takes note of the last visible line. Without one, the user reads the end of the chat.
    pub fn reach(&mut self, last: Option<i64>) {
        let last = last.or_else(|| self.lines().map(|line| line.id).max());
        self.reached = self.reached.max(last.unwrap_or_default());
    }

    /// The number of messages that the server does not have yet.
    pub fn waiting(&self) -> usize {
        self.lines().filter(|line| line.delivery == Delivery::Waiting).count()
    }

    /// The messages of other people that were never visible.
    pub fn news(&self) -> impl Iterator<Item = &Line> {
        self.lines().filter(|line| line.id > self.reached && !line.is_own && line.kind.is_text())
    }

    /// Decides whether one of these new lines gets the word "New" above it.
    fn mark<'a>(&mut self, lines: impl IntoIterator<Item = &'a Line>, is_read: bool) {
        for line in lines {
            if is_read && self.new.is_none() {
                self.seen = self.seen.max(line.id);
            }
            self.new = self.new.or_else(|| is_new(line, self.seen).then_some(line.id));
        }
    }

    pub fn has_line(&self, line: i64) -> bool {
        self.place_of(line).is_some()
    }

    fn first(&self) -> Option<Position> {
        self.lines().next().map(Line::position)
    }

    /// Shows the new state of a line, if the chat has it.
    fn replace(&mut self, line: Line) -> bool {
        let place = self.place_of(line.id);
        if let Some(place) = place {
            self.items[place] = Item::Line(line);
            self.change(place);
        }
        place.is_some()
    }

    /// Adds a line at its time. A server can send old lines late.
    fn add(&mut self, line: Line) {
        let position = line.position();
        let is_before = |item: &Item| match item {
            Item::Line(other) => other.position() <= position,
            Item::Problem { time, .. } => *time <= position.time,
        };
        let place = self.items.iter().rposition(is_before).map_or(0, |place| place + 1);
        self.items.insert(place, Item::Line(line));
        self.change(place);
    }

    /// Adds an answer with lines above the known ones.
    fn add_older(&mut self, lines: Vec<Line>, has_more: bool) -> Change {
        // Without a line, the next answer would be the same.
        self.has_more = has_more && !lines.is_empty();
        self.mark(&lines, false);
        self.items.splice(0..0, lines.into_iter().map(Item::Line));
        self.change(0);
        if std::mem::replace(&mut self.is_ready, true) {
            Change::OlderLines
        } else {
            Change::FirstLines
        }
    }

    /// Shows another part of the chat.
    fn show_around(&mut self, lines: Vec<Line>, has_older: bool, has_newer: bool) {
        self.mark(&lines, false);
        self.items = lines.into_iter().map(Item::Line).collect();
        (self.has_more, self.has_newer, self.is_ready) = (has_older, has_newer, true);
        self.change(0);
    }

    /// Adds an answer with lines below the known ones.
    fn add_newer(&mut self, lines: Vec<Line>, has_newer: bool) {
        self.has_newer = has_newer;
        self.mark(&lines, false);
        for line in lines {
            self.add(line);
        }
    }

    /// The changed lines are mostly at the end.
    fn place_of(&self, line: i64) -> Option<usize> {
        self.items.iter().rposition(|item| matches!(item, Item::Line(other) if other.id == line))
    }

    /// Takes note of an item that is another one now, or at another place.
    pub fn change(&mut self, place: usize) {
        self.changed = self.changed.min(place);
    }

    /// Shows the names of the people whose row starts with a line, or hides them again.
    pub fn toggle_people(&mut self, first: i64) {
        if !self.opened.remove(&first) {
            self.opened.insert(first);
        }
        self.change(self.place_of(first).unwrap_or_default());
    }

    /// Brings the rows up to date, and returns the number of rows that stay at the top.
    pub fn fill(&mut self, rows: &mut Rows, clock: &Clock) -> usize {
        let first = std::mem::replace(&mut self.changed, self.items.len());
        rows.update(&self.items, first, View { seen: Some(self.seen), opened: &self.opened, clock })
    }
}

/// The page of the network is first, then the channels, then the people.
fn sort(chats: &mut [Chat]) {
    chats.sort_by_key(|chat| (!chat.name.is_empty(), !chat.is_channel));
}

#[cfg(test)]
mod tests {
    use halfop_link::{Delivery, Kind, State, VERSION};

    use super::*;

    fn chat(name: &str, unread: u32) -> Chat {
        Chat {
            name: name.to_owned(),
            is_channel: name.starts_with('#'),
            is_joined: true,
            topic: String::new(),
            unread,
            mentions: 0,
            seen: 10,
        }
    }

    fn network(name: &str) -> Network {
        Network {
            name: name.to_owned(),
            nick: "ada".to_owned(),
            account: None,
            state: State::Online,
            offline_until: None,
            misses_login: false,
            chats: vec![chat("ben", 0), chat("#rust", 700), chat("", 0)],
        }
    }

    fn line(id: i64, time: i64) -> Line {
        Line {
            id,
            time,
            nick: "ben".to_owned(),
            kind: Kind::Message,
            text: id.to_string(),
            is_own: false,
            is_mention: false,
            delivery: Delivery::Sent,
        }
    }

    fn rust() -> Place {
        Place { network: "Test".to_owned(), chat: "#rust".to_owned() }
    }

    fn model() -> Model {
        let mut model = Model::default();
        model.apply(Notice::Networks { networks: vec![network("Test")] }, 0);
        model.open(rust(), None);
        model
    }

    fn history(model: &mut Model, lines: Vec<Line>, has_more: bool) -> Option<Change> {
        let Place { network, chat } = rust();
        // A test does not have to ask for older lines first.
        let open = model.open.as_mut().unwrap();
        open.awaits.get_or_insert(Answer::History);
        model.apply(Notice::History { network, chat, lines, has_more }, 0)
    }

    fn new_line(model: &mut Model, line: Line) -> Option<Change> {
        let Place { network, chat } = rust();
        model.apply(Notice::Line { network, chat, line }, 0)
    }

    fn ids(model: &Model) -> Vec<i64> {
        model.open.as_ref().unwrap().lines().map(|line| line.id).collect()
    }

    #[test]
    fn waiting_messages_are_counted_until_the_server_has_them() {
        let mut model = model();
        let own = |id, delivery| Line { is_own: true, delivery, ..line(id, 0) };
        let failed = Delivery::Failed { reason: "Muted".to_owned() };
        let lines = vec![own(1, failed), own(2, Delivery::Waiting), own(3, Delivery::Waiting)];
        history(&mut model, lines, false);
        let waiting = |model: &Model| model.open.as_ref().unwrap().waiting();
        assert_eq!(waiting(&model), 2);
        let Place { network, chat } = rust();
        let line = own(2, Delivery::Sent);
        assert_eq!(
            model.apply(Notice::LineChanged { network, chat, line }, 0),
            Some(Change::Lines)
        );
        assert_eq!(waiting(&model), 1);
    }

    #[test]
    fn only_a_known_chat_opens() {
        let mut model = model();
        let open = |chat: &str| Notice::Open { network: "Test".to_owned(), chat: chat.to_owned() };
        assert_eq!(model.apply(open("#rust"), 0), Some(Change::Open(rust())));
        assert_eq!(model.apply(open("#other"), 0), None);
    }

    #[test]
    fn a_network_has_its_page_then_channels_then_people() {
        let names: Vec<_> = model().places().map(|place| place.chat).collect();
        assert_eq!(names, ["", "#rust", "ben"]);
    }

    #[test]
    fn an_opened_chat_asks_for_all_unread_lines() {
        let requests = model().open(rust(), None);
        assert!(matches!(requests[0], Request::History { limit: 750, before: None, .. }));
        assert!(matches!(requests[1], Request::Members { .. }));
        let nowhere = Place { chat: "#gone".to_owned(), ..rust() };
        assert_eq!(model().open(nowhere, None), []);
    }

    #[test]
    fn a_line_that_comes_before_the_history_is_not_there_twice() {
        let mut model = model();
        assert_eq!(new_line(&mut model, line(12, 2)), None);
        let first = history(&mut model, vec![line(11, 1), line(12, 2)], true);
        assert_eq!(first, Some(Change::FirstLines));
        assert_eq!(new_line(&mut model, line(13, 3)), Some(Change::Lines));
        assert_eq!(ids(&model), [11, 12, 13]);
    }

    #[test]
    fn older_lines_load_once_and_until_the_start() {
        let mut model = model();
        assert_eq!(model.load_older(true), None, "the first answer is still on its way");
        history(&mut model, vec![line(11, 5)], true);
        let before = Some(Position { time: 5, id: 11 });
        assert!(
            matches!(model.load_older(true), Some(Request::History { before: b, .. }) if b == before)
        );
        assert_eq!(model.load_older(true), None);
        assert_eq!(history(&mut model, vec![line(9, 4)], false), Some(Change::OlderLines));
        assert_eq!(ids(&model), [9, 11]);
        assert_eq!(model.load_older(true), None);
    }

    #[test]
    fn many_older_lines_load_while_the_window_is_not_full() {
        let mut model = model();
        history(&mut model, vec![line(11, 5)], true);
        let limit = |request| match request {
            Some(Request::History { limit, .. }) => limit,
            _ => 0,
        };
        assert_eq!(limit(model.load_older(false)), LARGEST_PAGE);
        history(&mut model, vec![line(9, 4)], true);
        assert_eq!(limit(model.load_older(true)), PAGE);
        history(&mut model, Vec::new(), true);
        assert_eq!(model.load_older(false), None, "an empty answer cannot repeat for ever");
    }

    #[test]
    fn a_message_that_the_user_reads_is_not_new() {
        let mut model = model();
        history(&mut model, vec![line(9, 1), line(10, 2)], false);
        let mut add = |is_read, line: Line| {
            model.is_read = is_read;
            new_line(&mut model, line);
            let open = model.open.as_ref().unwrap();
            let new = open.lines().find(|line| is_new(line, open.seen));
            new.map(|line| line.id)
        };
        assert_eq!(add(true, line(11, 3)), None);
        assert_eq!(add(false, Line { is_own: true, ..line(12, 4) }), None);
        assert_eq!(add(true, line(13, 5)), None);
        assert_eq!(add(false, line(14, 6)), Some(14));
        assert_eq!(add(true, line(15, 7)), Some(14), "the word stays at its place");
        assert_eq!(add(false, line(16, 8)), Some(14));
    }

    #[test]
    fn a_late_line_goes_to_its_time() {
        let mut model = model();
        history(&mut model, vec![line(11, 10), line(12, 30)], false);
        new_line(&mut model, line(13, 20));
        new_line(&mut model, line(14, 5));
        assert_eq!(ids(&model), [14, 11, 13, 12]);
    }

    #[test]
    fn the_end_of_a_chat_is_seen_once() {
        let mut model = model();
        assert_eq!(model.see(), None);
        history(&mut model, vec![line(9, 1), line(12, 2)], false);
        assert_eq!(model.see(), None, "nothing was visible yet");
        model.open.as_mut().unwrap().reach(None);
        assert!(matches!(model.see(), Some(Request::Seen { line: 12, .. })));
        assert_eq!(model.see(), None);
    }

    #[test]
    fn only_visible_lines_are_seen() {
        let mut model = model();
        let own = Line { is_own: true, ..line(14, 4) };
        history(&mut model, vec![line(9, 1), line(12, 2), line(13, 3), own, line(15, 5)], false);
        let news = |model: &Model| -> Vec<i64> {
            model.open.as_ref().unwrap().news().map(|line| line.id).collect()
        };
        assert_eq!(news(&model), [12, 13, 15]);
        model.open.as_mut().unwrap().reach(Some(12));
        assert_eq!(news(&model), [13, 15]);
        assert!(matches!(model.see(), Some(Request::Seen { line: 12, .. })));
        // The user scrolls up again.
        model.open.as_mut().unwrap().reach(Some(9));
        assert_eq!(news(&model), [13, 15]);
        assert_eq!(model.see(), None);
    }

    #[test]
    fn a_problem_is_in_its_chat_or_nowhere() {
        let mut model = model();
        let Place { network, chat } = rust();
        let text = "Not sent".to_owned();
        let notice =
            |chat| Notice::Problem { network: Some(network.clone()), chat, text: text.clone() };
        assert_eq!(model.apply(notice(Some(chat)), 7), Some(Change::Lines));
        assert_eq!(
            model.open.as_ref().unwrap().items,
            [Item::Problem { time: 7, text: text.clone() }]
        );
        assert_eq!(model.apply(notice(None), 7), Some(Change::Problem(text.clone())));
        let other = Some("ben".to_owned());
        assert_eq!(model.apply(notice(other), 7), Some(Change::Problem(text.clone())));
    }

    #[test]
    fn a_closed_chat_is_no_longer_open() {
        let mut model = model();
        let Place { network, chat } = rust();
        model.apply(Notice::ChatClosed { network, chat }, 0);
        assert!(model.open.is_none());
        assert_eq!(model.places().count(), 2);
        model.open(Place { chat: "ben".to_owned(), ..rust() }, None);
        model.apply(Notice::NetworkRemoved { network: "Test".to_owned() }, 0);
        assert!(model.open.is_none() && model.networks.is_empty());
    }

    #[test]
    fn a_network_with_a_new_name_keeps_its_place_and_its_open_chat() {
        let mut model = model();
        model.apply(Notice::Network { network: network("Other") }, 0);
        history(&mut model, vec![line(11, 1)], false);
        model.expect_name("Test", "Work");
        let work = || "Work".to_owned();
        let old = Some("Test".to_owned());
        let change = model.apply(Notice::Network { network: network("Work") }, 0);
        assert_eq!(change, Some(Change::Network { name: work(), old }));
        model.apply(Notice::NetworkRemoved { network: "Test".to_owned() }, 0);
        let names: Vec<_> = model.networks.iter().map(|network| &*network.name).collect();
        assert_eq!(names, ["Work", "Other"]);
        assert_eq!(model.open.as_ref().unwrap().place.network, "Work");
        assert_eq!(ids(&model), [11]);
    }

    fn around(line: i64, lines: Vec<Line>, has_older: bool, has_newer: bool) -> Notice {
        let Place { network, chat } = rust();
        Notice::Around { network, chat, line, lines, has_older, has_newer }
    }

    #[test]
    fn an_old_line_replaces_the_part_of_the_chat() {
        let mut model = model();
        history(&mut model, vec![line(80, 8), line(81, 8)], true);
        let Place { network, chat } = rust();
        let request = Request::Around { network, chat, line: 20, limit: PAGE };
        assert_eq!(model.load_around(20), Some(request));
        assert_eq!(model.load_around(30), None, "one answer after the other");
        let lines = vec![line(19, 1), line(20, 1), line(21, 2)];
        assert_eq!(model.apply(around(30, lines.clone(), true, true), 0), None, "another line");
        assert_eq!(model.apply(around(20, lines, true, true), 0), Some(Change::LinesAround(20)));
        assert_eq!(ids(&model), [19, 20, 21]);
        // The chat goes on in both directions.
        assert!(matches!(model.load_older(true), Some(Request::History { before: Some(_), .. })));
        history(&mut model, vec![line(18, 1)], false);
        let Some(Request::Newer { after, .. }) = model.load_newer() else { panic!() };
        assert_eq!(after, line(21, 2).position());
        let Place { network, chat } = rust();
        let newer = |lines, has_newer| {
            let (network, chat) = (network.clone(), chat.clone());
            Notice::Newer { network, chat, lines, has_newer }
        };
        let live = Notice::Line { network: network.clone(), chat: chat.clone(), line: line(82, 9) };
        model.apply(live.clone(), 0);
        assert_eq!(ids(&model), [18, 19, 20, 21], "the lines before it are not here yet");
        let rest = vec![line(80, 8), line(81, 8)];
        assert_eq!(model.apply(newer(rest, false), 0), Some(Change::NewerLines));
        assert_eq!(model.load_newer(), None);
        model.apply(live, 0);
        assert_eq!(ids(&model), [18, 19, 20, 21, 80, 81, 82]);
    }

    #[test]
    fn a_chat_can_open_at_a_line() {
        let mut model = model();
        let requests = model.open(rust(), Some(20));
        assert!(matches!(requests[0], Request::Around { line: 20, .. }), "{requests:?}");
        assert_eq!(model.apply(around(20, Vec::new(), false, false), 0), Some(Change::LineGone));
        // The answer to the first request comes after the user has gone on to the end.
        model.open(rust(), Some(21));
        model.open(rust(), None);
        assert_eq!(model.apply(around(21, vec![line(21, 1)], true, true), 0), None);
        history(&mut model, vec![line(80, 8)], true);
        assert_eq!(ids(&model), [80]);
    }

    #[test]
    fn a_mistake_waits_for_the_networks_and_ends_with_its_background_part() {
        let mut model = Model::default();
        let hello =
            || Notice::Hello { version: VERSION, program: String::new(), is_replaced: false };
        let file = |mistake| Notice::SettingsFile { mistake };
        let mistake =
            Mistake { path: "settings.toml".to_owned(), line: Some(12), text: "No".to_owned() };
        model.apply(hello(), 0);
        assert_eq!(model.apply(file(Some(mistake.clone())), 0), None, "no networks yet");
        model.apply(Notice::Networks { networks: Vec::new() }, 0);
        assert_eq!(model.mistake.as_ref(), Some(&mistake));
        assert_eq!(model.apply(file(None), 0), Some(Change::SettingsFile));
        assert_eq!(model.mistake, None, "the user has repaired it");
        model.apply(file(Some(mistake)), 0);
        model.apply(hello(), 0);
        assert_eq!(model.mistake, None, "a new background part reads the file again");
    }

    #[test]
    fn a_refused_name_changes_nothing() {
        let mut model = model();
        model.expect_name("Test", "Work");
        let text = "Not saved".to_owned();
        model.apply(Notice::Problem { network: Some("Test".to_owned()), chat: None, text }, 0);
        model.apply(Notice::NetworkRemoved { network: "Test".to_owned() }, 0);
        assert!(model.networks.is_empty() && model.open.is_none());
    }

    #[test]
    fn another_version_is_noticed() {
        let mut model = Model::default();
        for (version, is_replaced, background) in [
            (VERSION, false, Background::Current),
            (VERSION, true, Background::Old),
            (VERSION + 1, true, Background::Foreign),
        ] {
            let hello = Notice::Hello { version, program: String::new(), is_replaced };
            assert_eq!(model.apply(hello, 0), Some(Change::Background(background)));
        }
    }
}
