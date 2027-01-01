//! The app's license, and the notices of the software inside it.

/// The file that goes along with every copy of the app.
pub const FILE: &str = "Licenses.txt";
pub const TEXT: &str = concat!(
    "TOKEN USAGE\n\n",
    include_str!("../LICENSE"),
    "\n",
    include_str!("../docs/licenses/THIRD-PARTY.txt")
);

/// The Windows download is a single program, so it puts the file beside itself.
#[cfg(any(windows, test))]
pub(crate) fn keep_in(folder: &std::path::Path) {
    let file = folder.join(FILE);
    if std::fs::read(&file).is_ok_and(|kept| kept == TEXT.as_bytes()) {
        return;
    }
    let _ = std::fs::write(file, TEXT);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_installed_copy_gets_the_notices_of_its_own_version() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join(FILE);
        keep_in(folder.path());
        assert_eq!(std::fs::read_to_string(&file).unwrap(), TEXT);
        std::fs::write(&file, "from an older version").unwrap();
        keep_in(folder.path());
        assert_eq!(std::fs::read_to_string(&file).unwrap(), TEXT);
        // A folder that is not there is no reason to stop the app.
        keep_in(&folder.path().join("missing"));
    }

    #[test]
    fn the_text_names_the_app_its_font_and_its_packages() {
        for part in [
            "Copyright (c) 2026 Chirag Vijay",
            "SIL OPEN FONT LICENSE",
            "Robin Ebers",
            "gpui 0.3.0",
        ] {
            assert!(TEXT.contains(part), "{part}");
        }
    }
}
