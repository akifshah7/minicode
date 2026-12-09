//! Going through a folder and everything below it (`Walk`), and the list
//! of its files that the quick opener (Ctrl+P) offers (`Listing`).
//!
//! The list is made by a thread of its own, which hands the files over a
//! thousand or so at a time, so that the window does not wait for a big
//! folder and can offer what there is so far. The search of the whole
//! folder (`folder.rs`) has a thread of its own too, and goes through
//! the folder with the same `Walk`: what one leaves out, the other does.
//!
//! Not every file is gone through. Left out are:
//!
//! * `.git`, with all that is in it;
//! * what git is told to ignore (`ignore.rs`): by the `.gitignore` of
//!   the folder itself and by those in the folders below it, each for
//!   what is below it, and a deeper one before one further up; and when
//!   the folder is part of a repository, which it is when it or a
//!   folder above it has a `.git`, also by the `.gitignore` files on the
//!   way down to it from the top of the repository, and last by the
//!   `info/exclude` of the repository;
//! * a folder that says of itself that it is a cache, with a file
//!   `CACHEDIR.TAG` that starts with the agreed line, as cargo's
//!   `target` has;
//! * folders that cannot be read.
//!
//! A `Scope` can ask for all of those but the last to be gone through
//! after all, which the search does when it is told to look in what is
//! ignored; and it can hold a filter (`filter.rs`), which the search's
//! files box is, that leaves out more. The list leaves out what is
//! neither a file nor a folder as well.
//!
//! A link is what it leads to, and no folder is gone through twice.

use crate::filter::Filter;
use crate::fuzzy;
use crate::ignore::Rules;
use std::collections::HashSet;
use std::ffi::{OsStr, OsString};
use std::fs;
use std::io::{self, Read};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, SyncSender, TryRecvError};
use std::time::{Duration, Instant};

/// So many files are handed over at a time, or what there is when this
/// long has passed since the last were.
const BATCH: usize = 1000;
const BATCH_EVERY: Duration = Duration::from_millis(30);
/// So many batches wait to be taken before the thread waits itself.
const WAITING_MOST: usize = 64;
/// A `.gitignore` longer than this is not read.
const RULES_MOST: u64 = 1024 * 1024;
/// How a `CACHEDIR.TAG` file starts in a folder that is a cache.
const CACHE_TAG: &[u8] = b"Signature: 8a477f597d28d172789f06886806bc55";

/// What an entry of a folder is. A link is what it leads to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Folder,
    File,
    /// Neither: a pipe, a device, a link that leads nowhere.
    Other,
}

/// The entries of `folder` in the order the file tree lists them: its
/// folders first, then its files, each by name without regard to
/// capitals.
pub fn entries(folder: &Path) -> io::Result<Vec<(OsString, Kind)>> {
    // What the order goes by, then the name as it is.
    let mut found: Vec<((bool, String), OsString, Kind)> = Vec::new();
    for entry in fs::read_dir(folder)?.flatten() {
        let kind = match entry.file_type() {
            Ok(kind) if kind.is_symlink() => match fs::metadata(entry.path()) {
                Ok(meta) if meta.is_dir() => Kind::Folder,
                Ok(meta) if meta.is_file() => Kind::File,
                _ => Kind::Other,
            },
            Ok(kind) if kind.is_dir() => Kind::Folder,
            Ok(kind) if kind.is_file() => Kind::File,
            _ => Kind::Other,
        };
        let name = entry.file_name();
        let small = name.to_string_lossy().to_lowercase();
        found.push(((kind != Kind::Folder, small), name, kind));
    }
    found.sort_unstable_by(|a, b| (&a.0, &a.1).cmp(&(&b.0, &b.1)));
    Ok(found
        .into_iter()
        .map(|(_, name, kind)| (name, kind))
        .collect())
}

/// A file below the folder.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct File {
    /// Its path below the folder, with `/` between the names.
    pub path: String,
    /// The path as the system has it, when that is not text and `path`
    /// only shows it.
    raw: Option<PathBuf>,
    /// The letters in `path`, as `fuzzy::mask` has them.
    pub mask: u64,
}

impl File {
    /// A file with this path below the folder.
    pub fn new(path: String) -> File {
        File {
            mask: fuzzy::mask(&path),
            path,
            raw: None,
        }
    }

    /// Where the file is, the folder being `root`.
    pub fn below(&self, root: &Path) -> PathBuf {
        match &self.raw {
            Some(raw) => root.join(raw),
            None => root.join(&self.path),
        }
    }
}

