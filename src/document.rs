//! A file being edited: its text, where it lives on disk, and how it was
//! encoded there so that saving writes it back the same way.

mod load;

use crate::rope::Rope;
pub use load::PART;
use load::{Arrived, Intake, Loading, Sizes, Snapshot};
use std::borrow::Cow;
use std::fs::{self, File};
use std::io::{self, BufWriter, Read, Write};
use std::ops::Range;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Encoding {
    Utf8,
    /// UTF-8 with a byte order mark at the start of the file.
    Utf8Bom,
    /// One byte per character. Used for files that are not valid UTF-8, since
    /// it can hold any byte and so never changes a file it cannot understand.
    Latin1,
    /// Two bytes per character, or four, the low byte of each two first;
    /// with a byte order mark at the start of the file that says so.
    Utf16Le,
    /// The same with the high byte first.
    Utf16Be,
}

impl Encoding {
    pub fn label(self) -> &'static str {
        match self {
            Encoding::Utf8 => "UTF-8",
            Encoding::Utf8Bom => "UTF-8 BOM",
            Encoding::Latin1 => "Latin-1",
            Encoding::Utf16Le => "UTF-16 LE",
            Encoding::Utf16Be => "UTF-16 BE",
        }
    }

    /// What a file in this encoding starts with before its text.
    fn mark(self) -> &'static [u8] {
        match self {
            Encoding::Utf8 | Encoding::Latin1 => &[],
            Encoding::Utf8Bom => &BOM,
            Encoding::Utf16Le => &[0xFF, 0xFE],
            Encoding::Utf16Be => &[0xFE, 0xFF],
        }
    }

    /// The encoding that the first bytes of a file say it is in, if they
    /// say UTF-16: its byte order mark, in one byte order or the other.
    pub fn utf16_of(bytes: &[u8]) -> Option<Encoding> {
        [Encoding::Utf16Le, Encoding::Utf16Be]
            .into_iter()
            .find(|encoding| bytes.starts_with(encoding.mark()))
    }
}

const BOM: [u8; 3] = [0xEF, 0xBB, 0xBF];

/// What is said of a file that is no text.
const BINARY: &str = "it is a binary file, not text";

/// The letters of `Mixed::kinds`.
const CRLF: u8 = b'c';
const LF: u8 = b'l';

/// How the line breaks of a text are written in its file. In memory every
/// line ends with a single `\n`. A copy shares everything with the
/// original, as a copy of the text does, so undo keeps one with every
/// text it keeps.
#[derive(Clone)]
pub struct LineEnds {
    /// The file uses CR LF line ends: all of them are, or more than half.
    /// The CRs are put back when saving, and a line break that is typed
    /// or pasted gets one.
    crlf: bool,
    /// Set for a file with line ends of both kinds, which each stay as
    /// they are; see `Document::replace`.
    mixed: Option<Mixed>,
}

/// How each line break is written in a file that has line ends of both
/// kinds.
#[derive(Clone)]
struct Mixed {
    /// A letter for each line break of the text, in order: `CRLF` or `LF`.
    /// Kept in a rope so that a break added or taken out among millions
    /// costs no more than the edit of the text does.
    kinds: Rope,
    /// How many of them are not the kind the document's new line breaks
    /// get. With none left the file is of one kind.
    odd: usize,
}

pub struct Document {
    pub text: Rope,
    pub path: Option<PathBuf>,
    pub encoding: Encoding,
    ends: LineEnds,
    /// The text differs from what was last saved, or from what was opened.
    pub modified: bool,
    /// The path did not exist when opened; the file appears on first save.
    pub is_new: bool,
    /// Copies left by saves that died part-way have been cleared away.
    swept: bool,
    /// A number for the text as it is now. Every change gives the text a
    /// number never used before; undo and redo put an earlier text back
    /// together with its number. Equal numbers mean equal texts.
    version: u64,
    /// The highest number given out so far.
    newest: u64,
    /// The number of the text that was opened or last saved.
    saved: u64,
    /// The reading of the file, while it is still going on.
    loading: Option<Loading>,
}

/// What `Document::take_loaded` did to the text.
#[derive(Debug, PartialEq, Eq)]
pub enum Grown {
    Nothing,
    /// More of the file is at its end.
    More,
    /// The same, and that is all of it.
    All,
    /// It is another text from its start, and whether that is all of it.
    Changed(bool),
    /// The file cannot be had: why.
    Failed(String),
}

impl Document {
    pub fn empty() -> Document {
        Document {
            text: Rope::new(),
            path: None,
            encoding: Encoding::Utf8,
            ends: LineEnds {
                crlf: false,
                mixed: None,
            },
            modified: false,
            is_new: true,
            swept: false,
            version: 0,
            newest: 0,
            saved: 0,
            loading: None,
        }
    }

    /// The document that the bytes of a file are, in whichever encoding
    /// they are in; or why they cannot be edited as text, in words fit for
    /// the status line.
    pub fn read(bytes: Vec<u8>) -> Result<Document, String> {
        let mut intake = Intake::new(true);
        intake.feed(&bytes)?;
        intake.end()?;
        Ok(Document::of(intake.snapshot()))
    }

    /// The same for bytes that are known to be UTF-8 or, failing that,
    /// Latin-1, which any bytes are.
    pub fn from_bytes(bytes: Vec<u8>) -> Document {
        let mut intake = Intake::new(false);
        // Nothing is refused that is not looked for.
        let _ = intake.feed(&bytes).and_then(|()| intake.end());
        Document::of(intake.snapshot())
    }

    /// The document of a file that held what `snapshot` has.
    fn of(snapshot: Snapshot) -> Document {
        Document {
            text: snapshot.text,
            encoding: snapshot.encoding,
            ends: snapshot.ends,
            is_new: false,
            ..Document::empty()
        }
    }

    /// Opens `path`. A path that does not exist yet gives an empty document
    /// that will be written there on save. Anything that cannot be edited as
    /// text is refused, with the reason in words fit for the status line.
    pub fn open(path: &Path) -> Result<Document, String> {
        Document::load(path, true, Sizes::default())
    }

    /// Opens a file that is expected to be there, such as one picked from a
    /// list. If it has gone in the meantime that is an error like any
    /// other, where `open` would start a new file of that name.
    pub fn open_existing(path: &Path) -> Result<Document, String> {
        Document::load(path, false, Sizes::default())
    }

    fn load(path: &Path, may_be_new: bool, sizes: Sizes) -> Result<Document, String> {
        let gone = || "it is no longer there".to_string();
        let mut doc = match fs::metadata(path) {
            Err(e) if e.kind() == io::ErrorKind::NotFound && may_be_new => Document::empty(),
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Err(gone()),
            Err(e) => return Err(reason(&e)),
            Ok(meta) if meta.is_dir() => return Err("it is a folder, not a file".to_string()),
            // Devices and pipes can block forever or never end.
            Ok(meta) if !meta.is_file() => return Err("it is not a regular file".to_string()),
            Ok(meta) => {
                let file = File::open(path).map_err(|e| match e.kind() {
                    // Gone between being looked at and being read.
                    io::ErrorKind::NotFound => gone(),
                    _ => read_reason(&e),
                })?;
                // A small file is read here and now. Of a big one only
                // the start is, so that its tab opens with text in it and
                // what is plainly no text gets no tab; the rest follows.
                let whole = meta.len() <= sizes.whole_most;
                let first = if whole { usize::MAX } else { sizes.part };
                Document::from_source(Box::new(file), Some(meta.len()), first, sizes.part)?
            }
        };
        doc.path = Some(path.to_path_buf());
        Ok(doc)
    }

