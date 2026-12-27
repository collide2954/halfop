//! The list above the message field that completes the word at the cursor.
//!
//! The field keeps the keyboard, so the user can always go on with the message.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use adw::prelude::*;
use gettextrs::gettext;
use gtk::accessible::Property;
use gtk::gdk;

use crate::announce::announce;
use crate::completion::{self, Choice, Reach, Word};
use crate::lists;

/// The space between the list and the field.
const SPACE: i32 = 6;
/// The distance from the edge of the list to its text, so that a name stands above the typed word.
const EDGE: i32 = 18;
/// The height at which a longer list scrolls. Half a row says that more follow.
const HEIGHT: i32 = 266;

type Source = Box<dyn Fn(&Word, Reach) -> Vec<Choice>>;

pub struct Suggestions {
    view: gtk::TextView,
    popover: gtk::Popover,
    scroll: gtk::ScrolledWindow,
    list: gtk::ListBox,
    /// The rows with the word that they complete.
    shown: RefCell<Option<(Word, Reach, Vec<Choice>)>>,
    /// The start of the word for which the user closed the list.
    refused: Cell<Option<usize>>,
    /// The program changes the text, and not the user.
    is_quiet: Cell<bool>,
    /// Finds the rows for a word.
    source: RefCell<Option<Source>>,
}

impl Suggestions {
    /// The list stands above `area`, which is the field around the text.
    pub fn new(view: &gtk::TextView, area: &gtk::Box) -> Rc<Self> {
        let list = gtk::ListBox::builder()
            .selection_mode(gtk::SelectionMode::Browse)
            .can_focus(false)
            .css_classes(["suggestions"])
            .build();
        list.update_property(&[Property::Label(&gettext("Suggestions"))]);
        let scroll = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .propagate_natural_width(true)
            .propagate_natural_height(true)
            .max_content_height(HEIGHT)
            .child(&list)
            .build();
        let popover = gtk::Popover::builder()
            .autohide(false)
            .can_focus(false)
            .has_arrow(false)
            .position(gtk::PositionType::Top)
            .halign(gtk::Align::Start)
            .css_classes(["menu"])
            .child(&scroll)
            .build();
        popover.set_parent(area);
        let menu = popover.clone();
        area.connect_destroy(move |_| menu.unparent());
        let suggestions = Rc::new(Self {
            view: view.clone(),
            popover,
            scroll,
            list,
            shown: RefCell::default(),
            refused: Cell::default(),
            is_quiet: Cell::default(),
            source: RefCell::default(),
        });
        suggestions.connect();
        suggestions
    }

    pub fn set_source(&self, source: impl Fn(&Word, Reach) -> Vec<Choice> + 'static) {
        self.source.replace(Some(Box::new(source)));
    }

    fn connect(self: &Rc<Self>) {
        let weak = Rc::downgrade(self);
        self.view.buffer().connect_changed(move |_| {
            if let Some(suggestions) = weak.upgrade() {
                suggestions.typed();
            }
        });
        // A click or a key can move the cursor to another word.
        let weak = Rc::downgrade(self);
        self.view.buffer().connect_cursor_position_notify(move |_| {
            if let Some(suggestions) = weak.upgrade()
                && suggestions.is_open()
                && suggestions.word() != suggestions.shown_word()
            {
                suggestions.close();
            }
        });
        let focus = gtk::EventControllerFocus::new();
        let weak = Rc::downgrade(self);
        focus.connect_leave(move |_| {
            if let Some(suggestions) = weak.upgrade() {
                suggestions.close();
            }
        });
        self.view.add_controller(focus);
        let weak = Rc::downgrade(self);
        self.list.connect_row_activated(move |list, row| {
            list.select_row(Some(row));
            if let Some(suggestions) = weak.upgrade() {
                suggestions.take();
            }
        });
    }

    pub fn is_open(&self) -> bool {
        self.shown.borrow().is_some()
    }

    /// Whether the text changes without the user.
    pub fn is_quiet(&self) -> bool {
        self.is_quiet.get()
    }

    /// Runs a change of the text that does not come from the user, so it opens no list.
    pub fn without(&self, change: impl FnOnce()) {
        self.is_quiet.set(true);
        change();
        self.is_quiet.set(false);
        self.refused.take();
        self.close();
    }

    /// Whether the list has a use for a key now, before the field gets it.
    pub fn wants(&self, key: gdk::Key, state: gdk::ModifierType) -> bool {
        let modifiers = gdk::ModifierType::SHIFT_MASK
            | gdk::ModifierType::CONTROL_MASK
            | gdk::ModifierType::ALT_MASK
            | gdk::ModifierType::SUPER_MASK;
        let is_tab = matches!(key, gdk::Key::Tab | gdk::Key::KP_Tab);
        let is_ours = is_tab && self.word().is_some()
            || self.is_open()
                && matches!(
                    key,
                    gdk::Key::Down
                        | gdk::Key::KP_Down
                        | gdk::Key::Up
                        | gdk::Key::KP_Up
                        | gdk::Key::Escape
                );
        is_ours && !state.intersects(modifiers)
    }

