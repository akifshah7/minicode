//! The colours of the window: two themes, a light one and a dark one,
//! built in, and the theme file in which the user can change any colour of
//! either.
//!
//! The file is plain text. A theme starts with its name in brackets, and
//! under it stands one colour per line, as a name, `=` and the colour as
//! `#RRGGBB` (or `#RGB`). Lines that start with `#`, and empty lines, are
//! skipped.
//!
//! ```text
//! [dark]
//! background = #101418
//! comment    = #7F9F7F
//! ```
//!
//! What the file leaves out stays as it is built in, so a file holds only
//! what its owner wanted different; `minicode --print-themes` prints the
//! built-in themes as a file with every colour in it, to start from.
//!
//! A file with a line that cannot be understood is not used at all: both
//! themes are then the built-in ones, and the status line says which line
//! it was. That way a theme is never half what was meant.

use crate::document;
use crate::syntax;
use std::ffi::OsString;
use std::io;
use std::path::{Path, PathBuf};

/// Makes `Theme` from one table: for every colour its field, its name in
/// the theme file, and its value in the light and in the dark theme.
macro_rules! theme {
    ($( $(#[$doc:meta])* $field:ident, $name:literal, $light:literal, $dark:literal; )*) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub struct Theme {
            $( $(#[$doc])* pub $field: u32, )*
        }

        impl Theme {
            pub fn light() -> Theme {
                Theme { $( $field: $light, )* }
            }

            pub fn dark() -> Theme {
                Theme { $( $field: $dark, )* }
            }
        }

        /// Every colour of a theme: its name in the theme file, and where
        /// it is in a `Theme`. In the order of the fields.
        const COLOURS: &[(&str, fn(&mut Theme) -> &mut u32)] = &[
            $( ($name, |theme| &mut theme.$field), )*
        ];
    };
}

theme! {
    bg, "background", 0xFFFFFF, 0x1E1F22;
    fg, "text", 0x1A1A1A, 0xD6D6D6;
    current_line, "current-line", 0xEEF2FB, 0x2A2D33;
    selection, "selection", 0xA9CDF5, 0x264F78;
    caret, "cursor", 0x000000, 0xFFFFFF;
    /// Behind the bracket at the cursor and behind its partner, with a
    /// line around each.
    bracket, "bracket", 0xFFE39A, 0x4D4420;
    bracket_edge, "bracket-edge", 0xC98A00, 0xC9A227;
    /// The same for a bracket that has no partner.
    bracket_alone, "lone-bracket", 0xF9CFCB, 0x5A1F1F;
    bracket_alone_edge, "lone-bracket-edge", 0xD00000, 0xF14C4C;
    /// Behind every place where the text of the find bar occurs.
    find_hit, "find-hit", 0xFFEE99, 0x53360F;
    /// Behind the one of them the cursor is at, with a line around it.
    find_current, "current-find-hit", 0xFFC57A, 0x7D3218;
    find_current_edge, "current-find-hit-edge", 0xD9730D, 0xE8A33D;
    /// Behind an option of the find bar that is switched on.
    find_on, "find-option-on", 0xCFE0F7, 0x33415A;
    gutter_bg, "line-numbers-background", 0xE8E8E8, 0x25262A;
    gutter_fg, "line-numbers", 0x7A7A7A, 0x7D8088;
    gutter_current, "current-line-number", 0x1A1A1A, 0xD6D6D6;
    bar_track, "scroll-bar", 0xF1F1F1, 0x25262A;
    bar_thumb, "scroll-bar-thumb", 0xC2C2C2, 0x4A4D55;
    bar_thumb_held, "scroll-bar-thumb-held", 0x8F8F8F, 0x6E727B;
    status_bg, "status-background", 0xE8E8E8, 0x2B2D31;
    status_fg, "status-text", 0x1A1A1A, 0xD6D6D6;
    status_note, "status-note", 0x1F5A99, 0x6CB6FF;
    status_alarm, "status-warning", 0xB3261E, 0xFF7B72;
    status_edge, "status-edge", 0xC8C8C8, 0x3C3F45;
    tab_bar, "tab-bar", 0xDCDCDC, 0x2B2D31;
    /// Names and close crosses of the tabs that are not the active one.
    tab_fg, "tab-text", 0x5A5A5A, 0x9A9DA5;
    tab_edge, "tab-edge", 0xC2C2C2, 0x3C3F45;
    /// The line along the top of the active tab.
    tab_accent, "active-tab-line", 0x1F5A99, 0x4E9AF0;
    /// The dot on a tab with unsaved changes.
    tab_unsaved, "unsaved-dot", 0xD9730D, 0xE8A33D;
    /// Behind the close cross the mouse is on.
    tab_hover, "tab-close-hover", 0xC2C2C2, 0x4A4D55;
    tree_bg, "tree-background", 0xF3F3F3, 0x232427;
    /// Behind the row of the file in the active tab.
    tree_active, "tree-active-file", 0xCFE0F7, 0x2F3B4D;
    /// Behind the row the mouse is on.
    tree_hover, "tree-hover", 0xE2E2E2, 0x2E3035;
    // The colours of the text itself, by what it is (see `syntax::Kind`).
    comment, "comment", 0x2F7F3A, 0x6A9955;
    string, "string", 0xA31515, 0xCE9178;
    escape, "escape", 0xC2185B, 0xD7BA7D;
    /// Numbers and named values such as `true` and `MAX_SIZE`.
    number, "number", 0xB35900, 0xB5CEA8;
    keyword, "keyword", 0x0033B3, 0x569CD6;
    type_name, "type", 0x00707A, 0x4EC9B0;
    function, "function", 0x6F42C1, 0xDCDCAA;
    /// Attributes, macros, preprocessor lines, decorators, lifetimes.
    meta, "attribute", 0x7A6200, 0xC586C0;
    /// The name of a member in JSON, and the text of a Markdown link.
    key, "member-name", 0x0451A5, 0x9CDCFE;
    /// Also underlined, so that it does not rest on a colour alone.
    error, "error", 0xD00000, 0xFF6B68;
    heading, "heading", 0x0033B3, 0x569CD6;
    strong, "strong", 0xB35900, 0xE8A33D;
    emphasis, "emphasis", 0x6F42C1, 0xC586C0;
    code, "code", 0x00707A, 0x4EC9B0;
    url, "address", 0x2F7F3A, 0x6A9955;
    marker, "marker", 0xC2185B, 0xD16D9E;
    quote, "quote", 0x5F6B7A, 0x9AA5B1;
}

/// A line of explanation that the printed theme file has above each of
/// these colours.
const HEADINGS: &[(&str, &str)] = &[
    ("background", "The text area."),
    (
        "bracket",
        "The bracket at the cursor and its partner, and one that has none.",
    ),
    (
        "find-hit",
        "What the find bar found, the hit the cursor is at, and an option that is on.",
    ),
    ("line-numbers-background", "The line numbers."),
    ("scroll-bar", "The scroll bars."),
    ("status-background", "The status line."),
    ("tab-bar", "The tabs."),
    ("tree-background", "The file tree."),
    ("comment", "The text, by what it is."),
    ("heading", "Markdown."),
];

impl Theme {
    /// The colour of text of the given kind.
    pub fn syntax(&self, kind: syntax::Kind) -> u32 {
        use syntax::Kind;
        match kind {
            Kind::Plain => self.fg,
            Kind::Comment => self.comment,
            Kind::String => self.string,
            Kind::Escape => self.escape,
            Kind::Number | Kind::Constant => self.number,
            Kind::Keyword => self.keyword,
            Kind::Type => self.type_name,
            Kind::Function => self.function,
            Kind::Meta | Kind::Lifetime => self.meta,
            Kind::Key | Kind::Link => self.key,
            Kind::Error => self.error,
            Kind::Heading => self.heading,
            Kind::Strong => self.strong,
            Kind::Emphasis => self.emphasis,
            Kind::Code => self.code,
            Kind::Url => self.url,
            Kind::Marker => self.marker,
            Kind::Quote => self.quote,
        }
    }
}

/// Which of the two themes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Which {
    #[default]
    Light,
    Dark,
}

impl Which {
    /// The name as it stands in the theme file and in the settings.
    pub fn name(self) -> &'static str {
        match self {
            Which::Light => "light",
            Which::Dark => "dark",
        }
    }

    pub fn named(name: &str) -> Option<Which> {
        [Which::Light, Which::Dark]
            .into_iter()
            .find(|which| which.name() == name)
    }

    pub fn other(self) -> Which {
        match self {
            Which::Light => Which::Dark,
            Which::Dark => Which::Light,
        }
    }
}

/// A colour as the theme file writes it: `#RRGGBB`, or `#RGB` for
/// `#RRGGBB` with every digit doubled.
fn colour(text: &str) -> Option<u32> {
    let digits = text.strip_prefix('#')?;
    if !digits.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let value = u32::from_str_radix(digits, 16).ok()?;
    match digits.len() {
        6 => Some(value),
        3 => {
            let (r, g, b) = (value >> 8 & 0xF, value >> 4 & 0xF, value & 0xF);
            Some((r << 16 | g << 8 | b) * 0x11)
        }
        _ => None,
    }
}

/// What is wrong with a theme file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Problem {
    /// The first line that is wrong, counted from 1.
    pub line: usize,
    pub why: String,
    /// How many more lines are wrong.
    pub more: usize,
}

