//! The lists of messages and of members.

use std::cell::{Cell, RefCell};
use std::collections::BTreeSet;
use std::rc::Rc;

use adw::prelude::*;
use gettextrs::gettext;
use gtk::glib::BoxedAnyObject;
use gtk::{gio, glib};
use halfop_link::{Delivery, Kind, Line, Member, Position};

use crate::color::{self, Theme};
use crate::rows::{self, Row};
use crate::selection::Selection;
use crate::skeleton::{self, Skeleton};
use crate::{address, message, person, text};

/// A list whose rows are values. Only the changed rows are drawn again.
#[derive(Clone)]
pub struct List {
    pub view: gtk::ListView,
    store: gio::ListStore,
    /// The rows that GTK has made for messages. It uses each of them for many values.
    items: Items,
    /// Fills one of these rows with its value.
    fill: Option<Fill>,
    selection: Rc<Cell<Option<Selection>>>,
}

/// A direction in the chat.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Way {
    /// To older messages.
    Back,
    /// To newer messages.
    On,
}

type Fill = Rc<dyn Fn(&gtk::ListItem)>;
type Items = Rc<RefCell<Vec<glib::WeakRef<gtk::ListItem>>>>;

impl List {
    fn new(factory: &gtk::SignalListItemFactory, class: &str, label: &str) -> Self {
        let store = gio::ListStore::new::<BoxedAnyObject>();
        let view = gtk::ListView::new(
            Some(gtk::NoSelection::new(Some(store.clone()))),
            Some(factory.clone()),
        );
        view.add_css_class(class);
        view.update_property(&[gtk::accessible::Property::Label(label)]);
        Self { view, store, items: Rc::default(), fill: None, selection: Rc::default() }
    }

    pub fn len(&self) -> u32 {
        self.store.n_items()
    }

    /// The last message whose end is visible in an area around the list.
    pub fn last_visible(&self, area: &impl IsA<gtk::Widget>) -> Option<i64> {
        #[expect(clippy::cast_precision_loss, reason = "no screen has so many pixels")]
        let height = area.height() as f32;
        let visible = |item: gtk::ListItem| {
            let row = item.child().filter(WidgetExt::is_mapped)?;
            let bounds = row.compute_bounds(area)?;
            let end = bounds.y() + bounds.height();
            // Half a pixel can be missing on a screen with another scale.
            let is_visible = end > 0.0 && end <= height + 1.0;
            let object = item.item().and_downcast::<BoxedAnyObject>().filter(|_| is_visible)?;
            match &*object.borrow::<Row>() {
                Row::Message { line, .. } => Some(line.id),
                _ => None,
            }
        };
        self.items.borrow_mut().retain(|item| item.upgrade().is_some());
        self.items.borrow().iter().filter_map(glib::WeakRef::upgrade).filter_map(visible).max()
    }

    /// The messages that GTK has made a row for, with these rows.
    fn visible_messages(&self) -> Vec<(gtk::Widget, Line)> {
        let items = self.items.borrow();
        let items = items.iter().filter_map(glib::WeakRef::upgrade);
        let message = |item: gtk::ListItem| {
            let row = item.child().filter(WidgetExt::is_mapped)?;
            let object = item.item().and_downcast::<BoxedAnyObject>()?;
            match &*object.borrow::<Row>() {
                Row::Message { line, .. } => Some((row, line.clone())),
                _ => None,
            }
        };
        items.filter_map(message).collect()
    }

    /// The message that is nearest to a height in the view, and whether it is really there.
    pub fn message_at(&self, y: f64) -> Option<(Line, bool)> {
        let distance = |row: &gtk::Widget| {
            let bounds = row.compute_bounds(&self.view)?;
            let (top, height) = (f64::from(bounds.y()), f64::from(bounds.height()));
            Some((top - y).max(y - top - height).max(0.0))
        };
        let messages = self.visible_messages().into_iter();
        let messages = messages.filter_map(|(row, line)| Some((distance(&row)?, line)));
        let nearest = messages.min_by(|one, other| one.0.total_cmp(&other.0));
        nearest.map(|(distance, line)| (line, distance <= 0.0))
    }

    /// The message whose text has the focus.
    pub fn focused(&self) -> Option<(gtk::Widget, Line)> {
        self.visible_messages().into_iter().find(|(row, _)| has_focus(row))
    }

