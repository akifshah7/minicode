//! Reading a file a part at a time. `Intake` takes the bytes of a file in
//! parts of any size and makes of them what `Document` holds: the text,
//! what its line ends are, and its encoding. A small file goes through in
//! one part. A big one is read off the window's thread (`Loading`), and
//! the text so far is handed over after every part, so that the window
//! never waits for a file.

use super::{BINARY, BOM, CRLF, Encoding, LF, LineEnds, Mixed, reason};
use crate::rope::{Builder, Rope};
use std::io::{self, Read};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender, SyncSender, TryRecvError};
use std::time::Duration;

/// A file up to this size is read at once, before its tab is there.
pub const WHOLE_MOST: u64 = 8 << 20;

/// How much of a bigger one is read at a time: this much at once, so
/// that the tab opens with text in it, and the rest by the thread.
pub const PART: usize = 1 << 20;

/// How much is read at once and how much at a time. Tests make both small.
#[derive(Clone, Copy)]
pub struct Sizes {
    pub whole_most: u64,
    pub part: usize,
}

impl Default for Sizes {
    fn default() -> Sizes {
        Sizes {
            whole_most: WHOLE_MOST,
            part: PART,
        }
    }
}

/// What a document is made of, as far as its file has been read.
#[derive(Clone)]
pub struct Snapshot {
    pub text: Rope,
    pub ends: LineEnds,
    pub encoding: Encoding,
}

/// The bytes of a file on their way to being a document.
pub struct Intake {
    /// The file may be UTF-16, and a zero byte makes it a binary file.
    /// Without this any bytes are text: UTF-8 or, failing that, Latin-1.
    strict: bool,
    /// The first bytes, until there are enough of them to tell the
    /// encoding by; then `None`.
    head: Option<Vec<u8>>,
    encoding: Encoding,
    /// The bytes of a character that the last part ended in the middle
    /// of. In UTF-16 also the first half of a pair of two.
    cut: Vec<u8>,
    /// The last part ended in a CR: a line end if an LF comes next, and
    /// a character of the text if not.
    held_cr: bool,
    /// How many line breaks of each kind there were so far.
    crlf: usize,
    lf: usize,
    text: Rope,
    /// See `Mixed::kinds`; kept once both kinds have turned up.
    kinds: Option<Rope>,
}

impl Intake {
    pub fn new(strict: bool) -> Intake {
        Intake {
            strict,
            head: Some(Vec::new()),
            encoding: Encoding::Utf8,
            cut: Vec::new(),
            held_cr: false,
            crlf: 0,
            lf: 0,
            text: Rope::new(),
            kinds: None,
        }
    }

    /// Takes the next bytes of the file; or says why the file cannot be
    /// edited as text, in words fit for the status line.
    pub fn feed(&mut self, bytes: &[u8]) -> Result<(), String> {
        let Some(head) = &mut self.head else {
            return self.decode(bytes);
        };
        // The mark of UTF-32 is the longest there is to look for.
        if head.is_empty() && bytes.len() >= 4 {
            self.head = None;
            let rest = self.begin(bytes)?;
            return self.decode(rest);
        }
        head.extend_from_slice(bytes);
        if head.len() < 4 {
            return Ok(());
        }
        let head = self.head.take().unwrap_or_default();
        let rest = self.begin(&head)?;
        self.decode(rest)
    }

    /// The file ends here.
    pub fn end(&mut self) -> Result<(), String> {
        if let Some(head) = self.head.take() {
            let rest = self.begin(&head)?;
            self.decode(rest)?;
        }
        match self.encoding {
            Encoding::Utf16Le | Encoding::Utf16Be if self.cut.len() % 2 == 1 => {
                return Err("it starts as UTF-16 text but ends in half a character".to_string());
            }
            Encoding::Utf16Le | Encoding::Utf16Be if !self.cut.is_empty() => {
                return Err(NOT_UTF16.to_string());
            }
            // Half a character of UTF-8 is no UTF-8.
            Encoding::Utf8 | Encoding::Utf8Bom if !self.cut.is_empty() => self.latin1(&[]),
            _ => {}
        }
        if std::mem::take(&mut self.held_cr) {
            self.text.append(&Rope::from_text("\r"));
        }
        Ok(())
    }

