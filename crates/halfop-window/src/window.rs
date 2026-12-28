//! The main window.

use std::cell::{Cell, RefCell};
use std::collections::BTreeSet;
use std::rc::{Rc, Weak};
use std::time::{Duration, Instant};

use adw::prelude::*;
use async_channel::Receiver;
use gettextrs::gettext;
use gtk::{gio, glib};
use halfop_link::{Network, Notice, Request, State};

use crate::arguments::Target;
use crate::channels::Channels;
use crate::color;
use crate::conversation::{Conversation, Handlers, News};
use crate::dialogs;
use crate::drafts;
use crate::form::{self, Form};
use crate::header::Header;
use crate::irc_address::Address;
use crate::jump::{self, Found, Jump};
use crate::link::{self, Event, Link};
use crate::lists::{self, Settle};
use crate::login;
use crate::memory::{self, Memory};
use crate::menu::{self, ChatMenu, Choice, Menu, NetworkMenu};
use crate::mistake::{self, Details};
use crate::model::{Background, Change, Model, OpenChat, Pane, Place};
use crate::networks::Networks;
use crate::page::{MessagePage, Subject};
use crate::peek::Card;
use crate::people::People;
use crate::requests::{Bar, Page as RequestsPage};
use crate::rows::{Clock, Rows};
use crate::search_page::{self, SearchPage};
use crate::sending::{self, Goal, Plan};
use crate::settings::Settings;
use crate::setup::Setup;
use crate::sidebar::{self, Sidebar};
use crate::skeleton::{self, Skeleton};
use crate::status::{self, Action, Problem, StatusBanner, StatusPage};
use crate::typing;
use crate::width;

/// A window without content appears only when the background part takes longer than this.
const START_PAUSE: Duration = Duration::from_secs(1);
/// A new background part that needs longer than this has a problem.
const RESTART_LIMIT: Duration = Duration::from_secs(8);
/// The time between two copies of a draft on the disk, while the user writes it.
const DRAFT_PAUSE: Duration = Duration::from_secs(1);
/// How long the window offers a new connection after a change, in seconds.
const RECONNECT_TIME: u32 = 15;
/// How long the window works on events before it lets the display draw, and how long it waits for that. Without a wait,
/// a busy chat would leave no time for a click.
const WORK: Duration = Duration::from_millis(8);
const WORK_PAUSE: Duration = Duration::from_millis(4);
/// The number of chats that a jump offers in the order of their use.
const MOST_CHATS: usize = 20;

pub struct Window {
    pub frame: adw::ApplicationWindow,
    link: Link,
    model: RefCell<Model>,
    /// The rows of the open chat.
    rows: RefCell<Rows>,
    old: Cell<Old>,
    clock: RefCell<Clock>,
    toasts: adw::ToastOverlay,
    pages: gtk::Stack,
    split: adw::NavigationSplitView,
    side: adw::OverlaySplitView,
    sidebar: Sidebar,
    status: StatusBanner,
    /// The page for a problem while there are no chats.
    blank: StatusPage,
    header: Header,
    conversation: Rc<Conversation>,
    /// The card with a chat that stays unread.
    card: Rc<Card>,
    /// What had the focus before the card.
    before: RefCell<Option<glib::WeakRef<gtk::Widget>>>,
    search: Rc<SearchPage>,
    mentions: Rc<MessagePage>,
    saved: Rc<MessagePage>,
    /// The page that stands in the place of the open chat.
    shown_page: Cell<Option<Subject>>,
    /// The user has asked for the mentions, and the chats are not known yet.
    wants_mentions: Cell<bool>,
    /// Shows the conversation, the search or a page.
    views: gtk::Stack,
    members: lists::Members,
    people: People,
    requests: RequestsPage,
    request_bar: Bar,
    /// The user is on the page of the requests, or in one of them.
    is_in_requests: Cell<bool>,
    /// The form for the first network.
    setup: Setup,
    networks: Networks,
    settings: Settings,
    history: RefCell<history::OpenForm>,
    /// The size of the messages, which the user can change.
    text_size: gtk::CssProvider,
    mistake: Details,
    background: Cell<Background>,
    /// When the user replaced the background part. It is away for a moment.
    restart: Cell<Option<Instant>>,
    memory: RefCell<Memory>,
    /// The draft in the field goes to the disk soon.
    is_keeping: Cell<bool>,
    /// The question at the first closing is open.
    asks: Cell<bool>,
    /// The chats that the user had open, with the latest first.
    last: RefCell<Vec<Place>>,
    /// The current page. There is none before the first answer of the background part.
    page: Cell<Option<Page>>,
    /// The page that waits until the dialogs above the current one are gone.
    next_page: Cell<Option<Page>>,
    /// The titles and texts of reports that a page change closed before the user did.
    reports: RefCell<Vec<(String, String)>>,
    this: Weak<Self>,
    /// The user has asked for the window.
    is_wanted: Cell<bool>,
    /// What another program asks for, until the chats are known.
    target: RefCell<Option<Target>>,
    /// The link of another program, until the networks are there.
    address: RefCell<Option<Address>>,
    /// The dialog with all channels of a network, while it is open.
    channels: RefCell<Option<Rc<Channels>>>,
    /// The first network without a channel. Its list opens once the network is online.
    first: RefCell<Option<String>>,
    /// What stays on the disk, while the background part deletes all data.
    leftovers: RefCell<Option<Vec<String>>>,
    /// A line that the search found in a closed chat.
    found: RefCell<Option<Target>>,
    /// The line in the open chat that the window goes to as soon as it is loaded.
    wanted_line: Cell<Option<i64>>,
    /// The person whose private chat the user wants to open, until the background part has it.
    wanted_person: RefCell<Option<Place>>,
}

/// The parts of the window that do not show the last events yet.
#[derive(Clone, Copy, Debug, Default)]
struct Old {
    has_chats: bool,
    has_members: bool,
    has_lines: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Page {
    Blank,
    Setup,
    Chats,
}

impl Window {
    pub fn new(app: &adw::Application) -> Rc<Self> {
        let (events, receiver) = async_channel::unbounded();
        let window = Self::with(app, Link::open(events), Memory::of_user());
        glib::spawn_future_local(Self::follow(Rc::downgrade(&window), receiver));
        window
    }

    /// Follows the background part. In a busy chat, many events wait here, and the window shows them together.
    async fn follow(window: Weak<Self>, events: Receiver<Event>) {
        while let Ok(event) = events.recv().await {
            let Some(window) = window.upgrade() else { break };
            let start = Instant::now();
            window.handle(event);
            while start.elapsed() < WORK
                && let Ok(event) = events.try_recv()
            {
                window.handle(event);
            }
            window.refresh();
            drop(window);
            glib::timeout_future(WORK_PAUSE).await;
        }
    }

    /// Shows what the last events changed.
    fn refresh(self: &Rc<Self>) {
        let old = self.old.take();
        if old.has_chats {
            self.show_sidebar();
        }
        if old.has_members {
            self.show_members();
        }
        if old.has_lines {
            self.show_changed_lines();
        }
    }

    /// The conversation of a part of the window, with the rows that it shows.
    fn talk(&self, pane: Pane) -> (&Rc<Conversation>, &RefCell<Rows>) {
        match pane {
            Pane::Chat => (&self.conversation, &self.rows),
            Pane::Peek => (&self.card.conversation, &self.card.rows),
        }
    }

    fn with(app: &adw::Application, link: Link, memory: Memory) -> Rc<Self> {
        let window = Rc::new_cyclic(|weak: &Weak<Self>| Self::build(app, link, memory, weak));
        window.connect();
        window
    }

