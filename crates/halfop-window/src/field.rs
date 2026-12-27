//! The field for a new message.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use adw::prelude::*;
use gettextrs::{gettext, ngettext};
use gtk::{AccessibleAnnouncementPriority as Priority, gdk, glib};

use crate::announce::announce;
use crate::completion::{Choice, Reach, Word};
use crate::lists::{after_layout, explain_cut};
use crate::person;
use crate::styles::{Style, Styles};
use crate::suggestions::Suggestions;
use crate::writers;

pub struct Field {
    pub area: gtk::Box,
    /// The text in the line above the field.
    above: gtk::Label,
    /// The number of messages that a long text needs, at the end of the line above.
    length: gtk::Label,
    messages: Cell<usize>,
    nick: gtk::Label,
    view: gtk::TextView,
    hint: gtk::Label,
    /// The two texts for the line above the field. Only one of them is visible.
    help: RefCell<String>,
    writers: RefCell<String>,
    /// Completes the word at the cursor.
    suggestions: Rc<Suggestions>,
    styles: Rc<Styles>,
    /// The number of messages that wait, with a button that stops them.
    waiting: gtk::Box,
    count: gtk::Label,
}

/// One or two messages wait only for a moment, and their gray text says so already.
const MANY: usize = 3;

impl Field {
    /// `send` runs when the user presses Enter, and `stop` when the user presses the button beside the text.
    pub fn new(send: impl Fn() + 'static, stop: impl Fn() + 'static) -> Self {
        let view = gtk::TextView::builder()
            .wrap_mode(gtk::WrapMode::WordChar)
            .accepts_tab(false)
            .hexpand(true)
            .build();
        let hint = gtk::Label::builder()
            .xalign(0.0)
            .valign(gtk::Align::Start)
            .can_target(false)
            .ellipsize(gtk::pango::EllipsizeMode::End)
            .css_classes(["quiet"])
            .build();
        let scroll = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            // A bar would need more height than one line has.
            .vscrollbar_policy(gtk::PolicyType::External)
            .propagate_natural_height(true)
            .max_content_height(140)
            .child(&view)
            .build();
        let text = gtk::Overlay::builder().child(&scroll).build();
        text.add_overlay(&hint);
        // The nick stands at the edge, and a long one leaves space for the text.
        let nick = gtk::Label::builder()
            .valign(gtk::Align::Start)
            .ellipsize(gtk::pango::EllipsizeMode::End)
            .max_width_chars(16)
            .build();
        let row = gtk::Box::builder().spacing(12).css_classes(["field"]).build();
        row.append(&nick);
        row.append(&text);
        // The number stands beside the text, because the line above the field is for hints.
        let count = gtk::Label::builder().css_classes(["quiet"]).build();
        let button = gtk::Button::builder()
            .icon_name("process-stop-symbolic")
            .tooltip_text(gettext("Do Not Send the Rest"))
            .css_classes(["flat", "circular"])
            .build();
        button.connect_clicked(move |_| stop());
        let waiting =
            gtk::Box::builder().spacing(6).valign(gtk::Align::Start).visible(false).build();
        waiting.append(&count);
        waiting.append(&button);
        row.append(&waiting);
        let (line, above, length) = line_above();
        let area = gtk::Box::new(gtk::Orientation::Vertical, 0);
        area.append(&line);
        area.append(&row);
        let shown = hint.clone();
        view.buffer().connect_changed(move |buffer| shown.set_visible(buffer.char_count() == 0));
        follow_text(&view);
        let suggestions = Suggestions::new(&view, &row);
        let styles = styles(&view, &suggestions);
        let list = Rc::clone(&suggestions);
        let text = view.downgrade();
        let keys = gtk::EventControllerKey::new();
        keys.connect_key_pressed(move |keys, key, _, state| {
            // Shift and Enter start a new line.
            let is_enter = matches!(key, gdk::Key::Return | gdk::Key::KP_Enter)
                && !state.contains(gdk::ModifierType::SHIFT_MASK);
            if !is_enter && !list.wants(key, state) {
                return glib::Propagation::Proceed;
            }
            // An input method needs the same keys while the user chooses a letter with it.
            let is_composing = (text.upgrade().zip(keys.current_event()))
                .is_some_and(|(text, event)| text.im_context_filter_keypress(&event));
            if !is_composing && is_enter {
                list.close();
                send();
            } else if !is_composing {
                list.press(key);
            }
            glib::Propagation::Stop
        });
        view.add_controller(keys);
        Self {
            area,
            above,
            length,
            messages: Cell::default(),
            nick,
            view,
            hint,
            help: RefCell::default(),
            writers: RefCell::default(),
            suggestions,
            styles,
            waiting,
            count,
        }
    }

    /// Moves the focus to the view that takes the text of the user.
    pub fn enter(&self) -> gtk::Widget {
        self.view.grab_focus();
        self.view.clone().upcast()
    }

