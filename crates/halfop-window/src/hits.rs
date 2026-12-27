//! A list of messages outside of their chats. Each row is a button that goes to its message.

use std::cell::RefCell;
use std::rc::Rc;

use adw::prelude::*;
use gettextrs::gettext;
use gtk::glib::BoxedAnyObject;
use gtk::{gdk, gio, glib, pango};
use halfop_link::{Kind, Line};

use crate::color::{self, Theme};
use crate::lists::{self, Layout, pixel};
use crate::message::{self, Deed};
use crate::model::Place;
use crate::popup::Popup;
use crate::results::{self, Entry, Row};
use crate::{person, rows, text};

pub struct Handlers {
    /// Goes to a line in its chat.
    pub open: Box<dyn Fn(Place, i64)>,
    /// Loads older messages.
    pub more: Box<dyn Fn()>,
    /// The user wants to do this with a message.
    pub act: Box<dyn Fn(Deed, Place, Line)>,
}

pub struct Hits {
    pub view: gtk::Overlay,
    list: gtk::ListView,
    store: gio::ListStore,
    /// The rows that GTK has made.
    items: Rc<RefCell<Vec<glib::WeakRef<gtk::ListItem>>>>,
    popup: Popup,
    /// The message that the menu is about.
    target: RefCell<Option<(Place, Line)>>,
    handlers: Handlers,
}

impl Hits {
    pub fn new(layout: &Layout, name: &str, handlers: Handlers) -> Rc<Self> {
        let store = gio::ListStore::new::<BoxedAnyObject>();
        let list = gtk::ListView::builder()
            .model(&gtk::NoSelection::new(Some(store.clone())))
            .single_click_activate(true)
            .css_classes(["results"])
            .build();
        list.update_property(&[gtk::accessible::Property::Label(name)]);
        let scroll = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .child(&list)
            .build();
        let view = gtk::Overlay::builder().child(&scroll).build();
        let items = Rc::default();
        list.set_factory(Some(&factory(layout, &items)));
        let popup = Popup::new(&view);
        let target = RefCell::default();
        let hits = Rc::new(Self { view, list, store, items, popup, target, handlers });
        hits.connect();
        hits.open_menus();
        hits
    }

    fn connect(self: &Rc<Self>) {
        let weak = Rc::downgrade(self);
        self.list.connect_activate(move |_, position| {
            let Some(hits) = weak.upgrade() else { return };
            let object = hits.store.item(position).and_downcast::<BoxedAnyObject>();
            let row = object.map(|object| object.borrow::<Row>().clone());
            match row {
                Some(Row::Hit(entry)) => (hits.handlers.open)(entry.place, entry.line.id),
                Some(Row::More) => (hits.handlers.more)(),
                Some(Row::Chat(_)) | None => {}
            }
        });
        // The marks and the colors in a text depend on the background.
        let weak = Rc::downgrade(self);
        color::connect_changed(move || {
            if let Some(hits) = weak.upgrade() {
                let count = hits.store.n_items();
                let all: Vec<_> = hits.store.iter::<glib::Object>().flatten().collect();
                hits.store.splice(0, count, &all);
            }
        });
    }

    pub fn show(self: &Rc<Self>, rows: &[Row]) {
        lists::replace(&self.store, rows);
        // The keyboard was here before the first message.
        if self.list.has_focus() {
            self.focus();
        }
    }

    /// The newest message, which is the first one.
    fn first(&self) -> Option<Entry> {
        let mut rows = self.store.iter::<BoxedAnyObject>().flatten();
        rows.find_map(|object| match &*object.borrow::<Row>() {
            Row::Hit(entry) => Some((**entry).clone()),
            _ => None,
        })
    }

    /// Goes to the newest message in its chat.
    pub fn open_first(&self) {
        if let Some(entry) = self.first() {
            (self.handlers.open)(entry.place, entry.line.id);
        }
    }

    /// Gives the keyboard to the list. The name of the chat above the first message can do nothing, so the message has it.
    pub fn focus(self: &Rc<Self>) {
        self.list.grab_focus();
        // A new row can have the focus only after the list has a place for it.
        if self.focused().is_none() && !self.focus_first() {
            let weak = Rc::downgrade(self);
            lists::after_layout(&self.list, move || {
                if let Some(hits) = weak.upgrade().filter(|hits| hits.list.has_focus()) {
                    hits.focus_first();
                }
            });
        }
    }