    /// The row of a message, while GTK has made it.
    pub fn row_of(&self, id: i64) -> Option<gtk::Widget> {
        self.visible_messages().into_iter().find(|(_, line)| line.id == id).map(|(row, _)| row)
    }

    /// The person whose nick is at a point of the view.
    pub fn person_at(&self, x: f64, y: f64) -> Option<String> {
        let label = self.view.pick(x, y, gtk::PickFlags::DEFAULT).and_downcast::<gtk::Label>()?;
        let is_nick = label.has_css_class("nick") && !label.text().is_empty();
        let (line, is_there) = self.message_at(y)?;
        (is_nick && is_there && message::is_from_person(&line)).then_some(line.nick)
    }

    /// The addresses at a point of the view. Outside of all texts, there are none.
    pub fn links_at(&self, x: f64, y: f64) -> Vec<String> {
        let label = self.view.pick(x, y, gtk::PickFlags::DEFAULT).and_downcast::<gtk::Label>();
        let line = self.message_at(y).filter(|(_, is_there)| *is_there);
        let (Some(label), Some((line, _))) = (label, line) else { return Vec::new() };
        #[expect(clippy::cast_possible_truncation, reason = "no screen is that large")]
        let point = gtk::graphene::Point::new(x as f32, y as f32);
        let Some(point) = self.view.compute_point(&label, &point) else { return Vec::new() };
        let (left, top) = label.layout_offsets();
        let unit = |value: f32, start: i32| {
            (pixel(f64::from(value)) - start).saturating_mul(gtk::pango::SCALE)
        };
        let (is_inside, index, _) =
            label.layout().xy_to_index(unit(point.x(), left), unit(point.y(), top));
        let shown = label.text();
        let before = usize::try_from(index).ok().and_then(|index| shown.get(..index));
        let letter = before.filter(|_| is_inside).map(|before| before.chars().count());
        letter.map_or_default(|letter| text::links(&line.text, Some(letter)))
    }

    /// The letters that the user selected inside one message, with that message.
    pub fn selected_text(&self) -> Option<(Line, String)> {
        let mut messages = self.visible_messages().into_iter();
        messages
            .find_map(|(row, line)| Some((selected_in(&content_of(&row)?, &line)?, line)))
            .map(|(text, line)| (line, text))
    }

    /// Ends the selection of letters in a message, whose text no longer follows the pointer after this. Without a
    /// reset, it would open a link when the button goes up somewhere else.
    pub fn end_text_selection(&self, id: i64) {
        let Some(content) = self.row_of(id).as_ref().and_then(content_of) else { return };
        for controller in content.observe_controllers().iter::<glib::Object>().flatten() {
            controller.downcast_ref::<gtk::EventController>().inspect(|part| part.reset());
        }
        content.select_region(0, 0);
    }

    pub fn selection(&self) -> Option<Selection> {
        self.selection.get()
    }

    /// Selects messages as a whole, or none.
    pub fn select(&self, selection: Option<Selection>) {
        if self.selection.replace(selection) == selection {
            return;
        }
        for (row, line) in self.visible_messages() {
            if let Some(shown) = row.first_child() {
                show_selected(&shown, &line, selection);
            }
        }
    }

    /// The selected messages from the first to the last, also those outside of the window.
    pub fn selected(&self) -> Vec<Line> {
        let Some(selection) = self.selection.get() else { return Vec::new() };
        let rows = self.store.iter::<BoxedAnyObject>().filter_map(Result::ok);
        let message = |object: BoxedAnyObject| match &*object.borrow::<Row>() {
            Row::Message { line, .. } if selection.has(line.position()) => Some(line.clone()),
            _ => None,
        };
        rows.filter_map(message).collect()
    }

    /// The message beside a place in the chat, which can have no message itself.
    pub fn next_message(&self, place: Position, way: Way) -> Option<Line> {
        let message = |row: u32| {
            let object = self.store.item(row).and_downcast::<BoxedAnyObject>()?;
            match &*object.borrow::<Row>() {
                Row::Message { line, .. } => {
                    let is_beside = match way {
                        Way::Back => line.position() < place,
                        Way::On => line.position() > place,
                    };
                    is_beside.then(|| line.clone())
                }
                _ => None,
            }
        };
        match way {
            Way::Back => (0..self.len()).rev().find_map(message),
            Way::On => (0..self.len()).find_map(message),
        }
    }

