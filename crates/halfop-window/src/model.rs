//! The state of the networks, of the open chat and of the chat in the card above it.

use std::collections::{HashMap, HashSet};

use halfop_link::{
    Chat, Delivery, Extent, Hit, Ignored, Line, Member, Mistake, Network, NetworkSettings, Notice,
    Person,
    Position, Preferences, Request,
};
use serde::{Deserialize, Serialize};

use crate::rows::{Clock, Item, Rows, View, is_new};

/// The number of lines in one request.
const PAGE: u32 = 200;
/// The largest answer of the background part.
const LARGEST_PAGE: u32 = 1000;

/// Names a chat in a network.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, Deserialize, Serialize)]
pub struct Place {
    pub network: String,
    pub chat: String,
}

/// The parts of the window that show the lines of a chat.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pane {
    /// The open chat.
    Chat,
    /// The card above it, with a chat that stays unread.
    Peek,
}

impl Pane {
    pub const ALL: [Self; 2] = [Self::Chat, Self::Peek];
}

/// The lines that the window waits for. Another answer belongs to a request that no longer matters.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Answer {
    History,
    /// A line with those around it.
    Around(i64),
    Newer,
    /// The visible lines and those between them, after some came or went.
    Again,
}

/// A chat that the window shows.
#[derive(Debug)]
pub struct OpenChat {
    pub place: Place,
    pub items: Vec<Item>,
    /// The first item that the rows do not show as it is now, if there is one.
    changed: Option<usize>,
    /// The last line that the user saw before the word "New". A chat without this word moves it on.
    pub seen: i64,
    /// A line that has the word "New" above it or further up. The word stays there until the user leaves the chat.
    new: Option<i64>,
    /// The last line that was visible since then.
    reached: i64,
    /// The user made the lines from this one on new again. Until they move in the chat, nothing here counts as read.
    unseen: Option<i64>,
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
    /// The first lines of a chat are there.
    FirstLines(Pane),
    /// A chat that the window shows has other lines. [`OpenChat::is_changed`] says which one, and it can be both.
    Lines,
    /// Older lines came above the visible ones.
    OlderLines(Pane),
    /// Newer lines came below the last one.
    NewerLines(Pane),
    /// The same part of the chat has other lines now.
    OtherLines(Pane),
    /// The open chat shows this line with those around it.
    LinesAround(i64),
    /// The line that the user wants to see is no longer in the history.
    LineGone,
    Members,
    /// Other people write in a chat, or no longer.
    Writers,
    /// Messages can have another length than before.
    Room,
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
    /// Something about the list of all channels, which the model does not keep.
    Channels(Notice),
    /// The answer to a request about the history as a whole.
    History(Notice),
    /// What is known about a person, for the card.
    Person {
        network: String,
        person: Box<Person>,
    },
    /// The settings that belong to no network.
    Preferences,
    /// The user ignores other people than before.
    Ignored,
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
    /// The chat in the card, which stays unread.
    pub peek: Option<OpenChat>,
    /// The chat in which the user wrote with the field of the card. It counts as read up to each own message.
    pub answered: Option<Place>,
    /// Who writes in each chat at this moment.
    pub writers: HashMap<Place, Vec<String>>,
    /// The bytes for the text of a message and the name of its chat, for each network.
    pub rooms: HashMap<String, usize>,
    /// The chats that count as read as soon as their newest lines are known.
    pub marking: Vec<Place>,
    /// What the background part gets after a notice.
    pub requests: Vec<Request>,
    /// The user reads the newest messages of the open chat in the active window.
    pub is_read: bool,
    /// The old and the new name of a network, until the background part has removed the old one.
    pub renamed: Option<(String, String)>,
    /// The settings that belong to no network, once the background part has sent them.
    pub preferences: Option<Preferences>,
    /// The number of messages that the user saved.
    pub saved: u32,
    /// Everyone whom the user ignores.
    pub ignored: Vec<Ignored>,
    /// What is wrong in the settings file.
    pub mistake: Option<Mistake>,
    /// The background part has sent its networks, so an empty list means that there are none.
    pub is_known: bool,
    /// The window crashed several times, so the user selects the first chat.
    pub has_no_last: bool,
}

impl Model {
    const fn count_saved(&mut self, count: u32) -> Change {
        self.saved = count;
        Change::Sidebar
    }

    pub fn network(&self, name: &str) -> Option<&Network> {
        self.networks.iter().find(|network| network.name == name)
    }

    pub fn chat(&self, place: &Place) -> Option<&Chat> {
        self.network(&place.network)?.chats.iter().find(|chat| chat.name == place.chat)
    }

    /// The bytes that a message in a chat has for its text and the name of the chat.
    pub fn room(&self, place: &Place) -> usize {
        // The background part names the number with the network, so the other one is only for a moment.
        self.rooms.get(&place.network).copied().unwrap_or(400)
    }

