//! The keywords in the settings window, and the form for one of them.

use std::cell::RefCell;
use std::rc::{Rc, Weak};

use adw::prelude::*;
use gettextrs::gettext;
use halfop_link::{Keyword, Network};

use super::Rows;
use crate::form::{Fields, Form, entry, switch, text};

/// Where a keyword counts, with the name that the user reads.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Scope {
    network: Option<String>,
    channel: Option<String>,
}

impl Scope {
    fn of(keyword: &Keyword) -> Self {
        Self { network: keyword.network.clone(), channel: keyword.channel.clone() }
    }

    fn name(&self) -> String {
        match (&self.network, &self.channel) {
            (Some(network), Some(channel)) => gettext("{channel} on {network}")
                .replace("{channel}", channel)
                .replace("{network}", network),
            (Some(network), None) => gettext("All of {network}").replace("{network}", network),
            (None, Some(channel)) => channel.clone(),
            (None, None) => gettext("Everywhere"),
        }
    }

    /// All places that the user can choose. The place of an old keyword stays, although its channel can be gone.
    fn all(networks: &[Network], old: Option<&Self>) -> Vec<Self> {
        let mut scopes = vec![Self::default()];
        for network in networks {
            let name = Some(network.name.clone());
            scopes.push(Self { network: name.clone(), channel: None });
            let channels = network.chats.iter().filter(|chat| chat.is_channel);
            scopes.extend(channels.map(|channel| Self {
                network: name.clone(),
                channel: Some(channel.name.clone()),
            }));
        }
        if let Some(old) = old.filter(|old| !scopes.contains(old)) {
            scopes.push(old.clone());
        }
        scopes
    }
}

pub struct Keywords {
    pub group: adw::PreferencesGroup,
    dialog: adw::PreferencesDialog,
    settings: Rc<Rows>,
    add: adw::ButtonRow,
    rows: RefCell<Vec<(Keyword, adw::ActionRow)>>,
    networks: RefCell<Vec<Network>>,
    this: Weak<Self>,
}

impl Keywords {
    pub(super) fn new(dialog: &adw::PreferencesDialog, settings: &Rc<Rows>) -> Rc<Self> {
        let add = adw::ButtonRow::builder()
            .title(gettext("A_dd a Keyword…"))
            .use_underline(true)
            .start_icon_name("list-add-symbolic")
            .build();
        let group = adw::PreferencesGroup::builder()
            .title(gettext("Keywords"))
            .description(gettext("A message with one of these words counts as a mention"))
            .build();
        group.add(&add);
        Rc::new_cyclic(|this: &Weak<Self>| {
            let weak = this.clone();
            add.connect_activated(move |_| {
                if let Some(keywords) = weak.upgrade() {
                    keywords.edit(None);
                }
            });
            Self {
                group,
                dialog: dialog.clone(),
                settings: Rc::clone(settings),
                add,
                rows: RefCell::default(),
                networks: RefCell::default(),
                this: this.clone(),
            }
        })
    }

    pub fn set_networks(&self, networks: &[Network]) {
        self.networks.replace(networks.to_vec());
    }

    pub fn show(&self, keywords: &[Keyword]) {
        if self.rows.borrow().iter().map(|(keyword, _)| keyword).eq(keywords) {
            return;
        }
        for (_, row) in self.rows.take() {
            self.group.remove(&row);
        }
        self.group.remove(&self.add);
        for keyword in keywords {
            let row = self.row(keyword);
            self.group.add(&row);
            self.rows.borrow_mut().push((keyword.clone(), row));
        }
        self.group.add(&self.add);
    }

    fn row(&self, keyword: &Keyword) -> adw::ActionRow {
        let place = Scope::of(keyword).name();
        let subtitle = if keyword.is_pattern {
            gettext("{place}, regular expression").replace("{place}", &place)
        } else {
            place
        };
        let row = adw::ActionRow::builder()
            .title(&keyword.text)
            .subtitle(subtitle)
            .use_markup(false)
            .activatable(true)
            .build();
        let remove = gtk::Button::builder()
            .icon_name("user-trash-symbolic")
            .tooltip_text(gettext("Remove"))
            .valign(gtk::Align::Center)
            .css_classes(["flat"])
            .build();
        let name = gettext("Remove {keyword}").replace("{keyword}", &keyword.text);
        remove.update_property(&[gtk::accessible::Property::Label(&name)]);
        let (weak, old) = (self.this.clone(), keyword.clone());
        remove.connect_clicked(move |_| {
            if let Some(keywords) = weak.upgrade() {
                keywords.remove(&old);
            }
        });
        row.add_suffix(&remove);
        row.add_suffix(&gtk::Image::from_icon_name("go-next-symbolic"));
        let (weak, old) = (self.this.clone(), keyword.clone());
        row.connect_activated(move |_| {
            if let Some(keywords) = weak.upgrade() {
                keywords.edit(Some(&old));
            }
        });
        row
    }

