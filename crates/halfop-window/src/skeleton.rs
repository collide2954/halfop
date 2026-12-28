//! Gray shapes in the places of a content that is on its way. Every area that loads has them, so that the real content
//! moves nothing when it comes.

use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

use adw::prelude::*;
use gettextrs::gettext;
use gtk::{cairo, glib};

use crate::lists::Layout;

/// Content that comes sooner than this needs no shapes, which would only flash.
pub const PATIENCE: Duration = Duration::from_millis(200);
/// The part of the text color in a shape, as in a gray field.
const STRENGTH: f64 = 0.1;

/// What the shapes stand for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// The messages of a chat, which stand at the bottom.
    Messages,
    /// Messages from several chats, below the names of these chats.
    Hits,
    /// Channels with a topic.
    Channels,
    /// The networks with their chats.
    Chats,
    /// The people of a channel below their roles.
    Members,
}

/// The sizes of the text, in pixels.
#[derive(Clone, Copy, Debug)]
struct Font {
    /// The height of a line.
    line: f64,
    /// The size of the letters.
    size: f64,
}

/// The place of a shape: the left edge, the middle of its line, and the width.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Shape {
    x: f64,
    middle: f64,
    width: f64,
}

/// The parts of the available width that names and texts have, one after the other. They are always the same ones.
const NAMES: [f64; 7] = [0.55, 0.4, 0.7, 0.5, 0.35, 0.6, 0.45];
const TEXTS: [f64; 9] = [0.52, 0.3, 0.74, 0.41, 0.66, 0.24, 0.58, 0.35, 0.8];
/// How many messages each person writes before the next one.
const TURNS: [usize; 5] = [2, 1, 3, 1, 2];

/// The small text of the style sheet.
const SMALL: f64 = 0.82;
/// A row in a list of the library, and the gap below it.
const ROW: f64 = 36.0;
const GAP: f64 = 2.0;

fn pick(parts: &[f64], place: usize) -> f64 {
    parts[place % parts.len()]
}

/// The columns of a message, as the style sheet has them: the edge, the time, the nick and the text.
fn columns(font: Font, first: f64) -> [f64; 3] {
    let nick = 24.0 + first.mul_add(font.size * SMALL, 12.0);
    [24.0, nick, 7.0f64.mul_add(font.size, nick + 12.0)]
}

/// The messages from the bottom to the top.
fn messages(font: Font, width: f64, height: f64, is_narrow: bool) -> Vec<Shape> {
    let [time, nick, text] = columns(font, 3.0);
    let text = if is_narrow { nick } else { text };
    let pitch = font.line.mul_add(1.1, 2.0);
    let mut shapes = Vec::new();
    let (mut end, mut count) = (height, 0);
    for turn in 0.. {
        let lines = TURNS[turn % TURNS.len()];
        for line in (0..lines).rev() {
            let room = (width - 24.0 - text).max(0.0);
            let part = pick(&TEXTS, count);
            shapes.push(Shape { x: text, middle: end - pitch / 2.0, width: room * part });
            count += 1;
            if line > 0 || is_narrow {
                end -= pitch;
            }
        }
        // The first message of a person has the nick, and the time stands beside it.
        let names = 7.0 * font.size * pick(&NAMES, turn);
        shapes.push(Shape { x: nick, middle: end - pitch / 2.0, width: names });
        let clock = 2.6 * font.size * SMALL;
        shapes.push(Shape { x: time, middle: end - pitch / 2.0, width: clock });
        end -= pitch + 6.0;
        if end < 0.0 {
            break;
        }
    }
    shapes
}

fn hits(font: Font, width: f64, height: f64) -> Vec<Shape> {
    let [date, nick, text] = columns(font, 7.0);
    let pitch = font.line + 12.0;
    let mut shapes = Vec::new();
    let (mut top, mut count) = (0.0, 0);
    for turn in 0.. {
        top += 12.0;
        let name = 9.0 * font.size * pick(&NAMES, turn);
        shapes.push(Shape { x: 24.0, middle: top + pitch / 2.0, width: name });
        top += pitch;
        for _ in 0..TURNS[turn % TURNS.len()] {
            let middle = top + pitch / 2.0;
            shapes.push(Shape { x: date, middle, width: 4.0 * font.size * SMALL });
            shapes.push(Shape { x: nick, middle, width: 7.0 * font.size * pick(&NAMES, count) });
            let room = (width - 24.0 - text).max(0.0);
            shapes.push(Shape { x: text, middle, width: room * pick(&TEXTS, count) });
            top += pitch;
            count += 1;
        }
        if top > height {
            break;
        }
    }
    shapes
}

