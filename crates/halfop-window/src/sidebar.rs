//! The list of networks and their chats.

mod drag;
mod moves;
mod order;
mod rows;

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use adw::prelude::*;
use gettextrs::gettext;
use gtk::{gdk, gio, glib};

use self::drag::Drag;
pub use self::moves::{Landing, Side, landing, requests, step};
pub use self::order::{Content, Item, Page, pins};
pub use self::rows::{ChatRow, News};
use self::rows::{Fold, Row};
use crate::lists::{self, Layout, pixel};
use crate::model::Place;
use crate::skeleton::{self, Skeleton};

/// Returns the menu of a chat, if it has one.
type Menu = dyn Fn(&Place) -> Option<gio::Menu>;
/// Shows a chat without opening it.
type Peek = Rc<dyn Fn(Place)>;

/// Says where a chat lands if the user drops it at one side of a row.
type CanLand = dyn Fn(&Place, &Item, Side) -> Option<Landing>;
/// Moves a chat to the place where the user dropped it.
type Land = dyn Fn(&Place, &Landing);

/// What the list reports to its owner.
pub struct Handlers {
    /// Gets the chat that the user selects.
    pub open: Box<dyn Fn(Place)>,
    /// Runs after a click or Enter on a row.
    pub enter: Box<dyn Fn()>,
    /// Gets the network whose chats the user hides or shows.
    pub fold: Box<dyn Fn(&str)>,
    /// Gets the network whose detached channels the user hides or shows.
    pub show_detached: Box<dyn Fn(&str)>,
    /// Gets the page that the user selects.
    pub open_page: Box<dyn Fn(Page)>,
    pub can_land: Box<CanLand>,
    pub land: Box<Land>,
    /// Returns the menu of a row.
    pub menu: Box<Menu>,
    /// Gets the chat of an `Alt` click.
    pub peek: Box<dyn Fn(Place)>,
}

#[derive(Clone)]
pub struct Sidebar {
    pub view: adw::Bin,
    /// Stands above the list until the networks come.
    pub skeleton: Skeleton,
    list: gtk::ListBox,
    rows: Rc<RefCell<Vec<Row>>>,
    fold: Fold,
    show_detached: Fold,
    drag: Drag,
    can_land: Rc<CanLand>,
    land: Rc<Land>,
    menu: Rc<Menu>,
    peek: Peek,
    popover: gtk::PopoverMenu,
    /// What had the focus before the menu. Without this, the keyboard starts at the first button of the window after it.
    before: Rc<RefCell<Option<glib::WeakRef<gtk::Widget>>>>,
    /// The current selection comes from the program, not from a click.
    is_updating: Rc<Cell<bool>>,
}

impl Sidebar {
    pub fn new(handlers: Handlers) -> Self {
        let Handlers { open, enter, fold, show_detached, open_page, can_land, land, menu, peek } =
            handlers;
        let list = gtk::ListBox::new();
        list.add_css_class("navigation-sidebar");
        list.add_css_class("chats");
        list.update_property(&[gtk::accessible::Property::Label(&gettext("Networks and chats"))]);
        let scroll = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .vexpand(true)
            .child(&list)
            .build();
        // The list removes all its children at each change, so the menu needs another parent.
        let overlay = gtk::Overlay::builder().child(&scroll).build();
        let skeleton = Skeleton::new(skeleton::Kind::Chats, &Layout::default());
        overlay.add_overlay(&skeleton.area);
        let view = adw::Bin::builder().child(&overlay).css_classes(["sidebar-view"]).build();
        let popover =
            gtk::PopoverMenu::builder().has_arrow(false).halign(gtk::Align::Start).build();
        popover.set_parent(&view);
        let before = Rc::new(RefCell::new(None::<glib::WeakRef<gtk::Widget>>));
        let focus = Rc::clone(&before);
        popover.connect_closed(move |_| {
            if let Some(widget) = focus.take().and_then(|widget| widget.upgrade()) {
                widget.grab_focus();
            }
        });
        let menu_of_view = popover.clone();
        view.connect_destroy(move |_| menu_of_view.unparent());
        let sidebar = Self {
            view,
            skeleton,
            list,
            rows: Rc::default(),
            fold: Rc::from(fold),
            show_detached: Rc::from(show_detached),
            drag: Drag::default(),
            can_land: Rc::from(can_land),
            land: Rc::from(land),
            menu: Rc::from(menu),
            peek: Rc::from(peek),
            popover,
            before,
            is_updating: Rc::default(),
        };
        let open_page: Rc<dyn Fn(Page)> = Rc::from(open_page);
        let go_back = Rc::clone(&open_page);
        let selected = sidebar.clone();
        sidebar.list.connect_row_selected(move |_, row| {
            let item = row.and_then(|row| selected.item_of(row));
            if selected.is_updating.get() {
                return;
            }
            match item {
                Some(Item::Pin(place) | Item::Chat(place)) => open(place),
                Some(Item::Page(page)) => open_page(page),
                Some(Item::Detached(_)) | None => {}
            }
        });
        // This also comes for the chat that is already selected.
        let activated = sidebar.clone();
        sidebar.list.connect_row_activated(move |_, row| match activated.item_of(row) {
            Some(Item::Detached(network)) => (activated.show_detached)(&network),
            Some(Item::Page(page)) => {
                // One of its chats can be open.
                go_back(page);
                enter();
            }
            _ => enter(),
        });
        sidebar.fold_with_keys();
        sidebar.open_menus();
        sidebar.peek_with_alt();
        sidebar.drag_rows(&overlay);
        sidebar
    }

