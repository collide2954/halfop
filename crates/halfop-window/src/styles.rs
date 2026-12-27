//! Bold, italic and monospace letters in the message field.
//!
//! The field shows them with tags. Outside of it, a text has the codes of IRC, so drafts and messages keep the styles.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use adw::prelude::*;
use gettextrs::gettext;
use gtk::{AccessibleAnnouncementPriority as Priority, glib, pango};

use crate::announce::announce;

/// The styles with their codes. Each code turns its style on or off.
const CODES: [char; 3] = ['\u{2}', '\u{1d}', '\u{11}'];
/// The number of changes that the user can take back.
const MOST: usize = 200;

/// A style in the order of the codes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Style {
    Bold,
    Italic,
    Monospace,
}

/// Which of the styles a letter has.
type Look = [bool; CODES.len()];

const PLAIN: Look = [false; CODES.len()];

/// A text of the field and the style of each letter.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Content {
    text: String,
    styles: Vec<Look>,
}

impl Content {
    /// Reads the codes in a text. Each line starts without a style, as each message does.
    fn read(text: &str) -> Self {
        let mut content = Self::default();
        let mut style = PLAIN;
        for letter in text.chars() {
            if let Some(code) = CODES.iter().position(|code| *code == letter) {
                style[code] = !style[code];
                continue;
            }
            if letter == '\n' {
                style = PLAIN;
            }
            content.text.push(letter);
            content.styles.push(style);
        }
        content
    }

    fn is_plain(&self) -> bool {
        self.styles.iter().all(|style| *style == PLAIN)
    }

    /// The text with codes. The name of a command and blanks have none, because nobody would see a style there.
    fn write(&self) -> String {
        let is_command = self.text.starts_with('/');
        let name = if is_command { self.text.find(char::is_whitespace) } else { Some(0) };
        let name = name.unwrap_or(self.text.len());
        let mut result = String::with_capacity(self.text.len());
        let mut current = PLAIN;
        for ((place, letter), wanted) in self.text.char_indices().zip(&self.styles) {
            // A code of another program would turn a style on or off for everything after it.
            if CODES.contains(&letter) {
                continue;
            }
            let mut next = *wanted;
            if place < name || letter == '\n' {
                next = PLAIN;
            } else if letter.is_whitespace() {
                for (next, current) in next.iter_mut().zip(current) {
                    *next &= current;
                }
            }
            add_codes(&mut result, current, next);
            current = next;
            result.push(letter);
        }
        add_codes(&mut result, current, PLAIN);
        result
    }
}

/// The contents that the field had. The history of GTK has only the text, so it cannot bring a style back.
#[derive(Debug, Default)]
struct History {
    /// They are never empty after the first change.
    contents: Vec<Content>,
    /// The content that the field has now.
    place: usize,
}

impl History {
    fn reset(&mut self, content: Content) {
        *self = Self { contents: vec![content], place: 0 };
    }

    /// Adds what the field has after a change by the user.
    fn add(&mut self, content: Content) {
        if self.contents.get(self.place) == Some(&content) {
            return;
        }
        // Without a style there is nothing to remember.
        if self.contents.iter().chain([&content]).all(Content::is_plain) {
            return self.reset(content);
        }
        self.contents.truncate(self.place + 1);
        self.contents.push(content);
        if self.contents.len() > MOST {
            self.contents.remove(0);
        }
        self.place = self.contents.len() - 1;
    }

    /// Takes other styles for the content that the field has now, and says whether there were any.
    fn correct(&mut self, content: Content) -> bool {
        let current = self.contents.get_mut(self.place);
        let Some(current) = current.filter(|current| current.text == content.text) else {
            return false;
        };
        let is_new = *current != content;
        *current = content;
        is_new
    }

    /// Goes one step if it changes only the styles, and returns the content after it.
    fn step(&mut self, way: Way) -> Option<&Content> {
        let next = match way {
            Way::Back => self.place.checked_sub(1)?,
            Way::Forward => self.place + 1,
        };
        let content = self.contents.get(next)?;
        if content.text != self.contents[self.place].text {
            return None;
        }
        self.place = next;
        Some(content)
    }

