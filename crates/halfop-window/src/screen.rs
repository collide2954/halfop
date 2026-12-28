//! A display for the tests that need one. Nobody sees it.
//!
//! These tests need Xvfb and the fonts of Fedora, so they run in the container of CI:
//! `xvfb-run cargo test -p halfop-window --bin halfop -- --ignored`.

use std::cell::Cell;
use std::process::Command;
use std::rc::Rc;
use std::sync::Once;
use std::time::{Duration, Instant};

use gtk::glib;
use gtk::prelude::*;

const LIMIT: Duration = Duration::from_secs(30);

/// Prepares the library and the style sheet.
pub fn start() {
    static START: Once = Once::new();
    START.call_once(|| {
        adw::init().unwrap();
        crate::load_style();
    });
}

/// Lets a window work until it has drawn some frames.
pub fn frames(window: &impl IsA<gtk::Widget>, count: u32) {
    let left = Rc::new(Cell::new(count));
    let rest = Rc::clone(&left);
    let clock = window.frame_clock().unwrap();
    let handler = clock.connect_after_paint(move |_| rest.set(rest.get().saturating_sub(1)));
    let end = Instant::now() + LIMIT;
    while left.get() > 0 {
        assert!(Instant::now() < end, "the window draws nothing");
        clock.request_phase(gtk::gdk::FrameClockPhase::PAINT);
        glib::MainContext::default().iteration(true);
    }
    clock.disconnect(handler);
}

/// The texts of all labels in a part of the window.
pub fn texts(widget: &gtk::Widget) -> Vec<String> {
    let own = widget.downcast_ref::<gtk::Label>().map(|label| label.text().into());
    let children = std::iter::successors(widget.first_child(), WidgetExt::next_sibling);
    own.into_iter().chain(children.flat_map(|child| texts(&child))).collect()
}

/// Presses keys as a user does, such as `Tab` or `ctrl+b`. The window handles them in one of its next frames.
pub fn press(keys: &[&str]) {
    xdotool(&[&["key"], keys].concat());
}

/// Gives the focus to the visible window.
///
/// `present` cannot do this after a key press. It sends the time of that key with its request, and a display without a
/// window manager ignores a request that is older than the last change of the focus.
pub fn focus_window() {
    xdotool(&["search", "--onlyvisible", "--name", ".", "windowfocus"]);
}

/// Types a text into the part of the window that has the focus.
pub fn type_text(text: &str) {
    xdotool(&["type", text]);
}

pub fn xdotool(arguments: &[&str]) {
    // Without a language, the tool types only ASCII.
    let status = Command::new("xdotool").env("LANG", "C.UTF-8").args(arguments).status();
    assert!(status.unwrap().success(), "{arguments:?}");
}
