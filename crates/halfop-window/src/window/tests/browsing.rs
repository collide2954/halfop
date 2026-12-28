//! Tests of the list with all channels of a network.

use halfop_link::{ListedChannel, NetworkSettings};

use super::*;
use crate::channels::Channels;

fn listed(name: &str, members: u32, topic: &str) -> ListedChannel {
    ListedChannel { name: name.to_owned(), members, topic: topic.to_owned() }
}

impl Stage {
    fn dialog(&self) -> Rc<Channels> {
        self.window.channels.borrow().clone().unwrap()
    }

    fn send_list(&self, channels: Vec<ListedChannel>) {
        self.tell(Notice::Channels { network: "Test".to_owned(), is_first: true, channels });
    }

    fn list_state(&self, time: Option<i64>, is_loading: bool, problem: Option<&str>) {
        let problem = problem.map(str::to_owned);
        self.tell(Notice::ListState {
            network: "Test".to_owned(),
            time,
            is_loading,
            is_metered: false,
            problem,
        });
        frames(&self.window.frame, 5);
    }

    /// Opens the list, which has these channels already.
    fn browse(&self, channels: Vec<ListedChannel>) {
        self.requests.try_iter().for_each(drop);
        self.tell(Notice::ShowChannels { network: "Test".to_owned(), search: String::new() });
        let request = Request::Channels { network: "Test".to_owned(), is_new: false };
        assert_eq!(self.asked(), [request]);
        self.send_list(channels);
        self.list_state(Some(5), false, None);
    }
}

fn some() -> Vec<ListedChannel> {
    vec![
        listed("#small", 3, ""),
        listed("#Fedora", 412, "Fedora Linux users"),
        listed("#linux", 2_412, "General talk"),
    ]
}

#[gtk::test]
#[ignore = "needs a display"]
fn enter_joins_the_best_channel() {
    let stage = Stage::new();
    stage.browse(some());
    let dialog = stage.dialog();
    assert_eq!(dialog.names(), ["#linux", "#Fedora", "#small"]);
    dialog.search_for("fedora linux");
    assert_eq!(dialog.names(), ["#Fedora"]);
    dialog.search_for("linux");
    assert_eq!(dialog.names(), ["#linux", "#Fedora"]);
    dialog.press_enter();
    let request =
        Request::Join { network: "Test".to_owned(), channel: "#linux".to_owned(), password: None };
    assert_eq!(stage.asked(), [request]);
    stage.wait("the end of the dialog", |window| window.channels.borrow().is_none());
}

#[gtk::test]
#[ignore = "needs a display"]
fn a_channel_of_the_user_only_opens() {
    let stage = Stage::new();
    stage.browse(vec![listed("#GTK", 90, ""), listed("#fedora", 80, "")]);
    stage.dialog().press_enter();
    assert!(!stage.asked().iter().any(|request| matches!(request, Request::Join { .. })));
    assert_eq!(stage.window.place_in(Pane::Chat).unwrap().chat, "#gtk");
}

#[gtk::test]
#[ignore = "needs a display"]
fn a_visible_list_stays_until_the_next_one_is_complete() {
    let stage = Stage::new();
    stage.browse(some());
    let dialog = stage.dialog();
    stage.list_state(Some(5), true, None);
    stage.send_list(vec![listed("#new", 5, "")]);
    assert_eq!(dialog.names().len(), 3, "half a list");
    stage.list_state(Some(9), false, None);
    assert_eq!(dialog.names(), ["#new"]);
    stage.list_state(Some(9), true, None);
    let list = find::<gtk::ListView>(dialog.dialog.upcast_ref()).unwrap();
    frames(&stage.window.frame, 5);
    let top = || list.compute_bounds(&dialog.dialog).unwrap().y();
    let before = top();
    stage.list_state(Some(9), false, Some("Please wait"));
    frames(&stage.window.frame, 40);
    assert_eq!(dialog.names(), ["#new"], "a refusal takes nothing away");
    assert!((top() - before).abs() < 1.0, "the reason moves no channel");
}

#[gtk::test]
#[ignore = "needs a display"]
fn an_unknown_channel_can_be_joined_from_the_empty_list() {
    let stage = Stage::new();
    stage.browse(some());
    let dialog = stage.dialog();
    dialog.search_for("halfop");
    assert_eq!(dialog.names(), [""; 0]);
    let button = list::button(dialog.dialog.upcast_ref(), "Join #halfop").unwrap();
    button.emit_clicked();
    let request =
        Request::Join { network: "Test".to_owned(), channel: "#halfop".to_owned(), password: None };
    assert_eq!(stage.asked(), [request]);
}

#[gtk::test]
#[ignore = "needs a display"]
fn the_first_network_without_a_channel_opens_its_list() {
    for channels in [Vec::new(), vec!["#gtk".to_owned()]] {
        let stage = Stage::new();
        let network = |state| Network {
            name: "New".to_owned(),
            host: "irc.example.org".to_owned(),
            nick: "ada".to_owned(),
            account: None,
            state,
            offline_until: None,
            saves_data: false,
            misses_login: false,
            chats: vec![chat("")],
        };
        let is_empty = channels.is_empty();
        let settings = NetworkSettings {
            name: "New".to_owned(),
            host: "irc.example.org".to_owned(),
            port: 6697,
            tls: true,
            nick: "ada".to_owned(),
            second_nick: None,
            real_name: None,
            account: None,
            channels,
            connect: true,
        };
        stage.window.add_first(Request::AddNetwork { settings, password: None });
        stage.tell(Notice::Network { network: network(State::Connecting) });
        assert!(stage.window.channels.borrow().is_none(), "the server cannot send a list yet");
        stage.tell(Notice::Network { network: network(State::Online) });
        assert_eq!(stage.window.channels.borrow().is_some(), is_empty);
        stage.window.channels.take();
        stage.tell(Notice::Network { network: network(State::Online) });
        assert!(stage.window.channels.borrow().is_none(), "the list opens only once");
    }
}