    /// Finds the styles of a text that GTK brought back.
    fn find(&mut self, text: &str, way: Way) -> Content {
        let is_same = |place: &usize| self.contents[*place].text == text;
        let found = match way {
            Way::Back => (0..self.place).rev().find(is_same),
            Way::Forward => (self.place + 1..self.contents.len()).find(is_same),
        };
        if let Some(place) = found {
            self.place = place;
            return self.contents[place].clone();
        }
        let plain = Content { text: text.to_owned(), styles: vec![PLAIN; text.chars().count()] };
        // The contents on the other side are still right for the way back.
        let place = if way == Way::Back { 0 } else { self.contents.len() };
        self.contents.insert(place, plain.clone());
        self.place = place;
        plain
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Way {
    Back,
    Forward,
}

impl Way {
    const fn signal(self) -> &'static str {
        match self {
            Self::Back => "undo",
            Self::Forward => "redo",
        }
    }
}

fn add_codes(text: &mut String, before: Look, after: Look) {
    let changed = (0..CODES.len()).filter(|&code| before[code] != after[code]);
    text.extend(changed.map(|code| CODES[code]));
}

/// The styles of the letters in one field.
pub struct Styles {
    view: gtk::TextView,
    buffer: gtk::TextBuffer,
    tags: [gtk::TextTag; CODES.len()],
    history: RefCell<History>,
    /// The style of the next letter that the user writes.
    next: Cell<Look>,
    /// The place of a text that the user deletes now, and its style for the text that takes this place.
    left: Cell<Option<(i32, Look)>>,
    /// Whether the user has just deleted the whole text.
    is_emptied: Cell<bool>,
    /// The place and the number of the letters that arrive now, and their styles if they are not new.
    arriving: Cell<Option<(i32, i32)>>,
    given: RefCell<Option<Vec<Look>>>,
    /// The start and the end of the letters that arrived with the current action of the user, and whether they have
    /// styles of their own.
    arrived: Cell<Option<(i32, i32)>>,
    is_copy: Cell<bool>,
    /// Whether this changes a tag, and not GTK.
    is_marking: Cell<bool>,
    /// Whether GTK changes the text to an earlier or a later one.
    is_stepping: Cell<bool>,
    /// Tells the others of a change that is not in the letters.
    tell: Box<dyn Fn()>,
}

impl Styles {
    /// This comes before the other handlers for a change of the text, so they see the styles of new letters.
    pub fn new(view: &gtk::TextView, tell: impl Fn() + 'static) -> Rc<Self> {
        let buffer = view.buffer();
        let tags = [
            gtk::TextTag::builder().weight(700).build(),
            gtk::TextTag::builder().style(pango::Style::Italic).build(),
            gtk::TextTag::builder().family("monospace").build(),
        ];
        for tag in &tags {
            buffer.tag_table().add(tag);
        }
        let styles = Rc::new(Self {
            view: view.clone(),
            buffer,
            tags,
            history: RefCell::default(),
            next: Cell::new(PLAIN),
            left: Cell::default(),
            is_emptied: Cell::default(),
            arriving: Cell::default(),
            given: RefCell::default(),
            arrived: Cell::default(),
            is_copy: Cell::default(),
            is_marking: Cell::default(),
            is_stepping: Cell::default(),
            tell: Box::new(tell),
        });
        styles.connect();
        styles.connect_history();
        styles.connect_keys();
        styles
    }

