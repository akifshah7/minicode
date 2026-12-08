//! The file tree in the side panel: a folder and what is in it, as the list
//! of rows the panel shows. A folder is read only when it is opened, and at
//! most `SHOW_LIMIT` of its entries become rows, so neither a deep tree nor
//! a huge folder makes the list unmanageable.

use crate::document::reason;
use std::collections::HashSet;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

/// A folder shows at most this many entries: the first ones in the order
/// of the list, with a note of how many more there are.
pub const SHOW_LIMIT: usize = 10_000;

/// Reading a folder stops after this many entries, so that no folder,
/// however large, holds the editor up for long. Of a folder larger than
/// this, what is shown is taken from the entries the system listed first.
pub const READ_LIMIT: usize = 1_000_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Folder {
        open: bool,
    },
    File,
    /// A remark about the folder above it: that it is empty, cannot be read
    /// or holds more than is shown. `alarm` marks something that went wrong.
    Note {
        alarm: bool,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    /// For a note, the folder it is about.
    pub path: PathBuf,
    pub name: String,
    /// How many folders below the root this row is.
    pub depth: usize,
    pub kind: Kind,
}

pub struct Tree {
    root: PathBuf,
    /// What the panel lists, top to bottom: the entries of the root, with
    /// the entries of every open folder right below it.
    pub rows: Vec<Row>,
    /// First row shown.
    pub top: usize,
    show_limit: usize,
    read_limit: usize,
}

/// Why a folder could not be read, in words fit for the status line.
fn why_not(error: &io::Error) -> String {
    match error.kind() {
        io::ErrorKind::NotFound => "it is no longer there".to_string(),
        io::ErrorKind::PermissionDenied => "you have no permission to read it".to_string(),
        io::ErrorKind::NotADirectory => "it is no longer a folder".to_string(),
        _ => reason(error),
    }
}

/// 12345 as "12,345".
fn grouped(n: usize) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, d) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(d);
    }
    out
}

impl Tree {
    pub fn new(root: PathBuf) -> Tree {
        Tree::with_limits(root, SHOW_LIMIT, READ_LIMIT)
    }

    pub fn with_limits(root: PathBuf, show_limit: usize, read_limit: usize) -> Tree {
        let mut tree = Tree {
            root,
            rows: Vec::new(),
            top: 0,
            show_limit,
            read_limit,
        };
        tree.refresh();
        tree
    }

    /// The folder's own name, for the top of the panel.
    pub fn root_name(&self) -> String {
        match self.root.file_name() {
            Some(name) => name.to_string_lossy().into_owned(),
            None => self.root.to_string_lossy().into_owned(),
        }
    }

    /// The entries of `folder` as rows: folders first, each group in
    /// alphabetical order without regard to case. A folder that is empty,
    /// cannot be read or holds more than is shown gets a note saying so;
    /// when it could not be read the reason is returned as well.
    fn list(&self, folder: &Path, depth: usize) -> (Vec<Row>, Option<String>) {
        let note = |name: String, alarm: bool| Row {
            path: folder.to_path_buf(),
            name,
            depth,
            kind: Kind::Note { alarm },
        };
        let entries = match fs::read_dir(folder) {
            Ok(entries) => entries,
            Err(e) => {
                let why = why_not(&e);
                let words = match e.kind() {
                    io::ErrorKind::PermissionDenied => "(no permission to read)".to_string(),
                    _ => format!("(cannot be read: {why})"),
                };
                return (vec![note(words, true)], Some(why));
            }
        };
        // What the order goes by, then the name as it is.
        let mut found: Vec<((bool, String), String)> = Vec::new();
        let mut read_it_all = true;
        // An entry that cannot be read, or goes while the folder is being
        // read, is left out.
        for entry in entries.flatten() {
            if found.len() == self.read_limit {
                read_it_all = false;
                break;
            }
            let is_folder = match entry.file_type() {
                // A link is what it leads to; one that leads nowhere is a file.
                Ok(kind) if kind.is_symlink() => {
                    fs::metadata(entry.path()).is_ok_and(|m| m.is_dir())
                }
                Ok(kind) => kind.is_dir(),
                Err(_) => false,
            };
            let name = entry.file_name().to_string_lossy().into_owned();
            found.push(((!is_folder, name.to_lowercase()), name));
        }
        // Only the entries that will be shown need putting in order.
        let total = found.len();
        if total > self.show_limit {
            found.select_nth_unstable(self.show_limit);
            found.truncate(self.show_limit);
        }
        found.sort_unstable();
        let mut rows: Vec<Row> = found
            .into_iter()
            .map(|((is_file, _), name)| Row {
                path: folder.join(&name),
                name,
                depth,
                kind: if is_file {
                    Kind::File
                } else {
                    Kind::Folder { open: false }
                },
            })
            .collect();
        if rows.is_empty() {
            rows.push(note("(empty)".to_string(), false));
        } else if !read_it_all {
            rows.push(note(
                format!(
                    "(over {} entries: most are not shown)",
                    grouped(self.read_limit)
                ),
                false,
            ));
        } else if total > rows.len() {
            rows.push(note(
                format!("({} more not shown)", grouped(total - rows.len())),
                false,
            ));
        }
        (rows, None)
    }