/// What was not listed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Left {
    /// `.git` folders.
    pub git: usize,
    /// Folders that say they are caches.
    pub caches: usize,
    /// Folders and files that a `.gitignore` leaves out. What is in such
    /// a folder is not counted.
    pub ignored_folders: usize,
    pub ignored_files: usize,
    /// Folders and files that the filter of the search leaves out. What
    /// is in such a folder is not counted.
    pub filtered_folders: usize,
    pub filtered_files: usize,
    /// Folders that could not be read.
    pub unreadable: usize,
    /// The list stops at `most` files: there are more.
    pub cut: bool,
    /// The listing came to an end it should not have: its thread could
    /// not be started, or died.
    pub broke: bool,
}

pub enum Msg {
    Files(Vec<File>),
    /// The list is complete. Nothing comes after this.
    Done(Left),
}

/// The making of a list, under way or over. Dropping it stops the
/// thread at the next file, and nobody waits for it.
pub struct Listing {
    from: Receiver<Msg>,
    stop: Arc<AtomicBool>,
    over: bool,
}

impl Listing {
    /// At most this many files are listed.
    pub const MOST: usize = 500_000;

    /// Starts listing the files below `root`, at most `most` of them.
    pub fn start(root: PathBuf, most: usize) -> Listing {
        let (to, from) = mpsc::sync_channel(WAITING_MOST);
        let stop = Arc::new(AtomicBool::new(false));
        let worker = Worker {
            root,
            most,
            to,
            stop: stop.clone(),
            listed: 0,
            batch: Vec::new(),
            sent: Instant::now(),
        };
        // If the thread cannot be started, its end of the channel is
        // dropped with it, which `next` reports as a listing that broke.
        let _ = std::thread::Builder::new()
            .name("file list".to_string())
            .spawn(move || worker.run());
        Listing {
            from,
            stop,
            over: false,
        }
    }

    /// The next files, waiting up to `wait` for them. `None` when there
    /// are none yet, and after `Msg::Done`.
    pub fn next(&mut self, wait: Duration) -> Option<Msg> {
        if self.over {
            return None;
        }
        let got = match wait.is_zero() {
            true => self
                .from
                .try_recv()
                .map_err(|e| e == TryRecvError::Disconnected),
            false => self
                .from
                .recv_timeout(wait)
                .map_err(|e| e == RecvTimeoutError::Disconnected),
        };
        match got {
            Ok(Msg::Done(left)) => {
                self.over = true;
                Some(Msg::Done(left))
            }
            Ok(files) => Some(files),
            Err(false) => None,
            // The thread has gone without saying that it was done.
            Err(true) => {
                self.over = true;
                Some(Msg::Done(Left {
                    broke: true,
                    ..Left::default()
                }))
            }
        }
    }
}

impl Drop for Listing {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

/// What of a folder is gone through.
#[derive(Debug, Default)]
pub struct Scope {
    /// Everything is: what git ignores, `.git` itself and the folders
    /// that are caches too.
    pub ignored: bool,
    /// Of what is gone through, the files that count.
    pub filter: Filter,
}

/// A folder that is being gone through.
struct Level {
    path: PathBuf,
    entries: std::vec::IntoIter<(OsString, Kind)>,
    /// The folder has a `.gitignore`, whose rules are the last of
    /// `Walk::rules` while it is gone through.
    has_rules: bool,
    /// Its name, or one of those above it, is not text.
    odd: bool,
    /// The filter names the folder, or one above it, or names nothing
    /// in particular: every file in it counts that is not left out.
    inside: bool,
}

/// Something in the folder that is gone through: a file, or what is
/// neither a file nor a folder (`Kind::Other`).
pub struct Entry {
    pub name: OsString,
    pub kind: Kind,
    /// Its name, or that of a folder above it, is not text.
    pub odd: bool,
}

pub enum Step {
    Entry(Entry),
    /// A folder was gone into or come out of, or something was left
    /// out: nothing to look at, but the walk is not over.
    Between,
    End,
}

/// The going through a folder and everything below it, a step at a
/// time, in the order the file tree lists them: in each folder its
/// folders first, each with all that is in it, then its files. The quick
/// opener's list and the search of the whole folder are both made by
/// one of these, so that they leave out the same.
pub struct Walk {
    root: PathBuf,
    scope: Scope,
    levels: Vec<Level>,
    /// What was left out so far.
    pub left: Left,
    /// The folders that have been gone into, each known by the numbers
    /// the system has for it, so that a link back to a folder above
    /// does not lead round and round.
    seen: HashSet<(u64, u64)>,
    /// The names of the folders from below the root down to the one
    /// that is being gone through.
    names: Vec<String>,
    /// The rules of the `.gitignore` files on the way down, the deepest
    /// last.
    rules: Vec<Held>,
}

/// The rules of one file, and where the file is.
struct Held {
    /// For a file above the root: the names that lead from its folder
    /// down to the root.
    lead: Vec<String>,
    /// For one at or below the root: how many of `Walk::names` lead to
    /// its folder.
    depth: usize,
    rules: Rules,
}

impl Walk {
    /// Starts on the folder `root`. This reads the folder, and the
    /// rules above it: it is for the thread that does the walking.
    pub fn new(root: PathBuf, scope: Scope) -> Walk {
        let mut walk = Walk {
            root: root.clone(),
            levels: Vec::new(),
            left: Left::default(),
            seen: HashSet::new(),
            names: Vec::new(),
            rules: Vec::new(),
            scope,
        };
        if !walk.scope.ignored {
            walk.rules_above();
        }
        let inside = !walk.scope.filter.picks();
        let level = walk.enter(root, false, inside);
        walk.levels.extend(level);
        walk
    }

