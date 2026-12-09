//! Syntax colouring, the part that keeps up with the text: the colours of
//! the lines in view, right wherever the view is, without reading the
//! whole text for them and without reading it again after every edit.
//!
//! What a line's colours depend on, besides its own text, is the state it
//! starts in (see `syntax.rs`): whether a comment or a string is open from
//! further up. Finding that out from nothing means reading the text from
//! its first line. So the state is noted down at a mark every few lines.
//! To colour the view, the text is read from the last mark before it,
//! which is never far.
//!
//! An edit makes the mark before it *stale*: the state there still holds,
//! but what follows from it has to be read again. That reading runs to
//! the next mark. If the state arrives there as it was noted, the edit
//! changed nothing further down and the work is over, which is the case
//! for nearly every key typed. If not, as when a comment has just been
//! opened, the new state is noted and that mark is the stale one: the
//! change moves down the text a mark at a time until it meets a mark that
//! agrees or the end of the text. Only the part of that above the view has
//! to happen before a picture can be drawn; the rest is done a slice at a
//! time while nothing else is going on.
//!
//! Nobody has to report edits here. `follow` compares the text with the
//! copy it kept from last time, which costs next to nothing (see
//! `Rope::common_ends`), so undo, redo and anything else that changes the
//! text are covered in the same way as typing.

use crate::document::Document;
use crate::rope::Rope;
use crate::syntax::{Lang, Sink, Span, State, scan};
use std::ops::Range;

/// A mark is set after this many lines...
pub const MARK_LINES: usize = 32;
/// ...or after this many bytes, whichever comes first. So a very long
/// line gets a mark of its own, and is read again only when it changes or
/// is in view.
pub const MARK_BYTES: usize = 4096;

/// How much text one slice of work in the background reads.
pub const SLICE_BYTES: usize = 256 * 1024;

/// How much text a frame reads at most to find out what the lines in
/// view start inside of: about 7 ms of reading. A view further than
/// that from where the reading has got to is drawn without colours for
/// now (see `Colouring::reach`).
pub const FRAME_BYTES: usize = 2 << 20;

/// The state at the start of a line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Mark {
    /// Counted from 0.
    line: usize,
    state: State,
}

/// The colours of some lines, as `Colouring::paint` gives them.
#[derive(Default)]
pub struct Painted {
    spans: Vec<Span>,
    /// For each line, where its spans end in `spans`.
    ends: Vec<usize>,
}

impl Painted {
    /// The spans of the `row`th line painted, in order, in bytes from the
    /// start of that line. Text between them is plain.
    pub fn row(&self, row: usize) -> &[Span] {
        let Some(&end) = self.ends.get(row) else {
            return &[];
        };
        let start = if row == 0 { 0 } else { self.ends[row - 1] };
        &self.spans[start..end]
    }
}

/// The colouring of one document.
pub struct Colouring {
    lang: Option<Lang>,
    /// In the order of their lines, no two on one line, the first on line
    /// 0. Two neighbours are further apart than the spacing only where
    /// the first of them is stale.
    marks: Vec<Mark>,
    /// Which of `marks` are stale, in order. The state at a stale mark is
    /// right if no mark before it is stale, but the text from there to
    /// the next mark has to be read again, to see whether the state noted
    /// at the next mark still follows. There are seldom more than one or
    /// two: one where the last edit was, one where work in the background
    /// has got to.
    stale: Vec<usize>,
    /// The text the marks were made for.
    seen: Rope,
    /// How many bytes of text the scanners have read so far, for
    /// colouring and for the typing help (see `count_read`); for timing
    /// reports and for tests of how little an edit costs.
    pub read: u64,
    /// Counts up whenever reading the text has changed what is noted
    /// here: a mark set, or the state at a mark found to be another. A
    /// picture made from the marks as they were noted (see `noted`) is
    /// still right as long as the text and this number are the same.
    shifts: u64,
    /// The furthest line that was asked about before the reading had
    /// got to it, and so was answered without knowing what it starts
    /// inside of; `take_reached` says when the reading has got there.
    owed: Option<usize>,
}

impl Default for Colouring {
    fn default() -> Self {
        Colouring::new()
    }
}

impl Colouring {
    pub fn new() -> Colouring {
        Colouring {
            lang: None,
            marks: Vec::new(),
            stale: Vec::new(),
            seen: Rope::new(),
            read: 0,
            shifts: 0,
            owed: None,
        }
    }

    /// Whether there is work left that `catch_up` would do.
    pub fn pending(&self) -> bool {
        !self.stale.is_empty()
    }

    /// Forgets everything and starts on `text` in `lang`.
    fn restart(&mut self, lang: Option<Lang>, text: &Rope) {
        self.shifts += 1;
        self.lang = lang;
        self.marks.clear();
        self.stale.clear();
        self.seen = Rope::new();
        if lang.is_some() {
            self.marks.push(Mark {
                line: 0,
                state: State::default(),
            });
            self.stale.push(0);
            self.seen = text.clone();
        }
    }

