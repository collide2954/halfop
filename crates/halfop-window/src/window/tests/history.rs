//! The forms that export and delete a part of the history.

use std::path::Path;

use halfop_link::{Extent, Format};

use super::*;
use crate::history::{Deed, HistoryForm};
use crate::rows::Item;

impl Stage {
    /// Opens a form from the settings of a chat, and answers what it asks at the start.
    fn opens_history(&self, deed: Deed, chat: Option<&str>) -> Rc<HistoryForm> {
        let place = chat.map(|chat| Place { network: "Test".to_owned(), chat: chat.to_owned() });
        self.window.open_history(deed, place);
        frames(&self.window.frame, 30);
        assert!(self.asked().contains(&Request::Stored));
        let chats = ["#fedora", "#gtk", "ben"];
        let chats = chats.map(|chat| ("Test".to_owned(), chat.to_owned())).to_vec();
        self.tell(Notice::Stored { chats, bytes: 1_000_000 });
        frames(&self.window.frame, 5);
        self.window.history.borrow().as_ref().unwrap().0.clone()
    }

    /// The part that the form wants to have counted last.
    fn counts(&self) -> Extent {
        let mut last = self.asked().into_iter().filter_map(|request| match request {
            Request::Count { extent } => Some(extent),
            _ => None,
        });
        last.next_back().unwrap()
    }

    fn button(form: &HistoryForm) -> (String, bool) {
        let mut buttons = Vec::<gtk::Button>::new();
        collect(form.dialog.upcast_ref(), &mut buttons);
        let pill = buttons.into_iter().find(|button| button.has_css_class("pill")).unwrap();
        (pill.label().unwrap().replace(['_', '\u{202f}'], ""), pill.is_sensitive())
    }

    fn choices(form: &HistoryForm) -> Vec<adw::ComboRow> {
        let mut rows = Vec::new();
        collect(form.dialog.upcast_ref(), &mut rows);
        rows
    }
}

fn collect<W: IsA<gtk::Widget>>(widget: &gtk::Widget, found: &mut Vec<W>) {
    if let Some(widget) = widget.downcast_ref::<W>() {
        found.push(widget.clone());
    }
    for child in std::iter::successors(widget.first_child(), WidgetExt::next_sibling) {
        collect(&child, found);
    }
}

#[gtk::test]
#[ignore = "needs a display"]
fn the_button_says_how_many_messages_the_form_is_about() {
    let stage = Stage::new();
    let form = stage.opens_history(Deed::Export, Some("#gtk"));
    let gtk = Extent {
        network: Some("Test".to_owned()),
        chat: Some("#gtk".to_owned()),
        ..Extent::default()
    };
    assert_eq!(stage.counts(), gtk);
    assert_eq!(Stage::button(&form), ("Export…".to_owned(), false));
    stage.tell(Notice::Counted { extent: gtk.clone(), messages: 12_345, saved: 2 });
    assert_eq!(Stage::button(&form), ("Export 12345 Messages…".to_owned(), true));

    // All chats of the network, and then all networks.
    let rows = Stage::choices(&form);
    rows[1].set_selected(0);
    assert_eq!(stage.counts(), Extent { chat: None, ..gtk.clone() });
    rows[0].set_selected(0);
    assert_eq!(stage.counts(), Extent::default());
    assert!(!rows[1].is_visible());
    stage.tell(Notice::Counted { extent: gtk, messages: 12_345, saved: 2 });
    assert!(!Stage::button(&form).1, "an answer to an older question");
    stage.tell(Notice::Counted { extent: Extent::default(), messages: 0, saved: 0 });
    assert_eq!(Stage::button(&form), ("No Messages".to_owned(), false));
    rows[2].set_selected(1);
    let last = stage.counts();
    assert!(last.start.is_some() && last.end.is_none(), "{last:?}");
}

