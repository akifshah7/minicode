//! What a `.gitignore` file leaves out, for the quick opener and for
//! find in the whole folder: build output and the like should not be
//! among the files that are offered, or searched.
//!
//! The rules are those of git. A line names what is left out; `#` starts
//! a remark, and `!` before a line takes back what earlier lines left
//! out. Of all the lines that name a path, the last one counts. A line
//! with a slash in it, other than at its end, is a path below the folder
//! the file is in; one without is a name, at any depth. A slash at the
//! end means folders only. In a name `*` stands for any letters, `?` for
//! one, `[a-z]` for one of those and `[!a-z]` for one that is not, none
//! of them for a slash; a backslash takes the meaning off the sign after
//! it. `**` in place of a name stands for any number of folders.
//!
//! Left undone: the named sets of letters (`[[:alpha:]]`), which are
//! read as the letters they are written with.
//!
//! A `.gitignore` is read however it is written: a set that is never
//! closed is a bracket and some letters. What a person types as a rule,
//! into the files box of find in the whole folder (`filter.rs`), is read
//! strictly instead (`Rule::strict`), and what is wrong with it is said.

/// The rules of one `.gitignore` file.
#[derive(Debug, Default)]
pub struct Rules {
    rules: Vec<Rule>,
}

/// One rule: a line of such a file.
#[derive(Debug)]
pub struct Rule {
    /// The line starts with `!`: what it names is not left out.
    keeps: bool,
    /// It ends with a slash: it names folders only.
    folders_only: bool,
    /// It has a slash elsewhere: it is laid on the whole path below the
    /// folder of the file, not on the name alone.
    whole_path: bool,
    parts: Vec<Part>,
}

/// What stands between two slashes of a rule.
#[derive(Debug)]
enum Part {
    /// `**`: any number of folders, none among them.
    Any,
    Name(Vec<Piece>),
}

#[derive(Debug)]
enum Piece {
    Char(char),
    /// `?`
    One,
    /// `*`
    Run,
    /// `[a-z]`, and with `not` `[!a-z]`.
    Set {
        not: bool,
        spans: Vec<(char, char)>,
    },
}

impl Piece {
    fn is(&self, c: char) -> bool {
        match self {
            Piece::Char(own) => *own == c,
            Piece::One => true,
            Piece::Run => false,
            Piece::Set { not, spans } => {
                spans.iter().any(|&(from, to)| from <= c && c <= to) != *not
            }
        }
    }
}

/// The pieces of one name of a rule. What is wrong with the name, for a
/// reader that minds, goes into `flaw`, if nothing is there yet.
fn pieces(text: &str, flaw: &mut Option<String>) -> Vec<Piece> {
    let chars: Vec<char> = text.chars().collect();
    let mut pieces = Vec::new();
    let mut at = 0;
    let mut wrong = |what: String| {
        flaw.get_or_insert(what);
    };
    while at < chars.len() {
        let c = chars[at];
        at += 1;
        match c {
            '\\' if at < chars.len() => {
                pieces.push(Piece::Char(chars[at]));
                at += 1;
            }
            '\\' => {
                wrong("\\ has nothing after it".to_string());
                pieces.push(Piece::Char(c));
            }
            '{' | '}' => {
                wrong(format!(
                    "{c} is not understood: name each, as in \"*.rs, *.md\""
                ));
                pieces.push(Piece::Char(c));
            }
            '?' => pieces.push(Piece::One),
            '*' => {
                if !matches!(pieces.last(), Some(Piece::Run)) {
                    pieces.push(Piece::Run);
                }
            }
            '[' => match set(&chars[at..]) {
                Some((piece, used)) => {
                    if let Piece::Set { spans, .. } = &piece
                        && let Some((from, to)) = spans.iter().find(|(from, to)| from > to)
                    {
                        wrong(format!(
                            "[{from}-{to}] has no letters: {to} comes before {from}"
                        ));
                    }
                    pieces.push(piece);
                    at += used;
                }
                // Never closed: a bracket like any other letter.
                None => {
                    wrong("[ is not closed".to_string());
                    pieces.push(Piece::Char('['));
                }
            },
            c => pieces.push(Piece::Char(c)),
        }
    }
    pieces
}

