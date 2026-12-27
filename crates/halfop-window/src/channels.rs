//! The dialog with all channels of a network, which the user can search and join.

use std::cell::{Cell, RefCell};
use std::cmp::Reverse;
use std::ops::RangeInclusive;
use std::rc::Rc;

use adw::prelude::*;
use gettextrs::{gettext, ngettext};
use gtk::glib::BoxedAnyObject;
use gtk::{gdk, gio, glib};
use halfop_link::ListedChannel;

use crate::{announce, jump, lists};

const WIDTH: i32 = 560;
const HEIGHT: i32 = 640;

const LOADING: &str = "loading";
const FOUND: &str = "found";
const NOTHING: &str = "nothing";
const PROBLEM: &str = "problem";
const METERED: &str = "metered";

/// A channel with the texts that a search reads.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Entry {
    channel: ListedChannel,
    name: String,
    topic: String,
    is_joined: bool,
}

/// What the user searches for. All words have to fit.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Filter {
    words: Vec<String>,
    members: RangeInclusive<u32>,
}

impl Filter {
    fn read(text: &str) -> Self {
        let mut filter = Self { words: Vec::new(), members: 0..=u32::MAX };
        for word in text.to_lowercase().split_whitespace() {
            let number = |sign| word.strip_prefix(sign).and_then(|word| word.parse::<u32>().ok());
            let (least, most) = (*filter.members.start(), *filter.members.end());
            if let Some(number) = number('>') {
                filter.members = least.max(number.saturating_add(1))..=most;
            } else if let Some(number) = number('<') {
                filter.members = least..=most.min(number.saturating_sub(1));
            } else if !matches!(word, ">" | "<") {
                filter.words.push(word.to_owned());
            }
        }
        filter
    }

    /// Whether the channel fits, and whether its topic was necessary for that.
    fn fits(&self, entry: &Entry) -> Option<bool> {
        let is_in_name = |word: &&String| entry.name.contains(word.as_str());
        let mut others = self.words.iter().filter(|word| !is_in_name(word)).peekable();
        let needs_topic = others.peek().is_some();
        let fits = self.members.contains(&entry.channel.members)
            && others.all(|word| entry.topic.contains(word.as_str()));
        fits.then_some(needs_topic)
    }
}

/// The places of the channels that fit. Those with a fitting name come first, and larger ones before smaller ones.
fn find(entries: &[Rc<Entry>], filter: &Filter) -> Vec<usize> {
    let fits = |(index, entry): (usize, &Rc<Entry>)| Some((filter.fits(entry)?, index));
    let mut found: Vec<_> = entries.iter().enumerate().filter_map(fits).collect();
    // The entries have their order already.
    found.sort_by_key(|(needs_topic, _)| *needs_topic);
    found.into_iter().map(|(_, index)| index).collect()
}

/// The channel that the user can mean. A limit for the members names none.
fn channel(text: &str) -> Option<String> {
    let is_name = Filter::read(text).members == (0..=u32::MAX);
    is_name.then(|| jump::channel(text)).flatten()
}

/// How long ago the list came.
fn age(seconds: i64) -> String {
    let (minutes, hours) = (seconds.max(0) / 60, seconds.max(0) / 3600);
    let number = |count: i64| u32::try_from(count).unwrap_or(u32::MAX);
    if minutes == 0 {
        gettext("from now")
    } else if hours == 0 {
        ngettext("from %d minute ago", "from %d minutes ago", number(minutes))
            .replace("%d", &minutes.to_string())
    } else if hours < 48 {
        ngettext("from %d hour ago", "from %d hours ago", number(hours))
            .replace("%d", &hours.to_string())
    } else {
        ngettext("from %d day ago", "from %d days ago", number(hours / 24))
            .replace("%d", &(hours / 24).to_string())
    }
}

fn count(channels: usize) -> String {
    let number = u32::try_from(channels).unwrap_or(u32::MAX);
    ngettext("%d channel", "%d channels", number).replace("%d", &channels.to_string())
}

/// A button in the middle of a page.
fn pill(label: &str) -> gtk::Button {
    let button = gtk::Button::builder()
        .label(label)
        .use_underline(true)
        .css_classes(["pill"])
        .halign(gtk::Align::Center)
        .build();
    button.set_can_shrink(true);
    button
}

/// What the dialog does with the rest of the window.
pub struct Handlers {
    /// Joins a channel, or opens it if the user is there already.
    pub open: Box<dyn Fn(&str)>,
    /// Asks the server for a new list.
    pub load: Box<dyn Fn()>,
}