    /// Where `entry` is, which the last step came to.
    pub fn path(&self, entry: &Entry) -> PathBuf {
        match self.levels.last() {
            Some(level) => level.path.join(&entry.name),
            None => self.root.join(&entry.name),
        }
    }

    /// The path of `entry` below the root, with `/` between the names.
    pub fn below(&self, entry: &Entry) -> String {
        let mut path = self.names.join("/");
        if !path.is_empty() {
            path.push('/');
        }
        path.push_str(&entry.name.to_string_lossy());
        path
    }

    /// Goes one entry further.
    pub fn step(&mut self) -> Step {
        let Some(level) = self.levels.last_mut() else {
            return Step::End;
        };
        let Some((name, kind)) = level.entries.next() else {
            if level.has_rules {
                self.rules.pop();
            }
            self.levels.pop();
            self.names.pop();
            return Step::Between;
        };
        let odd = level.odd || name.to_str().is_none();
        let mut inside = level.inside;
        let shown = name.to_string_lossy();
        let folder = kind == Kind::Folder;
        if !self.scope.ignored {
            if name == OsStr::new(".git") {
                self.left.git += 1;
                return Step::Between;
            }
            // What is neither a file nor a folder is nothing git could
            // ignore, and is not counted as that.
            if self.left_out(&shown, folder) {
                match kind {
                    Kind::Folder => self.left.ignored_folders += 1,
                    Kind::File => self.left.ignored_files += 1,
                    Kind::Other => {}
                }
                return Step::Between;
            }
        }
        let filter = &self.scope.filter;
        if !filter.is_empty() {
            let mut path: Vec<&str> = self.names.iter().map(String::as_str).collect();
            path.push(&shown);
            let out = filter.leaves_out(&path, folder);
            inside |= !out && filter.takes(&path, folder);
            if out || !(folder || inside) {
                match kind {
                    Kind::Folder => self.left.filtered_folders += 1,
                    Kind::File => self.left.filtered_files += 1,
                    Kind::Other => {}
                }
                return Step::Between;
            }
        }
        if !folder {
            return Step::Entry(Entry { name, kind, odd });
        }
        let path = match self.levels.last() {
            Some(level) => level.path.join(&name),
            None => return Step::End,
        };
        self.names.push(shown.into_owned());
        match self.enter(path, odd, inside) {
            Some(level) => self.levels.push(level),
            None => {
                self.names.pop();
            }
        }
        Step::Between
    }

    /// Whether a `.gitignore` on the way down leaves out the entry
    /// `name` of the folder that is being gone through. The deepest
    /// file that says anything about it is the one that counts.
    fn left_out(&self, name: &str, folder: bool) -> bool {
        for held in self.rules.iter().rev() {
            let below = &self.names[held.depth..];
            let mut path: Vec<&str> = held.lead.iter().chain(below).map(String::as_str).collect();
            path.push(name);
            if let Some(out) = held.rules.leaves_out(&path, folder) {
                return out;
            }
        }
        false
    }

