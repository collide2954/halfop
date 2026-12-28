//! The forms that export and delete a part of the history. The button always says how many messages this is about.

use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;

use adw::prelude::*;
use gettextrs::{gettext, ngettext};
use gtk::glib;
use halfop_link::{Extent, Format, Request};

use crate::form::{self, Fields, Form};
use crate::model::Place;
use crate::steps;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Deed {
    Export,
    Delete,
}

/// The messages that the user means, by their time.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Span {
    All,
    /// Those of the last days.
    Last(i32),
    /// Those before the last days.
    OlderThan(i32),
    Dates,
}

const SPANS_TO_EXPORT: [Span; 4] = [Span::All, Span::Last(30), Span::Last(365), Span::Dates];
const SPANS_TO_DELETE: [Span; 4] =
    [Span::OlderThan(365), Span::OlderThan(30), Span::All, Span::Dates];

pub struct HistoryForm {
    pub form: Form,
    title: String,
    deed: Deed,
    network: adw::ComboRow,
    chat: adw::ComboRow,
    span: adw::ComboRow,
    dates: [DateRow; 2],
    format: adw::ComboRow,
    /// The network and the name of each chat with messages.
    chats: RefCell<Vec<(String, String)>>,
    /// The part that the background part counts, or has counted.
    extent: RefCell<Extent>,
    /// The messages of this part, and the saved ones of them.
    count: Cell<Option<(u64, u64)>>,
    /// The background part does what the user asked for.
    is_busy: Cell<bool>,
    /// The rows get other values, and the user has nothing to do with it.
    is_filling: Cell<bool>,
    today: glib::DateTime,
    send: Box<dyn Fn(Request)>,
}

impl HistoryForm {
    pub fn new(deed: Deed, today: glib::DateTime, send: impl Fn(Request) + 'static) -> Rc<Self> {
        let network = choice(&gettext("N_etwork"), &[gettext("All Networks")]);
        let chat = choice(&gettext("C_hat"), &[gettext("All Chats")]);
        for row in [&network, &chat] {
            // Some people have hundreds of chats.
            let text = gtk::PropertyExpression::new(
                gtk::StringObject::static_type(),
                None::<gtk::Expression>,
                "string",
            );
            row.set_expression(Some(text));
            row.set_enable_search(true);
            row.set_search_match_mode(gtk::StringFilterMatchMode::Substring);
        }
        let spans: Vec<_> = spans(deed).iter().map(|span| span.name()).collect();
        let span = choice(&gettext("_Time"), &spans);
        let dates = [
            DateRow::new(&gettext("_From"), &today.add_days(-30).unwrap_or_else(|_| today.clone())),
            DateRow::new(&gettext("_Until"), &today),
        ];
        let format =
            choice(&gettext("For_mat"), &[gettext("Text to Read"), gettext("JSON for Programs")]);
        let rows = [
            network.upcast_ref(),
            chat.upcast_ref(),
            span.upcast_ref(),
            dates[0].row.upcast_ref(),
            dates[1].row.upcast_ref(),
        ];
        let mut fields = vec![Fields::new(&rows)];
        if deed == Deed::Export {
            fields.push(Fields::new(&[format.upcast_ref()]));
        }
        let form = Form::new(&fields, "");
        let title = match deed {
            Deed::Export => gettext("Export History"),
            Deed::Delete => {
                form::warn(&form.button);
                gettext("Delete History")
            }
        };
        let form = Rc::new(Self {
            form,
            title,
            deed,
            network,
            chat,
            span,
            dates,
            format,
            chats: RefCell::default(),
            extent: RefCell::default(),
            count: Cell::default(),
            is_busy: Cell::default(),
            is_filling: Cell::default(),
            today,
            send: Box::new(send),
        });
        form.connect();
        form.show_button();
        form
    }

    /// Shows the form in the open settings, or else in a dialog of its own. `left` runs once the user has left it.
    pub fn open(
        &self,
        settings: Option<&adw::PreferencesDialog>,
        window: &adw::ApplicationWindow,
        left: impl FnOnce() + 'static,
    ) {
        self.form.open(&self.title, settings, window, left);
    }