    fn connect(self: &Rc<Self>) {
        let weak = Rc::downgrade(self);
        self.buffer.connect_insert_text(move |_, place, text| {
            if let Some(styles) = weak.upgrade() {
                let letters = i32::try_from(text.chars().count()).unwrap_or(i32::MAX);
                styles.arriving.set(Some((place.offset(), letters)));
            }
        });
        let weak = Rc::downgrade(self);
        self.buffer.connect_delete_range(move |_, start, end| {
            let Some(styles) = weak.upgrade().filter(|_| start != end) else { return };
            // GTK deletes a selection in parts, and the first letter of all is the one that matters.
            if styles.left.get().is_none_or(|(place, _)| start.offset() < place) {
                styles.left.set(Some((start.offset(), styles.at(start))));
            }
        });
        let weak = Rc::downgrade(self);
        self.buffer.connect_changed(move |_| {
            if let Some(styles) = weak.upgrade() {
                styles.follow();
            }
        });
        // A copy arrives in parts, each with its tags after its letters. It keeps its styles instead of those of the place.
        let weak = Rc::downgrade(self);
        self.buffer.connect_apply_tag(move |buffer, tag, _, _| {
            let Some(styles) = weak.upgrade() else { return };
            if styles.is_marking.get() || !styles.tags.contains(tag) || styles.is_copy.replace(true)
            {
                return;
            }
            if let Some(range) = styles.arrived.get() {
                let [start, end] =
                    <[i32; 2]>::from(range).map(|place| buffer.iter_at_offset(place));
                (0..CODES.len()).for_each(|code| styles.mark(code, false, &start, &end));
            }
        });
        let weak = Rc::downgrade(self);
        self.buffer.connect_cursor_position_notify(move |_| {
            if let Some(styles) = weak.upgrade() {
                let style = styles.left.get().map(|(_, style)| style);
                styles.next.set(style.unwrap_or_else(|| styles.before_cursor()));
            }
        });
        let weak = Rc::downgrade(self);
        self.buffer.connect_end_user_action(move |buffer| {
            let Some(styles) = weak.upgrade() else { return };
            styles.finish_action();
            // An empty field shows no style, so a new text starts without one. But a letter in the place of the whole text
            // comes directly after this, and looks like that text.
            if buffer.char_count() == 0 {
                styles.is_emptied.set(true);
                let weak = Rc::downgrade(&styles);
                // This runs before the next key.
                glib::idle_add_local_full(glib::Priority::HIGH, move || {
                    if let Some(styles) = weak.upgrade() {
                        styles.start_again();
                    }
                    glib::ControlFlow::Break
                });
            }
            // A text from the same field keeps its styles, and gets them after it arrived.
            let content = styles.content();
            if !styles.is_stepping.get() && styles.history.borrow_mut().correct(content) {
                (styles.tell)();
            }
        });
    }

    /// GTK takes back and repeats what happened to the letters, and this does it for their styles.
    fn connect_history(self: &Rc<Self>) {
        for way in [Way::Back, Way::Forward] {
            let weak = Rc::downgrade(self);
            let start = move |buffer: &gtk::TextBuffer| {
                let Some(styles) = weak.upgrade() else { return };
                if styles.step(way) {
                    buffer.stop_signal_emission_by_name(way.signal());
                } else {
                    styles.is_stepping.set(true);
                }
            };
            match way {
                Way::Back => self.buffer.connect_undo(start),
                Way::Forward => self.buffer.connect_redo(start),
            };
            let weak = Rc::downgrade(self);
            let finish = glib::closure_local!(move |_: gtk::TextBuffer| {
                if let Some(styles) = weak.upgrade() {
                    styles.finish_step(way);
                }
            });
            self.buffer.connect_closure(way.signal(), true, finish);
        }
    }

    fn connect_keys(self: &Rc<Self>) {
        let shortcuts = gtk::ShortcutController::new();
        // The view has its own keys for the history.
        shortcuts.set_propagation_phase(gtk::PropagationPhase::Capture);
        let add = |keys: &str, run: Box<dyn Fn(&Self) -> bool>| {
            let weak = Rc::downgrade(self);
            let action = gtk::CallbackAction::new(move |_, _| {
                weak.upgrade().is_some_and(|styles| run(&styles)).into()
            });
            let trigger = gtk::ShortcutTrigger::parse_string(keys);
            shortcuts.add_shortcut(gtk::Shortcut::new(trigger, Some(action)));
        };
        // A new style is no change for GTK, so it would not ask for a step.
        add("<Control>z", Box::new(|styles| styles.step(Way::Back)));
        add("<Control><Shift>z|<Control>y", Box::new(|styles| styles.step(Way::Forward)));
        self.view.add_controller(shortcuts);
    }

    /// The text with the codes of IRC.
    pub fn text(&self) -> String {
        self.content().write()
    }

    /// Shows a text with its codes as styles. The user cannot go back to the text before it.
    pub fn set_text(&self, text: &str) {
        let content = Content::read(text);
        self.given.replace(Some(content.styles.clone()));
        self.buffer.begin_irreversible_action();
        self.buffer.set_text(&content.text);
        self.buffer.end_irreversible_action();
        self.given.take();
        self.finish_action();
        self.next.set(self.before_cursor());
        self.history.borrow_mut().reset(content);
    }