    /// Reads the rules that come from above the root, when the root is
    /// part of a repository: the `info/exclude` of the repository, which
    /// counts least, and the `.gitignore` files of the folders from the
    /// top of the repository down to the one the root is in.
    fn rules_above(&mut self) {
        let root = fs::canonicalize(&self.root).unwrap_or_else(|_| self.root.clone());
        let Some(top) = root.ancestors().find(|folder| folder.join(".git").exists()) else {
            return;
        };
        let lead: Vec<String> = root
            .strip_prefix(top)
            .into_iter()
            .flat_map(|below| below.components())
            .map(|name| name.as_os_str().to_string_lossy().into_owned())
            .collect();
        let mut folder = top.to_path_buf();
        let files = [top.join(".git/info/exclude")]
            .into_iter()
            .map(|file| (file, 0))
            .chain((0..lead.len()).map(|at| {
                let file = folder.join(".gitignore");
                folder.push(&lead[at]);
                (file, at)
            }))
            .collect::<Vec<_>>();
        for (file, at) in files {
            self.rules.extend(read_rules(&file).map(|rules| Held {
                lead: lead[at..].to_vec(),
                depth: 0,
                rules,
            }));
        }
    }

    /// Starts on the folder at `path`, to which `Walk::names` lead.
    /// Nothing for a folder that cannot be read, for one that has been
    /// gone through already by another way to it, and for a cache; the
    /// first and the last are counted.
    fn enter(&mut self, path: PathBuf, odd: bool, inside: bool) -> Option<Level> {
        let known = fs::metadata(&path).map(|meta| (meta.dev(), meta.ino()));
        let entries = match known {
            Ok(known) if !self.seen.insert(known) => return None,
            Ok(_) => entries(&path),
            Err(e) => Err(e),
        };
        let Ok(entries) = entries else {
            self.left.unreadable += 1;
            return None;
        };
        let has = |name: &str| {
            !self.scope.ignored
                && entries.iter().any(|(entry, kind)| {
                    entry.as_os_str() == OsStr::new(name) && *kind == Kind::File
                })
        };
        // The folder that was asked for is listed whatever it is.
        let below_root = !self.names.is_empty();
        if below_root && has("CACHEDIR.TAG") && is_cache(&path) {
            self.left.caches += 1;
            return None;
        }
        let rules = has(".gitignore")
            .then(|| read_rules(&path.join(".gitignore")))
            .flatten();
        let has_rules = rules.is_some();
        self.rules.extend(rules.map(|rules| Held {
            lead: Vec::new(),
            depth: self.names.len(),
            rules,
        }));
        Some(Level {
            path,
            entries: entries.into_iter(),
            has_rules,
            odd,
            inside,
        })
    }
}

/// The thread's side of a `Listing`.
struct Worker {
    root: PathBuf,
    most: usize,
    to: SyncSender<Msg>,
    stop: Arc<AtomicBool>,
    /// Files listed so far.
    listed: usize,
    /// The files that have not been handed over yet, and when the last
    /// were.
    batch: Vec<File>,
    sent: Instant,
}

impl Worker {
    fn run(mut self) {
        let mut walk = Walk::new(self.root.clone(), Scope::default());
        while !self.stopped() {
            match walk.step() {
                Step::End => break,
                Step::Between => {}
                // Nothing that could be opened.
                Step::Entry(entry) if entry.kind == Kind::Other => {}
                Step::Entry(_) if self.listed == self.most => {
                    walk.left.cut = true;
                    break;
                }
                Step::Entry(entry) => {
                    let raw = entry
                        .odd
                        .then(|| walk.path(&entry))
                        .and_then(|whole| Some(whole.strip_prefix(&self.root).ok()?.to_path_buf()));
                    self.batch.push(File {
                        raw,
                        ..File::new(walk.below(&entry))
                    });
                    self.listed += 1;
                }
            }
            if self.batch.len() >= BATCH || self.sent.elapsed() >= BATCH_EVERY {
                self.hand_over();
            }
        }
        self.hand_over();
        if !self.stopped() {
            let _ = self.to.send(Msg::Done(walk.left));
        }
    }

    fn stopped(&self) -> bool {
        self.stop.load(Ordering::Relaxed)
    }

