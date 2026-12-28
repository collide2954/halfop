use std::iter::successors;
use std::time::Duration;

use halfop_link::{Chat, Ignored, Keyword, PersonChange, State};

use super::*;
use crate::screen::{self, frames};

/// An open settings window with all requests that it sends.
struct Stage {
    frame: adw::ApplicationWindow,
    settings: Settings,
    requests: Rc<RefCell<Vec<Request>>>,
}

impl Stage {
    fn new() -> Self {
        Self::with_width(700)
    }

    fn with_width(width: i32) -> Self {
        screen::start();
        let requests = Rc::new(RefCell::default());
        let sent: Rc<RefCell<Vec<Request>>> = Rc::clone(&requests);
        let settings = Settings::new(Handlers {
            send: Box::new(move |request| {
                if request != Request::Stored {
                    sent.borrow_mut().push(request);
                }
            }),
            add_network: Box::new(|| {}),
            pause_shortcuts: Box::new(|_| {}),
            delete_all: Box::new(|| {}),
            history: Box::new(|_, _| {}),
            edit: Box::new(|_| {}),
        });
        let frame =
            adw::ApplicationWindow::builder().default_width(width).default_height(700).build();
        frame.set_content(Some(&gtk::Label::new(None)));
        frame.present();
        settings.open(&frame, &Preferences::default(), &[network()], &[]);
        frames(&frame, 5);
        Self { frame, settings, requests }
    }

    fn row<T: IsA<gtk::Widget>>(&self, title: &str) -> T {
        let open = self.settings.open.borrow();
        let dialog = open.as_ref().unwrap().dialog.upcast_ref::<gtk::Widget>();
        let row = widgets(dialog).into_iter().find(|widget| {
            widget
                .downcast_ref::<adw::PreferencesRow>()
                .is_some_and(|row| row.title().replace('_', "") == title && row.is::<T>())
        });
        row.unwrap_or_else(|| panic!("no row {title}")).downcast().unwrap()
    }

    fn preferences(&self) -> Preferences {
        let requests = self.requests.take();
        let [Request::ChangePreferences { preferences }] = &requests[..] else {
            panic!("{requests:?}")
        };
        preferences.clone()
    }
}

fn widgets(widget: &gtk::Widget) -> Vec<gtk::Widget> {
    let children = successors(widget.first_child(), WidgetExt::next_sibling);
    std::iter::once(widget.clone()).chain(children.flat_map(|child| widgets(&child))).collect()
}

fn network() -> Network {
    let channel = Chat { name: "#gtk".to_owned(), is_channel: true, ..Chat::default() };
    Network {
        name: "Libera.Chat".to_owned(),
        nick: "ada".to_owned(),
        account: None,
        state: State::Online,
        offline_until: None,
        saves_data: false,
        misses_login: false,
        host: "irc.example.org".to_owned(),
        chats: vec![channel],
    }
}

#[gtk::test]
#[ignore = "needs a display"]
fn each_change_goes_to_the_background_part_once() {
    let stage = Stage::new();
    assert_eq!(*stage.requests.borrow(), [], "nothing changes by itself");
    stage.row::<adw::SwitchRow>("Monospace font").set_active(true);
    let mut changed = stage.preferences();
    assert!(changed.messages.monospace);
    stage.row::<adw::ComboRow>("When the window closes").set_selected(1);
    changed.window.when_closed = Some(WhenClosed::StayConnected);
    assert_eq!(stage.preferences(), changed);
    // Another window, or the user in the settings file, changes something.
    changed.connections.start_at_login = false;
    changed.privacy.quit_text = Some("off to lunch".to_owned());
    stage.settings.show(&changed);
    assert!(!stage.row::<adw::SwitchRow>("Start when I log in").is_active());
    assert_eq!(stage.row::<adw::EntryRow>("Message when I leave a network").text(), "off to lunch");
    assert_eq!(*stage.requests.borrow(), [], "the window only follows");
}

