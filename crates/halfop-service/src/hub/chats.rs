//! The chats of a network, with their lines and members.

use std::io;
use std::time::Duration;

use halfop_irc::{Client, Moment, is_service, refuses_join};
use halfop_link::{
    Chat, Delivery, Kind, Line, Member, Mute, Notice, Outside, Password, Preferences, Section,
};
use rusqlite::ErrorCode;

use super::absence::Absence;
use super::keys::WANTS_KEY;
use super::speech::is_person;
use super::{ANSWER_TIME, CLOCK_ERROR, Hub, MEMBERS_PAUSE, NetworkState, WindowId, Wish};
use crate::command;
use crate::mention::mentions;
use crate::notifications::{Click, MUTE_TIME, Subject, notifies, plain};
use crate::store::{ChatId, NewLine, Repair, Store, StoredChat, is_damage};

/// A time that is this far ahead is wrong, in milliseconds.
const FUTURE: i64 = 24 * 60 * 60 * 1000;
/// The pause before Halfop tries to save the late lines again, and the most of them.
const LATE_PAUSE: Duration = Duration::from_secs(1);
const MOST_LATE: usize = 10_000;

#[derive(Debug)]
pub struct ChatState {
    pub id: ChatId,
    /// The form of the name that is equal for all its spellings.
    pub folded: String,
    pub chat: Chat,
    /// The newest line since the start of the background part.
    pub last_line: i64,
    /// The time of the newest line, in milliseconds since 1970.
    pub last_time: i64,
    pub absence: Option<Absence>,
    /// The address of the last person who wrote in this private chat.
    pub address: Option<String>,
    /// The first line of a request.
    pub first_line: Option<i64>,
    /// The line about the absence is there, and the one about the way in comes next.
    pub has_returned: bool,
}

impl ChatState {
    fn load(
        store: &Store,
        stored: StoredChat,
        client: &Client,
        now: Moment,
    ) -> rusqlite::Result<Self> {
        let (unread, mentions) = store.unread(stored.id)?;
        let time = now.time.as_millisecond();
        let mut last_time = store.last_time(stored.id)?;
        if last_time > time + FUTURE {
            // New lines would stay before this one for years.
            store.limit_times(stored.id, time + FUTURE, time)?;
            last_time = time;
        }
        let channel = client.channel(&stored.name);
        let is_wanted = client.wants(&stored.name);
        let first = stored.request;
        let request = first.map(|first| store.newest_message(stored.id, first)).transpose()?;
        let request = request.flatten();
        Ok(Self {
            id: stored.id,
            folded: client.support().fold(&stored.name),
            chat: Chat {
                is_joined: !stored.is_channel || channel.is_some(),
                topic: channel.map_or_default(|channel| channel.topic.clone()),
                name: stored.name,
                is_channel: stored.is_channel,
                unread,
                mentions,
                seen: stored.seen,
                mute: stored.mute,
                section: stored.section,
                outside: (stored.is_channel && !is_wanted).then_some(Outside::Left),
                is_offline: false,
                request: request.clone(),
                notifies_always: false,
            },
            last_line: 0,
            last_time,
            absence: None,
            address: None,
            first_line: first.filter(|_| request.is_some()),
            has_returned: false,
        })
    }

    /// The time of a new line. Only an old line comes before those that the user has already seen.
    pub fn place_in_time(&self, time: i64, is_old: bool, now: Moment) -> i64 {
        let local = now.time.as_millisecond();
        let time = if time > local + FUTURE { local } else { time };
        if is_old { time } else { time.max(self.last_time) }
    }
}

/// A line that waits until the history can be written again.
#[derive(Debug)]
pub struct Late {
    pub network: String,
    chat: String,
    line: halfop_irc::Line,
    kind: Kind,
}

/// The open chats of a network. The page of the network is always the first one.
impl ChatState {
    /// Takes over the settings of the chat. The result is whether something is different now.
    pub fn follow(&mut self, preferences: &Preferences, network: &str) -> bool {
        let own = preferences.chat(network, &self.chat.name);
        let notifies_always = self.chat.is_channel && own.is_some_and(|own| own.notify_always);
        std::mem::replace(&mut self.chat.notifies_always, notifies_always) != notifies_always
    }
}