    fn focus_first(&self) -> bool {
        // GTK would move the list to the message, and hide the name above it.
        let first = self.first();
        let entries = self.entries();
        let row = entries.iter().find(|(_, entry)| Some(entry) == first.as_ref());
        row.is_some_and(|(row, _)| row.grab_focus())
    }

    pub fn clear(&self) {
        self.store.remove_all();
    }

    /// A right click, a long press and the menu key open the menu of a message.
    fn open_menus(self: &Rc<Self>) {
        let click = gtk::GestureClick::builder().button(gdk::BUTTON_SECONDARY).build();
        let weak = Rc::downgrade(self);
        click.connect_pressed(move |click, _, x, y| {
            if weak.upgrade().is_some_and(|hits| hits.open_menu_at(x, y)) {
                click.set_state(gtk::EventSequenceState::Claimed);
            }
        });
        self.view.add_controller(click);
        let press = gtk::GestureLongPress::builder().touch_only(true).build();
        let weak = Rc::downgrade(self);
        press.connect_pressed(move |press, x, y| {
            if weak.upgrade().is_some_and(|hits| hits.open_menu_at(x, y)) {
                press.set_state(gtk::EventSequenceState::Claimed);
            }
        });
        self.view.add_controller(press);
        let keys = gtk::EventControllerKey::new();
        let weak = Rc::downgrade(self);
        keys.connect_key_pressed(move |_, key, _, state| {
            let state = state & gtk::accelerator_get_default_mod_mask();
            weak.upgrade().is_some_and(|hits| hits.take_key(key, state)).into()
        });
        self.list.add_controller(keys);
        let group = gio::SimpleActionGroup::new();
        for deed in Deed::ALL {
            let action = gio::SimpleAction::new(deed.name(), None);
            let weak = Rc::downgrade(self);
            action.connect_activate(move |_, _| {
                if let Some(hits) = weak.upgrade()
                    && let Some((place, line)) = hits.target.take()
                {
                    (hits.handlers.act)(deed, place, line);
                }
            });
            group.add_action(&action);
        }
        self.view.insert_action_group("message", Some(&group));
    }

    /// The visible messages, each with its row.
    pub fn entries(&self) -> Vec<(gtk::Widget, Entry)> {
        let items = self.items.borrow();
        let items = items.iter().filter_map(glib::WeakRef::upgrade);
        let entry = |item: gtk::ListItem| {
            let row = item.child().filter(WidgetExt::is_mapped)?.parent()?;
            let object = item.item().and_downcast::<BoxedAnyObject>()?;
            match &*object.borrow::<Row>() {
                Row::Hit(entry) => Some((row, (**entry).clone())),
                _ => None,
            }
        };
        items.filter_map(entry).collect()
    }

    pub fn open_menu_at(&self, x: f64, y: f64) -> bool {
        #[expect(clippy::cast_possible_truncation, reason = "no screen is that large")]
        let point = gtk::graphene::Point::new(x as f32, y as f32);
        let is_there = |row: &gtk::Widget| {
            row.compute_bounds(&self.view).is_some_and(|bounds| bounds.contains_point(&point))
        };
        let found = self.entries().into_iter().find(|(row, _)| is_there(row));
        found.is_some_and(|(_, entry)| {
            self.open_menu(entry, &gdk::Rectangle::new(pixel(x), pixel(y), 1, 1))
        })
    }

    /// Does what a key means for the message with the focus.
    pub fn take_key(&self, key: gdk::Key, state: gdk::ModifierType) -> bool {
        let is_control = state == gdk::ModifierType::CONTROL_MASK;
        let is_shift = state == gdk::ModifierType::SHIFT_MASK;
        let act = |choose: fn(&Line) -> Option<Deed>| {
            let deed = self.focused().and_then(|(_, entry)| Some((choose(&entry.line)?, entry)));
            deed.map(|(deed, entry)| (self.handlers.act)(deed, entry.place, entry.line)).is_some()
        };
        match key {
            gdk::Key::Menu if state.is_empty() => self.open_menu_with_key(),
            gdk::Key::F10 if is_shift => self.open_menu_with_key(),
            gdk::Key::c | gdk::Key::C if is_control => {
                act(|line| message::deeds_outside(line).contains(&Deed::Copy).then_some(Deed::Copy))
            }
            gdk::Key::s | gdk::Key::S if is_control => {
                act(|line| message::deed_of_save_key(std::slice::from_ref(line)))
            }
            _ => false,
        }
    }