    fn build(app: &adw::Application, link: Link, memory: Memory, weak: &Weak<Self>) -> Self {
        let (sidebar, layout) = (Self::sidebar(weak), lists::Layout::default());
        let conversation = Self::conversation(&layout, weak, Pane::Chat);
        let clock = Clock { zone: glib::TimeZone::local(), has_24_hours: true };
        let search = Self::search(&layout, clock.clone(), &link, weak);
        let [mentions, saved] = [Subject::Mentions, Subject::Saved]
            .map(|subject| Self::message_page(subject, &layout, clock.clone(), weak));
        let views = view_stack(&conversation, &search, [&mentions, &saved]);
        views.add_named(&opening::page(), Some("no-chat"));
        let (requests, request_bar) = Self::requests(&views, &conversation, weak);
        let members = Self::members(weak);
        let setup = Self::first_form(weak);
        let press = |weak: &Weak<Self>| {
            let weak = weak.clone();
            move |action| {
                if let Some(window) = weak.upgrade() {
                    window.solve(action);
                }
            }
        };
        let (status, blank) = (StatusBanner::new(press(weak)), StatusPage::new(press(weak)));
        blank.show(&Problem::new(gettext("Starting…"), None));
        let side = chat_and_members(&views, &members);
        let header = Header::new();
        header.people.set_active(memory.shows_members);
        let chat_view = toolbar_view(&[header.bar.upcast_ref(), status.banner.upcast_ref()], &side);
        let list_view = toolbar_view(&[menu_bar().upcast_ref()], &sidebar.view);
        let change = weak.clone();
        let split = list_and_chat(&list_view, &chat_view, move |width| {
            if let Some(window) = change.upgrade() {
                window.keep_width(width);
            }
        });
        width::set(&split, memory.list_width.unwrap_or(width::FIRST));
        let card = Self::card(&split, [&list_view, &chat_view], weak);
        let pages = page_stack(&blank.page, &setup.form, &card.view);
        let toasts = adw::ToastOverlay::new();
        toasts.set_child(Some(&pages));
        let frame = frame(app, &toasts);
        add_breakpoints(&frame, &split, &side, &header.topic_place, &layout);
        let networks = Self::networks(&frame, weak);

        Self {
            mistake: Details::new(&frame),
            people: Self::people(&frame, weak),
            requests,
            request_bar,
            is_in_requests: Cell::default(),
            frame,
            link,
            model: RefCell::default(),
            rows: RefCell::default(),
            old: Cell::default(),
            clock: RefCell::new(clock),
            toasts,
            pages,
            split,
            side,
            sidebar,
            status,
            blank,
            header,
            conversation,
            card,
            before: RefCell::default(),
            search,
            mentions,
            saved,
            shown_page: Cell::default(),
            wants_mentions: Cell::default(),
            views,
            members,
            setup,
            networks,
            settings: Window::settings(weak),
            text_size: text_size(),
            background: Cell::default(),
            restart: Cell::default(),
            last: RefCell::default(),
            memory: RefCell::new(memory),
            is_keeping: Cell::default(),
            asks: Cell::default(),
            page: Cell::new(None),
            next_page: Cell::new(None),
            reports: RefCell::default(),
            this: weak.clone(),
            is_wanted: Cell::new(false),
            target: RefCell::default(),
            address: RefCell::default(),
            channels: RefCell::default(),
            first: RefCell::default(),
            leftovers: RefCell::default(),
            history: RefCell::default(),
            found: RefCell::default(),
            wanted_line: Cell::default(),
            wanted_person: RefCell::default(),
        }
    }

    fn sidebar(weak: &Weak<Self>) -> Sidebar {
        let (selected, entered, peeked) = (weak.clone(), weak.clone(), weak.clone());
        let (folded, asked, attached) = (weak.clone(), weak.clone(), weak.clone());
        let (dragged, landed, paged) = (weak.clone(), weak.clone(), weak.clone());
        Sidebar::new(sidebar::Handlers {
            open: Box::new(move |place| {
                if let Some(window) = selected.upgrade() {
                    window.close_peek();
                    window.header.search.set_active(false);
                    window.start_chat(place, None);
                }
            }),
            enter: Box::new(move || {
                if let Some(window) = entered.upgrade() {
                    window.enter_chat();
                }
            }),
            fold: Box::new(move |network| {
                if let Some(window) = folded.upgrade() {
                    window.fold(|memory| &mut memory.folded_networks, network);
                    window.show_chats();
                }
            }),
            show_detached: Box::new(move |network| {
                if let Some(window) = attached.upgrade() {
                    window.fold(|memory| &mut memory.open_detached, network);
                    window.show_chats();
                }
            }),
            open_page: Box::new(move |page| {
                if let Some(window) = paged.upgrade() {
                    window.open_page(page);
                }
            }),
            can_land: Box::new(move |place, item, side| {
                let window = dragged.upgrade()?;
                sidebar::landing(&window.model.borrow().networks, place, item, side)
            }),
            land: Box::new(move |place, landing| {
                if let Some(window) = landed.upgrade() {
                    window.land(place, landing);
                }
            }),
            menu: Box::new(move |place| {
                let window = asked.upgrade()?;
                let model = window.model.borrow();
                if place.chat.is_empty() {
                    return model.network(&place.network).map(|it| NetworkMenu::of(it).model());
                }
                let chat = model.chat(place)?;
                Some(ChatMenu::new(place.clone(), chat, window.can_peek(place)).model())
            }),
            peek: Box::new(move |place| {
                if let Some(window) = peeked.upgrade() {
                    window.peek(place);
                }
            }),
        })
    }

    fn conversation(layout: &lists::Layout, weak: &Weak<Self>, pane: Pane) -> Rc<Conversation> {
        let (clicked, typed, moved) = (weak.clone(), weak.clone(), weak.clone());
        let (settled, stopped, go_on) = (weak.clone(), weak.clone(), weak.clone());
        let (asked, chosen, met) = (weak.clone(), weak.clone(), weak.clone());
        let handlers = Handlers {
            open_people: Box::new(move |first| {
                if let Some(window) = clicked.upgrade() {
                    window.toggle_people(pane, first);
                }
            }),
            send: Box::new(move || {
                if let Some(window) = typed.upgrade() {
                    window.send_text(pane);
                }
            }),
            settle: Box::new(move |choice, lines| {
                if let Some(window) = settled.upgrade() {
                    window.settle(pane, choice, &lines);
                }
            }),
            stop: Box::new(move || {
                if let Some(window) = stopped.upgrade() {
                    window.stop_sending(pane);
                }
            }),
            moved: Box::new(move || {
                if let Some(window) = moved.upgrade() {
                    window.moved(pane);
                }
            }),
            go_on: Box::new(move || {
                if let Some(window) = go_on.upgrade() {
                    window.go_on(pane);
                }
            }),
            deeds: Box::new(move |lines, has_link| {
                asked.upgrade().map_or_default(|window| window.deeds(pane, lines, has_link))
            }),
            act: Box::new(move |deed, lines| {
                if let Some(window) = chosen.upgrade() {
                    window.act(pane, deed, &lines);
                }
            }),
            person: Box::new(move |nick| {
                if let Some(window) = met.upgrade() {
                    window.ask_person(pane, &nick);
                }
            }),
        };
        Conversation::new(layout, handlers)
    }

    fn search(
        layout: &lists::Layout,
        clock: Clock,
        link: &Link,
        weak: &Weak<Self>,
    ) -> Rc<SearchPage> {
        let (link, more, closed) = (link.clone(), weak.clone(), weak.clone());
        let go_on = move || {
            if let Some(window) = more.upgrade() {
                window.search.go_on();
            }
        };
        let handlers = search_page::Handlers {
            hits: Self::hit_handlers(weak, go_on),
            send: Box::new(move |request| link.send(request)),
            close: Box::new(move || {
                if let Some(window) = closed.upgrade() {
                    window.header.search.set_active(false);
                }
            }),
        };
        SearchPage::new(layout, clock, handlers)
    }

    fn networks(frame: &adw::ApplicationWindow, weak: &Weak<Self>) -> Networks {
        let (sender, host) = (weak.clone(), weak.clone());
        let send = move |request| {
            if let Some(window) = sender.upgrade() {
                window.change(request);
            }
        };
        Networks::new(frame, send, move || host.upgrade()?.settings.dialog())
    }