pub fn load(
    store: &Store,
    network: &str,
    client: &Client,
    now: Moment,
) -> rusqlite::Result<Vec<ChatState>> {
    let page = store.open_chat(network, "", "", false)?;
    let others = store.open_chats(network)?.into_iter().filter(|chat| !chat.name.is_empty());
    std::iter::once(page)
        .chain(others)
        .map(|chat| ChatState::load(store, chat, client, now))
        .collect()
}

impl Hub {
    pub(super) fn join(
        &mut self,
        window: WindowId,
        index: usize,
        channel: &str,
        password: Option<Password>,
        now: Moment,
    ) -> Result<(), String> {
        let network = &mut self.networks[index];
        let support = network.client.support();
        let channel = channel.trim();
        let name =
            if support.is_channel(channel) { channel.to_owned() } else { format!("#{channel}") };
        if channel.is_empty() || !support.is_valid_channel(&name) {
            return Err("The name of a channel cannot contain a space or a comma".to_owned());
        }
        if password.as_ref().is_some_and(|Password(key)| key.contains([' ', ',', '\r', '\n', '\0']))
        {
            return Err("The password of a channel cannot contain a space or a comma".to_owned());
        }
        let folded = support.fold(&name);
        let known = network.chats.iter().find(|chat| chat.folded == folded);
        let known = known.map(|chat| (chat.chat.name.clone(), chat.chat.is_joined));
        let network_name = network.settings.name.clone();
        if let Some((chat, true)) = known {
            self.answer(window, Notice::Open { network: network_name, chat });
            return Ok(());
        }
        if let Some(password) = password {
            self.use_key(index, &name, password);
        }
        // Halfop is on the way in, until the server says otherwise.
        if self.chat_id(index, &name).is_some() {
            self.change_chat(index, &name, |chat| chat.outside = None);
        }
        let network = &mut self.networks[index];
        network.client.join(&name, now);
        if network.client.is_online() {
            self.wish(window, network_name, name);
        } else {
            // The user sees that Halfop has understood, although the network is not there yet.
            match self.open_chat(index, &name) {
                Ok(place) => {
                    let chat = self.networks[index].chats[place].chat.name.clone();
                    self.answer(window, Notice::Open { network: network_name, chat });
                }
                Err(error) => self.store_failed(&error),
            }
        }
        self.save_channels(index);
        self.take(index, now);
        Ok(())
    }

    /// Opens a private chat, also before its first message.
    pub(super) fn talk(
        &mut self,
        window: WindowId,
        index: usize,
        nick: &str,
    ) -> Result<(), String> {
        if !is_person(nick) || is_service(nick) {
            return Err(format!("A private chat with \"{nick}\" is not possible"));
        }
        let place = self.open_chat(index, nick);
        match place.and_then(|place| self.accept_chat(index, place).map(|()| place)) {
            Ok(place) => {
                let network = &self.networks[index];
                let (network, chat) =
                    (network.settings.name.clone(), network.chats[place].chat.name.clone());
                self.answer(window, Notice::Open { network, chat });
            }
            Err(error) => self.store_failed(&error),
        }
        Ok(())
    }

    /// Opens a channel in this window once the user is in it.
    pub(super) fn wish(&mut self, window: WindowId, network: String, channel: String) {
        self.wishes.retain(|wish| wish.window != window);
        self.wishes.push(Wish { window, network, channel });
    }

    /// Takes the wishes for a channel, and returns their windows.
    pub(super) fn take_wishes(&mut self, index: usize, channel: &str) -> Vec<WindowId> {
        let network = &self.networks[index];
        let support = network.client.support();
        let name = &network.settings.name;
        self.wishes
            .extract_if(.., |wish| wish.network == *name && support.is_same(&wish.channel, channel))
            .map(|wish| wish.window)
            .collect()
    }