    /// Replaces a keyword, adds one without an old one, or removes one without a new one.
    fn change(&self, old: Option<&Keyword>, new: Option<Keyword>) {
        self.settings.change(|preferences| {
            let keywords = &mut preferences.notifications.keywords;
            let place = keywords.iter().position(|keyword| Some(keyword) == old);
            match (place, new) {
                (Some(place), Some(new)) => keywords[place] = new,
                (Some(place), None) => drop(keywords.remove(place)),
                (None, Some(new)) => keywords.push(new),
                (None, None) => {}
            }
        });
        let keywords = self.settings.current.borrow().notifications.keywords.clone();
        self.show(&keywords);
    }

    fn remove(&self, keyword: &Keyword) {
        self.change(Some(keyword), None);
        let title = gettext("{keyword} is removed").replace("{keyword}", &keyword.text);
        let toast = adw::Toast::builder()
            .title(title)
            .use_markup(false)
            .button_label(gettext("_Undo"))
            .build();
        let (weak, old) = (self.this.clone(), keyword.clone());
        toast.connect_button_clicked(move |_| {
            if let Some(keywords) = weak.upgrade() {
                keywords.change(None, Some(old.clone()));
            }
        });
        self.dialog.add_toast(toast);
    }

    /// Opens the form for a new keyword or for an old one.
    fn edit(&self, old: Option<&Keyword>) {
        let word = entry(&gettext("_Word or words"));
        let is_pattern = switch(&gettext("_Regular expression"));
        is_pattern.set_subtitle(&gettext("Such as bug [0-9]+ for all numbers"));
        let scopes = Scope::all(&self.networks.borrow(), old.map(Scope::of).as_ref());
        let names: Vec<_> = scopes.iter().map(Scope::name).collect();
        let names: Vec<_> = names.iter().map(String::as_str).collect();
        let place = adw::ComboRow::builder()
            .title(gettext("Counts _in"))
            .use_underline(true)
            .model(&gtk::StringList::new(&names))
            .build();
        let fields = Fields::new(&[word.upcast_ref(), is_pattern.upcast_ref(), place.upcast_ref()]);
        let (title, action) = if old.is_some() {
            (gettext("Edit Keyword"), gettext("Sa_ve"))
        } else {
            (gettext("Add a Keyword"), gettext("_Add"))
        };
        let form = Form::new(&[fields], &action);
        if let Some(old) = old {
            word.set_text(&old.text);
            is_pattern.set_active(old.is_pattern);
            let chosen = scopes.iter().position(|scope| *scope == Scope::of(old));
            place.set_selected(chosen.and_then(|place| u32::try_from(place).ok()).unwrap_or(0));
        }
        let read = {
            let (word, is_pattern) = (word.clone(), is_pattern.clone());
            move || {
                let scope = scopes.get(place.selected() as usize).cloned().unwrap_or_default();
                let Scope { network, channel } = scope;
                Keyword { text: text(&word), is_pattern: is_pattern.is_active(), network, channel }
            }
        };
        let check = {
            let (form, word, read) = (form.clone(), word.clone(), read.clone());
            move || {
                let keyword = read();
                let problem = keyword.compile().err();
                form.button.set_sensitive(problem.is_none());
                // An empty form is not wrong yet.
                let wrong = problem.filter(|_| !keyword.text.is_empty());
                let wrong: Vec<_> =
                    wrong.map(|text| (word.clone().upcast(), text)).into_iter().collect();
                form.check(&wrong);
            }
        };
        check();
        let changed = check.clone();
        word.connect_changed(move |_| changed());
        is_pattern.connect_active_notify(move |_| check());
        let dialog = form.dialog(&title);
        let button = form.button.clone();
        word.connect_entry_activated(move |_| {
            button.activate();
        });
        let (weak, old, open) = (self.this.clone(), old.cloned(), dialog.downgrade());
        form.button.connect_clicked(move |_| {
            if let (Some(keywords), Some(dialog)) = (weak.upgrade(), open.upgrade()) {
                keywords.change(old.as_ref(), Some(read()));
                dialog.close();
            }
        });
        dialog.present(Some(&self.dialog));
    }
}