    pub fn leave(&self) {
        steps::leave(&self.form.view);
    }

    fn connect(self: &Rc<Self>) {
        for (row, is_network) in [(&self.network, true), (&self.chat, false), (&self.span, false)] {
            let weak = Rc::downgrade(self);
            row.connect_selected_notify(move |_| {
                let Some(form) = weak.upgrade().filter(|form| !form.is_filling.get()) else {
                    return;
                };
                if is_network {
                    form.fill_chats(None);
                }
                form.change();
            });
        }
        for date in &self.dates {
            let weak = Rc::downgrade(self);
            date.connect_changed(move || {
                if let Some(form) = weak.upgrade() {
                    form.change();
                }
            });
        }
        let weak = Rc::downgrade(self);
        self.form.button.connect_clicked(move |_| {
            if let Some(form) = weak.upgrade() {
                match form.deed {
                    Deed::Export => form.export_to_downloads(),
                    Deed::Delete => form.ask(),
                }
            }
        });
    }

    /// Offers the chats that have messages, and selects the one that the user came from.
    pub fn show_chats(&self, chats: Vec<(String, String)>, place: Option<&Place>) {
        let mut networks: Vec<String> = Vec::new();
        for (network, _) in &chats {
            if !networks.contains(network) {
                networks.push(network.clone());
            }
        }
        self.chats.replace(chats);
        let selected =
            place.and_then(|place| networks.iter().position(|name| *name == place.network));
        self.fill(&self.network, &gettext("All Networks"), &networks, selected);
        self.fill_chats(place.map(|place| place.chat.as_str()));
        self.change();
    }

    /// Fills a row with its first value and these names. `selected` is a place in the names.
    fn fill(&self, row: &adw::ComboRow, first: &str, names: &[String], selected: Option<usize>) {
        self.is_filling.set(true);
        let names: Vec<_> =
            std::iter::once(first).chain(names.iter().map(String::as_str)).collect();
        row.set_model(Some(&gtk::StringList::new(&names)));
        let selected = selected.and_then(|place| u32::try_from(place + 1).ok());
        row.set_selected(selected.unwrap_or(0));
        self.is_filling.set(false);
    }

    fn fill_chats(&self, selected: Option<&str>) {
        let network = selected_name(&self.network);
        let chats = self.chats.borrow();
        let names: Vec<_> = chats
            .iter()
            .filter(|(other, _)| network.as_ref() == Some(other))
            .map(|(_, chat)| chat.clone())
            .collect();
        let selected = selected.and_then(|chat| names.iter().position(|name| name == chat));
        self.fill(&self.chat, &gettext("All Chats"), &names, selected);
        self.chat.set_visible(network.is_some());
    }

    fn span(&self) -> Span {
        spans(self.deed).get(self.span.selected() as usize).copied().unwrap_or(Span::All)
    }

    /// The user means other messages now.
    fn change(&self) {
        let span = self.span();
        for date in &self.dates {
            date.row.set_visible(span == Span::Dates);
        }
        let (start, end) = match span {
            Span::All => (None, None),
            Span::Last(days) => (start_of_day(&self.today, -days), None),
            Span::OlderThan(days) => (None, start_of_day(&self.today, -days)),
            // The last day belongs to it.
            Span::Dates => {
                let [from, until] = &self.dates;
                (start_of_day(&from.date(), 0), start_of_day(&until.date(), 1))
            }
        };
        let wrong = start.zip(end).is_some_and(|(start, end)| start >= end).then(|| {
            (self.dates[1].row.clone().upcast(), gettext("The last day is before the first one"))
        });
        self.form.check(wrong.as_slice());
        self.form.show_problem(None);
        self.count.take();
        let network = selected_name(&self.network);
        let chat = network.as_ref().and_then(|_| selected_name(&self.chat));
        let extent = Extent { network, chat, start, end };
        self.extent.replace(extent.clone());
        self.show_button();
        if wrong.is_none() {
            (self.send)(Request::Count { extent });
        }
    }