    /// The place of the first row that has a property.
    pub fn position<T: 'static>(&self, has: impl Fn(&T) -> bool) -> Option<usize> {
        let mut rows = self.store.iter::<BoxedAnyObject>();
        rows.position(|row| row.is_ok_and(|row| has(&row.borrow::<T>())))
    }

    /// The distance from the top of an area around the list to a row, while GTK has made the row.
    pub fn top_of(&self, row: usize, area: &impl IsA<gtk::Widget>) -> Option<f64> {
        Some(f64::from(self.widget_of(row)?.compute_bounds(area)?.y()))
    }

    /// The time, the nick and the text of a row, without the rule that can stand in their place.
    pub fn line_of(&self, row: usize) -> Option<gtk::Widget> {
        self.widget_of(row)?.first_child()
    }

    /// The widget that shows a row at the moment.
    fn widget_of(&self, row: usize) -> Option<gtk::Widget> {
        let items = self.items.borrow();
        let mut items = items.iter().filter_map(glib::WeakRef::upgrade);
        let item = items.find(|item| usize::try_from(item.position()) == Ok(row))?;
        item.child().filter(WidgetExt::is_mapped)
    }

    /// Shows the new values after the first ones, which stay. Of the others, it leaves the rows alone that are the same.
    pub fn show<T: Clone + PartialEq + 'static>(&self, stay: usize, new: &[T]) {
        let number = |count: usize| u32::try_from(count).unwrap_or(u32::MAX);
        let is_same = |place: usize, new: &T| {
            let old = self.store.item(number(stay + place)).and_downcast::<BoxedAnyObject>();
            old.is_some_and(|old| *old.borrow::<T>() == *new)
        };
        let count = self.store.iter::<glib::Object>().len().saturating_sub(stay);
        let (start, removed, added) = rows::change(count, new, is_same);
        // A list that gets other rows for all visible ones can lose its place, so a row takes its new value if it can.
        let kept = if self.fill.is_some() { removed.min(added.len()) } else { 0 };
        let (start, removed) = (stay + start + kept, removed - kept);
        let (changed, added) = added.split_at(kept);
        self.replace(number(start - kept), changed);
        if removed > 0 || !added.is_empty() {
            let added: Vec<_> = added.iter().cloned().map(BoxedAnyObject::new).collect();
            self.store.splice(number(start), number(removed), &added);
        }
    }

    /// Gives new values to the rows from a place on.
    fn replace<T: Clone + 'static>(&self, start: u32, new: &[T]) {
        let mut end = start;
        for (place, new) in (start..).zip(new) {
            if let Some(object) = self.store.item(place).and_downcast::<BoxedAnyObject>() {
                object.replace(new.clone());
            }
            end = place + 1;
        }
        let Some(fill) = &self.fill else { return };
        let items = self.items.borrow();
        let made = items.iter().filter_map(glib::WeakRef::upgrade);
        made.filter(|item| (start..end).contains(&item.position())).for_each(|item| fill(&item));
    }
}

/// Puts new values into a store, and leaves those alone that stay the same.
pub fn replace<T: Clone + PartialEq + 'static>(store: &gio::ListStore, new: &[T]) {
    let number = |count: usize| u32::try_from(count).unwrap_or(u32::MAX);
    let is_same = |place: usize, new: &T| {
        let old = store.item(number(place)).and_downcast::<BoxedAnyObject>();
        old.is_some_and(|old| *old.borrow::<T>() == *new)
    };
    let count = store.iter::<glib::Object>().len();
    let (start, removed, added) = rows::change(count, new, is_same);
    if removed > 0 || !added.is_empty() {
        let added: Vec<_> = added.iter().cloned().map(BoxedAnyObject::new).collect();
        store.splice(number(start), number(removed), &added);
    }
}

/// The label with the text of a message.
fn content_of(row: &gtk::Widget) -> Option<gtk::Label> {
    children::<gtk::Label>(&row.first_child()?.last_child()?).into_iter().nth(1)
}

/// The selected letters of a message with whole links.
fn selected_in(content: &gtk::Label, line: &Line) -> Option<String> {
    let number = |letter: i32| usize::try_from(letter).unwrap_or_default();
    let (start, end) = content.selection_bounds()?;
    Some(text::copy(&line.text, number(start), number(end)))
}

