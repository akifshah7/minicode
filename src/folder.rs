//! Find in the whole folder: the files under a folder are searched for
//! what the find bar's kind of question asks (`find.rs`), and the lines
//! that have a hit come back file by file.
//!
//! Which files, `files::Scope` says. The folder is gone through by the
//! walk that makes the quick opener's list (`files::Walk`), so what that
//! list leaves out is left out here: `.git`, what git is told to ignore,
//! folders that are caches. A scope that takes in what is ignored goes
//! through everything. Of what is gone through, the scope's filter says
//! which files are read (`filter.rs`).
//!
//! The search is done by a thread of its own (`Hunt`). Reading a folder
//! or a file can take as long as the disk likes, and a file can be as
//! big as it likes; none of that may hold up a key in the window, which
//! only looks, now and then, at what the thread has sent it so far.
//!
//! A file is read as a tab would read it (`Document::read`), so a
//! line number or a place in the text means the same here as in the tab
//! that later shows the file. A file that is open in a tab is searched
//! as it is in that tab, not as it is on the disk.

use crate::document::{Document, Encoding};
use crate::files::{Left, Scope, Step, Walk};
use crate::find::{Query, Search};
use crate::rope::Rope;
use std::fs::{self, File};
use std::io::Read;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, SyncSender, TryRecvError, TrySendError};
use std::time::{Duration, Instant};

/// How much is kept, and how much is read.
#[derive(Clone, Copy, Debug)]
pub struct Limits {
    /// Of one file, at most this many lines with a hit are listed. Its
    /// hits are counted to the end all the same.
    pub lines_a_file: usize,
    /// With this many lines listed in all, the search stops.
    pub lines: usize,
    /// A file longer than this many bytes is not read.
    pub bytes: u64,
    /// How much of a file is searched, and how much of it is read from
    /// the disk, before the thread looks whether it has been told to
    /// stop.
    pub slice: usize,
}

impl Limits {
    pub const USUAL: Limits = Limits {
        lines_a_file: 1000,
        lines: 20_000,
        bytes: 256 << 20,
        slice: 1 << 20,
    };
}

/// The most bytes of a line that are kept to be shown, and how far into
/// them the first hit may start: of a line whose first hit comes later,
/// what is kept starts `LEAD_KEPT` bytes before that hit.
const SHOWN_MOST: usize = 240;
const LEAD_MOST: usize = 40;
const LEAD_KEPT: usize = 20;
/// How often the thread says how far it has got.
const TALLY_EVERY: Duration = Duration::from_millis(40);
/// How many messages may wait to be taken. When the window does not get
/// round to taking them, the thread waits; it does not pile them up.
const WAITING_MOST: usize = 1024;

/// A line that has a hit.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Line {
    /// Which line of the file it is, counting from 0.
    pub number: usize,
    /// Where the line starts in the text of the file.
    pub start: usize,
    /// The first hit on the line, as a stretch of that text.
    pub hit: Range<usize>,
    /// What is shown of the line: all of it but the blanks it starts
    /// with, or of a long one the part around the first hit.
    pub shown: String,
    /// Where `shown` starts in the text of the file.
    pub at: usize,
    /// More than blanks is left out before `shown`, and anything after it.
    pub cut_front: bool,
    pub cut_end: bool,
    /// The hits in `shown`, as stretches of its bytes, in order.
    pub marks: Vec<Range<usize>>,
}

/// A file that has hits.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Found {
    pub path: PathBuf,
    /// Its path below the folder that is searched, written with `/`.
    pub name: String,
    /// How many hits it has.
    pub hits: usize,
    /// The lines that have them, from the top of the file.
    pub lines: Vec<Line>,
    /// There are lines with hits after those.
    pub more_lines: bool,
}

/// What a search has been through.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Counts {
    /// Files that were searched, and the bytes of text in them.
    pub searched: usize,
    pub bytes: u64,
    /// Files left out: not text (a zero byte in it, or the mark of
    /// UTF-16 before something else), not to be read, longer than
    /// `Limits::bytes`.
    pub binary: usize,
    pub unreadable: usize,
    pub too_big: usize,
    /// What was not gone through: folders that could not be read, with
    /// whatever is in them, what git ignores, and what the filter does
    /// not name.
    pub left: Left,
    /// The search stopped at `Limits::lines` lines: there may be more.
    pub stopped: bool,
    /// The search came to an end it should not have: its thread could
    /// not be started, or died.
    pub broke: bool,
}

pub enum Msg {
    File(Found),
    /// How far the search has got.
    Tally(Counts),
    /// The search is over. Nothing comes after this.
    Done(Counts),
}

/// A search of a folder, under way or over. Dropping it stops the
/// search: the thread ends at the next file, or the next slice of a big
/// one, and nobody waits for it.
pub struct Hunt {
    from: Receiver<Msg>,
    stop: Arc<AtomicBool>,
    /// The last tally that came in.
    tally: Counts,
    over: bool,
}

impl Hunt {
    /// Starts searching the files under `root` that are in `scope` for
    /// `query`. `open` is the text of each file that is open in a tab,
    /// under the one spelling its path comes down to
    /// (`Document::real_path`).
    pub fn start(
        root: PathBuf,
        scope: Scope,
        query: Query,
        open: Vec<(PathBuf, Rope)>,
        limits: Limits,
    ) -> Hunt {
        let (to, from) = mpsc::sync_channel(WAITING_MOST);
        let stop = Arc::new(AtomicBool::new(false));
        let worker = Worker {
            root,
            scope: Some(scope),
            query,
            open,
            limits,
            to,
            stop: stop.clone(),
            counts: Counts::default(),
            lines: 0,
            search: Search::new(),
            told: Instant::now(),
            buf: Vec::new(),
        };
        // If the thread cannot be started, its end of the channel is
        // dropped with it, which `next` reports as a search that broke.
        let _ = std::thread::Builder::new()
            .name("folder search".to_string())
            .spawn(move || worker.run());
        Hunt {
            from,
            stop,
            tally: Counts::default(),
            over: false,
        }
    }

