//! The page that searches the history. It stands in the place of the chat.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

use adw::prelude::*;
use gettextrs::{gettext, ngettext};
use gtk::{gdk, glib};
use halfop_link::{Hit, Kind, Notice, Request};

use crate::announce::announce;
use crate::hits::{self, Hits};
use crate::lists::Layout;
use crate::model::Place;
use crate::results::{self, Search};
use crate::rows::Clock;
use crate::search::{self, Mistake};
use crate::skeleton::{self, PATIENCE, Skeleton};

/// A search starts after this pause. A fast writer needs no search for each letter.
const PAUSE: Duration = Duration::from_millis(60);
/// The number of names that complete a filter.
const MOST_NAMES: usize = 6;

const HERE: &str = "here";
const EVERYWHERE: &str = "everywhere";

pub struct Handlers {
    pub hits: hits::Handlers,
    pub send: Box<dyn Fn(Request)>,
    /// Goes back to the chat.
    pub close: Box<dyn Fn()>,
}

pub struct SearchPage {
    pub view: gtk::Box,
    pub notices: adw::ToastOverlay,
    entry: gtk::SearchEntry,
    /// The chat, or all networks.
    scope: adw::ToggleGroup,
    here: adw::Toggle,
    /// The names that complete a filter.
    names: adw::WrapBox,
    pages: gtk::Stack,
    nothing: adw::StatusPage,
    skeleton: Skeleton,
    everywhere: gtk::Button,
    hits: Rc<Hits>,
    /// The chat that was open. The page of a network has no chat to search.
    place: RefCell<Option<Place>>,
    people: RefCell<Vec<String>>,
    chats: RefCell<Vec<String>>,
    search: RefCell<Search>,
    clock: RefCell<Clock>,
    /// Counts the changes of the text, so that only the last one starts a search.
    turn: Cell<u32>,
    send: Box<dyn Fn(Request)>,
    close: Box<dyn Fn()>,
}

impl SearchPage {
    pub fn new(layout: &Layout, clock: Clock, handlers: Handlers) -> Rc<Self> {
        let Handlers { hits, send, close } = handlers;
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

        let hits = Hits::new(layout, &gettext("Found messages"), hits);
        let button = gtk::Button::builder()
            .label(gettext("Search in All Chats"))
            .css_classes(["pill"])
            .halign(gtk::Align::Center)
            .build();
        let nothing =
            adw::StatusPage::builder().title(gettext("No Messages Found")).child(&button).build();
        nothing.set_icon_name(Some("system-search-symbolic"));
        let pages = gtk::Stack::builder().vexpand(true).build();
        pages.add_named(&hits.view, Some("hits"));
        pages.add_named(&nothing, Some("nothing"));
        let skeleton = Skeleton::new(skeleton::Kind::Hits, layout);
        pages.add_named(&skeleton.page(), Some("loading"));

        let view = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .css_classes(["conversation", "search"])
            .build();
        view.append(&bar);
        view.append(&names);
        let notices = adw::ToastOverlay::new();
        notices.set_child(Some(&pages));
        view.append(&notices);
        let page = Rc::new(Self {
            view,
            notices,
            entry,
            scope,
            here,
            names,
            pages,
            nothing,
            skeleton,
            everywhere: button,
            hits,
            place: RefCell::default(),
            people: RefCell::default(),
            chats: RefCell::default(),
            search: RefCell::default(),
            clock: RefCell::new(clock),
            turn: Cell::default(),
            send,
            close,
        });
        page.pages.add_named(&page.help(), Some("help"));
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
                page.hits.open_first();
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
                gdk::Key::Escape => (page.close)(),
                gdk::Key::Down if is_typing && !has_keys => {
                    page.hits.focus();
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
        self.open(place, people, chats);
        self.focus();
    }

    /// Opens the page for all chats, with the start of a search in the field.
    pub fn start_with(self: &Rc<Self>, filter: &str, chats: Vec<String>) {
        self.entry.set_text(filter);
        self.open(Place::default(), Vec::new(), chats);
        self.enter();
    }

    fn open(self: &Rc<Self>, place: Place, people: Vec<String>, chats: Vec<String>) {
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
                let request = self.search.borrow_mut().start(vec![query]);
                self.ask(request);
                self.wait();
            }
            Err(mistake) => {
                self.search.borrow_mut().stop();
                self.hits.clear();
                if mistake == Mistake::Empty {
                    self.pages.set_visible_child_name("help");
                } else {
                    let (title, text) = mistake.texts();
                    self.say(&title, &text, false);
                }
            }
        }
    }

    /// Shows that a search works, if it takes long. The hits of the last one stay until then.
    fn wait(self: &Rc<Self>) {
        let turn = self.turn.get();
        let weak = Rc::downgrade(self);
        glib::timeout_add_local_once(PATIENCE, move || {
            let Some(page) = weak.upgrade().filter(|page| page.turn.get() == turn) else { return };
            let search = page.search.borrow();
            if search.is_running() && search.hits.is_empty() {
                page.skeleton.show();
                page.pages.set_visible_child_name("loading");
            }
        });
    }

    /// Asks for older messages.
    pub fn go_on(&self) {
        let request = self.search.borrow_mut().go_on();
        self.ask(request);
    }

    fn ask(&self, request: Option<Request>) {
        if let Some(request) = request {
            (self.send)(request);
        }
    }

    /// Takes the answer of the background part.
    pub fn add(&self, number: u64, hits: Vec<Hit>, next: Option<i64>) {
        if !self.search.borrow_mut().add(number, hits, next) {
            return;
        }
        let request = self.search.borrow_mut().fill();
        let is_done = request.is_none();
        self.ask(request);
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

    /// Follows what changes in the found messages. A deleted one goes, also if only its text is gone.
    pub fn follow(&self, notice: &Notice) {
        let mut search = self.search.borrow_mut();
        let is_changed = match notice {
            Notice::LineRemoved { line, .. } => search.remove(*line),
            Notice::Erased { extent, .. } => search.erase(extent),
            Notice::LineChanged { line, .. } if matches!(line.kind, Kind::Deleted { .. }) => {
                line.note.is_none() && search.remove(line.id) || search.change(line)
            }
            Notice::LineChanged { line, .. } => search.change(line),
            _ => false,
        };
        drop(search);
        if is_changed {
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
        self.hits.show(&rows);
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
        let group = adw::PreferencesGroup::new();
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
}
