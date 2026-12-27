//! A display for the tests that need one. Nobody sees it.
//!
//! These tests need Xvfb and the fonts of Fedora, so they run in the container of CI:
//! `xvfb-run cargo test -p halfop-window --bin halfop -- --ignored`.

use std::cell::Cell;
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
