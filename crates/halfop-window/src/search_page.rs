//! The page that searches the history. It stands in the place of the chat.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

use adw::prelude::*;
use gettextrs::{gettext, ngettext};
use gtk::glib::BoxedAnyObject;
use gtk::{gdk, gio, glib, pango};
use halfop_link::{Hit, Kind, Request};

use crate::announce::announce;
use crate::color::{self, Theme};
use crate::lists::{self, Layout};
use crate::model::Place;
use crate::results::{self, Row, Search};
use crate::rows::Clock;
use crate::search::{self, Mistake};
use crate::{person, text};

/// A search starts after this pause. A fast writer needs no search for each letter.
const PAUSE: Duration = Duration::from_millis(60);
/// A search that takes longer than this shows that it works.
const PATIENCE: Duration = Duration::from_millis(400);
/// The number of names that complete a filter.
const MOST_NAMES: usize = 6;

const HERE: &str = "here";
const EVERYWHERE: &str = "everywhere";

pub struct Handlers {
    pub send: Box<dyn Fn(Request)>,
    /// Goes to a line in its chat.
    pub open: Box<dyn Fn(Place, i64)>,
    /// Goes back to the chat.
    pub close: Box<dyn Fn()>,
}

pub struct SearchPage {
    pub view: gtk::Box,
    entry: gtk::SearchEntry,
    /// The chat, or all networks.
    scope: adw::ToggleGroup,
    here: adw::Toggle,
    /// The names that complete a filter.
    names: adw::WrapBox,
    pages: gtk::Stack,
    nothing: adw::StatusPage,
    everywhere: gtk::Button,
    list: gtk::ListView,
    store: gio::ListStore,
    /// The chat that was open. The page of a network has no chat to search.
    place: RefCell<Option<Place>>,
    people: RefCell<Vec<String>>,
    chats: RefCell<Vec<String>>,
    search: RefCell<Search>,
    clock: RefCell<Clock>,
    /// Counts the changes of the text, so that only the last one starts a search.
    turn: Cell<u32>,
    handlers: Handlers,
}

impl SearchPage {
    pub fn new(layout: &Layout, clock: Clock, handlers: Handlers) -> Rc<Self> {
        let entry =
            gtk::SearchEntry::builder().search_delay(0).hexpand(true).width_chars(16).build();
        entry.update_property(&[gtk::accessible::Property::Label(&gettext("Search"))]);
        let scope = adw::ToggleGroup::new();
        let here = adw::Toggle::builder().name(HERE).build();
        let everywhere =
            adw::Toggle::builder().name(EVERYWHERE).label(gettext("All Chats")).build();
        scope.add(here.clone());
        scope.add(everywhere);
        let bar = adw::WrapBox::builder()
            .child_spacing(6)
            .line_spacing(6)
            .margin_start(12)
            .margin_end(12)
            .margin_top(6)
            .margin_bottom(6)
            .build();
        bar.append(&entry);
        bar.append(&scope);
        let names = adw::WrapBox::builder()
            .child_spacing(6)
            .line_spacing(6)
            .margin_start(12)
            .margin_end(12)
            .margin_bottom(6)
            .visible(false)
            .build();

        let store = gio::ListStore::new::<BoxedAnyObject>();
        let list = gtk::ListView::builder()
            .model(&gtk::NoSelection::new(Some(store.clone())))
            .single_click_activate(true)
            .css_classes(["results"])
            .build();
        list.update_property(&[gtk::accessible::Property::Label(&gettext("Found messages"))]);
        let button = gtk::Button::builder()
            .label(gettext("Search in All Chats"))
            .css_classes(["pill"])
            .halign(gtk::Align::Center)
            .build();
        let nothing =
            adw::StatusPage::builder().title(gettext("No Messages Found")).child(&button).build();
        nothing.set_icon_name(Some("system-search-symbolic"));
        let pages = gtk::Stack::builder().vexpand(true).build();
        let hits = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .child(&list)
            .build();
        pages.add_named(&hits, Some("hits"));
        pages.add_named(&nothing, Some("nothing"));

        let view = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .css_classes(["conversation", "search"])
            .build();
        view.append(&bar);
        view.append(&names);
        view.append(&pages);
        let page = Rc::new(Self {
            view,
            entry,
            scope,
            here,
            names,
            pages,
            nothing,
            everywhere: button,
            list,
            store,
            place: RefCell::default(),
            people: RefCell::default(),
            chats: RefCell::default(),
            search: RefCell::default(),
            clock: RefCell::new(clock),
            turn: Cell::default(),
            handlers,
        });
        page.pages.add_named(&page.help(), Some("help"));
        page.list.set_factory(Some(&page.factory(layout)));
        page.connect();
        page
    }