    /// Removes the text, and the next one starts without a style.
    pub fn clear(&self) {
        self.buffer.set_text("");
        self.finish_action();
        self.next.set(PLAIN);
    }

    /// Gives the selected text a style, or takes it away if all of the text has it. Without a selection, this is for the
    /// next letters.
    pub fn toggle(&self, style: Style) {
        let code = style as usize;
        let is_on = if let Some((start, end)) = self.buffer.selection_bounds() {
            let content = self.content();
            let [first, last] =
                [&start, &end].map(|place| usize::try_from(place.offset()).unwrap_or_default());
            let mut letters = content.text.chars().zip(&content.styles).take(last).skip(first);
            let is_on = letters.any(|(letter, style)| !letter.is_whitespace() && !style[code]);
            self.mark(code, is_on, &start, &end);
            self.next.set(self.before_cursor());
            self.history.borrow_mut().add(self.content());
            (self.tell)();
            is_on
        } else {
            self.start_again();
            let mut next = self.next.get();
            next[code] = !next[code];
            self.next.set(next);
            next[code]
        };
        announce(&self.view, &name(style, is_on), Priority::Medium);
    }

    /// Forgets what matters only within one change of the text.
    fn finish_action(&self) {
        self.left.take();
        self.arrived.take();
        self.is_copy.take();
    }

    /// The next letter has no style if the user has just deleted the whole text.
    fn start_again(&self) {
        if self.is_emptied.take() {
            self.next.set(PLAIN);
        }
    }

    /// Gives new letters their styles, and remembers the content.
    fn follow(&self) {
        if let Some((start, letters)) = self.arriving.take() {
            self.left.take();
            self.is_emptied.take();
            let first = self.arrived.get().filter(|(_, end)| *end == start).map(|(first, _)| first);
            self.arrived.set(Some((first.unwrap_or(start), start + letters)));
            if let Some(styles) = self.given.take() {
                self.put(&styles);
            } else {
                let [start, end] =
                    [start, start + letters].map(|place| self.buffer.iter_at_offset(place));
                let next = if self.is_copy.get() { PLAIN } else { self.next.get() };
                for (code, is_on) in next.into_iter().enumerate() {
                    self.mark(code, is_on, &start, &end);
                }
            }
        }
        if !self.is_stepping.get() {
            self.history.borrow_mut().add(self.content());
        }
    }

    /// Takes back or repeats a change of the styles, if that is what comes next.
    fn step(&self, way: Way) -> bool {
        let Some(content) = self.history.borrow_mut().step(way).cloned() else { return false };
        self.put(&content.styles);
        self.next.set(self.before_cursor());
        (self.tell)();
        true
    }

    /// Gives a text its styles back after GTK brought its letters back.
    fn finish_step(&self, way: Way) {
        self.is_stepping.set(false);
        self.finish_action();
        let content = self.content();
        let found = self.history.borrow_mut().find(&content.text, way);
        if found != content {
            self.put(&found.styles);
            (self.tell)();
        }
        self.next.set(self.before_cursor());
    }

    fn content(&self) -> Content {
        let (start, end) = self.buffer.bounds();
        let text: String = self.buffer.text(&start, &end, true).into();
        let mut styles = vec![PLAIN; text.chars().count()];
        for (code, tag) in self.tags.iter().enumerate() {
            let mut place = start;
            let mut is_on = place.has_tag(tag);
            while place < end {
                let first = place.offset();
                if !place.forward_to_tag_toggle(Some(tag)) {
                    place = end;
                }
                let range = [first, place.offset()].map(|end| usize::try_from(end).unwrap_or(0));
                if is_on && let Some(letters) = styles.get_mut(range[0]..range[1]) {
                    for style in letters {
                        style[code] = true;
                    }
                }
                is_on = !is_on;
            }
        }
        Content { text, styles }
    }

    /// Replaces the styles of the whole text.
    fn put(&self, styles: &[Look]) {
        let (start, end) = self.buffer.bounds();
        for code in 0..CODES.len() {
            self.mark(code, false, &start, &end);
            let mut place = 0;
            for run in styles.chunk_by(|one, other| one[code] == other[code]) {
                let next = place + i32::try_from(run.len()).unwrap_or(i32::MAX - place);
                if run[0][code] {
                    let [start, end] = [place, next].map(|place| self.buffer.iter_at_offset(place));
                    self.mark(code, true, &start, &end);
                }
                place = next;
            }
        }
    }