    /// Takes note of what changed in the document since the last call:
    /// its language, if the file got another name, and its text. Marks
    /// before the change stay, the one right before it becomes stale,
    /// marks inside it go, and marks after it move with their lines.
    pub fn follow(&mut self, doc: &Document) {
        let text = &doc.text;
        let lang = Lang::of(doc.path.as_deref(), text);
        if lang != self.lang {
            self.restart(lang, text);
            return;
        }
        if lang.is_none() || text.same_as(&self.seen) {
            return;
        }
        let (start, end) = self.seen.common_ends(text);
        // Lines before `first` are untouched, and so are the lines after
        // `was_last`, which now come after `now_last`.
        let first = text.byte_to_line(start);
        let was_last = self.seen.byte_to_line(self.seen.len() - end);
        let now_last = text.byte_to_line(text.len() - end);
        let keep = self.marks.partition_point(|mark| mark.line <= first);
        let gone = self.marks.partition_point(|mark| mark.line <= was_last);
        self.marks.drain(keep..gone);
        if now_last != was_last {
            for mark in &mut self.marks[keep..] {
                mark.line = mark.line - was_last + now_last;
            }
        }
        self.stale.retain(|&at| at < keep || at >= gone);
        for at in &mut self.stale {
            if *at >= gone {
                *at -= gone - keep;
            }
        }
        // There is always a mark on line 0, so `keep` is at least 1.
        if let Err(place) = self.stale.binary_search(&(keep - 1)) {
            self.stale.insert(place, keep - 1);
        }
        self.seen = text.clone();
    }

    /// Reads on from the first stale mark, and the next, until none is
    /// left before line `upto` or about `budget` bytes were read. After
    /// it, unless the budget ran out, the last mark at or before `upto`
    /// has the right state and is at most the spacing away from it.
    fn settle(&mut self, upto: usize, budget: usize) {
        let Some(lang) = self.lang else {
            return;
        };
        let line_count = self.seen.line_count();
        let mut spent = 0;
        while let Some(&at) = self.stale.first() {
            if self.marks[at].line >= upto || spent >= budget {
                break;
            }
            // Read from this mark to the next, setting new marks on the
            // way where the two are far apart.
            let next_line = self.marks.get(at + 1).map_or(line_count, |mark| mark.line);
            let mut line = self.marks[at].line;
            let mut state = self.marks[at].state;
            let mut new: Vec<Mark> = Vec::new();
            let (mut lines, mut bytes) = (0, 0);
            let mut stopped = false;
            self.seen.each_line(line, |text| {
                state = scan(lang, state, text, &mut Sink::none());
                line += 1;
                lines += 1;
                bytes += text.len() + 1;
                spent += text.len() + 1;
                if line >= next_line {
                    return false;
                }
                if lines >= MARK_LINES || bytes >= MARK_BYTES {
                    new.push(Mark { line, state });
                    (lines, bytes) = (0, 0);
                    stopped = line >= upto || spent >= budget;
                }
                !stopped
            });
            // This mark is settled. The new marks go in after it, which
            // moves all the later ones along.
            let next = at + 1 + new.len();
            self.shifts += u64::from(!new.is_empty());
            self.stale.remove(0);
            for later in &mut self.stale {
                *later += new.len();
            }
            self.marks.splice(at + 1..at + 1, new);
            if stopped {
                // The rest of the way to the next mark is still to read,
                // from the last of the new marks.
                self.stale.insert(0, next - 1);
                break;
            }
            // Arrived at the next mark. If the state there is not what
            // was noted, what follows that mark is to be read again too.
            if let Some(mark) = self.marks.get_mut(next)
                && mark.state != state
            {
                mark.state = state;
                self.shifts += 1;
                if self.stale.first() != Some(&next) {
                    self.stale.insert(0, next);
                }
            }
        }
        self.read += spent as u64;
    }

    /// Reads on towards `line`, for a frame or a key, which cannot wait
    /// for more than `FRAME_BYTES` of that. Returns the last mark at or
    /// before `line` if what it says can be gone by: its state is right,
    /// or it is a mark of before an edit further up that has not been
    /// followed down to here yet, which is nearly always right as well.
    /// Where there is no mark near `line` because the text has not been
    /// read that far, nothing is known, and the line is owed.
    fn reach(&mut self, line: usize) -> Option<Mark> {
        self.settle(line, FRAME_BYTES);
        let mark = self.marks[self.marks.partition_point(|mark| mark.line <= line) - 1];
        if self.behind(line) {
            self.owed = Some(self.owed.map_or(line, |owed| owed.max(line)));
            if line - mark.line > MARK_LINES {
                return None;
            }
        }
        Some(mark)
    }

    /// Something is owed, and `take_reached` has not said yet that it
    /// can be had.
    pub fn owed(&self) -> bool {
        self.owed.is_some()
    }

    /// Reads up to `line` however far that is: what it starts inside
    /// of is known after this. For what is not a frame.
    pub fn mark_at(&mut self, doc: &Document, line: usize) {
        self.follow(doc);
        self.settle(line, usize::MAX);
    }

    /// The reading has not got to `line` yet.
    fn behind(&self, line: usize) -> bool {
        self.stale
            .first()
            .is_some_and(|&at| self.marks[at].line < line)
    }

    /// Whether the reading has now got to a line that was owed (see
    /// `reach`): what was drawn without knowing can be drawn again.
    /// True once for each time it has.
    pub fn take_reached(&mut self) -> bool {
        let reached = self.owed.is_some_and(|line| !self.behind(line));
        if reached {
            self.owed = None;
        }
        reached
    }

    /// Does a slice of the work that is left after an edit or after
    /// opening a file, so that a later jump to another part of the text
    /// finds it done. Returns whether there is more.
    pub fn catch_up(&mut self, doc: &Document, budget: usize) -> bool {
        self.follow(doc);
        self.settle(usize::MAX, budget);
        self.pending()
    }