    /// Handles a key that the list wants.
    pub fn press(&self, key: gdk::Key) {
        match key {
            gdk::Key::Down | gdk::Key::KP_Down => self.step(1),
            gdk::Key::Up | gdk::Key::KP_Up => self.step(-1),
            gdk::Key::Escape => {
                self.refused.set(self.shown_word().map(|word| word.start));
                self.close();
            }
            _ => self.press_tab(),
        }
    }

    /// Takes the marked row, or opens the list. A single row needs no list.
    fn press_tab(&self) {
        if self.is_open() {
            self.take();
            return;
        }
        let Some(word) = self.word() else { return };
        let choices = self.find(&word, Reach::Everything);
        match choices.len() {
            0 => self.view.error_bell(),
            1 => self.complete(&word, &choices[0]),
            _ => self.show(word, Reach::Everything, choices),
        }
    }

    /// Follows the text while the user types.
    fn typed(&self) {
        let word = self.word().filter(|_| !self.is_quiet.get());
        let start = word.as_ref().map(|word| word.start);
        if self.refused.get() != start {
            self.refused.take();
        }
        let Some(word) = word.filter(|_| self.refused.get().is_none()) else {
            self.close();
            return;
        };
        // A list that the user opened keeps everyone until the word ends.
        let reach = match &*self.shown.borrow() {
            Some((shown, reach, _)) if shown.start == word.start => *reach,
            _ => Reach::Likely,
        };
        let choices = self.find(&word, reach);
        if choices.is_empty() || !self.view.has_focus() {
            self.close();
        } else {
            self.show(word, reach, choices);
        }
    }

    fn find(&self, word: &Word, reach: Reach) -> Vec<Choice> {
        self.source.borrow().as_ref().map_or_else(Vec::new, |find| find(word, reach))
    }

    /// The word that ends at the cursor. A selection is no word, because the next letter replaces it.
    fn word(&self) -> Option<Word> {
        let buffer = self.view.buffer();
        if buffer.has_selection() {
            return None;
        }
        let cursor = buffer.iter_at_mark(&buffer.get_insert());
        let before = buffer.text(&buffer.start_iter(), &cursor, true);
        completion::word_at(&before, &buffer.text(&cursor, &buffer.end_iter(), true))
    }

    fn shown_word(&self) -> Option<Word> {
        self.shown.borrow().as_ref().map(|(word, ..)| word.clone())
    }

    fn show(&self, word: Word, reach: Reach, choices: Vec<Choice>) {
        self.list.remove_all();
        let names = gtk::SizeGroup::new(gtk::SizeGroupMode::Horizontal);
        for choice in &choices {
            self.list.append(&row(choice, &names));
        }
        let is_new = !self.is_open();
        self.point_to(&word);
        self.shown.replace(Some((word, reach, choices)));
        self.select(0);
        if is_new {
            self.popover.popup();
            self.announce(gtk::AccessibleAnnouncementPriority::Low);
        }
    }

    pub fn close(&self) {
        if self.shown.take().is_some() {
            self.popover.popdown();
        }
    }

    /// Puts the list above the field, with its names above the word. It never reaches over the ends of the field.
    fn point_to(&self, word: &Word) {
        let Some(area) = self.popover.parent() else { return };
        // The bounds include the edge around the text of the field.
        let Some(bounds) = area.compute_bounds(&area) else { return };
        let [left, top, width, height] = [bounds.x(), bounds.y(), bounds.width(), bounds.height()]
            .map(|value| lists::pixel(value.into()));
        self.scroll.set_max_content_width(width);
        let start = self.view.iter_location(&self.place(word.start));
        let (x, _) =
            self.view.buffer_to_window_coords(gtk::TextWindowType::Widget, start.x(), start.y());
        let point = gtk::graphene::Point::new(0.0, 0.0);
        let text = self.view.compute_point(&area, &point).map_or(0.0, |point| point.x());
        let word = x + lists::pixel(text.into());
        let (_, list, ..) = self.scroll.measure(gtk::Orientation::Horizontal, -1);
        let x = if area.direction() == gtk::TextDirection::Rtl {
            (word + EDGE).min(left + width).max(left + list) - 1
        } else {
            (word - EDGE).min(left + width - list).max(left)
        };
        self.popover.set_pointing_to(Some(&gdk::Rectangle::new(x, top, 1, height)));
        self.popover.set_offset(0, -SPACE);
    }