impl std::fmt::Display for Problem {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "line {}: {}", self.line, self.why)?;
        match self.more {
            0 => Ok(()),
            1 => write!(f, ", and 1 more line is wrong"),
            more => write!(f, ", and {more} more lines are wrong"),
        }
    }
}

/// The two themes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Themes {
    pub light: Theme,
    pub dark: Theme,
}

impl Themes {
    pub fn built_in() -> Themes {
        Themes {
            light: Theme::light(),
            dark: Theme::dark(),
        }
    }

    pub fn get(&self, which: Which) -> Theme {
        match which {
            Which::Light => self.light,
            Which::Dark => self.dark,
        }
    }

    /// The themes that a theme file with this text describes: the
    /// built-in ones with the colours changed that the file names.
    pub fn parse(text: &str) -> Result<Themes, Problem> {
        let mut themes = Themes::built_in();
        let mut theme: Option<Which> = None;
        let mut wrong: Vec<(usize, String)> = Vec::new();
        for (number, line) in text.lines().enumerate() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            if let Err(why) = themes.take_line(line, &mut theme) {
                wrong.push((number + 1, why));
            }
        }
        match wrong.first() {
            None => Ok(themes),
            Some((line, why)) => Err(Problem {
                line: *line,
                why: why.clone(),
                more: wrong.len() - 1,
            }),
        }
    }

    fn take_line(&mut self, line: &str, theme: &mut Option<Which>) -> Result<(), String> {
        if let Some(rest) = line.strip_prefix('[') {
            let name = rest.strip_suffix(']').unwrap_or(rest).trim();
            let named = Which::named(&name.to_ascii_lowercase()).filter(|_| rest.ends_with(']'));
            *theme = Some(named.ok_or(format!(
                "{line:?} is not a theme (the themes are [light] and [dark])"
            ))?);
            return Ok(());
        }
        let Some((name, value)) = line.split_once('=') else {
            return Err(format!(
                "{line:?} is neither a theme such as [dark] nor a colour such as text = #D6D6D6"
            ));
        };
        let (name, value) = (name.trim(), value.trim());
        let wanted = name.to_ascii_lowercase().replace('_', "-");
        let Some((_, place)) = COLOURS.iter().find(|(known, _)| *known == wanted) else {
            return Err(format!("{name:?} is not the name of a colour"));
        };
        let Some(value) = colour(value) else {
            return Err(format!("{value:?} is not a colour (write it as #RRGGBB)"));
        };
        let target = match theme {
            Some(Which::Light) => &mut self.light,
            Some(Which::Dark) => &mut self.dark,
            None => {
                return Err(format!(
                    "{name:?} is in no theme (put [light] or [dark] above it)"
                ));
            }
        };
        *place(target) = value;
        Ok(())
    }

    /// The themes as a theme file that names every colour.
    pub fn to_text(&self) -> String {
        let mut out = String::from(
            "# The colours of minicode. This file holds two themes, [light] and [dark];\n\
             # Ctrl+T switches between them. A colour is written #RRGGBB. A line that\n\
             # starts with # is a comment. Colours that are left out stay as they are\n\
             # built in. If a line is wrong, the file is not used and the status line\n\
             # says which line it was. The file is read when minicode starts and again\n\
             # every time the theme is switched.\n",
        );
        let width = COLOURS
            .iter()
            .map(|(name, _)| name.len())
            .max()
            .unwrap_or(0);
        for which in [Which::Light, Which::Dark] {
            let mut theme = self.get(which);
            out.push_str(&format!("\n[{}]\n", which.name()));
            for (name, place) in COLOURS {
                if let Some((_, heading)) = HEADINGS.iter().find(|(first, _)| first == name) {
                    out.push_str(&format!("# {heading}\n"));
                }
                out.push_str(&format!("{name:width$} = #{:06X}\n", *place(&mut theme)));
            }
        }
        out
    }
}