    /// For what reads the text beside the colouring (see `brackets.rs`):
    /// the language, and the line and the state of the last mark at or
    /// before `line`, which is never far from it. `None` when the text has
    /// no language, and for a line that the reading has not got near
    /// yet (see `reach`), which is then treated as text without one.
    pub fn mark_before(&mut self, doc: &Document, line: usize) -> Option<(Lang, usize, State)> {
        self.follow(doc);
        let lang = self.lang?;
        let mark = self.reach(line)?;
        Some((lang, mark.line, mark.state))
    }

    /// The language the text is coloured as, if it has one.
    pub fn lang(&self) -> Option<Lang> {
        self.lang
    }

    /// See the field. It also counts up when the language changes.
    pub fn shifts(&self) -> u64 {
        self.shifts
    }

    /// What is noted about `line` as things stand, without reading any
    /// text for it: the language, and the line and the state of the last
    /// mark at or before `line`. Unlike `mark_before` this may be wrong:
    /// after an edit that has not been followed to its end yet, a mark
    /// further down can still have the state it had before, and where the
    /// text has not been read at all the last mark is far from `line`.
    /// It is for a picture of the whole text that cannot wait for all of
    /// that (see `minimap.rs`) and is made again when `shifts` has moved.
    /// `None` when the text has no language, or `text` is not the text
    /// that was looked at last.
    pub fn noted(&self, text: &Rope, line: usize) -> Option<(Lang, usize, State)> {
        let lang = self.lang.filter(|_| self.seen.same_as(text))?;
        let mark = self.marks[self.marks.partition_point(|mark| mark.line <= line) - 1];
        Some((lang, mark.line, mark.state))
    }

    /// The last mark at or before `line` whose state is sure to be
    /// right, again without reading: one that no stale mark comes
    /// before. It can be far from `line`.
    pub fn sure(&self, text: &Rope, line: usize) -> Option<(Lang, usize, State)> {
        let lang = self.lang.filter(|_| self.seen.same_as(text))?;
        let last = self.marks.partition_point(|mark| mark.line <= line) - 1;
        let mark = self.marks[last.min(self.stale.first().copied().unwrap_or(last))];
        Some((lang, mark.line, mark.state))
    }

    /// The same for the first mark on one of `lines`, if there is one.
    pub fn noted_in(&self, text: &Rope, lines: Range<usize>) -> Option<(Lang, usize, State)> {
        let lang = self.lang.filter(|_| self.seen.same_as(text))?;
        let mark = self
            .marks
            .get(self.marks.partition_point(|mark| mark.line < lines.start))?;
        (mark.line < lines.end).then_some((lang, mark.line, mark.state))
    }

    /// Counts text that was read with a scanner outside this file, so
    /// that `read` stays the whole of it.
    pub fn count_read(&mut self, bytes: usize) {
        self.read += bytes as u64;
    }

    /// Finds the colours of `rows` lines of the document from line `top`
    /// on, and puts them into `out`. `wide` names lines of which only some
    /// bytes are wanted, as line and byte range; of other lines everything
    /// is.
    pub fn paint(
        &mut self,
        doc: &Document,
        top: usize,
        rows: usize,
        wide: &[(usize, Range<usize>)],
        out: &mut Painted,
    ) {
        out.spans.clear();
        out.ends.clear();
        self.follow(doc);
        let Some(lang) = self.lang else {
            return;
        };
        // Lines that the reading has not got near are plain for now.
        let Some(mark) = self.reach(top) else {
            return;
        };
        let mut line = mark.line;
        let mut state = mark.state;
        let mut read = 0;
        self.seen.each_line(line, |text| {
            if line < top {
                state = scan(lang, state, text, &mut Sink::none());
            } else {
                let wanted = wide
                    .iter()
                    .find(|(wide_line, _)| *wide_line == line)
                    .map_or(0..usize::MAX, |(_, bytes)| bytes.clone());
                let mut sink = Sink::new(&mut out.spans, wanted.start, wanted.end);
                state = scan(lang, state, text, &mut sink);
                out.ends.push(out.spans.len());
            }
            read += text.len() + 1;
            line += 1;
            line < top + rows
        });
        self.read += read as u64;
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::rope::tests::Rng;
    use crate::syntax::Kind;
    use crate::syntax::tests::{LANGS, letters, random_line};
    use std::path::PathBuf;

    pub fn doc(name: &str, text: &str) -> Document {
        let mut doc = Document::from_bytes(text.as_bytes().to_vec());
        doc.path = Some(PathBuf::from(name));
        doc
    }

    fn file_name(lang: Lang) -> &'static str {
        match lang {
            Lang::Rust => "a.rs",
            Lang::C => "a.c",
            Lang::Python => "a.py",
            Lang::Json => "a.json",
            Lang::Markdown => "a.md",
        }
    }

    /// The colours of `rows` lines from `top`, as letters (see
    /// `Kind::letter`), the way the window asks for them.
    pub fn view(colours: &mut Colouring, doc: &Document, top: usize, rows: usize) -> Vec<String> {
        let mut painted = Painted::default();
        colours.paint(doc, top, rows, &[], &mut painted);
        let mut out = Vec::new();
        doc.text.each_line(top, |line| {
            out.push(letters(line, painted.row(out.len())));
            out.len() < rows
        });
        out
    }