    fn members(weak: &Weak<Self>) -> lists::Members {
        let (folded, clicked) = (weak.clone(), weak.clone());
        let fold = move |role: &str| {
            if let Some(window) = folded.upgrade() {
                window.fold(|memory| &mut memory.folded_roles, role);
                window.show_members();
            }
        };
        let open = move |nick: &str| {
            if let Some(window) = clicked.upgrade() {
                window.ask_person(Pane::Chat, nick);
            }
        };
        lists::members(fold, open)
    }

    fn connect(self: &Rc<Self>) {
        self.follow_clock();
        let weak = Rc::downgrade(self);
        // The topic can have colors, which depend on the background.
        color::connect_changed(move || {
            if let Some(window) = weak.upgrade() {
                window.show_header();
            }
        });
        // The form shows more fields for some choices, and the window grows with it.
        let weak = Rc::downgrade(self);
        self.setup.form.connect_resized(&move || {
            if let Some(window) = weak.upgrade()
                && window.page.get() == Some(Page::Setup)
            {
                window.fit_form();
            }
        });
        let weak = Rc::downgrade(self);
        self.frame.connect_is_active_notify(move |_| {
            if let Some(window) = weak.upgrade() {
                window.conversation.report();
            }
        });
        let weak = Rc::downgrade(self);
        self.header.people.connect_toggled(move |_| {
            if let Some(window) = weak.upgrade() {
                window.show_side();
                window.remember_side();
            }
        });
        let weak = Rc::downgrade(self);
        self.header.search.connect_toggled(move |button| {
            if let Some(window) = weak.upgrade() {
                window.show_search(button.is_active());
            }
        });
        self.connect_fields();
        self.connect_closing();
        self.connect_typing();
        // A narrow window shows the members above the chat, and a click beside them closes them.
        let weak = Rc::downgrade(self);
        self.side.connect_show_sidebar_notify(move |side| {
            if let Some(window) = weak.upgrade()
                && window.header.people.is_visible()
            {
                window.header.people.set_active(side.shows_sidebar());
            }
        });

        self.connect_chat_menu();
        self.connect_pins();
        let weak = Rc::downgrade(self);
        menu::connect(&self.frame, move |network, choice| {
            let Some(window) = weak.upgrade() else { return };
            match choice {
                Choice::MarkAsRead => window.see_all(Some(network)),
                Choice::Browse => window.browse(network, ""),
                _ => window.networks.choose(network, choice),
            }
        });

        // A narrow window starts without the members, and a wide one shows them as the user left them there.
        let weak = Rc::downgrade(self);
        self.side.connect_collapsed_notify(move |side| {
            if let Some(window) = weak.upgrade() {
                let is_shown = !side.is_collapsed() && window.memory.borrow().shows_members;
                window.header.people.set_active(is_shown);
            }
        });

        self.add_actions();
    }

    /// Gives letters to the visible message field, or to the search while it is open.
    fn connect_typing(self: &Rc<Self>) {
        let weak = Rc::downgrade(self);
        typing::connect(&self.frame, move || weak.upgrade()?.enter_text());
    }

    /// Moves the focus to the place for text, if there is one.
    fn enter_text(&self) -> Option<gtk::Widget> {
        let is_visible = self.page.get() == Some(Page::Chats)
            && (self.model.borrow().open.is_some() || self.shown_page.get().is_some())
            && (self.split.shows_content() || !self.split.is_collapsed());
        if self.is_peeking() {
            Some(self.card.conversation.field.enter())
        } else if !is_visible {
            None
        } else if self.header.search.is_active() {
            self.search.enter()
        } else if self.shown_page.get().is_some() {
            None
        } else {
            Some(self.conversation.field.enter())
        }
    }

    /// Follows the setting of the desktop for 12 or 24 hours.
    fn follow_clock(self: &Rc<Self>) {
        const SCHEMA: &str = "org.gnome.desktop.interface";
        let is_known = gio::SettingsSchemaSource::default()
            .and_then(|source| source.lookup(SCHEMA, true))
            .is_some_and(|schema| schema.has_key("clock-format"));
        if !is_known {
            return;
        }
        let settings = gio::Settings::new(SCHEMA);
        let weak = Rc::downgrade(self);
        let read = move |settings: &gio::Settings| {
            let Some(window) = weak.upgrade() else { return };
            let has_24_hours = settings.string("clock-format") != "12h";
            window.clock.borrow_mut().has_24_hours = has_24_hours;
            for pane in Pane::ALL {
                window.talk(pane).0.set_twelve_hours(!has_24_hours);
                // Each row has a time.
                if let Some(open) = window.model.borrow_mut().pane_mut(pane) {
                    open.change(0);
                }
            }
            window.search.set_clock(window.clock.borrow().clone());
            for page in [&window.mentions, &window.saved] {
                page.set_clock(window.clock.borrow().clone());
            }
            window.show_changed_lines();
            window.show_status();
        };
        read(&settings);
        // The settings live as long as their handler, which holds them.
        let keep = settings.clone();
        settings.connect_changed(Some("clock-format"), move |_, _| read(&keep));
    }

    /// Shows the window as soon as it has something to say.
    pub fn present(self: &Rc<Self>) {
        self.is_wanted.set(true);
        if self.page.get().is_some() {
            self.frame.present();
            return;
        }
        let has_chats = self.memory.borrow().open.is_some();
        let pause = if has_chats { skeleton::PATIENCE } else { START_PAUSE };
        let weak = Rc::downgrade(self);
        glib::timeout_add_local_once(pause, move || {
            if let Some(window) = weak.upgrade()
                && window.page.get().is_none()
            {
                window.show_start();
            }
        });
    }

    /// Shows gray shapes in the places of the chats, which the background part has not sent yet. A window without earlier
    /// chats says that it starts.
    fn show_start(&self) {
        let Some(place) = self.memory.borrow().open.clone() else {
            self.show_page(Page::Blank);
            return;
        };
        self.header.show(if place.chat.is_empty() { &place.network } else { &place.chat }, "");
        for skeleton in self.skeletons() {
            skeleton.show();
        }
        self.conversation.field.area.set_sensitive(false);
        self.show_page(Page::Chats);
        self.side.set_show_sidebar(self.memory.borrow().shows_members && !self.side.is_collapsed());
    }

    fn skeletons(&self) -> [&Skeleton; 3] {
        [&self.sidebar.skeleton, &self.members.skeleton, &self.conversation.skeleton]
    }

    /// The networks are there. The messages follow a moment later, so their shapes stay until then.
    fn end_start(&self) {
        self.sidebar.skeleton.follow(false);
        self.members.skeleton.follow(false);
        if !self.conversation.field.area.is_sensitive() {
            self.conversation.field.area.set_sensitive(true);
            self.conversation.field.focus();
        }
    }

    /// Goes to a page once no dialog is above the current one.
    fn show_page(&self, page: Page) {
        if self.page.get() == Some(page) {
            self.next_page.take();
        } else if self.next_page.replace(Some(page)).is_none() {
            let weak = self.this.clone();
            dialogs::close_all(self.toasts.upcast_ref(), move || {
                let Some(window) = weak.upgrade() else { return };
                if let Some(page) = window.next_page.take() {
                    window.turn_to(page);
                }
                for (title, text) in window.reports.take() {
                    window.show_report(title, text);
                }
            });
        }
    }

    /// Shows a report until the user closes it. The background part sends it only once.
    fn show_report(&self, title: String, text: String) {
        if self.next_page.get().is_some() {
            self.reports.borrow_mut().push((title, text));
            return;
        }
        let dialog = status::report(&title, &text);
        let weak = self.this.clone();
        dialog.connect_closed(move |_| {
            // The next page closes it, and not the user.
            if let Some(window) = weak.upgrade()
                && window.next_page.get().is_some()
            {
                window.reports.borrow_mut().push((title.clone(), text.clone()));
            }
        });
        dialogs::ask_later(&dialog, &self.frame);
    }