    /// A right click, a long press and the menu key open the menu of a row.
    fn open_menus(&self) {
        let click = gtk::GestureClick::builder().button(gdk::BUTTON_SECONDARY).build();
        let sidebar = self.clone();
        click.connect_pressed(move |click, _, x, y| {
            if sidebar.open_menu_at(x, y) {
                click.set_state(gtk::EventSequenceState::Claimed);
            }
        });
        self.view.add_controller(click);
        let press = gtk::GestureLongPress::builder().touch_only(true).build();
        let sidebar = self.clone();
        press.connect_pressed(move |press, x, y| {
            if sidebar.open_menu_at(x, y) {
                press.set_state(gtk::EventSequenceState::Claimed);
            }
        });
        self.view.add_controller(press);
        let sidebar = self.clone();
        let action = gtk::CallbackAction::new(move |_, _| {
            let row = sidebar.list.focus_child().and_downcast::<gtk::ListBoxRow>();
            let area = row.as_ref().and_then(|row| row.compute_bounds(&sidebar.view));
            let is_open = row.zip(area).is_some_and(|(row, area)| {
                let [x, y] = [area.x(), area.y()].map(|value| pixel(value.into()));
                let [width, height] =
                    [area.width(), area.height()].map(|value| pixel(value.into()));
                sidebar.open_menu(&row, &gdk::Rectangle::new(x, y, width, height))
            });
            is_open.into()
        });
        let keys = gtk::ShortcutController::new();
        let trigger = gtk::ShortcutTrigger::parse_string("Menu|<Shift>F10");
        keys.add_shortcut(gtk::Shortcut::new(trigger, Some(action)));
        self.list.add_controller(keys);
    }

    /// With `Alt`, a click or Enter on a row shows its chat without opening it.
    fn peek_with_alt(&self) {
        let click = gtk::GestureClick::builder()
            .button(gdk::BUTTON_PRIMARY)
            // The list would select the row first.
            .propagation_phase(gtk::PropagationPhase::Capture)
            .build();
        let sidebar = self.clone();
        click.connect_pressed(move |click, _, x, y| {
            let has_alt = click.current_event_state().contains(gdk::ModifierType::ALT_MASK);
            let place = sidebar.row_at(x, y).filter(|_| has_alt);
            if let Some(place) = place.and_then(|row| sidebar.place_of(&row)) {
                click.set_state(gtk::EventSequenceState::Claimed);
                (sidebar.peek)(place);
            }
        });
        self.view.add_controller(click);
        let sidebar = self.clone();
        let action = gtk::CallbackAction::new(move |_, _| {
            let row = sidebar.list.focus_child().and_downcast::<gtk::ListBoxRow>();
            let place = row.and_then(|row| sidebar.place_of(&row));
            place.map(|place| (sidebar.peek)(place)).is_some().into()
        });
        let keys = gtk::ShortcutController::new();
        let trigger = gtk::ShortcutTrigger::parse_string("<Alt>Return|<Alt>KP_Enter");
        keys.add_shortcut(gtk::Shortcut::new(trigger, Some(action)));
        self.list.add_controller(keys);
    }

    /// The row at a place in the view.
    fn row_at(&self, x: f64, y: f64) -> Option<gtk::ListBoxRow> {
        let part = self.view.pick(x, y, gtk::PickFlags::DEFAULT)?;
        part.ancestor(gtk::ListBoxRow::static_type()).and_downcast()
    }

    fn item_of(&self, row: &gtk::ListBoxRow) -> Option<Item> {
        let rows = self.rows.borrow();
        rows.iter().find(|other| other.widget == *row).map(|row| row.item.clone())
    }

    fn place_of(&self, row: &gtk::ListBoxRow) -> Option<Place> {
        self.item_of(row).and_then(|item| item.place().cloned())
    }