    /// The same, found the slow and sure way: by reading the whole text
    /// from its first line. Also the state every line starts in.
    fn from_scratch(lang: Lang, text: &str) -> (Vec<String>, Vec<State>) {
        let mut state = State::default();
        let (mut colours, mut states) = (Vec::new(), Vec::new());
        for line in text.split('\n') {
            states.push(state);
            let mut spans = Vec::new();
            state = scan(lang, state, line, &mut Sink::new(&mut spans, 0, usize::MAX));
            colours.push(letters(line, &spans));
        }
        (colours, states)
    }

    impl Colouring {
        /// Checks the marks against the text they were made for.
        fn check(&self, states: &[State]) {
            assert_eq!(self.marks[0].line, 0);
            assert!(
                self.marks
                    .windows(2)
                    .all(|pair| pair[0].line < pair[1].line)
            );
            assert!(self.marks.last().unwrap().line < states.len());
            assert!(self.stale.windows(2).all(|pair| pair[0] < pair[1]));
            assert!(
                self.stale
                    .last()
                    .is_none_or(|&last| last < self.marks.len())
            );
            let first_stale = self.stale.first().copied();
            for (i, mark) in self.marks.iter().enumerate() {
                // Up to the first stale mark, every state is the true one.
                if first_stale.is_none_or(|first| i <= first) {
                    assert_eq!(mark.state, states[mark.line], "mark on line {}", mark.line);
                }
                // Only after a stale mark can the next be far away.
                let next = self.marks.get(i + 1).map_or(states.len(), |next| next.line);
                assert!(self.stale.contains(&i) || next - mark.line <= MARK_LINES);
            }
        }
    }

    #[test]
    fn colours_after_any_edits_are_those_of_reading_the_whole_text() {
        for (seed, lang) in LANGS.into_iter().enumerate() {
            let mut rng = Rng(0xC010_0B5E_55ED_0001 + seed as u64);
            let lines: Vec<String> = (0..400).map(|_| random_line(&mut rng)).collect();
            let mut doc = doc(file_name(lang), &lines.join("\n"));
            let mut colours = Colouring::new();
            let mut undone: Vec<(Rope, u64)> = Vec::new();
            for step in 0..500 {
                let now = doc.text.to_string();
                let len = now.len();
                // A place in the text that is not inside a character.
                let at = |rng: &mut Rng, _: &Document| {
                    let mut at = rng.below(len + 1);
                    while !now.is_char_boundary(at) {
                        at -= 1;
                    }
                    at
                };
                match rng.below(12) {
                    // Typing: a piece of a line, or a line break.
                    0..=4 => {
                        let a = at(&mut rng, &doc);
                        let text = if rng.below(4) == 0 {
                            "\n".to_string()
                        } else {
                            random_line(&mut rng)
                        };
                        doc.replace(a..a, &text);
                    }
                    // A paste of many lines.
                    5 => {
                        let a = at(&mut rng, &doc);
                        let lines: Vec<String> =
                            (0..rng.below(150)).map(|_| random_line(&mut rng)).collect();
                        doc.replace(a..a, &lines.join("\n"));
                    }
                    // Deleting a little, or a lot.
                    6..=8 => {
                        let (a, b) = (at(&mut rng, &doc), at(&mut rng, &doc));
                        let (a, b) = (a.min(b), a.max(b));
                        let mut b = if rng.below(4) == 0 { b } else { b.min(a + 6) };
                        while !now.is_char_boundary(b) {
                            b -= 1;
                        }
                        doc.replace(a..b, "");
                    }
                    // Two edits before the colours are next asked for.
                    9 => {
                        let a = at(&mut rng, &doc);
                        doc.replace(a..a, "/* \"\"\" ```\n");
                        doc.replace(0..0, "x\n");
                    }
                    // An earlier text put back whole, as undo does.
                    10 => {
                        if let Some((text, version)) = undone.pop() {
                            doc.restore(text, doc.line_ends(), version);
                        }
                    }
                    // Some of the work in the background.
                    _ => {
                        colours.catch_up(&doc, 1 + rng.below(3000));
                    }
                }
                if step % 7 == 0 {
                    undone.push((doc.text.clone(), doc.version()));
                }
                let text = doc.text.to_string();
                let (expected, states) = from_scratch(lang, &text);
                let top = rng.below(expected.len());
                let rows = 1 + rng.below(40);
                let end = expected.len().min(top + rows);
                assert_eq!(
                    view(&mut colours, &doc, top, rows),
                    expected[top..end],
                    "{lang:?}, step {step}, lines from {top}"
                );
                colours.check(&states);
            }
            // With all the work done, every mark is right.
            while colours.catch_up(&doc, 5000) {}
            let (_, states) = from_scratch(lang, &doc.text.to_string());
            colours.check(&states);
            assert!(!colours.pending());
        }
    }

    /// A Rust file of `functions` functions of ten lines each.
    pub fn rust_text(functions: usize) -> String {
        let mut text = String::new();
        for n in 0..functions {
            text.push_str(&format!(
                "/// Adds up the numbers below {n}.\n\
                 fn sum_{n}(limit: u64) -> u64 {{\n\
                 \x20   let mut total = 0;\n\
                 \x20   for i in 0..limit {{\n\
                 \x20       total += i * {n}; // not \"a string\"\n\
                 \x20   }}\n\
                 \x20   println!(\"sum {n}: {{total}}\");\n\
                 \x20   total\n\
                 }}\n\n"
            ));
        }
        text
    }