    /// The document that `source` holds the bytes of. The `first` bytes
    /// are read before this returns, and what is no text by then is
    /// refused. If there are more, a thread reads them, `part` bytes at
    /// a time, and the document is `loading` until `take_loaded` has
    /// been handed the last of them. `size` is how many bytes there are
    /// in all, where that is known.
    pub fn from_source(
        mut source: Box<dyn Read + Send>,
        size: Option<u64>,
        first: usize,
        part: usize,
    ) -> Result<Document, String> {
        let mut intake = Intake::new(true);
        let mut buf = Vec::new();
        let mut read = 0;
        let mut ended = false;
        while read < first && !ended {
            buf.clear();
            let want = (first - read).min(PART) as u64;
            let got = (&mut source)
                .take(want)
                .read_to_end(&mut buf)
                .map_err(|e| read_reason(&e))?;
            intake.feed(&buf)?;
            read += got;
            ended = (got as u64) < want;
        }
        if ended {
            intake.end()?;
            return Ok(Document::of(intake.snapshot()));
        }
        let mut doc = Document::of(intake.snapshot());
        doc.loading = Some(Loading::start(source, intake, read as u64, size, part));
        Ok(doc)
    }

    /// The file is still being read: the text is its start, and grows
    /// with every `take_loaded`. Until it is whole it cannot be edited
    /// or saved.
    pub fn is_loading(&self) -> bool {
        self.loading.is_some()
    }

    /// How many bytes of the file are in the text so far, and how many
    /// the file has, if that is known; none when it has all been read.
    pub fn loaded(&self) -> Option<(u64, Option<u64>)> {
        self.loading.as_ref().map(|load| (load.read, load.size))
    }

    /// How many lines the text has; of a file that is still being read,
    /// about how many it is going to have, going by the lines so far.
    /// The line numbers are given their room by this, once and not
    /// again with every digit more.
    pub fn lines_expected(&self) -> usize {
        let lines = self.text.line_count();
        match self.loaded() {
            Some((read, Some(size))) if read > 0 => {
                lines.max((lines as u128 * size as u128 / read as u128) as usize)
            }
            _ => lines,
        }
    }

    /// Takes what has been read of the file since the last call, waiting
    /// up to `wait` for it. The text only ever grows at its end, with
    /// one exception: a file that turns out not to be UTF-8 far into it
    /// is Latin-1 from its start (`Grown::Changed`). When reading fails,
    /// or the file is no text after all, the document is of no use and
    /// the reason is returned for the status line.
    pub fn take_loaded(&mut self, wait: Duration) -> Grown {
        let Some(loading) = &mut self.loading else {
            return Grown::Nothing;
        };
        let (snapshot, all) = match loading.take(wait) {
            Arrived::Nothing => return Grown::Nothing,
            Arrived::More(snapshot) => (snapshot, false),
            Arrived::All(snapshot) => (snapshot, true),
            Arrived::Failed(why) => {
                self.loading = None;
                return Grown::Failed(why);
            }
        };
        let changed = snapshot.encoding != self.encoding && self.text.len() > 0;
        self.text = snapshot.text;
        self.ends = snapshot.ends;
        self.encoding = snapshot.encoding;
        // A new text, and the one that counts as saved.
        self.newest += 1;
        self.version = self.newest;
        self.saved = self.version;
        if all {
            self.loading = None;
            if self.path.is_none() {
                // What came in through a pipe is in no file yet.
                self.saved = u64::MAX;
                self.modified = true;
            }
        }
        match (changed, all) {
            (true, _) => Grown::Changed(all),
            (false, true) => Grown::All,
            (false, false) => Grown::More,
        }
    }

    pub fn name(&self) -> String {
        match &self.path {
            Some(path) => path
                .file_name()
                .unwrap_or(path.as_os_str())
                .to_string_lossy()
                .into_owned(),
            None => "untitled".to_string(),
        }
    }

