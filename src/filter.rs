//! Which files find in the whole folder looks in, as its files box says:
//! `*.rs, !tests/`.
//!
//! The box holds rules with commas between them, each written as a line
//! of a `.gitignore` is (`ignore.rs`): `*.rs` is a name at any depth,
//! `src/app` a path below the folder that is searched, `tests/` folders
//! only, and `*`, `?`, `[a-z]` and `**` stand for what they stand for
//! there. A rule that starts with `!` names what is left out; the others
//! name what is looked in, and with none of those every file is. A
//! folder that is named stands for all that is in it. What is left out
//! stays out, whatever else names it and wherever in the box it stands.
//! A comma that belongs to a name has a backslash before it.
//!
//! Unlike a `.gitignore`, the box is read strictly: a rule that cannot
//! mean what was meant makes the whole filter one that is not used, and
//! `Filter::read` says what is wrong with it.

use crate::ignore::Rule;

#[derive(Debug, Default)]
pub struct Filter {
    /// What is looked in. Empty: everything.
    only: Vec<Rule>,
    /// What is left out.
    not: Vec<Rule>,
}

/// The rules in `text`, as they are written between its commas.
fn split(text: &str) -> Vec<&str> {
    let mut rules = Vec::new();
    let mut start = 0;
    let mut escaped = false;
    for (at, c) in text.char_indices() {
        match c {
            ',' if !escaped => {
                rules.push(&text[start..at]);
                start = at + 1;
            }
            _ => escaped = c == '\\' && !escaped,
        }
    }
    rules.push(&text[start..]);
    rules
}

impl Filter {
    /// Reads what the box says. A box with nothing in it, or nothing
    /// but blanks and commas, is the filter that looks in every file.
    pub fn read(text: &str) -> Result<Filter, String> {
        let mut filter = Filter::default();
        for written in split(text) {
            let written = written.trim();
            if written.is_empty() {
                continue;
            }
            let (not, rule) = match written.strip_prefix('!') {
                Some(rule) => (true, rule.trim_start()),
                None => (false, written),
            };
            let rule = Rule::strict(rule).map_err(|flaw| format!("\"{written}\": {flaw}"))?;
            match not {
                true => filter.not.push(rule),
                false => filter.only.push(rule),
            }
        }
        Ok(filter)
    }

    /// Whether the filter looks in every file.
    pub fn is_empty(&self) -> bool {
        self.only.is_empty() && self.not.is_empty()
    }

    /// Whether only what is named is looked in.
    pub fn picks(&self) -> bool {
        !self.only.is_empty()
    }

    /// Whether `path` is left out: its names below the folder that is
    /// searched, top to bottom, and whether it is a folder.
    pub fn leaves_out(&self, path: &[&str], folder: bool) -> bool {
        self.not.iter().any(|rule| rule.names(path, folder))
    }