    /// The text with the codes of IRC for its styles.
    pub fn text(&self) -> String {
        self.styles.text()
    }

    pub fn clear(&self) {
        self.suggestions.without(|| self.styles.clear());
    }

    /// Shows the draft of another chat. Undo cannot bring back the text of the last one, which can be private.
    pub fn set_text(&self, text: &str) {
        self.suggestions.without(|| self.styles.set_text(text));
    }

    /// Completes the word at the cursor with what `find` returns for it.
    pub fn complete_with(&self, find: impl Fn(&Word, Reach) -> Vec<Choice> + 'static) {
        self.suggestions.set_source(find);
    }

    /// Runs after each change of the text by the user.
    pub fn connect_written(&self, run: impl Fn() + 'static) {
        let suggestions = Rc::downgrade(&self.suggestions);
        self.view.buffer().connect_changed(move |_| {
            if suggestions.upgrade().is_some_and(|suggestions| !suggestions.is_quiet()) {
                run();
            }
        });
    }

    pub fn connect_changed(&self, run: impl Fn() + 'static) {
        self.view.buffer().connect_changed(move |_| run());
    }

    /// Says how many messages of the user wait.
    pub fn show_waiting(&self, messages: usize) {
        self.waiting.set_visible(messages >= MANY);
        let number = u32::try_from(messages).unwrap_or(u32::MAX);
        let text = ngettext("%d message waits", "%d messages wait", number);
        self.count.set_text(&text.replace("%d", &messages.to_string()));
    }

    /// Shows a text above the field for as long as it helps, such as the keys for a selected message.
    pub fn show_hint(&self, hint: Option<&str>) {
        self.help.replace(hint.unwrap_or_default().to_owned());
        self.show_above();
    }

    /// Shows who writes a message in this chat. A hint for the user is more important for as long as it is there.
    pub fn show_writers(&self, nicks: &[String], offline: Option<&str>) {
        self.writers.replace(offline.map_or_else(|| writers::text(nicks), writers::offline));
        self.show_above();
    }

    /// Says how many messages the text needs, near the limit for one and above it.
    pub fn show_length(&self, messages: Option<usize>) {
        let count = messages.unwrap_or_default();
        let before = self.messages.replace(count);
        if count == before {
            return;
        }
        let number = u32::try_from(count).unwrap_or(u32::MAX);
        let text = ngettext("%d message", "%d messages", number).replace("%d", &count.to_string());
        if count > before && count > 1 {
            announce(&self.view, &text, Priority::Low);
        }
        self.length.set_text(if count > 0 { &text } else { "" });
    }

    fn show_above(&self) {
        let (help, writers) = (self.help.borrow(), self.writers.borrow());
        self.above.set_text(if help.is_empty() { &writers } else { &help });
    }

    pub fn is_focused(&self) -> bool {
        self.view.has_focus()
    }

    /// Changes the style of the selected text, or of the next letters.
    pub fn toggle(&self, style: Style) {
        self.styles.toggle(style);
    }

    pub fn focus(&self) {
        self.view.grab_focus();
    }

    /// Names the field, and shows the nick that writes in it.
    pub fn set_chat(&self, hint: &str, nick: &str) {
        self.nick.set_text(nick);
        self.nick.set_css_classes(&["nick", &person::style(nick, true)]);
        self.hint.set_text(hint);
        self.view.update_property(&[gtk::accessible::Property::Label(hint)]);
    }
}

/// Keeps the height and the visible part of the view right after each change of its text.
fn follow_text(view: &gtk::TextView) {
    let changed = view.downgrade();
    let letters = Cell::new(0);
    view.buffer().connect_changed(move |buffer| {
        let is_shorter = buffer.char_count() < letters.replace(buffer.char_count());
        let Some(view) = changed.upgrade() else { return };
        // The view notices a shorter text only in the next layout.
        if is_shorter {
            view.queue_resize();
        }
        let changed = view.downgrade();
        after_layout(&view, move || {
            let Some(view) = changed.upgrade() else { return };
            // The view can measure a new text only while it gets its place, and GTK forgets a height that a view asks for
            // at that moment. Without this, the field could stay as high as the sent text, or as a part of a long one.
            view.queue_resize();
            // GTK shows the cursor only after a change by the user, and not always when the field also grows.
            view.scroll_mark_onscreen(&view.buffer().get_insert());
        });
    });
}

/// The styles of the text. A new one changes the draft, but opens no list.
fn styles(view: &gtk::TextView, suggestions: &Rc<Suggestions>) -> Rc<Styles> {
    let suggestions = Rc::clone(suggestions);
    let buffer = view.buffer();
    Styles::new(view, move || {
        suggestions.without(|| buffer.emit_by_name::<()>("changed", &[]));
    })
}