    pub(super) fn close_chat(
        &mut self,
        index: usize,
        name: &str,
        now: Moment,
    ) -> Result<(), String> {
        if name.is_empty() {
            return Err("The page of a network cannot be closed".to_owned());
        }
        self.forget_outgoing(index, name);
        let network = &mut self.networks[index];
        let folded = network.client.support().fold(name);
        let place = network.chats.iter().position(|chat| chat.folded == folded);
        if place.is_none() && !network.client.wants(name) {
            return Err(format!("{name} is not open"));
        }
        network.client.leave(name, now);
        self.leave_arrival(index, name);
        let network = &mut self.networks[index];
        if let Some(place) = place {
            let chat = network.chats.remove(place);
            let (network, chat_name) = (network.settings.name.clone(), chat.chat.name);
            self.notifications
                .remove(&Subject { network: network.clone(), chat: chat_name.clone() });
            self.late.retain(|late| late.network != network || late.chat != chat_name);
            if let Err(error) = self.store.close_chat(chat.id) {
                self.store_failed(&error);
            }
            self.tell(Notice::ChatClosed { network, chat: chat_name });
        }
        self.save_channels(index);
        self.take(index, now);
        Ok(())
    }

    /// The user is in a channel.
    pub(super) fn joined(&mut self, index: usize, channel: &str, now: Moment) {
        match self.open_chat(index, channel) {
            Ok(place) => {
                let state = &mut self.networks[index];
                let network = state.settings.name.clone();
                let chat = &mut state.chats[place].chat;
                chat.is_joined = true;
                chat.outside = None;
                chat.topic.clear();
                // The chat can have another spelling from before.
                let chat = chat.clone();
                let name = chat.name.clone();
                self.tell(Notice::Chat { network: network.clone(), chat });
                self.show_absence(index, place, now);
                for window in self.take_wishes(index, channel) {
                    let (network, chat) = (network.clone(), name.clone());
                    self.answer(window, Notice::Open { network, chat });
                }
            }
            Err(error) => self.store_failed(&error),
        }
        self.keep_key(index, channel);
        self.has_answer(index, channel, None);
        self.save_channels(index);
        self.send_waiting(index, now);
    }

    /// The user is no longer in a channel. A chat that the user closed does not return.
    pub(super) fn left(&mut self, index: usize, channel: &str, now: Moment) {
        // Halfop returns by itself into the channels of a lost connection.
        let outside = self.networks[index].client.is_online().then_some(Outside::Left);
        self.change_chat(index, channel, |chat| {
            chat.is_joined = false;
            chat.outside = outside;
        });
        self.members_changed(index, channel, now);
        self.save_channels(index);
    }

    pub(super) fn forwarded(&mut self, index: usize, from: &str, to: &str) {
        self.leads_to(index, from, to);
        let network = self.networks[index].settings.name.clone();
        for window in self.take_wishes(index, from) {
            let text = format!("{from} leads to {to} on this network");
            self.problem(Some(window), Some(&network), None, text);
            self.wish(window, network.clone(), to.to_owned());
        }
        self.save_channels(index);
    }

    /// The server refused something in a chat.
    pub(super) fn refused(
        &mut self,
        index: usize,
        code: u16,
        chat: &str,
        text: String,
        now: Moment,
    ) {
        // The texts of the server can have a nick, so the journal gets only the number.
        let name = self.networks[index].settings.name.clone();
        tracing::info!("{name}: the server refused an action with {code}");
        if code == WANTS_KEY {
            self.miss_key(index, chat, now);
            return;
        }
        self.take_wishes(index, chat);
        self.fail_channel(index, chat, &text);
        self.keep_chat(index, chat);
        if refuses_join(code) && self.networks[index].client.channel(chat).is_none() {
            let outside = Some(Outside::Refused { reason: text.clone() });
            self.change_chat(index, chat, |chat| chat.outside = outside);
        }
        if self.has_answer(index, chat, Some(&text)) {
            // The window hears about all of them at the end.
            self.save_channels(index);
            return;
        }
        if let Some(place) = self.place_of_refusal(index, chat) {
            self.problem(None, Some(&name), Some(&place), format!("{chat}: {text}"));
            return;
        }
        self.problem(None, Some(&name), Some(chat), text);
        self.save_channels(index);
    }

    /// Shows a channel in the sidebar that Halfop tries at each start, because only a chat there can be closed.
    pub(super) fn keep_chat(&mut self, index: usize, channel: &str) {
        if self.networks[index].client.wants(channel)
            && self.chat_id(index, channel).is_none()
            && let Err(error) = self.open_chat(index, channel)
        {
            self.store_failed(&error);
        }
    }