    pub fn line_end_label(&self) -> &'static str {
        match (self.ends.crlf, self.ends.mixed.is_some()) {
            (true, false) => "CRLF",
            (false, false) => "LF",
            (true, true) => "CRLF (mixed)",
            (false, true) => "LF (mixed)",
        }
    }

    /// How the line breaks are written: what `restore` needs beside the
    /// text to put it back.
    pub fn line_ends(&self) -> LineEnds {
        self.ends.clone()
    }

    /// Whether the file's line ends are CR LF: what a new line break gets.
    pub fn is_crlf(&self) -> bool {
        self.ends.crlf
    }

    /// Whether the file has line ends of both kinds.
    pub fn has_mixed_line_ends(&self) -> bool {
        self.ends.mixed.is_some()
    }

    /// Makes every line end CR LF, or every one LF, and new ones too. It
    /// is an edit like any other, though the text in memory is the same
    /// before and after. False, and nothing done, when the file has no
    /// other line ends already.
    pub fn set_line_ends(&mut self, crlf: bool) -> bool {
        if self.ends.crlf == crlf && self.ends.mixed.is_none() {
            return false;
        }
        self.ends = LineEnds { crlf, mixed: None };
        self.newest += 1;
        self.version = self.newest;
        self.modified = true;
        true
    }

    /// Notes that of the line breaks from the `first` on, `gone` went and
    /// `come` new ones stand there. Where as many came as went, a stretch
    /// of lines was changed and not their number: each line break is still
    /// the kind it was. Otherwise those that came are the document's kind.
    fn put_breaks(&mut self, first: usize, gone: usize, come: usize) {
        let Some(ends) = &mut self.ends.mixed else {
            return;
        };
        if gone == come {
            return;
        }
        debug_assert!(first + gone <= ends.kinds.len());
        if first + gone > ends.kinds.len() {
            self.ends.mixed = None;
            return;
        }
        let own = if self.ends.crlf { CRLF } else { LF };
        let odd: usize = ends
            .kinds
            .chunks(first..first + gone)
            .map(|kinds| kinds.bytes().filter(|&kind| kind != own).count())
            .sum();
        ends.odd -= odd;
        ends.kinds.delete(first..first + gone);
        ends.kinds
            .insert(first, &String::from(own as char).repeat(come));
        if ends.odd == 0 {
            self.ends.mixed = None;
        }
    }

    /// Puts `text` in place of the whole text, as an edit like any
    /// other: what replacing every hit of a search comes to. `puts` says
    /// where it differs from the text there is: every stretch that is
    /// replaced, in order, as where it starts in the text there is, how
    /// many bytes go and how many come. It is asked only for a text with
    /// line ends of both kinds, which stay as they are outside those
    /// stretches.
    pub fn set_text(&mut self, text: Rope, puts: impl FnOnce() -> Vec<(usize, usize, usize)>) {
        if self.ends.mixed.is_some() {
            let mut shift = 0isize;
            let breaks: Vec<(usize, usize, usize)> = puts()
                .into_iter()
                .filter_map(|(at, gone, come)| {
                    let new = at.saturating_add_signed(shift);
                    shift += come as isize - gone as isize;
                    let gone = breaks_in(&self.text, at..at + gone);
                    let come = breaks_in(&text, new..new + come);
                    // Most stretches have no line break in them, and which
                    // line one is in costs more to find than that.
                    (gone != come).then(|| (self.text.byte_to_line(at), gone, come))
                })
                .collect();
            // Last first, so that the earlier ones are still where they were.
            for &(first, gone, come) in breaks.iter().rev() {
                self.put_breaks(first, gone, come);
            }
            // Stretches that do not add up to the new text would leave the
            // wrong line ends on every line after them.
            let fits = |ends: &Mixed| ends.kinds.len() + 1 == text.line_count();
            debug_assert!(self.ends.mixed.as_ref().is_none_or(fits));
            if !self.ends.mixed.as_ref().is_none_or(fits) {
                self.ends.mixed = None;
            }
        }
        self.text = text;
        self.newest += 1;
        self.version = self.newest;
        self.modified = true;
    }

    /// Where the text changes a piece at a time: replaces `range` with
    /// `text`. In a text with line ends of both kinds, the line breaks
    /// outside `range` stay the kind they are; for those in it see
    /// `put_breaks`.
    pub fn replace(&mut self, range: Range<usize>, text: &str) {
        debug_assert!(
            !self.is_loading(),
            "a text that is being read is not edited"
        );
        if range.is_empty() && text.is_empty() {
            return;
        }
        if self.ends.mixed.is_some() {
            let gone = breaks_in(&self.text, range.clone());
            let come = text.bytes().filter(|&b| b == b'\n').count();
            if gone != come {
                self.put_breaks(self.text.byte_to_line(range.start), gone, come);
            }
        }
        self.text.delete(range.clone());
        self.text.insert(range.start, text);
        self.newest += 1;
        self.version = self.newest;
        self.modified = true;
    }

    /// The number of the text as it is now; see the `version` field.
    pub fn version(&self) -> u64 {
        self.version
    }

    /// The text is the one that was opened or last saved.
    pub fn is_as_saved(&self) -> bool {
        self.version == self.saved
    }

    /// Puts back a text this document held before, with the line ends
    /// (`line_ends`) and the number it had then: what undo and redo do.
    /// The document counts as modified unless that text is the one last
    /// saved.
    pub fn restore(&mut self, text: Rope, ends: LineEnds, version: u64) {
        self.text = text;
        self.ends = ends;
        self.version = version;
        self.modified = !self.is_as_saved();
    }

    /// Makes typed or pasted text fit the document: line ends become `\n`,
    /// and in a Latin-1 file characters it cannot hold become `?`.
    pub fn clean_input<'a>(&self, text: &'a str) -> Cow<'a, str> {
        let latin1 = self.encoding == Encoding::Latin1;
        if !text.contains('\r') && !(latin1 && text.chars().any(|c| c as u32 > 0xFF)) {
            return Cow::Borrowed(text);
        }
        let mut out = text.replace("\r\n", "\n").replace('\r', "\n");
        if latin1 {
            out = out
                .chars()
                .map(|c| if c as u32 > 0xFF { '?' } else { c })
                .collect();
        }
        Cow::Owned(out)
    }

    /// Writes the document in its on-disk form. Returns the number of bytes.
    pub fn write_to(&self, out: &mut impl Write) -> io::Result<u64> {
        let mark = self.encoding.mark();
        out.write_all(mark)?;
        let mut written = mark.len() as u64;
        let mut buf: Vec<u8> = Vec::new();
        // The kind of each line break in turn, where they differ.
        let mut kinds = self.ends.mixed.as_ref().map(|ends| {
            ends.kinds
                .chunks(0..ends.kinds.len())
                .flat_map(|kinds| kinds.bytes())
        });
        for chunk in self.text.chunks(0..self.text.len()) {
            let chunk: Cow<str> = match &mut kinds {
                Some(kinds) => {
                    let mut out = String::with_capacity(chunk.len() + chunk.len() / 16);
                    for line in chunk.split_inclusive('\n') {
                        let Some(line) = line.strip_suffix('\n') else {
                            out.push_str(line);
                            continue;
                        };
                        let crlf = kinds.next().map_or(self.ends.crlf, |kind| kind == CRLF);
                        out.push_str(line);
                        out.push_str(if crlf { "\r\n" } else { "\n" });
                    }
                    Cow::Owned(out)
                }
                None if self.ends.crlf => Cow::Owned(chunk.replace('\n', "\r\n")),
                None => Cow::Borrowed(chunk),
            };
            buf.clear();
            let bytes = match self.encoding {
                Encoding::Utf8 | Encoding::Utf8Bom => chunk.as_bytes(),
                Encoding::Latin1 => {
                    buf.extend(chunk.chars().map(|c| {
                        if c as u32 > 0xFF {
                            b'?'
                        } else {
                            c as u32 as u8
                        }
                    }));
                    &buf[..]
                }
                Encoding::Utf16Le => {
                    buf.extend(chunk.encode_utf16().flat_map(u16::to_le_bytes));
                    &buf[..]
                }
                Encoding::Utf16Be => {
                    buf.extend(chunk.encode_utf16().flat_map(u16::to_be_bytes));
                    &buf[..]
                }
            };
            out.write_all(bytes)?;
            written += bytes.len() as u64;
        }
        Ok(written)
    }

    /// Saves to the document's path, replacing the file in one step (see
    /// `replace_file`). On failure the document stays modified and the error
    /// says why in words fit for the status line.
    pub fn save(&mut self) -> Result<u64, String> {
        // The start of a file written over the whole of it would be the
        // end of the rest.
        if self.is_loading() {
            return Err("it is still being read".to_string());
        }
        let path = self.path.clone().ok_or("this text has no file name")?;
        let written = replace_file(&path, |file| self.write_file(file))?;
        self.modified = false;
        self.saved = self.version;
        self.is_new = false;
        if !self.swept {
            self.swept = true;
            remove_leftovers(&resolve(&path));
        }
        Ok(written)
    }

    /// Saves to `path`, which becomes the document's file. On failure the
    /// document keeps the file it had, or none.
    pub fn save_as(&mut self, path: &Path) -> Result<u64, String> {
        let old_path = self.path.replace(path.to_path_buf());
        let old_swept = std::mem::take(&mut self.swept);
        let result = self.save();
        if result.is_err() {
            self.path = old_path;
            self.swept = old_swept;
        }
        result
    }

    /// Whether `path` names the file this document is saved to, however it
    /// is written: relative or absolute, or through a symlink.
    pub fn is_at(&self, path: &Path) -> bool {
        self.path
            .as_ref()
            .is_some_and(|own| identity(own) == identity(path))
    }

    /// The file this document is saved to, spelled the one way that every
    /// path to it comes down to.
    pub fn real_path(&self) -> Option<PathBuf> {
        self.path.as_deref().map(identity)
    }

    /// Why a save would fail right now for a reason already plain to see: a
    /// new file whose folder does not exist. `None` when nothing is known.
    pub fn unsavable(&self) -> Option<String> {
        let path = self.path.as_ref().filter(|_| self.is_new)?;
        let target = resolve(path);
        let folder = parent_of(&target);
        (!target.exists() && !folder.is_dir())
            .then(|| format!("{} does not exist", folder_words(path, folder)))
    }

    fn write_file(&self, file: File) -> io::Result<u64> {
        let mut out = BufWriter::with_capacity(1 << 16, file);
        let written = self.write_to(&mut out)?;
        out.flush()?;
        out.get_ref().sync_all()?;
        Ok(written)
    }
}

/// How many line breaks `range` of `text` has. A short stretch is read, a
/// long one worked out from the lines its two ends are in.
fn breaks_in(text: &Rope, range: Range<usize>) -> usize {
    if range.len() > 256 {
        return text.byte_to_line(range.end) - text.byte_to_line(range.start);
    }
    text.chunks(range)
        .map(|chunk| chunk.bytes().filter(|&b| b == b'\n').count())
        .sum()
}

/// Why a file could not be read, in plain words.
fn read_reason(error: &io::Error) -> String {
    match error.kind() {
        io::ErrorKind::PermissionDenied => "you have no permission to read it".to_string(),
        _ => reason(error),
    }
}

/// An error from the system in plain words, without the error number.
pub fn reason(error: &io::Error) -> String {
    let text = error.to_string();
    match text.find(" (os error") {
        Some(cut) => text[..cut].to_string(),
        None => text,
    }
}

fn parent_of(path: &Path) -> &Path {
    path.parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."))
}

/// How to refer to `folder`, the real folder of the file at `path`, in a
/// message: the way the user wrote it when that names the same place.
fn folder_words(path: &Path, folder: &Path) -> String {
    let typed = parent_of(path);
    let same = typed == folder || fs::canonicalize(typed).is_ok_and(|real| real == folder);
    match (
        same,
        path.parent().is_some_and(|p| p.as_os_str().is_empty()),
    ) {
        (true, true) => "the current folder".to_string(),
        (true, false) => format!("the folder {}", typed.display()),
        (false, _) => format!("the folder {}", folder.display()),
    }
}