/// Reads a set of letters, from after its `[`. Returns it and how many
/// characters it took, its `]` among them; nothing if there is no `]`.
fn set(chars: &[char]) -> Option<(Piece, usize)> {
    let mut at = 0;
    let not = matches!(chars.first(), Some('!' | '^'));
    at += usize::from(not);
    let mut spans = Vec::new();
    let first = at;
    loop {
        let mut c = *chars.get(at)?;
        at += 1;
        match c {
            // Right after the `[` it is a letter of the set.
            ']' if at - 1 > first => return Some((Piece::Set { not, spans }, at)),
            '\\' => {
                c = *chars.get(at)?;
                at += 1;
            }
            _ => {}
        }
        // `a-z`, but not the `-` in `a-]`.
        let to = match (chars.get(at), chars.get(at + 1)) {
            (Some('-'), Some(&to)) if to != ']' => {
                at += 2;
                if to == '\\' {
                    at += 1;
                    *chars.get(at - 1)?
                } else {
                    to
                }
            }
            _ => c,
        };
        spans.push((c, to));
    }
}

/// Whether `name` is what `pieces` describe.
fn fits(pieces: &[Piece], name: &[char]) -> bool {
    let (mut p, mut n) = (0, 0);
    // The last `*`, and how much of the name it has been tried with.
    let mut back: Option<(usize, usize)> = None;
    while n < name.len() {
        match pieces.get(p) {
            Some(Piece::Run) => {
                back = Some((p, n));
                p += 1;
            }
            Some(piece) if piece.is(name[n]) => {
                p += 1;
                n += 1;
            }
            _ => match back {
                // The `*` takes one letter more.
                Some((star, taken)) => {
                    back = Some((star, taken + 1));
                    p = star + 1;
                    n = taken + 1;
                }
                None => return false,
            },
        }
    }
    pieces[p..].iter().all(|piece| matches!(piece, Piece::Run))
}

/// Whether the names of `path`, top to bottom, are what `parts` describe.
fn lay(parts: &[Part], path: &[&str]) -> bool {
    match parts.split_first() {
        None => path.is_empty(),
        // At the end: everything inside, but not the folder itself.
        Some((Part::Any, [])) => !path.is_empty(),
        Some((Part::Any, rest)) => (0..=path.len()).any(|skip| lay(rest, &path[skip..])),
        Some((Part::Name(pieces), rest)) => match path.split_first() {
            Some((name, below)) => {
                let name: Vec<char> = name.chars().collect();
                fits(pieces, &name) && lay(rest, below)
            }
            None => false,
        },
    }
}

impl Rule {
    /// Reads one line of the file. Nothing for an empty line or a remark.
    fn read(line: &str) -> Option<Rule> {
        let mut text = line.strip_suffix('\r').unwrap_or(line);
        // Spaces at the end do not count, unless a backslash says so.
        while text.ends_with(' ') && !text.ends_with("\\ ") {
            text = &text[..text.len() - 1];
        }
        if text.starts_with('#') {
            return None;
        }
        let keeps = text.starts_with('!');
        text = &text[usize::from(keeps)..];
        let rule = Rule::of(text, &mut None);
        (!rule.parts.is_empty()).then_some(Rule { keeps, ..rule })
    }

    /// Reads a rule that a person typed, without the `!` it may start
    /// with and the blanks around it, and says what is wrong with one
    /// that cannot mean what was meant.
    pub fn strict(text: &str) -> Result<Rule, String> {
        let mut flaw = None;
        let rule = Rule::of(text, &mut flaw);
        if let Some(flaw) = flaw {
            return Err(flaw);
        }
        if rule.parts.is_empty() {
            return Err("it names nothing".to_string());
        }
        // The folder above the one that is searched, and the like.
        if let Some(dots) = text.split('/').find(|part| matches!(*part, "." | "..")) {
            return Err(format!("{dots} is not a name below the folder"));
        }
        Ok(rule)
    }