    fn connect(self: &Rc<Self>) {
        let weak = Rc::downgrade(self);
        self.entry.connect_changed(move |_| {
            if let Some(page) = weak.upgrade() {
                page.show_names();
                page.search_soon();
            }
        });
        let weak = Rc::downgrade(self);
        self.scope.connect_active_name_notify(move |_| {
            if let Some(page) = weak.upgrade() {
                page.show_scope();
                page.search_now();
            }
        });
        let weak = Rc::downgrade(self);
        self.everywhere.connect_clicked(move |_| {
            if let Some(page) = weak.upgrade() {
                page.scope.set_active_name(Some(EVERYWHERE));
                page.entry.grab_focus();
            }
        });
        // Enter goes to the newest hit.
        let weak = Rc::downgrade(self);
        self.entry.connect_activate(move |_| {
            if let Some(page) = weak.upgrade() {
                let first = page.search.borrow().hits.first().cloned();
                if let Some(Hit { network, chat, line }) = first {
                    (page.handlers.open)(Place { network, chat }, line.id);
                }
            }
        });
        let weak = Rc::downgrade(self);
        self.list.connect_activate(move |_, position| {
            let Some(page) = weak.upgrade() else { return };
            let object = page.store.item(position).and_downcast::<BoxedAnyObject>();
            let row = object.map(|object| object.borrow::<Row>().clone());
            match row {
                Some(Row::Hit { place, line, .. }) => (page.handlers.open)(place, line.id),
                Some(Row::More) => page.go_on(),
                Some(Row::Chat(_)) | None => {}
            }
        });
        let keys = gtk::EventControllerKey::new();
        keys.set_propagation_phase(gtk::PropagationPhase::Capture);
        let weak = Rc::downgrade(self);
        keys.connect_key_pressed(move |_, key, _, state| {
            let Some(page) = weak.upgrade() else { return glib::Propagation::Proceed };
            let has_keys =
                state.intersects(gdk::ModifierType::CONTROL_MASK | gdk::ModifierType::ALT_MASK);
            let is_typing = page.entry.focus_child().is_some();
            match key {
                gdk::Key::Escape => (page.handlers.close)(),
                gdk::Key::Down if is_typing && !has_keys => {
                    page.list.grab_focus();
                }
                // Tab takes the first name while there is one.
                gdk::Key::Tab if is_typing && !has_keys && page.names.is_visible() => {
                    if let Some(first) = page.names.first_child().and_downcast::<gtk::Button>() {
                        first.emit_clicked();
                    }
                }
                _ => return glib::Propagation::Proceed,
            }
            glib::Propagation::Stop
        });
        self.view.add_controller(keys);
    }

    /// Opens the page for a chat. The text of the last search is still there, and the next letter replaces it.
    pub fn start(self: &Rc<Self>, place: Place, people: Vec<String>, chats: Vec<String>) {
        self.people.replace(people);
        self.chats.replace(chats);
        let is_chat = !place.chat.is_empty();
        self.here.set_label(Some(&place.chat));
        self.scope.set_visible(is_chat);
        let is_new = self.place.replace(Some(place.clone())) != Some(place);
        if is_new {
            self.scope.set_active_name(Some(if is_chat { HERE } else { EVERYWHERE }));
        }
        self.show_scope();
        self.search_now();
        self.focus();
    }