    pub(super) fn seen(&mut self, name: &str, chat: &str, line: i64) {
        let Some((index, place)) = self.find_chat(name, chat) else { return };
        let chat = &mut self.networks[index].chats[place];
        if line <= chat.chat.seen {
            return;
        }
        let stored = self.store.set_seen(chat.id, line).and_then(|()| self.store.unread(chat.id));
        match stored {
            Ok((unread, mentions)) => {
                chat.chat.seen = line;
                chat.chat.unread = unread;
                chat.chat.mentions = mentions;
                let chat = chat.chat.clone();
                let subject = Subject { network: name.to_owned(), chat: chat.name.clone() };
                self.notifications.seen(&subject, line, chat.count());
                self.tell(Notice::Chat { network: subject.network, chat });
            }
            Err(error) => self.store_failed(&error),
        }
    }

    /// Removes a message from the history of the user.
    pub(super) fn delete_message(&mut self, index: usize, chat: &str, line: i64) {
        let network = &self.networks[index];
        // The server can still take such a message, or refuse it.
        if network.outgoing.iter().any(|own| own.is(line)) {
            return;
        }
        let folded = network.client.support().fold(chat);
        let (network, chat) = (network.settings.name.clone(), chat.to_owned());
        // The message can be in a closed chat.
        let is_gone = self
            .store
            .chat(&network, &folded)
            .and_then(|id| id.map_or(Ok(false), |id| self.store.delete_message(id, line)));
        match is_gone {
            Ok(true) => {
                self.tell(Notice::LineRemoved { network, chat, line });
                self.count_again(index, &folded, line);
                self.renew_request(index, &folded);
                self.tell_saved();
            }
            Ok(false) => {}
            Err(error) => self.store_failed(&error),
        }
    }

    /// Keeps a message in the list of saved ones with a note, or removes it from there. It can be in a closed chat.
    pub(super) fn save(&mut self, network: String, chat: String, line: i64, note: Option<&str>) {
        match self.store.save(line, note) {
            Ok(Some(line)) => {
                self.tell(Notice::LineChanged { network, chat, line });
                self.tell_saved();
            }
            Ok(None) => {}
            Err(error) => self.store_failed(&error),
        }
    }

    /// The number of saved messages, unless the history does not work.
    pub(super) fn saved(&mut self) -> Option<Notice> {
        let count = self.store.count_saved().map_err(|error| self.store_failed(&error)).ok()?;
        Some(Notice::Saved { count })
    }

    pub(super) fn tell_saved(&mut self) {
        if let Some(saved) = self.saved() {
            self.tell(saved);
        }
    }

    /// Someone deleted a message for everyone. Its line stays, without the text.
    pub(super) fn deleted_for_all(&mut self, index: usize, chat: &str, id: &str, by: &str) {
        let network = &self.networks[index];
        let folded = network.client.support().fold(chat);
        let Some(state) = network.chats.iter().find(|chat| chat.folded == folded) else { return };
        match self.store.delete_for_all(state.id, id, by) {
            // The user does not see the line of someone whom they ignore.
            Ok(Some(line)) if matches!(self.store.line(state.id, line.id), Ok(None)) => {}
            Ok(Some(line)) => {
                let (network, chat) = (network.settings.name.clone(), state.chat.name.clone());
                let place = line.id;
                self.tell(Notice::LineChanged { network, chat, line });
                self.count_again(index, &folded, place);
                self.renew_request(index, &folded);
            }
            Ok(None) => {}
            Err(error) => self.store_failed(&error),
        }
    }

    /// Counts the unread messages of a chat after one of its messages has gone, which can also be in a notification.
    pub(super) fn count_again(&mut self, index: usize, folded: &str, line: i64) {
        let network = &mut self.networks[index];
        let Some(state) = network.chats.iter_mut().find(|chat| chat.folded == folded) else {
            return;
        };
        match self.store.unread(state.id) {
            Ok((unread, mentions)) => {
                let has_changed = (unread, mentions) != (state.chat.unread, state.chat.mentions);
                (state.chat.unread, state.chat.mentions) = (unread, mentions);
                let (network, chat) = (network.settings.name.clone(), state.chat.clone());
                let subject = Subject { network, chat: chat.name.clone() };
                self.notifications.deleted(&subject, line, chat.count());
                if has_changed {
                    self.tell(Notice::Chat { network: subject.network, chat });
                }
            }
            Err(error) => self.store_failed(&error),
        }
    }