    /// Takes the answer of the background part, if the user has not changed the form since then.
    pub fn show_count(&self, extent: &Extent, messages: u64, saved: u64) {
        if *self.extent.borrow() == *extent {
            self.count.set(Some((messages, saved)));
            self.show_button();
        }
    }

    /// The messages that the button is about. A deletion leaves the saved ones alone.
    fn affected(&self) -> Option<u64> {
        let (messages, saved) = self.count.get()?;
        Some(if self.deed == Deed::Delete { messages.saturating_sub(saved) } else { messages })
    }

    fn show_button(&self) {
        let affected = self.affected();
        self.form
            .button
            .set_sensitive(!self.is_busy.get() && affected.is_some_and(|count| count > 0));
        let label = match (self.deed, self.is_busy.get(), affected) {
            (Deed::Export, true, _) => gettext("Exporting…"),
            (Deed::Delete, true, _) => gettext("Deleting…"),
            (_, false, Some(0)) => gettext("No Messages"),
            (Deed::Export, false, Some(count)) => {
                counted("E_xport %d Message", "E_xport %d Messages", count)
            }
            (Deed::Delete, false, Some(count)) => {
                counted("_Delete %d Message…", "_Delete %d Messages…", count)
            }
            // The last number stays for the moment until the next one comes.
            (_, false, None) if self.form.button.label().is_some_and(|label| !label.is_empty()) => {
                return;
            }
            (Deed::Export, false, None) => gettext("E_xport"),
            (Deed::Delete, false, None) => gettext("_Delete…"),
        };
        self.form.button.set_label(&label);
    }

    fn set_busy(&self, is_busy: bool) {
        self.is_busy.set(is_busy);
        for row in [&self.network, &self.chat, &self.span, &self.format] {
            row.set_sensitive(!is_busy);
        }
        for date in &self.dates {
            date.row.set_sensitive(!is_busy);
        }
        self.show_button();
    }

    /// The background part started again, so it no longer does what the user asked for.
    pub fn release(&self) {
        self.set_busy(false);
        self.change();
    }

    pub fn show_problem(&self, text: &str) {
        self.set_busy(false);
        self.form.show_problem(Some(text));
    }

    pub fn is_busy(&self) -> bool {
        self.is_busy.get()
    }

    fn format(&self) -> Format {
        if self.format.selected() == 0 { Format::Text } else { Format::Json }
    }

    fn file_name(&self) -> String {
        let extent = self.extent.borrow();
        let ending = if self.format() == Format::Text { "txt" } else { "json" };
        let name = extent.chat.as_ref().or(extent.network.as_ref());
        let name = name.map_or("Halfop", String::as_str).replace('/', "-");
        let day = self.today.format("%F").unwrap_or_default();
        format!("{name} {day}.{ending}")
    }

    /// Writes into the folder for downloads, as a browser does.
    fn export_to_downloads(&self) {
        let folder = glib::user_special_dir(glib::UserDirectory::Downloads);
        let folder = folder.filter(|folder| folder.is_dir()).unwrap_or_else(glib::home_dir);
        self.export(&free_path(&folder, &self.file_name()));
    }

    pub fn export(&self, path: &Path) {
        let Some(path) = path.to_str() else {
            self.show_problem(&gettext("Halfop does not understand the name of this folder"));
            return;
        };
        self.set_busy(true);
        let (extent, format) = (self.extent.borrow().clone(), self.format());
        (self.send)(Request::Export { extent, format, path: path.to_owned() });
    }