    /// Moves the focus to the end of the search text, so that a new letter does not replace it.
    pub fn enter(&self) -> Option<gtk::Widget> {
        let text = self.entry.delegate().and_downcast::<gtk::Text>()?;
        text.grab_focus_without_selecting();
        text.set_position(-1);
        Some(text.upcast())
    }

    pub fn focus(&self) {
        self.entry.grab_focus();
        self.entry.select_region(0, -1);
    }

    pub fn set_clock(&self, clock: Clock) {
        self.clock.replace(clock);
        self.show_hits();
    }

    fn is_everywhere(&self) -> bool {
        self.scope.active_name().is_some_and(|name| name == EVERYWHERE)
    }

    fn show_scope(&self) {
        let text = if self.is_everywhere() {
            gettext("Search in all chats")
        } else {
            let place = self.place.borrow();
            let chat = place.as_ref().map_or("", |place| &place.chat);
            gettext("Search in {chat}").replace("{chat}", chat)
        };
        self.entry.set_placeholder_text(Some(&text));
    }

    fn search_soon(self: &Rc<Self>) {
        let turn = self.turn.get().wrapping_add(1);
        self.turn.set(turn);
        let weak = Rc::downgrade(self);
        glib::timeout_add_local_once(PAUSE, move || {
            if let Some(page) = weak.upgrade().filter(|page| page.turn.get() == turn) {
                page.search_now();
            }
        });
    }

    fn search_now(self: &Rc<Self>) {
        self.turn.set(self.turn.get().wrapping_add(1));
        match search::read(&self.entry.text()) {
            Ok(mut query) => {
                let place = self.place.borrow().clone().filter(|_| !self.is_everywhere());
                query.place = place.map(|place| (place.network, place.chat));
                let request = self.search.borrow_mut().start(query);
                (self.handlers.send)(request);
                self.wait();
            }
            Err(mistake) => {
                self.search.borrow_mut().stop();
                self.store.remove_all();
                if mistake == Mistake::Empty {
                    self.pages.set_visible_child_name("help");
                } else {
                    let (title, text) = mistake.texts();
                    self.say(&title, &text, false);
                }
            }
        }
    }

    /// Shows that a search works, if it takes long.
    fn wait(self: &Rc<Self>) {
        let turn = self.turn.get();
        let weak = Rc::downgrade(self);
        glib::timeout_add_local_once(PATIENCE, move || {
            let Some(page) = weak.upgrade().filter(|page| page.turn.get() == turn) else { return };
            let search = page.search.borrow();
            if search.is_running && search.hits.is_empty() {
                page.say(&gettext("Searching…"), "", false);
            }
        });
    }

    fn go_on(&self) {
        let request = self.search.borrow_mut().go_on();
        if let Some(request) = request {
            (self.handlers.send)(request);
        }
    }

    /// Takes the answer of the background part.
    pub fn add(&self, number: u64, hits: Vec<Hit>, next: Option<i64>) {
        if !self.search.borrow_mut().add(number, hits, next) {
            return;
        }
        let request = self.search.borrow_mut().fill();
        let is_done = request.is_none();
        if let Some(request) = request {
            (self.handlers.send)(request);
        }
        self.show_hits();
        let count = self.search.borrow().hits.len();
        if count > 0 {
            self.pages.set_visible_child_name("hits");
        } else if is_done {
            self.say(&gettext("No Messages Found"), "", !self.is_everywhere());
        }
        if is_done {
            let number = u32::try_from(count).unwrap_or(u32::MAX);
            let text = ngettext("%d message found", "%d messages found", number);
            let text = text.replace("%d", &count.to_string());
            announce(&self.view, &text, gtk::AccessibleAnnouncementPriority::Medium);
        }
    }

    /// Removes a deleted message.
    pub fn forget(&self, line: i64) {
        if self.search.borrow_mut().hits.extract_if(.., |hit| hit.line.id == line).count() > 0 {
            self.show_hits();
        }
    }