#[gtk::test]
#[ignore = "needs a display"]
fn the_search_finds_an_advanced_setting_and_opens_it() {
    let stage = Stage::new();
    let row = stage.row::<adw::ComboRow>("Copy of several messages");
    assert!(!row.is_mapped());
    let dialog = stage.settings.open.borrow().as_ref().unwrap().dialog.clone();
    let all = widgets(dialog.upcast_ref());
    // A row with a choice has a search of its own.
    let entry = all.iter().find_map(|widget| {
        let entry = widget.downcast_ref::<gtk::SearchEntry>()?;
        entry.ancestor(adw::ComboRow::static_type()).is_none().then_some(entry)
    });
    let button = all.iter().find_map(|widget| {
        let button = widget.downcast_ref::<gtk::ToggleButton>()?;
        (button.icon_name().as_deref() == Some("edit-find-symbolic")).then_some(button)
    });
    button.unwrap().set_active(true);
    entry.unwrap().set_text("copy");
    let is_result = |widget: &gtk::Widget| {
        widget.is_mapped()
            && widget
                .downcast_ref::<adw::ActionRow>()
                .is_some_and(|found| found.title() == row.title() && !found.is::<adw::ComboRow>())
    };
    // The search waits for a pause in the typing.
    let find = || widgets(dialog.upcast_ref()).into_iter().find(is_result);
    let result = (0..100).find_map(|_| {
        frames(&stage.frame, 3);
        std::thread::sleep(Duration::from_millis(20));
        find()
    });
    let titles = || {
        let rows = widgets(dialog.upcast_ref()).into_iter().filter(WidgetExt::is_mapped);
        rows.filter_map(|row| row.downcast::<adw::PreferencesRow>().ok())
            .map(|row| row.title().to_string())
            .collect::<Vec<_>>()
    };
    let result = result.unwrap_or_else(|| panic!("the search shows {:?}", titles()));
    let list = result.parent().and_downcast::<gtk::ListBox>().unwrap();
    list.emit_by_name::<()>("row-activated", &[&result]);
    frames(&stage.frame, 30);
    assert!(row.is_mapped(), "the user sees the setting");
    assert!(row.focus_child().is_some() || row.has_focus());
}

#[gtk::test]
#[ignore = "needs a display"]
fn a_removed_keyword_can_come_back() {
    let stage = Stage::new();
    let keyword = Keyword { text: "mesa".to_owned(), ..Keyword::default() };
    let mut preferences = Preferences::default();
    preferences.notifications.keywords = vec![keyword.clone()];
    stage.settings.show(&preferences);
    let row = stage.row::<adw::ActionRow>("mesa");
    assert_eq!(row.subtitle().unwrap(), "Everywhere");
    let remove = widgets(row.upcast_ref())
        .into_iter()
        .find_map(|widget| widget.downcast::<gtk::Button>().ok());
    remove.unwrap().emit_clicked();
    assert_eq!(stage.preferences().notifications.keywords, []);
    frames(&stage.frame, 30);
    let dialog = stage.settings.open.borrow().as_ref().unwrap().dialog.clone();
    let undo = widgets(dialog.upcast_ref()).into_iter().find_map(|widget| {
        let button = widget.downcast::<gtk::Button>().ok()?;
        (button.label().as_deref() == Some("_Undo")).then_some(button)
    });
    undo.unwrap().emit_clicked();
    assert_eq!(stage.preferences().notifications.keywords, [keyword]);
}

#[gtk::test]
#[ignore = "needs a display"]
fn a_chat_follows_the_general_setting_until_the_user_selects_another() {
    let stage = Stage::new();
    stage.settings.close();
    frames(&stage.frame, 30);
    let place = Place { network: "Libera.Chat".to_owned(), chat: "#gtk".to_owned() };
    stage.settings.open_chat(&stage.frame, &Preferences::default(), &place, true);
    frames(&stage.frame, 5);
    let dialog = stage.settings.chat.borrow().as_ref().unwrap().dialog.clone();
    let row = |title: &str| {
        let rows = widgets(dialog.upcast_ref()).into_iter();
        let mut rows = rows.filter_map(|widget| widget.downcast::<adw::ComboRow>().ok());
        rows.find(|row| row.title().replace('_', "") == title).unwrap()
    };
    let first = |row: &adw::ComboRow| {
        row.model().and_downcast::<gtk::StringList>().unwrap().string(0).unwrap()
    };
    let font = row("Monospace font");
    assert_eq!((font.selected(), &*first(&font)), (0, "Default (Off)"));
    let mut preferences = Preferences::default();
    preferences.messages.monospace = true;
    stage.settings.show(&preferences);
    assert_eq!((font.selected(), &*first(&font)), (0, "Default (On)"));
    assert!(stage.requests.borrow().is_empty(), "nobody changed something");

    font.set_selected(2);
    let changed = stage.preferences();
    assert_eq!(changed.chats.len(), 1);
    assert_eq!(changed.chat("Libera.Chat", "#gtk").unwrap().monospace, Some(false));
    assert!(!changed.is_monospace("Libera.Chat", "#gtk"));
    assert!(changed.is_monospace("Libera.Chat", "#rust"));
    font.set_selected(0);
    assert_eq!(stage.preferences().chats, [], "the file has nothing about it any more");
}

