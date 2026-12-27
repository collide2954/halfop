//! Tests of the list with pinned, detached and quiet chats.

use halfop_link::{Mute, Preferences, Section};

use super::*;

impl Stage {
    /// The names of the visible rows from top to bottom.
    fn list(&self) -> String {
        frames(&self.window.frame, 5);
        let places = self.window.listed();
        places.iter().map(|place| place.chat.as_str()).collect::<Vec<_>>().join(" ")
    }

    fn arrange(&self, name: &str, section: Section) {
        self.tell(Notice::Chat {
            network: "Test".to_owned(),
            chat: Chat { section, ..chat(name) },
        });
    }

    /// Chooses an entry in the menu of a chat, and returns what the window asks for.
    fn choose(&self, action: &str, name: &str) -> Vec<Request> {
        self.requests.try_iter().for_each(drop);
        let target = ("Test", name).to_variant();
        WidgetExt::activate_action(&self.window.frame, &format!("win.{action}"), Some(&target))
            .unwrap();
        self.requests.try_iter().collect()
    }
}

pub(super) fn button(widget: &gtk::Widget, label: &str) -> Option<gtk::Button> {
    let button = widget.downcast_ref::<gtk::Button>();
    let is_it = button.is_some_and(|button| button.label().is_some_and(|text| text == label));
    let mut children = std::iter::successors(widget.first_child(), WidgetExt::next_sibling);
    button
        .filter(|_| is_it)
        .cloned()
        .or_else(|| children.find_map(|child| self::button(&child, label)))
}

fn arranged(chat: &str, section: Section) -> Vec<Request> {
    vec![Request::Arrange { network: "Test".to_owned(), chat: chat.to_owned(), section }]
}

#[gtk::test]
#[ignore = "needs a display"]
fn the_next_chat_with_news_is_first_one_for_the_user() {
    let stage = Stage::new();
    let news = |name: &str, unread, mentions, section| Notice::Chat {
        network: "Test".to_owned(),
        chat: Chat { unread, mentions, section, ..chat(name) },
    };
    stage.tell(news("#gtk", 3, 0, Section::Network));
    stage.tell(news("#rust", 5, 0, Section::Detached));
    stage.tell(news("#bugs", 2, 1, Section::Network));
    frames(&stage.window.frame, 5);
    let open = || stage.window.place_in(Pane::Chat).unwrap().chat;
    let next = || WidgetExt::activate_action(&stage.window.frame, "win.next-unread", None).unwrap();
    next();
    assert_eq!(open(), "#bugs", "somebody mentions the user there");
    stage.tell(news("#bugs", 0, 0, Section::Network));
    next();
    assert_eq!(open(), "#gtk");
    stage.tell(news("#gtk", 0, 0, Section::Network));
    // A detached channel has news only with a mention.
    next();
    assert_eq!(open(), "#gtk", "nothing is new");
    stage.window.fold(|memory| &mut memory.folded_networks, "Test");
    stage.tell(news("#bugs", 1, 0, Section::Network));
    next();
    assert_eq!(open(), "#bugs", "also in a folded network");
}

#[gtk::test]
#[ignore = "needs a display"]
fn the_user_changes_the_size_of_the_messages() {
    let stage = Stage::new();
    let size = || {
        let requests = stage.asked();
        requests.into_iter().rev().find_map(|request| match request {
            Request::ChangePreferences { preferences } => Some(preferences),
            _ => None,
        })
    };
    let press = |action: &str| {
        WidgetExt::activate_action(&stage.window.frame, &format!("win.{action}"), None).unwrap();
    };
    press("larger-text");
    assert_eq!(size(), None, "nobody could keep it yet");
    stage.tell(Notice::Preferences { preferences: Preferences::default() });
    let height = || {
        frames(&stage.window.frame, 5);
        find::<gtk::TextView>(stage.window.conversation.column.upcast_ref()).unwrap().height()
    };
    let usual = height();
    for (action, expected) in
        [("larger-text", 110), ("larger-text", 125), ("smaller-text", 110), ("usual-text", 100)]
    {
        press(action);
        let preferences = size().unwrap();
        assert_eq!(preferences.messages.text_size, expected);
        stage.tell(Notice::Preferences { preferences });
        assert_eq!(height() > usual, expected > 100, "{expected}");
    }
    press("usual-text");
    assert_eq!(size(), None, "it is already so");
}

#[gtk::test]
#[ignore = "needs a display"]
fn the_keys_follow_the_list() {
    let stage = Stage::new();
    stage.arrange("#rust", Section::Detached);
    stage.arrange("#gtk", Section::Pinned { place: 0 });
    assert_eq!(stage.list(), "#gtk  #fedora");
    let open = || stage.window.place_in(Pane::Chat).unwrap().chat;
    let order = [(-1, ""), (-1, "#gtk"), (-1, "#gtk"), (1, ""), (1, "#fedora"), (1, "#fedora")];
    for (by, name) in order {
        stage.window.step_pane(by);
        assert_eq!(open(), name);
    }
    stage.window.fold(|memory| &mut memory.open_detached, "Test");
    stage.window.show_chats();
    assert_eq!(stage.list(), "#gtk  #fedora #rust");
    stage.window.step_pane(1);
    assert_eq!(open(), "#rust");
    assert!(stage.memory().open_detached.contains("Test"), "the next window has them open too");
}