    /// Sends the files that are waiting, itself waiting for room if
    /// need be. When nobody is there to take them any more, the listing
    /// is over.
    fn hand_over(&mut self) {
        self.sent = Instant::now();
        if self.batch.is_empty() {
            return;
        }
        let files = std::mem::take(&mut self.batch);
        if self.to.send(Msg::Files(files)).is_err() {
            self.stop.store(true, Ordering::Relaxed);
        }
    }
}

/// Whether the `CACHEDIR.TAG` of `folder` starts the way that says the
/// folder is a cache.
fn is_cache(folder: &Path) -> bool {
    let mut start = [0u8; CACHE_TAG.len()];
    fs::File::open(folder.join("CACHEDIR.TAG"))
        .and_then(|mut file| file.read_exact(&mut start))
        .is_ok_and(|()| start == CACHE_TAG)
}

/// The rules of the `.gitignore` at `path`, or of another file of that
/// kind; nothing if it cannot be read, is too long, or has no rules in
/// it.
fn read_rules(path: &Path) -> Option<Rules> {
    let short = fs::metadata(path).is_ok_and(|meta| meta.len() <= RULES_MOST);
    let bytes = short.then(|| fs::read(path).ok()).flatten()?;
    let rules = Rules::read(&String::from_utf8_lossy(&bytes));
    (!rules.is_empty()).then_some(rules)
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::document::tests::TestDir;
    use crate::tree::tests::make;
    use std::os::unix::ffi::OsStringExt;
    use std::os::unix::fs::{PermissionsExt, symlink};

    /// The list of the files below `root`, complete, and what was left
    /// out of it.
    pub fn list_with(root: &Path, most: usize) -> (Vec<File>, Left) {
        let mut listing = Listing::start(root.to_path_buf(), most);
        let mut files = Vec::new();
        loop {
            match listing.next(Duration::from_secs(20)) {
                Some(Msg::Files(more)) => files.extend(more),
                Some(Msg::Done(left)) => return (files, left),
                None => panic!("the listing did not come to an end"),
            }
        }
    }

    fn list(dir: &TestDir) -> (Vec<String>, Left) {
        let (files, left) = list_with(&dir.0, Listing::MOST);
        (files.into_iter().map(|file| file.path).collect(), left)
    }

    #[test]
    fn every_file_below_the_folder_is_listed_in_the_order_of_the_tree() {
        let dir = TestDir::new("files-order");
        make(
            &dir,
            &[
                "README.md",
                "src/main.rs",
                "src/app/results.rs",
                "src/App.rs",
                "docs/notes.txt",
                "empty/",
                "Zebra.txt",
                "apple.txt",
                ".hidden",
            ],
        );
        let (files, left) = list(&dir);
        assert_eq!(
            files,
            [
                "docs/notes.txt",
                "src/app/results.rs",
                "src/App.rs",
                "src/main.rs",
                ".hidden",
                "apple.txt",
                "README.md",
                "Zebra.txt",
            ]
        );
        assert_eq!(left, Left::default());
        let (all, _) = list_with(&dir.0, Listing::MOST);
        assert_eq!(all[1].below(&dir.0), dir.file("src/app/results.rs"));
        assert_eq!(all[1].mask, fuzzy::mask("src/app/results.rs"));
    }

    #[test]
    fn git_s_own_folder_and_what_gitignore_names_are_left_out() {
        let dir = TestDir::new("files-ignored");
        make(
            &dir,
            &[
                ".git/HEAD",
                ".git/objects/ab/cdef",
                "src/main.rs",
                "src/main.o",
                "src/gen/keep.rs",
                "src/gen/made.rs",
                "src/sub/.git",
                "src/sub/lib.rs",
                "target/debug/main",
                "target/debug/deps/main.d",
                "docs/target/notes.txt",
                "docs/draft.tmp",
                "docs/final.txt",
                "notes.tmp",
            ],
        );
        fs::write(dir.file(".gitignore"), "/target\n*.o\n*.tmp\n").unwrap();
        fs::write(dir.file("src/gen/.gitignore"), "*\n!keep.rs\n!.gitignore\n").unwrap();
        fs::write(dir.file("docs/.gitignore"), "!draft.tmp\n").unwrap();
        let (files, left) = list(&dir);
        assert_eq!(
            files,
            [
                "docs/target/notes.txt",
                "docs/.gitignore",
                "docs/draft.tmp",
                "docs/final.txt",
                "src/gen/.gitignore",
                "src/gen/keep.rs",
                "src/sub/lib.rs",
                "src/main.rs",
                ".gitignore",
            ]
        );
        assert_eq!(
            left,
            Left {
                git: 2,
                ignored_folders: 1,
                ignored_files: 3,
                ..Left::default()
            }
        );
    }

    #[test]
    fn a_folder_that_says_it_is_a_cache_is_left_out() {
        let dir = TestDir::new("files-cache");
        make(
            &dir,
            &[
                "target/debug/main",
                "target/release/main",
                "vendor/lib.rs",
                "notes/CACHEDIR.TAG/inside.txt",
                "src/main.rs",
            ],
        );
        let tag = "Signature: 8a477f597d28d172789f06886806bc55\n# made by cargo\n";
        fs::write(dir.file("target/CACHEDIR.TAG"), tag).unwrap();
        // Not the agreed line: a file like any other.
        fs::write(dir.file("vendor/CACHEDIR.TAG"), "Signature: none\n").unwrap();
        let (files, left) = list(&dir);
        assert_eq!(
            files,
            [
                "notes/CACHEDIR.TAG/inside.txt",
                "src/main.rs",
                "vendor/CACHEDIR.TAG",
                "vendor/lib.rs",
            ]
        );
        assert_eq!(
            left,
            Left {
                caches: 1,
                ..Left::default()
            }
        );
        // Asked for by itself, the cache is listed.
        let (inside, left) = list_with(&dir.file("target"), Listing::MOST);
        let inside: Vec<&str> = inside.iter().map(|file| file.path.as_str()).collect();
        assert_eq!(inside, ["debug/main", "release/main", "CACHEDIR.TAG"]);
        assert_eq!(left, Left::default());
    }

    #[test]
    fn links_are_what_they_lead_to_and_what_cannot_be_read_is_counted() {
        let dir = TestDir::new("files-links");
        make(
            &dir,
            &[
                "real/file.txt",
                "real/deep/more.txt",
                "locked/secret.txt",
                "top.txt",
            ],
        );
        symlink("..", dir.file("real/deep/up")).unwrap();
        symlink("real/file.txt", dir.file("link.txt")).unwrap();
        symlink("nowhere", dir.file("broken")).unwrap();
        symlink("real", dir.file("again")).unwrap();
        fs::set_permissions(dir.file("locked"), fs::Permissions::from_mode(0o000)).unwrap();
        let (files, left) = list(&dir);
        fs::set_permissions(dir.file("locked"), fs::Permissions::from_mode(0o755)).unwrap();
        // `again` comes first and is gone through; `real` is the same
        // folder, and so is `up` inside it.
        assert_eq!(
            files,
            [
                "again/deep/more.txt",
                "again/file.txt",
                "link.txt",
                "top.txt"
            ]
        );
        assert_eq!(
            left,
            Left {
                unreadable: 1,
                ..Left::default()
            }
        );
    }

    #[test]
    fn a_name_that_is_not_text_is_shown_as_well_as_can_be_and_still_opens() {
        let dir = TestDir::new("files-odd");
        let odd_folder = OsString::from_vec(b"caf\xE9".to_vec());
        let odd_file = OsString::from_vec(b"na\xEFve.txt".to_vec());
        fs::create_dir(dir.0.join(&odd_folder)).unwrap();
        fs::write(dir.0.join(&odd_folder).join("menu.txt"), "menu").unwrap();
        fs::write(dir.0.join(&odd_file), "naive").unwrap();
        let (files, _) = list_with(&dir.0, Listing::MOST);
        let shown: Vec<&str> = files.iter().map(|file| file.path.as_str()).collect();
        assert_eq!(shown, ["caf\u{FFFD}/menu.txt", "na\u{FFFD}ve.txt"]);
        assert_eq!(
            files[0].below(&dir.0),
            dir.0.join(&odd_folder).join("menu.txt")
        );
        assert_eq!(files[1].below(&dir.0), dir.0.join(&odd_file));
        assert_eq!(fs::read(files[0].below(&dir.0)).unwrap(), b"menu");
    }

    #[test]
    fn the_list_stops_at_a_limit_and_says_so() {
        let dir = TestDir::new("files-most");
        make(&dir, &["a/1.txt", "a/2.txt", "b/3.txt", "4.txt"]);
        let (files, left) = list_with(&dir.0, 3);
        let shown: Vec<&str> = files.iter().map(|file| file.path.as_str()).collect();
        assert_eq!(shown, ["a/1.txt", "a/2.txt", "b/3.txt"]);
        assert!(left.cut);
        let (files, left) = list_with(&dir.0, 4);
        assert_eq!(files.len(), 4);
        assert!(!left.cut, "all of them are listed");
    }

    /// A random number generator, the same every run.
    struct Rng(u64);

    impl Rng {
        fn below(&mut self, n: usize) -> usize {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            (self.0 % n as u64) as usize
        }

        fn one_of<'a>(&mut self, of: &[&'a str]) -> &'a str {
            of[self.below(of.len())]
        }
    }

    #[test]
    fn a_folder_inside_a_repository_goes_by_the_rules_from_above_it_too() {
        let dir = TestDir::new("files-above");
        make(
            &dir,
            &[
                ".git/HEAD",
                "work/src/main.rs",
                "work/src/main.o",
                "work/src/notes.tmp",
                "work/src/gen/made.rs",
                "work/src/old/main.rs",
                "work/src/copies/main.rs",
                "work/other/main.o",
            ],
        );
        fs::create_dir_all(dir.file(".git/info")).unwrap();
        fs::write(dir.file(".git/info/exclude"), "/work/src/copies/\n*.tmp\n").unwrap();
        fs::write(dir.file(".gitignore"), "*.o\n/work/src/gen\n/src\n!*.tmp\n").unwrap();
        fs::write(dir.file("work/.gitignore"), "old/\n").unwrap();
        // From the top, and from two folders down: the same files.
        let (files, left) = list(&dir);
        assert_eq!(
            files,
            [
                "work/src/main.rs",
                "work/src/notes.tmp",
                "work/.gitignore",
                ".gitignore"
            ]
        );
        let all_left = Left {
            git: 1,
            ignored_folders: 3,
            ignored_files: 2,
            ..Left::default()
        };
        assert_eq!(left, all_left);
        let (files, left) = list_with(&dir.file("work/src"), Listing::MOST);
        let files: Vec<&str> = files.iter().map(|file| file.path.as_str()).collect();
        assert_eq!(files, ["main.rs", "notes.tmp"]);
        assert_eq!(
            left,
            Left {
                ignored_folders: 3,
                ignored_files: 1,
                ..Left::default()
            }
        );
        // A folder that is itself ignored is listed when it is asked
        // for, by the rules that say something about what is in it.
        let (files, _) = list_with(&dir.file("work/src/gen"), Listing::MOST);
        assert_eq!(files.len(), 1);
    }

    /// Not part of the normal run, since it needs git: makes folders with
    /// `.gitignore` files at random and compares the list with the files
    /// that git itself does not ignore.
    ///   cargo test --offline --release -- --ignored --nocapture same_files_as_git
    #[test]
    #[ignore = "needs git"]
    fn same_files_as_git() {
        let folders = ["a", "b", "ab", "build", "x.d"];
        let names = [
            "a", "b", "ab.txt", "b.txt", "c.o", "x.tmp", "build", "A.TXT", "[x]", "a b",
        ];
        let rules = [
            "a",
            "b",
            "build",
            "build/",
            "/build",
            "/a",
            "a/",
            "*.txt",
            "*.o",
            "*.tmp",
            "a*",
            "?",
            "?.o",
            "[ab]",
            "[!a]",
            "[a-c].*",
            "*.[ot]*",
            "a/b",
            "a/*",
            "/a/b/",
            "*/b",
            "a/**",
            "**/b",
            "**/a/",
            "a/**/b",
            "**/*.txt",
            "/**/build",
            "x.d",
            "*.d/",
            "/*",
            "/*/",
            "*",
            "\\[x\\]",
            "a\\ b",
            "A.TXT",
            "a.txt",
            "# a",
            "",
            "ab.txt   ",
            "b/**/",
            "**",
            "a**",
            "**b",
            "/a*/b*",
            "[]a]",
            "[a-]",
            "[x",
        ];
        let mut rng = Rng(0x2545_F491_4F6C_DD1D);
        let (mut compared, mut left_out) = (0, 0);
        for round in 0..300 {
            let dir = TestDir::new("files-git");
            let mut made: Vec<String> = Vec::new();
            for _ in 0..30 {
                let depth = rng.below(4);
                let mut path: Vec<&str> = (0..depth).map(|_| rng.one_of(&folders)).collect();
                path.push(rng.one_of(&names));
                made.push(path.join("/"));
            }
            for name in &made {
                // A name that is a folder by now, or below what is a
                // file by now, is passed over.
                let path = dir.file(name);
                if fs::create_dir_all(path.parent().unwrap()).is_ok() && !path.is_dir() {
                    fs::write(&path, name).unwrap();
                }
            }
            let mut written = String::new();
            for at in ["", "a", "b", "a/b", "ab", "build"] {
                let folder = dir.file(at);
                if !folder.is_dir() || (!at.is_empty() && rng.below(3) > 0) {
                    continue;
                }
                let mut text = String::new();
                for _ in 0..1 + rng.below(4) {
                    let bang = if rng.below(4) == 0 { "!" } else { "" };
                    let rule = rng.one_of(&rules);
                    text.push_str(&format!("{bang}{rule}\n"));
                }
                fs::write(folder.join(".gitignore"), &text).unwrap();
                written.push_str(&format!("{at}/.gitignore:\n{text}"));
            }
            let git_in = |folder: &Path, args: &[&str]| {
                std::process::Command::new("git")
                    .args(args)
                    .current_dir(folder)
                    .env("GIT_CONFIG_GLOBAL", "/dev/null")
                    .env("GIT_CONFIG_SYSTEM", "/dev/null")
                    .env("XDG_CONFIG_HOME", dir.file(".git/none"))
                    .output()
                    .expect("git is needed for this test")
            };
            assert!(git_in(&dir.0, &["init", "-q"]).status.success());
            let mut exclude = String::new();
            for _ in 0..rng.below(3) {
                exclude.push_str(&format!("{}\n", rng.one_of(&rules)));
            }
            fs::write(dir.file(".git/info/exclude"), &exclude).unwrap();
            written.push_str(&format!(".git/info/exclude:\n{exclude}"));
            // The whole of it, and two folders below its top by
            // themselves, unless git ignores them altogether.
            for at in ["", "a", "a/b"] {
                let folder = dir.file(at);
                let ignored =
                    !at.is_empty() && git_in(&dir.0, &["check-ignore", "-q", at]).status.success();
                if !folder.is_dir() || ignored {
                    continue;
                }
                let out = git_in(
                    &folder,
                    &["ls-files", "--others", "--exclude-standard", "-z"],
                );
                assert!(out.status.success());
                let mut theirs: Vec<String> = String::from_utf8(out.stdout)
                    .unwrap()
                    .split_terminator('\0')
                    .map(str::to_string)
                    .collect();
                theirs.sort();
                let (files, left) = list_with(&folder, Listing::MOST);
                let mut ours: Vec<String> = files.into_iter().map(|file| file.path).collect();
                ours.sort();
                assert_eq!(ours, theirs, "round {round}, in {at:?}, with\n{written}");
                compared += theirs.len();
                left_out += left.ignored_files + left.ignored_folders;
            }
        }
        println!(
            "300 folders: {compared} files listed by both, {left_out} files and folders left out"
        );
        assert!(left_out > 1000);
    }

    /// Not part of the normal run: how long it takes to list a folder
    /// of 20,000 files that has 40,000 more in a folder that is left
    /// out.
    ///   cargo test --offline --release -- --ignored --nocapture listing_timing
    #[test]
    #[ignore = "timing run on a folder of 60,000 files"]
    fn listing_timing() {
        let dir = TestDir::new("files-timing");
        for folder in 0..600 {
            let top = if folder < 300 { "packages" } else { "target" };
            let path = format!("{top}/p{:02}/d{:02}", folder % 10, folder / 10 % 30);
            fs::create_dir_all(dir.file(&path)).unwrap();
        }
        for n in 0..60_000 {
            let top = if n < 20_000 { "packages" } else { "target" };
            let path = format!("{top}/p{:02}/d{:02}/file_{n}.rs", n % 10, n / 10 % 30);
            fs::write(dir.file(&path), "").unwrap();
        }
        fs::write(dir.file(".gitignore"), "/target\n*.log\n").unwrap();
        fs::create_dir(dir.file(".git")).unwrap();
        for round in 0..5 {
            let start = Instant::now();
            let mut listing = Listing::start(dir.0.clone(), Listing::MOST);
            let (mut files, mut first) = (0, None);
            loop {
                match listing.next(Duration::from_secs(20)) {
                    Some(Msg::Files(more)) => {
                        first.get_or_insert(start.elapsed());
                        files += more.len();
                    }
                    Some(Msg::Done(left)) => {
                        assert_eq!((left.git, left.ignored_folders), (1, 1));
                        break;
                    }
                    None => panic!("the listing did not come to an end"),
                }
            }
            println!(
                "round {round}: {files} files in {:.2?}, the first of them after {:.2?}",
                start.elapsed(),
                first.unwrap()
            );
        }
    }

    #[test]
    fn a_listing_nobody_takes_from_waits_and_one_that_is_dropped_ends() {
        let dir = TestDir::new("files-stop");
        let names: Vec<String> = (0..3000).map(|n| format!("d{}/f{n}.txt", n % 30)).collect();
        let names: Vec<&str> = names.iter().map(String::as_str).collect();
        make(&dir, &names);
        let mut listing = Listing::start(dir.0.clone(), Listing::MOST);
        let first = listing.next(Duration::from_secs(20));
        assert!(matches!(first, Some(Msg::Files(files)) if !files.is_empty()));
        let stop = listing.stop.clone();
        drop(listing);
        assert!(stop.load(Ordering::Relaxed));
        // A folder that is not there: an empty list, and one folder
        // that could not be read.
        let (files, left) = list_with(&dir.file("gone"), Listing::MOST);
        assert!(files.is_empty());
        assert_eq!(left.unreadable, 1);
        // All of it, when it is taken to the end.
        let (files, _) = list_with(&dir.0, Listing::MOST);
        assert_eq!(files.len(), 3000);
    }
}
