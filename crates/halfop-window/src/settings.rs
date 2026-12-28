//! The settings window. The background part has the settings file, so a change goes there and comes back.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use adw::prelude::*;
use gettextrs::gettext;
use gtk::{gdk, glib};
use halfop_link::{
    CopyFormat, Ignored, Network, Preferences, Request, TEXT_SIZES, WhenClosed, WhenMetered,
};

use crate::form;
use crate::history::Deed;
use crate::model::Place;

mod chat;
mod ignored;
mod keywords;
mod shortcuts;

use ignored::IgnoredPeople;
use keywords::Keywords;

/// The way to a setting. It serves for reading and for writing.
trait Way<T>: Fn(&mut Preferences) -> &mut T + 'static {}
impl<T, F: Fn(&mut Preferences) -> &mut T + 'static> Way<T> for F {}
/// Shows the value of a row.
type Show = Box<dyn Fn(&mut Preferences)>;
/// Opens the form that exports or deletes messages.
type OpenHistory = Box<dyn Fn(Deed, Option<&Place>)>;

/// What the settings window needs from the other parts of the window.
pub struct Handlers {
    /// Passes a request to the background part.
    pub send: Box<dyn Fn(Request)>,
    pub add_network: Box<dyn Fn()>,
    /// Takes the shortcuts away while the user chooses new ones, or gives them back.
    pub pause_shortcuts: Box<dyn Fn(bool)>,
    /// Asks whether to delete all data.
    pub delete_all: Box<dyn Fn()>,
    /// The form is about one chat, or about all of them.
    pub history: OpenHistory,
    /// Opens the form of a network.
    pub edit: Box<dyn Fn(&str)>,
}

/// The rows of the open window, which show the settings and change them.
struct Rows {
    current: RefCell<Preferences>,
    shows: RefCell<Vec<Show>>,
    /// The groups with rows that few people need.
    advanced: RefCell<Vec<adw::PreferencesGroup>>,
    /// The rows change because of new settings, and not because of the user.
    is_showing: Cell<bool>,
    handlers: Rc<Handlers>,
}

struct Open {
    dialog: adw::PreferencesDialog,
    rows: Rc<Rows>,
    networks: NetworkRows,
    keywords: Rc<Keywords>,
    ignored: Rc<IgnoredPeople>,
    /// The bytes that the history needs.
    size: gtk::Label,
}

pub struct Settings {
    handlers: Rc<Handlers>,
    open: Rc<RefCell<Option<Open>>>,
    /// The settings of a single chat.
    chat: Rc<RefCell<Option<OpenChat>>>,
}

struct OpenChat {
    dialog: adw::PreferencesDialog,
    rows: Rc<Rows>,
}

impl Settings {
    pub fn new(handlers: Handlers) -> Self {
        Self { handlers: Rc::new(handlers), open: Rc::default(), chat: Rc::default() }
    }

    /// Opens the settings above a window.
    pub fn open(
        &self,
        parent: &impl IsA<gtk::Widget>,
        preferences: &Preferences,
        networks: &[Network],
        ignored: &[Ignored],
    ) {
        if self.open.borrow().is_some() {
            return;
        }
        let rows = Rows::new(&self.handlers);
        let dialog = adw::PreferencesDialog::builder()
            .title(gettext("Settings"))
            .search_enabled(true)
            // The names of all pages fit beside each other, and the window has the same height with each page.
            .content_width(860)
            .content_height(560)
            .build();
        keep_space_key(&dialog);
        let keywords = Keywords::new(&dialog, &rows);
        let network_rows = NetworkRows::new(&rows.handlers);
        let ignored_people = IgnoredPeople::new(&dialog, &rows.handlers);
        // The search of the library knows only the groups that are visible when their page comes into the dialog.
        ignored_people.show(ignored);
        dialog.add(&messages(&rows));
        dialog.add(&notifications(&rows, &keywords.group));
        let size = gtk::Label::builder().css_classes(["quiet", "numeric"]).build();
        dialog.add(&privacy(&rows, &size, &ignored_people.group));
        dialog.add(&connections(&rows, &network_rows.group));
        dialog.add(&shortcuts::page(&rows));
        for group in rows.advanced.take() {
            group.set_visible(false);
        }
        let open = Rc::clone(&self.open);
        dialog.connect_closed(move |_| drop(open.take()));
        dialog.present(Some(parent));
        self.open.replace(Some(Open {
            dialog,
            rows,
            networks: network_rows,
            keywords,
            ignored: ignored_people,
            size,
        }));
        self.show(preferences);
        self.show_networks(networks);
        (self.handlers.send)(Request::Stored);
    }

