//! What is remembered from one run to the next: which files were open in
//! which order, which tab was in front, where the cursor and the view were
//! in each, and the file tree's folder, open folders, scroll position and
//! whether it was hidden.
//!
//! It is kept in a small text file, one thing per line:
//!
//! ```text
//! minicode session 1
//! tree shown 1 /home/me/project
//! open /home/me/project/src
//! tab 12:5 12:5 1 1 /home/me/project/notes.txt
//! tab 40:9 40:1 31 1 /home/me/project/src/main.rs
//! active 2
//! ```
//!
//! `tree` is followed by `shown` or `hidden`, the first row in view, and
//! the folder. `open` names a folder that is open in the tree. `tab` is
//! followed by the cursor as LINE:COL, the other end of the selection (the
//! same place when nothing is selected), the first line and the first
//! column in view, and the file. `active` is the number of the tab in
//! front. Everything counts from 1, as the status line does. A path runs
//! to the end of its line, with `\\` for a backslash and `\n` for a line
//! break in it.
//!
//! Nothing in the file is trusted: a file that is not understood is not
//! used at all, and one that is understood may still name files that have
//! gone or places that are no longer in them.

use crate::document::{self, Document};
use crate::editor::Place;
use std::ffi::OsString;
use std::io::{self, Write};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};

const HEADER: &[u8] = b"minicode session 1";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Tab {
    pub path: PathBuf,
    pub place: Place,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Session {
    /// The tabs that show a file on disk, left to right.
    pub tabs: Vec<Tab>,
    /// Which of `tabs` was in front.
    pub active: usize,
    /// The folder the file tree showed, if there was a tree.
    pub tree_root: Option<PathBuf>,
    pub tree_shown: bool,
    /// First row of the tree in view.
    pub tree_top: usize,
    /// The folders open in the tree.
    pub tree_open: Vec<PathBuf>,
}

/// The tabs of a session opened again.
pub struct Reopened {
    pub docs: Vec<Document>,
    /// Where each of `docs` was left.
    pub places: Vec<Place>,
    /// Which of `docs` goes in front.
    pub active: usize,
    /// The files that were left out, with the reason, in words fit for
    /// the status line.
    pub notices: Vec<String>,
}

/// Where the session is kept when nothing else is asked for:
/// `minicode/session` in the folder for a program's state, which is
/// `$XDG_STATE_HOME` and without that `~/.local/state`. `None` when
/// neither is known.
pub fn default_path(state_home: Option<OsString>, home: Option<OsString>) -> Option<PathBuf> {
    let absolute = |dir: Option<OsString>| dir.map(PathBuf::from).filter(|dir| dir.is_absolute());
    let state = absolute(state_home).or_else(|| Some(absolute(home)?.join(".local/state")))?;
    Some(state.join("minicode").join("session"))
}

fn put_path(out: &mut Vec<u8>, path: &Path) {
    for &byte in path.as_os_str().as_bytes() {
        match byte {
            b'\\' => out.extend(b"\\\\"),
            b'\n' => out.extend(b"\\n"),
            _ => out.push(byte),
        }
    }
    out.push(b'\n');
}

fn path_from(escaped: &[u8]) -> Option<PathBuf> {
    let mut bytes = Vec::with_capacity(escaped.len());
    let mut rest = escaped.iter();
    while let Some(&byte) = rest.next() {
        bytes.push(match byte {
            b'\\' => match rest.next()? {
                b'\\' => b'\\',
                b'n' => b'\n',
                _ => return None,
            },
            _ => byte,
        });
    }
    (!bytes.is_empty()).then(|| PathBuf::from(OsString::from_vec(bytes)))
}

/// The next word of `line`, which is taken off it.
fn word<'a>(line: &mut &'a [u8]) -> Option<&'a str> {
    let end = line.iter().position(|&b| b == b' ')?;
    let (word, rest) = line.split_at(end);
    *line = &rest[1..];
    std::str::from_utf8(word).ok()
}

/// A number written from 1, as a count from 0.
fn from_one(text: &str) -> Option<usize> {
    // `parse` alone would take a sign.
    if text.is_empty() || !text.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    text.parse::<usize>().ok()?.checked_sub(1)
}

fn line_col(text: &str) -> Option<(usize, usize)> {
    let (line, col) = text.split_once(':')?;
    Some((from_one(line)?, from_one(col)?))
}