    /// The user clicked on a notification or on one of its buttons.
    pub fn clicked(&mut self, subject: Subject, click: Click, now: Moment) {
        let line = self.notifications.line(&subject);
        if let Click::Open { token } = click {
            self.effects.push_back(super::Effect::OpenWindow { subject, line, token });
            return;
        }
        if click == Click::JoinAnyway {
            if let Some(index) = self.find(&subject.network) {
                self.join_anyway(index, now);
            }
            return;
        }
        let Some((index, place)) = self.find_chat(&subject.network, &subject.chat) else { return };
        let chat = &mut self.networks[index].chats[place];
        if click == Click::MarkAsRead {
            // A newer message that is not in the notification yet stays unread.
            let line = line.filter(|_| self.notifications.is_waiting(&subject));
            let line = line.unwrap_or(chat.last_line);
            self.seen(&subject.network, &subject.chat, line);
        } else {
            let until = Some(now.time.as_second() + MUTE_TIME);
            self.mute(index, &subject.chat, Some(Mute { until, has_mentions: true }));
        }
    }

    /// Puts a line of a service where it belongs. A service never gets a chat of its own.
    pub(super) fn service_line(
        &mut self,
        index: usize,
        chat: &str,
        mut line: halfop_irc::Line,
        now: Moment,
    ) {
        let network = &self.networks[index];
        let support = network.client.support();
        if support.is_channel(chat) {
            // The whole channel sees it.
            let is_notice = line.kind == halfop_irc::Kind::Notice;
            let kind = if is_notice { Kind::Service } else { super::kind(&line.kind) };
            self.line(index, chat, line, kind, now);
            return;
        }
        // A greeting names its channel: "[#rust] Welcome".
        let greeting = line.text.strip_prefix('[').and_then(|text| text.split_once("] "));
        let greeting = greeting.filter(|(channel, _)| {
            support.is_channel(channel) && self.chat_id(index, channel).is_some()
        });
        let greeting = greeting.map(|(channel, text)| (channel.to_owned(), text.to_owned()));
        let place = if let Some((channel, text)) = greeting {
            line.text = text;
            channel
        } else {
            let service = support.fold(chat);
            let talk = network.talk.as_ref().filter(|talk| {
                talk.service == service && now.at.duration_since(talk.start) < ANSWER_TIME
            });
            let place = talk.map(|talk| talk.chat.clone());
            place.filter(|place| self.chat_id(index, place).is_some()).unwrap_or_default()
        };
        if line.is_own {
            // The line says that only the service got it.
            line.text = format!("/msg {chat} {}", command::without_secrets(chat, &line.text));
        }
        self.line(index, &place, line, Kind::Service, now);
    }

    /// Adds a line to a chat. While the history cannot be written, the line waits.
    pub(super) fn line(
        &mut self,
        index: usize,
        chat: &str,
        line: halfop_irc::Line,
        kind: Kind,
        now: Moment,
    ) {
        if matches!(kind, Kind::Message | Kind::Action) && is_blank(&line.text) {
            return;
        }
        self.measure_room(now);
        let error = if self.late.is_empty() {
            match self.add_line(index, chat, &line, &kind, now) {
                Ok(()) => return,
                Err(error) => Some(error),
            }
        } else {
            None
        };
        let network = self.networks[index].settings.name.clone();
        if self.late.len() == MOST_LATE {
            self.late.pop_front();
        }
        self.late.push_back(Late { network, chat: chat.to_owned(), line, kind });
        self.next_late.get_or_insert(now.at + LATE_PAUSE);
        if let Some(error) = error {
            self.store_failed(&error);
        }
    }

    /// Tries to save the lines that wait.
    pub(super) fn save_late(&mut self, now: Moment) {
        if self.next_late.is_none_or(|next| next > now.at) {
            return;
        }
        self.next_late = None;
        while let Some(late) = self.late.pop_front() {
            let Some(index) = self.find(&late.network) else { continue };
            if let Err(error) = self.add_line(index, &late.chat, &late.line, &late.kind, now) {
                tracing::warn!(%error, "the history still cannot be written");
                self.late.push_front(late);
                self.next_late = Some(now.at + LATE_PAUSE);
                break;
            }
        }
    }