    /// Opens the settings that one chat has for itself.
    pub fn open_chat(
        &self,
        parent: &impl IsA<gtk::Widget>,
        preferences: &Preferences,
        place: &Place,
        is_channel: bool,
    ) {
        if self.chat.borrow().is_some() {
            return;
        }
        let rows = Rows::new(&self.handlers);
        let title = gettext("Settings of {chat}").replace("{chat}", &place.chat);
        let dialog = adw::PreferencesDialog::builder().title(title).content_width(480).build();
        dialog.add(&chat::page(&rows, place, is_channel));
        rows.show(preferences);
        let open = Rc::clone(&self.chat);
        dialog.connect_closed(move |_| drop(open.take()));
        dialog.present(Some(parent));
        self.chat.replace(Some(OpenChat { dialog, rows }));
    }

    /// Shows the settings of the background part, which can be others than those that the user chose.
    pub fn show(&self, preferences: &Preferences) {
        if let Some(chat) = &*self.chat.borrow() {
            chat.rows.show(preferences);
        }
        let open = self.open.borrow();
        let Some(open) = &*open else { return };
        open.rows.show(preferences);
        open.keywords.show(&preferences.notifications.keywords);
    }

    pub fn show_ignored(&self, people: &[Ignored]) {
        if let Some(open) = &*self.open.borrow() {
            open.ignored.show(people);
        }
    }

    pub fn show_networks(&self, networks: &[Network]) {
        if let Some(open) = &*self.open.borrow() {
            open.networks.show(networks);
            open.keywords.set_networks(networks);
        }
    }

    pub fn show_size(&self, bytes: u64) {
        if let Some(open) = &*self.open.borrow() {
            open.size.set_text(&glib::format_size(bytes));
        }
    }

    pub fn close(&self) {
        // The dialog takes itself out of its place while it closes.
        let dialog = self.open.borrow().as_ref().map(|open| open.dialog.clone());
        let chat = self.chat.borrow().as_ref().map(|chat| chat.dialog.clone());
        for dialog in dialog.into_iter().chain(chat) {
            dialog.force_close();
        }
    }

    /// Shows a problem with a change. Without an open settings window, the result is false.
    pub fn show_problem(&self, text: &str) -> bool {
        self.add_toast(adw::Toast::builder().title(text).use_markup(false).build()).is_none()
    }

    /// Shows a notice, or gives it back without an open settings window.
    pub fn add_toast(&self, toast: adw::Toast) -> Option<adw::Toast> {
        let dialog = self.chat.borrow().as_ref().map(|chat| chat.dialog.clone());
        let dialog = dialog.or_else(|| Some(self.open.borrow().as_ref()?.dialog.clone()));
        let Some(dialog) = dialog else { return Some(toast) };
        dialog.add_toast(toast);
        None
    }
}

impl Rows {
    fn new(handlers: &Rc<Handlers>) -> Rc<Self> {
        Rc::new(Self {
            current: RefCell::default(),
            shows: RefCell::default(),
            advanced: RefCell::default(),
            is_showing: Cell::default(),
            handlers: Rc::clone(handlers),
        })
    }

    fn show(&self, preferences: &Preferences) {
        self.current.replace(preferences.clone());
        self.is_showing.set(true);
        for show in &*self.shows.borrow() {
            show(&mut preferences.clone());
        }
        self.is_showing.set(false);
    }

    /// Changes the settings as the user wants it.
    fn change(&self, change: impl FnOnce(&mut Preferences)) {
        if self.is_showing.get() {
            return;
        }
        let mut preferences = self.current.borrow().clone();
        change(&mut preferences);
        preferences.tidy();
        if *self.current.borrow() != preferences {
            self.current.replace(preferences.clone());
            (self.handlers.send)(Request::ChangePreferences { preferences });
        }
    }

    fn follow(&self, show: impl Fn(&mut Preferences) + 'static) {
        self.shows.borrow_mut().push(Box::new(show));
    }

