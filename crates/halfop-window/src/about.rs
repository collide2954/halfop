//! What Halfop is, and what helps to find a mistake in it.

use gettextrs::gettext;
use halfop_crash::Reports;

/// The libraries that draw the window, with the versions that run.
pub fn libraries() -> String {
    let version = |numbers: [u32; 3]| numbers.map(|number| number.to_string()).join(".");
    let gtk = version([gtk::major_version(), gtk::minor_version(), gtk::micro_version()]);
    let adw = version([adw::major_version(), adw::minor_version(), adw::micro_version()]);
    format!("GTK {gtk}, libadwaita {adw}")
}

/// Its page "Troubleshooting" has the reports of the last crashes, with a button that copies them.
pub fn dialog(reports: Option<&Reports>) -> adw::AboutDialog {
    let crashes = reports.map_or_default(Reports::read);
    adw::AboutDialog::builder()
        .application_name("Halfop")
        .application_icon(crate::ID)
        .version(env!("CARGO_PKG_VERSION"))
        .developer_name("collide2954")
        .comments(gettext("Chat on IRC and stay connected"))
        .website(env!("CARGO_PKG_REPOSITORY"))
        .license_type(gtk::License::Gpl30)
        .debug_info(details(&halfop_crash::versions(), &libraries(), &crashes))
        .debug_info_filename("halfop-details.txt")
        .build()
}

/// The text for whoever looks for a mistake. It has no private data, and stays in English for this reader.
fn details(versions: &str, libraries: &str, crashes: &[String]) -> String {
    let head = format!("{versions}\n{libraries}\n");
    if crashes.is_empty() {
        return format!("{head}\nNo crashes\n");
    }
    crashes.iter().fold(head, |text, crash| format!("{text}\n{crash}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::screen;

    #[test]
    fn the_details_have_the_versions_and_then_the_newest_crash() {
        let versions = ("Halfop 1 on Linux", "GTK 4");
        assert_eq!(
            details(versions.0, versions.1, &[]),
            "Halfop 1 on Linux\nGTK 4\n\nNo crashes\n"
        );
        let crashes = ["second\n".to_owned(), "first\n".to_owned()];
        assert_eq!(
            details(versions.0, versions.1, &crashes),
            "Halfop 1 on Linux\nGTK 4\n\nsecond\n\nfirst\n"
        );
    }

    #[gtk::test]
    #[ignore = "needs a display"]
    fn the_dialog_says_what_halfop_is_and_what_crashed() {
        screen::start();
        let folder = tempfile::tempdir().unwrap();
        std::fs::write(folder.path().join("1.txt"), "The window crashed\n").unwrap();
        let dialog = dialog(Some(&Reports::in_folder(folder.path().to_owned())));
        assert_eq!(dialog.version(), env!("CARGO_PKG_VERSION"));
        assert_eq!(dialog.website(), "https://github.com/collide2954/halfop");
        assert_eq!(dialog.license_type(), gtk::License::Gpl30);
        assert!(dialog.debug_info().ends_with("\n\nThe window crashed\n"));
        // The repository takes no reports of this kind.
        assert!(dialog.issue_url().is_empty() && dialog.support_url().is_empty());
    }
}