    /// The rows after `index` that belong to the folder there.
    fn below(&self, index: usize) -> usize {
        let depth = self.rows[index].depth;
        self.rows[index + 1..]
            .iter()
            .take_while(|row| row.depth > depth)
            .count()
    }

    /// Opens the folder at row `index`, reading it now, or closes it. When
    /// the folder cannot be read the reason is returned: one that is still
    /// there is opened onto a note that says why, one that has gone is
    /// taken off the list along with whatever else changed around it.
    pub fn toggle(&mut self, index: usize) -> Option<String> {
        let Some(row) = self.rows.get(index) else {
            return None;
        };
        match row.kind {
            Kind::Folder { open: true } => {
                let below = self.below(index);
                self.rows.drain(index + 1..index + 1 + below);
                self.rows[index].kind = Kind::Folder { open: false };
                None
            }
            Kind::Folder { open: false } => {
                let (rows, problem) = self.list(&row.path, row.depth + 1);
                if problem.is_some() && !row.path.is_dir() {
                    self.refresh();
                    return problem;
                }
                self.rows[index].kind = Kind::Folder { open: true };
                self.rows.splice(index + 1..index + 1, rows);
                problem
            }
            Kind::File | Kind::Note { .. } => None,
        }
    }

    /// The folder the tree shows.
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// The folders that are open, top to bottom.
    pub fn open_folders(&self) -> Vec<PathBuf> {
        self.rows
            .iter()
            .filter(|row| row.kind == Kind::Folder { open: true })
            .map(|row| row.path.clone())
            .collect()
    }

    /// Reads everything again from the disk, keeping open the folders that
    /// were open and are still there.
    pub fn refresh(&mut self) {
        self.reopen(&self.open_folders());
    }

    /// Reads everything again from the disk with just `folders` open: those
    /// of them that are still there and can be reached through open folders.
    pub fn reopen(&mut self, folders: &[PathBuf]) {
        let open: HashSet<PathBuf> = folders.iter().cloned().collect();
        let mut rows = Vec::new();
        self.fill(&self.root, 0, &open, &mut rows);
        self.rows = rows;
    }

    fn fill(&self, folder: &Path, depth: usize, open: &HashSet<PathBuf>, out: &mut Vec<Row>) {
        for mut row in self.list(folder, depth).0 {
            let is_open = matches!(row.kind, Kind::Folder { .. }) && open.contains(&row.path);
            if is_open {
                row.kind = Kind::Folder { open: true };
            }
            let path = row.path.clone();
            out.push(row);
            if is_open {
                self.fill(&path, depth + 1, open, out);
            }
        }
    }