    fn switch(self: &Rc<Self>, title: &str, subtitle: &str, way: impl Way<bool>) -> adw::SwitchRow {
        let row = form::switch(title);
        row.set_subtitle(subtitle);
        let way = Rc::new(way);
        let known = Rc::clone(&way);
        let weak = Rc::downgrade(self);
        row.connect_active_notify(move |row| {
            if let Some(rows) = weak.upgrade() {
                rows.change(|preferences| *known(preferences) = row.is_active());
            }
        });
        let shown = row.clone();
        self.follow(move |preferences| shown.set_active(*way(preferences)));
        row
    }

    /// A row with a few values, of which one is selected.
    fn choice<T: Copy + PartialEq + 'static>(
        self: &Rc<Self>,
        title: &str,
        values: Vec<(T, String)>,
        way: impl Way<T>,
    ) -> adw::ComboRow {
        let names: Vec<_> = values.iter().map(|(_, name)| name.as_str()).collect();
        let row = adw::ComboRow::builder()
            .title(title)
            .use_underline(true)
            .model(&gtk::StringList::new(&names))
            .build();
        let values: Rc<[T]> = values.into_iter().map(|(value, _)| value).collect();
        let way = Rc::new(way);
        let (weak, known, target) = (Rc::downgrade(self), Rc::clone(&values), Rc::clone(&way));
        row.connect_selected_notify(move |row| {
            let value = known.get(row.selected() as usize).copied();
            if let (Some(rows), Some(value)) = (weak.upgrade(), value) {
                rows.change(|preferences| *target(preferences) = value);
            }
        });
        let shown = row.clone();
        self.follow(move |preferences| {
            let place = values.iter().position(|value| value == way(preferences));
            shown.set_selected(place.and_then(|place| u32::try_from(place).ok()).unwrap_or(0));
        });
        row
    }

    /// A row with a text that can be empty. The user confirms a change with Enter or with its button.
    fn text(self: &Rc<Self>, title: &str, way: impl Way<Option<String>>) -> adw::EntryRow {
        let row = form::entry(title);
        row.set_show_apply_button(true);
        let way = Rc::new(way);
        let (weak, target) = (Rc::downgrade(self), Rc::clone(&way));
        row.connect_apply(move |row| {
            if let Some(rows) = weak.upgrade() {
                let text = Some(form::text(row)).filter(|text| !text.is_empty());
                rows.change(|preferences| *target(preferences) = text);
            }
        });
        let shown = row.clone();
        self.follow(move |preferences| {
            let text = way(preferences).clone().unwrap_or_default();
            // The user can write in this row while another setting changes.
            if !shown.has_focus() && shown.text() != text {
                shown.set_text(&text);
            }
        });
        row
    }
}

/// Lets the space key press the button or the row with the focus. The search of the library takes this key for itself.
fn keep_space_key(dialog: &adw::PreferencesDialog) {
    let keys = gtk::EventControllerKey::builder()
        .propagation_phase(gtk::PropagationPhase::Capture)
        .build();
    keys.connect_key_pressed(|keys, key, _, state| {
        let focus = keys.widget().and_then(|dialog| dialog.root()).and_then(|root| root.focus());
        let is_plain =
            key == gdk::Key::space && (state & gtk::accelerator_get_default_mod_mask()).is_empty();
        match focus {
            Some(focus) if is_plain && !focus.is::<gtk::Text>() && focus.activate() => {
                glib::Propagation::Stop
            }
            _ => glib::Propagation::Proceed,
        }
    });
    dialog.add_controller(keys);
}

fn page(title: &str, icon: &str) -> adw::PreferencesPage {
    adw::PreferencesPage::builder().title(title).use_underline(true).icon_name(icon).build()
}

fn group(title: &str, rows: &[&gtk::Widget]) -> adw::PreferencesGroup {
    let group = adw::PreferencesGroup::builder().title(title).build();
    for row in rows {
        group.add(*row);
    }
    group
}

