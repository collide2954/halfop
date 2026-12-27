//! Dragging a chat to another place in the list.

use std::cell::RefCell;
use std::rc::Rc;

use adw::prelude::*;
use gtk::{gdk, glib};

use super::Sidebar;
use super::moves::{Landing, Side};
use crate::lists::pixel;
use crate::model::Place;

/// The line between two rows is as high as their distance.
const LINE: i32 = 2;
/// Between the pointer and the name of the dragged chat.
const DISTANCE: i32 = 12;

/// What the user drags, and where it would land now.
#[derive(Clone, Debug, Default)]
pub struct Drag {
    line: gtk::Separator,
    dragged: Rc<RefCell<Option<Place>>>,
}

impl Sidebar {
    /// Lets the user drag the chats. A line in the overlay shows where one would land.
    pub(super) fn drag_rows(&self, overlay: &gtk::Overlay) {
        let line = &self.drag.line;
        line.add_css_class("landing");
        line.set_valign(gtk::Align::Start);
        line.set_can_target(false);
        line.set_visible(false);
        overlay.add_overlay(line);

        let source = gtk::DragSource::builder().actions(gdk::DragAction::MOVE).build();
        let sidebar = self.clone();
        source.connect_prepare(move |source, x, y| {
            // On a touch screen, the same movement scrolls the list.
            let is_touch = source.device()?.source() == gdk::InputSource::Touchscreen;
            let row = sidebar.row_at(x, y).filter(|_| !is_touch)?;
            let place = sidebar.place_of(&row).filter(|place| !place.chat.is_empty())?;
            let content = gdk::ContentProvider::for_value(&place.chat.to_value());
            sidebar.drag.dragged.replace(Some(place));
            Some(content)
        });
        let sidebar = self.clone();
        source.connect_drag_begin(move |_, drag| {
            // A picture of the row would be hard to read above the other rows, because it has no background.
            let name = sidebar.drag.dragged.borrow().as_ref().map(|place| place.chat.clone());
            let label = gtk::Label::builder().label(name.unwrap_or_default()).build();
            label.add_css_class("dragged");
            gtk::DragIcon::for_drag(drag).set_child(Some(&label));
            // The name stands beside the pointer, so that the line stays visible.
            drag.set_hotspot(-DISTANCE, -DISTANCE);
        });
        let sidebar = self.clone();
        source.connect_drag_end(move |_, _, _| sidebar.end_drag());
        self.view.add_controller(source);

        let target = gtk::DropTarget::new(glib::Type::STRING, gdk::DragAction::MOVE);
        let sidebar = self.clone();
        target.connect_motion(move |_, x, y| {
            let landing = sidebar.landing_at(x, y);
            sidebar.show_landing(landing.as_ref());
            landing.map_or(gdk::DragAction::empty(), |_| gdk::DragAction::MOVE)
        });
        let sidebar = self.clone();
        target.connect_leave(move |_| sidebar.show_landing(None));
        let sidebar = self.clone();
        target.connect_drop(move |_, _, x, y| {
            let landing = sidebar.landing_at(x, y);
            let dragged = sidebar.drag.dragged.borrow().clone();
            sidebar.show_landing(None);
            let Some((place, landing)) = dragged.zip(landing) else { return false };
            (sidebar.land)(&place, &landing);
            true
        });
        self.view.add_controller(target);
    }

    fn end_drag(&self) {
        self.drag.dragged.replace(None);
        self.show_landing(None);
    }

    /// Where the dragged chat lands at a place in the view.
    fn landing_at(&self, x: f64, y: f64) -> Option<Landing> {
        let dragged = self.drag.dragged.borrow().clone()?;
        let row = self.row_at(x, y)?;
        let area = row.compute_bounds(&self.view)?;
        let is_below = y > f64::from(area.y() + area.height() / 2.0);
        let side = if is_below { Side::Below } else { Side::Above };
        (self.can_land)(&dragged, &self.item_of(&row)?, side)
    }

    /// Shows a line between two rows, or marks the row above a part without an order.
    fn show_landing(&self, landing: Option<&Landing>) {
        self.list.drag_unhighlight_row();
        self.drag.line.set_visible(false);
        let (item, side) = match landing {
            Some(Landing::Beside(item, side)) => (item, Some(*side)),
            Some(Landing::Into(item)) => (item, None),
            None => return,
        };
        let rows = self.rows.borrow();
        let row = rows.iter().find(|row| row.item == *item).map(|row| &row.widget);
        let Some((row, side)) = row.map(|row| (row, side)) else { return };
        let Some(side) = side else {
            self.list.drag_highlight_row(row);
            return;
        };
        let Some(area) = row.compute_bounds(&self.view) else { return };
        let edge = match side {
            Side::Above => area.y() - pixels(LINE),
            Side::Below => area.y() + area.height(),
        };
        self.drag.line.set_margin_top(pixel(edge.into()).max(0));
        self.drag.line.set_visible(true);
    }
}

#[expect(clippy::cast_precision_loss, reason = "the height of a line is a small number")]
const fn pixels(value: i32) -> f32 {
    value as f32
}
