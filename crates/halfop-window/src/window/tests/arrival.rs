//! A pasted list of channels.

use halfop_link::Refusal;

use super::*;
use crate::jump::Way;

impl Stage {
    fn arrive(&self, count: u32, refusals: &[(&str, &str)]) {
        let refusal = |&(channel, reason): &(&str, &str)| Refusal {
            channel: channel.to_owned(),
            reason: reason.to_owned(),
        };
        let refusals = refusals.iter().map(refusal).collect();
        self.tell(Notice::Joined { network: "Test".to_owned(), count, refusals });
        frames(&self.window.frame, 5);
    }
}

#[gtk::test]
#[ignore = "needs a display"]
fn a_list_of_channels_is_one_request() {
    let stage = Stage::new();
    stage.requests.try_iter().for_each(drop);
    let network = "Test".to_owned();
    let channels = ["#a", "#b"].map(str::to_owned).to_vec();
    stage.window.join(Way { network: network.clone(), channels: channels.clone() });
    assert_eq!(stage.asked(), [Request::JoinAll { network: network.clone(), channels }]);
    stage.window.join(Way { network: network.clone(), channels: vec!["#a".to_owned()] });
    let channel = "#a".to_owned();
    assert_eq!(stage.asked(), [Request::Join { network, channel, password: None }]);
}

#[gtk::test]
#[ignore = "needs a display"]
fn only_refusals_need_a_dialog() {
    let stage = Stage::new();
    stage.arrive(2, &[]);
    assert!(stage.window.frame.visible_dialog().is_none());
    stage.arrive(1, &[("#ops", "Cannot join channel (+i)"), ("#a&b", "No <such> channel")]);
    let dialog = stage.window.frame.visible_dialog().expect("the refusals");
    let dialog = dialog.downcast::<adw::AlertDialog>().unwrap();
    assert_eq!(dialog.heading().as_deref(), Some("2 Channels Refused You"));
    assert_eq!(dialog.body(), "Halfop joined 1 other channel on Test.");
    let row = find::<adw::ActionRow>(dialog.upcast_ref()).unwrap();
    assert_eq!(
        (row.title().as_str(), row.subtitle().as_deref()),
        ("#ops", Some("Cannot join channel (+i)"))
    );
}