/// Adds rows that few people need. They stay hidden until the user opens them, or finds one of them with the search.
fn add_advanced(settings: &Rows, page: &adw::PreferencesPage, rows: &[&gtk::Widget]) {
    let more = adw::ButtonRow::builder()
        .title(gettext("_Advanced"))
        .use_underline(true)
        .end_icon_name("pan-down-symbolic")
        .build();
    let button = group("", &[more.upcast_ref()]);
    page.add(&button);
    let hidden = group(&gettext("Advanced"), rows);
    page.add(&hidden);
    settings.advanced.borrow_mut().push(hidden.clone());
    let (group, all) = (hidden, rows.iter().map(|row| (*row).clone()).collect::<Vec<_>>());
    let open = Rc::new(move || {
        button.set_visible(false);
        group.set_visible(true);
        for row in &all {
            row.set_can_focus(true);
        }
    });
    for row in rows {
        // The library makes a found row ready for the focus, which tells that the user wants to see it.
        row.set_can_focus(false);
        let open = Rc::clone(&open);
        row.connect_can_focus_notify(move |row| {
            if row.can_focus() {
                open();
            }
        });
    }
    more.connect_activated(move |_| open());
}

fn messages(rows: &Rc<Rows>) -> adw::PreferencesPage {
    let page = page(&gettext("_Messages"), "chat-message-new-symbolic");
    let monospace = rows.switch(
        &gettext("Mo_nospace font"),
        &gettext("Code and pictures made of letters keep their columns"),
        |preferences| &mut preferences.messages.monospace,
    );
    let few_colors = rows.switch(
        &gettext("_Fewer nick colors"),
        &gettext("12 colors that stay different for people who see red or green poorly"),
        |preferences| &mut preferences.messages.few_colors,
    );
    let size = rows.choice(
        &gettext("Text si_ze"),
        TEXT_SIZES.into_iter().map(|size| (size, format!("{size}%"))).collect(),
        |preferences| &mut preferences.messages.text_size,
    );
    page.add(&group("", &[size.upcast_ref(), monospace.upcast_ref(), few_colors.upcast_ref()]));
    let copy = rows.choice(
        &gettext("_Copy of several messages"),
        vec![
            (CopyFormat::TimeNickAndText, gettext("Time, Nick and Text")),
            (CopyFormat::NickAndText, gettext("Nick and Text")),
            (CopyFormat::Text, gettext("Text Only")),
        ],
        |preferences| &mut preferences.messages.copy,
    );
    let emoji = rows.switch(
        &gettext("_Emoji for typed signs"),
        &gettext("Shows signs such as :) as a picture"),
        |preferences| &mut preferences.messages.emoji,
    );
    add_advanced(rows, &page, &[copy.upcast_ref(), emoji.upcast_ref()]);
    page
}

fn notifications(rows: &Rc<Rows>, keywords: &adw::PreferencesGroup) -> adw::PreferencesPage {
    let page = page(&gettext("N_otifications"), "preferences-system-notifications-symbolic");
    let text = rows.switch(
        &gettext("Show the message _text"),
        &gettext("Without it, a notification has only the person and the channel"),
        |preferences| &mut preferences.notifications.show_text,
    );
    let sound =
        rows.switch(&gettext("_Sound"), "", |preferences| &mut preferences.notifications.sound);
    page.add(&group("", &[text.upcast_ref(), sound.upcast_ref()]));
    page.add(keywords);
    page
}

/// The rows that open the forms for the messages of a chat, or for all of them.
fn history(rows: &Rc<Rows>, place: Option<&Place>) -> [adw::ButtonRow; 2] {
    [(Deed::Export, gettext("E_xport History…")), (Deed::Delete, gettext("Delete _History…"))].map(
        |(deed, title)| {
            let row = adw::ButtonRow::builder().title(title).use_underline(true).build();
            let (handlers, place) = (Rc::clone(&rows.handlers), place.cloned());
            row.connect_activated(move |_| (handlers.history)(deed, place.as_ref()));
            row
        },
    )
}