pub struct Channels {
    pub dialog: adw::Dialog,
    pub network: String,
    title: adw::WindowTitle,
    entry: gtk::SearchEntry,
    reload: gtk::Button,
    /// Moves in the place of the button while a list is on its way.
    spinner: adw::Spinner,
    is_loading: Cell<bool>,
    /// The list waits for the word of the user.
    is_metered: Cell<bool>,
    banner: adw::Banner,
    pages: gtk::Stack,
    progress: adw::StatusPage,
    nothing: adw::StatusPage,
    join: gtk::Button,
    problem: adw::StatusPage,
    list: gtk::ListView,
    selection: gtk::SingleSelection,
    store: gio::ListStore,
    /// The channels of the visible list, larger ones first.
    entries: RefCell<Vec<Rc<Entry>>>,
    /// The same channels for the list. A search only selects from them, because a new one for each letter takes too long.
    objects: RefCell<Vec<BoxedAnyObject>>,
    /// The parts of a list that is not complete.
    parts: RefCell<Vec<ListedChannel>>,
    /// When the visible list came from the server.
    time: Cell<Option<i64>>,
    handlers: Handlers,
}

impl Channels {
    pub fn new(network: &str, handlers: Handlers) -> Rc<Self> {
        let title = adw::WindowTitle::new(
            &gettext("Channels of {network}").replace("{network}", network),
            "",
        );
        let reload = gtk::Button::builder()
            .icon_name("view-refresh-symbolic")
            .tooltip_text(gettext("Load a New List"))
            .build();
        reload.update_property(&[gtk::accessible::Property::Label(&gettext("Load a New List"))]);
        let spinner = adw::Spinner::builder().margin_start(6).margin_end(6).build();
        let bar = adw::HeaderBar::builder().title_widget(&title).build();
        bar.pack_start(&reload);
        bar.pack_start(&spinner);
        let entry = gtk::SearchEntry::builder()
            .placeholder_text(gettext("Name or topic, or >100 for members"))
            .search_delay(0)
            .hexpand(true)
            .margin_start(12)
            .margin_end(12)
            .margin_bottom(6)
            .build();
        let banner = adw::Banner::new("");

        let store = gio::ListStore::new::<BoxedAnyObject>();
        let selection = gtk::SingleSelection::new(Some(store.clone()));
        let list = gtk::ListView::builder()
            .model(&selection)
            .factory(&factory())
            .single_click_activate(true)
            .css_classes(["navigation-sidebar", "chats", "channels"])
            .build();
        list.update_property(&[gtk::accessible::Property::Label(&gettext("Channels"))]);
        let found = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .child(&list)
            .build();
        let progress = adw::StatusPage::builder().title(gettext("Loading the List")).build();
        progress.set_paintable(Some(&adw::SpinnerPaintable::new(Some(&progress))));
        let join = pill("");
        join.set_use_underline(false);
        let nothing =
            adw::StatusPage::builder().title(gettext("No Channels Found")).child(&join).build();
        nothing.set_icon_name(Some("system-search-symbolic"));
        let again = pill(&gettext("_Try Again"));
        let problem = adw::StatusPage::builder().title(gettext("No List")).child(&again).build();
        problem.set_icon_name(Some("network-offline-symbolic"));
        let load = pill(&gettext("_Load the List"));
        let metered = adw::StatusPage::builder()
            .title(gettext("Load the List?"))
            .description(gettext(
                "This connection is metered, and the list of a large network can have a few megabytes.",
            ))
            .child(&load)
            .build();
        metered.set_icon_name(Some("network-server-symbolic"));
        let pages = gtk::Stack::builder().vexpand(true).build();
        for (page, name) in
            [(&progress, LOADING), (&nothing, NOTHING), (&problem, PROBLEM), (&metered, METERED)]
        {
            pages.add_named(page, Some(name));
        }
        pages.add_named(&found, Some(FOUND));
        pages.set_visible_child_name(LOADING);

        let view = adw::ToolbarView::builder().content(&pages).build();
        view.add_top_bar(&bar);
        view.add_top_bar(&entry);
        view.add_top_bar(&banner);
        let dialog = adw::Dialog::builder()
            .title(gettext("Channels"))
            .content_width(WIDTH)
            .content_height(HEIGHT)
            .child(&view)
            .focus_widget(&entry)
            .build();
        let channels = Rc::new(Self {
            dialog,
            network: network.to_owned(),
            title,
            entry,
            reload,
            spinner,
            is_loading: Cell::new(true),
            is_metered: Cell::default(),
            banner,
            pages,
            progress,
            nothing,
            join,
            problem,
            list,
            selection,
            store,
            entries: RefCell::default(),
            objects: RefCell::default(),
            parts: RefCell::default(),
            time: Cell::default(),
            handlers,
        });
        channels.show_loading(true);
        channels.connect(&[again, load]);
        channels
    }