    fn type_at(doc: &mut Document, line: usize, col: usize, text: &str) {
        let at = doc.text.line_to_byte(line) + col;
        doc.replace(at..at, text);
    }

    #[test]
    fn a_view_in_the_middle_of_a_long_block_comment_is_coloured_as_comment() {
        let mut text = String::from("fn before() {}\n/* The comment opens here\n");
        for n in 0..5000 {
            text.push_str(&format!(
                "   line {n} of it: let x = \"text\"; // and so on\n"
            ));
        }
        text.push_str("   and closes here */ fn after() {}\nlet y = 1;\n");
        let doc = doc("long.rs", &text);
        // The first thing asked of a new colouring is a view far down.
        let mut colours = Colouring::new();
        let all_comment = "c".repeat("   line 2500 of it: let x = \"text\"; // and so on".len());
        assert_eq!(
            view(&mut colours, &doc, 2500, 3),
            [
                all_comment.as_str(),
                all_comment.as_str(),
                all_comment.as_str()
            ]
        );
        // Everything above the view was read for that, and only that.
        let above = doc.text.line_to_byte(2503) as u64;
        assert!(
            colours.read >= above && colours.read < above + 4000,
            "{}",
            colours.read
        );
        assert_eq!(
            view(&mut colours, &doc, 5001, 3),
            [
                all_comment.as_str(),
                "ccccccccccccccccccccc kk fffff",
                "kkk     n"
            ]
        );
        let opening = "c".repeat("/* The comment opens here".len());
        assert_eq!(
            view(&mut colours, &doc, 0, 2),
            ["kk ffffff", opening.as_str()]
        );
    }

    #[test]
    fn typing_reads_a_few_lines_and_not_the_text_again() {
        let text = rust_text(20_000);
        let mut doc = doc("big.rs", &text);
        let mut colours = Colouring::new();
        // The first look further down reads everything above it, once:
        // 1.1 MB, which a frame may.
        let top = 60_000;
        let before = view(&mut colours, &doc, top, 50);
        let first = colours.read;
        let above = doc.text.line_to_byte(top + 50) as u64;
        assert!(first >= above && first < above + 4000, "{first}");
        // Looking again reads the view and what lies between it and the
        // mark above.
        view(&mut colours, &doc, top, 50);
        let again = colours.read - first;
        assert!(again < 4000, "{again}");

        // Typing in the view, while the text below it has never been
        // read: each key reads little more than the view.
        let typed = "let typed = 12345;";
        for (n, key) in typed.chars().enumerate() {
            let was = colours.read;
            // On the empty line between two functions.
            type_at(&mut doc, top + 29, n, &key.to_string());
            let now = view(&mut colours, &doc, top, 50);
            assert_eq!(now[..29], before[..29]);
            assert_eq!(now[30..], before[30..]);
            let cost = colours.read - was;
            assert!(cost < 4000, "key {n}: {cost} bytes read");
        }
        assert_eq!(view(&mut colours, &doc, top + 29, 1), ["kkk         nnnnn"]);

        // The rest of the text is read in the background. Everything has
        // then been read once, and a little of it again for the keys.
        let was = colours.read;
        while colours.catch_up(&doc, SLICE_BYTES) {}
        let rest = (doc.text.len() - doc.text.line_to_byte(top)) as u64;
        assert!(
            colours.read - was <= rest,
            "{} of {rest}",
            colours.read - was
        );

        // Typing again, now with marks all the way down: after each key
        // the next mark is found to agree, and that is the end of it.
        for (n, key) in typed.chars().enumerate() {
            let was = colours.read;
            type_at(&mut doc, top + 39, n, &key.to_string());
            view(&mut colours, &doc, top, 50);
            while colours.catch_up(&doc, SLICE_BYTES) {}
            let cost = colours.read - was;
            assert!(cost < 6000, "key {n}: {cost} bytes read");
        }
        // A new line moves every mark below it, and costs no more.
        let was = colours.read;
        type_at(&mut doc, top + 20, 0, "\n");
        assert_eq!(view(&mut colours, &doc, top + 30, 1), ["kkk         nnnnn"]);
        while colours.catch_up(&doc, SLICE_BYTES) {}
        assert!(colours.read - was < 6000, "{}", colours.read - was);
        assert_eq!(colours.read_all(&doc), Colouring::new().read_all(&doc));
    }

    impl Colouring {
        /// The colours of every line, for comparing two colourings.
        fn read_all(&mut self, doc: &Document) -> Vec<String> {
            view(self, doc, 0, doc.text.line_count())
        }
    }

