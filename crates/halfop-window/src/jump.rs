//! The list that goes to a chat by a part of its name.

use std::cell::RefCell;
use std::rc::Rc;

use adw::prelude::*;
use gettextrs::{gettext, ngettext};
use gtk::{gdk, glib};
use halfop_link::{Network, State};

use crate::lists;
use crate::model::{Model, Place};
use crate::sidebar::{ChatRow, News};
use crate::suggestions::reveal;

const WIDTH: i32 = 420;
const HEIGHT: i32 = 480;

/// What the user chooses in the list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Found {
    Open(Place),
    Join(Way),
}

/// How well a chat fits to the typed text. The best is first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Fit {
    Whole,
    Start,
    /// The start of a later word, such as `devel` in `#fedora-devel`.
    Word,
    Inside,
}

/// The chats that fit to the text. Each word of it is a part of the chat or of its network.
///
/// Without a text, the chats with a message for the user are first, then the unread ones, and then the last ones that
/// the user had open.
pub fn find(model: &Model, text: &str, last: &[Place]) -> Vec<Place> {
    let text = text.to_lowercase();
    let words: Vec<_> = text.split_whitespace().collect();
    let open = model.open.as_ref().map(|open| &open.place);
    let mut found: Vec<_> = model
        .places()
        .filter(|place| !words.is_empty() || Some(place) != open)
        .enumerate()
        .filter_map(|(index, place)| {
            let fit = words.iter().map(|word| fit(&place, word)).try_fold(Fit::Whole, worst)?;
            let news = model.chat(&place).map_or_default(News::of);
            let age = last.iter().position(|other| *other == place).unwrap_or(usize::MAX);
            let is_page = place.chat.is_empty();
            Some(((fit, news.count == 0, news.unread == 0, age, is_page, index), place))
        })
        .collect();
    found.sort_by_key(|(order, _)| *order);
    found.into_iter().map(|(_, place)| place).collect()
}

/// Channels that the user can join on a network.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Way {
    pub network: String,
    pub channels: Vec<String>,
}

/// The channels that the user can join by this text, for each network. The network of the open chat is first.
///
/// They appear when no chat fits, or when the text has the sign of a channel.
pub fn to_join(model: &Model, text: &str, is_unknown: bool) -> Vec<Way> {
    let channels = channels(text).unwrap_or_else(|| {
        channel(text).filter(|_| is_unknown || has_sign(text)).into_iter().collect()
    });
    let open = model.open.as_ref().map(|open| &open.place.network);
    let is_new = |network: &Network, channel: &String| {
        network.chats.iter().all(|chat| chat.name.to_lowercase() != channel.to_lowercase())
    };
    let online = model.networks.iter().filter(|network| network.state == State::Online);
    let ways = online.map(|network| Way {
        network: network.name.clone(),
        channels: channels.iter().filter(|channel| is_new(network, channel)).cloned().collect(),
    });
    let mut ways: Vec<_> = ways.filter(|way| !way.channels.is_empty()).collect();
    ways.sort_by_key(|way| Some(&way.network) != open);
    ways
}

/// The channels of a pasted list, in which each name has its sign. The answer of a server about a person can have the sign
/// of a role before it.
fn channels(text: &str) -> Option<Vec<String>> {
    let names = text.split(|letter: char| letter.is_whitespace() || letter == ',');
    let names = names.map(|name| name.trim_start_matches(['~', '@', '%', '+']));
    let names: Vec<_> = names.filter(|name| !name.is_empty()).collect();
    if names.len() < 2 || !names.iter().all(|name| has_sign(name) && channel(name).is_some()) {
        return None;
    }
    let mut channels: Vec<String> = Vec::new();
    for name in names {
        if !channels.iter().any(|other| other.to_lowercase() == name.to_lowercase()) {
            channels.push(name.to_owned());
        }
    }
    Some(channels)
}

fn has_sign(text: &str) -> bool {
    text.trim_start().starts_with(['#', '&'])
}

/// The channel that the text names, with or without its sign.
pub fn channel(text: &str) -> Option<String> {
    let name = text.trim();
    let is_name = !name.contains([' ', ',', ':']) && name.chars().any(char::is_alphanumeric);
    is_name.then(|| if has_sign(name) { name.to_owned() } else { format!("#{name}") })
}

fn worst(all: Fit, fit: Option<Fit>) -> Option<Fit> {
    fit.map(|fit| all.max(fit))
}

