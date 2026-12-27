//! The list of all channels of a server, from the command `LIST`.

use std::time::{Duration, Instant};

use crate::client::{Client, Moment};
use crate::message::Message;
use crate::{Event, Support};

/// The server can send the list slowly, but a longer pause than this means that no more comes.
const SILENCE: Duration = Duration::from_secs(60);
/// The channels of one event. A large network has about 20,000.
const PART: usize = 1_000;
/// Without a promise of the server that a long list does not end the connection, smaller channels stay out.
const FEW: &str = ">2";

/// A channel in the list of a server.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Listed {
    pub name: String,
    pub members: u32,
    pub topic: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ListEnd {
    Complete,
    /// The server gives no list now, with this text.
    Refused(String),
    /// The server stopped answering, or the connection ended.
    Silent,
}

#[derive(Clone, Debug)]
pub struct Request {
    found: Vec<Listed>,
    heard: Instant,
}

impl Client {
    /// Asks for all channels. They come in several events, and [`Event::ListEnd`] follows.
    pub fn list_channels(&mut self, now: Moment) {
        if !self.is_online() || self.list.is_some() {
            return;
        }
        self.list = Some(Request { found: Vec::new(), heard: now.at });
        let limit = self.support.needs_short_list().then_some(FEW);
        self.send(&Message::new("LIST", limit), now);
    }

    /// Whether the text with this number belongs to the list.
    pub(crate) fn hear_list(&mut self, number: u16, message: &Message, now: Moment) -> bool {
        let Some(list) = &mut self.list else {
            // The frame around a list that the user asked for with an own command says nothing.
            return matches!(number, 321 | 323);
        };
        match number {
            321 => {}
            322 => {
                list.heard = now.at;
                let name = message.param(1);
                // Some servers hide the names of secret channels behind a sign.
                if self.support.is_valid_channel(name) {
                    list.found.push(Listed {
                        name: name.to_owned(),
                        members: message.param(2).parse().unwrap_or_default(),
                        topic: message.param(3).to_owned(),
                    });
                }
                if list.found.len() >= PART {
                    let channels = std::mem::take(&mut list.found);
                    self.event(Event::Listed { channels });
                }
            }
            323 => self.end_list(ListEnd::Complete),
            263 | 416 | 421 if message.param(1).eq_ignore_ascii_case("LIST") => {
                let text = message.params.last().cloned().unwrap_or_default();
                self.end_list(ListEnd::Refused(text));
            }
            _ => return false,
        }
        true
    }

    pub(crate) fn check_list(&mut self, now: Instant) {
        if self.list_limit().is_some_and(|limit| now >= limit) {
            self.end_list(ListEnd::Silent);
        }
    }

    /// When the client gives up on the list.
    pub(crate) fn list_limit(&self) -> Option<Instant> {
        self.list.as_ref().map(|list| list.heard + SILENCE)
    }

    pub(crate) fn end_list(&mut self, end: ListEnd) {
        let Some(Request { found: channels, .. }) = self.list.take() else { return };
        if !channels.is_empty() {
            self.event(Event::Listed { channels });
        }
        self.event(Event::ListEnd { end });
    }
}

impl Support {
    /// A server without `SAFELIST` can close the connection when the list is longer than its memory for it.
    const fn needs_short_list(&self) -> bool {
        self.lists_by_members && !self.has_safe_list
    }
}