    #[test]
    fn opening_a_comment_recolours_what_follows_as_far_as_it_is_looked_at() {
        let text = rust_text(20_000);
        let mut doc = doc("big.rs", &text);
        let mut colours = Colouring::new();
        while colours.catch_up(&doc, SLICE_BYTES) {}
        let read_once = colours.read;
        assert!(read_once >= text.len() as u64 && read_once < text.len() as u64 + 100);
        let code = view(&mut colours, &doc, 80_000, 4);
        assert_eq!(code[2], "    kkk kkk         n");

        // A comment opened near the top: the view there is right at once
        // and for the price of the view.
        let was = colours.read;
        type_at(&mut doc, 10, 0, "/* ");
        let top_view = view(&mut colours, &doc, 0, 40);
        assert_eq!(top_view[9], "");
        assert_eq!(
            top_view[10],
            "c".repeat("/* /// Adds up the numbers below 1.".len())
        );
        assert_eq!(top_view[39], "");
        assert_eq!(top_view[38], "c");
        assert!(colours.read - was < 6000, "{}", colours.read - was);
        assert!(colours.pending());

        // Further down it is right as soon as it is looked at, which
        // reads what lies between: 1.5 MB here, which a frame may.
        assert_eq!(
            view(&mut colours, &doc, 80_000, 4)[2],
            "cccccccccccccccccccccc"
        );
        assert!(colours.pending());

        // Closing the comment again: the marks further down still say
        // code, the work that was on its way is met, and all is settled
        // without reading the rest of the text.
        let was = colours.read;
        type_at(&mut doc, 12, 0, "*/ ");
        assert_eq!(view(&mut colours, &doc, 80_000, 4), code);
        while colours.catch_up(&doc, SLICE_BYTES) {}
        let cost = colours.read - was;
        assert!(cost > 80_000 * 15 && cost < read_once * 9 / 10, "{cost}");
        assert_eq!(colours.read_all(&doc), Colouring::new().read_all(&doc));
    }

    #[test]
    fn work_in_the_background_goes_a_slice_at_a_time() {
        let text = rust_text(20_000);
        let doc = doc("big.rs", &text);
        let mut colours = Colouring::new();
        let mut slices = 0;
        while colours.catch_up(&doc, SLICE_BYTES) {
            slices += 1;
            let read = colours.read as usize;
            // A slice stops at the first mark past its budget.
            assert!(
                read <= slices * (SLICE_BYTES + MARK_BYTES + 200),
                "{read} in {slices}"
            );
        }
        assert_eq!(slices, text.len() / SLICE_BYTES);
        // With that done, a view anywhere costs only itself.
        let was = colours.read;
        view(&mut colours, &doc, 199_000, 50);
        assert!(colours.read - was < 4000);
    }

    #[test]
    fn undo_and_redo_are_followed_like_any_other_change() {
        let mut doc = doc("a.c", "int a;\nint b;\nint c;\n");
        let mut colours = Colouring::new();
        assert_eq!(view(&mut colours, &doc, 0, 3), ["ttt", "ttt", "ttt"]);
        let (before, version) = (doc.text.clone(), doc.version());
        doc.replace(0..0, "/*");
        assert_eq!(
            view(&mut colours, &doc, 0, 3),
            ["cccccccc", "cccccc", "cccccc"]
        );
        let (after, after_version) = (doc.text.clone(), doc.version());
        doc.restore(before, doc.line_ends(), version);
        assert_eq!(view(&mut colours, &doc, 0, 3), ["ttt", "ttt", "ttt"]);
        doc.restore(after, doc.line_ends(), after_version);
        assert_eq!(
            view(&mut colours, &doc, 0, 3),
            ["cccccccc", "cccccc", "cccccc"]
        );
    }

    #[test]
    fn a_text_emptied_and_typed_anew_starts_from_nothing() {
        let mut doc = doc("a.rs", &rust_text(40));
        let mut colours = Colouring::new();
        while colours.catch_up(&doc, SLICE_BYTES) {}
        assert!(colours.marks.len() > 10);
        // An open comment as the last thing in the text.
        let end = doc.text.len();
        doc.replace(end..end, "/* open");
        let last = doc.text.line_count() - 1;
        assert_eq!(view(&mut colours, &doc, last, 1), ["ccccccc"]);
        // Select all, delete.
        doc.replace(0..doc.text.len(), "");
        assert_eq!(view(&mut colours, &doc, 0, 3), [""]);
        assert_eq!(colours.marks.len(), 1);
        while colours.catch_up(&doc, SLICE_BYTES) {}
        doc.replace(0..0, "let x = 1;\n\"two\nlines\"");
        assert_eq!(
            view(&mut colours, &doc, 0, 3),
            ["kkk     n", "ssss", "ssssss"]
        );
        colours.check(&from_scratch(Lang::Rust, &doc.text.to_string()).1);
    }

    #[test]
    fn the_language_follows_the_name_of_the_file() {
        let mut doc = doc("notes.txt", "let x = 1; // one\n");
        let mut colours = Colouring::new();
        assert_eq!(view(&mut colours, &doc, 0, 1), [""]);
        assert_eq!(colours.lang, None);
        assert!(!colours.pending());
        // Plain text is not read at all.
        assert_eq!(colours.read, 0);
        doc.path = Some(PathBuf::from("notes.rs"));
        assert_eq!(view(&mut colours, &doc, 0, 1), ["kkk     n  cccccc"]);
        assert_eq!(colours.lang, Some(Lang::Rust));
        doc.path = Some(PathBuf::from("notes.py"));
        assert_eq!(view(&mut colours, &doc, 0, 1), ["        n"]);
        doc.path = None;
        assert_eq!(view(&mut colours, &doc, 0, 1), [""]);
        // A text without a name becomes Python with its first line.
        doc.replace(0..0, "#!/usr/bin/python3\nx = 'a'\n");
        assert_eq!(
            view(&mut colours, &doc, 0, 2),
            ["cccccccccccccccccc", "    sss"]
        );
    }