    fn focused(&self) -> Option<(gtk::Widget, Entry)> {
        self.entries().into_iter().find(|(row, _)| row.has_focus())
    }

    fn open_menu_with_key(&self) -> bool {
        self.focused().is_some_and(|(row, entry)| {
            let Some(bounds) = row.compute_bounds(&self.view) else { return false };
            let [x, y, width, height] = [bounds.x(), bounds.y(), bounds.width(), bounds.height()]
                .map(|value| pixel(value.into()));
            self.open_menu(entry, &gdk::Rectangle::new(x, y, width, height))
        })
    }

    fn open_menu(&self, entry: Entry, area: &gdk::Rectangle) -> bool {
        let Entry { place, line, .. } = entry;
        let deeds = message::deeds_outside(&line);
        let menu = message::menu(&deeds, &line.nick, false);
        self.target.replace(Some((place, line)));
        self.popup.open(&menu, area);
        !deeds.is_empty()
    }

    #[cfg(test)]
    pub fn open_nth(&self, place: usize) {
        let rows = self.store.iter::<BoxedAnyObject>().flatten().enumerate();
        let mut hits = rows.filter(|(_, row)| matches!(&*row.borrow::<Row>(), Row::Hit(_)));
        let position = hits.nth(place).and_then(|(row, _)| u32::try_from(row).ok()).unwrap();
        self.list.emit_by_name::<()>("activate", &[&position]);
    }
}

fn factory(
    layout: &Layout,
    items: &Rc<RefCell<Vec<glib::WeakRef<gtk::ListItem>>>>,
) -> gtk::SignalListItemFactory {
    let factory = gtk::SignalListItemFactory::new();
    let (bodies, known) = (layout.clone(), Rc::clone(items));
    factory.connect_setup(move |_, item| {
        if let Some(item) = item.downcast_ref::<gtk::ListItem>() {
            known.borrow_mut().retain(|item| item.upgrade().is_some());
            known.borrow_mut().push(item.downgrade());
            item.set_child(Some(&empty_row(&bodies)));
        }
    });
    let layout = layout.clone();
    factory.connect_bind(move |_, item| {
        let Some(item) = item.downcast_ref::<gtk::ListItem>() else { return };
        let object = item.item().and_downcast::<BoxedAnyObject>();
        let (Some(object), Some(row)) = (object, item.child()) else { return };
        let spoken = bind(&row, &object.borrow::<Row>(), &layout);
        let is_chat = matches!(&*object.borrow::<Row>(), Row::Chat(_));
        item.set_activatable(!is_chat);
        item.set_focusable(!is_chat);
        item.set_accessible_label(&spoken);
    });
    factory
}

/// The parts of a row, from top to bottom.
struct Parts {
    /// One text over the whole width.
    title: gtk::Label,
    /// The message above the found one, the found one, and the message below it.
    lines: [LineParts; 3],
    note: LineParts,
}

struct LineParts {
    line: gtk::Widget,
    time: gtk::Label,
    body: gtk::Box,
    nick: gtk::Label,
    content: gtk::Label,
}

impl LineParts {
    fn of(line: gtk::Widget) -> Option<Self> {
        let time = line.first_child().and_downcast::<gtk::Label>()?;
        let body = line.last_child().and_downcast::<gtk::Box>()?;
        let nick = body.first_child().and_downcast::<gtk::Label>()?;
        let content = body.last_child()?;
        // A note has an icon beside its text.
        let content =
            content.clone().downcast().ok().or_else(|| content.last_child().and_downcast())?;
        Some(Self { line, time, body, nick, content })
    }
}

impl Parts {
    fn of(row: &gtk::Widget) -> Option<Self> {
        let mut parts = std::iter::successors(row.first_child(), WidgetExt::next_sibling);
        let title = parts.next().and_downcast::<gtk::Label>()?;
        let mut line = || LineParts::of(parts.next()?);
        Some(Self { title, lines: [line()?, line()?, line()?], note: line()? })
    }
}

/// A row for any value.
fn empty_row(layout: &Layout) -> gtk::Box {
    let row = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(2).build();
    let title = gtk::Label::builder().xalign(0.0).ellipsize(pango::EllipsizeMode::End).build();
    lists::explain_cut(&title);
    row.append(&title);
    for _ in 0..3 {
        row.append(&empty_line(layout, &text_label()));
    }
    let note = gtk::Box::builder().spacing(6).build();
    let icon = gtk::Image::builder()
        .icon_name("user-bookmarks-symbolic")
        .valign(gtk::Align::Start)
        .css_classes(["quiet"])
        .build();
    note.append(&icon);
    note.append(&text_label());
    row.append(&empty_line(layout, &note));
    row
}

