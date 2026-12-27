//! Shows a problem with one action. It is a line above a chat, or a page while there is no chat.

use adw::prelude::*;

#[derive(Clone, Debug)]
pub struct Status {
    pub area: gtk::Box,
    text: gtk::Label,
    button: gtk::Button,
}

impl Status {
    /// The line above a chat. `press` runs when the user chooses the action.
    pub fn line(press: impl Fn() + 'static) -> Self {
        let area = gtk::Box::builder().spacing(12).visible(false).css_classes(["status"]).build();
        let status = Self::new(area, &["flat", "action"], press);
        status.text.set_xalign(0.0);
        status.text.set_hexpand(true);
        status.button.set_valign(gtk::Align::Start);
        status
    }

    /// The page of a window that has nothing else to show.
    pub fn page(press: impl Fn() + 'static) -> Self {
        let area = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(18)
            .valign(gtk::Align::Center)
            .margin_start(24)
            .margin_end(24)
            .margin_bottom(24)
            .css_classes(["form"])
            .build();
        let status = Self::new(area, &["suggested-action"], press);
        status.text.set_justify(gtk::Justification::Center);
        status.button.set_halign(gtk::Align::Center);
        status
    }

    fn new(area: gtk::Box, button_classes: &[&str], press: impl Fn() + 'static) -> Self {
        let text =
            gtk::Label::builder().wrap(true).accessible_role(gtk::AccessibleRole::Status).build();
        let button = gtk::Button::builder().css_classes(button_classes).visible(false).build();
        button.connect_clicked(move |_| press());
        area.append(&text);
        area.append(&button);
        Self { area, text, button }
    }

    pub fn show(&self, text: &str, action: Option<&str>) {
        self.text.set_text(text);
        self.button.set_label(action.unwrap_or_default());
        self.button.set_visible(action.is_some());
        self.area.set_visible(true);
    }

    pub fn hide(&self) {
        self.area.set_visible(false);
    }
}
