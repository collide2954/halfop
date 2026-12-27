//! The card with a chat that stays unread. It stands above the open chat, or above the list in a narrow window.

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use adw::prelude::*;
use gettextrs::gettext;
use gtk::{gdk, glib};
use halfop_link::Chat;

use crate::conversation::Conversation;
use crate::lists;
use crate::model::Place;
use crate::rows::Rows;

/// The width of the card, if there is enough space for it.
const WIDTH: i32 = 440;
/// The space between the card and the edges of the chat below it. It also leaves a place for a click outside.
const SPACE: i32 = 12;
/// The time in which the card appears, in milliseconds.
const TIME: u32 = 120;

/// What the user does with the buttons of the card, and with a click beside it.
pub struct Handlers {
    pub open: Box<dyn Fn()>,
    pub mark_as_read: Box<dyn Fn()>,
    pub close: Rc<dyn Fn()>,
}

pub struct Card {
    /// The chats with the card above them.
    pub view: gtk::Overlay,
    pub conversation: Rc<Conversation>,
    pub rows: RefCell<Rows>,
    chats: adw::NavigationSplitView,
    list: adw::ToolbarView,
    chat: adw::ToolbarView,
    /// The card with its movement.
    layer: gtk::Revealer,
    /// Makes the chat below the card darker, and takes the clicks beside the card.
    shade: gtk::Revealer,
    content: adw::ToolbarView,
    back: gtk::Button,
    name: gtk::Label,
    network: gtk::Label,
    read: gtk::Button,
    is_open: Cell<bool>,
}

impl Card {
    /// `list` and `chat` are the pages of `chats`.
    pub fn new(
        chats: &adw::NavigationSplitView,
        [list, chat]: [&adw::ToolbarView; 2],
        conversation: Rc<Conversation>,
        handlers: Handlers,
    ) -> Rc<Self> {
        let Handlers { open, mark_as_read, close } = handlers;
        let label = |class: &str| {
            let label = gtk::Label::builder()
                .ellipsize(gtk::pango::EllipsizeMode::End)
                .css_classes([class])
                .build();
            lists::explain_cut(&label);
            label
        };
        let (name, network) = (label("name"), label("quiet"));
        let title = gtk::Box::builder().spacing(6).margin_start(18).build();
        title.append(&name);
        title.append(&network);
        // A narrow window has no place beside the card.
        let back = gtk::Button::builder()
            .icon_name("go-previous-symbolic")
            .tooltip_text(gettext("Back (Escape)"))
            .visible(false)
            .build();
        back.update_property(&[gtk::accessible::Property::Label(&gettext("Back"))]);
        let press = Rc::clone(&close);
        back.connect_clicked(move |_| press());
        let read = gtk::Button::with_mnemonic(&gettext("_Mark as Read"));
        read.connect_clicked(move |_| mark_as_read());
        // Translators: A button that opens the chat of the card in the window.
        let enter = gtk::Button::with_mnemonic(&gettext("_Open"));
        enter.connect_clicked(move |_| open());
        let bar = adw::HeaderBar::builder()
            .show_title(false)
            .show_start_title_buttons(false)
            .show_end_title_buttons(false)
            .build();
        bar.pack_start(&back);
        bar.pack_start(&title);
        bar.pack_end(&enter);
        bar.pack_end(&read);
        let card = adw::ToolbarView::builder()
            .content(&conversation.column)
            .overflow(gtk::Overflow::Hidden)
            .accessible_role(gtk::AccessibleRole::Dialog)
            .build();
        card.add_top_bar(&bar);

        let revealer = |child: &gtk::Widget| {
            gtk::Revealer::builder()
                .child(child)
                .transition_type(gtk::RevealerTransitionType::Crossfade)
                .transition_duration(TIME)
                .can_target(false)
                .build()
        };
        let layer = revealer(card.upcast_ref());
        let area = adw::Bin::builder().css_classes(["shade"]).build();
        let click = gtk::GestureClick::builder().button(0).build();
        let press = Rc::clone(&close);
        click.connect_pressed(move |click, _, _, _| {
            click.set_state(gtk::EventSequenceState::Claimed);
            press();
        });
        area.add_controller(click);
        let shade = revealer(area.upcast_ref());
        let view = gtk::Overlay::builder().child(chats).build();
        view.add_overlay(&shade);
        view.add_overlay(&layer);
        arrange(&view, &layer, chats, chat);
        let card = Rc::new(Self {
            view,
            conversation,
            rows: RefCell::default(),
            chats: chats.clone(),
            list: list.clone(),
            chat: chat.clone(),
            layer,
            shade,
            content: card,
            back,
            name,
            network,
            read,
            is_open: Cell::default(),
        });
        card.fit();
        card.close_from_outside(close);
        let weak = Rc::downgrade(&card);
        chats.connect_collapsed_notify(move |_| {
            if let Some(card) = weak.upgrade() {
                card.fit();
            }
        });
        card
    }

    /// The card has a frame beside the list, and a button instead where it covers everything. The keyboard does not
    /// reach what is below it.
    fn fit(&self) {
        let is_narrow = self.chats.is_collapsed();
        self.back.set_visible(is_narrow);
        // There is only enough space for one name.
        self.network.set_visible(!is_narrow);
        self.content.set_css_classes(if is_narrow {
            &["background"]
        } else {
            &["background", "frame", "peek"]
        });
        self.chat.set_can_focus(!self.is_open());
        self.list.set_can_focus(!self.is_open() || !is_narrow);
    }

