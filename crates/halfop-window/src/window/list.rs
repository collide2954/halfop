//! The list of the chats: what it shows, and what the menus of its rows do.

use std::rc::Rc;

use gettextrs::gettext;
use gtk::glib;
use halfop_link::{Mute, Request, Section};

use super::Window;
use crate::menu::{self, ChatChoice};
use crate::model::Place;
use crate::sidebar::{Content, pins};

impl Window {
    /// Gives the content of the list to a function.
    fn with_list(&self, use_it: impl FnOnce(&Content<'_>)) {
        let model = self.model.borrow();
        let open = model.open.as_ref().map(|open| &open.place);
        let memory = self.memory.borrow();
        use_it(&Content {
            networks: &model.networks,
            open,
            pages: &[],
            page: None,
            memory: &memory,
        });
    }

    pub(super) fn show_chats(&self) {
        self.with_list(|content| self.sidebar.show(content));
    }

    /// The chats that the user sees in the list, from top to bottom.
    pub(super) fn listed(&self) -> Vec<Place> {
        let mut places = Vec::new();
        self.with_list(|content| places = content.places());
        places
    }

    pub(super) fn connect_chat_menu(self: &Rc<Self>) {
        let weak = Rc::downgrade(self);
        menu::connect_chats(&self.frame, move |place, choice| {
            let Some(window) = weak.upgrade() else { return };
            let mute = |until, has_mentions| Some(Mute { until, has_mentions });
            let until = || {
                let chat = window.model.borrow().chat(&place)?.mute;
                chat.and_then(|mute| mute.until)
            };
            match choice {
                ChatChoice::Peek => window.peek(place),
                ChatChoice::MarkAsRead => window.mark_as_read(&place),
                ChatChoice::Pin => {
                    let last = pins(&window.model.borrow().networks).len();
                    let last = u32::try_from(last).unwrap_or(u32::MAX);
                    window.arrange(place, Section::Pinned { place: last });
                }
                ChatChoice::Unpin | ChatChoice::Attach => window.arrange(place, Section::Network),
                ChatChoice::Detach => window.detach(place),
                ChatChoice::Mute(quiet) => {
                    let now = glib::real_time() / 1_000_000;
                    window.mute(place, mute(quiet.end(now), false));
                }
                ChatChoice::Unmute => window.mute(place, None),
                ChatChoice::MuteMentions => {
                    let mute = mute(until(), true);
                    window.mute(place, mute);
                }
                ChatChoice::AllowMentions => {
                    let mute = mute(until(), false);
                    window.mute(place, mute);
                }
                ChatChoice::Close => {
                    let Place { network, chat } = place;
                    window.link.send(Request::Close { network, chat });
                }
            }
        });
    }

    fn arrange(&self, Place { network, chat }: Place, section: Section) {
        self.link.send(Request::Arrange { network, chat, section });
    }

    fn mute(&self, Place { network, chat }: Place, mute: Option<Mute>) {
        self.link.send(Request::Mute { network, chat, mute });
    }

    /// Hides a channel, and says how it comes back.
    fn detach(self: &Rc<Self>, place: Place) {
        // Translators: A channel that the list hides from now on.
        let text = gettext("%s comes back when someone mentions you").replace("%s", &place.chat);
        self.arrange(place.clone(), Section::Detached);
        let toast = adw::Toast::builder()
            .title(text)
            .use_markup(false)
            .button_label(gettext("_Undo"))
            .build();
        let weak = Rc::downgrade(self);
        toast.connect_button_clicked(move |_| {
            if let Some(window) = weak.upgrade() {
                window.arrange(place.clone(), Section::Network);
            }
        });
        self.notices().add_toast(toast);
    }
}