    /// A sentence about the chosen time, for the question.
    fn time(&self) -> String {
        match self.span() {
            Span::OlderThan(365) => gettext("All of them are older than a year."),
            Span::OlderThan(days) => {
                gettext("All of them are older than %d days.").replace("%d", &days.to_string())
            }
            Span::Last(days) => {
                gettext("They are from the last %d days.").replace("%d", &days.to_string())
            }
            Span::Dates => gettext("The first day is {first}, and the last one is {last}.")
                .replace("{first}", &self.dates[0].text())
                .replace("{last}", &self.dates[1].text()),
            Span::All => gettext("The newest ones go too."),
        }
    }

    pub fn ask(self: &Rc<Self>) {
        let (Some(count), Some((_, saved))) = (self.affected(), self.count.get()) else { return };
        let extent = self.extent.borrow().clone();
        let place = match (&extent.network, &extent.chat) {
            (Some(network), Some(chat)) => gettext("They are from {chat} on {network}.")
                .replace("{chat}", chat)
                .replace("{network}", network),
            (Some(network), None) => {
                gettext("They are from all chats on {network}.").replace("{network}", network)
            }
            _ => gettext("They are from all networks."),
        };
        let end = gettext("Only your copies go, and nobody can bring them back.");
        let mut body = format!("{place} {} {end}", self.time());
        if saved > 0 {
            body.push(' ');
            body.push_str(&counted(
                "Your saved message stays.",
                "Your %d saved messages stay.",
                saved,
            ));
        }
        let title = counted("Delete %d Message?", "Delete %d Messages?", count);
        let question = steps::question(&title, &body, None, &gettext("_Delete"));
        let weak = Rc::downgrade(self);
        question.button.connect_clicked(move |button| {
            if let Some(form) = weak.upgrade() {
                form.set_busy(true);
                (form.send)(Request::Erase { extent: extent.clone() });
                steps::leave(button);
            }
        });
        steps::go_on(&self.form.view, &question.page, || {});
    }
}

/// The first name in a folder that no other file has.
fn free_path(folder: &Path, name: &str) -> PathBuf {
    let (stem, ending) = name.rsplit_once('.').unwrap_or((name, ""));
    let others = (2..).map(|number| folder.join(format!("{stem} ({number}).{ending}")));
    let mut paths = std::iter::once(folder.join(name)).chain(others);
    paths.find(|path| !path.exists()).unwrap_or_else(|| folder.join(name))
}

const fn spans(deed: Deed) -> &'static [Span] {
    match deed {
        Deed::Export => &SPANS_TO_EXPORT,
        Deed::Delete => &SPANS_TO_DELETE,
    }
}

impl Span {
    fn name(self) -> String {
        match self {
            Self::All => gettext("All Time"),
            Self::Last(365) => gettext("Last Year"),
            Self::Last(days) => gettext("Last %d Days").replace("%d", &days.to_string()),
            Self::OlderThan(365) => gettext("Older Than a Year"),
            Self::OlderThan(days) => gettext("Older Than %d Days").replace("%d", &days.to_string()),
            Self::Dates => gettext("Choose Days"),
        }
    }
}

fn choice(title: &str, values: &[String]) -> adw::ComboRow {
    let values: Vec<_> = values.iter().map(String::as_str).collect();
    let row = adw::ComboRow::builder().title(title).use_underline(true);
    row.model(&gtk::StringList::new(&values)).build()
}

/// The selected value of a row, or nothing for the first one, which stands for all others.
fn selected_name(row: &adw::ComboRow) -> Option<String> {
    let item = (row.selected() > 0).then(|| row.selected_item())?;
    item.and_downcast::<gtk::StringObject>().map(|text| text.string().to_string())
}

/// The first moment of a day in the zone of `day`, in milliseconds since 1970.
fn start_of_day(day: &glib::DateTime, days: i32) -> Option<i64> {
    let day = day.add_days(days).ok()?;
    let (year, month, date) = day.ymd();
    let start = glib::DateTime::new(&day.timezone(), year, month, date, 0, 0, 0.0).ok()?;
    Some(start.to_unix() * 1000)
}