    /// Shows a text in the place of the hits.
    fn say(&self, title: &str, text: &str, can_widen: bool) {
        self.nothing.set_title(&glib::markup_escape_text(title));
        self.nothing.set_description(Some(&glib::markup_escape_text(text)));
        self.everywhere.set_visible(can_widen);
        self.pages.set_visible_child_name("nothing");
    }

    fn show_hits(&self) {
        let now = glib::real_time() / 1000;
        let rows = results::rows(&self.search.borrow(), &self.clock.borrow(), now);
        lists::replace(&self.store, &rows);
    }

    /// Shows the names that complete the filter at the end of the text.
    fn show_names(self: &Rc<Self>) {
        self.names.remove_all();
        let found = search::complete(
            &self.entry.text(),
            &self.people.borrow(),
            &self.chats.borrow(),
            MOST_NAMES,
        );
        for (name, text) in &found {
            let button = gtk::Button::builder().label(name).can_focus(false).build();
            let (weak, text) = (Rc::downgrade(self), text.clone());
            button.connect_clicked(move |_| {
                if let Some(page) = weak.upgrade() {
                    page.fill(&text);
                }
            });
            self.names.append(&button);
        }
        self.names.set_visible(!found.is_empty());
    }

    /// Changes the text, and leaves the cursor at its end.
    fn fill(&self, text: &str) {
        self.entry.set_text(text);
        self.entry.grab_focus();
        self.entry.set_position(-1);
    }

    /// The filters with their examples, which stand here until the user types something.
    fn help(self: &Rc<Self>) -> adw::PreferencesPage {
        let group = adw::PreferencesGroup::builder().title(gettext("Filters")).build();
        for (example, meaning) in search::filters() {
            let row = adw::ActionRow::builder().title(meaning).activatable(true).build();
            let label = gtk::Label::builder().label(example).css_classes(["quiet"]).build();
            row.add_suffix(&label);
            let weak = Rc::downgrade(self);
            // The part after the colon is only an example, except for the filters without a name.
            let has_name = !["has:", "is:"].iter().any(|start| example.starts_with(start));
            let end = if has_name {
                example.find(':').map_or(0, |colon| colon + 1)
            } else {
                example.len()
            };
            let filter = if has_name { example[..end].to_owned() } else { format!("{example} ") };
            row.connect_activated(move |_| {
                if let Some(page) = weak.upgrade() {
                    page.fill(&filter);
                }
            });
            group.add(&row);
        }
        let page = adw::PreferencesPage::new();
        page.add(&group);
        page
    }

    fn factory(self: &Rc<Self>, layout: &Layout) -> gtk::SignalListItemFactory {
        let factory = gtk::SignalListItemFactory::new();
        let bodies = layout.clone();
        factory.connect_setup(move |_, item| {
            if let Some(item) = item.downcast_ref::<gtk::ListItem>() {
                item.set_child(Some(&empty_row(&bodies)));
            }
        });
        let layout = layout.clone();
        factory.connect_bind(move |_, item| {
            let Some(item) = item.downcast_ref::<gtk::ListItem>() else { return };
            let object = item.item().and_downcast::<BoxedAnyObject>();
            let row = item.child().and_downcast::<gtk::Box>();
            let (Some(object), Some(row)) = (object, row) else { return };
            let spoken = bind(&row, &object.borrow::<Row>());
            let is_chat = matches!(&*object.borrow::<Row>(), Row::Chat(_));
            item.set_activatable(!is_chat);
            item.set_focusable(!is_chat);
            item.set_accessible_label(&spoken);
            if let Some(body) = row.last_child().and_downcast::<gtk::Box>() {
                layout.arrange(&body);
            }
        });
        // The marks and the colors in a text depend on the background.
        let weak = Rc::downgrade(self);
        color::connect_changed(move || {
            if let Some(page) = weak.upgrade() {
                page.store.remove_all();
                page.show_hits();
            }
        });
        factory
    }
}