/// Removes copies left beside `target` by saves that died part-way. Called
/// after a save has succeeded, when they are certainly out of date. A copy
/// that belongs to a minicode still running is left alone.
fn remove_leftovers(target: &Path) {
    // Without /proc there is no telling which copies are still in use.
    if !Path::new("/proc/self").exists() {
        return;
    }
    let Some(name) = target.file_name().and_then(|n| n.to_str()) else {
        return;
    };
    let prefix = format!(".{name}.minicode-");
    let Ok(entries) = fs::read_dir(parent_of(target)) else {
        return;
    };
    for entry in entries.flatten() {
        let file_name = entry.file_name();
        let owner = file_name
            .to_str()
            .and_then(|n| n.strip_prefix(&prefix)?.strip_suffix(".tmp"));
        if let Some(pid) = owner
            && !pid.is_empty()
            && pid.bytes().all(|b| b.is_ascii_digit())
            && !Path::new("/proc").join(pid).exists()
        {
            let _ = fs::remove_file(entry.path());
        }
    }
}

/// Where a save to `path` really goes: through symlinks, including one whose
/// target does not exist yet.
fn resolve(path: &Path) -> PathBuf {
    let mut current = path.to_path_buf();
    for _ in 0..16 {
        if let Ok(real) = fs::canonicalize(&current) {
            return real;
        }
        match fs::read_link(&current) {
            Ok(to) => current = current.parent().unwrap_or(Path::new("")).join(to),
            Err(_) => break,
        }
    }
    current
}

/// One spelling for every path that leads to the same file, whether or not
/// the file exists yet.
fn identity(path: &Path) -> PathBuf {
    let target = resolve(path);
    if target.exists() {
        return target;
    }
    match (fs::canonicalize(parent_of(&target)), target.file_name()) {
        (Ok(folder), Some(name)) => folder.join(name),
        _ => target,
    }
}

/// Replaces the file at `path` with what `write` puts into the file it is
/// given, all or nothing: the new contents go to a temporary file in the same
/// folder, which takes the place of the old file in a single step only once it
/// is complete and on disk. If anything fails, or the program dies part-way,
/// the old file is untouched. The file is never written in place, so a folder
/// that does not allow new files cannot be saved into.
pub fn replace_file(
    path: &Path,
    write: impl FnOnce(File) -> io::Result<u64>,
) -> Result<u64, String> {
    let target = resolve(path);
    let name = target
        .file_name()
        .ok_or("it is not a file path")?
        .to_string_lossy()
        .into_owned();
    let folder = parent_of(&target);

    let old = match fs::metadata(&target) {
        Ok(meta) if meta.is_dir() => return Err("it is a folder".to_string()),
        Ok(meta) if !meta.is_file() => return Err("it is not a regular file".to_string()),
        Ok(meta) => {
            // Replacing a file needs only the folder's permission, so ask for
            // the file's own: a file we may not write must stay as it is.
            if let Err(e) = fs::OpenOptions::new().write(true).open(&target) {
                return Err(match e.kind() {
                    io::ErrorKind::PermissionDenied if meta.permissions().readonly() => {
                        "the file is read-only".to_string()
                    }
                    io::ErrorKind::PermissionDenied => {
                        "you have no permission to change the file".to_string()
                    }
                    _ => reason(&e),
                });
            }
            Some(meta)
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            if !folder.is_dir() {
                return Err(format!("{} does not exist", folder_words(path, folder)));
            }
            None
        }
        Err(e) => return Err(reason(&e)),
    };

    let temp = folder.join(format!(".{name}.minicode-{}.tmp", std::process::id()));
    // Until it has the old file's permissions the copy is readable by us alone.
    let mode = if old.is_some() { 0o600 } else { 0o666 };
    let file = fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(mode)
        .open(&temp)
        .map_err(|e| match e.kind() {
            io::ErrorKind::PermissionDenied => format!(
                "{} does not allow new files, which saving needs",
                folder_words(path, folder)
            ),
            _ => reason(&e),
        })?;
    let result = write(file).and_then(|written| {
        if let Some(meta) = &old {
            fs::set_permissions(&temp, meta.permissions())?;
        }
        fs::rename(&temp, &target)?;
        Ok(written)
    });
    match result {
        Ok(written) => {
            // Make the swap itself survive a power cut.
            if let Ok(dir) = File::open(folder) {
                let _ = dir.sync_all();
            }
            Ok(written)
        }
        Err(e) => {
            let _ = fs::remove_file(&temp);
            Err(reason(&e))
        }
    }
}

#[cfg(test)]
pub mod tests {
    pub use super::load::tests::Fed;
    use super::*;
    use crate::rope::Builder;
    use crate::rope::tests::Rng;

    /// A fresh, empty folder under `scratch/` for one test, removed on drop.
    pub struct TestDir(pub PathBuf);

    impl TestDir {
        pub fn new(name: &str) -> TestDir {
            let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("scratch")
                .join(format!("test-{name}"));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(&dir).unwrap();
            TestDir(dir)
        }

        pub fn file(&self, name: &str) -> PathBuf {
            self.0.join(name)
        }
    }

    impl Drop for TestDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn bytes_out(doc: &Document) -> Vec<u8> {
        let mut out = Vec::new();
        let n = doc.write_to(&mut out).unwrap();
        assert_eq!(n as usize, out.len());
        out
    }

    #[test]
    fn files_are_written_back_byte_for_byte() {
        let cases: [&[u8]; 18] = [
            b"",
            b"plain\ntext\n",
            b"no final newline",
            b"dos\r\nfile\r\n",
            b"dos\r\nfile\r\nno final newline",
            b"mixed\r\nends\nhere\rtoo",
            b"mostly\r\ndos\r\nbut\nnot\r\nall\r\n",
            b"mostly\nunix\r\nbut\nnot\nall",
            b"half\r\nand\nhalf\r\n\n",
            b"\n\r\n\r\n\n",
            b"\r\n\n",
            b"a CR before\r\r\nits line end\n",
            b"a CR\rin a dos\r\nfile\r\n",
            b"old mac\ronly\r",
            "café → 𝄞\n".as_bytes(),
            b"\xEF\xBB\xBFwith bom\r\n",
            b"latin1 caf\xE9\r\nline\r\n",
            b"\xEF\xBB\xBFbom then bad utf8 \xFF\n",
        ];
        for case in cases {
            let doc = Document::from_bytes(case.to_vec());
            assert_eq!(bytes_out(&doc), case, "{:?}", String::from_utf8_lossy(case));
            assert!(!doc.modified);
        }
    }

    #[test]
    fn encoding_and_line_ends_are_detected() {
        let doc = Document::from_bytes(b"a\r\nb\r\n".to_vec());
        assert!(doc.ends.crlf);
        assert_eq!(doc.text.to_string(), "a\nb\n");
        assert_eq!(doc.text.line_count(), 3);

        assert_eq!(doc.line_end_label(), "CRLF");
        assert_eq!(
            Document::from_bytes(b"a\nb".to_vec()).line_end_label(),
            "LF"
        );
        assert_eq!(Document::from_bytes(b"a".to_vec()).line_end_label(), "LF");

        // With both kinds, the file's are those that most of its lines have.
        // In memory the text is the same whichever a line has.
        let doc = Document::from_bytes(b"a\r\nb\nc\r\n".to_vec());
        assert!(doc.ends.crlf);
        assert_eq!(doc.text.to_string(), "a\nb\nc\n");
        assert_eq!(doc.line_end_label(), "CRLF (mixed)");
        let doc = Document::from_bytes(b"a\nb\r\nc\n".to_vec());
        assert!(!doc.ends.crlf);
        assert_eq!(doc.text.to_string(), "a\nb\nc\n");
        assert_eq!(doc.line_end_label(), "LF (mixed)");
        let doc = Document::from_bytes(b"as many\r\nof each\n".to_vec());
        assert!(!doc.ends.crlf);
        assert_eq!(doc.line_end_label(), "LF (mixed)");

        // A CR by itself is a character of its line and no line end.
        let doc = Document::from_bytes(b"a\rb\r\nc\r\n".to_vec());
        assert!(doc.ends.crlf);
        assert_eq!(doc.text.to_string(), "a\rb\nc\n");
        assert_eq!(doc.line_end_label(), "CRLF");

        let doc = Document::from_bytes(b"\xEF\xBB\xBFhi".to_vec());
        assert_eq!(doc.encoding, Encoding::Utf8Bom);
        assert_eq!(doc.text.to_string(), "hi");

        let doc = Document::from_bytes(b"caf\xE9".to_vec());
        assert_eq!(doc.encoding, Encoding::Latin1);
        assert_eq!(doc.text.to_string(), "café");
    }