/// Where the themes in use come from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Source {
    /// No theme file was asked for.
    BuiltIn,
    /// The theme file.
    File(PathBuf),
    /// There is no theme file where it would be.
    NoFile(PathBuf),
    /// The theme file cannot be used, for the reason given.
    Broken(PathBuf, String),
}

impl Source {
    /// What is wrong with the theme file, in words fit for the status
    /// line; `None` when nothing is. A file that is not there is nothing
    /// wrong.
    #[cfg(test)]
    pub fn trouble(&self) -> Option<&str> {
        match self {
            Source::Broken(_, why) => Some(why),
            _ => None,
        }
    }

    /// Where the themes come from, in a few words.
    pub fn words(&self) -> String {
        match self {
            Source::BuiltIn => "built in".to_string(),
            Source::File(file) => format!("from {}", file.display()),
            Source::NoFile(file) => format!("built in (there is no {})", file.display()),
            Source::Broken(_, why) => format!("built in. {why}"),
        }
    }
}

/// Reads the theme file `file`, if one is given. Whatever is wrong with
/// it, there are themes to draw with afterwards: the built-in ones.
pub fn load(file: Option<&Path>) -> (Themes, Source) {
    let Some(file) = file else {
        return (Themes::built_in(), Source::BuiltIn);
    };
    let broken = |why: String| (Themes::built_in(), Source::Broken(file.to_path_buf(), why));
    let bytes = match std::fs::read(file) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            return (Themes::built_in(), Source::NoFile(file.to_path_buf()));
        }
        Err(e) => {
            return broken(format!(
                "The theme file cannot be read: {}",
                document::reason(&e)
            ));
        }
    };
    let text = match String::from_utf8(bytes) {
        Ok(text) => text,
        Err(e) => {
            let bytes = e.as_bytes();
            let line = 1 + bytes[..e.utf8_error().valid_up_to()]
                .iter()
                .filter(|&&b| b == b'\n')
                .count();
            return broken(format!("Theme file line {line}: it is not UTF-8 text"));
        }
    };
    match Themes::parse(&text) {
        Ok(themes) => (themes, Source::File(file.to_path_buf())),
        Err(problem) => broken(format!("Theme file {problem}")),
    }
}