    #[test]
    fn of_a_very_long_line_only_the_part_asked_for_is_kept() {
        let line = "[1, \"two\", true], ".repeat(50_000);
        let text = format!("{{\"a\": 1,\n\"b\": [{line}0]}}\n");
        let doc = doc("long.json", &text);
        let mut colours = Colouring::new();
        let mut painted = Painted::default();
        colours.paint(&doc, 0, 3, &[(1, 600_000..600_040)], &mut painted);
        assert_eq!(painted.row(0).len(), 2);
        let kept = painted.row(1);
        assert!(kept.len() < 12, "{}", kept.len());
        assert!(
            kept.iter()
                .all(|span| span.end > 600_000 && span.start < 600_040)
        );
        assert!(kept.iter().any(|span| span.kind == Kind::String));
        assert!(painted.row(2).is_empty() && painted.row(7).is_empty());
        // Once read, the long line has a mark on either side, and a line
        // after it is coloured without reading it again.
        while colours.catch_up(&doc, SLICE_BYTES) {}
        let was = colours.read;
        colours.paint(&doc, 2, 1, &[], &mut painted);
        assert!(colours.read - was < 100);
    }

    #[test]
    fn a_view_far_from_what_has_been_read_gets_its_colours_when_the_reading_is_there() {
        // A comment of 3.5 MB, and code after it.
        let inside = "inside \"it\" 1\n".repeat(250_000);
        let text = format!("/* opens\n{inside}closes */\nfn after() {{ 1 }}\nfn last() {{}}\n");
        let doc = doc("a.rs", &text);
        let lines = doc.text.line_count();
        let (sure, _) = from_scratch(Lang::Rust, &text);
        let mut colours = Colouring::new();
        // A frame at the end reads no more than a frame may, and draws
        // the lines plain: what they start inside of is not known.
        let end = lines - 6;
        let plain = view(&mut colours, &doc, end, 5);
        assert!(colours.read <= (FRAME_BYTES + 2 * MARK_BYTES) as u64);
        assert!(plain.iter().all(|line| line.trim().is_empty()), "{plain:?}");
        assert!(colours.owed() && !colours.take_reached());
        // Nor does a key there wait for it.
        let mut fresh = Colouring::new();
        assert_eq!(fresh.mark_before(&doc, end), None);
        assert!(fresh.read <= (FRAME_BYTES + 2 * MARK_BYTES) as u64);
        // What has been read is right meanwhile.
        assert_eq!(view(&mut colours, &doc, 1000, 3), sure[1000..1003]);
        // The ticks read on, and say once that they have got there.
        let mut ticks = 0;
        while !colours.take_reached() {
            colours.catch_up(&doc, SLICE_BYTES);
            ticks += 1;
            assert!(ticks < 20, "{ticks} ticks");
        }
        assert!(!colours.owed() && !colours.take_reached());
        assert_eq!(view(&mut colours, &doc, end, 5), sure[end..end + 5]);
        assert!(colours.mark_before(&doc, end).is_some());

        // After an edit far up, a view far down goes by what was noted
        // there before, which is nearly always still right, and is
        // owed the answer.
        while colours.catch_up(&doc, usize::MAX) {}
        let mut doc = doc;
        doc.replace(0..2, "//");
        let (now, _) = from_scratch(Lang::Rust, &doc.text.to_string());
        assert_ne!(now[end..end + 5], sure[end..end + 5]);
        assert_eq!(view(&mut colours, &doc, end, 5), sure[end..end + 5]);
        assert!(colours.owed());
        for _ in 0..20 {
            colours.catch_up(&doc, SLICE_BYTES);
        }
        assert!(colours.take_reached() && !colours.take_reached());
        assert_eq!(view(&mut colours, &doc, end, 5), now[end..end + 5]);
    }