    /// All chats in the order of the background part, without those of people who wait for a first answer.
    pub fn places(&self) -> impl Iterator<Item = Place> {
        self.networks.iter().flat_map(|network| {
            network
                .chats
                .iter()
                .filter(|chat| chat.request.is_none())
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

    pub fn pane(&self, pane: Pane) -> Option<&OpenChat> {
        match pane {
            Pane::Chat => self.open.as_ref(),
            Pane::Peek => self.peek.as_ref(),
        }
    }

    pub fn pane_mut(&mut self, pane: Pane) -> Option<&mut OpenChat> {
        match pane {
            Pane::Chat => self.open.as_mut(),
            Pane::Peek => self.peek.as_mut(),
        }
    }

    /// Opens a chat at one of its lines or at its end, and returns the requests for its content.
    pub fn open(&mut self, place: Place, line: Option<i64>) -> Vec<Request> {
        let Some(chat) = self.chat(&place) else { return Vec::new() };
        // An answer without people for a private chat empties the list.
        let members = Request::Members { network: place.network.clone(), chat: place.chat.clone() };
        let (open, lines) = OpenChat::new(place, chat, line);
        self.open = Some(open);
        self.has_no_last = false;
        vec![lines, members]
    }

    /// Shows a chat in the card, and returns the request for its lines. The background part follows the members of only
    /// one chat, which is the open one.
    pub fn peek(&mut self, place: &Place) -> Option<Request> {
        let (peek, lines) = OpenChat::new(place.clone(), self.chat(place)?, None);
        self.peek = Some(peek);
        Some(lines)
    }

    /// What the background part gets because of the last notices.
    pub fn take_requests(&mut self) -> Vec<Request> {
        std::mem::take(&mut self.requests)
    }

    /// Requests a line of the open chat that is not loaded.
    pub fn load_around(&mut self, line: i64) -> Option<Request> {
        let open = self.open.as_mut().filter(|open| open.awaits.is_none())?;
        open.awaits = Some(Answer::Around(line));
        let Place { network, chat } = open.place.clone();
        Some(Request::Around { network, chat, line, limit: PAGE })
    }

    /// Requests the lines below the last one.
    pub fn load_newer(&mut self, pane: Pane) -> Option<Request> {
        let open = self.pane_mut(pane).filter(|open| open.has_newer && open.awaits.is_none())?;
        let after = open.lines().last()?.position();
        open.awaits = Some(Answer::Newer);
        let Place { network, chat } = open.place.clone();
        Some(Request::Newer { network, chat, after, limit: PAGE })
    }

    /// Requests the lines above the first one, and many of them while the known ones do not fill the window.
    pub fn load_older(&mut self, pane: Pane, is_full: bool) -> Option<Request> {
        let open = self.pane_mut(pane).filter(|open| open.has_more && open.awaits.is_none())?;
        open.awaits = Some(Answer::History);
        Some(Request::History {
            network: open.place.network.clone(),
            chat: open.place.chat.clone(),
            before: open.first(),
            limit: if is_full { PAGE } else { LARGEST_PAGE },
        })
    }

    /// Reports the visible lines of the open chat as read. Those in the card stay unread.
    pub fn see(&mut self) -> Option<Request> {
        let open = self.open.as_ref().filter(|open| open.unseen.is_none())?;
        self.see_up_to(&open.place.clone(), open.reached)
    }

    /// Makes a line of a chat and those after it new again.
    pub fn unsee(&mut self, place: &Place, line: i64) -> Request {
        for pane in Pane::ALL {
            if let Some(open) = self.pane_mut(pane).filter(|open| open.place == *place) {
                open.unsee(line);
            }
        }
        let networks = self.networks.iter_mut().filter(|network| network.name == place.network);
        let mut chats = networks.flat_map(|network| &mut network.chats);
        if let Some(chat) = chats.find(|chat| chat.name == place.chat) {
            // The answer confirms it, with the number of unread messages.
            chat.seen = chat.seen.min(line - 1);
        }
        let Place { network, chat } = place.clone();
        Request::Unsee { network, chat, line }
    }

    /// Reports the lines of a chat as read up to this one.
    fn see_up_to(&mut self, place: &Place, line: i64) -> Option<Request> {
        for pane in Pane::ALL {
            if let Some(open) = self.pane_mut(pane).filter(|open| open.place == *place) {
                open.read(line);
            }
        }
        let network = self.networks.iter_mut().find(|network| network.name == place.network)?;
        let chat = network.chats.iter_mut().find(|chat| chat.name == place.chat)?;
        if line <= chat.seen {
            return None;
        }
        // The answer confirms it. Until then, a second report would say the same.
        chat.seen = line;
        let Place { network, chat } = place.clone();
        Some(Request::Seen { network, chat, line })
    }

    /// Marks a whole chat as read. The newest line of a chat that the window does not show has to come first.
    pub fn mark_as_read(&mut self, place: &Place) -> Option<Request> {
        self.chat(place).filter(|chat| chat.unread > 0)?;
        let shown = Pane::ALL.into_iter().filter_map(|pane| self.pane(pane));
        let mut shown = shown.filter(|open| open.place == *place && open.is_ready);
        if let Some(open) = shown.find(|open| !open.has_newer) {
            let last = open.last()?;
            return self.see_up_to(place, last);
        }
        if !self.marking.contains(place) {
            self.marking.push(place.clone());
        }
        let Place { network, chat } = place.clone();
        // Several lines, because the newest one can be from an earlier time. With a position, the request does not say
        // that the user goes to this chat.
        let before = Some(Position { time: i64::MAX, id: i64::MAX });
        Some(Request::History { network, chat, before, limit: LARGEST_PAGE })
    }

    pub fn apply(&mut self, notice: Notice, now: i64) -> Option<Change> {
        match notice {
            Notice::Hello { version, is_replaced, crashes_often, .. } => {
                (self.mistake, self.is_known) = (None, false);
                // This window goes on if only the background part is new.
                self.has_no_last |= crashes_often && self.open.is_none();
                Some(Change::Background(if version != halfop_link::VERSION {
                    Background::Foreign
                } else if is_replaced {
                    Background::Old
                } else {
                    Background::Current
                }))
            }
            Notice::Networks { networks } => {
                self.networks = networks;
                self.writers.clear();
                self.is_known = true;
                self.has_no_last &= !self.networks.is_empty();
                Some(Change::Networks)
            }
            Notice::Saved { count } => Some(self.count_saved(count)),
            Notice::Network { network } => Some(self.add(network)),
            Notice::NetworkRemoved { network } => {
                self.renamed.take_if(|(old, _)| *old == network);
                self.networks.retain(|other| other.name != network);
                self.has_no_last &= !self.networks.is_empty();
                self.open.take_if(|open| open.place.network == network);
                self.peek.take_if(|peek| peek.place.network == network);
                Some(Change::Sidebar)
            }
            Notice::Chat { network, chat } => {
                let network = self.networks.iter_mut().find(|other| other.name == network)?;
                match network.chats.iter_mut().find(|other| other.name == chat.name) {
                    Some(old) => *old = chat,
                    None => network.chats.push(chat),
                }
                Some(Change::Sidebar)
            }
            Notice::ChatClosed { network, chat } => {
                let place = Place { network, chat };
                let network = self.networks.iter_mut().find(|other| other.name == place.network)?;
                network.chats.retain(|other| other.name != place.chat);
                self.open.take_if(|open| open.place == place);
                self.peek.take_if(|peek| peek.place == place);
                Some(Change::Sidebar)
            }
            Notice::Room { .. } | Notice::Typing { .. } => self.take_for_field(notice),
            Notice::Line { network, chat, line } => self.add_line(&Place { network, chat }, &line),
            Notice::LineChanged { network, chat, line } => {
                let place = Place { network, chat };
                self.change_panes(&place, |open| open.replace(line.clone()))
            }
            Notice::LineRemoved { network, chat, line } => {
                self.change_panes(&Place { network, chat }, |open| open.remove(line))
            }
            Notice::Returned { network, chat, text, reason } => {
                Some(Change::Returned { place: Place { network, chat }, text, reason })
            }
            Notice::Settings { .. }
            | Notice::SettingsFile { .. }
            | Notice::Preferences { .. }
            | Notice::Ignored { .. } => self.take_settings(notice),
            Notice::Report { title, text } => Some(Change::Report { title, text }),
            Notice::Person { network, person } => Some(Change::Person { network, person }),
            Notice::Channels { .. }
            | Notice::ListState { .. }
            | Notice::ShowChannels { .. }
            | Notice::AskPassword { .. }
            | Notice::Joined { .. } => Some(Change::Channels(notice)),
            Notice::History { .. }
            | Notice::Around { .. }
            | Notice::Newer { .. }
            | Notice::Members { .. }
            | Notice::LinesChanged { .. } => self.take_content(notice),
            Notice::Erased { ref extent, .. } => {
                self.erase(extent);
                Some(Change::History(notice))
            }
            Notice::Stored { .. } | Notice::Counted { .. } | Notice::Exported { .. } => {
                Some(Change::History(notice))
            }
            Notice::Found { number, hits, next } => Some(Change::Found { number, hits, next }),
            Notice::Open { network, chat } => {
                let place = Place { network, chat };
                self.chat(&place).is_some().then_some(Change::Open(place))
            }
            Notice::Problem { network, chat, text } => {
                let place = network.zip(chat).map(|(network, chat)| Place { network, chat });
                Some(self.add_problem(place, text, now))
            }
        }
    }

    /// Takes what the settings and the forms show.
    fn take_settings(&mut self, notice: Notice) -> Option<Change> {
        match notice {
            Notice::Settings { settings, messages } => {
                Some(Change::Settings { settings, messages })
            }
            Notice::SettingsFile { mistake } => {
                self.mistake = mistake;
                // Until the networks are there, the window cannot know where to show it.
                self.is_known.then_some(Change::SettingsFile)
            }
            Notice::Preferences { preferences } => {
                self.preferences = Some(preferences);
                Some(Change::Preferences)
            }
            Notice::Ignored { people } => {
                self.ignored = people;
                Some(Change::Ignored)
            }
            _ => None,
        }
    }

    /// Shows a problem in its chat if the user sees that chat.
    fn add_problem(&mut self, place: Option<Place>, text: String, time: i64) -> Change {
        let add = |open: &mut OpenChat| {
            open.change(open.items.len());
            open.items.push(Item::Problem { time, text: text.clone() });
            true
        };
        if let Some(change) = place.and_then(|place| self.change_panes(&place, add)) {
            return change;
        }
        self.renamed = None;
        Change::Problem(text)
    }

    /// Takes what the line above the message field needs.
    fn take_for_field(&mut self, notice: Notice) -> Option<Change> {
        match notice {
            Notice::Room { network, bytes } => {
                self.rooms.insert(network, bytes);
                Some(Change::Room)
            }
            Notice::Typing { network, chat, nicks } => {
                self.writers.insert(Place { network, chat }, nicks);
                Some(Change::Writers)
            }
            _ => None,
        }
    }

    /// Adds a new line to each pane with its chat.
    fn add_line(&mut self, place: &Place, line: &Line) -> Option<Change> {
        // An own message says that the user has read what is above it.
        let is_answer = line.is_own && self.answered.as_ref() == Some(place);
        let (id, is_read) = (line.id, self.is_read);
        let mut change = None;
        for pane in Pane::ALL {
            // Without the first answer, the line would be there twice.
            let open = self.pane_mut(pane).filter(|open| open.place == *place && open.is_ready);
            let Some(open) = open else { continue };
            // The line comes later with those between it and the last one here.
            if open.has_newer {
                open.change(open.items.len());
            } else {
                open.mark([line], is_read && pane == Pane::Chat);
                open.unseen.take_if(|_| line.is_own);
                open.add(line.clone());
            }
            change = Some(Change::Lines);
        }
        if is_answer {
            let request = self.see_up_to(place, id);
            self.requests.extend(request);
        }
        change
    }

    /// Removes a deleted part of the history from the open chats.
    fn erase(&mut self, extent: &Extent) {
        for pane in Pane::ALL {
            if let Some(open) = self.pane_mut(pane) {
                open.erase(extent);
            }
        }
    }

    /// Changes each pane with a chat. `change` says whether something is different now.
    fn change_panes(
        &mut self,
        place: &Place,
        mut change: impl FnMut(&mut OpenChat) -> bool,
    ) -> Option<Change> {
        let mut has_changed = false;
        for pane in Pane::ALL {
            if let Some(open) = self.pane_mut(pane).filter(|open| open.place == *place) {
                has_changed |= change(open);
            }
        }
        has_changed.then_some(Change::Lines)
    }

    /// Adds the lines and the members that the window asked for.
    fn take_content(&mut self, notice: Notice) -> Option<Change> {
        match notice {
            Notice::History { network, chat, lines, has_more } => {
                self.take_history(&Place { network, chat }, lines, has_more)
            }
            Notice::Around { network, chat, line, lines, has_older, has_newer } => {
                let place = Place { network, chat };
                let (_, open) = self.awaiting(&place, Answer::Around(line), |_| true)?;
                if lines.is_empty() {
                    return Some(Change::LineGone);
                }
                open.show_around(lines, has_older, has_newer);
                Some(Change::LinesAround(line))
            }
            Notice::Newer { network, chat, lines, has_newer } => {
                let place = Place { network, chat };
                // The answer to an earlier question starts below the known lines.
                let is_again = |open: &OpenChat| {
                    let last = open.lines().last().map(Line::position);
                    lines.first().is_none_or(|line| last.is_none_or(|last| line.position() <= last))
                };
                if let Some((pane, open)) = self.awaiting(&place, Answer::Again, is_again) {
                    open.show_again(lines, has_newer);
                    return Some(Change::OtherLines(pane));
                }
                let (pane, open) = self.awaiting(&place, Answer::Newer, |_| true)?;
                open.add_newer(lines, has_newer);
                Some(Change::NewerLines(pane))
            }
            Notice::Members { network, chat, members } => {
                let place = Place { network, chat };
                self.open.as_mut().filter(|open| open.place == place)?.members = members;
                Some(Change::Members)
            }
            Notice::LinesChanged { network } => {
                self.ask_again(&network);
                None
            }
            _ => None,
        }
    }

    /// Asks for the lines of the visible chats in a network again, because the user sees other ones from now on.
    fn ask_again(&mut self, network: &str) {
        for pane in Pane::ALL {
            let open = self.pane_mut(pane).filter(|open| open.place.network == network);
            // The first answer has the new lines already.
            let Some(open) = open.filter(|open| open.is_ready) else { continue };
            open.awaits = Some(Answer::Again);
            let first = open.first().unwrap_or(Position { time: i64::MIN, id: 0 });
            let after = Position { id: first.id.saturating_sub(1), ..first };
            let count = u32::try_from(open.items.len()).unwrap_or(LARGEST_PAGE);
            let limit = count.saturating_add(PAGE).min(LARGEST_PAGE);
            let Place { network, chat } = open.place.clone();
            self.requests.push(Request::Newer { network, chat, after, limit });
        }
    }

    /// Gives an answer with lines to the pane that waits for it, or to a chat that the user marked as read.
    fn take_history(&mut self, place: &Place, lines: Vec<Line>, has_more: bool) -> Option<Change> {
        // The answer to the mark has the newest lines, and these do not belong above the known ones.
        let is_above = |open: &OpenChat| {
            let last = lines.last().map(Line::position);
            !open.is_ready || last.is_none_or(|last| open.first().is_none_or(|first| last < first))
        };
        if let Some((pane, open)) = self.awaiting(place, Answer::History, is_above) {
            let is_first = open.add_older(lines, has_more);
            return Some(if is_first {
                Change::FirstLines(pane)
            } else {
                Change::OlderLines(pane)
            });
        }
        let index = self.marking.iter().position(|other| other == place)?;
        self.marking.swap_remove(index);
        let request = self.see_up_to(place, lines.iter().map(|line| line.id).max()?);
        self.requests.extend(request);
        // The button below the visible messages counts the unread ones.
        self.change_panes(place, |open| {
            open.change(open.items.len());
            true
        })
    }

    /// Takes note of a request that gives a network another name.
    pub fn expect_name(&mut self, old: &str, new: &str) {
        self.renamed = (old != new).then(|| (old.to_owned(), new.to_owned()));
    }

    /// Adds a network, or replaces what was known about it.
    fn add(&mut self, network: Network) -> Change {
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
        let shown = [&mut self.open, &mut self.peek].into_iter().flatten();
        let places = shown.map(|open| &mut open.place).chain(&mut self.answered);
        for place in places.chain(&mut self.marking).filter(|place| place.network == old) {
            new.clone_into(&mut place.network);
        }
    }

    /// The first pane that waits for this answer and can use it.
    fn awaiting(
        &mut self,
        place: &Place,
        answer: Answer,
        can_use: impl Fn(&OpenChat) -> bool,
    ) -> Option<(Pane, &mut OpenChat)> {
        let is_it =
            |open: &OpenChat| open.place == *place && open.awaits == Some(answer) && can_use(open);
        let pane = Pane::ALL.into_iter().find(|pane| self.pane(*pane).is_some_and(is_it))?;
        let open = self.pane_mut(pane)?;
        open.awaits = None;
        Some((pane, open))
    }
}

impl OpenChat {
    /// A chat without lines, and the request for those around a line or for the newest ones.
    fn new(place: Place, chat: &Chat, line: Option<i64>) -> (Self, Request) {
        let limit = chat.unread.saturating_add(50).clamp(PAGE, LARGEST_PAGE);
        let Place { network, chat: name } = place.clone();
        let lines = match line {
            Some(line) => Request::Around { network, chat: name, line, limit: PAGE },
            None => Request::History { network, chat: name, before: None, limit },
        };
        let open = Self {
            seen: chat.seen,
            new: None,
            reached: chat.seen,
            unseen: None,
            place,
            items: Vec::new(),
            changed: None,
            opened: HashSet::new(),
            members: Vec::new(),
            has_more: false,
            has_newer: false,
            awaits: Some(line.map_or(Answer::History, Answer::Around)),
            is_ready: false,
        };
        (open, lines)
    }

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
        let last = last.or_else(|| self.last());
        self.reached = self.reached.max(last.unwrap_or_default());
    }

    /// Takes note of the last line that counts as read. A chat without the word "New" gets it only below this line.
    fn read(&mut self, line: i64) {
        self.unseen = None;
        self.reached = self.reached.max(line);
        if self.new.is_none() {
            self.seen = self.seen.max(line);
        }
    }

    /// Puts the word "New" above a line, and waits until the user reads on.
    fn unsee(&mut self, line: i64) {
        self.seen = line - 1;
        self.reached = self.seen;
        (self.new, self.unseen) = (Some(line), Some(line));
        self.change(0);
    }

    /// The user moves in the chat, so the visible lines count as read again.
    pub const fn go_on(&mut self) {
        self.unseen = None;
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

    /// The newest line. A server can send old lines late, so it is not always at the end.
    fn last(&self) -> Option<i64> {
        self.lines().map(|line| line.id).max()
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

    /// Removes a line, if the chat has it.
    fn remove(&mut self, line: i64) -> bool {
        let place = self.place_of(line);
        if let Some(place) = place {
            self.items.remove(place);
            self.change(place);
        }
        place.is_some()
    }

    /// Removes the lines of a deleted part of the history, and says whether there were any. A saved message stays.
    fn erase(&mut self, extent: &Extent) -> bool {
        let place = self.place.clone();
        let is_gone = |item: &Item| {
            matches!(item, Item::Line(line) if line.note.is_none()
                && line.delivery != Delivery::Waiting
                && extent.has(&place.network, &place.chat, line.time))
        };
        let first = self.items.iter().position(is_gone);
        if let Some(first) = first {
            self.items.retain(|item| !is_gone(item));
            self.change(first);
        }
        first.is_some()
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

    /// Adds an answer with lines above the known ones, and says whether it is the first answer.
    fn add_older(&mut self, lines: Vec<Line>, has_more: bool) -> bool {
        // Without a line, the next answer would be the same.
        self.has_more = has_more && !lines.is_empty();
        self.mark(&lines, false);
        self.items.splice(0..0, lines.into_iter().map(Item::Line));
        self.change(0);
        !std::mem::replace(&mut self.is_ready, true)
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

    /// Replaces all lines by those that the user sees from now on. The chat can have more above them too.
    fn show_again(&mut self, lines: Vec<Line>, has_newer: bool) {
        self.items.retain(|item| matches!(item, Item::Problem { .. }));
        (self.has_more, self.has_newer) = (true, has_newer);
        self.mark(&lines, false);
        for line in lines {
            self.add(line);
        }
        self.change(0);
    }

    /// The changed lines are mostly at the end.
    fn place_of(&self, line: i64) -> Option<usize> {
        self.items.iter().rposition(|item| matches!(item, Item::Line(other) if other.id == line))
    }

    /// Takes note of an item that is another one now, or at another place.
    pub fn change(&mut self, place: usize) {
        self.changed = Some(self.changed.map_or(place, |changed| changed.min(place)));
    }

    /// Whether the rows or the numbers for this chat are old.
    pub const fn is_changed(&self) -> bool {
        self.changed.is_some()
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
        let first = self.changed.take().unwrap_or(self.items.len());
        rows.update(&self.items, first, View { seen: Some(self.seen), opened: &self.opened, clock })
    }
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
            unread,
            seen: 10,
            ..Chat::default()
        }
    }

    fn network(name: &str) -> Network {
        Network {
            name: name.to_owned(),
            nick: "ada".to_owned(),
            account: None,
            state: State::Online,
            offline_until: None,
            saves_data: false,
            misses_login: false,
            host: "irc.example.org".to_owned(),
            chats: vec![chat("", 0), chat("#rust", 700), chat("ben", 0)],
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
            note: None,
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
    fn a_chat_shows_the_same_part_after_lines_came_or_went() {
        let mut model = model();
        history(&mut model, (20..=30).map(|id| line(id, id)).collect(), false);
        let changed = |network: &str| Notice::LinesChanged { network: network.to_owned() };
        assert_eq!(model.apply(changed("Other"), 0), None);
        assert_eq!(model.take_requests(), []);
        assert_eq!(model.apply(changed("Test"), 0), None);
        let Place { network, chat } = rust();
        let after = Position { time: 20, id: 19 };
        let (net, name) = (network.clone(), chat.clone());
        let request = Request::Newer { network: net, chat: name, after, limit: 211 };
        assert_eq!(model.take_requests(), [request]);
        let mut answer = |new: &[i64], has_newer| {
            let lines = new.iter().map(|id| line(*id, *id)).collect();
            let (network, chat) = (network.clone(), chat.clone());
            let change = model.apply(Notice::Newer { network, chat, lines, has_newer }, 0);
            (change, ids(&model))
        };
        // This one belongs to a question from before.
        assert_eq!(answer(&[31, 32], false), (None, (20..=30).collect()));
        let change = Some(Change::OtherLines(Pane::Chat));
        assert_eq!(answer(&[20, 25, 30], false), (change, vec![20, 25, 30]));
        let open = model.open.as_ref().unwrap();
        assert!(open.has_more && !open.has_newer && open.is_changed());
    }

    #[test]
    fn only_a_known_chat_opens() {
        let mut model = model();
        let open = |chat: &str| Notice::Open { network: "Test".to_owned(), chat: chat.to_owned() };
        assert_eq!(model.apply(open("#rust"), 0), Some(Change::Open(rust())));
        assert_eq!(model.apply(open("#other"), 0), None);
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
        assert_eq!(first, Some(Change::FirstLines(Pane::Chat)));
        assert_eq!(new_line(&mut model, line(13, 3)), Some(Change::Lines));
        assert_eq!(ids(&model), [11, 12, 13]);
    }

    #[test]
    fn older_lines_load_once_and_until_the_start() {
        let mut model = model();
        assert_eq!(
            model.load_older(Pane::Chat, true),
            None,
            "the first answer is still on its way"
        );
        history(&mut model, vec![line(11, 5)], true);
        let before = Some(Position { time: 5, id: 11 });
        assert!(
            matches!(model.load_older(Pane::Chat, true), Some(Request::History { before: b, .. }) if b == before)
        );
        assert_eq!(model.load_older(Pane::Chat, true), None);
        assert_eq!(
            history(&mut model, vec![line(9, 4)], false),
            Some(Change::OlderLines(Pane::Chat))
        );
        assert_eq!(ids(&model), [9, 11]);
        assert_eq!(model.load_older(Pane::Chat, true), None);
    }

    #[test]
    fn many_older_lines_load_while_the_window_is_not_full() {
        let mut model = model();
        history(&mut model, vec![line(11, 5)], true);
        let limit = |request| match request {
            Some(Request::History { limit, .. }) => limit,
            _ => 0,
        };
        assert_eq!(limit(model.load_older(Pane::Chat, false)), LARGEST_PAGE);
        history(&mut model, vec![line(9, 4)], true);
        assert_eq!(limit(model.load_older(Pane::Chat, true)), PAGE);
        history(&mut model, Vec::new(), true);
        assert_eq!(
            model.load_older(Pane::Chat, false),
            None,
            "an empty answer cannot repeat for ever"
        );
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
        assert!(matches!(
            model.load_older(Pane::Chat, true),
            Some(Request::History { before: Some(_), .. })
        ));
        history(&mut model, vec![line(18, 1)], false);
        let Some(Request::Newer { after, .. }) = model.load_newer(Pane::Chat) else { panic!() };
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
        assert_eq!(model.apply(newer(rest, false), 0), Some(Change::NewerLines(Pane::Chat)));
        assert_eq!(model.load_newer(Pane::Chat), None);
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
        let hello = || Notice::Hello {
            version: VERSION,
            program: String::new(),
            is_replaced: false,
            crashes_often: false,
        };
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

    fn ben() -> Place {
        Place { chat: "ben".to_owned(), ..rust() }
    }

    /// The window shows the private chat, and the card shows the channel with the lines 9 to 13.
    fn peeking() -> Model {
        let mut model = model();
        model.open(ben(), None);
        let Place { network, chat } = rust();
        let request = Request::History { network, chat, before: None, limit: 750 };
        assert_eq!(model.peek(&rust()), Some(request), "and nothing about the members");
        let lines = (9..=13).map(|id| line(id, id)).collect();
        assert_eq!(answer(&mut model, lines, true), Some(Change::FirstLines(Pane::Peek)));
        model
    }

    fn answer(model: &mut Model, lines: Vec<Line>, has_more: bool) -> Option<Change> {
        let Place { network, chat } = rust();
        model.apply(Notice::History { network, chat, lines, has_more }, 0)
    }

    fn peeked(model: &Model) -> Vec<i64> {
        model.peek.as_ref().unwrap().lines().map(|line| line.id).collect()
    }

    fn seen(line: i64) -> Request {
        let Place { network, chat } = rust();
        Request::Seen { network, chat, line }
    }

    #[test]
    fn a_chat_in_the_card_stays_unread() {
        let mut model = peeking();
        assert_eq!(model.peek.as_ref().unwrap().new, Some(11));
        model.peek.as_mut().unwrap().reach(None);
        assert_eq!(model.see(), None);
        // The user looks at the end of the card in the active window.
        model.is_read = true;
        assert_eq!(new_line(&mut model, line(14, 14)), Some(Change::Lines));
        assert_eq!(peeked(&model), [9, 10, 11, 12, 13, 14]);
        model.peek.as_mut().unwrap().reach(None);
        assert_eq!(model.see(), None);
        assert_eq!(model.chat(&rust()).unwrap().seen, 10);
        assert_eq!(model.take_requests(), []);
        assert!(model.load_older(Pane::Peek, true).is_some());
        assert_eq!(
            answer(&mut model, vec![line(8, 8)], false),
            Some(Change::OlderLines(Pane::Peek))
        );
        assert_eq!(peeked(&model)[0], 8);
    }

    #[test]
    fn a_message_in_a_read_chat_is_new_in_the_card() {
        let mut model = model();
        model.open(ben(), None);
        model.peek(&rust());
        answer(&mut model, vec![line(9, 9), line(10, 10)], false);
        model.is_read = true;
        new_line(&mut model, line(11, 11));
        assert_eq!(model.peek.as_ref().unwrap().new, Some(11), "it stays unread too");
    }

    #[test]
    fn a_line_that_is_new_again_waits_for_the_user() {
        let mut model = model();
        model.open(rust(), None);
        answer(&mut model, (8..=12).map(|id| line(id, id)).collect(), false);
        model.is_read = true;
        let reach = |model: &mut Model| {
            model.open.as_mut().unwrap().reach(None);
            model.see()
        };
        assert_eq!(reach(&mut model), Some(seen(12)));
        let Place { network, chat } = rust();
        assert_eq!(model.unsee(&rust(), 9), Request::Unsee { network, chat, line: 9 });
        let open = model.open.as_ref().unwrap();
        assert_eq!((open.seen, open.new), (8, Some(9)));
        assert_eq!(model.chat(&rust()).unwrap().seen, 8);
        // The user still looks at these lines, and more come.
        assert_eq!(reach(&mut model), None);
        new_line(&mut model, line(13, 13));
        assert_eq!(reach(&mut model), None);
        model.open.as_mut().unwrap().go_on();
        assert_eq!(reach(&mut model), Some(seen(13)));
        assert_eq!(model.open.as_ref().unwrap().new, Some(9), "the word stays at its place");
        // An answer of the user says that they read the rest.
        model.unsee(&rust(), 12);
        new_line(&mut model, Line { is_own: true, ..line(14, 14) });
        assert_eq!(reach(&mut model), Some(seen(14)));
        // "Mark as Read" counts too.
        model.unsee(&rust(), 12);
        model.networks[0].chats.iter_mut().for_each(|chat| chat.unread = 2);
        assert_eq!(model.mark_as_read(&rust()), Some(seen(14)));
        assert_eq!(reach(&mut model), None);
    }

    #[test]
    fn a_sent_message_marks_what_is_above_it() {
        let mut model = peeking();
        let own = |id| Line { is_own: true, ..line(id, id) };
        new_line(&mut model, own(14));
        assert_eq!(model.take_requests(), [], "another program of the user wrote it");
        model.answered = Some(rust());
        new_line(&mut model, line(15, 15));
        assert_eq!(model.take_requests(), []);
        new_line(&mut model, own(16));
        assert_eq!(model.take_requests(), [seen(16)]);
        new_line(&mut model, line(17, 17));
        assert_eq!(model.take_requests(), [], "a later message is unread");
        assert_eq!(model.peek.as_ref().unwrap().new, Some(11), "the word stays at its place");
        // The card can be closed before the background part has answered.
        model.peek = None;
        new_line(&mut model, own(18));
        assert_eq!(model.take_requests(), [seen(18)]);
    }

    #[test]
    fn a_chat_in_both_panes_has_the_same_lines_in_both() {
        let mut model = model();
        model.peek(&rust());
        assert_eq!(
            answer(&mut model, vec![line(11, 1)], true),
            Some(Change::FirstLines(Pane::Chat))
        );
        assert_eq!(
            answer(&mut model, vec![line(11, 1)], true),
            Some(Change::FirstLines(Pane::Peek))
        );
        new_line(&mut model, line(12, 2));
        let Place { network, chat } = rust();
        let changed = Line { text: "changed".to_owned(), ..line(12, 2) };
        model.apply(Notice::LineChanged { network, chat, line: changed.clone() }, 0);
        for pane in Pane::ALL {
            let open = model.pane(pane).unwrap();
            assert_eq!(open.items, [Item::Line(line(11, 1)), Item::Line(changed.clone())]);
            assert!(open.is_changed());
        }
        let Place { network, chat } = rust();
        let removed = Notice::LineRemoved { network, chat, line: 12 };
        assert_eq!(model.apply(removed.clone(), 0), Some(Change::Lines));
        assert_eq!((ids(&model), peeked(&model)), (vec![11], vec![11]));
        assert_eq!(model.apply(removed, 0), None);
    }

    #[test]
    fn a_whole_chat_counts_as_read_by_its_newest_line() {
        let mut model = peeking();
        assert_eq!(model.mark_as_read(&ben()), None, "nothing is unread there");
        // The newest line is not the last one.
        new_line(&mut model, line(14, 1));
        assert_eq!(model.mark_as_read(&rust()), Some(seen(14)));
        assert_eq!(model.peek.as_ref().unwrap().news().count(), 0);
        assert_eq!(model.mark_as_read(&rust()), None, "the answer is on its way");
    }

    #[test]
    fn a_chat_that_is_not_loaded_counts_as_read_after_an_answer() {
        let mut model = model();
        model.open(ben(), None);
        let request = model.mark_as_read(&rust());
        let is_new = |before: &Position| *before > line(i64::MAX - 1, i64::MAX).position();
        assert!(
            matches!(&request, Some(Request::History { before: Some(before), .. }) if is_new(before)),
            "{request:?}"
        );
        // Meanwhile, the user opens the chat. The first answer is as good as the second one.
        model.open(rust(), None);
        let lines = || vec![line(12, 3), line(13, 2)];
        assert_eq!(answer(&mut model, lines(), false), Some(Change::FirstLines(Pane::Chat)));
        assert_eq!(model.take_requests(), []);
        assert_eq!(answer(&mut model, lines(), false), Some(Change::Lines));
        assert_eq!(model.take_requests(), [seen(13)]);
        assert_eq!(answer(&mut model, lines(), false), None, "nobody has asked for it");
        assert_eq!(ids(&model), [12, 13]);
    }

    #[test]
    fn the_newest_lines_never_stand_above_the_known_ones() {
        let mut model = model();
        history(&mut model, vec![line(80, 8)], true);
        model.load_around(20);
        model.apply(around(20, vec![line(20, 2)], true, true), 0);
        assert!(model.mark_as_read(&rust()).is_some());
        assert!(model.load_older(Pane::Chat, true).is_some());
        assert_eq!(answer(&mut model, vec![line(80, 8)], true), Some(Change::Lines));
        assert_eq!(model.take_requests(), [seen(80)]);
        assert_eq!(ids(&model), [20]);
        assert_eq!(
            answer(&mut model, vec![line(19, 1)], true),
            Some(Change::OlderLines(Pane::Chat))
        );
        assert_eq!(ids(&model), [19, 20]);
    }

    #[test]
    fn the_card_follows_its_chat() {
        let mut model = peeking();
        model.expect_name("Test", "Work");
        model.apply(Notice::Network { network: network("Work") }, 0);
        assert_eq!(model.peek.as_ref().unwrap().place.network, "Work");
        let (network, chat) = ("Work".to_owned(), "#rust".to_owned());
        assert_eq!(model.apply(Notice::ChatClosed { network, chat }, 0), Some(Change::Sidebar));
        assert!(model.peek.is_none() && model.open.is_some());
        let mut model = peeking();
        model.apply(Notice::NetworkRemoved { network: "Test".to_owned() }, 0);
        assert!(model.peek.is_none());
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
            let hello = Notice::Hello {
                version,
                program: String::new(),
                is_replaced,
                crashes_often: false,
            };
            assert_eq!(model.apply(hello, 0), Some(Change::Background(background)));
        }
    }
}
