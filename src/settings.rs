//! The choices that are remembered from one run to the next whatever is
//! opened: which theme is in use, and what the files box of find in the
//! whole folder said the last time the folder was searched.
//!
//! They are kept in a small text file beside the session, one per line
//! after a first line that says what the file is:
//!
//! ```text
//! minicode settings 1
//! theme dark
//! find-files *.rs, !tests/
//! ```
//!
//! Unlike the session, which is written when minicode quits and read only
//! when no file is named, the settings are written the moment one of them
//! changes and read at every start. A line that is not known is passed
//! over, since a later version may have written it. A file that is not a
//! settings file, or names a theme that does not exist, is not used. The
//! files box is taken as it is written, and is read by the panel that
//! shows it, which says so if it cannot be used.

use crate::document;
use crate::session;
use crate::theme::Which;
use std::ffi::OsString;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

const HEADER: &str = "minicode settings 1";

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Settings {
    pub theme: Which,
    /// The files box of find in the whole folder. Empty: every file.
    pub find_files: String,
}

impl Settings {
    pub fn to_text(&self) -> String {
        let mut text = format!("{HEADER}\ntheme {}\n", self.theme.name());
        if !self.find_files.is_empty() {
            text += &format!("find-files {}\n", self.find_files);
        }
        text
    }

    pub fn parse(text: &str) -> Result<Settings, String> {
        let mut lines = text.lines();
        if lines.next() != Some(HEADER) {
            return Err("it is not a settings file".to_string());
        }
        let mut settings = Settings::default();
        for line in lines {
            if let Some(name) = line.strip_prefix("theme ") {
                settings.theme =
                    Which::named(name.trim()).ok_or(format!("there is no theme {name:?}"))?;
            } else if let Some(files) = line.strip_prefix("find-files ") {
                settings.find_files = files.trim().to_string();
            }
        }
        Ok(settings)
    }

    /// Reads the settings kept in `file`. When there are none yet they
    /// are the ones a first start has.
    pub fn load(file: &Path) -> Result<Settings, String> {
        match std::fs::read(file) {
            Ok(bytes) => Settings::parse(&String::from_utf8_lossy(&bytes)),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Settings::default()),
            Err(e) => Err(document::reason(&e)),
        }
    }

    /// Keeps the settings in `file`, in place of the ones that were
    /// there. The file is replaced in one step, as a saved document is.
    pub fn save(&self, file: &Path) -> Result<(), String> {
        if let Some(folder) = file.parent().filter(|f| !f.as_os_str().is_empty()) {
            std::fs::create_dir_all(folder).map_err(|e| document::reason(&e))?;
        }
        let text = self.to_text();
        document::replace_file(file, |mut out| {
            out.write_all(text.as_bytes())?;
            out.sync_all()?;
            Ok(text.len() as u64)
        })?;
        Ok(())
    }
}

/// Where the settings are kept when nothing else is asked for:
/// `minicode/settings`, in the folder the session is kept in.
pub fn default_path(state_home: Option<OsString>, home: Option<OsString>) -> Option<PathBuf> {
    Some(session::default_path(state_home, home)?.with_file_name("settings"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::tests::TestDir;

    #[test]
    fn the_settings_are_a_few_lines_of_text() {
        let dark = Settings {
            theme: Which::Dark,
            ..Settings::default()
        };
        assert_eq!(dark.to_text(), "minicode settings 1\ntheme dark\n");
        assert_eq!(Settings::parse(&dark.to_text()), Ok(dark.clone()));
        assert_eq!(
            Settings::parse("minicode settings 1\ntheme light\n"),
            Ok(Settings::default())
        );
        // What a first start has, and what a later version may add.
        assert_eq!(Settings::default().theme, Which::Light);
        assert_eq!(
            Settings::parse("minicode settings 1\nzoom 2\ntheme dark\nfont big\n"),
            Ok(dark)
        );
        // The files box of find in the whole folder, as it was written.
        let filtered = Settings {
            theme: Which::Light,
            find_files: "*.rs, !tests/".to_string(),
        };
        assert_eq!(
            filtered.to_text(),
            "minicode settings 1\ntheme light\nfind-files *.rs, !tests/\n"
        );
        assert_eq!(Settings::parse(&filtered.to_text()), Ok(filtered));
        assert_eq!(
            Settings::parse("minicode settings 1\nfind-files  [a-z \r\n")
                .unwrap()
                .find_files,
            "[a-z",
            "one that cannot be used is the panel's to complain about"
        );
        assert_eq!(
            Settings::parse("minicode settings 1\nfind-files \n"),
            Ok(Settings::default())
        );
    }

    #[test]
    fn a_file_that_is_not_one_is_not_used() {
        for text in ["", "theme dark\n", "minicode session 1\ntheme dark\n"] {
            assert_eq!(
                Settings::parse(text),
                Err("it is not a settings file".to_string()),
                "{text:?}"
            );
        }
        assert_eq!(
            Settings::parse("minicode settings 1\ntheme blue\n"),
            Err("there is no theme \"blue\"".to_string())
        );
    }

    #[test]
    fn the_settings_are_kept_in_a_file_beside_the_session() {
        let dir = TestDir::new("settings");
        let file = dir.file("state/minicode/settings");
        assert_eq!(Settings::load(&file), Ok(Settings::default()), "none yet");
        let dark = Settings {
            theme: Which::Dark,
            find_files: "src/".to_string(),
        };
        dark.save(&file).expect("the folders are made");
        assert_eq!(Settings::load(&file), Ok(dark));
        Settings::default().save(&file).unwrap();
        assert_eq!(Settings::load(&file), Ok(Settings::default()));
        std::fs::write(&file, "something else").unwrap();
        assert!(Settings::load(&file).is_err());

        let at = |state: Option<&str>, home: Option<&str>| {
            default_path(state.map(OsString::from), home.map(OsString::from))
        };
        assert_eq!(
            at(Some("/s"), Some("/home/me")),
            Some(PathBuf::from("/s/minicode/settings"))
        );
        assert_eq!(
            at(None, Some("/home/me")),
            Some(PathBuf::from("/home/me/.local/state/minicode/settings"))
        );
        assert_eq!(at(None, None), None);
    }
}
