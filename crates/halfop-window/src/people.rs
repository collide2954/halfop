//! The card of a person, with all that is known, and with what the user notes there.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use adw::prelude::*;
use gettextrs::gettext;
use gtk::glib;
use halfop_link::{Details, Hit, Kind, Person, PersonChange, Presence, Request};

use crate::model::Place;
use crate::rows::Clock;
use crate::{dialogs, person, text};

const WIDTH: i32 = 360;

/// What the user does on a card.
pub struct Handlers {
    pub send: Box<dyn Fn(Request)>,
    /// Opens a chat at a message.
    pub open: Box<dyn Fn(Place, i64)>,
    /// Opens the private chat with someone.
    pub talk: Box<dyn Fn(Place)>,
}

/// Opens the card of a person as soon as the background part has answered.
pub struct People {
    parent: glib::WeakRef<adw::ApplicationWindow>,
    handlers: Rc<Handlers>,
    /// The network and the nick that the user clicked.
    asked: RefCell<Option<(String, String)>>,
    card: RefCell<Option<Rc<Card>>>,
}

impl People {
    pub fn new(parent: &adw::ApplicationWindow, handlers: Handlers) -> Self {
        Self {
            parent: parent.downgrade(),
            handlers: Rc::new(handlers),
            asked: RefCell::default(),
            card: RefCell::default(),
        }
    }

    pub fn ask(&self, network: String, nick: String) {
        self.asked.replace(Some((network.clone(), nick.clone())));
        (self.handlers.send)(Request::Person { network, nick });
    }

    /// Shows an answer. It can come again, and one for another window changes nothing.
    pub fn answer(&self, network: &str, person: &Person, is_online: bool, clock: &Clock) {
        let is_same = |nick: &str| nick.to_lowercase() == person.nick.to_lowercase();
        let is_asked = |asked: &mut (String, String)| asked.0 == network && is_same(&asked.1);
        if self.asked.borrow_mut().take_if(is_asked).is_some() {
            let Some(parent) = self.parent.upgrade() else { return };
            let card = Card::new(network, &person.nick, Rc::clone(&self.handlers));
            card.show(person, is_online, clock);
            if !person.is_own {
                card.dialog.set_focus(Some(&card.chat));
            }
            dialogs::open(&card.dialog, &parent);
            self.card.replace(Some(card));
            return;
        }
        let card = self.card.borrow().clone();
        if let Some(card) = card.filter(|card| card.network == network && is_same(&card.nick)) {
            card.show(person, is_online, clock);
        }
    }

    #[cfg(test)]
    pub fn card(&self) -> Option<Rc<Card>> {
        self.card.borrow().clone().filter(|card| card.dialog.is_mapped())
    }
}

pub struct Card {
    pub dialog: adw::Dialog,
    network: String,
    nick: String,
    handlers: Rc<Handlers>,
    /// The account of the last answer.
    account: RefCell<Option<String>>,
    name: gtk::Label,
    login: gtk::Label,
    presence: gtk::Label,
    pub star: gtk::ToggleButton,
    /// The star and the switch follow an answer, and not the user.
    is_following: Cell<bool>,
    pub chat: gtk::Button,
    pub note: adw::EntryRow,
    /// The note as the background part has it.
    saved: RefCell<String>,
    own: adw::PreferencesGroup,
    channels: adw::ActionRow,
    pub ignore: adw::SwitchRow,
    last: adw::PreferencesGroup,
    pub messages: RefCell<Vec<adw::ActionRow>>,
    pub details: adw::ExpanderRow,
    facts: Facts,
}

/// The rows behind "Details".
struct Facts {
    real_name: adw::ActionRow,
    address: adw::ActionRow,
    server: adw::ActionRow,
    connection: adw::ActionRow,
    program: adw::ActionRow,
}

/// A row with a small name above its value, which the user can copy.
fn fact(name: &str) -> adw::ActionRow {
    adw::ActionRow::builder()
        .title(name)
        .use_markup(false)
        .subtitle_selectable(true)
        .css_classes(["property"])
        .build()
}

fn quiet_label() -> gtk::Label {
    gtk::Label::builder()
        .css_classes(["quiet"])
        .wrap(true)
        .wrap_mode(gtk::pango::WrapMode::WordChar)
        .justify(gtk::Justification::Center)
        .build()
}

impl Facts {
    fn new() -> Self {
        Self {
            real_name: fact(&gettext("Real Name")),
            address: fact(&gettext("Address")),
            server: fact(&gettext("Server")),
            connection: fact(&gettext("Connection")),
            // Translators: The IRC program of a person, such as "Irssi 1.4".
            program: fact(&gettext("Program")),
        }
    }

    const fn rows(&self) -> [&adw::ActionRow; 5] {
        [&self.real_name, &self.address, &self.server, &self.connection, &self.program]
    }