    fn mark(&self, code: usize, is_on: bool, start: &gtk::TextIter, end: &gtk::TextIter) {
        self.is_marking.set(true);
        if is_on {
            self.buffer.apply_tag(&self.tags[code], start, end);
        } else {
            self.buffer.remove_tag(&self.tags[code], start, end);
        }
        self.is_marking.set(false);
    }

    fn at(&self, place: &gtk::TextIter) -> Look {
        self.tags.each_ref().map(|tag| place.has_tag(tag))
    }

    fn before_cursor(&self) -> Look {
        let mut place = self.buffer.iter_at_offset(self.buffer.cursor_position());
        if place.backward_char() { self.at(&place) } else { PLAIN }
    }
}

/// What a screen reader says after the keys of a style.
fn name(style: Style, is_on: bool) -> String {
    match (style, is_on) {
        (Style::Bold, true) => gettext("Bold on"),
        (Style::Bold, false) => gettext("Bold off"),
        (Style::Italic, true) => gettext("Italic on"),
        (Style::Italic, false) => gettext("Italic off"),
        (Style::Monospace, true) => gettext("Monospace on"),
        (Style::Monospace, false) => gettext("Monospace off"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn written(text: &str, styles: &[(usize, usize, usize)]) -> String {
        let mut content = Content::read(text);
        for (code, start, end) in styles {
            for style in &mut content.styles[*start..*end] {
                style[*code] = true;
            }
        }
        content.write()
    }

    #[test]
    fn styles_become_the_codes_of_irc() {
        assert_eq!(written("no style", &[]), "no style");
        assert_eq!(written("a bold word", &[(0, 2, 6)]), "a \u{2}bold\u{2} word");
        assert_eq!(written("both", &[(0, 0, 3), (1, 2, 4)]), "\u{2}bo\u{1d}t\u{2}h\u{1d}");
        assert_eq!(written("ls -l", &[(2, 0, 5)]), "\u{11}ls -l\u{11}");
        assert_eq!(written("*as typed* _too_ `ls`", &[]), "*as typed* _too_ `ls`");
    }

    #[test]
    fn a_style_of_blanks_is_no_text() {
        assert_eq!(written("  ", &[(0, 0, 2)]), "  ");
        assert_eq!(written("a b ", &[(0, 1, 4)]), "a \u{2}b \u{2}");
    }

    #[test]
    fn each_line_has_its_own_codes() {
        assert_eq!(written("a\nb", &[(0, 0, 3)]), "\u{2}a\u{2}\n\u{2}b\u{2}");
    }

    #[test]
    fn the_name_of_a_command_stays_a_name() {
        assert_eq!(written("/me waves", &[(0, 0, 9)]), "/me \u{2}waves\u{2}");
        assert_eq!(written("/away", &[(0, 0, 5)]), "/away");
    }

    proptest! {
        #[test]
        fn a_draft_keeps_its_styles(text in "[a-c \u{2}\u{1d}\u{11}\u{1f600}\n]{0,30}") {
            let text = Content::read(&text).write();
            prop_assert_eq!(&Content::read(&text).write(), &text);
        }
    }

    #[test]
    fn the_history_knows_a_step_that_changes_only_styles() {
        let plain = Content::read("hi");
        let bold = Content::read("\u{2}hi\u{2}");
        let longer = Content::read("\u{2}hi!\u{2}");
        let mut history = History::default();
        for content in [&plain, &bold, &longer] {
            history.add(content.clone());
        }
        assert_eq!(history.step(Way::Back), None, "GTK takes the letter back");
        assert_eq!(history.find("hi", Way::Back), bold);
        assert_eq!(history.step(Way::Back), Some(&plain));
        assert_eq!(history.step(Way::Back), None);
        assert_eq!(history.step(Way::Forward), Some(&bold));
        assert_eq!(history.find("hi!", Way::Forward), longer);
    }

    #[test]
    fn a_text_without_styles_needs_no_history() {
        let mut history = History::default();
        for text in ["h", "hi", "hi "] {
            history.add(Content::read(text));
        }
        assert_eq!(history.contents.len(), 1);
        assert_eq!(history.find("h", Way::Back), Content::read("h"));
    }
}