    fn add_line(
        &mut self,
        index: usize,
        chat: &str,
        line: &halfop_irc::Line,
        kind: &Kind,
        now: Moment,
    ) -> rusqlite::Result<()> {
        let network = &self.networks[index];
        let support = network.client.support();
        // Only a private message opens a chat. A late line does not bring a closed channel back.
        let can_open = kind.is_text() && !support.is_channel(chat);
        if !can_open && self.chat_id(index, chat).is_none() {
            return Ok(());
        }
        let is_mention = kind.is_text()
            && !line.is_own
            && (mentions(support, &line.text, network.client.nick())
                || self.keywords.find(support, &network.settings.name, chat, &plain(&line.text)));
        // A bouncer sends what it kept without a word that it is old.
        let is_old = line.is_old
            || network.online.is_some_and(|online| {
                online.time.as_second() - line.time.as_second() > CLOCK_ERROR
            });
        if is_old && self.is_deleted(index, chat, line)? {
            return Ok(());
        }
        let account = self.writer(index, line);
        let new = NewLine {
            time: line.time.as_millisecond(),
            nick: &line.nick,
            account: account.as_deref(),
            kind: kind.clone(),
            text: &line.text,
            is_own: line.is_own,
            is_mention,
            message: line.id.as_deref(),
            delivery: Delivery::Sent,
        };
        if self.is_hidden(index, line, kind) {
            return self.add_hidden(index, chat, &new, is_old, now);
        }
        let (place, is_request) = if can_open && !chat.is_empty() {
            self.meet(index, chat, line, kind)?
        } else {
            (self.open_chat(index, chat)?, false)
        };
        // The time of a quiet chat can end while no tick comes.
        self.end_mutes(now);
        let network = &mut self.networks[index];
        let state = &mut network.chats[place];
        let new = NewLine { time: state.place_in_time(new.time, is_old, now), ..new };
        let Some(line) = self.store.add_line(state.id, &new)? else { return Ok(()) };
        if is_request {
            self.wait_for_answer(index, place, line.clone())?;
        }
        let network = &mut self.networks[index];
        let state = &mut network.chats[place];
        let (name, chat) = (network.settings.name.clone(), state.chat.name.clone());
        let is_unread = line.kind.is_text() && !line.is_own;
        if is_unread {
            state.chat.unread += 1;
            state.chat.mentions += u32::from(line.is_mention);
        }
        state.last_line = line.id;
        state.last_time = state.last_time.max(line.time);
        if notifies(&line, &state.chat, is_old) {
            let subject = Subject { network: name.clone(), chat: chat.clone() };
            self.notifications.message(subject, &state.chat, &line, state.chat.count(), now.at);
        }
        // A detached channel comes back, and its notice then has the new number too.
        let returns =
            state.chat.section == Section::Detached && line.is_mention && state.chat.count() > 0;
        let view = is_unread.then(|| state.chat.clone());
        self.tell(Notice::Line { network: name.clone(), chat, line });
        if returns {
            self.set_section(index, place, Section::Network);
            return Ok(());
        }
        if let Some(chat) = view {
            self.tell(Notice::Chat { network: name, chat });
        }
        Ok(())
    }

    /// The place of a chat in its network. A new chat opens.
    pub(super) fn open_chat(&mut self, index: usize, name: &str) -> rusqlite::Result<usize> {
        self.open_chat_with(index, name, None)
    }

    /// Opens a chat, which can start as a request with this message.
    pub(super) fn open_chat_with(
        &mut self,
        index: usize,
        name: &str,
        request: Option<Line>,
    ) -> rusqlite::Result<usize> {
        let network = &mut self.networks[index];
        let support = network.client.support();
        let folded = support.fold(name);
        if let Some(place) = network.chats.iter().position(|chat| chat.folded == folded) {
            return Ok(place);
        }
        let is_channel = support.is_channel(name);
        let stored = self.store.open_chat(&network.settings.name, &folded, name, is_channel)?;
        let mut state = ChatState::load(&self.store, stored, &network.client, self.now)?;
        state.chat.request = state.chat.request.or(request);
        state.follow(self.file.preferences(), &network.settings.name);
        let chat = state.chat.clone();
        network.chats.push(state);
        let place = network.chats.len() - 1;
        let network = network.settings.name.clone();
        self.tell(Notice::Chat { network, chat });
        Ok(place)
    }

