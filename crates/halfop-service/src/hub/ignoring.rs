//! People whom the user ignores. Their messages are stored, and nobody sees them until the user ends this.

use halfop_irc::Moment;
use halfop_link::{Ignored, Kind, Notice};

use super::people::Sender;
use super::requests::account;
use super::{Hub, NetworkState};
use crate::notifications::Subject;
use crate::store::NewLine;

impl Hub {
    /// Whether the user ignores the person who wrote this line.
    pub(super) fn is_hidden(&self, index: usize, line: &halfop_irc::Line, kind: &Kind) -> bool {
        let network = &self.networks[index];
        let support = network.client.support();
        kind.is_text()
            && !line.is_own
            && network.people.is_ignored(support, &line.nick, self.writer(index, line).as_deref())
    }

    /// The account of the person who wrote a line. Some servers do not name it with each message.
    pub(super) fn writer(&self, index: usize, line: &halfop_irc::Line) -> Option<String> {
        let network = &self.networks[index];
        let is_told = line.account.is_some() || network.client.has_account_tags();
        if is_told { line.account.clone() } else { account(network, &line.nick) }
    }

    /// Tells the windows whom the user ignores, if that is new.
    pub(super) fn show_ignored(&mut self) {
        let people = |network: &NetworkState| {
            let name = network.settings.name.clone();
            let people = network.people.ignored().map(|(person, is_account)| Ignored {
                network: name.clone(),
                name: person.clone(),
                is_account,
            });
            people.collect::<Vec<_>>()
        };
        let mut people: Vec<_> = self.networks.iter().flat_map(people).collect();
        people.sort_by(|one, other| (&one.name, one).cmp(&(&other.name, other)));
        if people != self.ignored {
            self.ignored.clone_from(&people);
            self.tell(Notice::Ignored { people });
        }
    }

    /// Stores a message that the user does not see. It opens no chat.
    pub(super) fn add_hidden(
        &mut self,
        index: usize,
        chat: &str,
        line: &NewLine<'_>,
        is_old: bool,
        now: Moment,
    ) -> rusqlite::Result<()> {
        let place = self.place(index, chat);
        let network = &mut self.networks[index];
        let (id, time) = if let Some(place) = place {
            let state = &network.chats[place];
            (state.id, state.place_in_time(line.time, is_old, now))
        } else {
            let folded = network.client.support().fold(chat);
            (self.store.closed_chat(&network.settings.name, &folded, chat)?, line.time)
        };
        let Some(line) = self.store.add_line(id, &NewLine { time, ..line.clone() })? else {
            return Ok(());
        };
        let Some(place) = place else { return self.store.wait_closed(id, line.id) };
        let state = &mut network.chats[place];
        // "Mark as Read" counts for this line too, so it is not new when it comes back.
        state.last_line = line.id;
        state.last_time = state.last_time.max(line.time);
        Ok(())
    }

    /// The user ignores someone from now on, or no longer does, so all chats show other lines.
    pub(super) fn lines_changed(&mut self, index: usize, nick: &str) {
        let account = self.known_account(index, nick);
        let network = &self.networks[index];
        let (name, support) = (network.settings.name.clone(), network.client.support());
        let is_ignored = network.people.is_ignored(support, nick, account.as_deref());
        let moved = if is_ignored {
            self.put_away(index, nick)
        } else {
            self.bring_back(index, nick, account.as_deref())
        };
        self.check(moved);
        let chats: Vec<_> = self.networks[index]
            .chats
            .iter()
            .map(|state| (state.id, state.folded.clone(), state.chat.name.clone()))
            .collect();
        for (id, folded, chat) in chats {
            let subject = Subject { network: name.clone(), chat };
            let shown = self.notifications.line(&subject);
            let hidden = shown.filter(|line| matches!(self.store.line(id, *line), Ok(None)));
            self.count_again(index, &folded, hidden.unwrap_or_default());
        }
        self.tell(Notice::LinesChanged { network: name });
        self.tell_saved();
    }

    /// Someone whom the user ignores no longer waits for an answer. The request can come back.
    fn put_away(&mut self, index: usize, nick: &str) -> rusqlite::Result<()> {
        let Some(place) = self.place(index, nick) else { return Ok(()) };
        let state = &self.networks[index].chats[place];
        let (id, first, name) = (state.id, state.first_line, state.chat.name.clone());
        if first.is_none() {
            return Ok(());
        }
        if let Err(reason) = self.close_chat(index, &name, self.now) {
            self.problem(None, None, None, reason);
        }
        self.store.set_request(id, first)
    }

    /// Opens the chat with the private messages that came while the user ignored their sender.
    fn bring_back(
        &mut self,
        index: usize,
        nick: &str,
        account: Option<&str>,
    ) -> rusqlite::Result<()> {
        let network = &self.networks[index];
        let folded = network.client.support().fold(nick);
        let Some((name, _)) = self.store.waiting_chat(&network.settings.name, &folded)? else {
            return Ok(());
        };
        let place = self.open_chat(index, &name)?;
        let sender = Sender { nick, account, address: None };
        if self.is_accepted(index, &sender) { self.know(index, place, &sender) } else { Ok(()) }
    }
}