    /// The row for `name`, a path below the root written with `/`.
    pub fn find(&self, name: &str) -> Option<usize> {
        let path = self.root.join(name);
        self.rows
            .iter()
            .position(|row| row.path == path && !matches!(row.kind, Kind::Note { .. }))
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::document::tests::TestDir;
    use std::os::unix::fs::PermissionsExt;

    /// A folder with files and folders made from `names`; a name ending in
    /// `/` is a folder.
    pub fn make(dir: &TestDir, names: &[&str]) {
        for name in names {
            let path = dir.file(name);
            if name.ends_with('/') {
                fs::create_dir_all(&path).unwrap();
            } else {
                fs::create_dir_all(path.parent().unwrap()).unwrap();
                fs::write(&path, name).unwrap();
            }
        }
    }

    /// The rows as text: two spaces per level, `>` and `v` for closed and
    /// open folders.
    fn shown(tree: &Tree) -> Vec<String> {
        tree.rows
            .iter()
            .map(|row| {
                let mark = match row.kind {
                    Kind::Folder { open: false } => "> ",
                    Kind::Folder { open: true } => "v ",
                    Kind::File => "",
                    Kind::Note { alarm: false } => "",
                    Kind::Note { alarm: true } => "! ",
                };
                format!("{}{mark}{}", "  ".repeat(row.depth), row.name)
            })
            .collect()
    }

    fn toggle(tree: &mut Tree, name: &str) -> Option<String> {
        let index = tree.find(name).expect("the row is listed");
        tree.toggle(index)
    }

    #[test]
    fn folders_come_first_and_names_are_in_order_whatever_their_case() {
        let dir = TestDir::new("tree-order");
        make(
            &dir,
            &[
                "zebra.txt",
                "Apple.txt",
                "banana.txt",
                ".hidden",
                "src/",
                "Docs/",
                "apple.txt",
            ],
        );
        let tree = Tree::new(dir.0.clone());
        assert_eq!(
            shown(&tree),
            [
                "> Docs",
                "> src",
                ".hidden",
                "Apple.txt",
                "apple.txt",
                "banana.txt",
                "zebra.txt"
            ]
        );
        assert_eq!(tree.root_name(), "test-tree-order");
        assert_eq!(tree.find("src"), Some(1));
        assert_eq!(tree.find("nothing"), None);
    }

    #[test]
    fn folders_are_read_when_opened_and_forgotten_when_closed() {
        let dir = TestDir::new("tree-open");
        make(
            &dir,
            &["a/b/c/deep.txt", "a/b/beside.txt", "a/empty/", "top.txt"],
        );
        let mut tree = Tree::new(dir.0.clone());
        assert_eq!(shown(&tree), ["> a", "top.txt"]);
        assert_eq!(tree.find("a/b"), None, "not read yet");
        assert_eq!(toggle(&mut tree, "a"), None);
        toggle(&mut tree, "a/b");
        toggle(&mut tree, "a/b/c");
        toggle(&mut tree, "a/empty");
        let all = [
            "v a",
            "  v b",
            "    v c",
            "      deep.txt",
            "    beside.txt",
            "  v empty",
            "    (empty)",
            "top.txt",
        ];
        assert_eq!(shown(&tree), all);
        // Files and notes have nothing to open.
        assert_eq!(toggle(&mut tree, "top.txt"), None);
        assert_eq!(tree.toggle(6), None);
        assert_eq!(tree.toggle(99), None);
        assert_eq!(shown(&tree), all);

        // Closing a folder takes everything below it off the list; opened
        // again it starts from what is on the disk, folders closed.
        toggle(&mut tree, "a/b");
        assert_eq!(
            shown(&tree),
            ["v a", "  > b", "  v empty", "    (empty)", "top.txt"]
        );
        fs::write(dir.file("a/b/new.txt"), "").unwrap();
        toggle(&mut tree, "a/b");
        assert_eq!(
            shown(&tree)[..4],
            ["v a", "  v b", "    > c", "    beside.txt"]
        );
        assert_eq!(shown(&tree)[4], "    new.txt");
        toggle(&mut tree, "a");
        assert_eq!(shown(&tree), ["> a", "top.txt"]);
    }

    #[test]
    fn refreshing_keeps_open_folders_open_and_drops_what_has_gone() {
        let dir = TestDir::new("tree-refresh");
        make(&dir, &["a/b/one.txt", "a/two.txt", "c/three.txt"]);
        let mut tree = Tree::new(dir.0.clone());
        for name in ["a", "a/b", "c"] {
            toggle(&mut tree, name);
        }
        fs::write(dir.file("a/b/added.txt"), "").unwrap();
        fs::remove_file(dir.file("a/two.txt")).unwrap();
        fs::remove_dir_all(dir.file("c")).unwrap();
        fs::write(dir.file("c"), "now a file").unwrap();
        tree.refresh();
        assert_eq!(
            shown(&tree),
            ["v a", "  v b", "    added.txt", "    one.txt", "c"]
        );
        fs::remove_dir_all(dir.file("a")).unwrap();
        tree.refresh();
        assert_eq!(shown(&tree), ["c"]);
    }

    #[test]
    fn a_folder_that_cannot_be_read_says_so_and_one_that_has_gone_is_dropped() {
        let dir = TestDir::new("tree-unreadable");
        make(&dir, &["locked/secret.txt", "gone/", "open/file.txt"]);
        let locked = dir.file("locked");
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o000)).unwrap();
        let mut tree = Tree::new(dir.0.clone());
        toggle(&mut tree, "open");
        assert_eq!(
            toggle(&mut tree, "locked").as_deref(),
            Some("you have no permission to read it")
        );
        assert_eq!(
            shown(&tree),
            [
                "> gone",
                "v locked",
                "  ! (no permission to read)",
                "v open",
                "  file.txt"
            ]
        );
        // Closed and opened once it may be read, it shows what it holds.
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o755)).unwrap();
        toggle(&mut tree, "locked");
        assert_eq!(toggle(&mut tree, "locked"), None);
        assert_eq!(shown(&tree)[2], "  secret.txt");

        fs::remove_dir(dir.file("gone")).unwrap();
        assert_eq!(
            toggle(&mut tree, "gone").as_deref(),
            Some("it is no longer there")
        );
        assert_eq!(
            shown(&tree),
            ["v locked", "  secret.txt", "v open", "  file.txt"],
            "the rest is as it was"
        );

        // The root itself may be unreadable or missing.
        let tree = Tree::new(dir.file("nowhere"));
        assert_eq!(shown(&tree), ["! (cannot be read: it is no longer there)"]);
    }

    #[test]
    fn a_folder_larger_than_the_limit_shows_its_first_entries_and_says_so() {
        let dir = TestDir::new("tree-limit");
        fs::create_dir_all(dir.file("many/zz-folder")).unwrap();
        for n in 0..60 {
            fs::write(dir.file(&format!("many/file-{n:02}.txt")), "").unwrap();
        }
        let mut tree = Tree::with_limits(dir.0.clone(), 25, 1000);
        toggle(&mut tree, "many");
        assert_eq!(tree.rows.len(), 1 + 25 + 1);
        // The first ones in the order of the list, not any 25: the folder,
        // then the files from the start with none left out.
        assert_eq!(shown(&tree)[1], "  > zz-folder");
        let names: Vec<String> = tree.rows[2..26].iter().map(|r| r.name.clone()).collect();
        let first: Vec<String> = (0..24).map(|n| format!("file-{n:02}.txt")).collect();
        assert_eq!(names, first);
        assert_eq!(shown(&tree)[26], "  (36 more not shown)");
        assert_eq!(tree.find("many/file-23.txt"), Some(25));
        assert_eq!(tree.find("many/file-24.txt"), None);

        // Exactly at the limit nothing is missing, so nothing is said.
        let mut tree = Tree::with_limits(dir.0.clone(), 61, 1000);
        toggle(&mut tree, "many");
        assert_eq!(tree.rows.len(), 62);
        assert_eq!(shown(&tree)[61], "  file-59.txt");

        // A folder too large even to read to the end: reading stops, and
        // what is shown comes from the part that was read.
        let mut tree = Tree::with_limits(dir.0.clone(), 10, 40);
        toggle(&mut tree, "many");
        assert_eq!(tree.rows.len(), 1 + 10 + 1);
        assert_eq!(shown(&tree)[11], "  (over 40 entries: most are not shown)");
        let names: Vec<&str> = tree.rows[1..11].iter().map(|r| r.name.as_str()).collect();
        assert!(names.is_sorted(), "what is shown is in order");
        assert_eq!(grouped(READ_LIMIT), "1,000,000");
    }

    #[test]
    fn links_are_what_they_lead_to() {
        use std::os::unix::fs::symlink;
        let dir = TestDir::new("tree-links");
        make(&dir, &["real/inside.txt", "file.txt"]);
        symlink("real", dir.file("to-folder")).unwrap();
        symlink("file.txt", dir.file("to-file")).unwrap();
        symlink("missing", dir.file("to-nothing")).unwrap();
        // A folder that holds itself can be opened as deep as anyone cares to.
        symlink(".", dir.file("real/again")).unwrap();
        let mut tree = Tree::new(dir.0.clone());
        assert_eq!(
            shown(&tree),
            ["> real", "> to-folder", "file.txt", "to-file", "to-nothing"]
        );
        toggle(&mut tree, "to-folder");
        toggle(&mut tree, "to-folder/again");
        toggle(&mut tree, "to-folder/again/again");
        assert_eq!(
            shown(&tree)[1..7],
            [
                "v to-folder",
                "  v again",
                "    v again",
                "      > again",
                "      inside.txt",
                "    inside.txt"
            ]
        );
    }

    /// Not part of the normal run: reads a folder of 100,000 files.
    ///   cargo test --offline --release -- --ignored --nocapture huge_folder
    #[test]
    #[ignore]
    fn huge_folder_timing() {
        use std::time::Instant;
        let dir = TestDir::new("tree-huge");
        fs::create_dir(dir.file("huge")).unwrap();
        let start = Instant::now();
        for n in 0..100_000 {
            fs::File::create(dir.file(&format!("huge/file-{n:06}.txt"))).unwrap();
        }
        println!("made 100,000 empty files in {:.1?}", start.elapsed());
        for limit in [SHOW_LIMIT, 1_000_000] {
            let mut tree = Tree::with_limits(dir.0.clone(), limit, READ_LIMIT);
            let start = Instant::now();
            toggle(&mut tree, "huge");
            let opened = start.elapsed();
            let rows = tree.rows.len();
            let start = Instant::now();
            tree.refresh();
            println!(
                "showing up to {limit}: opened in {opened:.1?}, {rows} rows, read again in {:.1?}",
                start.elapsed()
            );
        }
    }
}