fn text_label() -> gtk::Label {
    gtk::Label::builder()
        .css_classes(["content"])
        .xalign(0.0)
        .yalign(0.0)
        .hexpand(true)
        .wrap(true)
        .wrap_mode(pango::WrapMode::WordChar)
        .build()
}

fn empty_line(layout: &Layout, content: &impl IsA<gtk::Widget>) -> gtk::Box {
    let label = |class: &str| {
        let label = gtk::Label::builder().css_classes([class]).xalign(0.0).yalign(0.0);
        label.valign(gtk::Align::BaselineFill).build()
    };
    let nick = label("nick");
    nick.set_ellipsize(pango::EllipsizeMode::End);
    nick.set_max_width_chars(1);
    lists::explain_cut(&nick);
    content.set_valign(gtk::Align::BaselineFill);
    let body = gtk::Box::builder().hexpand(true).valign(gtk::Align::BaselineFill).build();
    body.append(&nick);
    body.append(content);
    layout.add(&body);
    let line = gtk::Box::builder().spacing(12).build();
    line.append(&label("date"));
    line.append(&body);
    line
}

/// Fills a row, and returns what a screen reader says.
fn bind(row: &gtk::Widget, value: &Row, layout: &Layout) -> String {
    let Some(Parts { title, lines, note }) = Parts::of(row) else { return String::new() };
    let entry = match value {
        Row::Hit(entry) => Some(entry),
        _ => None,
    };
    title.set_visible(entry.is_none());
    row.set_tooltip_text(entry.map(|entry| entry.exact_time.as_str()));
    let messages = entry.map_or([None; 3], |entry| {
        [entry.before.as_ref(), Some(&entry.line), entry.after.as_ref()]
    });
    let is_old = entry.is_some_and(|entry| entry.is_old);
    for (parts, message) in lines.iter().zip(messages) {
        parts.line.set_visible(message.is_some());
        if let Some(message) = message {
            let is_hit = entry.is_some_and(|entry| entry.line.id == message.id);
            fill_line(parts, message, is_old || !is_hit);
        }
        layout.arrange(&parts.body);
    }
    let own = entry.and_then(|entry| entry.line.note.as_deref()).filter(|note| !note.is_empty());
    note.line.set_visible(own.is_some());
    note.content.set_text(own.unwrap_or_default());
    layout.arrange(&note.body);
    match value {
        Row::Chat(place) => {
            row.set_css_classes(&["found-in"]);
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
            let text = gettext("Show Older Messages");
            title.set_text(&text);
            text
        }
        Row::Hit(entry) => {
            row.set_css_classes(&["hit"]);
            let [_, hit, _] = &lines;
            hit.time.set_text(&entry.time);
            hit.time.set_css_classes(&["date", "quiet"]);
            hit.content.set_attributes(Some(&mark(&hit.content.text(), &entry.marks)));
            note.content.set_attributes(Some(&mark(&note.content.text(), &entry.marks)));
            let spoken =
                format!("{} {}, {}", entry.line.nick, hit.content.text(), entry.exact_time);
            match own {
                // Translators: A screen reader says this before the note that the user wrote for a message.
                Some(own) => format!("{spoken}, {} {own}", gettext("Note:")),
                None => spoken,
            }
        }
    }
}

fn fill_line(parts: &LineParts, message: &Line, is_quiet: bool) {
    let LineParts { nick, content, .. } = parts;
    // A line without a text of its own says what happened, with the nick in it.
    let is_text = !matches!(message.kind, Kind::Deleted { .. } | Kind::File);
    nick.set_text(if is_text { &message.nick } else { "" });
    let color = person::style(&message.nick, message.is_own);
    nick.set_css_classes(&["nick", if is_quiet { "quiet" } else { &color }]);
    content.set_css_classes(if is_quiet || !is_text {
        &["content", "quiet"]
    } else {
        &["content"]
    });
    // A click goes to the message, so the links in it are only text here.
    let markup = text::plain_markup(&rows::text_of(message), Theme::current());
    content.set_markup(&match message.kind {
        Kind::Action => format!("<i>{markup}</i>"),
        _ => markup,
    });
    content.set_attributes(None);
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
