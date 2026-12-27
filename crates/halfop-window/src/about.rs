//! What Halfop is, and what helps to find a mistake in it.

/// The libraries that draw the window, with the versions that run.
pub fn libraries() -> String {
    let version = |numbers: [u32; 3]| numbers.map(|number| number.to_string()).join(".");
    let gtk = version([gtk::major_version(), gtk::minor_version(), gtk::micro_version()]);
    let adw = version([adw::major_version(), adw::minor_version(), adw::micro_version()]);
    format!("GTK {gtk}, libadwaita {adw}")
}