/// Where the theme file is when nothing else is asked for:
/// `minicode/themes` in the folder for a user's settings, which is
/// `$XDG_CONFIG_HOME` and without that `~/.config`. `None` when neither is
/// known.
pub fn default_path(config_home: Option<OsString>, home: Option<OsString>) -> Option<PathBuf> {
    let absolute = |dir: Option<OsString>| dir.map(PathBuf::from).filter(|dir| dir.is_absolute());
    let config = absolute(config_home).or_else(|| Some(absolute(home)?.join(".config")))?;
    Some(config.join("minicode").join("themes"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::tests::TestDir;

    #[test]
    fn the_built_in_themes_come_back_from_their_own_file() {
        let built_in = Themes::built_in();
        let text = built_in.to_text();
        assert_eq!(Themes::parse(&text), Ok(built_in.clone()));
        // Every colour is in the file once for each theme, under a name
        // of small letters and hyphens that no other colour has.
        for (at, (name, _)) in COLOURS.iter().enumerate() {
            assert!(
                name.bytes().all(|b| b.is_ascii_lowercase() || b == b'-'),
                "{name}"
            );
            assert!(
                COLOURS[..at].iter().all(|(other, _)| other != name),
                "{name}"
            );
            let lines = text
                .lines()
                .filter(|line| line.split('=').next().unwrap().trim() == *name);
            assert_eq!(lines.count(), 2, "{name}");
        }
        assert_eq!(COLOURS.len(), 50);
        for (first, _) in HEADINGS {
            assert!(COLOURS.iter().any(|(name, _)| name == first), "{first}");
        }
        assert_ne!(built_in.light, built_in.dark);
        assert_eq!(built_in.get(Which::Dark), Theme::dark());
        assert_eq!(Which::Light.other(), Which::Dark);
        assert_eq!(Which::named("dark"), Some(Which::Dark));
        assert_eq!(Which::named("Dark"), None);
    }

    #[test]
    fn a_file_changes_the_colours_it_names_and_no_others() {
        let text = "# My colours.\n\
                    [dark]\n\
                    background = #101418\n\
                    \n\
                      comment=#7f9f7f  \n\
                    Line_Numbers = #abc\n\
                    [light]\n\
                    text = #000000\n\
                    text = #222222\n\
                    [ Dark ]\n\
                    string = #FFAA00\n";
        let themes = Themes::parse(text).expect("a good file");
        let dark = Theme {
            bg: 0x101418,
            comment: 0x7F9F7F,
            gutter_fg: 0xAABBCC,
            string: 0xFFAA00,
            ..Theme::dark()
        };
        assert_eq!(themes.dark, dark);
        let light = Theme {
            fg: 0x222222,
            ..Theme::light()
        };
        assert_eq!(themes.light, light, "the later of two lines counts");
        // A file with nothing in it changes nothing.
        assert_eq!(Themes::parse(""), Ok(Themes::built_in()));
        assert_eq!(Themes::parse("# nothing\n[dark]\n"), Ok(Themes::built_in()));
    }

    #[test]
    fn a_line_that_is_wrong_is_named_with_its_number_and_the_reason() {
        let problem = |text: &str| Themes::parse(text).expect_err("a bad file").to_string();
        assert_eq!(
            problem("[dark]\ncomment = #7F9F7F\nstring = orange\n"),
            "line 3: \"orange\" is not a colour (write it as #RRGGBB)"
        );
        for colour in [
            "#12345", "#1234567", "123456", "#GGGGGG", "#12 456", "", "#+12345",
        ] {
            assert_eq!(
                problem(&format!("[light]\ntext = {colour}\n")),
                format!("line 2: {colour:?} is not a colour (write it as #RRGGBB)")
            );
        }
        assert_eq!(
            problem("[dark]\n\ncommnt = #7F9F7F\n"),
            "line 3: \"commnt\" is not the name of a colour"
        );
        assert_eq!(
            problem("text = #000000\n[dark]\n"),
            "line 1: \"text\" is in no theme (put [light] or [dark] above it)"
        );
        assert_eq!(
            problem("[blue]\ntext = #000000\n"),
            "line 1: \"[blue]\" is not a theme (the themes are [light] and [dark]), \
             and 1 more line is wrong",
            "what follows it is in no theme either"
        );
        assert_eq!(
            problem("[dark\n"),
            "line 1: \"[dark\" is not a theme (the themes are [light] and [dark])"
        );
        assert_eq!(
            problem("[dark]\ntext #000000\n"),
            "line 2: \"text #000000\" is neither a theme such as [dark] nor a colour \
             such as text = #D6D6D6"
        );
        // The first wrong line is named, and how many more there are.
        assert_eq!(
            problem("[dark]\ntext = #000\nstring = red\ncomment = green\nnumber = blue\n"),
            "line 3: \"red\" is not a colour (write it as #RRGGBB), and 2 more lines are wrong"
        );
    }

    #[test]
    fn a_theme_file_that_cannot_be_used_leaves_the_built_in_themes() {
        let dir = TestDir::new("theme-files");
        let file = dir.file("themes");
        assert_eq!(load(None), (Themes::built_in(), Source::BuiltIn));
        // Not there: nothing is wrong.
        let (themes, source) = load(Some(&file));
        assert_eq!(themes, Themes::built_in());
        assert_eq!(source, Source::NoFile(file.clone()));
        assert_eq!(source.trouble(), None);
        // A good file.
        std::fs::write(&file, "[light]\nbackground = #FFFFF0\n").unwrap();
        let (themes, source) = load(Some(&file));
        assert_eq!(themes.light.bg, 0xFFFFF0);
        assert_eq!(source, Source::File(file.clone()));
        assert_eq!(source.trouble(), None);
        assert_eq!(source.words(), format!("from {}", file.display()));
        // One bad line, and none of the file counts: also not the good
        // lines, and not the other theme.
        std::fs::write(
            &file,
            "[light]\nbackground = #FFFFF0\n[dark]\nbackground = black\n",
        )
        .unwrap();
        let (themes, source) = load(Some(&file));
        assert_eq!(themes, Themes::built_in());
        assert_eq!(
            source.trouble().unwrap(),
            "Theme file line 4: \"black\" is not a colour (write it as #RRGGBB)"
        );
        // Not text.
        std::fs::write(&file, b"[dark]\ntext = #000000\n\xFF\xFE\n").unwrap();
        let (themes, source) = load(Some(&file));
        assert_eq!(themes, Themes::built_in());
        assert_eq!(
            source.trouble().unwrap(),
            "Theme file line 3: it is not UTF-8 text"
        );
        // Not a file.
        let (themes, source) = load(Some(&dir.0));
        assert_eq!(themes, Themes::built_in());
        let trouble = source.trouble().unwrap();
        assert!(
            trouble.starts_with("The theme file cannot be read: "),
            "{trouble}"
        );
    }

    #[test]
    fn the_theme_file_is_kept_with_the_users_other_settings() {
        let at = |config: Option<&str>, home: Option<&str>| {
            default_path(config.map(OsString::from), home.map(OsString::from))
        };
        assert_eq!(
            at(Some("/c"), Some("/home/me")),
            Some(PathBuf::from("/c/minicode/themes"))
        );
        assert_eq!(
            at(None, Some("/home/me")),
            Some(PathBuf::from("/home/me/.config/minicode/themes"))
        );
        assert_eq!(
            at(Some("relative"), Some("/home/me")),
            Some(PathBuf::from("/home/me/.config/minicode/themes"))
        );
        assert_eq!(at(None, None), None);
    }

    /// How far apart two colours are in brightness, as the ratio that the
    /// rules for readable web pages use: 1 for the same, 21 for black on
    /// white.
    fn contrast(a: u32, b: u32) -> f64 {
        let light = |colour: u32| {
            let part = |shift: u32| {
                let c = (colour >> shift & 0xFF) as f64 / 255.0;
                if c <= 0.03928 {
                    c / 12.92
                } else {
                    ((c + 0.055) / 1.055).powf(2.4)
                }
            };
            0.2126 * part(16) + 0.7152 * part(8) + 0.0722 * part(0)
        };
        let (a, b) = (light(a), light(b));
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    }

    #[test]
    fn every_kind_of_text_can_be_read_in_both_built_in_themes() {
        assert!((contrast(0x000000, 0xFFFFFF) - 21.0).abs() < 0.01);
        for (which, theme) in [("light", Theme::light()), ("dark", Theme::dark())] {
            let text = [
                ("text", theme.fg),
                ("comment", theme.comment),
                ("string", theme.string),
                ("escape", theme.escape),
                ("number", theme.number),
                ("keyword", theme.keyword),
                ("type", theme.type_name),
                ("function", theme.function),
                ("attribute", theme.meta),
                ("member-name", theme.key),
                ("error", theme.error),
                ("heading", theme.heading),
                ("strong", theme.strong),
                ("emphasis", theme.emphasis),
                ("code", theme.code),
                ("address", theme.url),
                ("marker", theme.marker),
                ("quote", theme.quote),
            ];
            for (name, colour) in text {
                // On the page, on the line of the cursor, selected, and
                // where the find bar found something.
                for (ground, least) in [
                    (theme.bg, 4.5),
                    (theme.current_line, 4.0),
                    (theme.selection, 2.5),
                    (theme.find_hit, 3.0),
                    (theme.find_current, 2.5),
                ] {
                    let ratio = contrast(colour, ground);
                    assert!(
                        ratio >= least,
                        "{which}: {name} #{colour:06X} on #{ground:06X} is {ratio:.2}"
                    );
                }
            }
            for (name, colour, ground, least) in [
                ("line-numbers", theme.gutter_fg, theme.gutter_bg, 3.0),
                (
                    "current-line-number",
                    theme.gutter_current,
                    theme.gutter_bg,
                    4.5,
                ),
                ("status-text", theme.status_fg, theme.status_bg, 4.5),
                ("status-note", theme.status_note, theme.status_bg, 4.5),
                ("status-warning", theme.status_alarm, theme.status_bg, 4.5),
                ("tab-text", theme.tab_fg, theme.tab_bar, 4.5),
                ("text in the tree", theme.fg, theme.tree_bg, 4.5),
                ("text on the active file", theme.fg, theme.tree_active, 4.5),
                ("text on a bracket", theme.fg, theme.bracket, 4.5),
                ("text on a lone bracket", theme.fg, theme.bracket_alone, 4.5),
                ("text on an option that is on", theme.fg, theme.find_on, 4.5),
                ("an option that is off", theme.tab_fg, theme.status_bg, 4.5),
                ("find-hit", theme.find_hit, theme.bg, 1.15),
                // The hit the cursor is at is told from the others by the
                // line around it more than by its ground.
                ("current-find-hit", theme.find_current, theme.find_hit, 1.2),
                (
                    "current-find-hit-edge",
                    theme.find_current_edge,
                    theme.find_hit,
                    2.0,
                ),
                ("cursor", theme.caret, theme.bg, 4.5),
                ("selection", theme.selection, theme.bg, 1.3),
                ("current-line", theme.current_line, theme.bg, 1.08),
            ] {
                let ratio = contrast(colour, ground);
                assert!(
                    ratio >= least,
                    "{which}: {name} #{colour:06X} on #{ground:06X} is {ratio:.2}"
                );
            }
        }
    }
}