    /// The document as far as it has been taken in.
    pub fn snapshot(&self) -> Snapshot {
        let mixed = self.kinds.as_ref().map(|kinds| Mixed {
            kinds: kinds.clone(),
            odd: self.crlf.min(self.lf),
        });
        Snapshot {
            text: self.text.clone(),
            ends: LineEnds {
                // The file's line ends are the kind that most of them
                // are, which is what a new line break gets.
                crlf: self.crlf > self.lf,
                mixed,
            },
            encoding: self.encoding,
        }
    }

    /// Tells the encoding by the first bytes of the file, and returns
    /// what of them is text.
    fn begin<'a>(&mut self, head: &'a [u8]) -> Result<&'a [u8], String> {
        if self.strict {
            // The mark of UTF-32 starts as that of UTF-16 does, or with
            // zeros.
            if head.starts_with(&[0xFF, 0xFE, 0, 0]) || head.starts_with(&[0, 0, 0xFE, 0xFF]) {
                return Err("it is UTF-32 text, which minicode cannot read".to_string());
            }
            if let Some(encoding) = Encoding::utf16_of(head) {
                self.encoding = encoding;
                return Ok(&head[encoding.mark().len()..]);
            }
        }
        if head.starts_with(&BOM) {
            self.encoding = Encoding::Utf8Bom;
            return Ok(&head[BOM.len()..]);
        }
        Ok(head)
    }

    fn decode(&mut self, bytes: &[u8]) -> Result<(), String> {
        match self.encoding {
            Encoding::Utf16Le | Encoding::Utf16Be => return self.utf16(bytes),
            _ => {}
        }
        // Text never holds a zero byte; programs, pictures and archives do.
        if self.strict && bytes.contains(&0) {
            return Err(BINARY.to_string());
        }
        if self.encoding == Encoding::Latin1 {
            self.put(&latin1(bytes));
            return Ok(());
        }
        // First the rest of a character that the part before was cut in.
        let mut bytes = bytes;
        while !self.cut.is_empty() {
            let Some((&next, rest)) = bytes.split_first() else {
                return Ok(());
            };
            self.cut.push(next);
            bytes = rest;
            match std::str::from_utf8(&self.cut) {
                Ok(whole) => {
                    let whole = whole.to_string();
                    self.cut.clear();
                    self.put(&whole);
                }
                Err(e) if e.error_len().is_none() => {}
                Err(_) => {
                    self.latin1(bytes);
                    return Ok(());
                }
            }
        }
        match std::str::from_utf8(bytes) {
            Ok(text) => self.put(text),
            // It ends inside a character, which the next part may finish.
            Err(e) if e.error_len().is_none() => {
                let (good, cut) = bytes.split_at(e.valid_up_to());
                self.cut = cut.to_vec();
                if let Ok(text) = std::str::from_utf8(good) {
                    self.put(text);
                }
            }
            Err(_) => self.latin1(bytes),
        }
        Ok(())
    }

    /// The file is not UTF-8 after all, so it is Latin-1, which any
    /// bytes are: what has been taken in so far is read again as that,
    /// then what was left of a character, then `bytes`.
    fn latin1(&mut self, bytes: &[u8]) {
        // A byte order mark was only that in UTF-8.
        let mark = std::mem::replace(&mut self.encoding, Encoding::Latin1).mark();
        let ascii = self.text.chunks(0..self.text.len()).all(str::is_ascii);
        if !mark.is_empty() || !ascii {
            // Line ends are the same bytes in both, so those that were
            // counted and taken out stay so.
            let mut again = Builder::new();
            again.push_str(&latin1(mark));
            for chunk in self.text.chunks(0..self.text.len()) {
                again.push_str(&latin1(chunk.as_bytes()));
            }
            self.text = again.finish();
        }
        let cut = std::mem::take(&mut self.cut);
        self.put(&latin1(&cut));
        self.put(&latin1(bytes));
    }

    fn utf16(&mut self, bytes: &[u8]) -> Result<(), String> {
        let joined;
        let bytes = if self.cut.is_empty() {
            bytes
        } else {
            joined = [std::mem::take(&mut self.cut).as_slice(), bytes].concat();
            &joined
        };
        let encoding = self.encoding;
        let unit = |pair: [u8; 2]| match encoding {
            Encoding::Utf16Be => u16::from_be_bytes(pair),
            _ => u16::from_le_bytes(pair),
        };
        let mut whole = bytes.len() & !1;
        // The first half of a pair of two waits for the other.
        if whole >= 2 && (0xD800..0xDC00).contains(&unit([bytes[whole - 2], bytes[whole - 1]])) {
            whole -= 2;
        }
        self.cut = bytes[whole..].to_vec();
        let mut text = String::with_capacity(whole / 2);
        let (pairs, _) = bytes[..whole].as_chunks::<2>();
        for ch in char::decode_utf16(pairs.iter().copied().map(unit)) {
            match ch {
                // As a zero byte in other text.
                Ok('\0') => return Err(BINARY.to_string()),
                Ok(ch) => text.push(ch),
                // Nothing is made up for what cannot be read, since
                // saving would then change it.
                Err(_) => return Err(NOT_UTF16.to_string()),
            }
        }
        self.put(&text);
        Ok(())
    }

    /// Adds `piece` to the text, with its line ends made `\n` and counted.
    /// Where both kinds occur, which one each line break is gets
    /// remembered, so that saving never rewrites line ends the user did
    /// not touch. A CR that no LF follows is no line end: it stays in the
    /// text as a character.
    fn put(&mut self, piece: &str) {
        if piece.is_empty() {
            return;
        }
        // Whether a CR at the end is half a line end is for the next
        // piece to say.
        let ends_cr = piece.ends_with('\r');
        let body = &piece[..piece.len() - usize::from(ends_cr)];
        let held = std::mem::replace(&mut self.held_cr, ends_cr);
        if !held && self.crlf == 0 && !body.as_bytes().contains(&b'\r') {
            // The usual case: nothing to take out.
            let before = self.text.line_count();
            self.text.append(&Rope::from_text(body));
            self.lf += self.text.line_count() - before;
            return;
        }
        let mut out = String::with_capacity(body.len() + 1);
        let mut letters = String::new();
        let (mut crlf, mut lf) = (0, 0);
        let mut line_of = |line: &str| match line.strip_suffix("\r\n") {
            Some(line) => {
                out.push_str(line);
                out.push('\n');
                letters.push(CRLF as char);
                crlf += 1;
            }
            None => {
                out.push_str(line);
                if line.ends_with('\n') {
                    letters.push(LF as char);
                    lf += 1;
                }
            }
        };
        let mut lines = body.split_inclusive('\n');
        if held {
            // The CR that was held back stands before the first line.
            let first = lines.next().unwrap_or_default();
            line_of(&format!("\r{first}"));
        }
        lines.for_each(line_of);
        let before = self.crlf + self.lf;
        let was_crlf = self.crlf > 0;
        self.crlf += crlf;
        self.lf += lf;
        if self.crlf > 0 && self.lf > 0 {
            // Until now they were all of one kind.
            let kinds = self.kinds.get_or_insert_with(|| {
                let kind = if was_crlf { CRLF } else { LF };
                Rope::from_text(&String::from(kind as char).repeat(before))
            });
            kinds.append(&Rope::from_text(&letters));
        }
        self.text.append(&Rope::from_text(&out));
    }
}