#[gtk::test]
#[ignore = "needs a display"]
fn the_last_day_does_not_come_before_the_first_one() {
    let stage = Stage::new();
    let form = stage.opens_history(Deed::Delete, None);
    let older = stage.counts();
    assert!(older.start.is_none() && older.end.is_some(), "{older:?}");
    let rows = Stage::choices(&form);
    rows[2].set_selected(3);
    let days = stage.counts();
    let length = days.end.unwrap() - days.start.unwrap();
    let hours = length / (60 * 60 * 1000);
    assert!((31 * 24 - 1..=31 * 24 + 1).contains(&hours), "both days belong to it, {hours} hours");
    let mut calendars = Vec::<gtk::MenuButton>::new();
    collect(form.dialog.upcast_ref(), &mut calendars);
    calendars.retain(|button| button.icon_name().is_some_and(|icon| icon.contains("calendar")));
    let until = find::<gtk::Calendar>(calendars[1].popover().unwrap().upcast_ref()).unwrap();
    let day = glib::DateTime::from_utc(2020, 1, 1, 0, 0, 0.0).unwrap();
    until.set_date(&day);
    assert_eq!(stage.asked(), [], "there is nothing to count");
    assert!(!Stage::button(&form).1);
    let mut labels = Vec::<gtk::Label>::new();
    collect(form.dialog.upcast_ref(), &mut labels);
    let reason = "The last day is before the first one";
    assert!(labels.iter().any(|label| label.is_visible() && label.text() == reason));
}

#[gtk::test]
#[ignore = "needs a display"]
fn an_export_ends_with_a_file_or_with_a_reason() {
    let stage = Stage::new();
    let form = stage.opens_history(Deed::Export, None);
    let extent = stage.counts();
    stage.tell(Notice::Counted { extent: extent.clone(), messages: 3, saved: 0 });
    let path = "/home/ada/Halfop.txt".to_owned();
    form.export(Path::new(&path));
    let wanted = Request::Export { extent, format: Format::Text, path: path.clone() };
    assert_eq!(stage.asked(), [wanted]);
    assert_eq!(Stage::button(&form), ("Exporting…".to_owned(), false));
    let problem = Some("No space left on device".to_owned());
    stage.tell(Notice::Exported { path: path.clone(), messages: 0, problem });
    assert_eq!(Stage::button(&form), ("Export 3 Messages…".to_owned(), true));
    form.export(Path::new(&path));
    stage.tell(Notice::Exported { path, messages: 3, problem: None });
    frames(&stage.window.frame, 40);
    assert!(stage.window.history.borrow().is_none(), "the form closes");
    let toast =
        find::<gtk::Label>(stage.window.conversation.notices.last_child().as_ref().unwrap());
    assert!(toast.is_some());
}

#[gtk::test]
#[ignore = "needs a display"]
fn a_deletion_empties_the_open_chat() {
    let stage = Stage::new();
    let saved = Line { note: Some(String::new()), ..line(SEEN + 2, Kind::Message) };
    stage.answer(vec![line(SEEN + 1, Kind::Message), saved, line(SEEN + 3, Kind::Message)], false);
    let form = stage.opens_history(Deed::Delete, None);
    Stage::choices(&form)[2].set_selected(2);
    let extent = stage.counts();
    assert_eq!(extent, Extent::default());
    stage.tell(Notice::Counted { extent: extent.clone(), messages: 3, saved: 1 });
    assert_eq!(Stage::button(&form), ("Delete 2 Messages…".to_owned(), true));
    form.ask();
    frames(&stage.window.frame, 30);
    let question = stage.window.frame.visible_dialog();
    let question = question.and_downcast::<adw::AlertDialog>().unwrap();
    assert_eq!(question.heading().unwrap(), "Delete 2 Messages?");
    for part in ["from all networks", "The newest ones go too", "Your saved message stays"] {
        assert!(question.body().contains(part), "{}", question.body());
    }
    let answer = glib::Quark::from_str("delete");
    question.emit_by_name_with_details::<()>("response", answer, &[&"delete"]);
    question.force_close();
    assert_eq!(stage.asked(), [Request::Erase { extent: extent.clone() }]);
    assert_eq!(Stage::button(&form), ("Deleting…".to_owned(), false));

    stage.tell(Notice::Erased { extent, messages: Some(2) });
    frames(&stage.window.frame, 40);
    assert!(stage.window.history.borrow().is_none(), "the form closes");
    let model = stage.window.model.borrow();
    let items = &model.open.as_ref().unwrap().items;
    assert!(matches!(&items[..], [Item::Line(line)] if line.id == SEEN + 2), "{items:?}");
}