    fn connect(self: &Rc<Self>, loads: &[gtk::Button]) {
        for button in loads.iter().chain([&self.reload]) {
            let weak = Rc::downgrade(self);
            button.connect_clicked(move |_| {
                if let Some(channels) = weak.upgrade() {
                    channels.show_loading(true);
                    channels.show_page();
                    (channels.handlers.load)();
                    channels.entry.grab_focus();
                }
            });
        }
        let weak = Rc::downgrade(self);
        self.entry.connect_changed(move |_| {
            if let Some(channels) = weak.upgrade() {
                channels.search();
            }
        });
        let weak = Rc::downgrade(self);
        self.list.connect_activate(move |_, position| {
            if let Some(channels) = weak.upgrade() {
                channels.choose(position);
            }
        });
        let weak = Rc::downgrade(self);
        self.entry.connect_activate(move |_| {
            if let Some(channels) = weak.upgrade() {
                channels.choose(channels.selection.selected());
            }
        });
        let weak = Rc::downgrade(self);
        self.join.connect_clicked(move |_| {
            if let Some(channels) = weak.upgrade()
                && let Some(name) = channel(&channels.entry.text())
            {
                channels.open(&name);
            }
        });
        // The first Escape closes the dialog, whatever the entry has.
        let dialog = self.dialog.clone();
        self.entry.connect_stop_search(move |_| {
            dialog.close();
        });
        // The arrows move the selection, while the entry keeps the focus.
        let keys = gtk::EventControllerKey::new();
        keys.set_propagation_phase(gtk::PropagationPhase::Capture);
        let weak = Rc::downgrade(self);
        keys.connect_key_pressed(move |_, key, _, _| {
            let by = match key {
                gdk::Key::Down | gdk::Key::KP_Down => 1,
                gdk::Key::Up | gdk::Key::KP_Up => -1,
                _ => return glib::Propagation::Proceed,
            };
            if let Some(channels) = weak.upgrade() {
                channels.step(by);
            }
            glib::Propagation::Stop
        });
        self.entry.add_controller(keys);
    }

    pub fn search_for(&self, text: &str) {
        self.entry.set_text(text);
        self.entry.set_position(-1);
    }

    fn step(&self, by: i32) {
        let last = self.store.n_items().saturating_sub(1);
        let next = self.selection.selected().min(last).saturating_add_signed(by).min(last);
        if self.store.n_items() > 0 {
            self.list.scroll_to(next, gtk::ListScrollFlags::SELECT, None);
        }
    }

    fn choose(&self, position: u32) {
        let object = self.store.item(position).and_downcast::<BoxedAnyObject>();
        let name = object.map(|object| object.borrow::<Rc<Entry>>().channel.name.clone());
        if let Some(name) = name {
            self.open(&name);
        }
    }

    fn open(&self, name: &str) {
        self.dialog.close();
        (self.handlers.open)(name);
    }

    /// Takes a part of a list. The visible list stays until the new one is complete, so nothing moves below the pointer.
    pub fn add(&self, is_first: bool, channels: Vec<ListedChannel>) {
        let mut parts = self.parts.borrow_mut();
        if is_first {
            parts.clear();
        }
        parts.extend(channels);
        self.progress.set_description(Some(&count(parts.len())));
    }