const NOT_UTF16: &str = "it starts as UTF-16 text but is not all UTF-16";

/// The text that `bytes` are in Latin-1: a character for each.
fn latin1(bytes: &[u8]) -> String {
    bytes.iter().map(|&b| b as char).collect()
}

/// What the thread that reads a file hands over.
enum Stage {
    /// The document as far as it has been read, and how many bytes of
    /// the file that is.
    More(Snapshot, u64),
    /// The whole of it.
    All(Snapshot),
    /// It cannot be read to its end, or is no text after all: why.
    Failed(String),
}

/// What `Loading::take` found.
pub enum Arrived {
    Nothing,
    More(Snapshot),
    All(Snapshot),
    Failed(String),
}

/// The reading of a file that is still going on, as the document sees it.
pub struct Loading {
    from: Receiver<Stage>,
    stop: Arc<AtomicBool>,
    /// How many bytes the file has, if that is known, and how many of
    /// them are in the text so far.
    pub size: Option<u64>,
    pub read: u64,
}

impl Loading {
    /// Starts the reading of `source` to its end, off the window's
    /// thread, into `intake`, which has had the first `read` bytes
    /// already.
    ///
    /// Two threads share the work. One reads, `part` bytes at a time or
    /// as many as there are, and blocks while a pipe has nothing. The
    /// other makes text of what the first has read so far, all of it at
    /// once: so a source that is quicker than the making of text is
    /// taken in big parts, and what a slow one has is shown as soon as
    /// it is there, without waiting for a part to fill.
    pub fn start(
        source: Box<dyn Read + Send>,
        intake: Intake,
        read: u64,
        size: Option<u64>,
        part: usize,
    ) -> Loading {
        let (to, from) = mpsc::channel();
        let stop = Arc::new(AtomicBool::new(false));
        // No more than a few parts wait to be made into text.
        let (raw_to, raw_from) = mpsc::sync_channel(4);
        let part = part.max(1);
        let reader = Reader {
            source,
            part,
            to: raw_to,
            stop: stop.clone(),
        };
        let maker = Maker {
            from: raw_from,
            intake,
            read,
            part,
            to: to.clone(),
            stop: stop.clone(),
        };
        let threads = std::thread::Builder::new()
            .name("file".to_string())
            .spawn(move || reader.run())
            .and_then(|_| {
                std::thread::Builder::new()
                    .name("text".to_string())
                    .spawn(move || maker.run())
            });
        if let Err(e) = threads {
            let _ = to.send(Stage::Failed(reason(&e)));
        }
        Loading {
            from,
            stop,
            size,
            read,
        }
    }