fn fit(place: &Place, word: &str) -> Option<Fit> {
    let network = place.network.to_lowercase();
    if place.chat.is_empty() {
        return fit_name(&network, word);
    }
    let chat = place.chat.to_lowercase();
    // The user can type the sign of a channel or leave it out.
    let name = chat.trim_start_matches(['#', '&', '+', '!']);
    let by_name = [fit_name(name, word), fit_name(&chat, word)].into_iter().flatten().min();
    by_name.or_else(|| network.contains(word).then_some(Fit::Inside))
}

fn fit_name(name: &str, word: &str) -> Option<Fit> {
    if name == word {
        return Some(Fit::Whole);
    }
    if name.starts_with(word) {
        return Some(Fit::Start);
    }
    let mut places = name.match_indices(word).peekable();
    places.peek()?;
    let is_word = |(index, _): (usize, &str)| {
        name[..index].chars().next_back().is_some_and(|before| !before.is_alphanumeric())
    };
    Some(if places.any(is_word) { Fit::Word } else { Fit::Inside })
}

/// The dialog with the list.
pub struct Jump {
    pub dialog: adw::Dialog,
    entry: gtk::SearchEntry,
    list: gtk::ListBox,
    choices: RefCell<Vec<Found>>,
}

impl Jump {
    /// `search` returns the choices for a text, each with its row. `run` gets the chosen one, and `peek` gets one that
    /// the user wants to see without opening it.
    pub fn new(
        search: impl Fn(&str) -> Vec<(Found, gtk::ListBoxRow)> + 'static,
        run: impl Fn(Found) + 'static,
        peek: impl Fn(Found) + 'static,
    ) -> Rc<Self> {
        let entry = gtk::SearchEntry::builder()
            .placeholder_text(gettext("A chat or a new channel"))
            .search_delay(0)
            .hexpand(true)
            .build();
        let list = gtk::ListBox::builder().css_classes(["navigation-sidebar", "chats"]).build();
        list.update_property(&[gtk::accessible::Property::Label(&gettext("Chats"))]);
        let nothing = gtk::Label::builder()
            .label(gettext("No chat has this name, and no channel can have it"))
            .css_classes(["empty", "quiet"])
            .build();
        list.set_placeholder(Some(&nothing));
        let bar = adw::HeaderBar::builder().title_widget(&entry).build();
        let view = adw::ToolbarView::new();
        view.add_top_bar(&bar);
        view.set_content(Some(
            &gtk::ScrolledWindow::builder()
                .hscrollbar_policy(gtk::PolicyType::Never)
                .child(&list)
                .build(),
        ));
        let dialog = adw::Dialog::builder()
            .title(gettext("Go to a Chat"))
            .content_width(WIDTH)
            .content_height(HEIGHT)
            .child(&view)
            .focus_widget(&entry)
            .build();
        let jump = Rc::new(Self { dialog, entry, list, choices: RefCell::default() });
        jump.connect(search, run);
        jump.connect_keys(peek);
        jump
    }

    fn connect(
        self: &Rc<Self>,
        search: impl Fn(&str) -> Vec<(Found, gtk::ListBoxRow)> + 'static,
        run: impl Fn(Found) + 'static,
    ) {
        let weak = Rc::downgrade(self);
        let show = move |text: &str| {
            let Some(jump) = weak.upgrade() else { return };
            jump.list.remove_all();
            let (choices, rows): (Vec<_>, Vec<_>) = search(text).into_iter().unzip();
            for row in &rows {
                jump.list.append(row);
            }
            jump.choices.replace(choices);
            jump.list.select_row(rows.first());
        };
        show("");
        self.entry.connect_changed(move |entry| show(&entry.text()));

        let weak = Rc::downgrade(self);
        let choose = Rc::new(move |row: Option<&gtk::ListBoxRow>| {
            if let Some(jump) = weak.upgrade() {
                jump.choose(row, &run);
            }
        });
        let chosen = Rc::clone(&choose);
        self.list.connect_row_activated(move |_, row| chosen(Some(row)));
        let list = self.list.clone();
        self.entry.connect_activate(move |_| choose(list.selected_row().as_ref()));
        // The first Escape closes the dialog, whatever the entry has.
        let dialog = self.dialog.clone();
        self.entry.connect_stop_search(move |_| {
            dialog.close();
        });
    }