/// A number of messages. Five or more digits stand in groups, as the international standard writes them.
pub fn counted(one: &str, many: &str, count: u64) -> String {
    let text = count.to_string();
    let mut number = String::with_capacity(text.len() + text.len() / 3);
    for (place, digit) in text.chars().enumerate() {
        if place > 0 && text.len() > 4 && (text.len() - place).is_multiple_of(3) {
            number.push('\u{202f}');
        }
        number.push(digit);
    }
    ngettext(one, many, u32::try_from(count).unwrap_or(u32::MAX)).replace("%d", &number)
}

/// A row with a day, which opens a calendar.
#[derive(Clone)]
struct DateRow {
    row: adw::ActionRow,
    calendar: gtk::Calendar,
    zone: glib::TimeZone,
}

impl DateRow {
    fn new(title: &str, day: &glib::DateTime) -> Self {
        let calendar = gtk::Calendar::new();
        let button = gtk::MenuButton::builder()
            .icon_name("x-office-calendar-symbolic")
            .tooltip_text(gettext("Choose a Day"))
            .valign(gtk::Align::Center)
            .css_classes(["flat"])
            .popover(&gtk::Popover::builder().child(&calendar).build())
            .build();
        button.update_property(&[gtk::accessible::Property::Label(&gettext("Choose a Day"))]);
        let row = adw::ActionRow::builder()
            .title(title)
            .use_underline(true)
            .activatable_widget(&button)
            .visible(false)
            .build();
        row.add_suffix(&button);
        let date = Self { row, calendar, zone: day.timezone() };
        date.calendar.set_date(day);
        date.show();
        let shown = date.clone();
        date.calendar.connect_day_selected(move |_| shown.show());
        date
    }

    fn connect_changed(&self, run: impl Fn() + 'static) {
        self.calendar.connect_day_selected(move |_| run());
    }

    fn date(&self) -> glib::DateTime {
        let date = self.calendar.date();
        let (year, month, day) = date.ymd();
        glib::DateTime::new(&self.zone, year, month, day, 0, 0, 0.0).unwrap_or(date)
    }

    fn text(&self) -> String {
        // Translators: A day in a form, such as "28 December 2026".
        let text = self.date().format(&gettext("%e %B %Y")).unwrap_or_default();
        text.trim().to_owned()
    }

    fn show(&self) {
        self.row.set_subtitle(&self.text());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_export_replaces_no_other_file() {
        let folder = tempfile::tempdir().unwrap();
        let path = |name| free_path(folder.path(), name).file_name().unwrap().to_owned();
        assert_eq!(path("#gtk 2026-12-28.txt"), "#gtk 2026-12-28.txt");
        for name in ["#gtk 2026-12-28.txt", "#gtk 2026-12-28 (2).txt"] {
            std::fs::write(folder.path().join(name), "").unwrap();
        }
        assert_eq!(path("#gtk 2026-12-28.txt"), "#gtk 2026-12-28 (3).txt");
        assert_eq!(path("#gtk 2026-12-28.json"), "#gtk 2026-12-28.json");
    }

    #[test]
    fn a_long_number_has_groups() {
        let text = |count| counted("%d message", "%d messages", count);
        assert_eq!((text(1), text(0)), ("1 message".to_owned(), "0 messages".to_owned()));
        assert_eq!(text(9_999), "9999 messages");
        assert_eq!(text(12_345), "12\u{202f}345 messages");
        assert_eq!(text(10_000_000), "10\u{202f}000\u{202f}000 messages");
    }

    #[test]
    fn a_day_starts_in_the_zone_of_the_user() {
        let berlin = glib::TimeZone::new(Some("Europe/Berlin"));
        let noon = glib::DateTime::new(&berlin, 2026, 3, 30, 12, 0, 0.0).unwrap();
        // The clocks changed the day before, so that day had 23 hours.
        let day = |days| start_of_day(&noon, days).unwrap();
        assert_eq!(day(0), 1_774_821_600_000);
        assert_eq!(day(0) - day(-1), 23 * 60 * 60 * 1000);
        assert_eq!(day(1) - day(0), 24 * 60 * 60 * 1000);
    }
}
