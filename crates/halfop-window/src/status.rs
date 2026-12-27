//! Shows a problem with one action. It is a banner above a chat, or a page while there is no chat.

use adw::prelude::*;

/// The banner above a chat.
#[derive(Clone, Debug)]
pub struct StatusBanner(pub adw::Banner);

impl StatusBanner {
    /// `press` runs when the user chooses the action.
    pub fn new(press: impl Fn() + 'static) -> Self {
        // The text can be from a server.
        let banner = adw::Banner::builder().use_markup(false).build();
        banner.connect_button_clicked(move |_| press());
        Self(banner)
    }

    pub fn show(&self, text: &str, action: Option<&str>) {
        if !self.0.is_revealed() || self.0.title() != text {
            self.0
                .upcast_ref::<gtk::Widget>()
                .announce(text, gtk::AccessibleAnnouncementPriority::Medium);
        }
        self.0.set_title(text);
        self.0.set_button_label(action);
        self.0.set_revealed(true);
    }

    pub fn hide(&self) {
        self.0.set_revealed(false);
    }
}

/// The page of a window that has nothing else to show.
#[derive(Clone, Debug)]
pub struct StatusPage {
    pub page: adw::StatusPage,
    button: gtk::Button,
}

impl StatusPage {
    /// `press` runs when the user chooses the action.
    pub fn new(press: impl Fn() + 'static) -> Self {
        let button = gtk::Button::builder()
            .halign(gtk::Align::Center)
            .css_classes(["pill", "suggested-action"])
            .build();
        button.connect_clicked(move |_| press());
        let page = adw::StatusPage::builder().css_classes(["compact"]).child(&button).build();
        Self { page, button }
    }

    pub fn show(&self, icon: Option<&str>, text: &str, action: Option<&str>) {
        self.button.announce(text, gtk::AccessibleAnnouncementPriority::Medium);
        self.page.set_icon_name(icon);
        self.page.set_title(text);
        self.button.set_label(action.unwrap_or_default());
        self.button.set_visible(action.is_some());
    }
}