/// A row for any value: the time, the nick and the text, or one text over the whole width.
fn empty_row(layout: &Layout) -> gtk::Box {
    let label = |class: &str| {
        let label = gtk::Label::builder().css_classes([class]).xalign(0.0).yalign(0.0);
        label.valign(gtk::Align::BaselineFill).build()
    };
    let title = label("place");
    title.set_ellipsize(pango::EllipsizeMode::End);
    lists::explain_cut(&title);
    let time = label("date");
    let nick = label("nick");
    nick.set_ellipsize(pango::EllipsizeMode::End);
    nick.set_max_width_chars(1);
    lists::explain_cut(&nick);
    let content = label("content");
    content.set_hexpand(true);
    content.set_wrap(true);
    content.set_wrap_mode(pango::WrapMode::WordChar);
    let body = gtk::Box::builder().hexpand(true).valign(gtk::Align::BaselineFill).build();
    body.append(&nick);
    body.append(&content);
    layout.add(&body);
    let row = gtk::Box::builder().spacing(12).build();
    row.append(&title);
    row.append(&time);
    row.append(&body);
    row
}

/// Fills a row, and returns what a screen reader says.
fn bind(row: &gtk::Box, value: &Row) -> String {
    let labels = || {
        let title = row.first_child().and_downcast::<gtk::Label>()?;
        let time = title.next_sibling().and_downcast::<gtk::Label>()?;
        let body = time.next_sibling()?;
        let nick = body.first_child().and_downcast::<gtk::Label>()?;
        let content = nick.next_sibling().and_downcast::<gtk::Label>()?;
        Some((title, time, body, nick, content))
    };
    let Some((title, time, body, nick, content)) = labels() else { return String::new() };
    let is_hit = matches!(value, Row::Hit { .. });
    title.set_visible(!is_hit);
    time.set_visible(is_hit);
    body.set_visible(is_hit);
    match value {
        Row::Chat(place) => {
            row.set_css_classes(&["found-in"]);
            row.set_tooltip_text(None);
            let network = glib::markup_escape_text(&place.network);
            let chat = glib::markup_escape_text(&place.chat);
            title.set_markup(&if chat.is_empty() {
                format!("<b>{network}</b>")
            } else {
                format!("<b>{chat}</b>  {network}")
            });
            title.text().to_string()
        }
        Row::More => {
            row.set_css_classes(&["more"]);
            row.set_tooltip_text(None);
            let text = gettext("Show Older Messages");
            title.set_text(&text);
            text
        }
        Row::Hit { time: shown_time, exact_time, line, marks, .. } => {
            row.set_css_classes(&["hit"]);
            row.set_tooltip_text(Some(exact_time));
            time.set_text(shown_time);
            time.set_css_classes(&["date", "quiet"]);
            nick.set_text(&line.nick);
            nick.set_css_classes(&["nick", &person::style(&line.nick, line.is_own)]);
            // A click goes to the message, so the links in it are only text here.
            let markup = text::plain_markup(&line.text, Theme::current());
            content.set_markup(&match line.kind {
                Kind::Action => format!("<i>{markup}</i>"),
                _ => markup,
            });
            content.set_attributes(Some(&mark(&content.text(), marks)));
            format!("{} {}, {}", line.nick, content.text(), exact_time)
        }
    }
}

/// Marks the searched texts with the accent color.
fn mark(text: &str, marks: &[String]) -> pango::AttrList {
    let list = pango::AttrList::new();
    let accent = adw::StyleManager::default().accent_color_rgba();
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "the part is from 0 to 1"
    )]
    let part = |part: f32| (part * f32::from(u16::MAX)) as u16;
    for range in results::places(text, marks) {
        let number = |place: usize| u32::try_from(place).unwrap_or(u32::MAX);
        let color = pango::AttrColor::new_background(
            part(accent.red()),
            part(accent.green()),
            part(accent.blue()),
        );
        let strength = pango::AttrInt::new_background_alpha(part(color::MARK));
        for mut attribute in [color.upcast(), strength.upcast()] {
            attribute.set_start_index(number(range.start));
            attribute.set_end_index(number(range.end));
            list.insert(attribute);
        }
    }
    list
}