    fn show(&self, details: &Details) {
        let is_known = details.address.is_some();
        let connection =
            if details.is_encrypted { gettext("Encrypted") } else { gettext("Not encrypted") };
        let values = [
            details.real_name.as_deref(),
            details.address.as_deref(),
            details.server.as_deref(),
            is_known.then_some(connection.as_str()),
            details.program.as_deref(),
        ];
        for (row, value) in self.rows().into_iter().zip(values) {
            row.set_subtitle(value.unwrap_or_default());
            row.set_visible(value.is_some());
        }
    }
}

impl Card {
    fn new(network: &str, nick: &str, handlers: Rc<Handlers>) -> Rc<Self> {
        let name = gtk::Label::builder()
            .label(nick)
            .wrap(true)
            .wrap_mode(gtk::pango::WrapMode::Char)
            .justify(gtk::Justification::Center)
            .build();
        let (login, presence) = (quiet_label(), quiet_label());
        let star = gtk::ToggleButton::new();
        let chat = gtk::Button::builder()
            .label(gettext("_Private Chat"))
            .use_underline(true)
            .halign(gtk::Align::Center)
            .css_classes(["pill", "suggested-action"])
            .build();
        let note = adw::EntryRow::builder().title(gettext("Note for Yourself")).build();
        let channels = fact(&gettext("Shared Channels"));
        let own = adw::PreferencesGroup::new();
        own.add(&note);
        own.add(&channels);
        let ignore = adw::SwitchRow::builder()
            .title(gettext("Ignore"))
            .subtitle(gettext("Hides the messages, but keeps them"))
            .build();
        own.add(&ignore);
        let last = adw::PreferencesGroup::builder().title(gettext("Last Messages")).build();
        let facts = Facts::new();
        let details = adw::ExpanderRow::builder().title(gettext("Details")).build();
        for row in facts.rows() {
            details.add_row(row);
        }
        let more = adw::PreferencesGroup::new();
        more.add(&details);

        let head = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(6).build();
        head.append(&name);
        // The server names the account a moment later, and its line has a place until then.
        head.append(&presence);
        head.append(&login);
        let content = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(24)
            .margin_start(12)
            .margin_end(12)
            .margin_bottom(24)
            .build();
        let parts: [&gtk::Widget; 5] = [
            head.upcast_ref(),
            chat.upcast_ref(),
            own.upcast_ref(),
            last.upcast_ref(),
            more.upcast_ref(),
        ];
        for part in parts {
            content.append(part);
        }
        let bar = adw::HeaderBar::builder().show_title(false).build();
        bar.pack_start(&star);
        let view = adw::ToolbarView::new();
        view.add_top_bar(&bar);
        view.set_content(Some(
            &gtk::ScrolledWindow::builder()
                .hscrollbar_policy(gtk::PolicyType::Never)
                .propagate_natural_height(true)
                .child(&content)
                .build(),
        ));
        let dialog = adw::Dialog::builder().title(nick).content_width(WIDTH).child(&view).build();
        let card = Rc::new(Self {
            dialog,
            network: network.to_owned(),
            nick: nick.to_owned(),
            handlers,
            account: RefCell::default(),
            name,
            login,
            presence,
            star,
            is_following: Cell::default(),
            chat,
            note,
            saved: RefCell::default(),
            own,
            channels,
            ignore,
            last,
            messages: RefCell::default(),
            details,
            facts,
        });
        card.connect();
        card
    }

    fn connect(self: &Rc<Self>) {
        let weak = Rc::downgrade(self);
        self.chat.connect_clicked(move |_| {
            if let Some(card) = weak.upgrade() {
                card.dialog.close();
                let (network, chat) = (card.network.clone(), card.nick.clone());
                (card.handlers.talk)(Place { network, chat });
            }
        });
        let weak = Rc::downgrade(self);
        self.star.connect_toggled(move |star| {
            let Some(card) = weak.upgrade() else { return };
            card.name_star();
            if !card.is_following.get() {
                card.change(PersonChange::Star(star.is_active()));
            }
        });
        let weak = Rc::downgrade(self);
        self.ignore.connect_active_notify(move |ignore| {
            if let Some(card) = weak.upgrade().filter(|card| !card.is_following.get()) {
                card.change(PersonChange::Ignore(ignore.is_active()));
            }
        });
        let weak = Rc::downgrade(self);
        let save = Rc::new(move || {
            if let Some(card) = weak.upgrade() {
                card.save_note();
            }
        });
        // Enter saves the note, and so does everything else that the user does after typing it.
        let entered = Rc::clone(&save);
        self.note.connect_entry_activated(move |_| entered());
        let focus = gtk::EventControllerFocus::new();
        let left = Rc::clone(&save);
        focus.connect_leave(move |_| left());
        self.note.add_controller(focus);
        self.dialog.connect_closed(move |_| save());
        let weak = Rc::downgrade(self);
        self.details.connect_expanded_notify(move |details| {
            let Some(card) = weak.upgrade().filter(|_| details.is_expanded()) else { return };
            let (network, nick) = (card.network.clone(), card.nick.clone());
            (card.handlers.send)(Request::AskProgram { network, nick });
        });
    }