    /// Opens the menu of the row at a place in the view.
    fn open_menu_at(&self, x: f64, y: f64) -> bool {
        let area = gdk::Rectangle::new(pixel(x), pixel(y), 1, 1);
        self.row_at(x, y).is_some_and(|row| self.open_menu(&row, &area))
    }

    /// Moves the keyboard to the open chat in the list, or to the first row.
    pub fn focus(&self) {
        if let Some(row) = self.list.selected_row().or_else(|| self.list.row_at_index(0)) {
            row.grab_focus();
        }
    }

    /// Opens the menu of a row beside an area of the view. Not every row has a menu.
    fn open_menu(&self, row: &gtk::ListBoxRow, area: &gdk::Rectangle) -> bool {
        let menu = self.place_of(row).and_then(|place| (self.menu)(&place));
        let Some(menu) = menu else { return false };
        let focus = self.view.root().and_then(|root| root.focus());
        self.before.replace(focus.map(|focus| focus.downgrade()));
        self.popover.set_menu_model(Some(&menu));
        self.popover.set_pointing_to(Some(area));
        self.popover.popup();
        true
    }

    /// Left folds the network of the focused row, and Right unfolds it, as in a tree. A row for detached channels folds
    /// those.
    fn fold_with_keys(&self) {
        let keys = gtk::EventControllerKey::new();
        let sidebar = self.clone();
        keys.connect_key_pressed(move |keys, key, _, _| {
            let starts_at_right =
                keys.widget().is_some_and(|list| list.direction() == gtk::TextDirection::Rtl);
            let folds = match key {
                gdk::Key::Left => !starts_at_right,
                gdk::Key::Right => starts_at_right,
                _ => return glib::Propagation::Proceed,
            };
            let Some((row, network)) = sidebar.heading() else {
                return glib::Propagation::Proceed;
            };
            if folds != row.is_folded() {
                row.widget.grab_focus();
                let is_detached = matches!(row.item, Item::Detached(_));
                (if is_detached { &sidebar.show_detached } else { &sidebar.fold })(&network);
            }
            glib::Propagation::Stop
        });
        self.list.add_controller(keys);
    }

    /// The row that folds the focused one, and its network.
    fn heading(&self) -> Option<(Row, String)> {
        let rows = self.rows.borrow();
        let focused = rows.iter().find(|row| row.widget.has_focus())?;
        match &focused.item {
            Item::Detached(network) => Some((focused.clone(), network.clone())),
            Item::Chat(place) => {
                let page = Item::Chat(Place { chat: String::new(), ..place.clone() });
                let row = rows.iter().find(|row| row.item == page)?;
                Some((row.clone(), place.network.clone()))
            }
            Item::Pin(_) | Item::Page(_) => None,
        }
    }

    pub fn show(&self, content: &Content<'_>) {
        self.is_updating.set(true);
        let items = content.rows();
        let is_same = {
            let rows = self.rows.borrow();
            rows.len() == items.len()
                && rows.iter().zip(&items).all(|(row, (item, _))| row.item == *item)
        };
        // The new rows do not have the focus of the old ones.
        let has_focus = !is_same && lists::has_focus(&self.list);
        let focused = self.list.focus_child().and_downcast::<gtk::ListBoxRow>();
        let focused = focused.filter(|_| has_focus).and_then(|row| self.item_of(&row));
        if !is_same {
            self.list.remove_all();
            let rows = items.iter().filter_map(|(item, _)| {
                let row = Row::new(content, item.clone(), &self.fold, &self.show_detached)?;
                self.list.append(&row.widget);
                Some(row)
            });
            self.rows.replace(rows.collect());
        }
        let mut selected = None;
        for (row, (item, is_shown)) in self.rows.borrow().iter().zip(&items) {
            row.fill(content);
            row.widget.set_visible(*is_shown);
            let is_open = match content.page {
                Some(page) => *item == Item::Page(page),
                None => content.open.is_some() && item.place() == content.open,
            };
            if is_open {
                selected = Some(row.widget.clone());
            }
        }
        if self.list.selected_row() != selected {
            self.list.select_row(selected.as_ref());
        }
        if has_focus {
            let rows = self.rows.borrow();
            let is_it = |row: &&Row| match (&focused, row.item.place()) {
                // A pin that is new stands for the same chat.
                (Some(Item::Pin(place) | Item::Chat(place)), Some(other)) => place == other,
                (focused, _) => focused.as_ref() == Some(&row.item),
            };
            if !rows.iter().find(is_it).is_some_and(|row| row.widget.grab_focus()) {
                self.focus();
            }
        }
        self.is_updating.set(false);
    }
}
