//! The lists of messages and of members.

use std::cell::Cell;

use adw::prelude::*;
use gettextrs::gettext;
use gtk::glib::BoxedAnyObject;
use gtk::{gio, glib};
use halfop_link::{Kind, Member};

use crate::rows::{self, Row};
use crate::{person, text};

/// A list whose rows are values. Only the changed rows are drawn again.
#[derive(Clone, Debug)]
pub struct List {
    pub view: gtk::ListView,
    store: gio::ListStore,
}

impl List {
    fn new(factory: &gtk::SignalListItemFactory, class: &str, label: &str) -> Self {
        let store = gio::ListStore::new::<BoxedAnyObject>();
        let view = gtk::ListView::new(
            Some(gtk::NoSelection::new(Some(store.clone()))),
            Some(factory.clone()),
        );
        view.add_css_class(class);
        view.update_property(&[gtk::accessible::Property::Label(label)]);
        Self { view, store }
    }

    pub fn len(&self) -> u32 {
        self.store.n_items()
    }

    /// Shows the new values, and leaves the rows alone that stay the same.
    pub fn show<T: Clone + PartialEq + 'static>(&self, new: &[T]) {
        let old: Vec<T> = self
            .store
            .iter::<BoxedAnyObject>()
            .flatten()
            .map(|object| object.borrow::<T>().clone())
            .collect();
        let (start, removed, added) = rows::change(&old, new);
        if removed == 0 && added.is_empty() {
            return;
        }
        let added: Vec<_> = added.iter().cloned().map(BoxedAnyObject::new).collect();
        let number = |count: usize| u32::try_from(count).unwrap_or(u32::MAX);
        self.store.splice(number(start), number(removed), &added);
    }
}

fn label(class: &str) -> gtk::Label {
    // The texts of a row share one baseline, although the time is smaller.
    gtk::Label::builder().css_classes([class]).yalign(0.0).valign(gtk::Align::BaselineFill).build()
}