    /// Uses the settings that single chats have now.
    pub(super) fn follow_chat_settings(&mut self, index: usize) {
        let NetworkState { settings, chats, .. } = &mut self.networks[index];
        let mut changed = Vec::new();
        for state in chats {
            if state.follow(self.file.preferences(), &settings.name) {
                changed.push(state.chat.clone());
            }
        }
        let network = settings.name.clone();
        for chat in changed {
            self.tell(Notice::Chat { network: network.clone(), chat });
        }
    }

    /// Changes a chat that is open.
    pub(super) fn change_chat(&mut self, index: usize, name: &str, change: impl FnOnce(&mut Chat)) {
        let network = &mut self.networks[index];
        let folded = network.client.support().fold(name);
        if let Some(state) = network.chats.iter_mut().find(|chat| chat.folded == folded) {
            change(&mut state.chat);
            let (network, chat) = (network.settings.name.clone(), state.chat.clone());
            self.tell(Notice::Chat { network, chat });
        }
    }

    /// The rule for equal names is another one now, so two chats can become one.
    pub(super) fn fold_again(&mut self, index: usize, now: Moment) {
        let network = &mut self.networks[index];
        let (name, support) = (network.settings.name.clone(), network.client.support().clone());
        let case_mapping = support.case_mapping;
        let stored = self.store.fold_again(&name, case_mapping, |name| support.fold(name));
        let stored = stored.and_then(|()| network.people.load_again(&self.store, &name));
        match stored.and_then(|()| load(&self.store, &name, &network.client, now)) {
            Ok(chats) => self.replace_chats(index, chats),
            Err(error) => {
                for chat in &mut network.chats {
                    chat.folded = support.fold(&chat.chat.name);
                }
                self.store_failed(&error);
            }
        }
    }

    fn replace_chats(&mut self, index: usize, mut chats: Vec<ChatState>) {
        let network = &mut self.networks[index];
        for chat in &mut chats {
            chat.follow(self.file.preferences(), &network.settings.name);
            if let Some(old) = network.chats.iter().find(|old| old.id == chat.id) {
                chat.last_line = old.last_line;
            }
        }
        let old = std::mem::replace(&mut network.chats, chats);
        let gone = old.into_iter().map(|chat| chat.chat.name);
        let gone: Vec<_> =
            gone.filter(|name| network.chats.iter().all(|chat| chat.chat.name != *name)).collect();
        let name = network.settings.name.clone();
        for chat in gone {
            self.tell(Notice::ChatClosed { network: name.clone(), chat });
        }
        self.show_network(index);
    }

    pub(super) fn members_changed(&mut self, index: usize, channel: &str, now: Moment) {
        self.forget_absent_writers(index, channel);
        let network = &self.networks[index];
        let support = network.client.support();
        for watch in &mut self.watches {
            if watch.network == network.settings.name && support.is_same(&watch.chat, channel) {
                watch.has_changed = true;
                self.next_members.get_or_insert(now.at + MEMBERS_PAUSE);
            }
        }
    }

    pub(super) fn send_members(&mut self) {
        for watch in &mut self.watches {
            if !std::mem::take(&mut watch.has_changed) {
                continue;
            }
            let network = self.networks.iter().find(|other| other.settings.name == watch.network);
            let members = network.map_or_else(Vec::new, |network| members(network, &watch.chat));
            self.effects.push_back(super::Effect::Notice {
                to: Some(watch.window),
                notice: Notice::Members {
                    network: watch.network.clone(),
                    chat: watch.chat.clone(),
                    members,
                },
            });
        }
    }

    /// The place of a network, and the place of the chat in it.
    fn find_chat(&self, network: &str, name: &str) -> Option<(usize, usize)> {
        let index = self.find(network)?;
        let network = &self.networks[index];
        let folded = network.client.support().fold(name);
        Some((index, network.chats.iter().position(|chat| chat.folded == folded)?))
    }

    pub(super) fn chat_id(&self, index: usize, name: &str) -> Option<ChatId> {
        let network = &self.networks[index];
        let folded = network.client.support().fold(name);
        network.chats.iter().find(|chat| chat.folded == folded).map(|chat| chat.id)
    }