    fn change(&self, change: PersonChange) {
        let (network, nick) = (self.network.clone(), self.nick.clone());
        let account = self.account.borrow().clone();
        (self.handlers.send)(Request::ChangePerson { network, nick, account, change });
    }

    fn save_note(&self) {
        let note = self.note.text();
        if note.trim() != *self.saved.borrow() {
            note.trim().clone_into(&mut self.saved.borrow_mut());
            self.change(PersonChange::Note(note.into()));
        }
    }

    fn name_star(&self) {
        let is_starred = self.star.is_active();
        let name = if is_starred { gettext("Remove Star") } else { gettext("Add Star") };
        self.star.set_icon_name(if is_starred {
            "starred-symbolic"
        } else {
            "non-starred-symbolic"
        });
        self.star.set_tooltip_text(Some(&name));
        self.star.update_property(&[gtk::accessible::Property::Label(&name)]);
    }

    fn show(self: &Rc<Self>, person: &Person, is_online: bool, clock: &Clock) {
        self.account.replace(person.account.clone());
        self.name.set_css_classes(&["title-2", &person::style(&person.nick, person.is_own)]);
        self.login.set_text(&login(person));
        self.presence.set_text(&presence(person, is_online));
        self.star.set_visible(!person.is_own);
        self.chat.set_visible(!person.is_own);
        self.is_following.set(true);
        self.star.set_active(person.is_starred);
        self.ignore.set_active(person.is_ignored);
        self.is_following.set(false);
        self.name_star();
        // The user can be typing already.
        if self.note.text().trim() == *self.saved.borrow() {
            self.note.set_text(&person.note);
            self.saved.replace(person.note.clone());
        }
        self.note.set_visible(!person.is_own);
        self.ignore.set_visible(!person.is_own);
        self.channels.set_subtitle(&person.channels.join(", "));
        self.channels.set_visible(!person.channels.is_empty());
        self.own.set_visible(!person.is_own || !person.channels.is_empty());
        self.show_messages(&person.last, clock);
        self.facts.show(&person.details);
        self.details.set_visible(is_online && person.presence != Presence::Offline);
    }

    fn show_messages(self: &Rc<Self>, hits: &[Hit], clock: &Clock) {
        for row in self.messages.take() {
            self.last.remove(&row);
        }
        let now = glib::real_time() / 1000;
        for hit in hits {
            let row = adw::ActionRow::builder()
                .use_markup(false)
                .title(title(hit))
                .title_lines(2)
                .subtitle_lines(1)
                .subtitle(place(hit, &clock.short(hit.line.time, now)))
                .activatable(true)
                .build();
            let weak = Rc::downgrade(self);
            let place = Place { network: hit.network.clone(), chat: hit.chat.clone() };
            let line = hit.line.id;
            row.connect_activated(move |_| {
                if let Some(card) = weak.upgrade() {
                    card.dialog.close();
                    (card.handlers.open)(place.clone(), line);
                }
            });
            self.last.add(&row);
            self.messages.borrow_mut().push(row);
        }
        self.last.set_visible(!hits.is_empty());
    }
}

fn login(person: &Person) -> String {
    let is_here = matches!(person.presence, Presence::Online | Presence::Away { .. });
    match &person.account {
        // The name is above this line already.
        Some(account) if is_here && account.to_lowercase() == person.nick.to_lowercase() => {
            gettext("Logged in")
        }
        Some(account) if is_here => gettext("Logged in as {account}").replace("{account}", account),
        Some(account) => gettext("Account {account}").replace("{account}", account),
        // Only the answer of the server is sure about this.
        None if is_here && person.details.address.is_some() => gettext("Not logged in"),
        None => String::new(),
    }
}

fn presence(person: &Person, is_online: bool) -> String {
    match &person.presence {
        _ if !is_online => gettext("The network is not connected"),
        Presence::Unknown => String::new(),
        Presence::Online => gettext("Online"),
        Presence::Away { text } if text.is_empty() => gettext("Away"),
        Presence::Away { text } => gettext("Away: {text}").replace("{text}", text),
        Presence::Offline => gettext("Offline"),
    }
}

/// The text of a message without its styles.
fn title(hit: &Hit) -> String {
    let text = text::letters(&hit.line.text);
    match hit.line.kind {
        Kind::Action => format!("{} {text}", hit.line.nick),
        // Translators: A person offered a file with this name.
        Kind::File => gettext("Offers the file {name}").replace("{name}", &text),
        _ => text,
    }
}

/// Where and when a person wrote a message.
fn place(hit: &Hit, time: &str) -> String {
    let is_private = hit.chat.to_lowercase() == hit.line.nick.to_lowercase();
    let chat = if is_private { gettext("Private chat") } else { hit.chat.clone() };
    // Translators: The place and the time of a message, such as "#fedora, 20:14".
    gettext("{chat}, {time}").replace("{chat}", &chat).replace("{time}", time)
}