    /// Whether `path` is named as something to look in.
    pub fn takes(&self, path: &[&str], folder: bool) -> bool {
        self.only.iter().any(|rule| rule.names(path, folder))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Whether the file at `path` is looked in, going down to it from
    /// the top as the walk through a folder does.
    fn looked_in(filter: &str, path: &str) -> bool {
        let filter = Filter::read(filter).expect("a filter that can be read");
        let names: Vec<&str> = path.split('/').collect();
        let mut inside = !filter.picks();
        for depth in 1..names.len() {
            if filter.leaves_out(&names[..depth], true) {
                return false;
            }
            inside |= filter.takes(&names[..depth], true);
        }
        !filter.leaves_out(&names, false) && (inside || filter.takes(&names, false))
    }

    #[test]
    fn what_is_named_is_looked_in_and_what_a_bang_names_is_left_out() {
        for path in ["main.rs", "src/app/results.rs", "tests/it.rs", "notes.md"] {
            assert!(looked_in("", path), "{path}");
            assert!(looked_in(" , ,", path), "{path}");
        }
        assert!(looked_in("*.rs", "main.rs"));
        assert!(looked_in("*.rs", "src/app/results.rs"));
        assert!(!looked_in("*.rs", "notes.md"));
        assert!(!looked_in("*.rs", "src/main.rs.orig"));
        // Several: any of them.
        assert!(looked_in("*.rs, *.md", "notes.md"));
        assert!(looked_in("*.rs,*.md", "src/main.rs"));
        assert!(!looked_in("*.rs, *.md", "Cargo.toml"));
        // Only what is left out is said: everything else is looked in.
        assert!(looked_in("!tests/", "src/main.rs"));
        assert!(looked_in("!tests/", "tests"), "a file of that name");
        assert!(!looked_in("!tests/", "tests/it.rs"));
        assert!(!looked_in("!tests/", "packages/auth/tests/job/job.rs"));
        assert!(!looked_in("! *.md", "notes.md"));
        // Both, in either order: what is left out stays out.
        for filter in ["*.rs, !tests/", "!tests/, *.rs"] {
            assert!(looked_in(filter, "src/main.rs"), "{filter}");
            assert!(!looked_in(filter, "tests/it.rs"), "{filter}");
            assert!(!looked_in(filter, "src/notes.md"), "{filter}");
        }
        assert!(!looked_in("tests/it.rs, !tests/", "tests/it.rs"));
        assert!(!looked_in("src/, !*.md", "src/notes.md"));
    }

    #[test]
    fn a_folder_that_is_named_stands_for_all_that_is_in_it() {
        assert!(looked_in("src/", "src/main.rs"));
        assert!(looked_in("src/", "src/app/results.rs"));
        assert!(looked_in("src", "src/app/results.rs"));
        assert!(looked_in("src/", "packages/auth/src/job/job.rs"));
        assert!(!looked_in("src/", "tests/it.rs"));
        assert!(!looked_in("src/", "src"), "a file of that name");
        // With a slash in it, a path from the folder that is searched.
        assert!(looked_in("/src", "src/main.rs"));
        assert!(!looked_in("/src", "packages/auth/src/job/job.rs"));
        assert!(looked_in("src/app", "src/app/results.rs"));
        assert!(!looked_in("src/app", "src/main.rs"));
        assert!(!looked_in("src/app", "old/src/app/results.rs"));
        assert!(looked_in("src/*.rs", "src/main.rs"));
        assert!(!looked_in("src/*.rs", "src/app/results.rs"));
        assert!(looked_in("src/**/*.rs", "src/app/results.rs"));
        assert!(looked_in(
            "**/job/*_parser.rs",
            "packages/auth/src/job/job_parser.rs"
        ));
        // Capitals are not small letters.
        assert!(!looked_in("*.RS", "main.rs"));
        assert!(looked_in("*.[rR][sS]", "MAIN.RS"));
    }

    #[test]
    fn a_comma_in_a_name_has_a_backslash_before_it() {
        assert_eq!(split("a, b ,,c"), ["a", " b ", "", "c"]);
        assert_eq!(split("a\\,b,c"), ["a\\,b", "c"]);
        assert_eq!(split("a\\\\,b"), ["a\\\\", "b"]);
        assert_eq!(split(""), [""]);
        assert!(looked_in("one\\,two.txt", "one,two.txt"));
        assert!(!looked_in("one\\,two.txt", "one"));
        assert!(looked_in("one,two.txt", "one"));
    }

    #[test]
    fn a_filter_that_cannot_mean_anything_says_what_is_wrong_with_it() {
        let wrong = |text: &str| Filter::read(text).expect_err(text);
        assert_eq!(wrong("*.rs, [a-z.rs"), "\"[a-z.rs\": [ is not closed");
        assert_eq!(wrong("!"), "\"!\": it names nothing");
        assert_eq!(wrong("*.rs, ! , x"), "\"!\": it names nothing");
        assert_eq!(wrong("/"), "\"/\": it names nothing");
        assert_eq!(wrong("src\\"), "\"src\\\": \\ has nothing after it");
        assert_eq!(
            wrong("../other/*.rs"),
            "\"../other/*.rs\": .. is not a name below the folder"
        );
        assert_eq!(wrong("!./x"), "\"!./x\": . is not a name below the folder");
        assert_eq!(
            wrong("v[9-0]"),
            "\"v[9-0]\": [9-0] has no letters: 0 comes before 9"
        );
        // The braces of other programs: the comma in them has cut the
        // rule in two by the time it is read.
        assert_eq!(
            wrong("*.{rs,md}"),
            "\"*.{rs\": { is not understood: name each, as in \"*.rs, *.md\""
        );
        // The first that is wrong is the one that is named.
        assert_eq!(wrong("[x, !"), "\"[x\": [ is not closed");
        // Signs that are letters when a backslash says so.
        assert!(looked_in("\\[x\\{", "[x{"));
        assert!(looked_in("\\!important", "!important"));
        assert!(Filter::read("..rs, a..b, ...").is_ok(), "dots in a name");
        assert!(Filter::read("").unwrap().is_empty());
        assert!(!Filter::read("!x").unwrap().is_empty());
        assert!(!Filter::read("!x").unwrap().picks());
        assert!(Filter::read("x").unwrap().picks());
    }
}