    /// The next thing the search has to say, waiting up to `wait` for
    /// it. `None` when there is nothing yet, and after `Msg::Done`.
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
            Ok(Msg::Tally(counts)) => {
                self.tally = counts;
                Some(Msg::Tally(counts))
            }
            Ok(Msg::Done(counts)) => {
                self.over = true;
                Some(Msg::Done(counts))
            }
            Ok(found) => Some(found),
            Err(false) => None,
            // The thread has gone without saying that it was done.
            Err(true) => {
                self.over = true;
                Some(Msg::Done(Counts {
                    broke: true,
                    ..self.tally
                }))
            }
        }
    }

    /// Tells the search to stop where it is. What it had sent can still
    /// be taken.
    #[cfg(test)]
    pub fn stop(&self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

impl Drop for Hunt {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

/// Gives the memory that was freed back to the system. The system's
/// allocator keeps what a thread has freed for the next thread that
/// may want it: after a search that read a file of 30 MB, the program
/// would hold on to 30 MB more than before it, until it ends.
#[cfg(all(target_os = "linux", target_env = "gnu"))]
fn give_back() {
    unsafe extern "C" {
        fn malloc_trim(pad: usize) -> std::ffi::c_int;
    }
    // SAFETY: `malloc_trim` may be called at any time from any thread;
    // it only returns free memory to the system.
    unsafe {
        malloc_trim(0);
    }
}

#[cfg(not(all(target_os = "linux", target_env = "gnu")))]
fn give_back() {}

/// The thread's side of a `Hunt`.
struct Worker {
    root: PathBuf,
    /// Which files are searched; taken by the walk when it starts.
    scope: Option<Scope>,
    query: Query,
    open: Vec<(PathBuf, Rope)>,
    limits: Limits,
    to: SyncSender<Msg>,
    stop: Arc<AtomicBool>,
    counts: Counts,
    /// Lines listed so far, in all files.
    lines: usize,
    search: Search,
    /// When the last tally was sent.
    told: Instant,
    buf: Vec<u8>,
}

impl Worker {
    fn run(mut self) {
        // The pattern is read once, here, for all the files.
        self.search.set(&Rope::new(), Some(&self.query));
        if self.search.error().is_none() && !self.query.text.is_empty() {
            self.walk();
        }
        if !self.stopped() {
            let _ = self.to.send(Msg::Done(self.counts));
        }
        // The texts that were read are let go of here, and the room
        // they took is given back.
        drop(self);
        give_back();
    }

    fn stopped(&self) -> bool {
        self.stop.load(Ordering::Relaxed)
    }

    /// Sends `msg`, waiting for room if need be. When nobody is there
    /// to take it any more, the search is over.
    fn send(&mut self, msg: Msg) {
        if self.to.send(msg).is_err() {
            self.stop.store(true, Ordering::Relaxed);
        }
    }

    /// Says how far the search has got, if it has not for a while. A
    /// tally for which there is no room is not waited for.
    fn tell(&mut self) {
        if self.told.elapsed() >= TALLY_EVERY {
            self.told = Instant::now();
            if let Err(TrySendError::Disconnected(_)) = self.to.try_send(Msg::Tally(self.counts)) {
                self.stop.store(true, Ordering::Relaxed);
            }
        }
    }

    /// Goes through the folder and everything below it that is in the
    /// scope, in the order the file tree lists them: in each folder its
    /// folders first, each with all that is in it, then its files.
    fn walk(&mut self) {
        let scope = self.scope.take().unwrap_or_default();
        let mut walk = Walk::new(self.root.clone(), scope);
        loop {
            self.counts.left = walk.left;
            if self.stopped() {
                return;
            }
            match walk.step() {
                Step::End => return,
                Step::Between => {}
                Step::Entry(entry) => self.file(&walk.path(&entry)),
            }
            self.tell();
        }
    }

    /// The text of the file at `path` as the tab that has it open has
    /// it, if one does.
    fn open_text(&self, path: &Path) -> Option<Rope> {
        // Only for a name that some tab has is the path worked out in
        // full, which asks the system about every part of it.
        let name = path.file_name()?;
        if !self
            .open
            .iter()
            .any(|(open, _)| open.file_name() == Some(name))
        {
            return None;
        }
        let real = fs::canonicalize(path).ok()?;
        let (_, text) = self.open.iter().find(|(open, _)| *open == real)?;
        Some(text.clone())
    }

    /// The text of the file at `path`, read from the disk. Nothing for
    /// what is left out, which is counted; nothing either, uncounted,
    /// for what is no file at all, such as a pipe.
    fn read(&mut self, path: &Path) -> Option<Rope> {
        let meta = match fs::metadata(path) {
            Ok(meta) => meta,
            Err(_) => {
                self.counts.unreadable += 1;
                return None;
            }
        };
        // Devices and pipes can block forever or never end.
        if !meta.is_file() {
            return None;
        }
        if meta.len() > self.limits.bytes {
            self.counts.too_big += 1;
            return None;
        }
        let Ok(mut file) = File::open(path) else {
            self.counts.unreadable += 1;
            return None;
        };
        let mut bytes = Vec::with_capacity(meta.len() as usize + 1);
        loop {
            let before = bytes.len();
            match (&mut file)
                .take(self.limits.slice as u64)
                .read_to_end(&mut bytes)
            {
                Ok(0) => break,
                Ok(_) => {}
                Err(_) => {
                    self.counts.unreadable += 1;
                    return None;
                }
            }
            // As a tab would refuse it: a zero byte, which text never
            // holds and programs, pictures and archives do. Most of
            // those have one near their start, and are let go of there.
            // Only UTF-16 text is full of them, and is read to its end.
            if Encoding::utf16_of(&bytes).is_none() && bytes[before..].contains(&0) {
                self.counts.binary += 1;
                return None;
            }
            // It has grown since it was looked at.
            if bytes.len() as u64 > self.limits.bytes {
                self.counts.too_big += 1;
                return None;
            }
            if self.stopped() {
                return None;
            }
        }
        if Encoding::utf16_of(&bytes).is_none() {
            return Some(Document::from_bytes(bytes).text);
        }
        match Document::read(bytes) {
            Ok(doc) => Some(doc.text),
            // It has the mark of UTF-16 and is something else.
            Err(_) => {
                self.counts.binary += 1;
                None
            }
        }
    }

    /// Searches one file, and sends what was found in it.
    fn file(&mut self, path: &Path) {
        let text = match self.open_text(path) {
            Some(text) => text,
            None => match self.read(path) {
                Some(text) => text,
                None => return,
            },
        };
        self.counts.searched += 1;
        self.counts.bytes += text.len() as u64;
        // How many lines of this file may be listed.
        let room = self.limits.lines_a_file.min(self.limits.lines - self.lines);
        let mut found = Found {
            path: path.to_path_buf(),
            name: String::new(),
            hits: 0,
            lines: Vec::new(),
            more_lines: false,
        };
        // Where the last line that was listed ends, before its break.
        let mut line_end = 0;
        self.search.begin(&text);
        loop {
            self.search.work(self.limits.slice);
            let hits = self.search.hits().len();
            found.hits += hits;
            for index in 0..hits {
                if found.more_lines {
                    // From here on the hits are only counted.
                    break;
                }
                let hit = self.search.hit(index);
                if let Some(line) = found.lines.last_mut().filter(|_| hit.start <= line_end) {
                    line.mark(&hit);
                } else if found.lines.len() == room {
                    found.more_lines = true;
                } else {
                    let number = text.byte_to_line(hit.start);
                    let range = text.line_range(number);
                    line_end = range.end;
                    found
                        .lines
                        .push(Line::new(&text, number, range, hit, &mut self.buf));
                }
            }
            // The hits of a slice are done with: a file with millions
            // of them takes no more room than one with a few.
            self.search.forget_hits();
            if !self.search.pending() {
                break;
            }
            if self.stopped() {
                return;
            }
        }
        if found.hits == 0 {
            return;
        }
        let below = path.strip_prefix(&self.root).unwrap_or(path);
        found.name = below.to_string_lossy().into_owned();
        self.lines += found.lines.len();
        self.send(Msg::File(found));
        if self.lines >= self.limits.lines {
            self.counts.stopped = true;
            let _ = self.to.send(Msg::Done(self.counts));
            self.stop.store(true, Ordering::Relaxed);
        }
    }
}

impl Line {
    /// Line `number` of `text`, which is at `range` without its break,
    /// and has `hit` as its first hit.
    fn new(
        text: &Rope,
        number: usize,
        range: Range<usize>,
        hit: Range<usize>,
        buf: &mut Vec<u8>,
    ) -> Line {
        let (len, first) = (range.len(), hit.start - range.start);
        // The blanks the line starts with are left out.
        let blank = |&byte: &u8| byte == b' ' || byte == b'\t';
        let mut lead = 0;
        while lead < first {
            buf.clear();
            text.read_bytes(
                range.start + lead..range.start + first.min(lead + 4096),
                buf,
            );
            let blanks = buf
                .iter()
                .position(|byte| !blank(byte))
                .unwrap_or(buf.len());
            lead += blanks;
            if blanks < buf.len() {
                break;
            }
        }
        let mut from = match first - lead > LEAD_MOST {
            true => first - LEAD_KEPT,
            false => lead,
        };
        // Both ends are put between two characters: the start forward,
        // which leaves it before the hit, and the end back. A character
        // is at most four bytes.
        buf.clear();
        text.read_bytes(
            range.start + from..range.start + len.min(from + SHOWN_MOST + 4),
            buf,
        );
        let to_line_end = from + buf.len() == len;
        let skip = buf.iter().position(|&byte| !inside(byte)).unwrap_or(0);
        from += skip;
        let mut end = buf.len();
        if !to_line_end || end - skip > SHOWN_MOST {
            end = (skip + SHOWN_MOST).min(buf.len() - 1);
            while end > skip && inside(buf[end]) {
                end -= 1;
            }
        }
        let shown = String::from_utf8_lossy(&buf[skip..end]).into_owned();
        let mut line = Line {
            number,
            start: range.start,
            at: range.start + from,
            cut_front: from > lead,
            cut_end: from + shown.len() < len,
            shown,
            marks: Vec::new(),
            hit: hit.clone(),
        };
        line.mark(&hit);
        line
    }

    /// Marks `hit`, a hit that starts on this line, as far as it lies
    /// in what is shown of the line.
    fn mark(&mut self, hit: &Range<usize>) {
        let end = self.at + self.shown.len();
        if hit.start >= self.at && hit.start <= end {
            self.marks
                .push(hit.start - self.at..hit.end.min(end) - self.at);
        }
    }

    /// Whether `text` still has this line as it was when it was found:
    /// the line starts where it did, what is shown of it is still
    /// there, and so is the place where the hit ends.
    pub fn still_in(&self, text: &Rope) -> bool {
        let end = self.at + self.shown.len();
        if self.number >= text.line_count()
            || text.line_to_byte(self.number) != self.start
            || end.max(self.hit.end) > text.len()
        {
            return false;
        }
        let mut bytes = Vec::new();
        text.read_bytes(self.at..end, &mut bytes);
        if bytes != self.shown.as_bytes() {
            return false;
        }
        // A hit that goes on past what is shown ends between two
        // characters, as it did.
        bytes.clear();
        text.read_bytes(self.hit.end..(self.hit.end + 1).min(text.len()), &mut bytes);
        !bytes.first().is_some_and(|&byte| inside(byte))
    }
}

/// A byte that is inside a character and does not start one.
fn inside(byte: u8) -> bool {
    (0x80..0xC0).contains(&byte)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::tests::TestDir;
    use crate::filter::Filter;
    use crate::rope::tests::Rng;
    use std::os::unix::fs::PermissionsExt;

    fn text(text: &str) -> Query {
        Query {
            text: text.to_string(),
            ..Query::default()
        }
    }

    fn pattern(text: &str) -> Query {
        Query {
            text: text.to_string(),
            case: true,
            regex: true,
            ..Query::default()
        }
    }

    /// Writes files below `dir`, making the folders they are in.
    fn write(dir: &TestDir, files: &[(&str, &str)]) {
        for (name, text) in files {
            let path = dir.file(name);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
        }
    }

    /// A search left to finish: the files it found, and what it counted.
    fn hunt_with(
        dir: &TestDir,
        query: Query,
        open: Vec<(PathBuf, Rope)>,
        limits: Limits,
    ) -> (Vec<Found>, Counts) {
        hunt_in(dir, Scope::default(), query, open, limits)
    }

    fn hunt_in(
        dir: &TestDir,
        scope: Scope,
        query: Query,
        open: Vec<(PathBuf, Rope)>,
        limits: Limits,
    ) -> (Vec<Found>, Counts) {
        let mut hunt = Hunt::start(dir.0.clone(), scope, query, open, limits);
        let mut files = Vec::new();
        loop {
            match hunt.next(Duration::from_secs(60)) {
                Some(Msg::File(found)) => files.push(found),
                Some(Msg::Tally(_)) => {}
                Some(Msg::Done(counts)) => {
                    assert!(hunt.next(Duration::ZERO).is_none(), "nothing after Done");
                    return (files, counts);
                }
                None => panic!("the search did not finish"),
            }
        }
    }

    fn hunt(dir: &TestDir, query: Query) -> (Vec<Found>, Counts) {
        hunt_with(dir, query, Vec::new(), Limits::USUAL)
    }

    /// What was found, as the panel lists it: a file with its hits, then
    /// its lines, each with its number and `[` `]` around the hits.
    fn listed(files: &[Found]) -> Vec<String> {
        let mut out = Vec::new();
        for file in files {
            out.push(format!("{} ({})", file.name, file.hits));
            for line in &file.lines {
                let mut shown = line.shown.clone();
                for mark in line.marks.iter().rev() {
                    shown.insert(mark.end, ']');
                    shown.insert(mark.start, '[');
                }
                out.push(format!(
                    "  {}: {}{shown}{}",
                    line.number + 1,
                    if line.cut_front { "..." } else { "" },
                    if line.cut_end { "..." } else { "" },
                ));
            }
            if file.more_lines {
                out.push("  more".to_string());
            }
        }
        out
    }

    #[test]
    fn every_file_below_the_folder_is_searched_in_the_order_of_the_tree() {
        let dir = TestDir::new("folder-order");
        write(
            &dir,
            &[
                ("zebra.txt", "one cat\n"),
                ("Apple.txt", "no such animal\n"),
                (
                    "banana.txt",
                    "Cat and cat\n\n\tthe third line has a CAT too\n",
                ),
                ("src/deep/down/here.rs", "fn cat() {}\n"),
                ("src/main.rs", "// nothing\nlet cat = cat();"),
                (".hidden/notes", "a hidden cat"),
                ("empty.txt", ""),
            ],
        );
        fs::create_dir_all(dir.file("nothing/in/here")).unwrap();
        let (files, counts) = hunt(&dir, text("cat"));
        assert_eq!(
            listed(&files),
            [
                ".hidden/notes (1)",
                "  1: a hidden [cat]",
                "src/deep/down/here.rs (1)",
                "  1: fn [cat]() {}",
                "src/main.rs (2)",
                "  2: let [cat] = [cat]();",
                "banana.txt (3)",
                "  1: [Cat] and [cat]",
                "  3: the third line has a [CAT] too",
                "zebra.txt (1)",
                "  1: one [cat]",
            ]
        );
        assert_eq!(
            counts,
            Counts {
                searched: 7,
                bytes: 117,
                ..Counts::default()
            }
        );
        assert_eq!(files[0].path, dir.file(".hidden/notes"));

        // The options are those of the find bar.
        let whole = Query {
            case: true,
            word: true,
            ..text("cat")
        };
        let (files, _) = hunt(&dir, whole);
        assert_eq!(
            listed(&files),
            [
                ".hidden/notes (1)",
                "  1: a hidden [cat]",
                "src/deep/down/here.rs (1)",
                "  1: fn [cat]() {}",
                "src/main.rs (2)",
                "  2: let [cat] = [cat]();",
                "banana.txt (1)",
                "  1: Cat and [cat]",
                "zebra.txt (1)",
                "  1: one [cat]",
            ]
        );
        // What is nowhere, and nothing at all.
        let (files, counts) = hunt(&dir, text("dog"));
        assert_eq!((files.len(), counts.searched), (0, 7));
        let (files, counts) = hunt(&dir, text(""));
        assert_eq!((files.len(), counts), (0, Counts::default()));
    }

    #[test]
    fn what_is_not_text_or_cannot_be_read_is_left_out_and_counted() {
        let dir = TestDir::new("folder-left-out");
        write(
            &dir,
            &[
                ("a.txt", "a word\n"),
                ("locked.txt", "a word nobody may read\n"),
                ("locked/inside.txt", "a word in a folder nobody may read\n"),
                (
                    "big.txt",
                    "a word in a file of more than sixty bytes, which is too many here\n",
                ),
                ("z.txt", "the last word\n"),
            ],
        );
        fs::write(dir.file("program"), b"\x7fELF\x02\x01\x01\0\0 word \0").unwrap();
        // A zero byte far into the file, past the first slice of it.
        let mut late = b"word ".repeat(11);
        late.push(0);
        fs::write(dir.file("late-zero"), late).unwrap();
        // "word" in UTF-16, with its byte order mark, and the same cut
        // off in the middle of the d, which is no text.
        fs::write(dir.file("utf16.txt"), b"\xFF\xFEw\0o\0r\0d\0").unwrap();
        fs::write(dir.file("utf16-cut.txt"), b"\xFF\xFEw\0o\0r\0d").unwrap();
        // What is no file at all: a socket, and a link that leads nowhere.
        let _socket = std::os::unix::net::UnixListener::bind(dir.file("socket")).unwrap();
        std::os::unix::fs::symlink("nowhere", dir.file("dangling")).unwrap();
        let mode = |name: &str, mode: u32| {
            fs::set_permissions(dir.file(name), fs::Permissions::from_mode(mode)).unwrap();
        };
        mode("locked.txt", 0o000);
        mode("locked", 0o000);
        let limits = Limits {
            bytes: 60,
            slice: 16,
            ..Limits::USUAL
        };
        let (files, counts) = hunt_with(&dir, text("word"), Vec::new(), limits);
        mode("locked", 0o755);
        assert_eq!(
            listed(&files),
            [
                "a.txt (1)",
                "  1: a [word]",
                "utf16.txt (1)",
                "  1: [word]",
                "z.txt (1)",
                "  1: the last [word]"
            ]
        );
        assert_eq!(
            counts,
            Counts {
                searched: 3,
                bytes: 25,
                binary: 3,
                unreadable: 2,
                too_big: 1,
                left: Left {
                    unreadable: 1,
                    ..Left::default()
                },
                ..Counts::default()
            }
        );

        // A folder that is not there.
        let gone = TestDir(dir.file("no-such-folder"));
        let (files, counts) = hunt(&gone, text("word"));
        assert_eq!(
            (files.len(), counts),
            (
                0,
                Counts {
                    left: Left {
                        unreadable: 1,
                        ..Left::default()
                    },
                    ..Counts::default()
                }
            )
        );
    }

    /// The names of the files that were found, in the order they came.
    fn names(files: &[Found]) -> Vec<&str> {
        files.iter().map(|file| file.name.as_str()).collect()
    }

    const CACHE_TAG: &str = "Signature: 8a477f597d28d172789f06886806bc55\n";

    #[test]
    fn what_the_quick_opener_leaves_out_is_not_searched_unless_the_scope_takes_it_in() {
        let dir = TestDir::new("folder-ignored");
        write(
            &dir,
            &[
                (".git/config", "a word of git's own\n"),
                (
                    ".gitignore",
                    "build/\n*.log\n# not a word of this is looked for\n",
                ),
                ("build/out.txt", "a word that was built\n"),
                ("debug.log", "a word in a log\n"),
                ("docs/.gitignore", "/drafts\n!keep.log\n"),
                ("docs/drafts/one.md", "a word in a draft\n"),
                ("docs/guide.md", "a word in the guide\n"),
                ("docs/keep.log", "a word in a log that is kept\n"),
                ("src/main.rs", "// a word\n"),
                ("target/CACHEDIR.TAG", CACHE_TAG),
                ("target/debug/main.d", "a word of the build\n"),
            ],
        );
        let (files, counts) = hunt(&dir, text("word"));
        assert_eq!(
            names(&files),
            [
                "docs/guide.md",
                "docs/keep.log",
                "src/main.rs",
                ".gitignore"
            ]
        );
        assert_eq!(
            counts,
            Counts {
                searched: 5,
                bytes: 125,
                left: Left {
                    git: 1,
                    caches: 1,
                    ignored_folders: 2,
                    ignored_files: 1,
                    ..Left::default()
                },
                ..Counts::default()
            }
        );
        // They are the files that the quick opener offers, one for one.
        let (offered, left) = crate::files::tests::list_with(&dir.0, usize::MAX);
        let offered: Vec<&str> = offered.iter().map(|file| file.path.as_str()).collect();
        assert_eq!(
            offered,
            [
                "docs/.gitignore",
                "docs/guide.md",
                "docs/keep.log",
                "src/main.rs",
                ".gitignore"
            ]
        );
        assert_eq!(left, counts.left);

        // With what is ignored taken in, everything is gone through, as
        // the file tree shows it, and nothing is read for rules.
        let everything = || Scope {
            ignored: true,
            ..Scope::default()
        };
        let (files, counts) = hunt_in(&dir, everything(), text("word"), Vec::new(), Limits::USUAL);
        assert_eq!(
            names(&files),
            [
                ".git/config",
                "build/out.txt",
                "docs/drafts/one.md",
                "docs/guide.md",
                "docs/keep.log",
                "src/main.rs",
                "target/debug/main.d",
                ".gitignore",
                "debug.log",
            ]
        );
        assert_eq!((counts.searched, counts.left), (11, Left::default()));
    }

    #[test]
    fn the_filter_says_which_of_the_files_are_read() {
        let dir = TestDir::new("folder-filter");
        write(
            &dir,
            &[
                ("src/main.rs", "// a word\n"),
                ("src/app/panel.rs", "// a word\n"),
                ("src/notes.md", "a word\n"),
                ("tests/it.rs", "// a word\n"),
                ("tests/data/big.rs", "// a word\n"),
                ("packages/auth/tests/job.rs", "// a word\n"),
                ("packages/auth/src/job.rs", "// a word\n"),
                ("README.md", "a word\n"),
                ("build.rs", "// a word\n"),
                ("locked.md", "a word nobody may read\n"),
                (
                    "old/locked/inside.rs",
                    "// a word in a folder nobody may read\n",
                ),
            ],
        );
        let mode = |name: &str, mode: u32| {
            fs::set_permissions(dir.file(name), fs::Permissions::from_mode(mode)).unwrap();
        };
        mode("locked.md", 0o000);
        mode("old/locked", 0o000);
        let filtered = |filter: &str| {
            let scope = Scope {
                filter: Filter::read(filter).expect("a filter that can be read"),
                ..Scope::default()
            };
            let (files, counts) = hunt_in(&dir, scope, text("word"), Vec::new(), Limits::USUAL);
            (
                names(&files).join(" "),
                counts.searched,
                (counts.left.filtered_folders, counts.left.filtered_files),
                (counts.unreadable, counts.left.unreadable),
            )
        };
        // All the searches first, and the folder made readable again
        // before anything is looked at: one that is not cannot be
        // removed, by this test or the next run of it.
        let found = [
            "*.rs, !tests/, !old",
            "",
            "src/, !*.md",
            "/src, /tests/*.rs",
            "*.zig, !old/",
        ]
        .map(filtered);
        mode("old/locked", 0o755);
        // What the filter does not name is not opened, and a folder it
        // leaves out is not gone into: the two that may not be read are
        // not tried.
        assert_eq!(
            found[0],
            (
                "packages/auth/src/job.rs src/app/panel.rs src/main.rs build.rs".to_string(),
                4,
                (3, 3),
                (0, 0)
            )
        );
        // Without a filter they are, and are counted.
        assert_eq!(
            found[1],
            (
                "packages/auth/src/job.rs packages/auth/tests/job.rs src/app/panel.rs \
                 src/main.rs src/notes.md tests/data/big.rs tests/it.rs build.rs README.md"
                    .to_string(),
                9,
                (0, 0),
                (1, 1)
            )
        );
        // A folder that is named: all that is in it, at any depth.
        assert_eq!(
            found[2],
            (
                "packages/auth/src/job.rs src/app/panel.rs src/main.rs".to_string(),
                3,
                (0, 7),
                (0, 1)
            )
        );
        // A path is from the folder that is searched.
        assert_eq!(
            found[3].0,
            "src/app/panel.rs src/main.rs src/notes.md tests/it.rs"
        );
        // Nothing is named by it: nothing is read.
        assert_eq!(found[4], (String::new(), 0, (1, 10), (0, 0)));

        // The filter and what git ignores, each on its own.
        write(
            &dir,
            &[(".gitignore", "/tests\n"), ("tests/.gitignore", "")],
        );
        let rs = |ignored: bool| Scope {
            ignored,
            filter: Filter::read("*.rs").unwrap(),
        };
        let found = |scope: Scope| {
            let (files, counts) = hunt_in(&dir, scope, text("word"), Vec::new(), Limits::USUAL);
            (files.len(), counts.left.ignored_folders)
        };
        assert_eq!(found(rs(false)), (6, 1));
        assert_eq!(found(rs(true)), (8, 0));
    }

    #[test]
    fn links_are_what_they_lead_to_but_no_folder_is_gone_through_twice() {
        let dir = TestDir::new("folder-links");
        write(
            &dir,
            &[
                ("real/file.txt", "here is the word\n"),
                ("real/more/other.txt", "another word\n"),
            ],
        );
        let link = |to: &str, name: &str| {
            std::os::unix::fs::symlink(to, dir.file(name)).unwrap();
        };
        // Back to the folder above, to the folder itself, and to a file.
        link("..", "real/up");
        link(".", "real/more/round");
        link("real/file.txt", "link-to-file.txt");
        // A second way to a folder that is gone through anyway.
        link("real/more", "also-more");
        let (files, counts) = hunt(&dir, text("word"));
        assert_eq!(
            listed(&files),
            [
                "also-more/other.txt (1)",
                "  1: another [word]",
                "real/file.txt (1)",
                "  1: here is the [word]",
                "link-to-file.txt (1)",
                "  1: here is the [word]",
            ]
        );
        assert_eq!(counts.searched, 3);
        assert_eq!(counts.left.unreadable, 0);
    }

    #[test]
    fn a_place_in_what_was_found_is_that_place_in_the_tab_that_opens_the_file() {
        let dir = TestDir::new("folder-places");
        let latin1 = b"caf\xE9 au lait\r\nun autre caf\xE9, s'il vous pla\xEEt\r\n".to_vec();
        fs::write(dir.file("latin1.txt"), latin1).unwrap();
        fs::write(
            dir.file("bom.txt"),
            "\u{FEFF}first\r\nthe café is here\r\nand the last café".as_bytes(),
        )
        .unwrap();
        fs::write(dir.file("mixed.txt"), "one café\r\ntwo café\nthree café\r").unwrap();
        // UTF-16, the high byte of each two first, with CR LF.
        let utf16 = "\u{FEFF}no hit\r\n𝄞 café\r\nle café";
        let utf16: Vec<u8> = utf16.encode_utf16().flat_map(u16::to_be_bytes).collect();
        fs::write(dir.file("utf16.txt"), utf16).unwrap();
        let (files, counts) = hunt(&dir, text("CAFÉ"));
        assert_eq!(
            listed(&files),
            [
                "bom.txt (2)",
                "  2: the [café] is here",
                "  3: and the last [café]",
                "latin1.txt (2)",
                "  1: [café] au lait",
                "  2: un autre [café], s'il vous plaît",
                "mixed.txt (3)",
                "  1: one [café]",
                "  2: two [café]",
                "  3: three [café]\r",
                "utf16.txt (2)",
                "  2: 𝄞 [café]",
                "  3: le [café]",
            ]
        );
        assert_eq!(counts.searched, 4);
        for file in &files {
            let doc = Document::open_existing(&file.path).unwrap();
            for line in &file.lines {
                assert!(
                    line.still_in(&doc.text),
                    "{} line {}",
                    file.name,
                    line.number
                );
                assert_eq!(doc.text.slice(line.hit.clone()), "café");
                assert_eq!(doc.text.byte_to_line(line.hit.start), line.number);
                assert_eq!(doc.text.line_to_byte(line.number), line.start);
            }
        }

        // A text that has changed since is told apart.
        let line = &files[0].lines[0];
        let doc = Document::open_existing(&files[0].path).unwrap();
        let mut edited = doc.text.clone();
        edited.insert(0, "x");
        assert!(!line.still_in(&edited), "everything moved by one");
        let mut edited = doc.text.clone();
        edited.insert(doc.text.len(), "x");
        assert!(line.still_in(&edited), "a change after the line");
        let mut edited = doc.text.clone();
        edited.delete(line.hit.start..line.hit.start + 1);
        edited.insert(line.hit.start, "k");
        assert!(!line.still_in(&edited), "the hit is no longer one");
        assert!(
            !line.still_in(&Rope::from_text("first\n")),
            "the line has gone"
        );
    }

    #[test]
    fn lines_are_listed_up_to_a_limit_and_the_hits_counted_to_the_end() {
        let dir = TestDir::new("folder-limits");
        let many: String = (0..50)
            .map(|n| format!("{n}: tick and tick\nnothing\n"))
            .collect();
        write(
            &dir,
            &[
                ("a.txt", &many),
                ("b.txt", &many),
                ("c.txt", &many),
                ("d.txt", &many),
            ],
        );
        let limits = Limits {
            lines_a_file: 10,
            ..Limits::USUAL
        };
        let (files, counts) = hunt_with(&dir, text("tick"), Vec::new(), limits);
        assert_eq!(files.len(), 4);
        for file in &files {
            assert_eq!(
                (file.hits, file.lines.len(), file.more_lines),
                (100, 10, true)
            );
            assert_eq!(file.lines[9].number, 18);
            assert_eq!(file.lines[9].marks, [3..7, 12..16]);
        }
        assert!(!counts.stopped);

        // With a limit on the lines of all files, the search stops there.
        let limits = Limits {
            lines_a_file: 10,
            lines: 25,
            ..Limits::USUAL
        };
        let (files, counts) = hunt_with(&dir, text("tick"), Vec::new(), limits);
        let lines: Vec<usize> = files.iter().map(|file| file.lines.len()).collect();
        assert_eq!(lines, [10, 10, 5]);
        assert!(files.iter().all(|file| file.hits == 100 && file.more_lines));
        assert_eq!((counts.searched, counts.stopped), (3, true));

        // A file whose lines are all listed says so.
        let (files, _) = hunt(&dir, text("49: tick"));
        assert_eq!(files.len(), 4);
        assert!(files.iter().all(|file| file.hits == 1 && !file.more_lines));
    }

    #[test]
    fn a_file_that_is_open_in_a_tab_is_searched_as_it_is_there() {
        let dir = TestDir::new("folder-open");
        write(
            &dir,
            &[
                ("saved.txt", "the old word\n"),
                ("sub/saved.txt", "another old word\n"),
                ("other.txt", "an old word too\n"),
            ],
        );
        let real = fs::canonicalize(dir.file("saved.txt")).unwrap();
        let open = vec![
            (
                real,
                Rope::from_text("typed since: a new word\nand an old one\n"),
            ),
            // A tab for a file that is not below the folder, or not there.
            (
                PathBuf::from("/nowhere/other.txt"),
                Rope::from_text("old old old"),
            ),
        ];
        let (files, counts) = hunt_with(&dir, text("old"), open.clone(), Limits::USUAL);
        assert_eq!(
            listed(&files),
            [
                "sub/saved.txt (1)",
                "  1: another [old] word",
                "other.txt (1)",
                "  1: an [old] word too",
                "saved.txt (1)",
                "  2: and an [old] one",
            ]
        );
        assert_eq!(counts.searched, 3);
        let (files, _) = hunt_with(&dir, text("new"), open, Limits::USUAL);
        assert_eq!(
            listed(&files),
            ["saved.txt (1)", "  1: typed since: a [new] word"]
        );
    }

    #[test]
    fn of_a_long_line_the_part_around_its_first_hit_is_shown() {
        let dir = TestDir::new("folder-long-lines");
        let long = format!(
            "\t    {}needle and needle{}needle\n{}needle",
            "é".repeat(500),
            "ü".repeat(500),
            " ".repeat(5000),
        );
        write(
            &dir,
            &[("long.txt", &long), ("short.txt", "    \t  needle  \n")],
        );
        let (files, _) = hunt(&dir, text("needle"));
        assert_eq!(
            listed(&files),
            [
                "long.txt (4)".to_string(),
                format!(
                    "  1: ...{}[needle] and [needle]{}...",
                    "é".repeat(10),
                    "ü".repeat(101)
                ),
                "  2: [needle]".to_string(),
                "short.txt (1)".to_string(),
                "  1: [needle]  ".to_string(),
            ]
        );
        let line = &files[0].lines[0];
        assert!(line.shown.len() <= SHOWN_MOST);
        let doc = Document::open_existing(&files[0].path).unwrap();
        assert!(line.still_in(&doc.text));
        assert_eq!(
            doc.text.slice(line.at..line.at + line.shown.len()),
            line.shown
        );

        // A hit that goes on past what is shown is marked as far as that
        // goes; one that is longer than a line, to the end of its line.
        let (files, _) = hunt(&dir, pattern("needle.*"));
        assert_eq!(files[0].hits, 2);
        let line = &files[0].lines[0];
        assert_eq!(line.marks.len(), 1);
        assert_eq!(line.marks[0], 20..line.shown.len());
        assert!(line.cut_front && line.cut_end);
        assert!(line.still_in(&doc.text));
        let (files, _) = hunt(&dir, pattern(r"needle\s+needle"));
        assert_eq!(
            listed(&files).last().unwrap(),
            &format!("  1: ...{}[needle]", "ü".repeat(10))
        );
        assert!(!files[0].lines[0].cut_end);
    }

    #[test]
    fn patterns_are_looked_for_as_the_find_bar_looks_for_them() {
        let dir = TestDir::new("folder-patterns");
        write(
            &dir,
            &[
                (
                    "a.rs",
                    "fn sum_1(limit: u64) {}\nfn other() {}\n\nfn sum_22(limit: u8) {}",
                ),
                ("b.txt", "sum_x\n"),
            ],
        );
        let (files, _) = hunt(&dir, pattern(r"fn sum_(\d+)\(limit: (\w+)\)"));
        assert_eq!(
            listed(&files),
            [
                "a.rs (2)",
                "  1: [fn sum_1(limit: u64)] {}",
                "  4: [fn sum_22(limit: u8)] {}",
            ]
        );
        // Hits without text: one at the start of every line.
        let (files, _) = hunt(&dir, pattern("^"));
        assert_eq!(
            listed(&files),
            [
                "a.rs (4)",
                "  1: []fn sum_1(limit: u64) {}",
                "  2: []fn other() {}",
                "  3: []",
                "  4: []fn sum_22(limit: u8) {}",
                "b.txt (2)",
                "  1: []sum_x",
                "  2: []",
            ]
        );
        let (files, _) = hunt(&dir, pattern("$"));
        assert_eq!(
            listed(&files)[1..3],
            ["  1: fn sum_1(limit: u64) {}[]", "  2: fn other() {}[]"]
        );
        // Capitals and whole words, as asked for.
        let any_case = Query {
            case: false,
            ..pattern("FN [a-z]+")
        };
        assert_eq!(hunt(&dir, any_case).0[0].hits, 3);
        assert_eq!(hunt(&dir, pattern("FN [a-z]+")).0.len(), 0);
        let whole = Query {
            word: true,
            ..pattern("sum_.")
        };
        assert_eq!(
            listed(&hunt(&dir, whole).0),
            [
                "a.rs (1)",
                "  1: fn [sum_1](limit: u64) {}",
                "b.txt (1)",
                "  1: [sum_x]"
            ]
        );
        // A pattern that cannot be read finds nothing, in no time.
        let (files, counts) = hunt(&dir, pattern("(sum"));
        assert_eq!((files.len(), counts), (0, Counts::default()));
    }

    #[test]
    fn what_is_found_is_what_the_find_bar_finds_in_each_file() {
        use crate::regex::tests::{random_regex, random_text};
        let dir = TestDir::new("folder-random");
        let seeds = 60u64;
        let (mut with_hits, mut sliced) = (0, 0);
        for seed in 1..=seeds {
            let mut rng = Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15));
            let mut texts = Vec::new();
            for n in 0..3 {
                let size = [20, 300, 3000][rng.below(3)];
                let pieces = rng.below(size);
                let text = random_text(&mut rng, pieces);
                fs::write(dir.file(&format!("{n}.txt")), &text).unwrap();
                texts.push(text);
            }
            let query = Query {
                text: random_regex(&mut rng),
                case: rng.below(3) > 0,
                word: rng.below(4) == 0,
                regex: true,
            };
            let mut unread = Search::new();
            unread.set(&Rope::new(), Some(&query));
            if unread.error().is_some() {
                continue;
            }
            // Slices of a few bytes, so that every file takes many.
            let limits = Limits {
                slice: 1 + rng.below(200),
                ..Limits::USUAL
            };
            let (files, counts) = hunt_with(&dir, query.clone(), Vec::new(), limits);
            assert_eq!(counts.searched, 3);
            let mut files = files.iter();
            for (n, text) in texts.iter().enumerate() {
                let said = format!("seed {seed}: {query:?} in {text:?}");
                // A file is read as a tab reads it.
                let rope = Document::from_bytes(text.as_bytes().to_vec()).text;
                // And looked through by a search that starts afresh.
                let mut search = Search::new();
                search.set(&rope, Some(&query));
                while search.work(usize::MAX) {}
                let hits: Vec<Range<usize>> =
                    (0..search.hits().len()).map(|i| search.hit(i)).collect();
                if hits.is_empty() {
                    continue;
                }
                let found = files
                    .next()
                    .unwrap_or_else(|| panic!("nothing found. {said}"));
                assert_eq!(found.name, format!("{n}.txt"), "{said}");
                with_hits += 1;
                sliced += usize::from(hits.len() > 1 && rope.len() > 2 * limits.slice);
                assert_eq!(found.hits, hits.len(), "{said}");
                assert!(!found.more_lines, "{said}");
                // The first hit that starts on each line.
                let mut firsts: Vec<(usize, Range<usize>)> = Vec::new();
                for hit in &hits {
                    let line = rope.byte_to_line(hit.start);
                    if firsts.last().is_none_or(|(last, _)| *last != line) {
                        firsts.push((line, hit.clone()));
                    }
                }
                let lines: Vec<(usize, Range<usize>)> = found
                    .lines
                    .iter()
                    .map(|line| (line.number, line.hit.clone()))
                    .collect();
                assert_eq!(lines, firsts, "{said}");
                for line in &found.lines {
                    assert!(line.still_in(&rope), "{said}");
                    let end = line.at + line.shown.len();
                    assert_eq!(rope.slice(line.at..end), line.shown, "{said}");
                    // The marks are the hits that start on the line, in
                    // what is shown of it.
                    let range = rope.line_range(line.number);
                    let marks: Vec<Range<usize>> = hits
                        .iter()
                        .filter(|hit| hit.start >= range.start && hit.start <= range.end)
                        .filter(|hit| hit.start >= line.at && hit.start <= end)
                        .map(|hit| hit.start - line.at..hit.end.min(end) - line.at)
                        .collect();
                    assert_eq!(line.marks, marks, "{said}");
                }
            }
            assert!(files.next().is_none(), "seed {seed}: a file too many");
        }
        // Enough of them had something to find, in more than one slice.
        assert!(
            with_hits >= seeds as usize / 2,
            "{with_hits} files with hits"
        );
        assert!(sliced >= seeds as usize / 4, "{sliced} files in slices");
    }

    #[test]
    fn a_big_file_is_searched_in_slices_and_its_hits_let_go_of() {
        let dir = TestDir::new("folder-big");
        // 400 KB: several of the stretches a plain search goes by.
        let line = "let total = total + 1; // and nothing else on this line\n";
        let big = line.repeat(400_000 / line.len());
        let lines = big.len() / line.len();
        write(&dir, &[("big.rs", &big)]);
        let limits = Limits {
            slice: 1000,
            ..Limits::USUAL
        };
        for query in [text("total"), pattern("total")] {
            let (files, counts) = hunt_with(&dir, query, Vec::new(), limits);
            assert_eq!(files.len(), 1);
            assert_eq!(files[0].hits, 2 * lines);
            assert_eq!(files[0].lines.len(), 1000);
            assert!(files[0].more_lines);
            assert_eq!(files[0].lines[999].number, 999);
            assert_eq!(files[0].lines[999].marks, [4..9, 12..17]);
            assert_eq!(counts.bytes, big.len() as u64);
        }
    }

    #[test]
    fn a_search_nobody_takes_from_waits_and_one_that_is_stopped_ends() {
        let dir = TestDir::new("folder-stop");
        let count = WAITING_MOST + 500;
        for n in 0..count {
            fs::write(dir.file(&format!("{n:05}.txt")), "a word\n").unwrap();
        }
        let mut hunt = Hunt::start(
            dir.0.clone(),
            Scope::default(),
            text("word"),
            Vec::new(),
            Limits::USUAL,
        );
        // Nothing is taken: the thread fills the room there is and waits.
        // Then it is told to stop, and what it had sent is taken.
        std::thread::sleep(Duration::from_millis(100));
        hunt.stop();
        let mut files = 0;
        let counts = loop {
            match hunt.next(Duration::from_secs(60)) {
                Some(Msg::File(_)) => files += 1,
                Some(Msg::Tally(_)) => {}
                Some(Msg::Done(counts)) => break counts,
                None => panic!("the search did not end"),
            }
        };
        assert!(files <= WAITING_MOST + 1, "{files} files were sent");
        assert!(files < count);
        // It did not get to say that it was done.
        assert!(counts.broke);
        assert!(hunt.next(Duration::ZERO).is_none());

        // One that is dropped ends too: its thread lets go of the folder.
        let hunt = Hunt::start(
            dir.0.clone(),
            Scope::default(),
            text("word"),
            Vec::new(),
            Limits::USUAL,
        );
        let stop = hunt.stop.clone();
        drop(hunt);
        let started = Instant::now();
        while Arc::strong_count(&stop) > 1 {
            assert!(
                started.elapsed() < Duration::from_secs(60),
                "the thread goes on"
            );
            std::thread::sleep(Duration::from_millis(1));
        }
    }
}