fn show_selected(shown: &gtk::Widget, line: &Line, selection: Option<Selection>) {
    if selection.is_some_and(|selection| selection.has(line.position())) {
        shown.add_css_class("selected");
    } else {
        shown.remove_css_class("selected");
    }
}

fn label(class: &str) -> gtk::Label {
    // The texts of a row share one baseline, although the time is smaller.
    gtk::Label::builder().css_classes([class]).yalign(0.0).valign(gtk::Align::BaselineFill).build()
}

/// Where the nick of a message stands. A narrow window has it above the text, because a column of its own would leave
/// too little space for the text.
#[derive(Clone, Debug, Default)]
pub struct Layout {
    is_narrow: Rc<Cell<bool>>,
    /// The nick and the text of each row that GTK has made.
    bodies: Rc<RefCell<Vec<glib::WeakRef<gtk::Box>>>>,
}

impl Layout {
    pub fn set_narrow(&self, is_narrow: bool) {
        self.is_narrow.set(is_narrow);
        self.bodies.borrow_mut().retain(|body| {
            let body = body.upgrade();
            body.inspect(|body| self.arrange(body)).is_some()
        });
    }

    pub fn is_narrow(&self) -> bool {
        self.is_narrow.get()
    }

    pub fn add(&self, body: &gtk::Box) {
        self.bodies.borrow_mut().push(body.downgrade());
    }

    pub fn arrange(&self, body: &gtk::Box) {
        let is_narrow = self.is_narrow.get();
        let Some(nick) = body.first_child().and_downcast::<gtk::Label>() else { return };
        let has_nick = !nick.text().is_empty();
        // In a column, an empty nick keeps its place.
        nick.set_visible(has_nick || !is_narrow);
        // The time stands beside the first line.
        body.set_baseline_child(i32::from(!has_nick));
        body.set_spacing(if is_narrow { 0 } else { 12 });
        body.set_orientation(if is_narrow {
            gtk::Orientation::Vertical
        } else {
            gtk::Orientation::Horizontal
        });
    }
}

#[expect(clippy::cast_possible_truncation, reason = "no window is that large")]
pub fn pixel(value: f64) -> i32 {
    value.round() as i32
}

/// Whether the keyboard is in this part of the window.
pub fn has_focus(part: &impl IsA<gtk::Widget>) -> bool {
    part.state_flags().contains(gtk::StateFlags::FOCUS_WITHIN)
}

/// Shows the whole text of a label in a tooltip while the label has too little space for it.
pub fn explain_cut(label: &gtk::Label) {
    label.set_has_tooltip(true);
    label.connect_query_tooltip(|label, _, _, _, tooltip| {
        let is_cut = label.layout().is_ellipsized();
        if is_cut {
            tooltip.set_text(Some(&label.text()));
        }
        is_cut
    });
}

/// What the user wants to do with messages that did not arrive.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Settle {
    SendAgain,
    Discard,
}