#[gtk::test]
#[ignore = "needs a display"]
fn no_choice_is_cut_in_a_narrow_window() {
    let stage = Stage::with_width(370);
    let mut cut = Vec::new();
    let mut look = |dialog: &gtk::Widget| {
        let rows = widgets(dialog).into_iter().filter(WidgetExt::is_mapped);
        for row in rows.filter_map(|widget| widget.downcast::<adw::ComboRow>().ok()) {
            let count = row.model().unwrap().n_items();
            for choice in (0..count).rev() {
                row.set_selected(choice);
                frames(&stage.frame, 3);
                let labels = widgets(row.upcast_ref()).into_iter().filter(WidgetExt::is_mapped);
                let mut labels = labels.filter_map(|widget| widget.downcast::<gtk::Label>().ok());
                if labels.any(|label| label.layout().is_ellipsized()) {
                    cut.push((row.title(), choice));
                }
            }
        }
    };
    let dialog = stage.settings.open.borrow().as_ref().unwrap().dialog.clone();
    let pages = widgets(dialog.upcast_ref()).into_iter();
    // The results of a search are a page too, without a title.
    let pages: Vec<_> = pages
        .filter_map(|widget| widget.downcast::<adw::PreferencesPage>().ok())
        .filter(|page| !page.title().is_empty())
        .collect();
    assert!(pages.len() >= 5, "{} pages", pages.len());
    for page in pages {
        dialog.set_visible_page(&page);
        frames(&stage.frame, 30);
        look(page.upcast_ref());
    }
    stage.settings.close();
    frames(&stage.frame, 30);
    let place = Place { network: "Libera.Chat".to_owned(), chat: "#gtk".to_owned() };
    stage.settings.open_chat(&stage.frame, &Preferences::default(), &place, true);
    frames(&stage.frame, 30);
    look(stage.settings.chat.borrow().as_ref().unwrap().dialog.upcast_ref());
    assert_eq!(cut, []);
}

#[gtk::test]
#[ignore = "needs a display"]
fn an_ignored_person_comes_back_and_can_go_again() {
    let stage = Stage::new();
    let person =
        Ignored { network: "Libera.Chat".to_owned(), name: "troll".to_owned(), is_account: true };
    let group = || {
        let row = stage.row::<adw::ActionRow>("troll");
        row.ancestor(adw::PreferencesGroup::static_type()).unwrap()
    };
    stage.settings.show_ignored(std::slice::from_ref(&person));
    assert!(group().is_visible());
    let row = stage.row::<adw::ActionRow>("troll");
    assert_eq!(row.subtitle().unwrap(), "Libera.Chat");
    let button = |part: &gtk::Widget, label: &str| {
        let button = widgets(part).into_iter().find_map(|widget| {
            let button = widget.downcast::<gtk::Button>().ok()?;
            (button.label().as_deref() == Some(label)).then_some(button)
        });
        button.unwrap()
    };
    let ignore = |is_ignored| Request::ChangePerson {
        network: "Libera.Chat".to_owned(),
        nick: "troll".to_owned(),
        account: Some("troll".to_owned()),
        change: PersonChange::Ignore(is_ignored),
    };
    let group = group();
    button(row.upcast_ref(), "Stop Ignoring").emit_clicked();
    assert_eq!(stage.requests.take(), [ignore(false)]);
    stage.settings.show_ignored(&[]);
    assert!(!group.is_visible());
    frames(&stage.frame, 30);
    let dialog = stage.settings.open.borrow().as_ref().unwrap().dialog.clone();
    button(dialog.upcast_ref(), "_Undo").emit_clicked();
    assert_eq!(stage.requests.take(), [ignore(true)]);
}