    #[test]
    fn edits_in_a_crlf_file_keep_crlf_line_ends() {
        let mut doc = Document::from_bytes(b"one\r\ntwo\r\n".to_vec());
        doc.replace(3..3, "\nnew");
        assert!(doc.modified);
        assert_eq!(bytes_out(&doc), b"one\r\nnew\r\ntwo\r\n");
    }

    #[test]
    fn a_file_with_a_few_other_line_ends_keeps_them_and_adds_its_own_kind() {
        // A Windows file in which one line ends as on Unix.
        let mut doc = Document::from_bytes(b"one\r\ntwo\nthree\r\nfour\r\n".to_vec());
        assert_eq!(doc.text.to_string(), "one\ntwo\nthree\nfour\n");
        // Typing in a line, at its end too, leaves its line end alone.
        doc.replace(3..3, "!");
        doc.replace(8..8, "?");
        assert_eq!(bytes_out(&doc), b"one!\r\ntwo?\nthree\r\nfour\r\n");
        // A new line break is the file's kind, before the odd line, in it
        // and after it.
        doc.replace(0..0, "zero\n");
        doc.replace(11..11, "\n");
        doc.replace(doc.text.len()..doc.text.len(), "five\n");
        assert_eq!(
            bytes_out(&doc),
            b"zero\r\none!\r\nt\r\nwo?\nthree\r\nfour\r\nfive\r\n"
        );
        // Lines changed without their number changing keep their ends.
        doc.replace(5..21, "ONE\nT\nWO\nTHREE");
        assert_eq!(
            bytes_out(&doc),
            b"zero\r\nONE\r\nT\r\nWO\nTHREE\r\nfour\r\nfive\r\n"
        );
        assert_eq!(doc.line_end_label(), "CRLF (mixed)");
        // Two lines made one lose the line end between them, and no other.
        doc.replace(10..11, "");
        assert_eq!(
            bytes_out(&doc),
            b"zero\r\nONE\r\nTWO\nTHREE\r\nfour\r\nfive\r\n"
        );
        // With the odd one gone the file is of one kind.
        let (mixed, ends, version) = (doc.text.clone(), doc.line_ends(), doc.version());
        doc.replace(12..13, " ");
        assert_eq!(
            bytes_out(&doc),
            b"zero\r\nONE\r\nTWO THREE\r\nfour\r\nfive\r\n"
        );
        assert_eq!(doc.line_end_label(), "CRLF");
        // Undo brings the text back with the line ends it had.
        doc.restore(mixed, ends, version);
        assert_eq!(
            bytes_out(&doc),
            b"zero\r\nONE\r\nTWO\nTHREE\r\nfour\r\nfive\r\n"
        );
        assert_eq!(doc.line_end_label(), "CRLF (mixed)");

        // The same the other way round: a Unix file with one line from
        // Windows gets Unix line ends.
        let mut doc = Document::from_bytes(b"one\ntwo\r\nthree\n".to_vec());
        doc.replace(3..3, "\nnew");
        doc.replace(11..11, "\nnew");
        assert_eq!(bytes_out(&doc), b"one\nnew\ntwo\nnew\r\nthree\n");
        // In Latin-1 too.
        let mut doc = Document::from_bytes(b"caf\xE9\r\nth\xE9\nlait\r\n".to_vec());
        assert_eq!(doc.encoding, Encoding::Latin1);
        doc.replace(5..5, "\n");
        assert_eq!(bytes_out(&doc), b"caf\xE9\r\n\r\nth\xE9\nlait\r\n");
    }

    #[test]
    fn a_whole_text_put_in_place_keeps_the_line_ends_outside_what_changed() {
        let file = b"a one\r\nb one\nc\r\nd one\r\ne\nf one";
        let mut doc = Document::from_bytes(file.to_vec());
        // Every `one` becomes `1\n2`, as replacing every hit would do it.
        let old = doc.text.clone();
        let hits: Vec<usize> = old.to_string().match_indices("one").map(|m| m.0).collect();
        let mut built = Builder::new();
        let mut at = 0;
        for &hit in &hits {
            built.push_rope(&old, at..hit);
            built.push_str("1\n2");
            at = hit + 3;
        }
        built.push_rope(&old, at..old.len());
        doc.set_text(built.finish(), || {
            hits.iter().map(|&hit| (hit, 3, 3)).collect()
        });
        assert!(doc.modified);
        assert_eq!(
            String::from_utf8(bytes_out(&doc)).unwrap(),
            "a 1\r\n2\r\nb 1\r\n2\nc\r\nd 1\r\n2\r\ne\nf 1\r\n2"
        );
        // A text of one kind is not asked what changed.
        let mut doc = Document::from_bytes(b"a\r\nb\r\n".to_vec());
        doc.set_text(Rope::from_text("a\nb\nc\n"), || unreachable!());
        assert_eq!(bytes_out(&doc), b"a\r\nb\r\nc\r\n");
    }

    /// A text beside the kind of each of its line breaks, kept the plain
    /// way: what a document with line ends of both kinds has to come to.
    struct Plain {
        text: String,
        crlf: Vec<bool>,
        own: bool,
    }

    impl Plain {
        fn of(file: &str) -> Plain {
            let crlf: Vec<bool> = file
                .match_indices('\n')
                .map(|(at, _)| file[..at].ends_with('\r'))
                .collect();
            Plain {
                text: file.replace("\r\n", "\n"),
                own: crlf.iter().filter(|&&crlf| crlf).count() * 2 > crlf.len(),
                crlf,
            }
        }

        fn replace(&mut self, range: Range<usize>, new: &str) {
            let breaks = |text: &str| text.matches('\n').count();
            let first = breaks(&self.text[..range.start]);
            let (gone, come) = (breaks(&self.text[range.clone()]), breaks(new));
            if gone != come {
                self.crlf
                    .splice(first..first + gone, std::iter::repeat_n(self.own, come));
            }
            self.text.replace_range(range, new);
        }

        fn file(&self) -> String {
            let mut kinds = self.crlf.iter();
            let mut file = String::new();
            for ch in self.text.chars() {
                if ch == '\n' && *kinds.next().unwrap() {
                    file.push('\r');
                }
                file.push(ch);
            }
            assert!(kinds.next().is_none());
            file
        }
    }