/// The list of messages. `open_people` gets the row of people that the user clicks, and `settle` the messages whose
/// button the user presses.
pub fn messages(
    layout: &Layout,
    open_people: impl Fn(i64) + 'static,
    settle: impl Fn(Settle, Vec<i64>) + 'static,
) -> List {
    let factory = gtk::SignalListItemFactory::new();
    let open_people = Rc::new(open_people);
    let bodies = layout.clone();
    let items = Items::default();
    let known = Rc::clone(&items);
    factory.connect_setup(move |_, item| {
        let Some(item) = item.downcast_ref::<gtk::ListItem>() else { return };
        known.borrow_mut().push(item.downgrade());
        item.set_activatable(false);
        let time = label("time");
        time.add_css_class("quiet");
        time.set_xalign(0.0);
        let nick = label("nick");
        nick.set_xalign(0.0);
        nick.set_ellipsize(gtk::pango::EllipsizeMode::End);
        // The style sheet decides the width, whatever the nick is.
        nick.set_max_width_chars(1);
        explain_cut(&nick);
        let content = content(item);
        let line = gtk::Box::builder().spacing(12).css_classes(["line"]).build();
        let body = gtk::Box::builder().hexpand(true).valign(gtk::Align::BaselineFill).build();
        body.append(&nick);
        body.append(&content);
        bodies.add(&body);
        line.append(&time);
        line.append(&body);
        // A day, or the start of the new messages.
        let rule = gtk::Box::builder().spacing(12).css_classes(["rule"]).build();
        rule.append(&separator());
        rule.append(&gtk::Label::new(None));
        rule.append(&separator());
        let row = gtk::Box::new(gtk::Orientation::Vertical, 0);
        row.append(&line);
        row.append(&rule);
        let click = gtk::GestureClick::new();
        let (weak, open_people) = (item.downgrade(), Rc::clone(&open_people));
        click.connect_released(move |_, _, _, _| {
            let object = weak.upgrade().and_then(|item| item.item());
            let Some(object) = object.and_downcast::<BoxedAnyObject>() else { return };
            let first = match &*object.borrow::<Row>() {
                Row::People { first, .. } => Some(*first),
                _ => None,
            };
            if let Some(first) = first {
                open_people(first);
            }
        });
        row.add_controller(click);
        item.set_child(Some(&row));
    });
    let layout = layout.clone();
    let settle: Rc<dyn Fn(Settle, Vec<i64>)> = Rc::new(settle);
    let selection = Rc::new(Cell::new(None));
    let selected = Rc::clone(&selection);
    let fill: Fill = Rc::new(move |item: &gtk::ListItem| {
        let (Some(object), Some(row)) =
            (item.item().and_downcast::<BoxedAnyObject>(), item.child().and_downcast::<gtk::Box>())
        else {
            return;
        };
        let value = object.borrow::<Row>();
        bind(item, &row, &value, &layout);
        match &*value {
            Row::Unsent { text, lines } => add_buttons(&row, text, lines, &settle),
            Row::Message { line, .. } => {
                if let Some(shown) = row.first_child() {
                    show_selected(&shown, line, selected.get());
                }
            }
            _ => {}
        }
    });
    let (bound, colored) = (Rc::clone(&fill), Rc::clone(&fill));
    factory.connect_bind(move |_, item| {
        if let Some(item) = item.downcast_ref() {
            bound(item);
        }
    });
    // The colors in a text depend on the background.
    let shown = Rc::downgrade(&items);
    color::connect_changed(move || {
        let Some(items) = shown.upgrade() else { return };
        for item in items.borrow().iter().filter_map(glib::WeakRef::upgrade) {
            colored(&item);
        }
    });
    List {
        items,
        fill: Some(fill),
        selection,
        ..List::new(&factory, "messages", &gettext("Messages"))
    }
}

/// The text of a message, whose copy has whole links.
fn content(item: &gtk::ListItem) -> gtk::Label {
    let content = label("content");
    content.set_xalign(0.0);
    content.set_hexpand(true);
    content.set_wrap(true);
    content.set_wrap_mode(gtk::pango::WrapMode::WordChar);
    address::guard(&content);
    let weak = item.downgrade();
    content.connect_copy_clipboard(move |label| {
        let object = weak.upgrade().and_then(|item| item.item());
        let Some(object) = object.and_downcast::<BoxedAnyObject>() else { return };
        if let Row::Message { line, .. } = &*object.borrow::<Row>()
            && let Some(text) = selected_in(label, line)
        {
            label.clipboard().set_text(&text);
            glib::signal::signal_stop_emission_by_name(label, "copy-clipboard");
        }
    });
    content
}

/// Few messages have a problem, so only their rows get these widgets.
fn add_buttons(row: &gtk::Box, text: &str, lines: &[i64], settle: &Rc<dyn Fn(Settle, Vec<i64>)>) {
    let Some(body) = row.first_child().and_then(|line| line.last_child()) else { return };
    let Some(body) = body.downcast_ref::<gtk::Box>() else { return };
    let text = gtk::Label::builder()
        .label(text)
        .xalign(0.0)
        .wrap(true)
        .wrap_mode(gtk::pango::WrapMode::WordChar)
        .css_classes(["error"])
        .build();
    let button = |label: &str, choice: Settle| {
        let button = gtk::Button::builder().label(label).valign(gtk::Align::Center).build();
        let (lines, settle) = (lines.to_vec(), Rc::clone(settle));
        button.connect_clicked(move |_| settle(choice, lines.clone()));
        button
    };
    let buttons = gtk::Box::builder().spacing(6).build();
    buttons.append(&button(&gettext("Send Again"), Settle::SendAgain));
    buttons.append(&button(&gettext("Discard"), Settle::Discard));
    // A long reason has the buttons below it.
    let parts = adw::WrapBox::builder().child_spacing(12).line_spacing(2).hexpand(true).build();
    parts.append(&text);
    parts.append(&buttons);
    body.append(&parts);
}