#[gtk::test]
#[ignore = "needs a display"]
fn a_form_is_a_page_of_the_settings() {
    let stage = Stage::new();
    let titles = || {
        let dialog = stage.settings.dialog().unwrap();
        let pages = widgets(dialog.upcast_ref()).into_iter().filter(WidgetExt::is_mapped);
        let pages = pages.filter_map(|widget| widget.downcast::<adw::NavigationPage>().ok());
        pages.map(|page| page.title().to_string()).collect::<Vec<_>>()
    };
    let button = |label: &str| {
        let dialog = stage.settings.dialog().unwrap();
        let mut buttons = widgets(dialog.upcast_ref()).into_iter().filter(WidgetExt::is_mapped);
        buttons.find_map(|widget| {
            let button = widget.downcast::<gtk::Button>().ok()?;
            (button.label().as_deref() == Some(label)).then_some(button)
        })
    };
    let turn = |to: &str| {
        frames(&stage.frame, 40);
        assert_eq!(titles().last().map(String::as_str), Some(to));
        assert_eq!(stage.frame.dialogs().n_items(), 1);
    };
    stage.row::<adw::ButtonRow>("Add a Keyword…").emit_by_name::<()>("activated", &[]);
    turn("Add a Keyword");
    let word = stage.row::<adw::EntryRow>("Word or words");
    assert!(word.focus_child().is_some(), "the user can type at once");
    word.set_text("mesa");
    screen::press(&["Tab"]);
    frames(&stage.frame, 10);
    let is_pattern = stage.row::<adw::SwitchRow>("Regular expression");
    screen::press(&["space"]);
    frames(&stage.frame, 10);
    assert!(is_pattern.is_active(), "the keys reach the form");
    button("_Add").unwrap().emit_clicked();
    turn("Settings");
    assert_eq!(stage.preferences().notifications.keywords[0].text, "mesa");

    // The keys of an action. Its row is on another page.
    let row = stage.row::<adw::ActionRow>("Search Messages");
    row.emit_by_name::<()>("activated", &[]);
    turn("Set Shortcut");
    assert!(!button("_Set").unwrap().is_sensitive(), "no key yet");
    screen::press(&["ctrl+shift+y"]);
    turn("Set Shortcut");
    button("_Set").unwrap().emit_clicked();
    turn("Settings");
    assert_eq!(stage.preferences().shortcuts["search"], "Ctrl+Shift+Y");
}

/// A click anywhere on a row does what the row is for. Only the size of the history is no action.
#[gtk::test]
#[ignore = "needs a display"]
fn each_row_reacts_over_its_whole_width() {
    let stage = Stage::new();
    let (network, name) = ("Libera.Chat".to_owned(), "eve".to_owned());
    let person = Ignored { network, name, is_account: false };
    stage.settings.show_ignored(&[person]);
    let dialog = stage.settings.dialog().unwrap();
    let mut count = 0;
    for row in widgets(dialog.upcast_ref()) {
        let Some(row) = row.downcast_ref::<adw::PreferencesRow>() else { continue };
        let has_action = row.is_activatable()
            || row.is::<adw::EntryRow>()
            || row.downcast_ref::<adw::ActionRow>().is_some_and(|row| {
                row.activatable_widget().is_some_and(|widget| widget.is_sensitive())
            });
        assert!(has_action || row.title() == "Space on the disk", "{}", row.title());
        count += 1;
    }
    assert!(count > 40, "only {count} rows");
}

/// The search of the library takes the space key for itself.
#[gtk::test]
#[ignore = "needs a display"]
fn the_space_key_works_beside_the_search() {
    let stage = Stage::new();
    let row = stage.row::<adw::SwitchRow>("Monospace font");
    row.grab_focus();
    for is_on in [true, false] {
        screen::press(&["space"]);
        frames(&stage.frame, 10);
        assert_eq!(row.is_active(), is_on);
    }
    // In a search, it separates two words.
    screen::type_text("nick c");
    frames(&stage.frame, 30);
    let focus = GtkWindowExt::focus(&stage.frame).and_downcast::<gtk::Text>().unwrap();
    assert_eq!((focus.text().as_str(), row.is_active()), ("nick c", false));
}