#[gtk::test]
#[ignore = "needs a display"]
fn the_focus_goes_with_a_chat_that_gets_a_pin() {
    let stage = Stage::new();
    stage.window.sidebar.focus();
    stage.arrange("#fedora", Section::Pinned { place: 0 });
    let focus = stage.window.card.view.root().and_then(|root| root.focus());
    let row = focus.and_then(|focus| focus.downcast::<gtk::ListBoxRow>().ok()).unwrap();
    assert!(row.is_selected());
    assert_eq!(row.index(), 1, "only the row for mentions stands above it");
}

#[gtk::test]
#[ignore = "needs a display"]
fn the_menu_arranges_a_chat() {
    let stage = Stage::new();
    assert_eq!(stage.choose("pin-chat", "#gtk"), arranged("#gtk", Section::Pinned { place: 0 }));
    stage.arrange("#gtk", Section::Pinned { place: 0 });
    let last = Section::Pinned { place: 1 };
    assert_eq!(stage.choose("pin-chat", "#fedora"), arranged("#fedora", last), "a new pin is last");
    assert_eq!(stage.choose("unpin-chat", "#gtk"), arranged("#gtk", Section::Network));
    assert_eq!(stage.choose("detach-chat", "#gtk"), arranged("#gtk", Section::Detached));
    frames(&stage.window.frame, 5);
    button(stage.window.conversation.notices.upcast_ref(), "_Undo").unwrap().emit_clicked();
    let requests: Vec<_> = stage.requests.try_iter().collect();
    assert_eq!(requests, arranged("#gtk", Section::Network), "the toast has a way back");
}

#[gtk::test]
#[ignore = "needs a display"]
fn a_quiet_chat_keeps_its_end_when_the_mentions_change() {
    let stage = Stage::new();
    let mute = |until, has_mentions| Some(Mute { until, has_mentions });
    let asked =
        |mute| vec![Request::Mute { network: "Test".to_owned(), chat: "#gtk".to_owned(), mute }];
    let quiet = Chat { mute: mute(Some(5000), false), ..chat("#gtk") };
    stage.tell(Notice::Chat { network: "Test".to_owned(), chat: quiet });
    assert_eq!(stage.choose("mute-mentions", "#gtk"), asked(mute(Some(5000), true)));
    assert_eq!(stage.choose("allow-mentions", "#gtk"), asked(mute(Some(5000), false)));
    assert_eq!(stage.choose("unmute-chat", "#gtk"), asked(None));
}

#[gtk::test]
#[ignore = "needs a display"]
fn everything_is_read_until_the_user_takes_it_back() {
    let stage = Stage::new();
    let run = |action: &str| {
        stage.requests.try_iter().for_each(drop);
        WidgetExt::activate_action(&stage.window.frame, &format!("win.{action}"), None).unwrap();
        stage.requests.try_iter().collect::<Vec<_>>()
    };
    assert_eq!(run("mark-all-as-read"), [], "nothing is unread");
    let network = || "Test".to_owned();
    for (name, seen) in [("#gtk", 40), ("beth", 50)] {
        let chat = Chat { unread: 3, seen, ..chat(name) };
        stage.tell(Notice::Chat { network: network(), chat });
    }
    assert_eq!(run("mark-all-as-read"), [Request::SeeAll { network: None }]);
    frames(&stage.window.frame, 5);
    button(stage.window.conversation.notices.upcast_ref(), "_Undo").unwrap().emit_clicked();
    let back = [("#gtk", 41), ("beth", 51)].map(|(name, line)| Request::Unsee {
        network: network(),
        chat: name.to_owned(),
        line,
    });
    assert_eq!(stage.requests.try_iter().collect::<Vec<_>>(), back);
}

#[gtk::test]
#[ignore = "needs a display"]
fn a_number_opens_a_pin_and_the_keys_move_the_open_chat() {
    let stage = Stage::new();
    stage.arrange("#gtk", Section::Pinned { place: 0 });
    stage.arrange("beth", Section::Pinned { place: 1 });
    let open = |number: u32| {
        let number = number.to_variant();
        WidgetExt::activate_action(&stage.window.frame, "win.open-pin", Some(&number)).unwrap();
        stage.window.place_in(Pane::Chat).unwrap().chat
    };
    assert_eq!(open(3), "#fedora", "no pin has this number");
    assert_eq!(open(2), "beth");
    assert_eq!(open(1), "#gtk");
    stage.requests.try_iter().for_each(drop);
    WidgetExt::activate_action(&stage.window.frame, "win.move-chat-up", None).unwrap();
    WidgetExt::activate_action(&stage.window.frame, "win.move-chat-down", None).unwrap();
    let requests: Vec<_> = stage.requests.try_iter().collect();
    assert_eq!(requests, arranged("#gtk", Section::Pinned { place: 1 }), "nothing is above it");
}

#[gtk::test]
#[ignore = "needs a display"]
fn the_list_keeps_the_width_that_the_user_chooses() {
    let stage = Stage::new();
    let split = &stage.window.split;
    let width = || {
        frames(&stage.window.frame, 5);
        split.sidebar().unwrap().width()
    };
    assert_eq!(width(), 220);
    let run = |action| WidgetExt::activate_action(&stage.window.frame, action, None).unwrap();
    run("win.wider-list");
    assert_eq!(width(), 240);
    for _ in 0..20 {
        run("win.wider-list");
    }
    let space = stage.window.frame.width() * 2 / 5;
    assert_eq!(width(), space, "the chat needs its part of the window");
    assert_eq!(stage.window.memory.borrow().list_width, Some(400.0));
    for _ in 0..20 {
        run("win.narrower-list");
    }
    assert_eq!(width(), 160, "a name needs its space");
}