fn separator() -> gtk::Separator {
    gtk::Separator::builder().hexpand(true).valign(gtk::Align::Center).build()
}

fn children<W: IsA<gtk::Widget>>(parent: &gtk::Widget) -> Vec<W> {
    std::iter::successors(parent.first_child(), WidgetExt::next_sibling)
        .filter_map(|child| child.downcast().ok())
        .collect()
}

fn bind(item: &gtk::ListItem, row: &gtk::Box, value: &Row, layout: &Layout) {
    let (Some(line), Some(rule)) = (row.first_child(), row.last_child()) else { return };
    let is_rule = matches!(value, Row::Day(_) | Row::Unread);
    line.set_visible(!is_rule);
    rule.set_visible(is_rule);
    let accessible = if is_rule { bind_rule(&rule, value) } else { bind_line(&line, value) };
    item.set_accessible_label(&accessible);
    if let Some(body) = line.last_child().and_downcast::<gtk::Box>() {
        layout.arrange(&body);
    }
}

fn bind_rule(rule: &gtk::Widget, value: &Row) -> String {
    let is_new = *value == Row::Unread;
    rule.set_css_classes(if is_new { &["rule", "new"] } else { &["rule", "quiet"] });
    let text = match value {
        Row::Day(day) => day.clone(),
        // Translators: Stands above the first new message of a chat.
        _ => gettext("New"),
    };
    for label in children::<gtk::Label>(rule) {
        label.set_text(&text);
    }
    text
}

fn bind_line(line: &gtk::Widget, value: &Row) -> String {
    let (Some(time), Some(body)) =
        (line.first_child().and_downcast::<gtk::Label>(), line.last_child())
    else {
        return String::new();
    };
    let labels = children::<gtk::Label>(&body);
    let [nick, content] = &labels[..] else { return String::new() };
    // The list uses a row again for another value, so everything starts anew.
    nick.set_css_classes(&["nick"]);
    nick.set_text("");
    nick.set_cursor(None);
    content.set_css_classes(&["content"]);
    content.set_visible(!matches!(value, Row::Unsent { .. }));
    if let Some(buttons) = body.last_child().and_downcast::<adw::WrapBox>() {
        buttons.unparent();
    }
    line.set_css_classes(&["line"]);
    let is_message = matches!(value, Row::Message { .. });
    content.set_selectable(is_message);
    // Tab goes from the messages to the field. It does not stop at each message.
    content.set_focusable(is_message);
    let show_time = |shown: &str, exact: &str| {
        time.set_text(shown);
        line.set_tooltip_text(Some(exact));
    };
    match value {
        Row::Message { time, exact_time, nick: shown_nick, line: message } => {
            show_time(time, exact_time);
            nick.set_text(shown_nick);
            nick.add_css_class(&person::style(&message.nick, message.is_own));
            let is_person = !shown_nick.is_empty() && message::is_from_person(message);
            nick.set_cursor_from_name(is_person.then_some("pointer"));
            if !shown_nick.is_empty() {
                line.add_css_class("start");
            }
            let markup = text::markup(&message.text, Theme::current());
            match message.kind {
                Kind::Action => content.set_markup(&format!("<i>{markup}</i>")),
                _ => content.set_markup(&markup),
            }
            // An own message is gray until the server has it.
            let is_sent = message.delivery == Delivery::Sent;
            if matches!(message.kind, Kind::Notice | Kind::Service) || !is_sent {
                content.add_css_class("quiet");
            }
            if message.is_mention {
                line.add_css_class("mention");
            }
            let text = format!("{} {}, {}", message.nick, content.text(), exact_time);
            if message.delivery == Delivery::Waiting {
                // Translators: A screen reader says this after a message that waits for the server.
                format!("{text}, {}", gettext("not sent yet"))
            } else {
                text
            }
        }
        Row::People { time, exact_time, text, is_start, .. } => {
            show_time(time, exact_time);
            if *is_start {
                line.add_css_class("start");
            }
            content.add_css_class("quiet");
            content.set_text(text);
            text.clone()
        }
        Row::Note { time, exact_time, text: note, is_problem, is_start } => {
            show_time(time, exact_time);
            if *is_start {
                line.add_css_class("start");
            }
            content.add_css_class(if *is_problem { "error" } else { "quiet" });
            content.set_markup(&text::markup(note, Theme::current()));
            content.text().to_string()
        }
        Row::Unsent { text, .. } => {
            show_time("", "");
            line.set_tooltip_text(None);
            text.clone()
        }
        Row::Day(_) | Row::Unread => String::new(),
    }
}