    /// What the thread has read since the last look, waiting up to
    /// `wait` for it. Of several stages only the last counts, since
    /// each holds all of the text before it.
    pub fn take(&mut self, wait: Duration) -> Arrived {
        let mut last = match self.from.recv_timeout(wait) {
            Ok(stage) => stage,
            Err(RecvTimeoutError::Timeout) => return Arrived::Nothing,
            Err(RecvTimeoutError::Disconnected) => return gone(),
        };
        loop {
            match self.from.try_recv() {
                Ok(stage) => last = stage,
                Err(TryRecvError::Empty) => break,
                // The thread sends its last stage and ends.
                Err(TryRecvError::Disconnected) => break,
            }
        }
        match last {
            Stage::More(snapshot, read) => {
                self.read = read;
                Arrived::More(snapshot)
            }
            Stage::All(snapshot) => Arrived::All(snapshot),
            Stage::Failed(why) => Arrived::Failed(why),
        }
    }
}

/// The thread ended without saying how, which it does not do.
fn gone() -> Arrived {
    Arrived::Failed("reading it stopped half-way".to_string())
}

impl Drop for Loading {
    fn drop(&mut self) {
        // Nobody wants the rest: the thread ends after the part it is at.
        self.stop.store(true, Ordering::Relaxed);
    }
}

/// The thread that reads.
struct Reader {
    source: Box<dyn Read + Send>,
    part: usize,
    to: SyncSender<Result<Vec<u8>, String>>,
    stop: Arc<AtomicBool>,
}

impl Reader {
    fn run(mut self) {
        while !self.stop.load(Ordering::Relaxed) {
            let mut buf = vec![0u8; self.part];
            let read = match self.source.read(&mut buf) {
                // The end: the sending end is let go of.
                Ok(0) => return,
                Ok(n) => {
                    buf.truncate(n);
                    Ok(buf)
                }
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(e) => Err(reason(&e)),
            };
            let failed = read.is_err();
            if self.to.send(read).is_err() || failed {
                return;
            }
        }
    }
}

/// The thread that makes text of what was read.
struct Maker {
    from: Receiver<Result<Vec<u8>, String>>,
    intake: Intake,
    read: u64,
    part: usize,
    to: Sender<Stage>,
    stop: Arc<AtomicBool>,
}

impl Maker {
    fn run(mut self) {
        let last = loop {
            if self.stop.load(Ordering::Relaxed) {
                return;
            }
            let mut bytes = match self.from.recv() {
                Ok(Ok(bytes)) => bytes,
                Ok(Err(why)) => break Err(why),
                Err(_) => break self.intake.end().map(|()| self.intake.snapshot()),
            };
            // And what else has been read by now, up to a part.
            let mut failed = None;
            while bytes.len() < self.part {
                match self.from.try_recv() {
                    Ok(Ok(more)) => bytes.extend_from_slice(&more),
                    Ok(Err(why)) => {
                        failed = Some(why);
                        break;
                    }
                    Err(_) => break,
                }
            }
            if let Err(why) = self.intake.feed(&bytes) {
                break Err(why);
            }
            if let Some(why) = failed {
                break Err(why);
            }
            self.read += bytes.len() as u64;
            let more = Stage::More(self.intake.snapshot(), self.read);
            if self.to.send(more).is_err() {
                return;
            }
        };
        let _ = self.to.send(match last {
            Ok(snapshot) => Stage::All(snapshot),
            Err(why) => Stage::Failed(why),
        });
    }
}