fn privacy(
    rows: &Rc<Rows>,
    size: &gtk::Label,
    ignored: &adw::PreferencesGroup,
) -> adw::PreferencesPage {
    let page = page(&gettext("_Privacy"), "preferences-system-privacy-symbolic");
    let typing = rows.switch(
        &gettext("Show others when I _type"),
        &gettext("Only some networks pass it on"),
        |preferences| &mut preferences.privacy.send_typing,
    );
    let away = rows.switch(
        &gettext("A_way when the screen locks"),
        &gettext("Also when nobody uses the computer for a while"),
        |preferences| &mut preferences.privacy.away_when_locked,
    );
    page.add(&group("", &[away.upcast_ref(), typing.upcast_ref()]));
    page.add(ignored);
    let quit = rows.text(&gettext("Message when I _leave a network"), |preferences| {
        &mut preferences.privacy.quit_text
    });
    let away = rows.text(&gettext("Message while I am _away, such as Back at 6"), |preferences| {
        &mut preferences.privacy.away_text
    });
    add_advanced(rows, &page, &[away.upcast_ref(), quit.upcast_ref()]);
    let stored = adw::ActionRow::builder().title(gettext("Space on the disk")).build();
    stored.add_suffix(size);
    let [export, delete] = history(rows, None);
    let all = [stored.upcast_ref(), export.upcast_ref(), delete.upcast_ref()];
    page.add(&group(&gettext("History"), &all));
    let delete =
        adw::ButtonRow::builder().title(gettext("_Delete All Data…")).use_underline(true).build();
    delete.add_css_class("destructive-action");
    let handlers = Rc::clone(&rows.handlers);
    delete.connect_activated(move |_| (handlers.delete_all)());
    page.add(&group("", &[delete.upcast_ref()]));
    page
}

fn connections(rows: &Rc<Rows>, networks: &adw::PreferencesGroup) -> adw::PreferencesPage {
    let page = page(&gettext("Net_works"), "network-server-symbolic");
    page.add(networks);
    let closed = rows.choice(
        &gettext("When the window _closes"),
        vec![
            (None, gettext("Ask")),
            (Some(WhenClosed::StayConnected), gettext("Stay Connected")),
            (Some(WhenClosed::Quit), gettext("Quit")),
        ],
        |preferences| &mut preferences.window.when_closed,
    );
    let login = rows.switch(
        &gettext("_Start when I log in"),
        &gettext("Halfop connects without a window"),
        |preferences| &mut preferences.connections.start_at_login,
    );
    let metered = rows.choice(
        &gettext("On a _metered connection"),
        vec![
            (WhenMetered::LoadLess, gettext("Load Less")),
            (WhenMetered::NoDifference, gettext("No Difference")),
            (WhenMetered::Disconnect, gettext("Disconnect")),
        ],
        |preferences| &mut preferences.connections.when_metered,
    );
    metered.set_subtitle(&gettext("Such as the hotspot of a phone"));
    let background = [closed.upcast_ref(), login.upcast_ref(), metered.upcast_ref()];
    page.add(&group(&gettext("Background"), &background));
    page
}

/// The networks with their nicks. Each row opens the form of its network.
struct NetworkRows {
    group: adw::PreferencesGroup,
    rows: RefCell<Vec<adw::ActionRow>>,
    add: adw::ButtonRow,
    handlers: Rc<Handlers>,
}

impl NetworkRows {
    fn new(handlers: &Rc<Handlers>) -> Self {
        let add = adw::ButtonRow::builder()
            .title(gettext("A_dd a Network…"))
            .use_underline(true)
            .start_icon_name("list-add-symbolic")
            .build();
        let known = Rc::clone(handlers);
        add.connect_activated(move |_| (known.add_network)());
        let group = group("", &[add.upcast_ref()]);
        Self { group, rows: RefCell::default(), add, handlers: Rc::clone(handlers) }
    }

    fn show(&self, networks: &[Network]) {
        let is_same = {
            let rows = self.rows.borrow();
            rows.len() == networks.len()
                && rows.iter().zip(networks).all(|(row, network)| {
                    row.title() == network.name && row.subtitle().as_deref() == Some(&network.nick)
                })
        };
        // A row that comes again would lose the focus.
        if is_same {
            return;
        }
        for row in self.rows.take() {
            self.group.remove(&row);
        }
        self.group.remove(&self.add);
        for network in networks {
            let row = adw::ActionRow::builder()
                .title(&network.name)
                .subtitle(&network.nick)
                .use_markup(false)
                .activatable(true)
                .build();
            row.add_suffix(&gtk::Image::from_icon_name("go-next-symbolic"));
            let (handlers, name) = (Rc::clone(&self.handlers), network.name.clone());
            row.connect_activated(move |_| (handlers.edit)(&name));
            self.group.add(&row);
            self.rows.borrow_mut().push(row);
        }
        self.group.add(&self.add);
    }
}

#[cfg(test)]
mod tests;