/// A row in the list of members.
#[derive(Clone, Debug, PartialEq, Eq)]
enum MemberRow {
    /// People with one role.
    Role {
        role: Role,
        count: usize,
        /// The people are hidden.
        is_folded: bool,
    },
    Person {
        member: Member,
        is_own: bool,
    },
}

/// The members below the names of their roles. The members come in the order of their roles.
fn member_rows(members: &[Member], own_nick: &str, folded: &BTreeSet<String>) -> Vec<MemberRow> {
    members
        .chunk_by(|one, two| one.sign == two.sign)
        .flat_map(|group| {
            let role = Role::of(&group[0].sign);
            let is_folded = folded.contains(role.key());
            let shown = if is_folded { &[] } else { group };
            let role = MemberRow::Role { role, count: group.len(), is_folded };
            std::iter::once(role).chain(shown.iter().map(|member| {
                let is_own = member.nick == own_nick;
                MemberRow::Person { member: member.clone(), is_own }
            }))
        })
        .collect()
}

/// What a person can do in a channel.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Role {
    Owner,
    Admin,
    Operator,
    Halfop,
    Voiced,
    Member,
}

impl Role {
    fn of(sign: &str) -> Self {
        match sign {
            "~" => Self::Owner,
            "&" => Self::Admin,
            "@" => Self::Operator,
            "%" => Self::Halfop,
            "+" => Self::Voiced,
            _ => Self::Member,
        }
    }

    /// The name in the memory of the window, which never changes.
    const fn key(self) -> &'static str {
        match self {
            Self::Owner => "owners",
            Self::Admin => "admins",
            Self::Operator => "operators",
            Self::Halfop => "halfops",
            Self::Voiced => "voiced",
            Self::Member => "members",
        }
    }

    fn heading(self, count: usize) -> String {
        let text = match self {
            // Translators: The roles in a channel, with the number of people who have them.
            Self::Owner => gettext("Owners {count}"),
            Self::Admin => gettext("Admins {count}"),
            Self::Operator => gettext("Operators {count}"),
            Self::Halfop => gettext("Halfops {count}"),
            Self::Voiced => gettext("Voiced {count}"),
            Self::Member => gettext("Members {count}"),
        };
        text.replace("{count}", &count.to_string())
    }
}

/// The arrow beside the heading of a part that folds.
pub const fn arrow(is_folded: bool) -> &'static str {
    if is_folded { "pan-end-symbolic" } else { "pan-down-symbolic" }
}

/// The list of the people in a channel.
#[derive(Clone)]
pub struct Members {
    pub view: gtk::ListView,
    /// Stands above the list until the window knows its first people.
    pub skeleton: Skeleton,
    list: List,
}

impl Members {
    pub fn show(&self, members: &[Member], own_nick: &str, folded: &BTreeSet<String>) {
        self.skeleton.follow(false);
        self.list.show(0, &member_rows(members, own_nick, folded));
    }
}