#[cfg(test)]
pub mod tests {
    use super::super::{Document, Grown};
    use super::*;
    use crate::document::tests::TestDir;
    use crate::rope::tests::Rng;
    use std::sync::mpsc::Sender;

    /// Something to read that has what a test sends it, when the test
    /// sends it, and ends when the test lets go of the sending end.
    pub struct Fed {
        from: Receiver<Vec<u8>>,
        left: Vec<u8>,
    }

    impl Fed {
        pub fn new() -> (Fed, Sender<Vec<u8>>) {
            let (to, from) = mpsc::channel();
            let left = Vec::new();
            (Fed { from, left }, to)
        }

        /// A document that is read from what the test sends.
        pub fn document() -> (Document, Sender<Vec<u8>>) {
            let (fed, to) = Fed::new();
            let doc = Document::from_source(Box::new(fed), None, 0, 1 << 16).unwrap();
            (doc, to)
        }
    }

    impl Read for Fed {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            if self.left.is_empty() {
                match self.from.recv() {
                    Ok(bytes) => self.left = bytes,
                    Err(_) => return Ok(0),
                }
            }
            let n = buf.len().min(self.left.len());
            buf[..n].copy_from_slice(&self.left[..n]);
            self.left.drain(..n);
            Ok(n)
        }
    }

    /// What a file is, worked out the plain way from all of its bytes:
    /// the text, the encoding, and a letter for each line break.
    fn plainly(bytes: &[u8]) -> Option<(String, Encoding, String)> {
        if bytes.starts_with(&[0xFF, 0xFE, 0, 0]) || bytes.starts_with(&[0, 0, 0xFE, 0xFF]) {
            return None;
        }
        let (text, encoding) = if let Some(encoding) = Encoding::utf16_of(bytes) {
            let pairs = bytes[2..].chunks_exact(2);
            if !pairs.remainder().is_empty() {
                return None;
            }
            let units = pairs.map(|pair| match encoding {
                Encoding::Utf16Be => u16::from_be_bytes([pair[0], pair[1]]),
                _ => u16::from_le_bytes([pair[0], pair[1]]),
            });
            let text: String = char::decode_utf16(units).collect::<Result<_, _>>().ok()?;
            if text.contains('\0') {
                return None;
            }
            (text, encoding)
        } else if bytes.contains(&0) {
            return None;
        } else {
            match std::str::from_utf8(bytes) {
                Ok(text) => match text.strip_prefix('\u{FEFF}') {
                    Some(text) => (text.to_string(), Encoding::Utf8Bom),
                    None => (text.to_string(), Encoding::Utf8),
                },
                Err(_) => (latin1(bytes), Encoding::Latin1),
            }
        };
        let mut letters = String::new();
        let mut before = ' ';
        for ch in text.chars() {
            if ch == '\n' {
                letters.push(if before == '\r' { CRLF } else { LF } as char);
            }
            before = ch;
        }
        Some((text.replace("\r\n", "\n"), encoding, letters))
    }

    fn check(snapshot: &Snapshot, bytes: &[u8], what: &str) {
        let (text, encoding, letters) = plainly(bytes).expect(what);
        assert_eq!(snapshot.text.to_string(), text, "{what}");
        assert_eq!(snapshot.encoding, encoding, "{what}");
        let crlf = letters.bytes().filter(|&b| b == CRLF).count();
        let lf = letters.len() - crlf;
        assert_eq!(snapshot.ends.crlf, crlf > lf, "{what}");
        match &snapshot.ends.mixed {
            Some(mixed) => {
                assert!(crlf > 0 && lf > 0, "{what}");
                assert_eq!(mixed.kinds.to_string(), letters, "{what}");
                assert_eq!(mixed.odd, crlf.min(lf), "{what}");
            }
            None => assert!(crlf == 0 || lf == 0, "{what}"),
        }
        // And it is written back as the bytes it was.
        let mut out = Vec::new();
        Document::of(snapshot.clone()).write_to(&mut out).unwrap();
        assert_eq!(out, bytes, "{what}");
    }

    /// A file of a few hundred bytes of any kind there is.
    fn some_file(rng: &mut Rng) -> Vec<u8> {
        let letters = [
            "a", "Z", " ", "\t", "\r", "\n", "\n", "é", "ÿ", "→", "\u{FEFF}", "𝄞",
        ];
        // Line ends of one kind, of the other, or of both.
        let ends = [&["\n"][..], &["\r\n"], &["\n", "\r\n"], &["\r", "\r\n"]][rng.below(4)];
        let ascii = rng.below(3) == 0;
        let mut text = String::new();
        for _ in 0..rng.below(400) {
            match rng.below(6) {
                0 => text.push_str(ends[rng.below(ends.len())]),
                _ if ascii => text.push_str(letters[rng.below(4)]),
                _ => text.push_str(letters[rng.below(letters.len())]),
            }
        }
        let mut bytes = match rng.below(8) {
            0 => {
                let units = text.encode_utf16().flat_map(u16::to_le_bytes);
                [0xFF, 0xFE].into_iter().chain(units).collect()
            }
            1 => {
                let units = text.encode_utf16().flat_map(u16::to_be_bytes);
                [0xFE, 0xFF].into_iter().chain(units).collect()
            }
            2 => [&BOM[..], text.as_bytes()].concat(),
            _ => text.into_bytes(),
        };
        // Now and then something that is not text, or not that kind of
        // text, anywhere in it: at the very start or the very end too.
        if rng.below(3) == 0 {
            let at = match rng.below(3) {
                0 => rng.below(bytes.len() + 1),
                1 => bytes.len(),
                _ => bytes.len().saturating_sub(rng.below(3)),
            };
            match rng.below(5) {
                0 => bytes.insert(at, 0),
                1 => bytes.insert(at, 0xE9),
                2 => bytes
                    .splice(at..at, [0xD8, 0x00, 0x41, 0x00])
                    .for_each(drop),
                3 => bytes.truncate(at),
                _ => bytes.insert(at, 0xFF),
            }
        }
        bytes
    }

    #[test]
    fn a_file_read_in_parts_of_any_size_is_the_file_read_at_once() {
        let mut rng = Rng(0x10AD);
        let (mut texts, mut refused) = (0, 0);
        for round in 0..3000 {
            let bytes = some_file(&mut rng);
            let most = [1, 2, 3, 7, 50, 1000][rng.below(6)];
            let mut intake = Intake::new(true);
            let mut rest = &bytes[..];
            let mut result = Ok(());
            while !rest.is_empty() && result.is_ok() {
                let (part, after) = rest.split_at((rng.below(most) + 1).min(rest.len()));
                result = intake.feed(part);
                rest = after;
            }
            let result = result.and_then(|()| intake.end());
            let what = format!("round {round}, parts of up to {most}: {bytes:?}");
            match result {
                Ok(()) => {
                    check(&intake.snapshot(), &bytes, &what);
                    texts += 1;
                }
                Err(why) => {
                    assert!(plainly(&bytes).is_none(), "{why}: {what}");
                    assert_eq!(Document::read(bytes).err(), Some(why), "{what}");
                    refused += 1;
                }
            }
        }
        assert!(
            texts > 1500 && refused > 100,
            "{texts} texts, {refused} refused"
        );
    }

    #[test]
    fn a_file_that_is_not_utf8_far_into_it_is_latin1_from_its_start() {
        // What was taken for UTF-8 is read again, the mark as well.
        let mut intake = Intake::new(true);
        intake.feed(b"\xEF\xBB\xBFcaf\xC3\xA9\r\n").unwrap();
        assert_eq!(intake.snapshot().text.to_string(), "café\n");
        assert_eq!(intake.snapshot().encoding, Encoding::Utf8Bom);
        intake.feed(b"na\xEFve\r\n").unwrap();
        intake.end().unwrap();
        let snapshot = intake.snapshot();
        assert_eq!(snapshot.encoding, Encoding::Latin1);
        assert_eq!(snapshot.text.to_string(), "ï»¿cafÃ©\nnaïve\n");
        assert!(snapshot.ends.crlf && snapshot.ends.mixed.is_none());
        // Plain letters are the same in both: nothing is read again.
        let mut intake = Intake::new(true);
        intake.feed(b"plain\n").unwrap();
        let before = intake.snapshot().text;
        intake.feed(b"\xE9t\xE9\n").unwrap();
        let (shared, _) = before.common_ends(&intake.snapshot().text);
        assert_eq!(shared, 6);
        assert_eq!(intake.snapshot().text.to_string(), "plain\nété\n");
    }

    /// Takes what is read of `doc` until `done` says so.
    fn until(doc: &mut Document, done: impl Fn(&Document) -> bool) -> Vec<Grown> {
        let mut seen = Vec::new();
        for _ in 0..2000 {
            if done(doc) {
                return seen;
            }
            match doc.take_loaded(Duration::from_millis(10)) {
                Grown::Nothing => {}
                grown => seen.push(grown),
            }
        }
        panic!("nothing more was read: {seen:?}");
    }

    #[test]
    fn a_document_grows_as_its_file_is_read_and_cannot_be_saved_meanwhile() {
        let dir = TestDir::new("load-grows");
        let (mut doc, to) = Fed::document();
        assert!(doc.is_loading() && doc.text.len() == 0);
        assert_eq!(doc.take_loaded(Duration::ZERO), Grown::Nothing);
        to.send(b"one\r\ntwo\r".to_vec()).unwrap();
        until(&mut doc, |doc| doc.text.len() > 0);
        // The CR at the end may be half of a line end.
        assert_eq!(doc.text.to_string(), "one\ntwo");
        assert!(doc.is_loading() && !doc.modified && doc.is_as_saved());
        assert_eq!(doc.loaded(), Some((9, None)));
        assert_eq!(
            doc.save_as(&dir.file("early.txt")).unwrap_err(),
            "it is still being read"
        );
        assert!(!dir.file("early.txt").exists() && doc.path.is_none());

        let version = doc.version();
        to.send(b"\nthree\n".to_vec()).unwrap();
        until(&mut doc, |doc| doc.text.line_count() == 4);
        assert_eq!(doc.text.to_string(), "one\ntwo\nthree\n");
        assert!(doc.version() > version && doc.is_as_saved());
        assert_eq!(doc.line_end_label(), "CRLF (mixed)");

        drop(to);
        let seen = until(&mut doc, |doc| !doc.is_loading());
        assert_eq!(seen.last(), Some(&Grown::All));
        assert_eq!(doc.loaded(), None);
        assert_eq!(doc.take_loaded(Duration::ZERO), Grown::Nothing);
        doc.save_as(&dir.file("late.txt")).unwrap();
        assert_eq!(
            std::fs::read(dir.file("late.txt")).unwrap(),
            b"one\r\ntwo\r\nthree\n"
        );
    }

    #[test]
    fn what_goes_wrong_far_into_a_file_is_said_when_it_is_come_to() {
        let (mut doc, to) = Fed::document();
        to.send(b"text so far\n".to_vec()).unwrap();
        until(&mut doc, |doc| doc.text.len() > 0);
        to.send(b"and \0 then".to_vec()).unwrap();
        let seen = until(&mut doc, |doc| !doc.is_loading());
        let why = Grown::Failed("it is a binary file, not text".to_string());
        assert_eq!(seen.last(), Some(&why));

        // UTF-16 that stops in the middle of a character.
        let (mut doc, to) = Fed::document();
        to.send(b"\xFF\xFEa\0b".to_vec()).unwrap();
        until(&mut doc, |doc| doc.text.len() > 0);
        assert_eq!(doc.encoding, Encoding::Utf16Le);
        drop(to);
        let seen = until(&mut doc, |doc| !doc.is_loading());
        let why = "it starts as UTF-16 text but ends in half a character";
        assert_eq!(seen.last(), Some(&Grown::Failed(why.to_string())));

        // Not UTF-8 after all: another text from its start.
        let (mut doc, to) = Fed::document();
        to.send("né\n".as_bytes().to_vec()).unwrap();
        until(&mut doc, |doc| doc.text.len() > 0);
        to.send(b"n\xE9\n".to_vec()).unwrap();
        let seen = until(&mut doc, |doc| doc.encoding == Encoding::Latin1);
        assert_eq!(seen.last(), Some(&Grown::Changed(false)));
        assert_eq!(doc.text.to_string(), "nÃ©\nné\n");
    }

    #[test]
    fn a_big_file_opens_with_its_start_and_the_rest_follows() {
        let dir = TestDir::new("load-big");
        let path = dir.file("big.txt");
        let lines: String = (0..20_000)
            .map(|n| format!("line {n} of the file, with an é in it\r\n"))
            .collect();
        std::fs::write(&path, &lines).unwrap();
        let sizes = Sizes {
            whole_most: 10_000,
            part: 4096,
        };
        let mut doc = Document::load(&path, false, sizes).unwrap();
        // The first part is there at once, the rest is not waited for.
        assert!(doc.is_loading());
        assert!(doc.text.len() >= 3000 && doc.text.len() <= 4096);
        assert_eq!(
            doc.text.slice(doc.text.line_range(0)),
            "line 0 of the file, with an é in it"
        );
        assert_eq!(doc.loaded(), Some((4096, Some(lines.len() as u64))));
        let seen = until(&mut doc, |doc| !doc.is_loading());
        assert_eq!(seen.last(), Some(&Grown::All));
        assert!(
            seen.iter()
                .all(|grown| matches!(grown, Grown::More | Grown::All))
        );
        let whole = Document::open_existing(&path).unwrap();
        assert!(!whole.is_loading(), "a file of this size is read at once");
        assert_eq!(doc.text.to_string(), whole.text.to_string());
        assert_eq!(doc.text.line_count(), 20_001);
        assert_eq!(
            (doc.encoding, doc.line_end_label()),
            (Encoding::Utf8, "CRLF")
        );
        assert!(!doc.modified && doc.path.as_deref() == Some(&path));

        // What is no text at its start is refused before there is a tab.
        std::fs::write(&path, [b"\0binary".to_vec(), lines.into_bytes()].concat()).unwrap();
        let refused = Document::load(&path, false, sizes).err();
        assert_eq!(refused.as_deref(), Some("it is a binary file, not text"));
    }

    /// Lines of text without end, for a file that is on no disk.
    struct Lines {
        left: usize,
        at: usize,
    }

    const LINE: &[u8] =
        b"    let value = compute(index, &mut state); // some ordinary line of code\n";

    impl Read for Lines {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            let n = buf.len().min(self.left);
            for byte in &mut buf[..n] {
                *byte = LINE[self.at];
                self.at = (self.at + 1) % LINE.len();
            }
            self.left -= n;
            Ok(n)
        }
    }

    /// Not part of the normal run:
    ///   cargo test --offline --release -- --ignored --nocapture big_file_is_read
    #[test]
    #[ignore = "timing run on a 300 MB text"]
    fn big_file_is_read_beside_the_window() {
        use std::time::Instant;
        let size = 300 << 20;
        let source = Lines { left: size, at: 0 };
        let start = Instant::now();
        let mut doc =
            Document::from_source(Box::new(source), Some(size as u64), PART, PART).unwrap();
        let first = start.elapsed();
        println!(
            "there to be shown after {first:.2?}: {} lines of {} MB",
            doc.text.line_count(),
            size >> 20
        );
        // As the window does it: a look every 15 ms.
        let (mut looks, mut slowest) = (0, Duration::ZERO);
        while doc.is_loading() {
            std::thread::sleep(Duration::from_millis(15));
            let look = Instant::now();
            let grown = doc.take_loaded(Duration::ZERO);
            slowest = slowest.max(look.elapsed());
            looks += 1;
            assert!(!matches!(grown, Grown::Failed(_) | Grown::Changed(_)));
        }
        println!(
            "all {} lines after {:.2?}; {looks} looks for more, the slowest {slowest:.2?}",
            doc.text.line_count(),
            start.elapsed()
        );
        assert_eq!(doc.text.len(), size);
        assert_eq!(doc.text.line_count(), size / LINE.len() + 1);
        let line = doc.text.line_range(3_000_000);
        assert_eq!(
            doc.text.slice(line),
            std::str::from_utf8(LINE).unwrap().trim_end()
        );
        assert!(first.as_millis() < 100 && slowest.as_millis() < 20);

        // Saving is not done beside the window: what writing it costs
        // without a disk.
        struct Counted(u64);
        impl io::Write for Counted {
            fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
                self.0 += buf.len() as u64;
                Ok(buf.len())
            }
            fn flush(&mut self) -> io::Result<()> {
                Ok(())
            }
        }
        let start = Instant::now();
        let mut out = Counted(0);
        doc.write_to(&mut out).unwrap();
        println!(
            "written to nowhere in {:.2?}: {} bytes",
            start.elapsed(),
            out.0
        );
        assert_eq!(out.0, size as u64);
    }

    #[test]
    fn a_file_that_is_let_go_of_is_not_read_to_its_end() {
        let (doc, to) = Fed::document();
        drop(doc);
        // The thread ends at its next look, and with it the receiving end.
        for _ in 0..2000 {
            if to.send(b"more\n".to_vec()).is_err() {
                return;
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        panic!("the thread reads on");
    }
}