    /// The form has a small window, and the chats have a large one.
    fn turn_to(&self, page: Page) {
        self.page.set(Some(page));
        if page == Page::Chats {
            self.show_header();
        } else {
            // The title has the name of a chat only while the chat is visible.
            self.frame.set_title(Some("Halfop"));
        }
        match page {
            Page::Blank => {
                self.pages.set_visible_child_name("blank");
                // The page can scroll, so it does not ask for the height that shows its button.
                self.frame.set_default_size(form::WIDTH, 420);
            }
            Page::Setup => {
                self.pages.set_visible_child_name("setup");
                self.fit_form();
            }
            Page::Chats => {
                self.pages.set_visible_child_name("chats");
                self.frame.set_default_size(1000, 680);
                self.conversation.field.focus();
            }
        }
        if self.is_wanted.get() {
            self.frame.present();
        }
    }

    /// All networks have come, which some wishes waited for.
    fn meet_networks(self: &Rc<Self>) {
        self.end_start();
        self.release_forms();
        self.follow_mistake();
        self.open_again();
        self.peek_again();
        self.follow_target();
        self.follow_address();
        self.follow_wanted_page();
        self.show_sidebar();
    }

    /// Gives the window the height of the form.
    fn fit_form(&self) {
        self.frame.set_default_size(form::WIDTH, self.setup.form.height());
    }

    /// Does what does not wait for the change of the model.
    fn look_at(&self, notice: &Notice) {
        self.forget_drafts(notice);
        self.follow_messages(notice);
        self.read_aloud(notice);
    }

    fn handle(self: &Rc<Self>, event: Event) {
        if self.follow_deletion(&event) {
            return;
        }
        match event {
            Event::Notice(notice) => {
                // Older lines keep the place of the visible ones, so these have to be there first.
                if matches!(*notice, Notice::History { .. }) {
                    self.refresh();
                }
                self.look_at(&notice);
                let now = glib::real_time() / 1000;
                let is_read = self.can_read_chat() && self.conversation.shows_end();
                self.model.borrow_mut().is_read = is_read;
                let change = self.model.borrow_mut().apply(*notice, now);
                self.send_requests();
                match change {
                    Some(Change::Background(background)) => self.meet(background),
                    Some(Change::Networks) => self.meet_networks(),
                    Some(Change::Network { name, old }) => self.show_network(&name, old.as_deref()),
                    Some(Change::Sidebar) => {
                        self.old.update(|old| Old { has_chats: true, ..old });
                        self.follow_found();
                    }
                    Some(Change::FirstLines(pane)) => self.show_first_lines(pane),
                    Some(Change::Lines) => {
                        self.old.update(|old| Old { has_lines: true, ..old });
                    }
                    Some(Change::LinesAround(line)) => {
                        self.show_waiting(Pane::Chat);
                        self.fill_rows(Pane::Chat);
                        self.conversation.show(0, self.rows.borrow().list(), true);
                        self.wanted_line.set(Some(line));
                        self.follow_line();
                    }
                    Some(Change::LineGone) => {
                        self.wanted_line.take();
                        self.go_on(Pane::Chat);
                        self.show_problem(&gettext("This message is no longer in the history"));
                    }
                    Some(Change::OlderLines(pane)) => {
                        self.show_older_lines(pane);
                    }
                    Some(Change::NewerLines(pane)) => {
                        self.show_lines(pane);
                        self.follow_line();
                    }
                    Some(Change::OtherLines(pane)) => self.show_other_lines(pane),
                    Some(Change::Members) => {
                        self.old.update(|old| Old { has_members: true, ..old });
                    }
                    Some(Change::Writers) => self.show_writers(),
                    Some(Change::Room) => self.show_lengths(),
                    Some(Change::Open(place)) => self.show_wanted(place),
                    Some(Change::Problem(text)) => self.show_problem(&text),
                    Some(Change::Returned { place, text, reason }) => {
                        self.return_text(&place, &text);
                        self.show_problem(&reason);
                    }
                    Some(Change::Report { title, text }) => {
                        self.show_report(title, text);
                    }
                    Some(Change::Person { network, person }) => self.show_person(&network, &person),
                    Some(Change::Channels(notice)) => self.hear_channels(notice),
                    Some(Change::History(notice)) => self.hear_history(notice),
                    Some(Change::Settings { settings, messages }) => {
                        self.answer_settings(settings, messages);
                    }
                    Some(Change::Found { number, hits, next }) => {
                        self.add_found(number, hits, next);
                    }
                    Some(Change::Preferences) => self.show_preferences(),
                    Some(Change::Ignored) => self.show_ignored(),
                    Some(Change::SettingsFile) => {
                        self.follow_mistake();
                        self.show_sidebar();
                    }
                    None => {}
                }
            }
            Event::Lost(reason) => self.explain_loss(&reason),
            // Only a deletion ends like this.
            Event::Deleted => {}
            Event::Stopped if self.is_restarting() => {}
            Event::Stopped => {
                let text = gettext("Halfop stopped because it crashed several times");
                self.explain(&Problem::warning(text, Some(Action::Restart)));
            }
        }
    }

    fn explain_loss(&self, reason: &str) {
        if self.is_restarting() || self.background.get() == Background::Foreign {
            return;
        }
        let text = gettext("Halfop does not run in the background: {reason}");
        self.explain(&Problem::warning(text.replace("{reason}", reason), None));
    }

    fn show_first_lines(&self, pane: Pane) {
        self.show_waiting(pane);
        self.fill_rows(pane);
        let (conversation, rows) = self.talk(pane);
        conversation.open(rows.borrow().list());
        conversation.report();
        self.follow_line();
    }

    fn show_older_lines(&self, pane: Pane) {
        self.fill_rows(pane);
        let (conversation, rows) = self.talk(pane);
        conversation.show_older(rows.borrow().list());
        self.follow_line();
    }

    /// Sends what the last notice made necessary.
    fn send_requests(&self) {
        for request in self.model.borrow_mut().take_requests() {
            self.link.send(request);
        }
    }

    /// Takes note of the program that answers in the background.
    fn meet(&self, background: Background) {
        if background == Background::Foreign {
            // The old program needs a moment to end.
            if self.is_restarting() {
                return;
            }
        } else {
            self.restart.take();
        }
        self.background.set(background);
        self.show_status();
    }

    fn is_restarting(&self) -> bool {
        self.restart.get().is_some_and(|start| start.elapsed() < RESTART_LIMIT)
    }

    /// Shows a problem above the chat, or in a page of its own while there are no chats.
    fn explain(&self, problem: &Problem) {
        if self.model.borrow().networks.is_empty() {
            self.blank.show(problem);
            self.show_page(Page::Blank);
        } else {
            self.status.show(problem);
        }
    }

    fn follow_mistake(&self) {
        let mistake = self.model.borrow().mistake.clone();
        self.mistake.update(mistake.as_ref());
    }

    fn show_problem(&self, text: &str) {
        if self.networks.show_problem(text) || self.settings.show_problem(text) {
            return;
        }
        if self.setup.is_waiting() {
            self.setup.release(Some(text));
            return;
        }
        self.notices().add_toast(adw::Toast::builder().title(text).use_markup(false).build());
    }

    /// The place for a notice. A narrow window hides the conversation behind the list, and a form hides it too.
    fn notices(&self) -> &adw::ToastOverlay {
        let is_hidden = self.page.get() != Some(Page::Chats)
            || self.split.is_collapsed() && !self.split.shows_content();
        if self.is_peeking() {
            &self.card.conversation.notices
        } else if is_hidden {
            &self.toasts
        } else if self.header.search.is_active() {
            &self.search.notices
        } else if let Some(page) = self.shown_page.get() {
            &self.page_of(page).view
        } else {
            &self.conversation.notices
        }
    }

    fn show_sidebar(self: &Rc<Self>) {
        let has_networks = !self.model.borrow().networks.is_empty();
        self.show_page(if has_networks {
            Page::Chats
        } else if self.model.borrow().mistake.is_some() {
            // The background part could not save a first network.
            Page::Blank
        } else {
            Page::Setup
        });
        if has_networks && self.model.borrow().open.is_none() {
            self.open_next();
        }
        self.follow_requests();
        self.show_chats();
        self.show_header();
        self.show_status();
        self.show_offline();
        self.show_card();
        self.mentions.show_count(self.unread_mentions());
    }