    /// Closes the list, and passes on the choice of a row.
    fn choose(&self, row: Option<&gtk::ListBoxRow>, run: &impl Fn(Found)) {
        let index = row.and_then(|row| usize::try_from(row.index()).ok());
        let choice = index.and_then(|index| self.choices.borrow().get(index).cloned());
        if let Some(choice) = choice {
            self.dialog.close();
            run(choice);
        }
    }

    /// The arrows move the selection, while the entry keeps the focus. Alt and Enter only peek at the selected chat.
    fn connect_keys(self: &Rc<Self>, peek: impl Fn(Found) + 'static) {
        let keys = gtk::EventControllerKey::new();
        keys.set_propagation_phase(gtk::PropagationPhase::Capture);
        let weak = Rc::downgrade(self);
        keys.connect_key_pressed(move |_, key, _, state| {
            let by = match key {
                gdk::Key::Return | gdk::Key::KP_Enter
                    if state.contains(gdk::ModifierType::ALT_MASK) =>
                {
                    if let Some(jump) = weak.upgrade() {
                        jump.choose(jump.list.selected_row().as_ref(), &peek);
                    }
                    return glib::Propagation::Stop;
                }
                gdk::Key::Down | gdk::Key::KP_Down => 1,
                gdk::Key::Up | gdk::Key::KP_Up => -1,
                _ => return glib::Propagation::Proceed,
            };
            if let Some(jump) = weak.upgrade() {
                let index = jump.list.selected_row().map_or(0, |row| row.index() + by);
                if let Some(row) = jump.list.row_at_index(index) {
                    jump.list.select_row(Some(&row));
                    reveal(&jump.list, &row);
                }
            }
            glib::Propagation::Stop
        });
        self.entry.add_controller(keys);
    }
}

/// The row of a chat in the list, with its network at the right.
pub fn row(model: &Model, place: &Place) -> Option<gtk::ListBoxRow> {
    let (network, chat) = (model.network(&place.network)?, model.chat(place)?);
    Some(ChatRow::for_jump(network, chat).row)
}

/// The row that joins one or more new channels.
pub fn row_to_join(way: &Way) -> gtk::ListBoxRow {
    let text = if let [channel] = way.channels.as_slice() {
        gettext("Join {channel}").replace("{channel}", channel)
    } else {
        let count = way.channels.len();
        let number = u32::try_from(count).unwrap_or(u32::MAX);
        ngettext("Join %d Channel", "Join %d Channels", number).replace("%d", &count.to_string())
    };
    let name = gtk::Label::builder()
        .label(&text)
        .xalign(0.0)
        .hexpand(true)
        .ellipsize(gtk::pango::EllipsizeMode::End)
        .build();
    lists::explain_cut(&name);
    let sign = gtk::Image::from_icon_name("list-add-symbolic");
    sign.add_css_class("quiet");
    let network = gtk::Label::builder().label(&way.network).css_classes(["quiet"]).build();
    let content = gtk::Box::builder().spacing(12).margin_start(6).margin_end(6).build();
    content.append(&sign);
    content.append(&name);
    content.append(&network);
    let row = gtk::ListBoxRow::builder().child(&content).build();
    let spoken = format!("{text}, {}", way.network);
    row.update_property(&[gtk::accessible::Property::Label(&spoken)]);
    row
}

#[cfg(test)]
mod tests {
    use halfop_link::Chat;

    use super::*;

    fn chat(name: &str, unread: u32, mentions: u32) -> Chat {
        Chat {
            name: name.to_owned(),
            is_channel: name.starts_with('#'),
            is_joined: true,
            unread,
            mentions,
            ..Chat::default()
        }
    }

    fn network(name: &str, chats: Vec<Chat>) -> Network {
        Network {
            name: name.to_owned(),
            state: State::Online,
            offline_until: None,
            saves_data: false,
            misses_login: false,
            host: "irc.example.org".to_owned(),
            nick: "ada".to_owned(),
            account: None,
            chats,
        }
    }

    fn model() -> Model {
        let libera = vec![
            chat("", 3, 0),
            chat("#fedora", 0, 0),
            chat("#fedora-devel", 5, 0),
            chat("#gtk", 0, 0),
            chat("#rust", 9, 2),
            chat("defedo", 0, 0),
        ];
        let oftc = vec![chat("", 0, 0), chat("#debian", 0, 0), chat("#gtk", 0, 0)];
        Model {
            networks: vec![network("Libera.Chat", libera), network("OFTC", oftc)],
            ..Model::default()
        }
    }