    fn place(&self, letters: usize) -> gtk::TextIter {
        let buffer = self.view.buffer();
        i32::try_from(letters)
            .map_or_else(|_| buffer.end_iter(), |letters| buffer.iter_at_offset(letters))
    }

    fn select(&self, index: i32) {
        if let Some(row) = self.list.row_at_index(index) {
            self.list.select_row(Some(&row));
            reveal(&self.list, &row);
        }
    }

    /// Marks another row. At both ends, the mark stays.
    fn step(&self, by: i32) {
        let index = self.list.selected_row().map_or(0, |row| row.index() + by);
        self.select(index);
        self.announce(gtk::AccessibleAnnouncementPriority::Medium);
    }

    /// Says to a screen reader which row is marked, because the focus stays in the text.
    fn announce(&self, priority: gtk::AccessibleAnnouncementPriority) {
        let index = self.list.selected_row().and_then(|row| usize::try_from(row.index()).ok());
        let shown = self.shown.borrow();
        let (Some(index), Some((_, _, choices))) = (index, &*shown) else { return };
        let Some(choice) = choices.get(index) else { return };
        // Translators: The marked row of a list, such as "adam, 1 of 3".
        let text = gettext("{name}, {number} of {count}")
            .replace("{number}", &(index + 1).to_string())
            .replace("{count}", &choices.len().to_string())
            .replace("{name}", &spoken(choice));
        announce(&self.view, &text, priority);
    }

    /// Completes the word with the marked row.
    fn take(&self) {
        let index = self.list.selected_row().and_then(|row| usize::try_from(row.index()).ok());
        let taken = {
            let shown = self.shown.borrow();
            let Some((word, _, choices)) = &*shown else { return };
            index.and_then(|index| choices.get(index)).map(|choice| (word.clone(), choice.clone()))
        };
        if let Some((word, choice)) = taken {
            self.complete(&word, &choice);
        }
    }

    fn complete(&self, word: &Word, choice: &Choice) {
        self.without(|| {
            let buffer = self.view.buffer();
            let mut start = self.place(word.start);
            let mut end = self.place(word.start + word.text.chars().count());
            buffer.begin_user_action();
            // The space after the name can be there already.
            let text = if end.char() == ' ' { choice.text.trim_end() } else { &choice.text };
            let has_space = text.len() < choice.text.len();
            buffer.delete(&mut start, &mut end);
            buffer.insert(&mut start, text);
            if has_space {
                start.forward_char();
            }
            buffer.place_cursor(&start);
            buffer.end_user_action();
        });
        self.view.scroll_mark_onscreen(&self.view.buffer().get_insert());
    }
}

/// A row with the name, and with its note in a column of its own.
fn row(choice: &Choice, names: &gtk::SizeGroup) -> gtk::ListBoxRow {
    let label = |text: &str| {
        let label = gtk::Label::builder()
            .label(text)
            .xalign(0.0)
            .ellipsize(gtk::pango::EllipsizeMode::End)
            .build();
        lists::explain_cut(&label);
        label
    };
    let name = label(&choice.name);
    if choice.is_away {
        name.add_css_class("quiet");
    }
    names.add_widget(&name);
    let content = gtk::Box::builder().spacing(6).build();
    content.append(&name);
    if let Some(note) = &choice.note {
        let note = label(note);
        note.add_css_class("quiet");
        content.append(&note);
    }
    let row = gtk::ListBoxRow::builder().child(&content).build();
    row.update_property(&[Property::Label(&spoken(choice))]);
    row
}

/// What a screen reader says about a row.
fn spoken(choice: &Choice) -> String {
    if choice.is_away {
        // Translators: A person in the list of members who is away.
        return gettext("{nick}, away").replace("{nick}", &choice.name);
    }
    let parts = [Some(choice.name.as_str()), choice.note.as_deref()];
    parts.into_iter().flatten().collect::<Vec<_>>().join(", ")
}

/// Scrolls a list to a row that has no focus.
pub fn reveal(list: &gtk::ListBox, row: &gtk::ListBoxRow) {
    let Some(adjustment) = list.adjustment() else { return };
    if let Some(area) = row.compute_bounds(list) {
        let (top, height) = (f64::from(area.y()), f64::from(area.height()));
        adjustment.clamp_page(top, top + height);
    }
}

#[cfg(test)]
impl Suggestions {
    /// The visible rows, the marked one with a star.
    pub fn rows(&self) -> Vec<String> {
        assert_eq!(self.is_open(), self.popover.is_visible());
        let texts = |row: gtk::ListBoxRow| {
            let name = row.child().unwrap().first_child().and_downcast::<gtk::Label>();
            let name = name.unwrap().text();
            format!("{}{name}", if row.is_selected() { "*" } else { "" })
        };
        let rows = (0..).map_while(|index| self.list.row_at_index(index)).map(texts);
        rows.filter(|_| self.is_open()).collect()
    }
}