    /// Hides a part of a list or shows it again, and remembers that.
    fn fold(&self, part: impl Fn(&mut Memory) -> &mut BTreeSet<String>, name: &str) {
        let mut memory = self.memory.borrow_mut();
        memory::toggle(part(&mut memory), name);
        save(&memory);
    }

    /// Asks a new background part for the content of the open chat.
    fn open_again(&self) {
        let place = self.model.borrow().open.as_ref().map(|open| open.place.clone());
        let Some(place) = place else { return };
        self.model.borrow_mut().open = None;
        self.load_chat(place, self.wanted_line.get());
    }

    /// Opens a chat again at its newest messages, after the user read an old part of it.
    fn go_on(&self, pane: Pane) {
        if pane == Pane::Peek {
            self.peek_again();
            return;
        }
        let place = self.model.borrow().open.as_ref().map(|open| open.place.clone());
        let Some(place) = place else { return };
        self.model.borrow_mut().open = None;
        self.start_chat(place, None);
    }

    /// Opens what another program asks for, such as a notification.
    pub fn open_at(self: &Rc<Self>, target: Target) {
        self.target.replace(Some(target));
        self.follow_target();
    }

    /// Without the networks, the target waits for them. A chat that does not exist changes nothing.
    fn follow_target(&self) {
        if !self.model.borrow().is_known {
            return;
        }
        let Some(Target { place, line }) = self.target.take() else { return };
        if self.model.borrow().chat(&place).is_none() {
            return;
        }
        self.go_to(place, line);
    }

    /// Opens a line that the search found. A closed chat comes back first.
    fn open_found(&self, place: Place, line: i64) {
        if self.model.borrow().chat(&place).is_some() {
            self.go_to(place, Some(line));
            return;
        }
        let Place { network, chat } = place.clone();
        self.link.send(Request::Around { network, chat, line, limit: 2 });
        self.found.replace(Some(Target { place, line: Some(line) }));
    }

    /// Opens the found line as soon as its chat is there.
    fn follow_found(&self) {
        let is_here = |target: &mut Target| self.model.borrow().chat(&target.place).is_some();
        let target = self.found.borrow_mut().take_if(is_here);
        if let Some(Target { place, line }) = target {
            self.go_to(place, line);
        }
    }

    /// Opens a chat, and one of its lines if there is one.
    fn go_to(&self, place: Place, line: Option<i64>) {
        self.start_chat(place, line);
        self.enter_chat();
        self.wanted_line.set(line);
        self.follow_line();
    }

    /// Goes to the line, or asks for it with those around it.
    fn follow_line(&self) {
        let Some(line) = self.wanted_line.get() else { return };
        let is_here = match &self.model.borrow().open {
            Some(open) if open.awaits.is_none() => open.has_line(line),
            _ => return,
        };
        if is_here {
            self.wanted_line.take();
            self.conversation.go_to_line(line);
        } else if let Some(request) = self.model.borrow_mut().load_around(line) {
            self.link.send(request);
        }
    }

    /// Shows the search in the place of the chat, or goes back to the chat.
    fn show_search(&self, is_shown: bool) {
        // The search is below the card.
        if is_shown {
            self.close_peek();
        }
        self.show_view();
        self.rest_page(is_shown);
        if !is_shown {
            self.focus_view();
            return;
        }
        let model = self.model.borrow();
        let chats = model.names();
        if let Some(page) = self.shown_page.get() {
            drop(model);
            self.search.start_with(self.page_of(page).filter(), chats);
        } else if let Some(open) = &model.open {
            let (place, people) = (open.place.clone(), open.people());
            drop(model);
            self.search.start(place, people, chats);
        }
    }

    /// Moves the focus to the page or to the field of the open chat.
    fn focus_view(&self) {
        match self.shown_page.get() {
            Some(page) => self.page_of(page).focus(),
            None if self.shows_requests() => self.requests.focus(),
            None => self.conversation.field.focus(),
        }
    }

    /// Passes on what the user wants for a network.
    fn change(&self, request: Request) {
        if let Request::ChangeNetwork { network, settings, .. } = &request {
            self.model.borrow_mut().expect_name(network, &settings.name);
        }
        self.link.send(request);
    }

    /// Shows a network that is new or has changed, and closes the form that has sent it.
    fn show_network(self: &Rc<Self>, name: &str, old: Option<&str>) {
        if let Some(old) = old {
            for place in self.last.borrow_mut().iter_mut().filter(|place| place.network == old) {
                name.clone_into(&mut place.network);
            }
            self.change_memory(|memory| memory.rename_network(old, name));
        }
        if self.setup.waits_for(name) {
            self.setup.reset();
        }
        let needs_connection = self.networks.finish(name);
        self.show_sidebar();
        self.browse_first(name);
        let is_online = |network: &Network| network.state == State::Online;
        if needs_connection && self.model.borrow().network(name).is_some_and(is_online) {
            let toast = adw::Toast::builder()
                .title(gettext("The change needs a new connection"))
                .button_label(gettext("_Reconnect"))
                .action_name("win.connect-network")
                .action_target(&name.to_variant())
                .timeout(RECONNECT_TIME)
                .build();
            self.notices().add_toast(toast);
        }
    }

    /// A new background part has not seen the forms that the user sent to the old one.
    fn release_forms(&self) {
        let is_there = |network: &Network| self.setup.waits_for(&network.name);
        if self.model.borrow().networks.iter().any(is_there) {
            self.setup.reset();
        } else if self.setup.is_waiting() {
            self.setup.release(None);
        }
        self.networks.release();
        if let Some((form, _)) = &*self.history.borrow() {
            form.release();
        }
    }

    /// Moves from the list to the open chat or page, which has the whole window if that is narrow.
    fn enter_chat(&self) {
        self.close_peek();
        self.header.search.set_active(false);
        self.split.set_show_content(true);
        self.focus_view();
    }

    /// Opens a chat for the user, in the place of a page.
    fn start_chat(&self, place: Place, line: Option<i64>) {
        self.leave_page();
        self.load_chat(place, line);
    }

    /// Opens a chat, which stays behind an open page.
    fn load_chat(&self, place: Place, line: Option<i64>) {
        if self.model.borrow().open.as_ref().is_some_and(|open| open.place == place) {
            return;
        }
        self.wanted_line.take();
        self.remember_chat();
        self.show_draft(Pane::Chat, &place);
        self.change_memory(|memory| memory.set_open(Some(&place)));
        let requests = self.model.borrow_mut().open(place, line);
        self.leave_opening();
        for request in requests {
            self.link.send(request);
        }
        self.rows.take();
        self.conversation.clear();
        self.show_members();
        self.follow_requests();
        self.show_chats();
        self.show_header();
        self.show_status();
    }

    /// Keeps the text in the field for its chat, and shows the draft of the next one.
    fn show_draft(&self, pane: Pane, place: &Place) {
        if self.memory.borrow().drafts.is_current(pane, place) {
            return;
        }
        self.keep_drafts();
        let draft = self.memory.borrow().drafts.of(place).to_owned();
        // The field is empty for a moment, which says nothing about the draft of either chat.
        self.memory.borrow_mut().drafts.set_current(pane, None);
        self.talk(pane).0.field.set_text(&draft);
        self.memory.borrow_mut().drafts.set_current(pane, Some(place));
    }

    fn keep_drafts(&self) {
        for pane in Pane::ALL {
            let text = self.talk(pane).0.field.text();
            let mut changed = None;
            self.change_memory(|memory| {
                changed = memory.drafts.keep(pane, &text);
                changed.is_some()
            });
            if let Some(place) = changed {
                self.share_draft(pane, &place, &text);
            }
        }
    }