    fn names(text: &str, last: &[Place]) -> Vec<String> {
        let found = find(&model(), text, last);
        found.into_iter().map(|place| format!("{}{}", place.network, place.chat)).collect()
    }

    #[test]
    fn the_best_name_is_first() {
        assert_eq!(
            names("fedo", &[]),
            ["Libera.Chat#fedora-devel", "Libera.Chat#fedora", "Libera.Chatdefedo"],
            "an unread chat is before another one that fits as well"
        );
        assert_eq!(names("fedora", &[])[0], "Libera.Chat#fedora", "the whole name is the best");
        assert_eq!(names("devel", &[]), ["Libera.Chat#fedora-devel"]);
    }

    #[test]
    fn the_sign_of_a_channel_and_capitals_are_optional() {
        assert_eq!(names("#Rust", &[]), names("rust", &[]));
        assert_eq!(names("#fedo", &[]), ["Libera.Chat#fedora-devel", "Libera.Chat#fedora"]);
    }

    #[test]
    fn a_word_can_name_the_network() {
        assert_eq!(names("gtk oft", &[]), ["OFTC#gtk"]);
        assert_eq!(names("gtk nowhere", &[]), [""; 0]);
        assert_eq!(names("oftc", &[])[0], "OFTC", "the page of the network");
    }

    #[test]
    fn without_a_text_the_most_likely_chat_is_first() {
        let last = [Place { network: "OFTC".to_owned(), chat: "#gtk".to_owned() }];
        let names = names("", &last);
        assert_eq!(
            names[..4],
            ["Libera.Chat#rust", "Libera.Chat#fedora-devel", "OFTC#gtk", "Libera.Chat#fedora"]
        );
        assert_eq!(names[names.len() - 2..], ["Libera.Chat", "OFTC"], "the pages are last");
    }

    #[test]
    fn an_unknown_channel_can_be_joined() {
        let mut model = model();
        let join = |model: &Model, text: &str| -> Vec<String> {
            let is_unknown = find(model, text, &[]).is_empty();
            let ways = to_join(model, text, is_unknown);
            ways.into_iter()
                .map(|way| format!("{}{}", way.network, way.channels.join(",")))
                .collect()
        };
        assert_eq!(join(&model, "python"), ["Libera.Chat#python", "OFTC#python"]);
        assert_eq!(join(&model, "fedo"), [""; 0], "chats fit to it");
        assert_eq!(
            join(&model, "#fedo"),
            ["Libera.Chat#fedo", "OFTC#fedo"],
            "the sign asks for it"
        );
        assert_eq!(join(&model, "#Debian"), ["Libera.Chat#Debian"], "the user is in the other one");
        for text in ["", " ", "#", "two words", "a,b", "a:b"] {
            assert_eq!(join(&model, text), [""; 0], "{text}");
        }
        model.open(Place { network: "OFTC".to_owned(), chat: "#gtk".to_owned() }, None);
        assert_eq!(join(&model, "python")[0], "OFTC#python", "the current network is first");
        model.networks[1].state = State::Offline;
        assert_eq!(join(&model, "python"), ["Libera.Chat#python"]);
    }

    #[test]
    fn a_pasted_list_joins_all_its_new_channels() {
        let model = model();
        let join = |text: &str| -> Vec<String> {
            let ways = to_join(&model, text, true);
            ways.into_iter()
                .map(|way| format!("{}{}", way.network, way.channels.join(",")))
                .collect()
        };
        let expected = ["Libera.Chat#python,#qt", "OFTC#python,#qt"];
        for text in ["#python #qt", "#python,#qt", "@#python\n+#qt\n#Python\n", " #python, #qt "] {
            assert_eq!(join(text), expected, "{text}");
        }
        assert_eq!(join("#python #rust")[0], "Libera.Chat#python", "the user is in the other one");
        for text in ["python #qt", "#python #", "#python # #qt"] {
            assert_eq!(join(text), [""; 0], "{text}");
        }
    }

    #[test]
    fn the_open_chat_is_no_suggestion() {
        let mut model = model();
        let rust = Place { network: "Libera.Chat".to_owned(), chat: "#rust".to_owned() };
        model.open(rust.clone(), None);
        assert!(!find(&model, "", &[]).contains(&rust));
        assert!(find(&model, "rust", &[]).contains(&rust), "the user can still find it");
    }
}
