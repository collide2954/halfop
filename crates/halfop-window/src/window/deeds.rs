//! What the user does with messages.

use std::rc::Rc;

use adw::prelude::*;
use halfop_link::{Line, Request};

use super::Window;
use crate::dialogs;
use crate::message::{self, Deed};
use crate::model::{Pane, Place};

impl Window {
    /// What is possible with these messages, one of which can have a link.
    pub(super) fn deeds(&self, pane: Pane, lines: &[Line], has_link: bool) -> Vec<Deed> {
        let model = self.model.borrow();
        let chat = model.pane(pane).and_then(|open| model.chat(&open.place));
        chat.map_or_else(Vec::new, |chat| message::deeds(lines, chat, has_link))
    }

    pub(super) fn act(self: &Rc<Self>, pane: Pane, deed: Deed, lines: &[Line]) {
        let (Some(place), Some(line)) = (self.place_in(pane), lines.first()) else { return };
        if deed == Deed::Unsee {
            self.unsee(pane, &place, line.id);
        } else if let Some(question) = self.act_in(place, deed, lines) {
            self.talk(pane).0.show_until_closed(line, &question);
        }
    }

    /// Does something with messages of a chat that can be closed, and returns the question that it opens.
    pub(super) fn act_in(
        self: &Rc<Self>,
        place: Place,
        deed: Deed,
        lines: &[Line],
    ) -> Option<adw::AlertDialog> {
        let line = lines.first()?;
        match deed {
            Deed::Copy => {
                let model = self.model.borrow();
                let format = model.preferences.as_ref().map(|all| all.messages.copy);
                let text =
                    message::to_text(lines, &self.clock.borrow(), format.unwrap_or_default());
                self.frame.clipboard().set_text(&text);
            }
            Deed::Save => self.save(&place, lines),
            Deed::Note => return Some(self.ask_note(place, line)),
            Deed::Unsave => self.unsave(place, lines),
            Deed::Delete => return Some(self.delete(place, line)),
            Deed::Person => self.people.ask(place.network, line.nick.clone()),
            Deed::Talk => self.talk_to(place.network, &line.nick),
            // The conversation does both.
            Deed::CopyLink | Deed::Unsee => {}
        }
        None
    }

    fn unsee(&self, pane: Pane, place: &Place, line: i64) {
        let request = self.model.borrow_mut().unsee(place, line);
        self.link.send(request);
        self.fill_rows(pane);
        let (conversation, rows) = self.talk(pane);
        conversation.show_in_place(rows.borrow().list());
        conversation.wait_for_scroll();
    }

    fn delete(self: &Rc<Self>, place: Place, line: &Line) -> adw::AlertDialog {
        let id = line.id;
        let weak = Rc::downgrade(self);
        let question = message::question(line, move || {
            if let Some(window) = weak.upgrade() {
                let Place { network, chat } = place.clone();
                window.link.send(Request::Delete { network, chat, line: id });
            }
        });
        dialogs::ask(&question, &self.frame);
        question
    }

    /// Opens the private chat with a person, which can be new.
    pub(super) fn talk_to(&self, network: String, nick: &str) {
        self.wanted_person.replace(Some(Place { network: network.clone(), chat: nick.to_owned() }));
        self.link.send(Request::Talk { network, nick: nick.to_owned() });
    }

    /// Whether the user has just asked for this private chat. The network can have another spelling of the nick.
    pub(super) fn is_wanted_person(&self, place: &Place) -> bool {
        self.wanted_person.take().is_some_and(|wanted| {
            wanted.network == place.network
                && wanted.chat.to_lowercase() == place.chat.to_lowercase()
        })
    }
}