    #[test]
    fn line_ends_of_both_kinds_come_through_any_edits() {
        let mut rng = Rng(0x11E5_E2D5);
        let pieces = [
            "x",
            "",
            "ab ",
            "\n",
            "\n\n",
            "one\ntwo",
            "\nthree\nfour\n",
            "",
        ];
        for round in 0..400 {
            // Up to 30 lines, of which none, some, half, most or all end
            // in CR LF, with or without a line break at the end.
            let share = rng.below(5);
            let mut file = String::new();
            for line in 0..rng.below(30) {
                file.push_str(&"line ".repeat(rng.below(3)));
                file.push_str(&line.to_string());
                file.push_str(if rng.below(4) < share { "\r\n" } else { "\n" });
            }
            if rng.below(2) == 0 {
                file.push_str("end");
            }
            let mut doc = Document::from_bytes(file.clone().into_bytes());
            let mut plain = Plain::of(&file);
            assert_eq!(doc.is_crlf(), plain.own, "{file:?}");
            assert_eq!(doc.text.to_string(), plain.text);
            let mut kept = Vec::new();
            for step in 0..40 {
                let len = plain.text.len();
                match rng.below(12) {
                    // What undo keeps of a text, and what it puts back.
                    0 => kept.push((
                        (doc.text.clone(), doc.line_ends(), doc.version()),
                        (plain.text.clone(), plain.crlf.clone(), plain.own),
                    )),
                    1 if !kept.is_empty() => {
                        let ((text, ends, version), (plain_text, crlf, own)) =
                            kept[rng.below(kept.len())].clone();
                        doc.restore(text, ends, version);
                        (plain.text, plain.crlf, plain.own) = (plain_text, crlf, own);
                    }
                    // All of them made one kind, and new ones with them.
                    3 => {
                        let crlf = rng.below(2) == 0;
                        let odd = plain.crlf.iter().any(|&kind| kind != crlf);
                        let (version, was) = (doc.version(), doc.modified);
                        assert_eq!(doc.set_line_ends(crlf), odd || plain.own != crlf);
                        assert_eq!(doc.version() != version, odd || plain.own != crlf);
                        assert_eq!(doc.modified, was || doc.version() != version);
                        plain.own = crlf;
                        plain.crlf.fill(crlf);
                    }
                    // Up to three stretches replaced at once, in a text
                    // that is put in place whole.
                    2 => {
                        let old = doc.text.clone();
                        let mut built = Builder::new();
                        let (mut at, mut puts) = (0, Vec::new());
                        for _ in 0..rng.below(4) {
                            let start = at + rng.below(len - at + 1);
                            let end = (start + rng.below(9)).min(len);
                            let new = pieces[rng.below(pieces.len())];
                            built.push_rope(&old, at..start);
                            built.push_str(new);
                            puts.push((start, end - start, new));
                            at = end;
                        }
                        built.push_rope(&old, at..len);
                        doc.set_text(built.finish(), || {
                            let puts = puts.iter().map(|&(at, gone, new)| (at, gone, new.len()));
                            puts.collect()
                        });
                        for &(at, gone, new) in puts.iter().rev() {
                            plain.replace(at..at + gone, new);
                        }
                    }
                    _ => {
                        let start = rng.below(len + 1);
                        let end = (start + rng.below(12) * rng.below(3)).min(len);
                        let new = pieces[rng.below(pieces.len())];
                        doc.replace(start..end, new);
                        plain.replace(start..end, new);
                    }
                }
                assert_eq!(doc.text.to_string(), plain.text);
                assert_eq!(
                    String::from_utf8(bytes_out(&doc)).unwrap(),
                    plain.file(),
                    "round {round}, step {step}, from {file:?}"
                );
                // Only a text that has both kinds says so.
                let odd = plain.crlf.iter().any(|&crlf| crlf != plain.own);
                assert_eq!(doc.has_mixed_line_ends(), odd);
                let label = if plain.own { "CRLF" } else { "LF" };
                let label = label.to_string() + if odd { " (mixed)" } else { "" };
                assert_eq!(doc.line_end_label(), label);
            }
        }
    }

    /// A file with `text` in UTF-16 after its byte order mark.
    fn utf16(text: &str, big: bool) -> Vec<u8> {
        let bytes = if big {
            u16::to_be_bytes
        } else {
            u16::to_le_bytes
        };
        "\u{FEFF}"
            .encode_utf16()
            .chain(text.encode_utf16())
            .flat_map(bytes)
            .collect()
    }

    #[test]
    fn utf16_files_are_read_and_written_back_in_their_byte_order() {
        assert_eq!(utf16("hi", false), b"\xFF\xFEh\0i\0");
        assert_eq!(utf16("hi", true), b"\xFE\xFF\0h\0i");
        for big in [false, true] {
            let label = if big { "UTF-16 BE" } else { "UTF-16 LE" };
            // As they are read, so they are written, byte for byte.
            for (file, text, ends) in [
                ("", "", "LF"),
                ("plain\ntext\n", "plain\ntext\n", "LF"),
                ("no final newline", "no final newline", "LF"),
                ("dos\r\nfile\r\n", "dos\nfile\n", "CRLF"),
                ("a\r\nb\nc\r\nd", "a\nb\nc\nd", "CRLF (mixed)"),
                ("a CR\rin it\n", "a CR\rin it\n", "LF"),
                ("café → 𝄞 ÿþ\r\n", "café → 𝄞 ÿþ\n", "CRLF"),
                // A mark that is not the first thing is a character.
                ("\u{FEFF}twice\n\u{FFFE}", "\u{FEFF}twice\n\u{FFFE}", "LF"),
            ] {
                let doc = Document::read(utf16(file, big)).unwrap();
                assert_eq!(doc.encoding.label(), label);
                assert_eq!(doc.text.to_string(), text);
                assert_eq!(doc.line_end_label(), ends, "{file:?}");
                assert_eq!(bytes_out(&doc), utf16(file, big), "{file:?}");
                assert!(!doc.modified);
            }
            // What is put in is written in the same encoding, with the
            // file's line ends: letters of one unit and of two.
            let mut doc = Document::read(utf16("one\r\ntwo\r\n", big)).unwrap();
            doc.replace(3..3, " é\n𝄞");
            assert_eq!(bytes_out(&doc), utf16("one é\r\n𝄞\r\ntwo\r\n", big));
            assert_eq!(
                doc.clean_input("→ 𝄞\r\n"),
                "→ 𝄞\n",
                "nothing it cannot hold"
            );
            assert!(doc.set_line_ends(false));
            assert_eq!(bytes_out(&doc), utf16("one é\n𝄞\ntwo\n", big));
        }

        // On disk: opened, edited and saved, and saved under another name.
        let dir = TestDir::new("utf16");
        let (path, copy) = (dir.file("notes.txt"), dir.file("copy.txt"));
        fs::write(&path, utf16("Größe: 5 µm\r\n", false)).unwrap();
        let mut doc = Document::open(&path).unwrap();
        assert_eq!(doc.text.to_string(), "Größe: 5 µm\n");
        doc.replace(0..0, "€ ");
        let written = doc.save().unwrap();
        assert_eq!(fs::read(&path).unwrap(), utf16("€ Größe: 5 µm\r\n", false));
        assert_eq!(written, 2 + 15 * 2);
        doc.save_as(&copy).unwrap();
        assert_eq!(fs::read(&copy).unwrap(), fs::read(&path).unwrap());
        let again = Document::open_existing(&copy).unwrap();
        assert_eq!(again.encoding, Encoding::Utf16Le);
        assert_eq!(again.text.to_string(), doc.text.to_string());
    }

    #[test]
    fn any_text_comes_back_from_utf16_as_it_went_in() {
        let mut rng = Rng(0x0016_BE1E);
        let letters = [
            'a',
            'Z',
            ' ',
            '\t',
            '\r',
            '\n',
            'é',
            'ÿ',
            '→',
            '\u{FEFF}',
            '𝄞',
            '\u{10FFFF}',
        ];
        for round in 0..300 {
            let mut file = String::new();
            for _ in 0..rng.below(60) {
                match rng.below(8) {
                    0 => file.push_str("\r\n"),
                    _ => file.push(letters[rng.below(letters.len())]),
                }
            }
            for big in [false, true] {
                let bytes = utf16(&file, big);
                let doc = Document::read(bytes.clone()).unwrap();
                assert_eq!(bytes_out(&doc), bytes, "round {round}: {file:?}");
                assert_eq!(doc.text.to_string(), file.replace("\r\n", "\n"));
                // Cut anywhere, it is refused or it is what was cut.
                let cut = rng.below(bytes.len() + 1);
                if let Ok(doc) = Document::read(bytes[..cut].to_vec()) {
                    assert_eq!(bytes_out(&doc), bytes[..cut], "round {round}, cut at {cut}");
                }
            }
        }
    }

    #[test]
    fn input_is_cleaned_to_fit_the_document() {
        let doc = Document::from_bytes(b"x".to_vec());
        assert_eq!(doc.clean_input("a\r\nb\rc\n"), "a\nb\nc\n");
        assert_eq!(doc.clean_input("→"), "→");
        let latin = Document::from_bytes(b"\xE9".to_vec());
        assert_eq!(latin.clean_input("é→\r\n"), "é?\n");
    }