    /// Shows how the list stands, at this time in seconds since 1970. `is_joined` knows the channels of the user.
    pub fn show(
        &self,
        time: Option<i64>,
        is_loading: bool,
        is_metered: bool,
        problem: Option<&str>,
        now: i64,
        is_joined: impl Fn(&str) -> bool,
    ) {
        let parts = self.parts.take();
        // A list on its way to the first window goes on with these parts.
        if is_loading && time.is_none() {
            self.parts.replace(parts);
        } else if !parts.is_empty() || (time.is_some() && self.time.get() != time) {
            let entry = |channel: ListedChannel| {
                Rc::new(Entry {
                    name: channel.name.to_lowercase(),
                    topic: channel.topic.to_lowercase(),
                    is_joined: is_joined(&channel.name),
                    channel,
                })
            };
            let mut entries: Vec<_> = parts.into_iter().map(entry).collect();
            entries.sort_by(|one, other| {
                let key = |entry: &Rc<Entry>| Reverse(entry.channel.members);
                key(one).cmp(&key(other)).then_with(|| one.name.cmp(&other.name))
            });
            self.objects.replace(entries.iter().cloned().map(BoxedAnyObject::new).collect());
            self.entries.replace(entries);
            self.search();
        }
        self.time.set(time);
        self.is_metered.set(is_metered);
        self.show_loading(is_loading);
        let has_list = self.has_list();
        let text = problem.unwrap_or_default();
        self.problem.set_description(Some(&glib::markup_escape_text(text)));
        self.banner.set_title(&glib::markup_escape_text(text));
        self.banner.set_revealed(has_list && problem.is_some());
        if !is_loading && has_list {
            let channels = count(self.entries.borrow().len());
            let age = time.map_or_else(|| gettext("incomplete"), |time| age(now - time));
            self.title.set_subtitle(&format!("{channels}, {age}"));
        }
        self.show_page();
        if let Some(problem) = problem {
            announce::announce(&self.dialog, problem, gtk::AccessibleAnnouncementPriority::Medium);
        }
    }

    fn has_list(&self) -> bool {
        self.time.get().is_some() || !self.entries.borrow().is_empty()
    }

    fn show_loading(&self, is_loading: bool) {
        self.is_loading.set(is_loading);
        self.reload.set_visible(!is_loading);
        // The page below says the same while there is no list.
        let has_list = self.has_list();
        self.spinner.set_visible(is_loading && has_list);
        if is_loading {
            let text = if has_list { gettext("Loading a new list…") } else { String::new() };
            self.title.set_subtitle(&text);
        }
    }

    fn show_page(&self) {
        let page = if !self.has_list() {
            match (self.is_loading.get(), self.is_metered.get()) {
                (true, _) => LOADING,
                (false, true) => METERED,
                (false, false) => PROBLEM,
            }
        } else if self.store.n_items() == 0 {
            NOTHING
        } else {
            FOUND
        };
        self.pages.set_visible_child_name(page);
    }

    fn search(&self) {
        let text = self.entry.text();
        let found = find(&self.entries.borrow(), &Filter::read(&text));
        let all = self.objects.borrow();
        let objects: Vec<_> =
            found.into_iter().filter_map(|index| all.get(index).cloned()).collect();
        self.store.splice(0, self.store.n_items(), &objects);
        if !objects.is_empty() {
            self.list.scroll_to(0, gtk::ListScrollFlags::SELECT, None);
        }
        // The server can hide a channel from the list.
        let channel = channel(&text);
        self.join.set_visible(channel.is_some());
        if let Some(channel) = channel {
            self.join.set_label(&gettext("Join {channel}").replace("{channel}", &channel));
            self.nothing.set_description(Some(&gettext("Some channels are not in the list.")));
        } else {
            self.nothing.set_description(None);
        }
        self.show_page();
    }
}

#[cfg(test)]
impl Channels {
    /// The names of the visible channels from top to bottom.
    pub fn names(&self) -> Vec<String> {
        let entries = self.store.iter::<BoxedAnyObject>().map(Result::unwrap);
        entries.map(|entry| entry.borrow::<Rc<Entry>>().channel.name.clone()).collect()
    }

    pub fn press_enter(&self) {
        self.entry.emit_by_name::<()>("activate", &[]);
    }
}

fn factory() -> gtk::SignalListItemFactory {
    let factory = gtk::SignalListItemFactory::new();
    factory.connect_bind(|_, item| {
        let Some(item) = item.downcast_ref::<gtk::ListItem>() else { return };
        let Some(object) = item.item().and_downcast::<BoxedAnyObject>() else { return };
        let entry = object.borrow::<Rc<Entry>>();
        item.set_child(Some(&row(&entry)));
        item.set_accessible_label(&spoken(&entry));
    });
    factory.connect_unbind(|_, item| {
        if let Some(item) = item.downcast_ref::<gtk::ListItem>() {
            item.set_child(None::<&gtk::Widget>);
        }
    });
    factory
}

fn members(entry: &Entry) -> String {
    let number = entry.channel.members;
    ngettext("%d member", "%d members", number).replace("%d", &number.to_string())
}