/// The list of messages. `open_people` gets the row of people that the user clicks.
pub fn messages(open_people: impl Fn(i64) + 'static) -> List {
    let factory = gtk::SignalListItemFactory::new();
    let open_people = std::rc::Rc::new(open_people);
    factory.connect_setup(move |_, item| {
        let Some(item) = item.downcast_ref::<gtk::ListItem>() else { return };
        item.set_activatable(false);
        let time = label("time");
        time.add_css_class("quiet");
        time.set_xalign(1.0);
        let nick = label("nick");
        nick.set_xalign(1.0);
        nick.set_ellipsize(gtk::pango::EllipsizeMode::End);
        // The style sheet decides the width, whatever the nick is.
        nick.set_max_width_chars(1);
        let content = label("content");
        content.set_xalign(0.0);
        content.set_hexpand(true);
        content.set_wrap(true);
        content.set_wrap_mode(gtk::pango::WrapMode::WordChar);
        let weak = item.downgrade();
        content.connect_copy_clipboard(move |label| {
            let object = weak.upgrade().and_then(|item| item.item());
            let Some(object) = object.and_downcast::<BoxedAnyObject>() else { return };
            if let (Row::Message { line, .. }, Some((start, end))) =
                (&*object.borrow::<Row>(), label.selection_bounds())
            {
                let number = |letter: i32| usize::try_from(letter).unwrap_or_default();
                label.clipboard().set_text(&text::copy(&line.text, number(start), number(end)));
                glib::signal::signal_stop_emission_by_name(label, "copy-clipboard");
            }
        });
        let row = gtk::Box::new(gtk::Orientation::Horizontal, 12);
        row.append(&time);
        row.append(&nick);
        row.append(&content);
        let click = gtk::GestureClick::new();
        let (weak, open_people) = (item.downgrade(), std::rc::Rc::clone(&open_people));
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
    factory.connect_bind(|_, item| {
        let Some(item) = item.downcast_ref::<gtk::ListItem>() else { return };
        let (Some(object), Some(row)) =
            (item.item().and_downcast::<BoxedAnyObject>(), item.child().and_downcast::<gtk::Box>())
        else {
            return;
        };
        bind(item, &row, &object.borrow());
    });
    List::new(&factory, "messages", &gettext("Messages"))
}

fn bind(item: &gtk::ListItem, row: &gtk::Box, value: &Row) {
    let labels: Vec<gtk::Label> = std::iter::successors(row.first_child(), WidgetExt::next_sibling)
        .filter_map(|child| child.downcast().ok())
        .collect();
    let [time, nick, content] = &labels[..] else { return };
    // The list uses a row again for another value, so everything starts anew.
    nick.set_css_classes(&["nick"]);
    content.set_css_classes(&["content"]);
    row.set_css_classes(&["line"]);
    row.set_tooltip_text(None);
    let is_line = matches!(value, Row::Message { .. });
    content.set_selectable(is_line);
    // Tab goes from the messages to the field. It does not stop at each message.
    content.set_focusable(is_line);
    // The mark is only a line, so its labels are hidden.
    let is_mark = *value == Row::Unread;
    for label in [time, nick, content] {
        label.set_visible(!is_mark);
        label.set_text("");
    }
    let accessible = match value {
        Row::Day(day) => {
            row.set_css_classes(&["day"]);
            content.add_css_class("quiet");
            content.set_text(day);
            day.clone()
        }
        Row::Unread => {
            row.set_css_classes(&["mark"]);
            gettext("New messages")
        }
        Row::Message { time: shown_time, exact_time, nick: shown_nick, line } => {
            time.set_text(shown_time);
            row.set_tooltip_text(Some(exact_time));
            nick.set_text(shown_nick);
            nick.add_css_class(&person::class(&line.nick));
            let markup = text::markup(&line.text);
            match line.kind {
                Kind::Action => content.set_markup(&format!("<i>{markup}</i>")),
                _ => content.set_markup(&markup),
            }
            if line.kind == Kind::Notice {
                content.add_css_class("quiet");
            }
            if line.is_mention {
                row.add_css_class("mention");
            }
            format!("{} {}, {}", line.nick, content.text(), exact_time)
        }
        Row::People { time: shown_time, exact_time, text, .. } => {
            time.set_text(shown_time);
            row.set_tooltip_text(Some(exact_time));
            content.add_css_class("quiet");
            content.set_text(text);
            text.clone()
        }
        Row::Note { time: shown_time, exact_time, text: note, is_problem } => {
            time.set_text(shown_time);
            row.set_tooltip_text(Some(exact_time));
            content.add_css_class(if *is_problem { "error" } else { "quiet" });
            content.set_markup(&text::markup(note));
            content.text().to_string()
        }
    };
    item.set_accessible_label(&accessible);
}

pub fn members() -> List {
    let factory = gtk::SignalListItemFactory::new();
    factory.connect_setup(|_, item| {
        let Some(item) = item.downcast_ref::<gtk::ListItem>() else { return };
        item.set_activatable(false);
        let sign = gtk::Label::builder().css_classes(["sign", "quiet"]).build();
        let nick = gtk::Label::builder()
            .xalign(0.0)
            .hexpand(true)
            .ellipsize(gtk::pango::EllipsizeMode::End)
            .build();
        let row = gtk::Box::new(gtk::Orientation::Horizontal, 3);
        row.append(&sign);
        row.append(&nick);
        item.set_child(Some(&row));
    });
    factory.connect_bind(|_, item| {
        let Some(item) = item.downcast_ref::<gtk::ListItem>() else { return };
        let (Some(object), Some(row)) =
            (item.item().and_downcast::<BoxedAnyObject>(), item.child())
        else {
            return;
        };
        let member = object.borrow::<Member>();
        let (sign, nick) = (row.first_child(), row.last_child());
        if let (Some(sign), Some(nick)) =
            (sign.and_downcast::<gtk::Label>(), nick.and_downcast::<gtk::Label>())
        {
            sign.set_text(&member.sign);
            nick.set_text(&member.nick);
            nick.set_css_classes(if member.is_away { &["quiet"] } else { &[] });
        }
        item.set_accessible_label(&if member.is_away {
            // Translators: A person in the list of members who is away.
            gettext("{nick}, away").replace("{nick}", &member.nick)
        } else {
            member.nick.clone()
        });
    });
    List::new(&factory, "members", &gettext("Members"))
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