fn channels(font: Font, width: f64, height: f64) -> Vec<Shape> {
    let pitch = 2.0f64.mul_add(font.line, 2.0 + 12.0);
    let mut shapes = Vec::new();
    let (mut top, mut count) = (6.0, 0);
    let room = 2.0f64.mul_add(-24.0, width).max(0.0);
    while top < height {
        let first = top + 6.0 + font.line / 2.0;
        let second = first + font.line + 2.0;
        shapes.push(Shape {
            x: 24.0,
            middle: first,
            width: 12.0 * font.size * pick(&NAMES, count),
        });
        let number = 2.4 * font.size;
        shapes.push(Shape { x: width - 24.0 - number, middle: first, width: number });
        shapes.push(Shape { x: 24.0, middle: second, width: room * pick(&TEXTS, count) });
        top += pitch + GAP;
        count += 1;
    }
    shapes
}

/// The rows of one of the lists at the sides, with a heading above each group. The list of chats starts with a page.
fn rows(font: Font, height: f64, groups: &[usize], has_page: bool) -> Vec<Shape> {
    let mut shapes = Vec::new();
    let (mut top, mut count) = (6.0, 0);
    if has_page {
        shapes.push(Shape { x: 18.0, middle: top + ROW / 2.0, width: 6.0 * font.size });
        top += ROW + GAP;
    }
    for size in groups.iter().cycle() {
        let heading = 6.0 * font.size * SMALL;
        shapes.push(Shape { x: 18.0, middle: top + ROW / 2.0, width: heading });
        top += ROW + GAP;
        for _ in 0..*size {
            let width = 9.0 * font.size * pick(&NAMES, count);
            shapes.push(Shape { x: 18.0, middle: top + ROW / 2.0, width });
            top += ROW + GAP;
            count += 1;
        }
        if top > height {
            break;
        }
    }
    shapes
}

fn shapes(kind: Kind, font: Font, width: f64, height: f64, is_narrow: bool) -> Vec<Shape> {
    match kind {
        Kind::Messages => messages(font, width, height, is_narrow),
        Kind::Hits => hits(font, width, height),
        Kind::Channels => channels(font, width, height),
        Kind::Chats => rows(font, height, &[6, 4], true),
        Kind::Members => rows(font, height, &[2, 9], false),
    }
}

/// The sizes of the text in a widget, whose style can have a size of its own.
fn font(area: &gtk::DrawingArea) -> Font {
    let layout = area.create_pango_layout(Some("x"));
    let description = area.pango_context().font_description().unwrap_or_default();
    let size = f64::from(description.size()) / f64::from(gtk::pango::SCALE);
    // The desktop can have another number of dots than 96.
    let dots = area.settings().gtk_xft_dpi();
    let dots = if dots > 0 { f64::from(dots) / 1024.0 } else { 96.0 };
    let size = if description.is_size_absolute() { size } else { size * dots / 72.0 };
    Font { line: f64::from(layout.pixel_size().1), size }
}

fn draw(area: &gtk::DrawingArea, context: &cairo::Context, shapes: &[Shape], font: Font) {
    let color = area.color();
    let parts = [color.red(), color.green(), color.blue(), color.alpha()].map(f64::from);
    context.set_source_rgba(parts[0], parts[1], parts[2], parts[3] * STRENGTH);
    let height = (font.size * 0.7).round();
    let round = height / 2.0;
    for Shape { x, middle, width } in shapes {
        let (left, right) = (x + round, x + width.max(height) - round);
        let quarter = std::f64::consts::FRAC_PI_2;
        context.new_sub_path();
        context.arc(right, *middle, round, -quarter, quarter);
        context.arc(left, *middle, round, quarter, 3.0 * quarter);
        context.close_path();
    }
    // A context that fails draws nothing, which is no reason to end Halfop.
    let _ = context.fill();
}

/// The shapes of one area. They appear only if the content takes longer than [`PATIENCE`].
#[derive(Clone, Debug)]
pub struct Skeleton {
    pub area: gtk::DrawingArea,
    /// The content is not there yet.
    is_waiting: Rc<Cell<bool>>,
    /// Counts the contents, so that a pause belongs to only one of them.
    turn: Rc<Cell<u32>>,
}