    /// The rule that `text` is, from after the `!`.
    fn of(mut text: &str, flaw: &mut Option<String>) -> Rule {
        let folders_only = text.ends_with('/');
        text = &text[..text.len() - usize::from(folders_only)];
        let whole_path = text.contains('/');
        let parts: Vec<Part> = text
            .split('/')
            .filter(|part| !part.is_empty())
            .map(|part| match part {
                "**" => Part::Any,
                part => Part::Name(pieces(part, flaw)),
            })
            .collect();
        Rule {
            keeps: false,
            folders_only,
            whole_path,
            parts,
        }
    }

    /// Whether the rule names `path`, which is below the folder of the
    /// file, top to bottom, and is a folder or not.
    pub fn names(&self, path: &[&str], folder: bool) -> bool {
        if self.folders_only && !folder {
            return false;
        }
        match (&self.parts[..], path.last()) {
            _ if self.whole_path => lay(&self.parts, path),
            ([Part::Any], _) => true,
            ([Part::Name(pieces)], Some(name)) => {
                let name: Vec<char> = name.chars().collect();
                fits(pieces, &name)
            }
            _ => false,
        }
    }
}

impl Rules {
    /// Reads the text of a `.gitignore` file.
    pub fn read(text: &str) -> Rules {
        Rules {
            rules: text.lines().filter_map(Rule::read).collect(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.rules.is_empty()
    }

    /// What the file says about `path`, which is given by its names
    /// below the folder of the file, top to bottom: `Some(true)` that it
    /// is left out, `Some(false)` that it is not, whatever a file
    /// further up says, and `None` nothing at all.
    pub fn leaves_out(&self, path: &[&str], folder: bool) -> Option<bool> {
        let rule = self
            .rules
            .iter()
            .rev()
            .find(|rule| rule.names(path, folder))?;
        Some(!rule.keeps)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What `rules` say about `path`; a path that ends in a slash is a
    /// folder.
    fn out(rules: &str, path: &str) -> Option<bool> {
        let folder = path.ends_with('/');
        let names: Vec<&str> = path.trim_end_matches('/').split('/').collect();
        Rules::read(rules).leaves_out(&names, folder)
    }

    #[test]
    fn a_name_is_left_out_at_any_depth_and_a_path_only_where_it_says() {
        assert_eq!(out("target", "target/"), Some(true));
        assert_eq!(out("target", "target"), Some(true));
        assert_eq!(out("target", "deep/down/target/"), Some(true));
        assert_eq!(out("target", "targets/"), None);
        assert_eq!(out("target", "my-target"), None);
        // With a slash at the front or in the middle it is a path.
        assert_eq!(out("/target", "target/"), Some(true));
        assert_eq!(out("/target", "deep/target/"), None);
        assert_eq!(out("doc/build", "doc/build/"), Some(true));
        assert_eq!(out("doc/build", "sub/doc/build/"), None);
        assert_eq!(out("doc/build", "build/"), None);
        // A slash at the end: folders only.
        assert_eq!(out("build/", "build/"), Some(true));
        assert_eq!(out("build/", "build"), None);
        assert_eq!(out("build/", "sub/build/"), Some(true));
        assert_eq!(out("/build/", "sub/build/"), None);
        assert_eq!(out("doc/build/", "doc/build"), None);
    }

    #[test]
    fn stars_question_marks_and_sets_stand_for_letters_but_not_for_a_slash() {
        assert_eq!(out("*.o", "main.o"), Some(true));
        assert_eq!(out("*.o", "src/deep/main.o"), Some(true));
        assert_eq!(out("*.o", ".o"), Some(true));
        assert_eq!(out("*.o", "main.obj"), None);
        assert_eq!(out("*", ".hidden"), Some(true));
        assert_eq!(out("a*b*c", "abc"), Some(true));
        assert_eq!(out("a*b*c", "a-b-b-c"), Some(true));
        assert_eq!(out("a*b*c", "a-b-b"), None);
        assert_eq!(
            out("a**b", "a-b"),
            Some(true),
            "two stars in a name are one"
        );
        assert_eq!(out("doc/*.txt", "doc/notes.txt"), Some(true));
        assert_eq!(out("doc/*.txt", "doc/old/notes.txt"), None);
        assert_eq!(out("file?.txt", "file1.txt"), Some(true));
        assert_eq!(out("file?.txt", "file.txt"), None);
        assert_eq!(out("file?.txt", "file12.txt"), None);
        assert_eq!(out("*.[oa]", "lib.a"), Some(true));
        assert_eq!(out("*.[oa]", "lib.c"), None);
        assert_eq!(out("v[0-9]", "v7"), Some(true));
        assert_eq!(out("v[0-9]", "vx"), None);
        assert_eq!(out("v[!0-9]", "vx"), Some(true));
        assert_eq!(out("v[^0-9]", "v7"), None);
        assert_eq!(out("[]x]", "]"), Some(true), "a ] first is one of the set");
        assert_eq!(out("[a-]", "-"), Some(true), "a - last is one of the set");
        assert_eq!(out("[a-]", "b"), None);
        assert_eq!(out("[ab", "[ab"), Some(true), "a set that is not closed");
        assert_eq!(out("café*", "cafés"), Some(true));
    }

    #[test]
    fn two_stars_stand_for_any_number_of_folders() {
        assert_eq!(out("**/logs", "logs/"), Some(true));
        assert_eq!(out("**/logs", "a/b/logs"), Some(true));
        assert_eq!(out("**/logs/debug.log", "a/logs/debug.log"), Some(true));
        assert_eq!(out("**/logs/debug.log", "a/logs/x/debug.log"), None);
        assert_eq!(out("logs/**", "logs/a"), Some(true));
        assert_eq!(out("logs/**", "logs/a/b/"), Some(true));
        assert_eq!(
            out("logs/**", "logs/"),
            None,
            "what is inside, not the folder"
        );
        assert_eq!(out("a/**/b", "a/b"), Some(true));
        assert_eq!(out("a/**/b", "a/x/y/b"), Some(true));
        assert_eq!(out("a/**/b", "x/a/b"), None);
        assert_eq!(out("**", "anything/at/all"), Some(true));
    }

    #[test]
    fn the_last_line_that_names_a_path_counts_and_a_bang_takes_back() {
        let rules = "*.log\n!keep.log\n";
        assert_eq!(out(rules, "debug.log"), Some(true));
        assert_eq!(out(rules, "keep.log"), Some(false));
        assert_eq!(out(rules, "sub/keep.log"), Some(false));
        assert_eq!(out(rules, "notes.txt"), None);
        let rules = "!keep.log\n*.log\n";
        assert_eq!(out(rules, "keep.log"), Some(true), "the later line");
        let rules = "/*\n!/src/\n";
        assert_eq!(out(rules, "src/"), Some(false));
        assert_eq!(out(rules, "target/"), Some(true));
        assert_eq!(out(rules, "README.md"), Some(true));
    }

    #[test]
    fn remarks_empty_lines_and_spaces_at_the_end_say_nothing() {
        let rules = "# build output\n\n   \ntarget  \r\nout\\ \n\\#notes\n\\!bang\n/\n";
        assert_eq!(Rules::read(rules).rules.len(), 4);
        assert_eq!(out(rules, "target/"), Some(true));
        assert_eq!(
            out(rules, "out "),
            Some(true),
            "a space kept by a backslash"
        );
        assert_eq!(out(rules, "out"), None);
        assert_eq!(out(rules, "#notes"), Some(true));
        assert_eq!(out(rules, "!bang"), Some(true));
        assert_eq!(out(rules, "# build output"), None);
        assert!(Rules::read("# nothing\n\n").is_empty());
        assert!(!Rules::read("x").is_empty());
        assert_eq!(out("", "x"), None);
    }
}
