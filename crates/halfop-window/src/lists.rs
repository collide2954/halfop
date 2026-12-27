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
        nick.set_xalign(0.0);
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
        let line = gtk::Box::builder().spacing(12).css_classes(["line"]).build();
        line.append(&nick);
        line.append(&content);
        line.append(&time);
        // A day, or the start of the new messages.
        let rule = gtk::Box::builder().spacing(12).css_classes(["rule"]).build();
        rule.append(&separator());
        rule.append(&gtk::Label::new(None));
        rule.append(&separator());
        let row = gtk::Box::new(gtk::Orientation::Vertical, 0);
        row.append(&line);
        row.append(&rule);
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

fn separator() -> gtk::Separator {
    gtk::Separator::builder().hexpand(true).valign(gtk::Align::Center).build()
}

fn children<W: IsA<gtk::Widget>>(parent: &gtk::Widget) -> Vec<W> {
    std::iter::successors(parent.first_child(), WidgetExt::next_sibling)
        .filter_map(|child| child.downcast().ok())
        .collect()
}

fn bind(item: &gtk::ListItem, row: &gtk::Box, value: &Row) {
    let (Some(line), Some(rule)) = (row.first_child(), row.last_child()) else { return };
    let is_rule = matches!(value, Row::Day(_) | Row::Unread);
    line.set_visible(!is_rule);
    rule.set_visible(is_rule);
    let accessible = if is_rule { bind_rule(&rule, value) } else { bind_line(&line, value) };
    item.set_accessible_label(&accessible);
}

fn bind_rule(rule: &gtk::Widget, value: &Row) -> String {
    let is_new = *value == Row::Unread;
    rule.set_css_classes(if is_new { &["rule", "new"] } else { &["rule", "quiet"] });
    // The word stands at the end of its line, and a day stands in the middle.
    if let Some(end) = rule.last_child() {
        end.set_visible(!is_new);
    }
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
    let labels = children::<gtk::Label>(line);
    let [nick, content, time] = &labels[..] else { return String::new() };
    // The list uses a row again for another value, so everything starts anew.
    nick.set_css_classes(&["nick"]);
    nick.set_text("");
    content.set_css_classes(&["content"]);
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
            if !shown_nick.is_empty() {
                line.add_css_class("start");
            }
            let markup = text::markup(&message.text);
            match message.kind {
                Kind::Action => content.set_markup(&format!("<i>{markup}</i>")),
                _ => content.set_markup(&markup),
            }
            if message.kind == Kind::Notice {
                content.add_css_class("quiet");
            }
            if message.is_mention {
                line.add_css_class("mention");
            }
            format!("{} {}, {}", message.nick, content.text(), exact_time)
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
            content.set_markup(&text::markup(note));
            content.text().to_string()
        }
        Row::Day(_) | Row::Unread => String::new(),
    }
}

/// A row in the list of members.
#[derive(Clone, Debug, PartialEq, Eq)]
enum MemberRow {
    /// People with one role, and how many they are.
    Role(String),
    Person {
        member: Member,
        is_own: bool,
    },
}

/// The members below the names of their roles. The members come in the order of their roles.
fn member_rows(members: &[Member], own_nick: &str) -> Vec<MemberRow> {
    members
        .chunk_by(|one, two| one.sign == two.sign)
        .flat_map(|group| {
            let role = role(&group[0].sign).replace("{count}", &group.len().to_string());
            std::iter::once(MemberRow::Role(role)).chain(group.iter().map(|member| {
                let is_own = member.nick == own_nick;
                MemberRow::Person { member: member.clone(), is_own }
            }))
        })
        .collect()
}

fn role(sign: &str) -> String {
    match sign {
        // Translators: The roles in a channel, with the number of people who have them.
        "~" => gettext("Owners {count}"),
        "&" => gettext("Admins {count}"),
        "@" => gettext("Operators {count}"),
        "%" => gettext("Halfops {count}"),
        "+" => gettext("Voiced {count}"),
        _ => gettext("Members {count}"),
    }
}

/// The list of the people in a channel.
#[derive(Clone, Debug)]
pub struct Members {
    pub view: gtk::ListView,
    list: List,
}

impl Members {
    pub fn show(&self, members: &[Member], own_nick: &str) {
        self.list.show(&member_rows(members, own_nick));
    }
}

pub fn members() -> Members {
    let factory = gtk::SignalListItemFactory::new();
    factory.connect_setup(|_, item| {
        let Some(item) = item.downcast_ref::<gtk::ListItem>() else { return };
        item.set_activatable(false);
        let name = gtk::Label::builder()
            .xalign(0.0)
            .margin_start(6)
            .margin_end(6)
            .ellipsize(gtk::pango::EllipsizeMode::End)
            .build();
        item.set_child(Some(&name));
    });
    factory.connect_bind(|_, item| {
        let Some(item) = item.downcast_ref::<gtk::ListItem>() else { return };
        let (Some(object), Some(name)) = (
            item.item().and_downcast::<BoxedAnyObject>(),
            item.child().and_downcast::<gtk::Label>(),
        ) else {
            return;
        };
        match &*object.borrow::<MemberRow>() {
            MemberRow::Role(role) => {
                item.set_focusable(false);
                name.set_text(role);
                name.set_css_classes(&["role", "quiet"]);
                item.set_accessible_label(role);
            }
            MemberRow::Person { member, is_own } => {
                item.set_focusable(true);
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
    Members { view: list.view.clone(), list }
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
            is_away: false,
        };
        let members = [member("@", "adam"), member("@", "dana"), member("", "erin")];
        let rows = member_rows(&members, "dana");
        assert!(matches!(&rows[2], MemberRow::Person { is_own: true, .. }));
        assert!(matches!(&rows[1], MemberRow::Person { is_own: false, .. }));
        let rows = rows.into_iter().map(|row| match row {
            MemberRow::Role(role) => role,
            MemberRow::Person { member, .. } => member.nick,
        });
        assert_eq!(rows.collect::<Vec<_>>(), ["Operators 2", "adam", "dana", "Members 1", "erin"]);
        assert_eq!(member_rows(&[], "dana"), []);
    }
}