/// What a screen reader says about a channel.
fn spoken(entry: &Entry) -> String {
    let mut parts = vec![entry.channel.name.clone(), members(entry)];
    if entry.is_joined {
        parts.push(gettext("Joined"));
    }
    if !entry.channel.topic.is_empty() {
        parts.push(entry.channel.topic.clone());
    }
    parts.join(", ")
}

fn row(entry: &Entry) -> gtk::Box {
    let ListedChannel { name, members: number, topic } = &entry.channel;
    let first = gtk::Box::builder().spacing(12).build();
    let name = gtk::Label::builder()
        .label(name)
        .xalign(0.0)
        .hexpand(true)
        .ellipsize(gtk::pango::EllipsizeMode::End)
        .css_classes(["name"])
        .build();
    lists::explain_cut(&name);
    first.append(&name);
    if entry.is_joined {
        let label = gtk::Label::builder().label(gettext("Joined")).css_classes(["quiet"]).build();
        first.append(&label);
    }
    let number = gtk::Label::builder()
        .label(number.to_string())
        .tooltip_text(members(entry))
        .css_classes(["quiet", "numeric"])
        .build();
    first.append(&number);
    // With the margin of the list, the text starts at the edge of the search.
    let row = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(2)
        .margin_start(6)
        .margin_end(6)
        .margin_top(6)
        .margin_bottom(6)
        .build();
    row.append(&first);
    if !topic.is_empty() {
        let topic = gtk::Label::builder()
            .label(topic)
            .xalign(0.0)
            .wrap(true)
            .wrap_mode(gtk::pango::WrapMode::WordChar)
            .lines(2)
            .ellipsize(gtk::pango::EllipsizeMode::End)
            .css_classes(["quiet"])
            .build();
        lists::explain_cut(&topic);
        row.append(&topic);
    }
    row
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entries() -> Vec<Rc<Entry>> {
        [
            ("#linux", 2_412, "General Linux talk"),
            ("#python", 1_201, "Ask about Python | https://docs.python.org"),
            ("#Fedora", 412, "Fedora Linux users"),
            ("#fedora-devel", 215, "Development of Fedora"),
            ("#tiny", 3, ""),
        ]
        .map(|(name, members, topic)| {
            Rc::new(Entry {
                channel: ListedChannel { name: name.to_owned(), members, topic: topic.to_owned() },
                name: name.to_lowercase(),
                topic: topic.to_lowercase(),
                is_joined: false,
            })
        })
        .to_vec()
    }

    fn names(text: &str) -> Vec<String> {
        let entries = entries();
        let found = find(&entries, &Filter::read(text));
        found.into_iter().map(|index| entries[index].channel.name.clone()).collect()
    }

    #[test]
    fn a_name_comes_before_a_topic() {
        assert_eq!(names("linux"), ["#linux", "#Fedora"]);
        assert_eq!(names("FEDORA"), ["#Fedora", "#fedora-devel"]);
        assert_eq!(names("#fedora"), ["#Fedora", "#fedora-devel"]);
        assert_eq!(names("fedora users"), ["#Fedora"], "one word in the name, one in the topic");
        assert_eq!(names("").len(), 5);
        assert_eq!(names("gtk"), [""; 0]);
    }

    #[test]
    fn signs_limit_the_number_of_members() {
        assert_eq!(names(">412"), ["#linux", "#python"]);
        assert_eq!(names(">200 <412"), ["#fedora-devel"]);
        assert_eq!(names("fedora >300"), ["#Fedora"]);
        assert_eq!(names("<4"), ["#tiny"]);
        assert_eq!(names(">").len(), 5, "the user still types the number");
        assert_eq!(names("<0"), [""; 0]);
        assert_eq!(names(">99999999999"), [""; 0], "no number, and no channel has this text");
    }

    #[test]
    fn an_age_has_one_unit() {
        for (seconds, text) in [
            (-5, "from now"),
            (59, "from now"),
            (60, "from 1 minute ago"),
            (3_599, "from 59 minutes ago"),
            (3_600, "from 1 hour ago"),
            (47 * 3_600, "from 47 hours ago"),
            (48 * 3_600, "from 2 days ago"),
        ] {
            assert_eq!(age(seconds), text);
        }
    }

    #[test]
    fn a_screen_reader_hears_all_of_a_row() {
        let entry = Entry { is_joined: true, ..Entry::clone(&entries()[2]) };
        assert_eq!(spoken(&entry), "#Fedora, 412 members, Joined, Fedora Linux users");
        assert_eq!(spoken(&entries()[4]), "#tiny, 3 members");
    }
}
