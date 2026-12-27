//! The width of the list of chats, which the user changes at its edge.

use std::ops::RangeInclusive;
use std::rc::Rc;

use adw::prelude::*;
use gtk::{gdk, graphene};

/// The width at the first start, in the unit of the library that grows with the text.
pub const FIRST: f64 = 220.0;
/// What the user can choose.
const CHOICE: RangeInclusive<f64> = 160.0..=400.0;
/// The largest part of the window. A narrower window takes away from the list and gives it back later.
const PART: f64 = 0.4;
/// One press of a key.
pub const STEP: f64 = 20.0;
/// The part of the list that the mouse can take, in pixels.
const EDGE: i32 = 6;

/// Gives the list a width that the user can choose, and returns that width.
pub fn set(split: &adw::NavigationSplitView, width: f64) -> f64 {
    let width = width.clamp(*CHOICE.start(), *CHOICE.end()).round();
    split.set_max_sidebar_width(width);
    split.set_min_sidebar_width(width.min(180.0));
    split.set_sidebar_width_fraction(PART);
    width
}

/// Puts the edge above the list. While the user drags it, the list follows, and `done` gets the width at the end. A
/// double click gives the width of the first start.
pub fn with_edge(
    split: &adw::NavigationSplitView,
    list: &impl IsA<gtk::Widget>,
    done: impl Fn(f64) + 'static,
) -> gtk::Overlay {
    let edge = adw::Bin::builder().width_request(EDGE).halign(gtk::Align::End).build();
    edge.set_cursor(gdk::Cursor::from_name("col-resize", None).as_ref());
    // A narrow window shows the list alone, and it has no edge there.
    split.bind_property("collapsed", &edge, "visible").sync_create().invert_boolean().build();
    let drag = gtk::GestureDrag::new();
    let area = split.downgrade();
    drag.connect_drag_update(move |drag, x, _| {
        let (Some(split), Some(edge), Some((start, _))) =
            (area.upgrade(), drag.widget(), drag.start_point())
        else {
            return;
        };
        // The edge moves with the list, so only its place in the window counts.
        #[expect(clippy::cast_possible_truncation, reason = "a window is not that wide")]
        let point = graphene::Point::new((start + x) as f32, 0.0);
        if let Some(point) = edge.compute_point(&split, &point) {
            let settings = split.settings();
            set(&split, adw::LengthUnit::Sp.from_px(point.x().into(), Some(&settings)));
        }
    });
    let done = Rc::new(done);
    let (area, end) = (split.downgrade(), done.clone());
    drag.connect_drag_end(move |_, x, _| {
        if let Some(split) = area.upgrade().filter(|_| x != 0.0) {
            end(split.max_sidebar_width());
        }
    });
    edge.add_controller(drag);
    let click = gtk::GestureClick::new();
    let area = split.downgrade();
    click.connect_pressed(move |_, count, _, _| {
        if let Some(split) = area.upgrade().filter(|_| count == 2) {
            done(set(&split, FIRST));
        }
    });
    edge.add_controller(click);
    let overlay = gtk::Overlay::builder().child(list).build();
    overlay.add_overlay(&edge);
    overlay
}
