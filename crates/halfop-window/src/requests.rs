//! The first messages of people whom the user does not know yet: a page with all of them, and the bar in each chat.

use std::cell::RefCell;
use std::rc::Rc;

use adw::prelude::*;
use gettextrs::gettext;
use halfop_link::{Line, Network};

use crate::model::Place;
use crate::rows::Clock;
use crate::text;

/// Someone new who waits for an answer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Waiting {
    pub place: Place,
    /// The newest message.
    line: Line,
}

/// Everyone who waits, with the newest message first.
pub fn waiting(networks: &[Network]) -> Vec<Waiting> {
    let mut waiting: Vec<_> = networks
        .iter()
        .flat_map(|network| {
            network.chats.iter().filter_map(|chat| {
                let place = Place { network: network.name.clone(), chat: chat.name.clone() };
                Some(Waiting { place, line: chat.request.clone()? })
            })
        })
        .collect();
    waiting.sort_by_key(|waiting| std::cmp::Reverse((waiting.line.time, waiting.line.id)));
    waiting
}

pub fn title() -> String {
    // Translators: The page with the first messages of people whom the user does not know yet.
    gettext("Requests")
}

/// The page with everyone who waits.
pub struct Page {
    pub view: adw::PreferencesPage,
    group: adw::PreferencesGroup,
    shown: RefCell<Vec<Waiting>>,
    pub rows: RefCell<Vec<adw::ActionRow>>,
    open: Rc<dyn Fn(Place)>,
}

impl Page {
    pub fn new(open: impl Fn(Place) + 'static) -> Self {
        let group = adw::PreferencesGroup::builder()
            .description(gettext(
                "These people write to you for the first time. They do not see that you read their messages.",
            ))
            .build();
        let view = adw::PreferencesPage::new();
        view.add(&group);
        Self {
            view,
            group,
            shown: RefCell::default(),
            rows: RefCell::default(),
            open: Rc::new(open),
        }
    }

    pub fn show(&self, waiting: Vec<Waiting>, has_networks: bool, clock: &Clock, now: i64) {
        if *self.shown.borrow() == waiting {
            return;
        }
        let place_of = |index: usize| self.shown.borrow().get(index).map(|it| it.place.clone());
        let focused = self.rows.borrow().iter().position(WidgetExt::has_focus).and_then(place_of);
        for row in self.rows.take() {
            self.group.remove(&row);
        }
        for Waiting { place, line } in &waiting {
            let row = self.row(place, line, has_networks, &clock.short(line.time, now));
            self.group.add(&row);
            if focused.as_ref() == Some(place) {
                row.grab_focus();
            }
            self.rows.borrow_mut().push(row);
        }
        self.shown.replace(waiting);
    }

    fn row(&self, place: &Place, line: &Line, has_network: bool, time: &str) -> adw::ActionRow {
        let row = adw::ActionRow::builder()
            .title(&line.nick)
            .subtitle(text::letters(&line.text))
            .use_markup(false)
            .title_lines(1)
            .subtitle_lines(2)
            .activatable(true)
            .build();
        let origin = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .valign(gtk::Align::Center)
            .build();
        // In a narrow window, two short lines leave more room for the message.
        for text in [Some(time), has_network.then_some(&*place.network)].into_iter().flatten() {
            let label = gtk::Label::builder().label(text).halign(gtk::Align::End);
            origin.append(&label.css_classes(["caption", "quiet"]).build());
        }
        row.add_suffix(&origin);
        let (open, place) = (Rc::clone(&self.open), place.clone());
        row.connect_activated(move |_| open(place.clone()));
        row
    }

    /// Moves the focus to the first row.
    pub fn focus(&self) {
        if let Some(row) = self.rows.borrow().first() {
            row.grab_focus();
        }
    }
}

/// What the user decides about someone new.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Choice {
    Accept,
    Ignore,
    Delete,
}

/// The bar above the message field in the chat with someone new.
pub struct Bar {
    pub view: adw::WrapBox,
    text: gtk::Label,
    #[cfg_attr(not(test), expect(dead_code, reason = "the tests click on it"))]
    pub accept: gtk::Button,
    #[cfg_attr(not(test), expect(dead_code, reason = "the tests click on it"))]
    pub ignore: gtk::Button,
    #[cfg_attr(not(test), expect(dead_code, reason = "the tests click on it"))]
    pub delete: gtk::Button,
}

impl Bar {
    pub fn new(choose: impl Fn(Choice) + Clone + 'static) -> Self {
        let text = gtk::Label::builder()
            .xalign(0.0)
            .hexpand(true)
            .wrap(true)
            .css_classes(["quiet"])
            .build();
        let button = |label: String, choice| {
            let button = gtk::Button::builder().label(label).build();
            let choose = choose.clone();
            button.connect_clicked(move |_| choose(choice));
            button
        };
        let delete = button(gettext("Delete"), Choice::Delete);
        let ignore = button(gettext("Ignore"), Choice::Ignore);
        let accept = button(gettext("Accept"), Choice::Accept);
        accept.add_css_class("suggested-action");
        let buttons = gtk::Box::builder().spacing(6).build();
        buttons.append(&delete);
        buttons.append(&ignore);
        buttons.append(&accept);
        let view = adw::WrapBox::builder()
            .child_spacing(12)
            .line_spacing(6)
            .css_classes(["request"])
            .visible(false)
            .build();
        view.append(&text);
        view.append(&buttons);
        Self { view, text, accept, ignore, delete }
    }

    pub fn show(&self, nick: Option<&str>) {
        self.view.set_visible(nick.is_some());
        if let Some(nick) = nick {
            let text = gettext("{nick} does not see that you read this. An answer accepts it.");
            self.text.set_text(&text.replace("{nick}", nick));
        }
    }
}

/// Asks before the messages of someone new go.
pub fn question(nick: &str, delete: impl Fn() + 'static) -> adw::AlertDialog {
    let title = gettext("Delete the Request of {nick}?").replace("{nick}", nick);
    let text = gettext("The messages go from your history. {nick} does not learn of it.");
    let dialog = adw::AlertDialog::new(Some(&title), Some(&text.replace("{nick}", nick)));
    dialog.add_response("cancel", &gettext("_Cancel"));
    dialog.add_response("delete", &gettext("_Delete"));
    dialog.set_response_appearance("delete", adw::ResponseAppearance::Destructive);
    dialog.set_close_response("cancel");
    dialog.connect_response(Some("delete"), move |_, _| delete());
    dialog
}