    /// The same chat can be in both panes, and then both fields have its draft.
    fn share_draft(&self, from: Pane, place: &Place, text: &str) {
        let others = Pane::ALL.into_iter().filter(|pane| *pane != from);
        for pane in others.filter(|pane| self.memory.borrow().drafts.is_current(*pane, place)) {
            self.memory.borrow_mut().drafts.set_current(pane, None);
            self.talk(pane).0.field.set_text(text);
            self.memory.borrow_mut().drafts.set_current(pane, Some(place));
        }
    }

    /// A chat that closes takes its draft with it.
    fn forget_drafts(&self, notice: &Notice) {
        if matches!(notice, Notice::ChatClosed { .. } | Notice::NetworkRemoved { .. }) {
            self.keep_drafts();
            let model = self.model.borrow();
            self.change_memory(|memory| memory.drafts.follow(notice, &model.networks));
        }
    }

    /// Keeps the draft while the user writes it, because a window can end without a warning.
    fn keep_draft_soon(self: &Rc<Self>, pane: Pane) {
        if self.talk(pane).0.field.text().is_empty() {
            // A sent text must not come back.
            self.keep_drafts();
        } else if !self.is_keeping.replace(true) {
            let weak = Rc::downgrade(self);
            glib::timeout_add_local_once(DRAFT_PAUSE, move || {
                if let Some(window) = weak.upgrade() {
                    window.is_keeping.set(false);
                    window.keep_drafts();
                }
            });
        }
    }

    /// Gives a text back that was not sent. It stands above what the user wrote since then.
    fn return_text(&self, place: &Place, text: &str) {
        self.keep_drafts();
        let text = drafts::join(text, self.memory.borrow().drafts.of(place));
        let is_shown = |pane: &Pane| self.memory.borrow().drafts.is_current(*pane, place);
        if let Some(pane) = Pane::ALL.into_iter().find(is_shown) {
            self.talk(pane).0.field.set_text(&text);
            self.keep_drafts();
        } else {
            self.change_memory(|memory| memory.drafts.set(place, &text));
            self.show_chats();
        }
    }

    /// Changes the state that stays after a restart. `change` says whether something is different now.
    fn change_memory(&self, change: impl FnOnce(&mut Memory) -> bool) {
        let mut memory = self.memory.borrow_mut();
        if change(&mut memory) {
            save(&memory);
        }
    }

    /// The next jump offers the chat that the user leaves now.
    fn remember_chat(&self) {
        let Some(place) = self.model.borrow().open.as_ref().map(|open| open.place.clone()) else {
            return;
        };
        let mut last = self.last.borrow_mut();
        last.retain(|other| *other != place);
        last.insert(0, place);
        last.truncate(MOST_CHATS);
    }

    /// Shows the list that goes to a chat by a part of its name.
    fn jump(self: &Rc<Self>) {
        if self.model.borrow().networks.is_empty() || self.frame.visible_dialog().is_some() {
            return;
        }
        let (one, other) = (Rc::downgrade(self), Rc::downgrade(self));
        let search = move |text: &str| {
            let Some(window) = one.upgrade() else { return Vec::new() };
            let model = window.model.borrow();
            let places = jump::find(&model, text, &window.last.borrow());
            let new = jump::to_join(&model, text, places.is_empty());
            let known = places.into_iter().filter_map(|place| {
                let row = jump::row(&model, &place)?;
                Some((Found::Open(place), row))
            });
            let new = new.into_iter().map(|way| {
                let row = jump::row_to_join(&way);
                (Found::Join(way), row)
            });
            known.chain(new).collect()
        };
        let peek = Rc::downgrade(self);
        let run = move |choice| {
            let Some(window) = other.upgrade() else { return };
            match choice {
                Found::Open(place) => window.open_or_join(place),
                Found::Join(way) => window.join(way),
            }
        };
        let jump = Jump::new(search, run, move |choice| {
            let Some(window) = peek.upgrade() else { return };
            match choice {
                Found::Open(place) => window.peek(place),
                Found::Join(way) => window.join(way),
            }
        });
        dialogs::open(&jump.dialog, &self.frame);
        // The list lives as long as its dialog.
        let keep = RefCell::new(Some(Rc::clone(&jump)));
        jump.dialog.connect_closed(move |_| drop(keep.take()));
    }

    /// Goes to a chat, or joins a channel that is not there yet.
    fn open_or_join(&self, place: Place) {
        if self.model.borrow().chat(&place).is_some() {
            self.start_chat(place, None);
            self.enter_chat();
        } else {
            // The channel opens once the user is in it.
            self.link.send(Request::Join {
                network: place.network,
                channel: place.chat,
                password: None,
            });
        }
    }

    /// Shows a chat that the user asked for some time ago.
    fn show_wanted(self: &Rc<Self>, place: Place) {
        // A person who writes stays where they are.
        let is_writing = |pane| !self.talk(pane).0.field.text().trim().is_empty();
        let shown = if self.is_peeking() { Pane::Peek } else { Pane::Chat };
        if self.is_wanted_person(&place) || !is_writing(shown) {
            self.start_chat(place, None);
            self.enter_chat();
            self.show_sidebar();
        }
    }

    fn step(&self, by: isize) {
        let place = {
            let model = self.model.borrow();
            let open = model.open.as_ref().map(|open| &open.place);
            let places = self.listed();
            let index = places.iter().position(|place| Some(place) == open);
            // Without an open chat, the first one is the next.
            index
                .map_or(Some(0), |index| index.checked_add_signed(by))
                .and_then(|index| places.get(index).cloned())
        };
        if let Some(place) = place {
            self.start_chat(place, None);
            self.enter_chat();
        }
    }

    fn show_header(&self) {
        let requests = self.shows_requests().then_some(sidebar::Page::Requests);
        let page = self.shown_page.get().map(sidebar::Page::from).or(requests);
        if let Some(page) = page {
            let (_, title) = page.look();
            self.frame.set_title(Some(&format!("{title} – Halfop")));
            self.header.show(&title, "");
            self.header.show_menu(None);
            return;
        }
        let model = self.model.borrow();
        let Some(place) = model.open.as_ref().map(|open| &open.place) else { return };
        let chat = model.chat(place);
        let name = if place.chat.is_empty() { &place.network } else { &place.chat };
        self.frame.set_title(Some(&format!("{name} – Halfop")));
        self.header.show(name, chat.map_or("", |chat| &chat.topic));
        let network = model.network(&place.network);
        let nick = network.map_or("", |network| &network.nick);
        self.conversation.field.set_chat(&field_hint(place), nick);
        self.show_fonts();
        self.show_writers();
        self.show_lengths();
        self.header.show_menu(if place.chat.is_empty() {
            network.map(|network| Menu::Network(NetworkMenu::of(network)))
        } else {
            // The choices of the menu are for a chat in the list.
            chat.filter(|chat| chat.request.is_none())
                .map(|chat| Menu::Chat(ChatMenu::for_open(place.clone(), chat)))
        });
    }

    fn show_status(&self) {
        match self.problem() {
            Some(problem) => self.explain(&problem),
            None => self.status.hide(),
        }
    }

    /// The most urgent problem of Halfop and of the open network.
    fn problem(&self) -> Option<Problem> {
        let old = Problem {
            text: gettext("Halfop was updated, but its old version still runs"),
            icon: Some("software-update-available-symbolic"),
            action: Some(Action::Restart),
        };
        if self.background.get() == Background::Foreign {
            return Some(if self.restart.get().is_some() {
                // The program on the disk is the wrong one too, so another restart changes nothing.
                let text = gettext("The parts of Halfop do not fit together. Install it again.");
                Problem::warning(text, None)
            } else {
                old
            });
        }
        let model = self.model.borrow();
        if let Some(mistake) = &model.mistake {
            return Some(Problem::warning(mistake::summary(mistake), Some(Action::ShowMistake)));
        }
        let network = model.open.as_ref().and_then(|open| model.network(&open.place.network))?;
        let chat = model.open.as_ref().and_then(|open| model.chat(&open.place));
        // A lost connection is more urgent than an update.
        Problem::of(network, &self.clock.borrow())
            .or_else(|| chat.and_then(Problem::of_channel))
            .or_else(|| (self.background.get() == Background::Old).then_some(old))
    }