/// `fold` gets the role whose heading the user clicks, and `open` gets the nick of a person.
pub fn members(fold: impl Fn(&str) + 'static, open: impl Fn(&str) + 'static) -> Members {
    let factory = gtk::SignalListItemFactory::new();
    factory.connect_setup(|_, item| {
        let Some(item) = item.downcast_ref::<gtk::ListItem>() else { return };
        let name = gtk::Label::builder()
            .xalign(0.0)
            .hexpand(true)
            .ellipsize(gtk::pango::EllipsizeMode::End)
            .build();
        explain_cut(&name);
        let row = gtk::Box::builder().spacing(6).margin_start(6).margin_end(6).build();
        row.append(&name);
        row.append(&gtk::Image::builder().css_classes(["quiet"]).build());
        item.set_child(Some(&row));
    });
    factory.connect_bind(|_, item| {
        let Some(item) = item.downcast_ref::<gtk::ListItem>() else { return };
        let row = item.child();
        let (Some(object), Some(name), Some(image)) = (
            item.item().and_downcast::<BoxedAnyObject>(),
            row.as_ref().and_then(WidgetExt::first_child).and_downcast::<gtk::Label>(),
            row.as_ref().and_then(WidgetExt::last_child).and_downcast::<gtk::Image>(),
        ) else {
            return;
        };
        let value = object.borrow::<MemberRow>();
        match &*value {
            MemberRow::Role { role, count, is_folded } => {
                let heading = role.heading(*count);
                name.set_text(&heading);
                name.set_css_classes(&["role", "quiet"]);
                image.set_icon_name(Some(arrow(*is_folded)));
                image.set_visible(true);
                item.set_accessible_label(&heading);
                let state = if *is_folded { gettext("Folded") } else { gettext("Unfolded") };
                item.set_accessible_description(&state);
            }
            MemberRow::Person { member, is_own } => {
                image.set_icon_name(Some("starred-symbolic"));
                image.set_visible(member.is_starred);
                let star = if member.is_starred { gettext("Starred") } else { String::new() };
                item.set_accessible_description(&star);
                name.set_text(&member.nick);
                // A person who is away is gray, so the color also says who can answer.
                let style = if member.is_away {
                    "quiet".to_owned()
                } else {
                    person::style(&member.nick, *is_own)
                };
                name.set_css_classes(&["name", &style]);
                item.set_accessible_label(&if member.is_away {
                    // Translators: A person in the list of members who is away.
                    gettext("{nick}, away").replace("{nick}", &member.nick)
                } else {
                    member.nick.clone()
                });
            }
        }
    });
    let list = List::new(&factory, "members", &gettext("Members"));
    list.view.add_css_class("navigation-sidebar");
    list.view.set_single_click_activate(true);
    list.view.connect_activate(move |view, place| {
        let object = view.model().and_then(|model| model.item(place));
        let Some(object) = object.and_downcast::<BoxedAnyObject>() else { return };
        // The list changes in the call, so the value cannot stay borrowed.
        let row = object.borrow::<MemberRow>().clone();
        match row {
            MemberRow::Role { role, .. } => fold(role.key()),
            MemberRow::Person { member, .. } => open(&member.nick),
        }
    });
    let skeleton = Skeleton::new(skeleton::Kind::Members, &Layout::default());
    Members { view: list.view.clone(), skeleton, list }
}

/// Runs an action after the widget has its new size.
pub fn after_layout(widget: &impl IsA<gtk::Widget>, action: impl FnOnce() + 'static) {
    let action = Cell::new(Some(action));
    let is_second = Cell::new(false);
    widget.add_tick_callback(move |_, _| {
        if !is_second.replace(true) {
            return glib::ControlFlow::Continue;
        }
        if let Some(action) = action.take() {
            action();
        }
        glib::ControlFlow::Break
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn members_stand_below_their_role() {
        let member = |sign: &str, nick: &str| Member {
            nick: nick.into(),
            sign: sign.into(),
            ..Member::default()
        };
        let members = [member("@", "adam"), member("@", "dana"), member("", "erin")];
        let rows = member_rows(&members, "dana", &BTreeSet::new());
        assert!(matches!(&rows[2], MemberRow::Person { is_own: true, .. }));
        assert!(matches!(&rows[1], MemberRow::Person { is_own: false, .. }));
        let rows = rows.into_iter().map(|row| match row {
            MemberRow::Role { role, count, .. } => role.heading(count),
            MemberRow::Person { member, .. } => member.nick,
        });
        assert_eq!(rows.collect::<Vec<_>>(), ["Operators 2", "adam", "dana", "Members 1", "erin"]);
        assert_eq!(member_rows(&[], "dana", &BTreeSet::new()), []);

        let folded = BTreeSet::from(["operators".to_owned()]);
        let rows = member_rows(&members, "dana", &folded);
        let operators = MemberRow::Role { role: Role::Operator, count: 2, is_folded: true };
        assert_eq!((rows.len(), &rows[0]), (3, &operators), "the number stays");
    }
}