    #[test]
    fn save_replaces_the_file_and_leaves_no_temporary_file() {
        let dir = TestDir::new("save");
        let path = dir.file("notes.txt");
        fs::write(&path, "old contents\n").unwrap();

        let mut doc = Document::open(&path).unwrap();
        doc.replace(0..3, "new");
        assert!(doc.modified);
        let written = doc.save().unwrap();
        assert!(!doc.modified);
        assert_eq!(fs::read_to_string(&path).unwrap(), "new contents\n");
        assert_eq!(written, 13);
        let names: Vec<_> = fs::read_dir(&dir.0)
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(names, ["notes.txt"]);
    }

    #[test]
    fn save_keeps_permissions_and_follows_symlinks() {
        use std::os::unix::fs::PermissionsExt;
        let dir = TestDir::new("save-link");
        let real = dir.file("real.sh");
        let link = dir.file("link.sh");
        fs::write(&real, "#!/bin/sh\n").unwrap();
        fs::set_permissions(&real, fs::Permissions::from_mode(0o750)).unwrap();
        std::os::unix::fs::symlink(&real, &link).unwrap();

        let mut doc = Document::open(&link).unwrap();
        let end = doc.text.len();
        doc.replace(end..end, "echo hi\n");
        doc.save().unwrap();
        assert!(
            fs::symlink_metadata(&link)
                .unwrap()
                .file_type()
                .is_symlink()
        );
        assert_eq!(fs::read_to_string(&real).unwrap(), "#!/bin/sh\necho hi\n");
        assert_eq!(
            fs::metadata(&real).unwrap().permissions().mode() & 0o777,
            0o750
        );
    }