    fn restart_background(&self) {
        self.restart.set(Some(Instant::now()));
        self.explain(&Problem::new(gettext("Starting…"), None));
        link::restart();
    }

    /// Does what the user chose for the current problem.
    fn solve(self: &Rc<Self>, action: Action) {
        if action == Action::Restart {
            self.restart_background();
            return;
        }
        let model = self.model.borrow();
        if action == Action::ShowMistake {
            let mistake = model.mistake.clone();
            drop(model);
            if let Some(mistake) = mistake {
                self.mistake.open(&mistake);
            }
            return;
        }
        let Some(place) = model.open.as_ref().map(|open| open.place.clone()) else { return };
        let Some(network) = model.network(&place.network).cloned() else { return };
        drop(model);
        match action {
            Action::Connect => self.networks.choose(&network.name, Choice::Connect),
            Action::EditNick => self.networks.choose(&network.name, Choice::EditNick),
            Action::JoinAnyway => self.link.send(Request::JoinAnyway { network: network.name }),
            Action::Join => self.link.send(Request::Join {
                network: place.network,
                channel: place.chat,
                password: None,
            }),
            Action::EnterPassword => self.ask_for_password(place, false),
            Action::LogIn => {
                let link = self.link.clone();
                let account = network.account.as_ref().unwrap_or(&network.nick);
                let send = move |request| link.send(request);
                dialogs::open(&login::dialog(&network.name, account, send), &self.frame);
            }
            Action::Restart | Action::ShowMistake => {}
        }
    }

    /// Brings the rows of a chat up to date, and returns the number of rows that stay at the top.
    fn fill_rows(&self, pane: Pane) -> usize {
        let (conversation, rows) = self.talk(pane);
        let mut model = self.model.borrow_mut();
        let mut rows = rows.borrow_mut();
        let Some(open) = model.pane_mut(pane) else {
            *rows = Rows::default();
            return 0;
        };
        conversation.set_end(!open.has_newer);
        open.fill(&mut rows, &self.clock.borrow())
    }

    fn show_waiting(&self, pane: Pane) {
        let waiting = self.model.borrow().pane(pane).map_or(0, OpenChat::waiting);
        self.talk(pane).0.field.show_waiting(waiting);
    }

    fn show_changed_lines(&self) {
        for pane in Pane::ALL {
            // Without a chat, the rows of the last one go away.
            if self.model.borrow().pane(pane).is_none_or(OpenChat::is_changed) {
                self.show_lines(pane);
            }
        }
    }

    fn show_lines(&self, pane: Pane) {
        let is_ready = self.model.borrow().pane(pane).is_some_and(|open| open.is_ready);
        let stay = self.fill_rows(pane);
        let (conversation, rows) = self.talk(pane);
        conversation.show(stay, &rows.borrow().list()[stay..], is_ready);
        self.show_waiting(pane);
        conversation.report();
    }

    /// The user sees other messages than before.
    fn moved(&self, pane: Pane) {
        let (conversation, _) = self.talk(pane);
        if conversation.is_near_start() {
            let request = self.model.borrow_mut().load_older(pane, conversation.is_full());
            if let Some(request) = request {
                self.link.send(request);
            }
        }
        if conversation.is_near_end() {
            let request = self.model.borrow_mut().load_newer(pane);
            if let Some(request) = request {
                self.link.send(request);
            }
        }
        self.see(pane);
    }

    /// Whether a visible message in the open chat counts as read. Below the card, nothing does.
    fn can_read_chat(&self) -> bool {
        self.frame.is_active() && !self.is_peeking() && self.shown_page.get().is_none()
    }

    /// Offers the messages below the visible ones, and marks the visible ones as read in the open chat.
    fn see(&self, pane: Pane) {
        let (conversation, _) = self.talk(pane);
        let last = if conversation.follows() { None } else { conversation.last_visible() };
        let is_seen = pane == Pane::Chat && self.can_read_chat();
        let mut model = self.model.borrow_mut();
        let Some(open) = model.pane_mut(pane) else { return };
        if conversation.take_scroll() {
            open.go_on();
        }
        if conversation.follows() || last.is_some() {
            open.reach(last);
        }
        let mut news = News::default();
        for line in open.news() {
            news.first = if news.count == 0 { line.id } else { news.first };
            news.count += 1;
            news.is_for_user |= line.is_mention;
        }
        if open.has_newer {
            // Most of the new messages are not here, but the background part counts them.
            let place = open.place.clone();
            let (unread, mentions) =
                model.chat(&place).map_or((0, 0), |chat| (chat.unread, chat.mentions));
            news = News { count: unread, is_for_user: mentions > 0, ..news };
        }
        conversation.show_news(news);
        if is_seen && let Some(request) = model.see() {
            self.link.send(request);
        }
    }

    fn toggle_people(&self, pane: Pane, first: i64) {
        if let Some(open) = self.model.borrow_mut().pane_mut(pane) {
            open.toggle_people(first);
        }
        self.fill_rows(pane);
        let (conversation, rows) = self.talk(pane);
        conversation.show_in_place(rows.borrow().list());
    }

    fn show_members(&self) {
        let model = self.model.borrow();
        let open = model.open.as_ref().filter(|_| self.shown_page.get().is_none());
        let members = open.map_or(&[][..], |open| &open.members);
        let network = model.open.as_ref().and_then(|open| model.network(&open.place.network));
        let nick = network.map_or("", |network| &network.nick);
        self.members.show(members, nick, &self.memory.borrow().folded_roles);
        self.header.show_people(members.len());
        self.show_side();
    }

    fn show_side(&self) {
        let has_people = self.header.people.is_visible();
        self.side.set_show_sidebar(has_people && self.header.people.is_active());
    }

    /// A narrow window shows the members only for a moment, so that is no choice for later.
    fn remember_side(&self) {
        let is_active = self.header.people.is_active();
        let mut memory = self.memory.borrow_mut();
        if !self.side.is_collapsed() && memory.shows_members != is_active {
            memory.shows_members = is_active;
            save(&memory);
        }
    }

    fn place_in(&self, pane: Pane) -> Option<Place> {
        self.model.borrow().pane(pane).map(|open| open.place.clone())
    }

    /// Sends the text in the field. A long one needs an answer first.
    fn send_text(self: &Rc<Self>, pane: Pane) {
        let Some(place) = self.place_in(pane) else { return };
        let room = self.model.borrow().room(&place);
        let goal = Goal { chat: &place.chat, room };
        match sending::plan(&self.talk(pane).0.field.text(), goal) {
            Plan::Nothing => {}
            Plan::Send(text) => self.send(pane, &place, text),
            Plan::Ask(text) => {
                let weak = Rc::downgrade(self);
                let question = sending::question(&text.clone(), move || {
                    if let Some(window) = weak.upgrade() {
                        window.send(pane, &place, text);
                    }
                });
                dialogs::ask(&question, &self.frame);
            }
            Plan::LongLink(limit) => {
                dialogs::ask(&sending::long_link(limit), &self.frame);
            }
            Plan::TooLong(messages) => {
                dialogs::ask(&sending::refusal(messages), &self.frame);
            }
        }
    }

    fn send(&self, pane: Pane, place: &Place, text: sending::Text) {
        if !self.link.is_open() {
            // The line above the messages says why.
            self.show_problem(&gettext("Not sent, because Halfop does not run in the background"));
            return;
        }
        if pane == Pane::Peek {
            self.model.borrow_mut().answered = Some(place.clone());
        }
        let sending::Text { content, is_plain, .. } = text;
        let Place { network, chat } = place.clone();
        self.link.send(Request::Say { network, chat, text: content, is_plain });
        let (conversation, _) = self.talk(pane);
        conversation.field.clear();
        conversation.go_to_end();
    }

    /// Sends messages again that did not arrive, or forgets them.
    fn settle(&self, pane: Pane, choice: Settle, lines: &[i64]) {
        let Some(place) = self.place_in(pane) else { return };
        for &line in lines {
            let Place { network, chat } = place.clone();
            self.link.send(match choice {
                Settle::SendAgain => Request::SendAgain { network, chat, line },
                Settle::Discard => Request::Discard { network, chat, line },
            });
        }
        self.talk(pane).0.field.focus();
    }

