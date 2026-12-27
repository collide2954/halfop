//! What the user does with messages.

use std::rc::Rc;

use adw::prelude::*;
use halfop_link::{Kind, Line, Notice, Request};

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
        match deed {
            Deed::Copy => {
                let model = self.model.borrow();
                let format = model.preferences.as_ref().map(|all| all.messages.copy);
                let text =
                    message::to_text(lines, &self.clock.borrow(), format.unwrap_or_default());
                self.frame.clipboard().set_text(&text);
            }
            // The conversation knows which link it is.
            Deed::CopyLink => {}
            Deed::Unsee => self.unsee(pane, &place, line.id),
            Deed::Delete => self.delete(pane, place, line),
            Deed::Person => self.ask_person(pane, &line.nick),
            Deed::Talk => self.talk_to(place.network, &line.nick),
        }
    }

    fn unsee(&self, pane: Pane, place: &Place, line: i64) {
        let request = self.model.borrow_mut().unsee(place, line);
        self.link.send(request);
        self.fill_rows(pane);
        let (conversation, rows) = self.talk(pane);
        conversation.show_in_place(rows.borrow().list());
        conversation.wait_for_scroll();
    }

    fn delete(self: &Rc<Self>, pane: Pane, place: Place, line: &Line) {
        let id = line.id;
        let weak = Rc::downgrade(self);
        let question = message::question(move || {
            if let Some(window) = weak.upgrade() {
                let Place { network, chat } = place.clone();
                window.link.send(Request::Delete { network, chat, line: id });
            }
        });
        self.talk(pane).0.show_until_closed(line, &question);
        dialogs::ask(&question, &self.frame);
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

    /// A deleted message is no longer among the hits of the search.
    pub(super) fn forget_hit(&self, notice: &Notice) {
        match notice {
            Notice::LineRemoved { line, .. } => self.search.forget(*line),
            Notice::LineChanged { line, .. } if matches!(line.kind, Kind::Deleted { .. }) => {
                self.search.forget(line.id);
            }
            _ => {}
        }
    }
}