impl Skeleton {
    /// `layout` says where the nick of a message stands.
    pub fn new(kind: Kind, layout: &Layout) -> Self {
        let area = gtk::DrawingArea::builder()
            .css_classes(["skeleton"])
            .accessible_role(gtk::AccessibleRole::Status)
            .hexpand(true)
            .vexpand(true)
            .visible(false)
            .build();
        area.update_property(&[gtk::accessible::Property::Label(&gettext("Loading"))]);
        area.update_state(&[gtk::accessible::State::Busy(true)]);
        // The user can choose the size of the messages.
        if matches!(kind, Kind::Messages | Kind::Hits) {
            area.add_css_class("talk");
        }
        let layout = layout.clone();
        area.set_draw_func(move |area, context, width, height| {
            let font = font(area);
            let shapes = shapes(kind, font, width.into(), height.into(), layout.is_narrow());
            draw(area, context, &shapes, font);
        });
        Self { area, is_waiting: Rc::default(), turn: Rc::default() }
    }

    /// The page of a stack with these shapes. A stack never shows a page that is not visible itself.
    pub fn page(&self) -> adw::Bin {
        adw::Bin::builder().child(&self.area).build()
    }

    /// Something loads, or is there.
    pub fn follow(&self, is_waiting: bool) {
        if self.is_waiting.replace(is_waiting) == is_waiting {
            return;
        }
        if !is_waiting {
            self.area.set_visible(false);
            return;
        }
        let (area, still) = (self.area.downgrade(), Rc::clone(&self.is_waiting));
        let (turn, last) = (self.turn.get().wrapping_add(1), Rc::clone(&self.turn));
        last.set(turn);
        glib::timeout_add_local_once(PATIENCE, move || {
            if let Some(area) = area.upgrade()
                && still.get()
                && last.get() == turn
            {
                area.set_visible(true);
            }
        });
    }

    /// Shows the shapes without a pause, because the window itself has waited already.
    pub fn show(&self) {
        self.is_waiting.set(true);
        self.area.set_visible(true);
    }
}

/// The columns of the messages in an area, for a comparison with real ones.
#[cfg(test)]
pub fn columns_of(area: &gtk::DrawingArea) -> [f64; 3] {
    columns(font(area), 3.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    const FONT: Font = Font { line: 18.0, size: 14.67 };
    const KINDS: [Kind; 5] =
        [Kind::Messages, Kind::Hits, Kind::Channels, Kind::Chats, Kind::Members];

    #[test]
    fn the_shapes_fill_each_area_and_stay_in_it() {
        for kind in KINDS {
            for (width, height) in [(200.0, 600.0), (360.0, 100.0), (1000.0, 2000.0)] {
                let shapes = shapes(kind, FONT, width, height, width < 400.0);
                let lowest = shapes.iter().map(|shape| shape.middle).fold(0.0, f64::max);
                let highest = shapes.iter().map(|shape| shape.middle).fold(height, f64::min);
                assert!(highest < 60.0 && lowest > height - 60.0, "{kind:?} {highest} {lowest}");
                let has_columns = width > 400.0 || !matches!(kind, Kind::Hits);
                let ends = shapes.iter().map(|shape| shape.x + shape.width);
                assert!(!has_columns || ends.fold(0.0, f64::max) <= width, "{kind:?} {width}");
            }
        }
    }

    #[test]
    fn two_drawings_have_the_same_shapes() {
        for kind in KINDS {
            let draw = || shapes(kind, FONT, 700.0, 500.0, false);
            assert_eq!(draw(), draw());
        }
    }

    #[test]
    fn a_narrow_window_has_the_nick_above_the_text() {
        let [_, nick, text] = columns(FONT, 3.0);
        let wide = shapes(Kind::Messages, FONT, 700.0, 500.0, false);
        assert!(wide.iter().any(|shape| (shape.x - text).abs() < 0.1));
        let narrow = shapes(Kind::Messages, FONT, 360.0, 500.0, true);
        assert!(narrow.iter().all(|shape| shape.x < text));
        let first = narrow.iter().filter(|shape| (shape.x - nick).abs() < 0.1);
        let mut lines: Vec<_> = first.map(|shape| shape.middle).collect();
        lines.dedup();
        let count = narrow.iter().filter(|shape| (shape.x - nick).abs() < 0.1).count();
        assert_eq!(lines.len(), count, "no two shapes share a line in one column");
    }
}