/// The line above the field with its text. It has the same height without a text and with letters of any font, so the
/// messages never move.
fn line_above() -> (gtk::Overlay, gtk::Label, gtk::Label) {
    let text = gtk::Label::builder()
        .xalign(0.0)
        .hexpand(true)
        .ellipsize(gtk::pango::EllipsizeMode::End)
        .css_classes(["quiet"])
        .build();
    explain_cut(&text);
    let length = gtk::Label::builder().css_classes(["quiet"]).build();
    let texts = gtk::Box::builder().spacing(12).build();
    texts.append(&text);
    texts.append(&length);
    let line = gtk::Overlay::builder().child(&gtk::Label::new(None)).css_classes(["above"]).build();
    line.add_overlay(&texts);
    (line, text, length)
}

#[cfg(test)]
impl Field {
    /// The rows of the visible list, the marked one with a star.
    pub fn suggestions(&self) -> Vec<String> {
        self.suggestions.rows()
    }

    /// Whether the list of GTK with all emoji is open.
    pub fn has_emoji_list(&self) -> bool {
        let next = |child: &gtk::Widget| child.next_sibling();
        std::iter::successors(self.view.first_child(), next)
            .any(|child| child.is::<gtk::EmojiChooser>() && child.is_visible())
    }

    pub fn text_above(&self) -> glib::GString {
        self.above.text()
    }

    /// Writes at the cursor, as the user does.
    pub fn write(&self, text: &str) {
        self.view.buffer().insert_interactive_at_cursor(text, true);
    }

    pub fn height(&self) -> i32 {
        self.area.height()
    }

    pub fn measure_again(&self) {
        self.view.queue_resize();
    }

    /// Whether the user can see the cursor in the text.
    pub fn shows_cursor(&self) -> bool {
        let buffer = self.view.buffer();
        let cursor = self.view.iter_location(&buffer.iter_at_offset(buffer.cursor_position()));
        let visible = self.view.visible_rect();
        cursor.y() >= visible.y() && cursor.y() + cursor.height() <= visible.y() + visible.height()
    }

    pub fn length(&self) -> glib::GString {
        self.length.text()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::screen;

    #[gtk::test]
    #[ignore = "needs a display"]
    fn a_text_above_the_field_moves_nothing() {
        screen::start();
        let field = Field::new(|| (), || ());
        let window = gtk::Window::builder().child(&field.area).default_width(360).build();
        window.present();
        screen::frames(&window, 3);
        let height = || field.area.measure(gtk::Orientation::Vertical, 360);
        let width = || field.area.measure(gtk::Orientation::Horizontal, -1);
        let (empty_height, empty_width) = (height(), width());
        assert!(field.above.height() > 10, "the space is there before the text");
        let long = "Ctrl+R Reply  Ctrl+C Copy  Ctrl+S Save ".repeat(9);
        for hint in ["Ctrl+R Reply", "\u{1f389} \u{4f60}\u{597d} \u{e01}\u{e35}\u{e49}", &long] {
            field.show_hint(Some(hint));
            screen::frames(&window, 2);
            assert_eq!(field.above.text(), hint);
            assert_eq!((height(), width()), (empty_height, empty_width), "{hint}");
        }
        field.show_hint(None);
        assert_eq!(field.above.text(), "");

        field.show_hint(Some("Ctrl+R Reply"));
        field.show_writers(&["adam".to_owned()], None);
        assert_eq!(field.above.text(), "Ctrl+R Reply", "the user needs the keys now");
        field.show_hint(None);
        assert_eq!(field.above.text(), "adam is typing…");
        screen::frames(&window, 2);
        assert_eq!((height(), width()), (empty_height, empty_width));
        field.show_writers(&[], Some("adam"));
        assert_eq!(field.above.text(), "adam is offline");
        field.show_writers(&[], None);
        assert_eq!(field.above.text(), "");

        field.show_hint(Some(&long));
        for (messages, text) in [(Some(1), "1 message"), (Some(12), "12 messages"), (None, "")] {
            field.show_length(messages);
            screen::frames(&window, 2);
            assert_eq!(field.length.text(), text);
            assert!(!field.length.layout().is_ellipsized());
            assert_eq!((height(), width()), (empty_height, empty_width), "{text}");
        }
    }

    #[gtk::test]
    #[ignore = "needs a display"]
    fn undo_stays_in_its_chat() {
        screen::start();
        let field = Field::new(|| (), || ());
        let buffer = field.view.buffer();
        buffer.insert_at_cursor("a private word");
        assert!(buffer.can_undo());
        field.set_text("the draft of another chat");
        buffer.undo();
        assert_eq!(field.text(), "the draft of another chat");
        buffer.insert_at_cursor(", and more");
        assert_eq!(field.text(), "the draft of another chat, and more", "the cursor is at the end");
    }
}