    fn stop_sending(&self, pane: Pane) {
        if let Some(Place { network, chat }) = self.place_in(pane) {
            self.link.send(Request::StopSending { network, chat });
        }
        self.talk(pane).0.field.focus();
    }

    fn add_network(self: &Rc<Self>) {
        let model = self.model.borrow();
        if !model.networks.is_empty() {
            self.networks.add(&model.networks);
        }
    }
}

/// The style that changes only the size of the messages and of the text in the field.
fn text_size() -> gtk::CssProvider {
    let provider = gtk::CssProvider::new();
    if let Some(display) = gtk::gdk::Display::default() {
        let priority = gtk::STYLE_PROVIDER_PRIORITY_APPLICATION;
        gtk::style_context_add_provider_for_display(&display, &provider, priority);
    }
    provider
}

/// The name of the message field of a chat.
fn field_hint(place: &Place) -> String {
    if place.chat.is_empty() {
        gettext("Command, such as /join #fedora")
    } else {
        gettext("Message {chat}").replace("{chat}", &place.chat)
    }
}

/// A full disk costs the user nothing but the look of the next start.
fn save(memory: &Memory) {
    if let Err(error) = memory.save() {
        glib::g_warning!("halfop", "The state of the window was not saved: {error}");
    }
}

fn scrolled(child: &impl IsA<gtk::Widget>) -> gtk::ScrolledWindow {
    gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Never)
        .vexpand(true)
        .child(child)
        .build()
}

fn toolbar_view(bars: &[&gtk::Widget], content: &impl IsA<gtk::Widget>) -> adw::ToolbarView {
    let view = adw::ToolbarView::new();
    for bar in bars {
        view.add_top_bar(*bar);
    }
    view.set_content(Some(content));
    view
}

/// The chat with its members, which a narrow window shows above it.
fn chat_and_members(chat: &gtk::Stack, members: &lists::Members) -> adw::OverlaySplitView {
    let people = gtk::Overlay::builder().child(&scrolled(&members.view)).build();
    people.add_overlay(&members.skeleton.area);
    adw::OverlaySplitView::builder()
        .sidebar_position(gtk::PackType::End)
        // Without this, the members open by themselves when the window becomes wide.
        .pin_sidebar(true)
        .min_sidebar_width(150.0)
        .max_sidebar_width(200.0)
        .sidebar_width_fraction(0.2)
        .content(chat)
        .sidebar(&people)
        .build()
}

/// Both parts of the window. The function gets the width of the list after the user has changed it.
fn list_and_chat(
    list: &adw::ToolbarView,
    chat: &adw::ToolbarView,
    done: impl Fn(f64) + 'static,
) -> adw::NavigationSplitView {
    let split = adw::NavigationSplitView::new();
    let list = width::with_edge(&split, list, done);
    split.set_sidebar(Some(&adw::NavigationPage::new(&list, "Halfop")));
    split.set_content(Some(&adw::NavigationPage::new(chat, &gettext("Chat"))));
    split
}

/// What stands below the bar of a chat: the chat, or something in its place.
fn view_stack(
    conversation: &Conversation,
    search: &SearchPage,
    pages: [&MessagePage; 2],
) -> gtk::Stack {
    let views = gtk::Stack::builder().hhomogeneous(false).vhomogeneous(false).build();
    views.add_named(&conversation.column, Some("chat"));
    views.add_named(&search.view, Some("search"));
    for page in pages {
        views.add_child(&page.view);
    }
    views
}

fn frame(app: &adw::Application, content: &adw::ToastOverlay) -> adw::ApplicationWindow {
    adw::ApplicationWindow::builder()
        .application(app)
        .title("Halfop")
        .width_request(360)
        .height_request(240)
        .content(content)
        .build()
}

/// The pages of the window, which are one text, the form for the first network, and the chats.
fn page_stack(blank: &adw::StatusPage, setup: &Form, chats: &gtk::Overlay) -> gtk::Stack {
    let pages = gtk::Stack::builder().hhomogeneous(false).vhomogeneous(false).build();
    let blank = toolbar_view(&[adw::HeaderBar::new().upcast_ref()], blank);
    pages.add_named(&blank, Some("blank"));
    let title = adw::WindowTitle::new(&gettext("Add a Network"), "");
    setup.bar.set_title_widget(Some(&title));
    pages.add_named(&setup.view, Some("setup"));
    pages.add_named(chats, Some("chats"));
    pages
}

fn menu_bar() -> adw::HeaderBar {
    let menu = gio::Menu::new();
    menu.append(Some(&gettext("_Go to a Chat…")), Some("win.jump"));
    menu.append(Some(&gettext("Add a _Network…")), Some("win.add-network"));
    let end = gio::Menu::new();
    for (label, action) in
        [(gettext("Go _Offline"), "win.go-offline"), (gettext("Go _Online"), "win.go-online")]
    {
        let entry = gio::MenuItem::new(Some(&label), Some(action));
        entry.set_attribute_value("hidden-when", Some(&"action-disabled".to_variant()));
        end.append_item(&entry);
    }
    end.append(Some(&gettext("_Quit and Disconnect")), Some("app.quit"));
    menu.append_section(None, &end);
    let help = gio::Menu::new();
    help.append(Some(&gettext("_Settings")), Some("win.settings"));
    help.append(Some(&gettext("_Keyboard Shortcuts")), Some("win.shortcuts"));
    help.append(Some(&gettext("_About Halfop")), Some("win.about"));
    menu.append_section(None, &help);
    let button = gtk::MenuButton::builder()
        .icon_name("open-menu-symbolic")
        .menu_model(&menu)
        .primary(true)
        .tooltip_text(gettext("Menu (F10)"))
        .build();
    button.update_property(&[gtk::accessible::Property::Label(&gettext("Menu"))]);
    let add = gtk::Button::builder()
        .icon_name("list-add-symbolic")
        .action_name("win.add-network")
        .tooltip_text(gettext("Add a Network"))
        .build();
    add.update_property(&[gtk::accessible::Property::Label(&gettext("Add a Network"))]);
    let bar = adw::HeaderBar::new();
    bar.pack_start(&add);
    bar.pack_end(&button);
    bar
}

/// A narrow window hides the members first, and then shows either the list or the chat.
fn add_breakpoints(
    frame: &adw::ApplicationWindow,
    split: &adw::NavigationSplitView,
    side: &adw::OverlaySplitView,
    topic: &adw::Bin,
    layout: &lists::Layout,
) {
    let new = |width: f64| {
        let breakpoint = adw::Breakpoint::new(adw::BreakpointCondition::new_length(
            adw::BreakpointConditionLengthType::MaxWidth,
            width,
            adw::LengthUnit::Sp,
        ));
        breakpoint.add_setter(side, "collapsed", Some(&true.to_value()));
        breakpoint
    };
    frame.add_breakpoint(new(860.0));
    // Only the last breakpoint that fits applies, so each one has all changes of the wider ones.
    let narrow = |width: f64| {
        let breakpoint = new(width);
        breakpoint.add_setter(split, "collapsed", Some(&true.to_value()));
        let (one, two) = (layout.clone(), layout.clone());
        breakpoint.connect_apply(move |_| one.set_narrow(true));
        breakpoint.connect_unapply(move |_| two.set_narrow(false));
        breakpoint
    };
    frame.add_breakpoint(narrow(600.0));
    let narrowest = narrow(440.0);
    narrowest.add_setter(topic, "visible", Some(&false.to_value()));
    frame.add_breakpoint(narrowest);
}

mod actions;
mod arrival;
mod browsing;
mod closing;
mod deeds;
mod deletion;
mod history;
mod links;
mod list;
mod opening;
mod pages;
mod passwords;
mod peek;
mod people;
mod preferences;
mod requests;
mod saving;
#[cfg(test)]
mod tests;
mod writers;