    /// `Escape` and a click in the list close the card. With `Alt`, the click moves it to another chat.
    fn close_from_outside(self: &Rc<Self>, close: Rc<dyn Fn()>) {
        let is_open = |weak: &Weak<Self>| weak.upgrade().is_some_and(|card| card.is_open());
        let click = gtk::GestureClick::builder()
            .button(gdk::BUTTON_PRIMARY)
            .propagation_phase(gtk::PropagationPhase::Capture)
            .build();
        let (weak, press) = (Rc::downgrade(self), Rc::clone(&close));
        click.connect_pressed(move |click, _, _, _| {
            let has_alt = click.current_event_state().contains(gdk::ModifierType::ALT_MASK);
            if !has_alt && is_open(&weak) {
                press();
            }
        });
        self.list.add_controller(click);
        let weak = Rc::downgrade(self);
        let action = gtk::CallbackAction::new(move |_, _| {
            let is_open = is_open(&weak);
            if is_open {
                close();
            }
            glib::Propagation::from(is_open)
        });
        let keys = gtk::ShortcutController::new();
        keys.add_shortcut(gtk::Shortcut::new(
            gtk::ShortcutTrigger::parse_string("Escape"),
            Some(action),
        ));
        self.view.add_controller(keys);
    }

    /// Shows the name of a chat, and only the button that it needs.
    pub fn show_chat(&self, place: &Place, chat: Option<&Chat>) {
        self.name.set_text(&place.chat);
        self.network.set_text(&place.network);
        let is_unread = chat.is_some_and(|chat| chat.unread > 0);
        if !is_unread && self.read.has_focus() {
            self.conversation.field.focus();
        }
        self.read.set_visible(is_unread);
        // Translators: The name of the card that shows a chat for a moment.
        let title = gettext("Peek at {chat}").replace("{chat}", &place.chat);
        let card: &gtk::Widget = self.content.upcast_ref();
        card.update_property(&[gtk::accessible::Property::Label(&title)]);
    }

    /// Says to a screen reader which chat the card shows now, because the focus does not move.
    pub fn announce(&self, text: &str) {
        let card: &gtk::Widget = self.content.upcast_ref();
        card.announce(text, gtk::AccessibleAnnouncementPriority::Medium);
    }

    pub fn is_open(&self) -> bool {
        self.is_open.get()
    }

    /// Shows the card, or hides it.
    pub fn set_open(&self, is_open: bool) {
        self.is_open.set(is_open);
        self.fit();
        for part in [&self.shade, &self.layer] {
            part.set_reveal_child(is_open);
            part.set_can_target(is_open);
        }
    }

    pub fn has_focus(&self) -> bool {
        lists::has_focus(&self.layer)
    }
}

/// Puts the card and the dark area above the open chat, or above everything in a narrow window.
fn arrange(
    view: &gtk::Overlay,
    layer: &gtk::Revealer,
    chats: &adw::NavigationSplitView,
    chat: &adw::ToolbarView,
) {
    let (layer, chats, chat) = (layer.clone(), chats.downgrade(), chat.downgrade());
    view.connect_get_child_position(move |view, part| {
        let is_narrow = chats.upgrade().is_none_or(|chats| chats.is_collapsed());
        let chat = chat.upgrade().filter(|_| !is_narrow);
        let area = chat.and_then(|chat| chat.compute_bounds(view)).map(|area| {
            let [x, width] = [area.x(), area.width()].map(|value| lists::pixel(value.into()));
            gdk::Rectangle::new(x, 0, width, view.height())
        });
        Some(match area {
            Some(area) if part == &layer => {
                // For one frame, the window can be narrower than the list and the card together.
                let (least, _, _, _) = layer.measure(gtk::Orientation::Horizontal, -1);
                place(&area, least, view.direction())
            }
            Some(area) => area,
            None => gdk::Rectangle::new(0, 0, view.width(), view.height()),
        })
    });
}

/// The place of the card in an area, at the side of the list.
fn place(area: &gdk::Rectangle, least: i32, direction: gtk::TextDirection) -> gdk::Rectangle {
    let width = WIDTH.min(area.width() - 2 * SPACE).max(least);
    let start = if direction == gtk::TextDirection::Rtl {
        area.x() + area.width() - SPACE - width
    } else {
        area.x() + SPACE
    };
    gdk::Rectangle::new(start, SPACE, width, area.height() - 2 * SPACE)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_click_beside_the_card_is_always_possible() {
        // The narrowest chat beside the list, and a usual one.
        for width in [420, 780] {
            let area = gdk::Rectangle::new(220, 0, width, 680);
            for direction in [gtk::TextDirection::Ltr, gtk::TextDirection::Rtl] {
                let card = place(&area, 271, direction);
                assert!(card.x() >= 220 + SPACE && card.x() + card.width() <= 220 + width - SPACE);
                assert_eq!(card.height(), 680 - 2 * SPACE);
            }
            assert_eq!(place(&area, 271, gtk::TextDirection::Ltr).x(), 232, "beside the list");
        }
    }
}