    fn names(dir: &TestDir) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(&dir.0)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }

    fn set_mode(path: &Path, mode: u32) {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
    }

    #[test]
    fn a_read_only_file_is_not_replaced_and_the_edits_are_kept() {
        let dir = TestDir::new("save-readonly");
        let path = dir.file("locked.txt");
        fs::write(&path, "keep me\n").unwrap();
        set_mode(&path, 0o444);

        let mut doc = Document::open(&path).unwrap();
        doc.replace(0..4, "lose");
        assert_eq!(doc.save().unwrap_err(), "the file is read-only");
        assert!(doc.modified);
        assert_eq!(doc.text.to_string(), "lose me\n");
        assert_eq!(fs::read_to_string(&path).unwrap(), "keep me\n");
        assert_eq!(names(&dir), ["locked.txt"]);

        // Once the file allows it, the same edits save.
        set_mode(&path, 0o644);
        doc.save().unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "lose me\n");
    }

    #[test]
    fn a_missing_folder_is_named_and_saving_works_once_it_exists() {
        let dir = TestDir::new("save-nofolder");
        let folder = dir.file("not-yet");
        let mut doc = Document::open(&folder.join("file.txt")).unwrap();
        assert!(doc.is_new);
        doc.replace(0..0, "text\n");
        let error = doc.save().unwrap_err();
        assert_eq!(
            error,
            format!("the folder {} does not exist", folder.display())
        );
        assert!(doc.modified && doc.is_new);
        assert_eq!(names(&dir), [] as [&str; 0]);

        fs::create_dir(&folder).unwrap();
        doc.save().unwrap();
        assert!(!doc.modified);
        assert_eq!(
            fs::read_to_string(folder.join("file.txt")).unwrap(),
            "text\n"
        );
    }

    #[test]
    fn a_save_that_fails_part_way_leaves_the_old_file_whole() {
        let dir = TestDir::new("save-partway");
        let path = dir.file("data.txt");
        fs::write(&path, "the old contents\n").unwrap();

        // The disk fills up after half of the new contents are written.
        let error = replace_file(&path, |mut file| {
            file.write_all(b"half of the new")?;
            file.sync_all()?;
            Err(io::Error::from_raw_os_error(28))
        })
        .unwrap_err();
        assert_eq!(error, "No space left on device");
        assert_eq!(fs::read_to_string(&path).unwrap(), "the old contents\n");
        assert_eq!(names(&dir), ["data.txt"]);

        // The program dies at that point instead: the half-written copy is
        // left behind under its own name and the file is still whole.
        let died = std::panic::catch_unwind(|| {
            let _ = replace_file(&path, |mut file| {
                file.write_all(b"half of the new").unwrap();
                std::mem::forget(file);
                panic!("killed part-way");
            });
        });
        assert!(died.is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), "the old contents\n");
        let left = names(&dir);
        assert_eq!(left.len(), 2);
        assert!(left[0].starts_with(".data.txt.minicode-") && left[0].ends_with(".tmp"));

        // The next save is not disturbed by the leftover.
        let mut doc = Document::open(&path).unwrap();
        doc.replace(0..7, "the new");
        doc.save().unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "the new contents\n");
    }

    #[test]
    fn leftovers_of_dead_saves_are_cleared_by_the_next_save() {
        let dir = TestDir::new("save-leftovers");
        let path = dir.file("data.txt");
        fs::write(&path, "old\n").unwrap();
        // Process numbers stop far below this one; number 1 is always running.
        fs::write(dir.file(".data.txt.minicode-999999999.tmp"), "half").unwrap();
        fs::write(dir.file(".data.txt.minicode-1.tmp"), "in use").unwrap();
        fs::write(dir.file(".other.txt.minicode-999999999.tmp"), "not ours").unwrap();
        fs::write(dir.file(".data.txt.minicode-notes.tmp"), "not ours").unwrap();

        let mut doc = Document::open(&path).unwrap();
        assert_eq!(names(&dir).len(), 5, "opening removes nothing");
        doc.replace(0..3, "new");
        doc.save().unwrap();
        assert_eq!(
            names(&dir),
            [
                ".data.txt.minicode-1.tmp",
                ".data.txt.minicode-notes.tmp",
                ".other.txt.minicode-999999999.tmp",
                "data.txt"
            ]
        );
    }

    #[test]
    fn messages_name_the_folder_as_it_was_written() {
        let here = Path::new(env!("CARGO_MANIFEST_DIR"));
        assert_eq!(
            folder_words(Path::new("src/main.rs"), &here.join("src")),
            "the folder src"
        );
        assert_eq!(
            folder_words(Path::new("Cargo.toml"), here),
            "the current folder"
        );
        assert_eq!(
            folder_words(Path::new("gone/x.txt"), Path::new("gone")),
            "the folder gone"
        );
        assert_eq!(
            folder_words(Path::new("x.txt"), Path::new("/elsewhere")),
            "the folder /elsewhere"
        );

        let doc = Document::open(Path::new("no-such-folder/file.txt")).unwrap();
        assert_eq!(
            doc.unsavable().as_deref(),
            Some("the folder no-such-folder does not exist")
        );
        assert_eq!(
            Document::open(Path::new("no-such-file.txt"))
                .unwrap()
                .unsavable(),
            None
        );
        assert_eq!(
            Document::open(Path::new("Cargo.toml")).unwrap().unsavable(),
            None
        );
        assert_eq!(Document::empty().unsavable(), None);
    }

    #[test]
    fn a_folder_that_allows_no_new_files_is_not_saved_into() {
        let dir = TestDir::new("save-lockedfolder");
        let folder = dir.file("locked");
        fs::create_dir(&folder).unwrap();
        let path = folder.join("file.txt");
        fs::write(&path, "old\n").unwrap();
        set_mode(&folder, 0o555);

        let mut doc = Document::open(&path).unwrap();
        doc.replace(0..3, "new");
        let error = doc.save().unwrap_err();
        set_mode(&folder, 0o755);
        assert_eq!(
            error,
            format!(
                "the folder {} does not allow new files, which saving needs",
                folder.display()
            )
        );
        assert!(doc.modified);
        assert_eq!(fs::read_to_string(&path).unwrap(), "old\n");
    }

    #[test]
    fn saving_through_a_link_to_a_missing_file_creates_that_file() {
        let dir = TestDir::new("save-danglinglink");
        let link = dir.file("link.txt");
        std::os::unix::fs::symlink("real.txt", &link).unwrap();
        let mut doc = Document::open(&link).unwrap();
        assert!(doc.is_new);
        doc.replace(0..0, "via link\n");
        doc.save().unwrap();
        assert!(
            fs::symlink_metadata(&link)
                .unwrap()
                .file_type()
                .is_symlink()
        );
        assert_eq!(
            fs::read_to_string(dir.file("real.txt")).unwrap(),
            "via link\n"
        );
        assert_eq!(names(&dir), ["link.txt", "real.txt"]);
    }

    #[test]
    fn a_private_file_stays_private() {
        use std::os::unix::fs::PermissionsExt;
        let dir = TestDir::new("save-private");
        let path = dir.file("secret.txt");
        fs::write(&path, "secret\n").unwrap();
        set_mode(&path, 0o600);
        let seen_while_writing = std::cell::Cell::new(0);
        replace_file(&path, |mut file| {
            seen_while_writing.set(file.metadata()?.permissions().mode() & 0o777);
            file.write_all(b"still secret\n")?;
            Ok(13)
        })
        .unwrap();
        assert_eq!(seen_while_writing.get(), 0o600);
        assert_eq!(
            fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o600
        );
        assert_eq!(fs::read_to_string(&path).unwrap(), "still secret\n");
    }

    #[test]
    fn what_is_not_a_text_file_is_refused_with_the_reason() {
        let dir = TestDir::new("open-refused");
        let why = |path: &Path| Document::open(path).err().expect("refused");

        assert_eq!(why(&dir.0), "it is a folder, not a file");

        let binary = dir.file("picture.png");
        fs::write(&binary, b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR").unwrap();
        assert_eq!(why(&binary), "it is a binary file, not text");

        // What has the mark of UTF-16 and is no UTF-16 text: half a
        // character at the end, half of a pair of two, a character of
        // zero. And UTF-16 without its mark, which nothing tells from a
        // program.
        let utf16 = dir.file("utf16.txt");
        for (bytes, reason) in [
            (
                &b"\xFF\xFEh\0i"[..],
                "it starts as UTF-16 text but ends in half a character",
            ),
            (
                b"\xFE\xFF\0h\xD8\x34\0i",
                "it starts as UTF-16 text but is not all UTF-16",
            ),
            (
                b"\xFF\xFEh\0\x1E\xDD",
                "it starts as UTF-16 text but is not all UTF-16",
            ),
            (b"\xFF\xFEh\0\0\0i\0", "it is a binary file, not text"),
            (b"h\0i\0", "it is a binary file, not text"),
            (
                b"\xFF\xFE\0\0h\0\0\0",
                "it is UTF-32 text, which minicode cannot read",
            ),
            (
                b"\0\0\xFE\xFF\0\0\0h",
                "it is UTF-32 text, which minicode cannot read",
            ),
        ] {
            fs::write(&utf16, bytes).unwrap();
            assert_eq!(why(&utf16), reason, "{bytes:?}");
        }

        assert_eq!(why(Path::new("/dev/null")), "it is not a regular file");

        let unreadable = dir.file("unreadable.txt");
        fs::write(&unreadable, "text").unwrap();
        set_mode(&unreadable, 0o000);
        assert_eq!(why(&unreadable), "you have no permission to read it");

        // A path that goes "through" a file.
        let plain = dir.file("plain.txt");
        fs::write(&plain, "text").unwrap();
        assert_eq!(why(&plain.join("inside.txt")), "Not a directory");

        // Odd but harmless text still opens.
        fs::write(&plain, b"tabs\tand \x1b[1mescapes\x1b[0m and caf\xE9\n").unwrap();
        assert!(Document::open(&plain).is_ok());
        let empty = dir.file("empty.txt");
        fs::write(&empty, "").unwrap();
        let doc = Document::open(&empty).unwrap();
        assert!(!doc.is_new && doc.text.is_empty());
    }

    #[test]
    fn a_missing_file_opens_empty_and_is_created_on_save() {
        let dir = TestDir::new("save-new");
        let path = dir.file("fresh.txt");
        let mut doc = Document::open(&path).unwrap();
        assert!(doc.is_new && doc.text.is_empty() && !doc.modified);
        assert!(!path.exists());
        doc.replace(0..0, "hello\n");
        doc.save().unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "hello\n");

        assert!(
            Document::open(&dir.0).is_err(),
            "a folder is not a document"
        );

        // A file that was picked because it was there is not made anew.
        assert_eq!(
            Document::open_existing(&dir.file("vanished.txt")).err(),
            Some("it is no longer there".to_string())
        );
        assert!(!dir.file("vanished.txt").exists());
        let doc = Document::open_existing(&path).unwrap();
        assert!(!doc.is_new && doc.text.to_string() == "hello\n");
    }

    #[test]
    fn save_as_moves_the_document_to_another_file() {
        let dir = TestDir::new("save-as");
        let (first, second) = (dir.file("first.txt"), dir.file("second.txt"));
        fs::write(&first, "one\r\n").unwrap();
        let mut doc = Document::open(&first).unwrap();
        doc.replace(0..0, "more\n");
        assert_eq!(doc.save_as(&second).unwrap(), 11);
        assert_eq!(fs::read(&second).unwrap(), b"more\r\none\r\n");
        assert_eq!(
            fs::read(&first).unwrap(),
            b"one\r\n",
            "the old file is left"
        );
        assert!(!doc.modified && doc.name() == "second.txt");
        doc.replace(0..0, "x");
        doc.save().unwrap();
        assert_eq!(fs::read(&second).unwrap(), b"xmore\r\none\r\n");

        // Refused: the document stays with the file it had, still modified.
        doc.replace(0..0, "y");
        let why = doc.save_as(&dir.file("no-folder/third.txt")).unwrap_err();
        assert!(why.ends_with("no-folder does not exist"), "{why}");
        assert!(doc.modified && doc.path.as_deref() == Some(second.as_path()));
        assert_eq!(doc.save_as(&dir.0).unwrap_err(), "it is a folder");

        // A text that never had a file gets one, or stays without.
        let mut untitled = Document::empty();
        untitled.replace(0..0, "text");
        assert!(untitled.save_as(&dir.0).is_err());
        assert!(untitled.path.is_none() && untitled.is_new && untitled.modified);
        untitled.save_as(&dir.file("named.txt")).unwrap();
        assert!(!untitled.is_new && !untitled.modified);
        assert_eq!(fs::read_to_string(dir.file("named.txt")).unwrap(), "text");
    }

    #[test]
    fn the_same_file_is_recognised_however_it_is_written() {
        let dir = TestDir::new("same-file");
        let path = dir.file("here.txt");
        fs::write(&path, "x").unwrap();
        std::os::unix::fs::symlink("here.txt", dir.file("link.txt")).unwrap();
        let doc = Document::open(&path).unwrap();
        assert!(doc.is_at(&path));
        assert!(doc.is_at(&dir.0.join("../test-same-file/./here.txt")));
        assert!(doc.is_at(&dir.file("link.txt")));
        assert!(doc.is_at(Path::new("scratch/test-same-file/here.txt")));
        assert!(!doc.is_at(&dir.file("other.txt")));
        assert!(!doc.is_at(&dir.0));

        // Also for a file that does not exist yet.
        let new = Document::open(&dir.file("new.txt")).unwrap();
        assert!(new.is_at(&dir.0.join("../test-same-file/new.txt")));
        assert!(!new.is_at(&dir.file("newer.txt")));
        assert!(!Document::empty().is_at(&path), "no file, no match");
    }

    #[test]
    fn a_failed_save_leaves_the_document_modified() {
        let dir = TestDir::new("save-fail");
        let mut doc = Document::open(&dir.file("no-such-folder/file.txt")).unwrap();
        doc.replace(0..0, "text");
        assert!(doc.save().is_err());
        assert!(doc.modified);
    }
}