    /// Reports that the history does not work. A damaged one is repaired at once.
    pub(super) fn store_failed(&mut self, error: &rusqlite::Error) {
        let reason = self.failure(error);
        self.problem(None, None, None, reason);
    }

    /// Reports a failure, if there was one.
    pub(super) fn check(&mut self, result: rusqlite::Result<()>) {
        if let Err(error) = result {
            self.store_failed(&error);
        }
    }

    /// What the user can know about a problem with the history.
    pub(super) fn failure(&mut self, error: &rusqlite::Error) -> String {
        tracing::error!(%error, "the history cannot be read or written");
        if is_damage(error) {
            self.repair(error);
            return "The history was damaged. Halfop repaired it, so try it again".to_owned();
        }
        match error.sqlite_error_code() {
            Some(ErrorCode::DatabaseBusy | ErrorCode::DatabaseLocked) => {
                "Another program uses the history of Halfop, so new messages appear later"
                    .to_owned()
            }
            Some(ErrorCode::DiskFull) => {
                self.hold();
                "The disk is full, so Halfop cannot save new messages".to_owned()
            }
            _ => format!("The history cannot be saved: {error}"),
        }
    }

    /// Repairs a damaged history. Any other problem leaves only the memory of the computer.
    pub(super) fn replace_store(&mut self, error: &rusqlite::Error) {
        let repair = if is_damage(error) {
            self.store.repair()
        } else {
            Err(io::Error::other(error.to_string()))
        };
        match repair {
            Ok(repair) => self.report(repair_report(&repair)),
            Err(error) => {
                tracing::error!(%error, "the history cannot be used");
                if let Ok(store) = Store::in_memory() {
                    self.store = store;
                }
                self.report(memory_report(&error.to_string()));
            }
        }
        // The new history has not been told about the room on the disk.
        self.measured = None;
        self.measure_room(self.now);
    }

    fn repair(&mut self, error: &rusqlite::Error) {
        self.replace_store(error);
        let now = self.now;
        for index in 0..self.networks.len() {
            let network = &self.networks[index];
            match load(&self.store, &network.settings.name, &network.client, now) {
                Ok(chats) => {
                    self.replace_chats(index, chats);
                    let channels = self.networks[index].client.channels();
                    let channels: Vec<_> = channels.map(|channel| channel.name.clone()).collect();
                    for channel in channels {
                        // The next line of this chat tries it again.
                        let _ = self.open_chat(index, &channel);
                    }
                }
                Err(error) => tracing::error!(%error, "the chats cannot be read"),
            }
        }
    }
}

/// Says what a repair saved.
pub fn repair_report(repair: &Repair) -> Notice {
    let Repair { kept, copied, lost } = repair;
    let lost = match lost {
        None => "Halfop cannot tell how many lines are lost.".to_owned(),
        Some(0) => "No line is lost.".to_owned(),
        Some(1) => "One line is lost.".to_owned(),
        Some(lost) => format!("About {lost} lines are lost."),
    };
    Notice::Report {
        title: "The History Was Damaged".to_owned(),
        text: format!(
            "Halfop copied {copied} lines into a new file. {lost} The damaged file is still there: {}",
            kept.display()
        ),
    }
}

/// Says that nothing is saved.
pub fn memory_report(reason: &str) -> Notice {
    Notice::Report {
        title: "The History Is Not Available".to_owned(),
        text: format!(
            "You can chat, but Halfop forgets new messages when it ends. The reason: {reason}"
        ),
    }
}

/// Whether nobody would see anything of this text.
fn is_blank(text: &str) -> bool {
    let is_invisible = |letter: char| {
        letter.is_whitespace()
            || matches!(letter, '\u{200b}'..='\u{200f}' | '\u{2060}'..='\u{2064}' | '\u{2800}' | '\u{3164}' | '\u{feff}')
    };
    plain(text).chars().all(is_invisible)
}

fn members(network: &NetworkState, chat: &str) -> Vec<Member> {
    let Some(channel) = network.client.channel(chat) else { return Vec::new() };
    let support = network.client.support();
    let members = channel.members(support).into_iter();
    members
        .map(|member| Member {
            nick: member.nick.clone(),
            sign: member.signs.chars().take(1).collect(),
            is_away: member.is_away,
            is_starred: network
                .people
                .noted(support, &member.nick, member.account.as_deref())
                .is_starred,
        })
        .collect()
}
