//! The list of the chats: what it shows, and what the menus of its rows do.

use std::rc::Rc;

use adw::prelude::*;
use gettextrs::{gettext, ngettext};
use gtk::{gio, glib};
use halfop_link::{Mute, NetworkSettings, Request, Section};

use super::Window;
use crate::menu::{self, ChatChoice};
use crate::model::Place;
use crate::requests::waiting;
use crate::sidebar::{self, Content, Landing, Page, Side, pins};
use crate::width;

/// How many seconds the user can take back that everything counts as read.
const UNDO_TIME: u32 = 10;

impl Window {
    /// Gives the content of the list to a function.
    pub(super) fn with_list(&self, use_it: impl FnOnce(&Content<'_>)) {
        let model = self.model.borrow();
        let open = model.open.as_ref().map(|open| &open.place);
        let memory = self.memory.borrow();
        let requests = waiting(&model.networks).len();
        let requests =
            (requests > 0).then(|| (Page::Requests, u32::try_from(requests).unwrap_or(u32::MAX)));
        use_it(&Content {
            networks: &model.networks,
            open,
            pages: requests.as_slice(),
            page: self.is_in_requests.get().then_some(Page::Requests),
            memory: &memory,
        });
    }

    pub(super) fn show_chats(&self) {
        self.with_list(|content| self.sidebar.show(content));
        self.settings.show_networks(&self.model.borrow().networks);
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
                ChatChoice::CopyAddress => window.networks.copy_address(place),
                ChatChoice::Close => {
                    let Place { network, chat } = place;
                    window.link.send(Request::Close { network, chat });
                }
            }
        });
    }

    /// Opens the next chat with something new, from the top of the list. What is for the user comes first.
    pub(super) fn next_unread(self: &Rc<Self>) {
        let next = {
            let model = self.model.borrow();
            let open = model.open.as_ref().map(|open| &open.place);
            // A folded chat stands behind those that are visible.
            let mut places = self.listed();
            let folded: Vec<_> = model.places().filter(|place| !places.contains(place)).collect();
            places.extend(folded);
            next_news(&places, open, |place| model.chat(place).map_or_default(sidebar::News::of))
        };
        let Some(place) = next else {
            self.notices().add_toast(adw::Toast::new(&gettext("Nothing new")));
            return;
        };
        self.start_chat(place, None);
        self.enter_chat();
    }

    /// Opens one of the pinned chats. The first one has the number 1.
    pub(super) fn connect_pins(self: &Rc<Self>) {
        let weak = Rc::downgrade(self);
        let action = gio::ActionEntry::builder("open-pin")
            .parameter_type(Some(glib::VariantTy::UINT32))
            .activate(move |_: &adw::ApplicationWindow, _, number| {
                let Some(window) = weak.upgrade() else { return };
                let number = number.and_then(glib::Variant::get::<u32>);
                let index = number.and_then(|number| usize::try_from(number).ok()?.checked_sub(1));
                let pins = pins(&window.model.borrow().networks);
                if let Some(place) = index.and_then(|index| pins.get(index).cloned()) {
                    window.start_chat(place, None);
                    window.enter_chat();
                }
            })
            .build();
        self.frame.add_action_entries([action]);
    }

    /// Moves the open chat by one place in the list.
    pub(super) fn move_open(&self, side: Side) {
        let requests = {
            let model = self.model.borrow();
            let Some(open) = &model.open else { return };
            sidebar::step(&model.networks, &open.place, side)
        };
        for request in requests {
            self.link.send(request);
        }
    }

    pub(super) fn change_width(&self, by: f64) {
        self.keep_width(width::set(&self.split, self.split.max_sidebar_width() + by));
    }

    /// The list has the same width after a restart.
    pub(super) fn keep_width(&self, width: f64) {
        self.change_memory(|memory| memory.list_width.replace(width) != Some(width));
    }

    /// Moves a chat to where the user dropped it.
    pub(super) fn land(&self, place: &Place, landing: &Landing) {
        let requests = sidebar::requests(&self.model.borrow().networks, place, landing);
        for request in requests {
            self.link.send(request);
        }
    }

    /// Counts everything as read, in one network or in all. The user can take it back for some time.
    pub(super) fn see_all(self: &Rc<Self>, network: Option<&str>) {
        let networks = &self.model.borrow().networks;
        let mut unread = Vec::new();
        for (network, chat) in networks
            .iter()
            .filter(|other| network.is_none_or(|network| other.name == network))
            .flat_map(|network| network.chats.iter().map(|chat| (&network.name, chat)))
            .filter(|(_, chat)| chat.unread > 0)
        {
            let (network, name) = (network.clone(), chat.name.clone());
            unread.push(Request::Unsee { network, chat: name, line: chat.seen + 1 });
        }
        let count = u32::try_from(unread.len()).unwrap_or(u32::MAX);
        if count == 0 {
            return;
        }
        self.link.send(Request::SeeAll { network: network.map(str::to_owned) });
        let text = ngettext("Marked %d chat as read", "Marked %d chats as read", count);
        let toast = adw::Toast::builder()
            .title(text.replace("%d", &count.to_string()))
            .button_label(gettext("_Undo"))
            .timeout(UNDO_TIME)
            .build();
        let weak = Rc::downgrade(self);
        toast.connect_button_clicked(move |_| {
            if let Some(window) = weak.upgrade() {
                for request in &unread {
                    window.link.send(request.clone());
                }
            }
        });
        self.notices().add_toast(toast);
    }

    /// Continues with the settings of a network, which open a form or a question, or give the address of a channel.
    pub(super) fn answer_settings(&self, settings: NetworkSettings, messages: u64) {
        let address = self.networks.answer(settings, messages, &self.model.borrow().networks);
        let Some(address) = address else { return };
        self.frame.clipboard().set_text(&address);
        let toast = adw::Toast::builder().title(gettext("Address copied")).build();
        self.notices().add_toast(toast);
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
/// The chat that `Alt+A` opens, apart from the one that is open.
fn next_news(
    places: &[Place],
    open: Option<&Place>,
    news: impl Fn(&Place) -> sidebar::News,
) -> Option<Place> {
    let others = || places.iter().filter(|place| Some(*place) != open);
    let for_user = others().find(|place| news(place).count > 0);
    for_user.or_else(|| others().find(|place| news(place).unread > 0)).cloned()
}