    /// Not part of the normal run:
    ///   cargo test --offline --release -- --ignored --nocapture big_file_colouring
    #[test]
    #[ignore = "timing run on a 300 MB text"]
    fn big_file_colouring() {
        use std::time::{Duration, Instant};
        let text = rust_text(300 * 1024 * 1024 / 190);
        let mut doc = doc("big.rs", &text);
        let (bytes, lines) = (doc.text.len(), doc.text.line_count());
        println!("{} MB of Rust, {lines} lines", bytes >> 20);
        drop(text);
        let rows = 60;
        let out = std::cell::RefCell::new(Painted::default());
        let key = |colours: &mut Colouring, doc: &Document, top: usize| {
            let (t, was) = (Instant::now(), colours.read);
            colours.paint(doc, top, rows, &[], &mut out.borrow_mut());
            (t.elapsed(), colours.read - was)
        };

        // The slices of the background work until the reading has got
        // to a view that was drawn without it.
        let arrive = |colours: &mut Colouring, doc: &Document| {
            let (t, was) = (Instant::now(), colours.read);
            while !colours.take_reached() {
                if !colours.catch_up(doc, SLICE_BYTES) {
                    assert!(colours.take_reached());
                    break;
                }
            }
            (t.elapsed(), colours.read - was)
        };
        let frame_most = (FRAME_BYTES + 2 * MARK_BYTES) as u64;

        // A window that opens in the middle: the frame reads its share
        // and is drawn plain, and everything above is read after it.
        let mut colours = Colouring::new();
        let middle = lines / 2;
        let (took, read) = key(&mut colours, &doc, middle);
        println!(
            "first view, at line {middle}: {took:.1?}, {} KB read, drawn plain",
            read >> 10
        );
        assert!(read <= frame_most && out.borrow().spans.is_empty());
        let (took, read) = arrive(&mut colours, &doc);
        println!(
            "the reading gets there: {took:.0?} for {} MB, {:.0} MB/s",
            read >> 20,
            read as f64 / 1e6 / took.as_secs_f64()
        );
        let (took, read) = key(&mut colours, &doc, middle);
        assert!(!out.borrow().spans.is_empty());
        println!("the same view again: {took:.1?}, {read} bytes read");

        // Typing there, a key and a view of the window at a time.
        let mut worst = Duration::ZERO;
        let (t, was) = (Instant::now(), colours.read);
        let keys = 2000;
        for n in 0..keys {
            let at = doc.text.line_to_byte(middle + 9 + (n / 50) * 10) + n % 50;
            doc.replace(at..at, "x");
            let (took, _) = key(&mut colours, &doc, middle);
            worst = worst.max(took);
        }
        println!(
            "typing {keys} keys in view, each followed by a view: {:.1?} a key, slowest {worst:.1?}, {} bytes read a key",
            t.elapsed() / keys as u32,
            (colours.read - was) / keys as u64
        );
        // The rest of the text, in the background.
        let (t, was) = (Instant::now(), colours.read);
        let (mut slices, mut longest) = (0, Duration::ZERO);
        loop {
            let slice = Instant::now();
            let more = colours.catch_up(&doc, SLICE_BYTES);
            longest = longest.max(slice.elapsed());
            slices += 1;
            if !more {
                break;
            }
        }
        println!(
            "the rest in the background: {:.0?} for {} MB in {slices} slices, the longest {longest:.1?}",
            t.elapsed(),
            (colours.read - was) >> 20
        );
        println!(
            "{} marks, {:.1} MB",
            colours.marks.len(),
            (colours.marks.len() * size_of::<Mark>()) as f64 / 1e6
        );

        // Typing with marks all the way down.
        let (t, was) = (Instant::now(), colours.read);
        for n in 0..keys {
            let at = doc.text.line_to_byte(middle + 9 + (n / 50) * 10) + n % 50;
            doc.replace(at..at, "y");
            key(&mut colours, &doc, middle);
            colours.catch_up(&doc, SLICE_BYTES);
        }
        let per_key = t.elapsed() / keys as u32;
        println!(
            "typing {keys} keys again, view and background work: {per_key:.1?} a key, {} bytes read a key",
            (colours.read - was) / keys as u64
        );
        assert!(per_key.as_micros() < 1000 && !colours.pending());

        let t = Instant::now();
        for n in 0..keys {
            let at = doc.text.line_to_byte(middle + 9 + (n / 50) * 10);
            doc.replace(at..at, "\n");
            key(&mut colours, &doc, middle);
            colours.catch_up(&doc, SLICE_BYTES);
        }
        println!(
            "the same with Enter, which moves every mark below: {:.1?} a key",
            t.elapsed() / keys as u32
        );

        // A comment opened at the top of the text, seen from the top,
        // and closed again before the news of it got far.
        doc.replace(0..0, "/* ");
        let (took, read) = key(&mut colours, &doc, 0);
        println!("opening a comment on line 1, view at the top: {took:.1?}, {read} bytes read");
        assert_eq!(out.borrow().row(0).len(), 1);
        doc.replace(0..3, "");
        let (took, read) = key(&mut colours, &doc, lines - 100);
        println!("closing it again and jumping to the end: {took:.1?}, {read} bytes read");
        assert!(out.borrow().row(0).len() > 1 && read < 20_000);
        // Opened and looked at from the far end: now every line between
        // has changed, and all of it is to be read again. The frame
        // reads its share of that, which is the most a single key can
        // cost, and has the colours of before; the rest follows.
        doc.replace(0..0, "/* ");
        let (took, read) = key(&mut colours, &doc, lines - 100);
        println!(
            "opening it and jumping to the end: {took:.1?}, {} KB read, the colours of before",
            read >> 10
        );
        assert!(read <= frame_most && out.borrow().row(0).len() > 1);
        let (took, read) = arrive(&mut colours, &doc);
        println!("the reading gets there: {took:.1?} for {} MB", read >> 20);
        key(&mut colours, &doc, lines - 100);
        assert_eq!(out.borrow().row(0).len(), 1);
        doc.replace(0..3, "");
        let (took, read) = key(&mut colours, &doc, lines - 100);
        println!(
            "closing it with the view at the end: {took:.1?}, {} KB read, still a comment",
            read >> 10
        );
        assert!(read <= frame_most && out.borrow().row(0).len() == 1);
        let (took, read) = arrive(&mut colours, &doc);
        println!("the reading gets there: {took:.1?} for {} MB", read >> 20);
        key(&mut colours, &doc, lines - 100);
        assert!(out.borrow().row(0).len() > 1);

        // Undo and redo swap the whole text.
        let (old, version) = (doc.text.clone(), doc.version());
        let at = doc.text.line_to_byte(middle + 5);
        doc.replace(at..at, "let pasted = \"text\";\n".repeat(200).as_str());
        key(&mut colours, &doc, middle);
        let t = Instant::now();
        doc.restore(old, doc.line_ends(), version);
        let (_, read) = key(&mut colours, &doc, middle);
        println!(
            "undo of a paste of 200 lines, and the view after it: {:.1?}, {read} bytes read",
            t.elapsed()
        );
        assert!(read < 20_000);
    }
}