impl Session {
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = HEADER.to_vec();
        out.push(b'\n');
        if let Some(root) = &self.tree_root {
            let shown = if self.tree_shown { "shown" } else { "hidden" };
            out.extend(format!("tree {shown} {} ", self.tree_top + 1).bytes());
            put_path(&mut out, root);
            for folder in &self.tree_open {
                out.extend(b"open ");
                put_path(&mut out, folder);
            }
        }
        for tab in &self.tabs {
            let Place {
                anchor,
                head,
                top,
                left,
            } = tab.place;
            let line = format!(
                "tab {}:{} {}:{} {} {} ",
                head.0 + 1,
                head.1 + 1,
                anchor.0 + 1,
                anchor.1 + 1,
                top + 1,
                left + 1
            );
            out.extend(line.bytes());
            put_path(&mut out, &tab.path);
        }
        if !self.tabs.is_empty() {
            out.extend(format!("active {}\n", self.active + 1).bytes());
        }
        out
    }

    /// Reads what `to_bytes` wrote. Anything else is refused as a whole,
    /// with the reason in words fit for the status line.
    pub fn parse(bytes: &[u8]) -> Result<Session, String> {
        let mut lines = bytes.split(|&b| b == b'\n');
        if lines.next() != Some(HEADER) {
            return Err("it is not a session of this version of minicode".to_string());
        }
        let mut session = Session::default();
        for (number, line) in lines.enumerate() {
            if !line.is_empty() {
                session
                    .take_line(line)
                    .ok_or(format!("line {} of it is not understood", number + 2))?;
            }
        }
        session.active = session.active.min(session.tabs.len().saturating_sub(1));
        Ok(session)
    }

    fn take_line(&mut self, mut line: &[u8]) -> Option<()> {
        match word(&mut line)? {
            "tree" if self.tree_root.is_none() => {
                self.tree_shown = match word(&mut line)? {
                    "shown" => true,
                    "hidden" => false,
                    _ => return None,
                };
                self.tree_top = from_one(word(&mut line)?)?;
                self.tree_root = Some(path_from(line)?);
            }
            "open" if self.tree_root.is_some() => self.tree_open.push(path_from(line)?),
            "tab" => {
                let place = Place {
                    head: line_col(word(&mut line)?)?,
                    anchor: line_col(word(&mut line)?)?,
                    top: from_one(word(&mut line)?)?,
                    left: from_one(word(&mut line)?)?,
                };
                self.tabs.push(Tab {
                    path: path_from(line)?,
                    place,
                });
            }
            "active" => self.active = from_one(std::str::from_utf8(line).ok()?)?,
            _ => return None,
        }
        Some(())
    }

    /// Reads the session kept in `file`. `Ok(None)` when there is none yet.
    pub fn load(file: &Path) -> Result<Option<Session>, String> {
        match std::fs::read(file) {
            Ok(bytes) => Session::parse(&bytes).map(Some),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(document::reason(&e)),
        }
    }

    /// Keeps the session in `file`, in place of the one that was there. The
    /// file is replaced in one step, as a saved document is, so a run that
    /// dies while writing leaves the earlier session whole.
    pub fn save(&self, file: &Path) -> Result<(), String> {
        if let Some(folder) = file.parent().filter(|f| !f.as_os_str().is_empty()) {
            std::fs::create_dir_all(folder).map_err(|e| document::reason(&e))?;
        }
        let bytes = self.to_bytes();
        document::replace_file(file, |mut out| {
            out.write_all(&bytes)?;
            out.sync_all()?;
            Ok(bytes.len() as u64)
        })?;
        Ok(())
    }

    /// Opens the session's files again, in their order. A file that has
    /// gone, or can no longer be edited as text, is left out and named in
    /// the notices; nothing is created in its place. When the tab that was
    /// in front is left out, the one after it goes in front.
    pub fn reopen(&self) -> Reopened {
        let mut back = Reopened {
            docs: Vec::new(),
            places: Vec::new(),
            active: 0,
            notices: Vec::new(),
        };
        for (index, tab) in self.tabs.iter().enumerate() {
            if index == self.active {
                back.active = back.docs.len();
            }
            if back.docs.iter().any(|doc| doc.is_at(&tab.path)) {
                continue;
            }
            match Document::open_existing(&tab.path) {
                Ok(doc) => {
                    back.docs.push(doc);
                    back.places.push(tab.place);
                }
                Err(why) => {
                    let name = tab
                        .path
                        .file_name()
                        .unwrap_or(tab.path.as_os_str())
                        .to_string_lossy();
                    let notice = format!("Cannot reopen {name}: {why}");
                    if !back.notices.contains(&notice) {
                        back.notices.push(notice);
                    }
                }
            }
        }
        back.active = back.active.min(back.docs.len().saturating_sub(1));
        back
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::tests::TestDir;
    use std::ffi::OsStr;

    fn place(head: (usize, usize), anchor: (usize, usize), top: usize, left: usize) -> Place {
        Place {
            anchor,
            head,
            top,
            left,
        }
    }

    fn sample() -> Session {
        Session {
            tabs: vec![
                Tab {
                    path: PathBuf::from("/home/me/project/notes.txt"),
                    place: place((11, 4), (11, 4), 0, 0),
                },
                Tab {
                    path: PathBuf::from("/home/me/project/src/main.rs"),
                    place: place((39, 8), (39, 0), 30, 6),
                },
            ],
            active: 1,
            tree_root: Some(PathBuf::from("/home/me/project")),
            tree_shown: true,
            tree_top: 0,
            tree_open: vec![PathBuf::from("/home/me/project/src")],
        }
    }

    #[test]
    fn a_session_is_written_one_thing_per_line_counting_from_one() {
        let text = String::from_utf8(sample().to_bytes()).unwrap();
        assert_eq!(
            text,
            "minicode session 1\n\
             tree shown 1 /home/me/project\n\
             open /home/me/project/src\n\
             tab 12:5 12:5 1 1 /home/me/project/notes.txt\n\
             tab 40:9 40:1 31 7 /home/me/project/src/main.rs\n\
             active 2\n"
        );
        assert_eq!(Session::parse(text.as_bytes()), Ok(sample()));

        // Nothing open and no tree: just the first line.
        let empty = Session::default();
        assert_eq!(empty.to_bytes(), b"minicode session 1\n");
        assert_eq!(Session::parse(&empty.to_bytes()), Ok(empty));
    }

    #[test]
    fn any_path_comes_back_as_it_was() {
        let odd: Vec<PathBuf> = [
            &b"/tmp/with space/two  spaces .txt "[..],
            b"/tmp/line\nbreak/back\\slash\\n.txt",
            b"/tmp/not utf-8 \xff\xfe/caf\xe9.txt",
            b"relative/\xc3\xa9t\xc3\xa9.txt",
            b"\\",
            b" ",
        ]
        .iter()
        .map(|bytes| PathBuf::from(OsStr::from_bytes(bytes)))
        .collect();
        let session = Session {
            tabs: odd
                .iter()
                .map(|path| Tab {
                    path: path.clone(),
                    place: Place::default(),
                })
                .collect(),
            active: 3,
            tree_root: Some(odd[1].clone()),
            tree_shown: false,
            tree_top: 7,
            tree_open: odd.clone(),
        };
        let bytes = session.to_bytes();
        assert_eq!(
            bytes.iter().filter(|&&b| b == b'\n').count(),
            1 + 1 + odd.len() + odd.len() + 1,
            "a line break in a path does not start a new line"
        );
        assert_eq!(Session::parse(&bytes), Ok(session));
    }

    #[test]
    fn a_file_that_is_not_a_session_is_refused_whole() {
        let other = "it is not a session of this version of minicode";
        for bytes in [
            &b""[..],
            b"\n",
            b"shopping: leeks\n",
            b"minicode session 2\ntab 1:1 1:1 1 1 /a\n",
            b"minicode session 1 \n",
            b"\xff\xfe\x00\x01",
        ] {
            assert_eq!(Session::parse(bytes), Err(other.to_string()), "{bytes:?}");
        }
        let head = "minicode session 1\ntree shown 1 /p\n";
        for line in [
            "garbage",
            "tab",
            "tab 1:1 1:1 1 1",
            "tab 1:1 1:1 1 1 ",
            "tab 0:1 1:1 1 1 /a",
            "tab 1:0 1:1 1 1 /a",
            "tab 1:1 1:1 0 1 /a",
            "tab 1:1 1:1 1 0 /a",
            "tab 1 1:1 1 1 /a",
            "tab 1:1 1:1 1 /a",
            "tab -1:1 1:1 1 1 /a",
            "tab +1:1 1:1 1 1 /a",
            "tab 1:1 1:1 1 1  /a\\",
            "tab 1:1 1:1 1 1 /a\\t",
            "tab 99999999999999999999999999:1 1:1 1 1 /a",
            "tab 18446744073709551616:1 1:1 1 1 /a",
            " tab 1:1 1:1 1 1 /a",
            "tree shown 1 /again",
            "tree open 1 /p",
            "open ",
            "active",
            "active 0",
            "active two",
            "active 1 2",
            "zoom 2",
        ] {
            assert_eq!(
                Session::parse(format!("{head}{line}\n").as_bytes()),
                Err("line 3 of it is not understood".to_string()),
                "{line:?}"
            );
        }
        assert!(
            Session::parse(b"minicode session 1\nopen /p/src\n").is_err(),
            "an open folder with no tree"
        );

        // What is understood may still be far off; that is dealt with
        // where it is used.
        let far = "minicode session 1\ntab 900:900 1:1 18446744073709551615 5 /a\nactive 77\n\n";
        let session = Session::parse(far.as_bytes()).unwrap();
        assert_eq!(session.tabs[0].place.head, (899, 899));
        assert_eq!(session.tabs[0].place.top, usize::MAX - 1);
        assert_eq!(session.active, 0, "there is only the one tab");
    }

    #[test]
    fn the_session_file_is_replaced_whole_and_its_folder_made() {
        let dir = TestDir::new("session-file");
        let file = dir.file("state/minicode/session");
        assert_eq!(Session::load(&file), Ok(None), "none yet");
        sample().save(&file).unwrap();
        assert_eq!(Session::load(&file), Ok(Some(sample())));
        let later = Session {
            active: 0,
            ..sample()
        };
        later.save(&file).unwrap();
        assert_eq!(Session::load(&file), Ok(Some(later)));
        let left: Vec<_> = std::fs::read_dir(file.parent().unwrap())
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        assert_eq!(left, ["session"], "no working copy is left behind");

        std::fs::write(&file, "something else").unwrap();
        assert!(Session::load(&file).is_err());
        // A place that cannot be written is an error, not a crash.
        let why = sample().save(&dir.file("state/minicode/session/below"));
        assert!(why.is_err(), "{why:?}");
        assert!(Session::load(&dir.file("state")).is_err(), "a folder");
    }

    #[test]
    fn the_session_is_kept_with_the_other_programs_state() {
        let dir = |text: &str| Some(OsString::from(text));
        assert_eq!(
            default_path(dir("/data/state"), dir("/home/me")),
            Some(PathBuf::from("/data/state/minicode/session"))
        );
        assert_eq!(
            default_path(None, dir("/home/me")),
            Some(PathBuf::from("/home/me/.local/state/minicode/session"))
        );
        // A setting that is empty or not a full path counts as not set.
        assert_eq!(
            default_path(dir(""), dir("/home/me")),
            Some(PathBuf::from("/home/me/.local/state/minicode/session"))
        );
        assert_eq!(
            default_path(dir("state"), dir("/home/me")),
            Some(PathBuf::from("/home/me/.local/state/minicode/session"))
        );
        assert_eq!(default_path(None, None), None);
        assert_eq!(default_path(dir("relative"), dir("")), None);
    }

    #[test]
    fn files_that_have_gone_are_left_out_and_named() {
        let dir = TestDir::new("session-reopen");
        for name in ["a.txt", "b.txt", "c.txt", "d.txt"] {
            std::fs::write(dir.file(name), name).unwrap();
        }
        std::fs::write(dir.file("picture.bin"), b"\x89PNG\0\0").unwrap();
        std::fs::create_dir(dir.file("folder")).unwrap();
        let tab = |name: &str, line: usize| Tab {
            path: dir.file(name),
            place: place((line, 0), (line, 0), 0, 0),
        };
        let mut session = Session {
            tabs: vec![
                tab("a.txt", 1),
                tab("b.txt", 2),
                tab("picture.bin", 3),
                tab("folder", 4),
                tab("c.txt", 5),
                // The same file again, written another way.
                Tab {
                    path: dir.file("folder/../a.txt"),
                    place: Place::default(),
                },
                tab("d.txt", 6),
            ],
            active: 1,
            ..Session::default()
        };
        let names =
            |back: &Reopened| -> Vec<String> { back.docs.iter().map(Document::name).collect() };
        let back = session.reopen();
        assert_eq!(names(&back), ["a.txt", "b.txt", "c.txt", "d.txt"]);
        assert_eq!(
            back.places.iter().map(|p| p.head.0).collect::<Vec<_>>(),
            [1, 2, 5, 6],
            "each file with its own place"
        );
        assert_eq!(back.active, 1);
        assert_eq!(
            back.notices,
            [
                "Cannot reopen picture.bin: it is a binary file, not text",
                "Cannot reopen folder: it is a folder, not a file"
            ]
        );

        // The tab in front has gone: the one after it goes in front, and
        // the last one when there is none after it.
        std::fs::remove_file(dir.file("b.txt")).unwrap();
        let back = session.reopen();
        assert_eq!(names(&back), ["a.txt", "c.txt", "d.txt"]);
        assert_eq!(back.active, 1, "c.txt");
        assert_eq!(
            back.notices[0],
            "Cannot reopen b.txt: it is no longer there"
        );
        assert!(!dir.file("b.txt").exists(), "and it is not made again");
        session.active = 6;
        std::fs::remove_file(dir.file("d.txt")).unwrap();
        let back = session.reopen();
        assert_eq!((names(&back).len(), back.active), (2, 1));

        // Nothing left at all.
        std::fs::remove_file(dir.file("a.txt")).unwrap();
        std::fs::remove_file(dir.file("c.txt")).unwrap();
        let back = session.reopen();
        assert!(back.docs.is_empty() && back.places.is_empty());
        assert_eq!((back.active, back.notices.len()), (0, 6));
    }
}
