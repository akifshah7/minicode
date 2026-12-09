//! One document together with its cursors and scroll position, and every
//! command that moves the cursors or changes the text.
//!
//! Positions are byte offsets into the text. Columns are screen cells: a tab
//! runs to the next tab stop and every other character takes one cell.
//!
//! All commands work on a list of selections, kept sorted and never
//! overlapping or touching, so several cursors behave like one cursor
//! applied in several places.
//!
//! A window split in two panes shows the text twice. The cursors and the
//! scroll position here are then those of the pane that has the keys; those
//! of the other pane wait in `pane.rs`.

mod assist;
mod pane;
pub use pane::Put;

pub use assist::Pair;

use crate::colour::Colouring;
use crate::document::{Document, Grown, LineEnds};
use crate::find::{self, Search};
use crate::folder::Line as Hit;
use crate::rope::{Builder, Rope};
use std::collections::VecDeque;
use std::ops::Range;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Selection {
    /// The end that stays put while the selection is extended.
    pub anchor: usize,
    /// The end where the cursor is.
    pub head: usize,
    /// The column the cursor is trying to keep while moving up and down
    /// through shorter lines.
    pub goal: Option<usize>,
}

impl Selection {
    pub fn caret(at: usize) -> Selection {
        Selection {
            anchor: at,
            head: at,
            goal: None,
        }
    }

    pub fn new(anchor: usize, head: usize) -> Selection {
        Selection {
            anchor,
            head,
            goal: None,
        }
    }

    pub fn start(&self) -> usize {
        self.anchor.min(self.head)
    }

    pub fn end(&self) -> usize {
        self.anchor.max(self.head)
    }

    pub fn is_empty(&self) -> bool {
        self.anchor == self.head
    }

    pub fn range(&self) -> Range<usize> {
        self.start()..self.end()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Motion {
    Left,
    Right,
    Up,
    Down,
    WordLeft,
    WordRight,
    Home,
    End,
    DocStart,
    DocEnd,
    PageUp,
    PageDown,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Class {
    Space,
    Word,
    Punct,
    Break,
}

fn class(c: char) -> Class {
    if c == '\n' {
        Class::Break
    } else if c.is_whitespace() {
        Class::Space
    } else if c.is_alphanumeric() || c == '_' {
        Class::Word
    } else {
        Class::Punct
    }
}

/// Lines longer than this are not measured exactly when working out how far
/// the view can scroll sideways; their byte length stands in for their width.
const MEASURE_LIMIT: usize = 16 * 1024;

/// Columns kept in view on either side of the cursor when the view has to
/// move sideways, so that what comes next on the line can be seen.
const SIDE_MARGIN: usize = 4;

/// Where a view of a text was left: the cursor and the scroll position in
/// lines and columns, both from 0, rather than as places in the text, so
/// that they still mean something if the file has changed by the time they
/// are put back.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Place {
    /// The end of the selection that stays put, as (line, column).
    pub anchor: (usize, usize),
    /// The end where the cursor is. Equal to `anchor` for a bare cursor.
    pub head: (usize, usize),
    /// First line shown.
    pub top: usize,
    /// First column shown.
    pub left: usize,
}

/// How a `Place` went back onto a text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fit {
    /// The cursor is where it was.
    Exact,
    /// The cursor's line or column is no longer there; it is as near as
    /// the text allows.
    CursorMoved,
    /// The cursor is where it was, but the first line shown is no longer
    /// there.
    ViewMoved,
}

/// What an edit was, which decides whether it goes into the undo step
/// before it or starts a new one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum EditKind {
    /// Characters typed at the cursor.
    Typing,
    /// Backspace over one character that is not a line break.
    Backspace,
    /// Delete over one character that is not a line break.
    Delete,
    /// Anything else: always a step of its own.
    Other,
}

/// What a Ctrl+D came to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Next {
    /// The cursors took their words.
    Words,
    /// Another place with the selected text got a selection.
    Added,
    /// Nothing was selected, and no cursor is at a word.
    NoWord,
    /// The selected text is in no other place.
    Nowhere,
    /// It is, but only where it runs into a selection or touches one.
    Blocked,
}

/// One step of undo: what a single Ctrl+Z takes back. The step is kept as
/// the whole text from before it, which costs little because a copy of a
/// rope shares everything that did not change.
struct Step {
    kind: EditKind,
    before_text: Rope,
    /// How its line breaks were written in the file, and the same for
    /// `after_text`, held when that is.
    before_ends: LineEnds,
    after_ends: Option<LineEnds>,
    before_version: u64,
    before_sels: Vec<Selection>,
    before_main: usize,
    /// The closing brackets that could be typed over before the step
    /// (see `Editor::pairs`), and after it. They go back with the text,
    /// so that a block opened, undone and opened again is still closed
    /// once.
    before_pairs: Vec<(usize, usize)>,
    after_pairs: Vec<(usize, usize)>,
    /// The text after the step, held only while the step is undone and
    /// waiting to be redone. Otherwise it is the text that came next.
    after_text: Option<Rope>,
    after_version: u64,
    after_sels: Vec<Selection>,
    after_main: usize,
    /// What the step did to the text, one change after the other, and
    /// both panes of a split window as they were before the step and
    /// after it: by these the pane without the keys goes back over the
    /// step with the text, and forth again; see `pane.rs`.
    log: Vec<pane::Change>,
    before_panes: Option<Box<[pane::View; 2]>>,
    after_panes: Option<Box<[pane::View; 2]>>,
    /// The first line and the first column shown, in the pane that had
    /// the keys, before the step and after it: undo and redo put the
    /// view back there, so that what was in view is in view again.
    before_scroll: (usize, usize),
    after_scroll: (usize, usize),
    /// When the last edit in the step was made, on the editor's clock.
    at_ms: u64,
}

/// One replacement of a stretch of the text, as an editing command asks
/// for it.
struct Edit {
    range: Range<usize>,
    text: String,
    /// How many bytes before the end of `text` the cursor is left; 0 for
    /// after all of it.
    back: usize,
}

impl Edit {
    fn new(range: Range<usize>, text: String) -> Edit {
        Edit {
            range,
            text,
            back: 0,
        }
    }
}

/// How many steps can be taken back. Past this the oldest is forgotten.
pub const UNDO_LIMIT: usize = 10_000;

/// A run of typing, of Backspaces or of Deletes is one step of undo until
/// this long passes between two keys of it.
pub const UNDO_PAUSE_MS: u64 = 1000;

pub struct Editor {
    pub doc: Document,
    /// The syntax colours of `doc`, which follow its text by themselves.
    pub colours: Colouring,
    /// Where the text of the find bar occurs in `doc`, while the bar is
    /// open and this tab is in front; it follows the text by itself too.
    pub found: Search,
    /// Sorted by position, and no two overlap or touch. There is always at
    /// least one.
    pub sels: Vec<Selection>,
    /// Which of `sels` the view follows: the one that was placed last.
    /// Commands that give every selection a new place, in order, leave
    /// it alone; past the end of `sels` it means the last of them.
    main: usize,
    /// The selections Ctrl+D left when it began with a word taken at a
    /// cursor, and the number of the text they are in. While they are
    /// still the selections there are, Ctrl+D looks for whole words.
    words: Option<(u64, Vec<Selection>)>,
    /// First line shown.
    pub top: usize,
    /// First column shown.
    pub left: usize,
    /// Lines and columns that fit fully in the view; set by whoever draws it.
    pub rows: usize,
    pub cols: usize,
    /// Width in columns of the widest line seen so far, which is how far the
    /// view scrolls sideways.
    pub widest: usize,
    pub tab_width: usize,
    /// The time in milliseconds, from any fixed start; set by whoever
    /// passes the input on. Only pauses in editing are read from it.
    pub now_ms: u64,
    /// The steps that can be undone, oldest first.
    undo: VecDeque<Step>,
    /// The steps that were undone and can be redone, the next one last.
    redo: Vec<Step>,
    /// Nothing more goes into the last undo step: a cursor was moved,
    /// something was selected, or something else came between it and
    /// whatever is edited next.
    sealed: bool,
    /// The closing brackets and quotes that were put in for the user and
    /// can still be typed over, each with the opening one it belongs to,
    /// as places in the text. One stays here while a cursor is between
    /// the two; see `assist.rs`.
    pairs: Vec<(usize, usize)>,
    /// The bracket pair last found at the cursor, with the text, the
    /// cursor and the language it was found for.
    shown_pair: Option<(assist::PairKey, Option<Pair>)>,
    /// The cursors and the scroll position of the other pane, once a
    /// split window has shown this text in both; see `pane.rs`.
    other: Option<pane::View>,
    /// Which pane the cursors and the scroll position above are those
    /// of: 0 the left one, 1 the right one.
    pane: usize,
    /// What the editing command that is being carried out has done to
    /// the text so far, for its step of undo.
    log: Vec<pane::Change>,
    /// An editing command was asked for and not carried out, because
    /// the file is still being read. Whoever shows messages takes it.
    pub refused: bool,
    /// Where the cursor is to go when the file has been read that far.
    pub later: Option<Later>,
}

/// A place in a file that is still being read, asked for before the
/// text has got there.
#[derive(Clone, Debug)]
pub enum Later {
    /// Where a view of the text was left.
    Place(Place),
    /// The start of a line, counted from 0, and the number as it was
    /// typed.
    Line(usize, String),
    /// A line that the search of the folder found a hit in.
    Hit(Box<Hit>),
}

impl Later {
    /// Whether `text`, the start of the file, has all that this is
    /// about, with a view of `rows` lines around it.
    fn within(&self, text: &Rope, rows: usize) -> bool {
        // The last line may be the start of a longer one.
        let last = text.line_count() - 1;
        match self {
            Later::Place(place) => place.anchor.0.max(place.head.0).max(place.top) + rows < last,
            Later::Line(line, _) => line + rows < last,
            Later::Hit(hit) => hit.number + rows < last,
        }
    }
}

impl Editor {
    pub fn new(doc: Document) -> Editor {
        Editor {
            doc,
            colours: Colouring::new(),
            found: Search::new(),
            sels: vec![Selection::caret(0)],
            main: 0,
            words: None,
            top: 0,
            left: 0,
            rows: 1,
            cols: 1,
            widest: 0,
            tab_width: 4,
            now_ms: 0,
            undo: VecDeque::new(),
            redo: Vec::new(),
            sealed: false,
            pairs: Vec::new(),
            shown_pair: None,
            other: None,
            pane: 0,
            log: Vec::new(),
            refused: false,
            later: None,
        }
    }

    /// Takes what has been read of the file since the last call (see
    /// `Document::take_loaded`). Text that came at the end leaves every
    /// cursor where it is. A text that is another from its start keeps
    /// the cursor and the view on their lines.
    pub fn take_loaded(&mut self, wait: std::time::Duration) -> Grown {
        if !self.doc.is_loading() {
            return Grown::Nothing;
        }
        let place = self.place();
        let grown = self.doc.take_loaded(wait);
        if let Grown::Changed(_) = grown {
            self.sels = vec![Selection::caret(0)];
            self.main = 0;
            self.pairs.clear();
            self.other = None;
            self.restore_place(&place);
        }
        grown
    }

    /// What is wanted of the text once it has been read that far, if
    /// that is now: all of it has been read, or enough to show the place.
    pub fn take_later(&mut self) -> Option<Later> {
        let ready = !self.doc.is_loading()
            || self
                .later
                .as_ref()
                .is_some_and(|later| later.within(&self.doc.text, self.rows));
        self.later.take_if(|_| ready)
    }

    fn text(&self) -> &Rope {
        &self.doc.text
    }

    /// The selection whose cursor the view follows: the only one, or of
    /// several the one that was placed last.
    pub fn cursor(&self) -> Selection {
        self.sels[self.main.min(self.sels.len() - 1)]
    }

    // ---- positions -------------------------------------------------------

    /// Cells taken by `ch` when it starts at column `col`.
    pub fn cells(&self, ch: char, col: usize) -> usize {
        if ch == '\t' {
            self.tab_width - col % self.tab_width
        } else {
            1
        }
    }

    pub fn col_of(&self, at: usize) -> usize {
        let text = self.text();
        let start = text.line_to_byte(text.byte_to_line(at));
        let mut col = 0;
        for chunk in text.chunks(start..at) {
            for ch in chunk.chars() {
                col += self.cells(ch, col);
            }
        }
        col
    }

    pub fn line_col(&self, at: usize) -> (usize, usize) {
        (self.text().byte_to_line(at), self.col_of(at))
    }

    /// The position on `line` nearest to column `col`; the end of the line
    /// when it is shorter than that.
    pub fn offset_at(&self, line: usize, col: usize) -> usize {
        self.offset_in_line(line, col, 1, true)
    }

    /// The position on `line` nearest to a point `x` units from the start of
    /// the line, where a column is `unit` units wide (pixels, for the mouse):
    /// before a character when the point is on its left half, after it on
    /// its right half, however wide the character is.
    pub fn offset_near(&self, line: usize, x: usize, unit: usize) -> usize {
        self.offset_in_line(line, x, unit.max(1), true)
    }

    /// The position of the character drawn at column `col` of `line`; the
    /// end of the line when it is shorter than that.
    pub fn offset_of_cell(&self, line: usize, col: usize) -> usize {
        self.offset_in_line(line, col, 1, false)
    }

    /// `x` is measured in units of which `unit` make one column.
    fn offset_in_line(&self, line: usize, x: usize, unit: usize, nearest: bool) -> usize {
        let range = self.text().line_range(line);
        let mut at = range.start;
        let mut cur = 0;
        for chunk in self.text().chunks(range.clone()) {
            for ch in chunk.chars() {
                let width = self.cells(ch, cur);
                if (cur + width) * unit > x {
                    // Nearest means the nearer side of the character, which
                    // for a tab can be several columns away.
                    let after = nearest && (x - cur * unit) * 2 >= width * unit;
                    return if after { at + ch.len_utf8() } else { at };
                }
                cur += width;
                at += ch.len_utf8();
            }
        }
        range.end
    }

    /// Width of `line` in columns. Very long lines are estimated.
    pub fn line_width(&self, line: usize) -> usize {
        let range = self.text().line_range(line);
        if range.len() > MEASURE_LIMIT {
            return range.len();
        }
        let mut col = 0;
        for chunk in self.text().chunks(range) {
            for ch in chunk.chars() {
                col += self.cells(ch, col);
            }
        }
        col
    }

    /// Width in columns of the widest line of the whole text, each line
    /// counted as `line_width` counts it, in one pass.
    fn widest_line(&self) -> usize {
        let (mut widest, mut col, mut bytes) = (0, 0, 0);
        let mut end_line = |col: usize, bytes: usize| {
            widest = widest.max(if bytes > MEASURE_LIMIT { bytes } else { col });
        };
        for chunk in self.text().chunks(0..self.text().len()) {
            for ch in chunk.chars() {
                if ch == '\n' {
                    end_line(col, bytes);
                    (col, bytes) = (0, 0);
                } else {
                    col += self.cells(ch, col);
                    bytes += ch.len_utf8();
                }
            }
        }
        end_line(col, bytes);
        widest
    }

    fn next(&self, at: usize) -> usize {
        self.text().char_at(at).map_or(at, |c| at + c.len_utf8())
    }

    fn prev(&self, at: usize) -> usize {
        self.text()
            .char_before(at)
            .map_or(at, |c| at - c.len_utf8())
    }

    fn line_start(&self, at: usize) -> usize {
        self.text().line_to_byte(self.text().byte_to_line(at))
    }

    fn line_end(&self, at: usize) -> usize {
        self.text().line_range(self.text().byte_to_line(at)).end
    }

    /// Home goes to the first character that is not indentation, and from
    /// there to the very start of the line.
    fn home(&self, at: usize) -> usize {
        let start = self.line_start(at);
        let mut first = start;
        while let Some(' ' | '\t') = self.text().char_at(first) {
            first += 1;
        }
        if at == first { start } else { first }
    }

    /// Start of the next word: past the rest of this one and the spaces after it.
    fn word_right(&self, at: usize) -> usize {
        let text = self.text();
        let mut at = at;
        let Some(first) = text.char_at(at) else {
            return at;
        };
        let kind = class(first);
        if kind == Class::Break {
            at += 1;
        } else {
            while let Some(c) = text.char_at(at).filter(|&c| class(c) == kind) {
                at += c.len_utf8();
            }
        }
        while let Some(c) = text.char_at(at).filter(|&c| class(c) == Class::Space) {
            at += c.len_utf8();
        }
        at
    }

    /// Start of the word before the cursor; from the start of a line, the end
    /// of the line above.
    fn word_left(&self, at: usize) -> usize {
        let text = self.text();
        let mut at = at;
        if text.char_before(at) == Some('\n') {
            return at - 1;
        }
        while let Some(c) = text.char_before(at).filter(|&c| class(c) == Class::Space) {
            at -= c.len_utf8();
        }
        let Some(kind) = text
            .char_before(at)
            .map(class)
            .filter(|&k| k != Class::Break)
        else {
            return at;
        };
        while let Some(c) = text.char_before(at).filter(|&c| class(c) == kind) {
            at -= c.len_utf8();
        }
        at
    }

    /// The word (or run of spaces or punctuation) at `at`.
    pub fn word_range(&self, at: usize) -> Range<usize> {
        let text = self.text();
        let here = text.char_at(at).map(class).filter(|&k| k != Class::Break);
        let before = text
            .char_before(at)
            .map(class)
            .filter(|&k| k != Class::Break);
        let Some(kind) = here.or(before) else {
            return at..at;
        };
        let (mut start, mut end) = (at, at);
        while let Some(c) = text.char_before(start).filter(|&c| class(c) == kind) {
            start -= c.len_utf8();
        }
        while let Some(c) = text.char_at(end).filter(|&c| class(c) == kind) {
            end += c.len_utf8();
        }
        start..end
    }

    /// The whole line holding `at`, including its line break.
    pub fn line_span(&self, at: usize) -> Range<usize> {
        let line = self.text().byte_to_line(at);
        self.text().line_to_byte(line)..self.text().line_to_byte(line + 1)
    }

    // ---- moving and selecting ---------------------------------------------

    /// Where `sel`'s cursor lands `lines` lines up (negative) or down, at
    /// the column it is trying to keep. A move that would leave the text
    /// stops on the first or last line; from there it goes to the very start
    /// or end.
    fn vertical(&self, sel: &Selection, lines: isize) -> (usize, Option<usize>) {
        let text = self.text();
        let goal = sel.goal.unwrap_or_else(|| self.col_of(sel.head));
        let line = text.byte_to_line(sel.head);
        let last = text.line_count() - 1;
        let at = if lines < 0 && line == 0 {
            0
        } else if lines > 0 && line == last {
            text.len()
        } else {
            let target = (line as isize + lines).clamp(0, last as isize);
            self.offset_at(target as usize, goal)
        };
        (at, Some(goal))
    }

    /// Moves every cursor; with `extend` the anchors stay, growing or
    /// shrinking the selections.
    pub fn move_cursors(&mut self, motion: Motion, extend: bool) {
        self.sealed = true;
        let page = self.rows.max(2) as isize - 1;
        let mut sels = self.sels.clone();
        for sel in &mut sels {
            let collapse = !extend && !sel.is_empty();
            let (head, goal) = match motion {
                Motion::Left if collapse => (sel.start(), None),
                Motion::Right if collapse => (sel.end(), None),
                Motion::Left => (self.prev(sel.head), None),
                Motion::Right => (self.next(sel.head), None),
                Motion::Up => self.vertical(sel, -1),
                Motion::Down => self.vertical(sel, 1),
                Motion::PageUp => self.vertical(sel, -page),
                Motion::PageDown => self.vertical(sel, page),
                Motion::WordLeft => (self.word_left(sel.head), None),
                Motion::WordRight => (self.word_right(sel.head), None),
                Motion::Home => (self.home(sel.head), None),
                Motion::End => (self.line_end(sel.head), None),
                Motion::DocStart => (0, None),
                Motion::DocEnd => (self.text().len(), None),
            };
            sel.head = head;
            sel.goal = goal;
            if !extend {
                sel.anchor = head;
            }
        }
        self.sels = sels;
        self.normalize();
        self.keep_pairs();
        match motion {
            Motion::PageUp => self.scroll_by(-page, 0),
            Motion::PageDown => self.scroll_by(page, 0),
            _ => {}
        }
        self.reveal_cursor();
    }

    /// Replaces all selections with one.
    pub fn select(&mut self, anchor: usize, head: usize) {
        self.sealed = true;
        self.sels = vec![Selection::new(anchor, head)];
        self.main = 0;
        self.keep_pairs();
    }

    /// Puts one more selection beside `kept`, which are selections of
    /// this text: what a Ctrl+click does with those that were there, and
    /// a drag begun with one does again at every move. The new one is
    /// the one the view follows; where it meets one of `kept` the two
    /// become one.
    pub fn select_beside(&mut self, kept: &[Selection], anchor: usize, head: usize) {
        self.sealed = true;
        self.sels = kept.to_vec();
        self.sels.push(Selection::new(anchor, head));
        self.main = self.sels.len() - 1;
        self.normalize();
        self.keep_pairs();
    }

    /// Ctrl+D. With something selected, the next place where that text
    /// is gets a selection too, and the view goes to it: the first after
    /// the selection the view follows, and round the end of the text the
    /// first before it. A place that runs into a selection or touches
    /// one is passed over, since the two would become one; so `aa`
    /// selected at the start of `aaaaa` is followed by the `aa` at its
    /// end, and in `aaaa` by nothing. With nothing selected, every cursor
    /// takes the word it is in or next to, and from then on, for as long
    /// as nothing else changes what is selected, only places where the
    /// text stands as a word of its own are taken.
    pub fn select_next(&mut self) -> Next {
        self.sealed = true;
        let main = self.cursor();
        if main.is_empty() {
            let mut any = false;
            for index in 0..self.sels.len() {
                let sel = self.sels[index];
                // The word after the cursor, or else the one before it.
                let text = self.text();
                let inside = if text.char_at(sel.head).is_some_and(find::is_word) {
                    sel.head
                } else if text.char_before(sel.head).is_some_and(find::is_word) {
                    self.prev(sel.head)
                } else {
                    continue;
                };
                if sel.is_empty() {
                    let word = self.word_range(inside);
                    self.sels[index] = Selection::new(word.start, word.end);
                    any = true;
                }
            }
            if !any {
                return Next::NoWord;
            }
            self.normalize();
            self.keep_pairs();
            self.words = Some((self.doc.version(), self.sels.clone()));
            return Next::Words;
        }
        let words = self.words.take();
        let word =
            words.is_some_and(|(version, sels)| version == self.doc.version() && sels == self.sels);
        let what = self.text().slice(main.range());
        let mut blocked = false;
        // Where the place may start: after the start of the selection,
        // then before it.
        for (mut from, to) in [(main.start() + 1, self.text().len()), (0, main.start())] {
            while let Some(at) = find::first_from(self.text(), &what, word, from, to) {
                let hit = at..at + what.len();
                let in_the_way = self
                    .sels
                    .iter()
                    .find(|sel| hit.start <= sel.end() && sel.start() <= hit.end);
                if let Some(sel) = in_the_way {
                    // One that is selected already says nothing about
                    // the place after its first byte; one that runs
                    // into a selection settles the answer, and nothing
                    // up to the end of that selection can change it.
                    blocked |= sel.range() != hit;
                    from = if blocked { sel.end() + 1 } else { at + 1 };
                    continue;
                }
                let (anchor, head) = if main.head >= main.anchor {
                    (hit.start, hit.end)
                } else {
                    (hit.end, hit.start)
                };
                self.select_beside(&self.sels.clone(), anchor, head);
                self.bring_into_view(hit);
                if word {
                    self.words = Some((self.doc.version(), self.sels.clone()));
                }
                return Next::Added;
            }
        }
        if word {
            self.words = Some((self.doc.version(), self.sels.clone()));
        }
        if blocked {
            Next::Blocked
        } else {
            Next::Nowhere
        }
    }

    /// Ctrl+Alt+Down and Ctrl+Alt+Up: every cursor gets another on the
    /// line below it, or above it, in the column it is in. On a line
    /// that does not reach that column the new one is at the end of the
    /// line and keeps the column, as a cursor moved there with Down
    /// does, so that the one after it, on a longer line, is in the
    /// column again. A cursor on the last line gets none below it, and
    /// one on the first line none above: there is no line for it. The
    /// view goes to the lowest of the new ones, or upwards the highest,
    /// also where that one came to a place that had a cursor. False
    /// when no cursor was added.
    pub fn add_cursors(&mut self, down: bool) -> bool {
        self.sealed = true;
        let last = self.text().line_count() - 1;
        let count = self.sels.len();
        let mut added = Vec::with_capacity(count);
        for sel in &self.sels {
            let line = self.text().byte_to_line(sel.head);
            if line == if down { last } else { 0 } {
                continue;
            }
            let goal = sel.goal.unwrap_or_else(|| self.col_of(sel.head));
            let at = self.offset_at(if down { line + 1 } else { line - 1 }, goal);
            added.push(Selection {
                anchor: at,
                head: at,
                goal: Some(goal),
            });
        }
        if !added.is_empty() {
            self.main = count + if down { added.len() - 1 } else { 0 };
        }
        self.sels.extend(added);
        // One that came to a place that has a cursor is one with it.
        self.normalize();
        self.keep_pairs();
        self.reveal_cursor();
        self.sels.len() > count
    }

    /// Leaves one selection of several: the one the view follows, as it
    /// is.
    pub fn keep_one(&mut self) {
        self.sealed = true;
        self.sels = vec![self.cursor()];
        self.main = 0;
        self.keep_pairs();
    }

    /// Selects `range` and shows it, as the find bar does with a hit.
    pub fn show(&mut self, range: Range<usize>) {
        self.select(range.start, range.end);
        self.bring_into_view(range);
    }

    /// Shows `range`, which the selection the view follows has just
    /// been given. A line that is in view stays where it is; one that is
    /// not is put in the middle of the view, with the lines around it.
    /// Sideways the view follows the end of the range as it follows any
    /// cursor, and then goes back as far as it takes to show where the
    /// range starts.
    fn bring_into_view(&mut self, range: Range<usize>) {
        let line = self.text().byte_to_line(range.end);
        let rows = self.rows.max(1);
        if line < self.top || line >= self.top + rows {
            self.scroll_to(line.saturating_sub(rows / 2), self.left);
        }
        self.reveal_cursor();
        let col = self.col_of(range.start);
        if col < self.left {
            let margin = SIDE_MARGIN.min((self.cols.max(1) - 1) / 2);
            self.left = col.saturating_sub(margin);
        }
    }

    /// Replaces `range` with `text` and leaves the cursor after it, as
    /// one step of undo: what the find bar does with a hit.
    pub fn replace(&mut self, range: Range<usize>, text: &str) {
        self.select(range.start, range.end);
        self.insert(text);
        self.sealed = true;
    }

    /// Puts `text` in place of the whole text, with the cursor at
    /// `caret`, as one step of undo: what replacing every hit comes to,
    /// however many they were. `puts` is where `text` differs from the
    /// text there is: every stretch that is replaced, in order.
    pub fn replace_text(&mut self, text: Rope, caret: usize, puts: Vec<Put>) {
        self.record(EditKind::Other, |ed| {
            let caret = caret.min(text.len());
            ed.change_whole(text, vec![pane::Change::Puts(puts)]);
            ed.pairs.clear();
            ed.sels = vec![Selection::caret(caret)];
            ed.main = 0;
            ed.reveal_cursor();
        });
        self.sealed = true;
    }

    pub fn select_all(&mut self) {
        self.sealed = true;
        self.select(0, self.text().len());
    }

    /// Drops the selections, leaving each cursor where it is.
    pub fn collapse(&mut self) {
        self.sealed = true;
        for sel in &mut self.sels {
            sel.anchor = sel.head;
        }
        self.normalize();
        self.keep_pairs();
    }

    /// Restores the order after cursors have moved, and makes one of
    /// selections that overlap or touch.
    /// The selection the view follows is still the same one afterwards,
    /// or the one it became part of.
    fn normalize(&mut self) {
        normalize(&mut self.sels, &mut self.main);
    }
}

/// What `Editor::normalize` does, for the selections of either pane:
/// `main` is which of them the view follows.
fn normalize(sels: &mut Vec<Selection>, main: &mut usize) {
    let followed = sels[(*main).min(sels.len() - 1)];
    let mut main_at = None;
    sels.sort_by_key(|s| (s.start(), s.end()));
    let mut out: Vec<Selection> = Vec::with_capacity(sels.len());
    for sel in sels.drain(..) {
        let found = main_at.is_none() && sel == followed;
        match out.last_mut() {
            // Two cursors in one place: the one that was there
            // stays, with the column it is keeping.
            Some(last) if last.is_empty() && sel.is_empty() && last.head == sel.head => {}
            // Two that only touch are one as well: they would be
            // drawn as one block.
            Some(last) if sel.start() <= last.end() => {
                let (start, end) = (last.start(), last.end().max(sel.end()));
                let forward = last.head >= last.anchor && sel.head >= sel.anchor;
                *last = if forward {
                    Selection::new(start, end)
                } else {
                    Selection::new(end, start)
                };
            }
            _ => out.push(sel),
        }
        if found {
            main_at = Some(out.len() - 1);
        }
    }
    *sels = out;
    *main = main_at.unwrap_or(0);
}

impl Editor {
    // ---- undo and redo ----------------------------------------------------

    /// Whether an edit of `kind` goes into the undo step before it rather
    /// than starting a step of its own.
    ///
    /// It does when all of this holds: the edit is typing, a Backspace or
    /// a Delete, and the step before is of the same kind; nothing came in
    /// between that moved a cursor or selected something (even if the
    /// cursor ended up where it was), nor an undo, a redo, a save or a
    /// change of tab; and less than `UNDO_PAUSE_MS` passed since the last
    /// edit of that step.
    fn continues(&self, kind: EditKind) -> bool {
        let Some(last) = self.undo.back() else {
            return false;
        };
        kind != EditKind::Other
            && kind == last.kind
            && !self.sealed
            && last.after_version == self.doc.version()
            && last.after_sels == self.sels
            && !self.doc.is_as_saved()
            && self.now_ms.saturating_sub(last.at_ms) < UNDO_PAUSE_MS
    }

    /// Carries out `change`, which is all of one editing command, and
    /// notes it for undo: in the step before it if it continues that one,
    /// and otherwise as a new step, after which nothing is left to redo.
    fn record(&mut self, kind: EditKind, change: impl FnOnce(&mut Editor)) {
        debug_assert!(self.log.is_empty());
        if self.doc.is_loading() {
            // The text is the start of a file that is still being read.
            self.refused = true;
            return;
        }
        if self.continues(kind) {
            change(self);
            let (version, sels, now) = (self.doc.version(), self.sels.clone(), self.now_ms);
            let pairs = self.pairs.clone();
            let main = self.main;
            let (log, panes) = (std::mem::take(&mut self.log), self.views());
            if let Some(last) = self.undo.back_mut() {
                pane::join(&mut last.log, log);
                last.log.shrink_to_fit();
                last.after_panes = panes;
                last.after_scroll = (self.top, self.left);
                last.after_version = version;
                last.after_sels = sels;
                last.after_main = main;
                last.after_pairs = pairs;
                last.at_ms = now;
            }
            return;
        }
        let before_text = self.doc.text.clone();
        let before_ends = self.doc.line_ends();
        let before_version = self.doc.version();
        let before_sels = self.sels.clone();
        let before_main = self.main;
        let before_pairs = self.pairs.clone();
        let before_panes = self.views();
        let before_scroll = (self.top, self.left);
        change(self);
        let mut log = std::mem::take(&mut self.log);
        log.shrink_to_fit();
        if self.doc.version() == before_version {
            // Nothing changed, such as a Backspace at the very start.
            return;
        }
        self.redo.clear();
        self.sealed = false;
        if self.undo.len() == UNDO_LIMIT {
            self.undo.pop_front();
        }
        self.undo.push_back(Step {
            kind,
            before_text,
            before_ends,
            after_ends: None,
            before_version,
            before_sels,
            before_main,
            before_pairs,
            after_pairs: self.pairs.clone(),
            after_text: None,
            after_version: self.doc.version(),
            after_sels: self.sels.clone(),
            after_main: self.main,
            log,
            before_panes,
            after_panes: self.views(),
            before_scroll,
            after_scroll: (self.top, self.left),
            at_ms: self.now_ms,
        });
    }

    /// Takes back the last step: the text, the selections and the view
    /// are again what they were before it. False when there is nothing
    /// to take back.
    pub fn undo(&mut self) -> bool {
        let Some(mut step) = self.undo.pop_back() else {
            return false;
        };
        let (was, panes) = (self.doc.text.clone(), self.views());
        step.after_ends = Some(self.doc.line_ends());
        self.doc.restore(
            step.before_text.clone(),
            step.before_ends.clone(),
            step.before_version,
        );
        self.crossed(&step.log, true, &step.after_panes, &step.before_panes, &was);
        step.after_text = Some(was);
        self.sels = step.before_sels.clone();
        self.main = step.before_main;
        self.pairs = step.before_pairs.clone();
        self.sealed = true;
        self.return_view(step.before_scroll);
        // The panes as they were when the step was taken back, for when
        // it is done again, and as taking it back has left them.
        step.after_panes = panes;
        step.before_panes = self.views();
        self.redo.push(step);
        true
    }

    /// Does again the step that was last taken back. False when there is
    /// none, which is the case as soon as anything new has been edited.
    pub fn redo(&mut self) -> bool {
        let Some(mut step) = self.redo.pop() else {
            return false;
        };
        let (Some(text), Some(ends)) = (step.after_text.take(), step.after_ends.take()) else {
            return false;
        };
        let (was, panes) = (self.doc.text.clone(), self.views());
        self.doc.restore(text, ends, step.after_version);
        self.crossed(
            &step.log,
            false,
            &step.before_panes,
            &step.after_panes,
            &was,
        );
        self.sels = step.after_sels.clone();
        self.main = step.after_main;
        self.pairs = step.after_pairs.clone();
        self.sealed = true;
        self.return_view(step.after_scroll);
        step.before_panes = panes;
        step.after_panes = self.views();
        self.undo.push_back(step);
        true
    }

    /// Puts the view where a step of undo found it or left it. Had the
    /// view been moved away from the cursor then, the cursor is brought
    /// into view as well: what was taken back or done again is to be
    /// seen.
    fn return_view(&mut self, (top, left): (usize, usize)) {
        self.scroll_to(top, left);
        let (line, col) = self.line_col(self.cursor().head);
        let lines = self.top..self.top + self.rows.max(1);
        let columns = self.left..self.left + self.cols.max(1);
        if !lines.contains(&line) || !columns.contains(&col) {
            self.reveal_cursor();
        }
    }

    /// Makes every line end of the file CR LF, or every one LF, as one
    /// step of undo; the text and the cursors stay as they are. False
    /// when the file has no other line ends already.
    pub fn convert_line_ends(&mut self, crlf: bool) -> bool {
        let before = self.doc.version();
        self.record(EditKind::Other, |ed| {
            ed.doc.set_line_ends(crlf);
        });
        self.sealed = true;
        self.doc.version() != before
    }

    /// Ends the current undo step: the next edit starts a new one. For
    /// what comes between edits without going through the editor, such
    /// as leaving the tab.
    pub fn seal_undo(&mut self) {
        self.sealed = true;
    }

    /// A Backspace or Delete that takes exactly one character at every
    /// cursor can continue a run of them, so it keeps its `kind`. One that
    /// removes a selection or a line break is a step of its own.
    fn one_character(
        &self,
        kind: EditKind,
        taken: impl Fn(&Rope, usize) -> Option<char>,
    ) -> EditKind {
        let plain = self
            .sels
            .iter()
            .all(|s| s.is_empty() && taken(self.text(), s.head) != Some('\n'));
        if plain { kind } else { EditKind::Other }
    }

    // ---- changing the text ------------------------------------------------

    /// Applies one replacement per selection, given in selection order, and
    /// leaves a cursor after each piece of new text.
    fn apply(&mut self, edits: Vec<(Range<usize>, String)>) {
        let edits = edits
            .into_iter()
            .map(|(range, text)| Edit::new(range, text))
            .collect();
        self.apply_edits(edits);
    }

    /// The same for edits that may leave the cursor short of the end of
    /// their text. Returns where the cursor of each edit went; fewer than
    /// there were edits when some of them ran into each other.
    fn apply_edits(&mut self, edits: Vec<Edit>) -> Vec<usize> {
        // Ranges from neighbouring cursors can run into each other (two
        // cursors deleting the same word); such edits become one.
        let mut merged: Vec<Edit> = Vec::with_capacity(edits.len());
        // With an edit for each selection, the view goes on following
        // the cursor it followed, also when its edit became one with the
        // edit before.
        let main = (edits.len() == self.sels.len()).then(|| self.main.min(edits.len() - 1));
        for (index, edit) in edits.into_iter().enumerate() {
            match merged.last_mut() {
                Some(last) if edit.range.start < last.range.end => {
                    last.range.end = last.range.end.max(edit.range.end);
                    last.text.push_str(&edit.text);
                    last.back = edit.back;
                }
                _ => merged.push(edit),
            }
            if main == Some(index) {
                self.main = merged.len() - 1;
            }
        }
        let all: Vec<(Range<usize>, &str)> = merged
            .iter()
            .map(|edit| (edit.range.clone(), edit.text.as_str()))
            .collect();
        self.change_all(&all);
        // Last first, so earlier offsets stay valid while applying.
        for edit in merged.iter().rev() {
            self.shift_pairs(&edit.range, edit.text.len());
        }
        let mut shift = 0isize;
        let mut carets = Vec::with_capacity(merged.len());
        for edit in &merged {
            let end = (edit.range.start as isize + shift) as usize + edit.text.len();
            carets.push(end - edit.back);
            shift += edit.text.len() as isize - edit.range.len() as isize;
        }
        self.sels = carets.iter().map(|&at| Selection::caret(at)).collect();
        self.normalize();
        self.reveal_cursor();
        carets
    }

    /// Types `text` at every cursor, replacing what is selected. Typing
    /// is undone a run at a time; see `continues`. A bracket or a quote
    /// typed by itself gets the help of `assist.rs`.
    pub fn type_text(&mut self, text: &str) {
        let mut chars = text.chars();
        if let (Some(ch), None) = (chars.next(), chars.next())
            && assist::is_helped(ch)
        {
            return self.type_helped(ch);
        }
        let kind = if text.contains(['\n', '\r']) {
            EditKind::Other
        } else {
            EditKind::Typing
        };
        self.record(kind, |ed| ed.put(text));
    }

    /// Pastes `text` at every cursor, replacing what is selected, as one
    /// step of undo.
    pub fn insert(&mut self, text: &str) {
        self.record(EditKind::Other, |ed| ed.put(text));
    }

    fn put(&mut self, text: &str) {
        let text = self.doc.clean_input(text).into_owned();
        let edits = self
            .sels
            .iter()
            .map(|s| (s.range(), text.clone()))
            .collect();
        self.apply(edits);
    }

    /// Starts a new line that keeps the indentation of the current one,
    /// or goes one level deeper after an opening bracket; see
    /// `assist.rs`.
    pub fn newline(&mut self) {
        self.record(EditKind::Other, Editor::break_line);
    }

    /// Deletes each selection, or for a bare cursor the range `reach` gives.
    fn delete_with(&mut self, kind: EditKind, reach: impl Fn(&Editor, usize) -> Range<usize>) {
        self.record(kind, |ed| {
            let edits = ed
                .sels
                .iter()
                .map(|s| {
                    (
                        if s.is_empty() {
                            reach(ed, s.head)
                        } else {
                            s.range()
                        },
                        String::new(),
                    )
                })
                .collect();
            ed.apply(edits);
        });
    }

    pub fn backspace(&mut self) {
        let kind = self.one_character(EditKind::Backspace, Rope::char_before);
        // What a level of indentation is here, found out once if at all.
        let unit = std::cell::OnceCell::new();
        self.delete_with(kind, |ed, at| {
            let before = ed.prev(at);
            // A bracket or quote that was closed for the user and has
            // nothing in it yet goes together with what closes it.
            if ed.pairs.contains(&(before, at)) {
                return before..at + 1;
            }
            // In the indentation of a line, a whole level goes.
            let level = ed.level_before(at, |line| {
                unit.get_or_init(|| ed.unit_for_cursor(line)).clone()
            });
            level.unwrap_or(before)..at
        });
    }

    pub fn delete_forward(&mut self) {
        let kind = self.one_character(EditKind::Delete, Rope::char_at);
        self.delete_with(kind, |ed, at| at..ed.next(at));
    }

    pub fn delete_word_left(&mut self) {
        self.delete_with(EditKind::Other, |ed, at| ed.word_left(at)..at);
    }

    pub fn delete_word_right(&mut self) {
        self.delete_with(EditKind::Other, |ed, at| at..ed.word_right(at));
    }

    /// Deletes what is selected and nothing else.
    pub fn delete_selected(&mut self) {
        self.delete_with(EditKind::Other, |_, at| at..at);
    }

    /// The selected text, one line per selection; `None` when nothing is selected.
    pub fn selected_text(&self) -> Option<String> {
        let parts: Vec<String> = self
            .sels
            .iter()
            .filter(|s| !s.is_empty())
            .map(|s| self.text().slice(s.range()))
            .collect();
        if parts.is_empty() {
            None
        } else {
            Some(parts.join("\n"))
        }
    }

    // ---- whole lines, for copying and cutting with nothing selected -------

    /// The lines the cursors are on, each with its line break, when nothing
    /// at all is selected. A line with several cursors counts once.
    pub fn caret_lines(&self) -> Option<Vec<Range<usize>>> {
        let mut lines: Vec<Range<usize>> = Vec::with_capacity(self.sels.len());
        for sel in &self.sels {
            if !sel.is_empty() {
                return None;
            }
            let span = self.line_span(sel.head);
            if lines.last() != Some(&span) {
                lines.push(span);
            }
        }
        Some(lines)
    }

    /// The text of `lines`, every one ending in a line break, also the last
    /// line of the file when it has none.
    pub fn lines_text(&self, lines: &[Range<usize>]) -> String {
        let mut text = String::new();
        for span in lines {
            text.push_str(&self.text().slice(span.clone()));
            if !text.ends_with('\n') {
                text.push('\n');
            }
        }
        text
    }

    /// Removes `lines` (as given by `caret_lines`), leaving a cursor at the
    /// start of the line that moves up into each one's place.
    pub fn delete_lines(&mut self, lines: Vec<Range<usize>>) {
        self.record(EditKind::Other, |ed| ed.drop_lines(lines));
    }

    fn drop_lines(&mut self, lines: Vec<Range<usize>>) {
        let len = self.text().len();
        let edits = lines
            .into_iter()
            .map(|span| {
                // The last line has no break after it to take away, so the
                // one before it goes instead and no empty line stays behind.
                let last_without_break =
                    span.end == len && self.text().char_before(len) != Some('\n');
                let start = if last_without_break {
                    span.start.saturating_sub(1)
                } else {
                    span.start
                };
                (start..span.end, String::new())
            })
            .collect();
        self.apply(edits);
    }

    /// Pastes whole lines: `text`, which ends in a line break, goes in above
    /// the line of each cursor, and the cursors stay where they were in
    /// their own lines. `parts` is how long the pieces of `text` are that
    /// were taken at one cursor each. When there are as many pieces as
    /// lines with a cursor, each of those lines gets its own piece, so
    /// that lines cut at several cursors go back where they came from;
    /// otherwise each gets all of `text`. With something selected it is
    /// an ordinary paste.
    pub fn insert_lines(&mut self, text: &str, parts: &[usize]) {
        let Some(lines) = self.caret_lines() else {
            return self.insert(text);
        };
        self.record(EditKind::Other, |ed| ed.put_lines(text, parts, lines));
    }

    fn put_lines(&mut self, text: &str, parts: &[usize], lines: Vec<Range<usize>>) {
        // The pieces, if there is one for every line and they are `text`
        // between them, in whole lines.
        let mut from = 0;
        let shared: Option<Vec<&str>> = parts
            .iter()
            .map(|len| {
                let piece = text.get(from..from + len);
                from += len;
                piece
            })
            .collect();
        let shared = shared.filter(|pieces| {
            pieces.len() == lines.len()
                && from == text.len()
                && pieces.iter().all(|piece| piece.ends_with('\n'))
        });
        let pieces: Vec<String> = (0..lines.len())
            .map(|index| {
                let piece = shared.as_ref().map_or(text, |pieces| pieces[index]);
                self.doc.clean_input(piece).into_owned()
            })
            .collect();
        let all: Vec<(Range<usize>, &str)> = lines
            .iter()
            .zip(&pieces)
            .map(|(span, piece)| (span.start..span.start, piece.as_str()))
            .collect();
        self.change_all(&all);
        for sel in &mut self.sels {
            let above: usize = lines
                .iter()
                .zip(&pieces)
                .filter(|(span, _)| span.start <= sel.head)
                .map(|(_, piece)| piece.len())
                .sum();
            *sel = Selection::caret(sel.head + above);
        }
        self.pairs.clear();
        self.reveal_cursor();
    }

    // ---- whole lines, moved up or down or copied --------------------------

    /// Alt+Down and Alt+Up: the lines with a cursor or any part of a
    /// selection on them go one line down, or up, and the line they pass
    /// goes to their other side. Every cursor and selection goes with
    /// its line and keeps its column.
    ///
    /// Lines that follow each other move as one block, so a line is
    /// moved once however many cursors are on it, and two cursors on
    /// neighbouring lines do not swap those lines. Blocks with other
    /// lines between them each pass one line and stay as far apart as
    /// they were.
    ///
    /// When a block is at the first line going up, or at the last going
    /// down, nothing moves at all, the other blocks neither: so the
    /// opposite key puts the lines back where they were. False then.
    ///
    /// The line breaks stay between the lines: a last line without one
    /// that goes up leaves the text without one at its end still.
    pub fn move_lines(&mut self, down: bool) -> bool {
        let (blocks, of_sel) = self.line_blocks();
        let last_line = self.text().line_count() - 1;
        let at_the_edge = if down {
            blocks.last().is_some_and(|block| block.1 == last_line)
        } else {
            blocks.first().is_some_and(|block| block.0 == 0)
        };
        if at_the_edge {
            return false;
        }
        self.record(EditKind::Other, |ed| {
            ed.shift_blocks(&blocks, &of_sel, down)
        });
        true
    }

    /// Ctrl+Shift+D: the lines with a cursor or any part of a selection
    /// on them are there a second time, below themselves, and every
    /// cursor and selection is in the copy, where it was in the line.
    ///
    /// A line is copied once however many cursors are on it. Lines that
    /// follow each other are copied as one block, the copy of all of
    /// them under the last, and blocks that are apart each get their
    /// copy under themselves. A last line without a line break gets one
    /// between it and its copy, and the text still ends without one.
    pub fn duplicate_lines(&mut self) {
        let (blocks, of_sel) = self.line_blocks();
        self.record(EditKind::Other, |ed| ed.copy_blocks(&blocks, &of_sel));
    }

    /// Puts a copy of each of `blocks` under it.
    fn copy_blocks(&mut self, blocks: &[(usize, usize)], of_sel: &[usize]) {
        // Where each block is, without the line break after it.
        let text = self.text();
        let spans: Vec<Range<usize>> = blocks
            .iter()
            .map(|&(first, last)| text.line_to_byte(first)..text.line_range(last).end)
            .collect();
        // The new text is put together from the old one, each block
        // twice: what goes in whole is shared and not copied, so a block
        // of any size costs little time and no memory to speak of.
        let old = self.doc.text.clone();
        let mut built = Builder::new();
        let mut at = 0;
        for span in &spans {
            built.push_rope(&old, at..span.end);
            built.push_str("\n");
            built.push_rope(&old, span.clone());
            at = span.end;
        }
        built.push_rope(&old, at..old.len());
        // What that comes to for a place in the text: each copy goes in
        // above the line after its block, so that the block stays the
        // one it was. Under the last line there is no such line.
        let mut puts = Vec::new();
        let mut changes = Vec::new();
        let mut grown = 0;
        for span in &spans {
            let come = span.len() + 1;
            if span.end < old.len() {
                puts.push(Put {
                    at: span.end + 1,
                    gone: 0,
                    come,
                });
                grown += come;
            } else {
                changes.push(pane::Change::Under {
                    at: span.end + grown,
                    come,
                });
            }
        }
        changes.insert(0, pane::Change::Puts(puts));
        self.change_whole(built.finish(), changes);
        // How far below its old place the copy of each block is: by the
        // block and its line break, and by every copy above it.
        let mut above = 0;
        let by: Vec<usize> = spans
            .iter()
            .map(|span| {
                above += span.len() + 1;
                above
            })
            .collect();
        for (sel, &block) in self.sels.iter_mut().zip(of_sel) {
            sel.anchor += by[block];
            sel.head += by[block];
        }
        // The brackets that can be typed over go with the cursors into
        // the copy; in the lines above they are text like any other.
        let moved = |at: usize| {
            let blocks_before = spans.partition_point(|span| span.start <= at);
            at + blocks_before.checked_sub(1).map_or(0, |block| by[block])
        };
        for pair in &mut self.pairs {
            *pair = (moved(pair.0), moved(pair.1));
        }
        self.normalize();
        self.keep_pairs();
        self.reveal_cursor();
    }

    /// The lines that the selections touch, as runs of lines that follow
    /// each other: the first and the last line of each run, in order,
    /// and for every selection which run it is in. A selection that
    /// ends at the very start of a line does not reach that line.
    fn line_blocks(&self) -> (Vec<(usize, usize)>, Vec<usize>) {
        let text = self.text();
        let mut blocks: Vec<(usize, usize)> = Vec::new();
        let mut of_sel = Vec::with_capacity(self.sels.len());
        for sel in &self.sels {
            let first = text.byte_to_line(sel.start());
            let mut last = text.byte_to_line(sel.end());
            if last > first && sel.end() == text.line_to_byte(last) {
                last -= 1;
            }
            match blocks.last_mut() {
                Some(block) if first <= block.1 + 1 => block.1 = block.1.max(last),
                _ => blocks.push((first, last)),
            }
            of_sel.push(blocks.len() - 1);
        }
        (blocks, of_sel)
    }

    /// Moves each of `blocks` past the line below it, or above it. No
    /// block is at that edge of the text.
    fn shift_blocks(&mut self, blocks: &[(usize, usize)], of_sel: &[usize], down: bool) {
        // Where each block is and where the line it passes, both
        // without the line break after them.
        let text = self.text();
        let spans: Vec<(Range<usize>, Range<usize>)> = blocks
            .iter()
            .map(|&(first, last)| {
                let block = text.line_to_byte(first)..text.line_range(last).end;
                let passed = text.line_range(if down { last + 1 } else { first - 1 });
                (block, passed)
            })
            .collect();
        // A block of any size costs no more to move than the line it
        // passes: see `swap`.
        for (block, passed) in spans.iter().rev() {
            if down {
                self.swap(block.clone(), passed.clone());
            } else {
                self.swap(passed.clone(), block.clone());
            }
        }
        // A selection that ends at the start of the line after its
        // block ends there again, or at the end of the text when the
        // block has become its last line.
        let len = self.doc.text.len();
        for (sel, &block) in self.sels.iter_mut().zip(of_sel) {
            let by = spans[block].1.len() + 1;
            let shifted = |at: usize| if down { (at + by).min(len) } else { at - by };
            sel.anchor = shifted(sel.anchor);
            sel.head = shifted(sel.head);
        }
        // The brackets that can be typed over are where they went.
        let moved = |at: usize| {
            for (block, passed) in &spans {
                let (by_block, by_passed) = (passed.len() + 1, block.len() + 1);
                if block.contains(&at) {
                    return if down { at + by_block } else { at - by_block };
                }
                if passed.contains(&at) {
                    return if down { at - by_passed } else { at + by_passed };
                }
            }
            at
        };
        for pair in &mut self.pairs {
            *pair = (moved(pair.0), moved(pair.1));
        }
        self.normalize();
        self.keep_pairs();
        self.reveal_cursor();
    }

    // ---- scrolling --------------------------------------------------------

    pub fn max_top(&self) -> usize {
        self.text().line_count().saturating_sub(self.rows.max(1))
    }

    /// Columns the text is taken to span: the widest line seen plus room for
    /// a cursor after its last character and the margin beyond it.
    pub fn content_cols(&self) -> usize {
        self.widest + 1 + SIDE_MARGIN
    }

    pub fn max_left(&self) -> usize {
        self.content_cols().saturating_sub(self.cols.max(1))
    }

    pub fn scroll_to(&mut self, top: usize, left: usize) {
        self.top = top.min(self.max_top());
        self.left = left.min(self.max_left());
    }

    /// Where the cursor and the view are, to be put back later.
    pub fn place(&self) -> Place {
        let cursor = self.cursor();
        Place {
            anchor: self.line_col(cursor.anchor),
            head: self.line_col(cursor.head),
            top: self.top,
            left: self.left,
        }
    }

    /// Puts the cursor and the view back where `place` says, as nearly as
    /// the text allows: a line past the end becomes the last line, a column
    /// past the end of its line the end of that line, and the view stays
    /// within the text. `rows` and `cols` must be set first.
    pub fn restore_place(&mut self, place: &Place) -> Fit {
        let last = self.text().line_count().saturating_sub(1);
        let mut moved = false;
        let mut offset = |(line, col): (usize, usize)| {
            let at = self.offset_at(line.min(last), col);
            moved |= line > last || self.col_of(at) != col;
            at
        };
        let (anchor, head) = (offset(place.anchor), offset(place.head));
        self.select(anchor, head);
        if place.left > 0 {
            // How far the view may go sideways is learnt from the lines
            // drawn so far, which here is none.
            self.widest = self.widest_line();
        }
        self.scroll_to(place.top, place.left);
        if moved {
            Fit::CursorMoved
        } else if place.top > last {
            Fit::ViewMoved
        } else {
            Fit::Exact
        }
    }

    pub fn scroll_by(&mut self, lines: isize, cols: isize) {
        self.scroll_to(
            self.top.saturating_add_signed(lines),
            self.left.saturating_add_signed(cols),
        );
    }

    /// Brings the cursor into view, moving the view as little as possible.
    ///
    /// Up and down the view moves only when the cursor leaves it, and then
    /// just far enough. Sideways the cursor is kept a few columns clear of
    /// either edge, and the view follows it one column at a time. The one
    /// larger move: when the cursor lands out of view to the left (Home, or
    /// stepping onto a shorter line) and its line fits from column 0, the
    /// view returns to column 0 rather than stopping half-way with the
    /// starts of the lines cut off.
    pub fn reveal_cursor(&mut self) {
        self.reveal(SIDE_MARGIN, true);
    }

    /// The same for a cursor placed with the mouse. What was clicked is on
    /// screen already, so no columns are kept clear and a click never moves
    /// the view; the view moves only for a cursor that ended up outside it.
    /// `steadily` is for a selection dragged past the left edge: no return
    /// to column 0 then, so the view keeps an even pace while the mouse is
    /// held there.
    pub fn reveal_cursor_at_mouse(&mut self, steadily: bool) {
        self.reveal(0, !steadily);
    }

    fn reveal(&mut self, side_margin: usize, return_to_start: bool) {
        let (line, col) = self.line_col(self.cursor().head);
        self.widest = self.widest.max(col);
        let (rows, cols) = (self.rows.max(1), self.cols.max(1));
        let mut top = self.top;
        let mut left = self.left;
        if line < top {
            top = line;
        } else if line >= top + rows {
            top = line + 1 - rows;
        }
        let margin = side_margin.min((cols - 1) / 2);
        if col < left {
            left = if return_to_start && col + margin < cols {
                0
            } else {
                col.saturating_sub(margin)
            };
        } else if col < left + margin {
            left = col.saturating_sub(margin);
        } else if col + margin >= left + cols {
            left = col + margin + 1 - cols;
        }
        self.scroll_to(top, left);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn editor(text: &str) -> Editor {
        let mut ed = Editor::new(Document::from_bytes(text.as_bytes().to_vec()));
        ed.rows = 10;
        ed.cols = 40;
        ed
    }

    fn text(ed: &Editor) -> String {
        ed.doc.text.to_string()
    }

    /// The text with `|` at each cursor and `[`..`]` around each selection.
    pub(super) fn marked(ed: &Editor) -> String {
        let mut out = text(ed);
        for sel in ed.sels.iter().rev() {
            if sel.is_empty() {
                out.insert(sel.head, '|');
            } else {
                out.insert(sel.end(), ']');
                out.insert(sel.start(), '[');
            }
        }
        out
    }

    fn carets(ed: &mut Editor, at: &[usize]) {
        ed.sels = at.iter().map(|&a| Selection::caret(a)).collect();
    }

    #[test]
    fn typing_and_deleting() {
        let mut ed = editor("");
        ed.insert("hello");
        ed.insert(" wörld");
        assert_eq!(marked(&ed), "hello wörld|");
        assert!(ed.doc.modified);
        ed.backspace();
        ed.backspace();
        ed.backspace();
        ed.backspace();
        assert_eq!(marked(&ed), "hello w|");
        ed.move_cursors(Motion::Home, false);
        ed.delete_forward();
        assert_eq!(marked(&ed), "|ello w");
        ed.backspace();
        assert_eq!(
            marked(&ed),
            "|ello w",
            "backspace at the start does nothing"
        );
        ed.move_cursors(Motion::DocEnd, false);
        ed.delete_forward();
        assert_eq!(marked(&ed), "ello w|", "delete at the end does nothing");
    }

    #[test]
    fn doing_nothing_does_not_mark_the_document_modified() {
        let mut ed = editor("abc");
        ed.backspace();
        ed.delete_selected();
        ed.move_cursors(Motion::DocEnd, false);
        ed.delete_forward();
        ed.delete_word_right();
        assert!(!ed.doc.modified);
    }

    #[test]
    fn typing_replaces_the_selection() {
        let mut ed = editor("one two three");
        ed.select(4, 7);
        ed.insert("2");
        assert_eq!(marked(&ed), "one 2| three");
        ed.select(5, 0);
        ed.backspace();
        assert_eq!(marked(&ed), "| three");
    }

    #[test]
    fn enter_keeps_the_indentation() {
        let mut ed = editor("\t  indented");
        ed.move_cursors(Motion::DocEnd, false);
        ed.newline();
        ed.insert("x");
        assert_eq!(text(&ed), "\t  indented\n\t  x");
        // Only the indentation before the cursor is copied.
        ed.select(1, 1);
        ed.newline();
        assert_eq!(text(&ed), "\t\n\t  indented\n\t  x");
    }

    #[test]
    fn left_and_right_step_over_whole_characters_and_line_breaks() {
        let mut ed = editor("aé\n𝄞b");
        let mut stops = vec![ed.cursor().head];
        for _ in 0..6 {
            ed.move_cursors(Motion::Right, false);
            stops.push(ed.cursor().head);
        }
        assert_eq!(stops, [0, 1, 3, 4, 8, 9, 9]);
        for _ in 0..6 {
            ed.move_cursors(Motion::Left, false);
        }
        assert_eq!(ed.cursor().head, 0);
    }

    #[test]
    fn arrows_collapse_a_selection_to_its_near_end() {
        let mut ed = editor("abcdef");
        ed.select(4, 2);
        ed.move_cursors(Motion::Left, false);
        assert_eq!(marked(&ed), "ab|cdef");
        ed.select(2, 4);
        ed.move_cursors(Motion::Right, false);
        assert_eq!(marked(&ed), "abcd|ef");
    }

    #[test]
    fn shift_extends_and_shrinks_the_selection() {
        let mut ed = editor("abc def\nsecond");
        ed.move_cursors(Motion::Right, false);
        ed.move_cursors(Motion::WordRight, true);
        assert_eq!(marked(&ed), "a[bc ]def\nsecond");
        assert_eq!(ed.selected_text().as_deref(), Some("bc "));
        ed.move_cursors(Motion::Down, true);
        assert_eq!(marked(&ed), "a[bc def\nseco]nd");
        ed.move_cursors(Motion::DocStart, true);
        assert_eq!(marked(&ed), "[a]bc def\nsecond");
        assert_eq!(ed.cursor().head, 0);
        ed.move_cursors(Motion::Right, true);
        assert_eq!(marked(&ed), "a|bc def\nsecond");
        assert_eq!(ed.selected_text(), None);
    }

    #[test]
    fn up_and_down_remember_the_column() {
        let mut ed = editor("a long first line\nab\n\nanother long line");
        ed.select(12, 12);
        ed.move_cursors(Motion::Down, false);
        assert_eq!(ed.line_col(ed.cursor().head), (1, 2));
        ed.move_cursors(Motion::Down, false);
        assert_eq!(ed.line_col(ed.cursor().head), (2, 0));
        ed.move_cursors(Motion::Down, false);
        assert_eq!(ed.line_col(ed.cursor().head), (3, 12));
        ed.move_cursors(Motion::Down, false);
        assert_eq!(
            ed.cursor().head,
            ed.doc.text.len(),
            "down on the last line goes to its end"
        );
        ed.move_cursors(Motion::Up, false);
        assert_eq!(ed.line_col(ed.cursor().head), (2, 0));
        ed.move_cursors(Motion::Up, false);
        ed.move_cursors(Motion::Up, false);
        assert_eq!(ed.line_col(ed.cursor().head), (0, 12));
        ed.move_cursors(Motion::Up, false);
        assert_eq!(
            ed.cursor().head,
            0,
            "up on the first line goes to its start"
        );
    }

    #[test]
    fn columns_count_tabs_to_the_next_tab_stop() {
        let ed = editor("\tab\tc\né\tx");
        assert_eq!(ed.col_of(0), 0);
        assert_eq!(ed.col_of(1), 4);
        assert_eq!(ed.col_of(3), 6);
        assert_eq!(ed.col_of(4), 8);
        assert_eq!(ed.col_of(5), 9);
        assert_eq!(ed.line_width(0), 9);
        assert_eq!(ed.col_of(9), 4, "second line: é then a tab");
        // A column inside a tab lands on the nearer side of it.
        assert_eq!(ed.offset_at(0, 1), 0);
        assert_eq!(ed.offset_at(0, 2), 1);
        assert_eq!(ed.offset_at(0, 7), 4);
        assert_eq!(ed.offset_at(0, 99), 5);
        assert_eq!(ed.offset_at(1, 1), 8);
        // The character drawn in a cell, for picking what is under the mouse.
        assert_eq!(ed.offset_of_cell(0, 3), 0);
        assert_eq!(ed.offset_of_cell(0, 4), 1);
        assert_eq!(ed.offset_of_cell(0, 7), 3);
        assert_eq!(ed.offset_of_cell(0, 99), 5);
    }

    #[test]
    fn home_toggles_between_indentation_and_line_start() {
        let mut ed = editor("    code\n");
        ed.select(6, 6);
        ed.move_cursors(Motion::Home, false);
        assert_eq!(ed.cursor().head, 4);
        ed.move_cursors(Motion::Home, false);
        assert_eq!(ed.cursor().head, 0);
        ed.move_cursors(Motion::Home, false);
        assert_eq!(ed.cursor().head, 4);
        ed.move_cursors(Motion::End, false);
        assert_eq!(ed.cursor().head, 8);
    }

    #[test]
    fn word_moves_stop_at_word_starts_and_line_ends() {
        let mut ed = editor("foo_bar(baz, 12)\n  next");
        let mut stops = Vec::new();
        loop {
            let before = ed.cursor().head;
            ed.move_cursors(Motion::WordRight, false);
            if ed.cursor().head == before {
                break;
            }
            stops.push(ed.cursor().head);
        }
        assert_eq!(stops, [7, 8, 11, 13, 15, 16, 19, 23]);
        let mut back = Vec::new();
        while ed.cursor().head > 0 {
            ed.move_cursors(Motion::WordLeft, false);
            back.push(ed.cursor().head);
        }
        assert_eq!(back, [19, 17, 16, 15, 13, 11, 8, 7, 0]);
    }

    #[test]
    fn deleting_by_word() {
        let mut ed = editor("alpha beta gamma");
        ed.select(10, 10);
        ed.delete_word_left();
        assert_eq!(marked(&ed), "alpha | gamma");
        ed.delete_word_right();
        assert_eq!(marked(&ed), "alpha |gamma");
        ed.delete_word_right();
        assert_eq!(marked(&ed), "alpha |");
    }

    #[test]
    fn word_and_line_ranges_for_double_and_triple_click() {
        let ed = editor("let x_1 = foo;\nnext");
        assert_eq!(ed.word_range(5), 4..7);
        assert_eq!(
            ed.word_range(7),
            7..8,
            "a space right after a word is its own run"
        );
        assert_eq!(
            ed.word_range(19),
            15..19,
            "at the end of the text: the word before"
        );
        assert_eq!(ed.word_range(8), 8..9);
        assert_eq!(ed.word_range(3), 3..4, "on a space: the run of spaces");
        assert_eq!(ed.word_range(14), 13..14);
        assert_eq!(ed.line_span(3), 0..15);
        assert_eq!(ed.line_span(16), 15..19);
        assert_eq!(editor("\n\n").word_range(1), 1..1);
    }

    #[test]
    fn select_all_and_cut() {
        let mut ed = editor("one\ntwo");
        ed.select_all();
        assert_eq!(ed.selected_text().as_deref(), Some("one\ntwo"));
        ed.delete_selected();
        assert_eq!(marked(&ed), "|");
        assert_eq!(ed.doc.text.line_count(), 1);
    }

    #[test]
    fn pasted_line_ends_are_normalised() {
        let mut ed = editor("");
        ed.insert("a\r\nb\rc");
        assert_eq!(text(&ed), "a\nb\nc");
    }

    #[test]
    fn positions_near_a_point_take_the_nearer_side_of_wide_characters() {
        // Eight units to a column, as pixels are. The tab covers units 0..32.
        let ed = editor("\tab\n");
        let col = |x: usize| ed.col_of(ed.offset_near(0, x, 8));
        assert_eq!((col(0), col(15)), (0, 0), "left half of the tab");
        assert_eq!((col(16), col(31)), (4, 4), "right half of the tab");
        assert_eq!((col(32), col(35), col(36), col(39)), (4, 4, 5, 5));
        assert_eq!(col(47), 6, "on the right half of the last character");
        assert_eq!(col(48), 6, "just past the end of the line");
        assert_eq!(col(4000), 6, "far past the end of the line");
        // Whole columns behave as they always did.
        assert_eq!(ed.offset_near(0, 3, 1), ed.offset_at(0, 3));
    }

    #[test]
    fn whole_lines_are_taken_when_nothing_is_selected() {
        let mut ed = editor("one\ntwo\nthree");
        carets(&mut ed, &[5]);
        let lines = ed.caret_lines().unwrap();
        assert_eq!((lines.len(), &lines[0]), (1, &(4..8)));
        assert_eq!(ed.lines_text(&lines), "two\n");
        ed.delete_lines(lines);
        assert_eq!(marked(&ed), "one\n|three");

        // The last line has no line break: the text taken still ends in
        // one, and deleting the line takes the break before it.
        let lines = ed.caret_lines().unwrap();
        assert_eq!(ed.lines_text(&lines), "three\n");
        ed.delete_lines(lines);
        assert_eq!(marked(&ed), "one|");
        let lines = ed.caret_lines().unwrap();
        ed.delete_lines(lines);
        assert_eq!(marked(&ed), "|");
        assert_eq!(ed.lines_text(&ed.caret_lines().unwrap()), "\n");

        // After the final line break there is an empty line with nothing to take away.
        let mut ed = editor("one\n");
        carets(&mut ed, &[4]);
        let lines = ed.caret_lines().unwrap();
        ed.delete_lines(lines);
        assert_eq!(marked(&ed), "one\n|");
        assert!(!ed.doc.modified);

        ed.select(0, 2);
        assert_eq!(ed.caret_lines(), None, "something is selected");
    }

    #[test]
    fn several_cursors_take_and_delete_their_lines() {
        let mut ed = editor("a\nbb\nc\ndd\ne");
        // Two cursors on line 2, one on line 3, one on the last line.
        carets(&mut ed, &[2, 4, 5, 11]);
        let lines = ed.caret_lines().unwrap();
        assert_eq!(lines, [2..5, 5..7, 10..11]);
        assert_eq!(ed.lines_text(&lines), "bb\nc\ne\n");
        ed.delete_lines(lines);
        assert_eq!(marked(&ed), "a\n|dd|");
    }

    #[test]
    fn whole_lines_are_pasted_above_the_cursor_line() {
        let mut ed = editor("one\n  two\nthree");
        carets(&mut ed, &[8]);
        ed.insert_lines("new\r\n", &[]);
        assert_eq!(marked(&ed), "one\nnew\n  tw|o\nthree");
        // A cursor at the very start of its line also stays with its line.
        carets(&mut ed, &[0]);
        ed.insert_lines("top\n", &[]);
        assert_eq!(marked(&ed), "top\n|one\nnew\n  two\nthree");
        // Every cursor gets the lines, once per line.
        carets(&mut ed, &[4, 6, 21]);
        ed.insert_lines("-\n", &[]);
        assert_eq!(marked(&ed), "top\n-\n|on|e\nnew\n  two\n-\nthr|ee");
        // Onto a selection it is an ordinary paste.
        ed.select(0, 3);
        ed.insert_lines("x\n", &[]);
        assert_eq!(marked(&ed), "x\n|\n-\none\nnew\n  two\n-\nthree");

        // With a piece for every line that has a cursor, each line gets
        // its own: here two lines, the first with two cursors.
        let mut ed = editor("one\ntwo\nthree");
        carets(&mut ed, &[0, 1, 9]);
        ed.insert_lines("a\nb\r\nc\n", &[2, 5]);
        assert_eq!(marked(&ed), "a\n|o|ne\ntwo\nb\nc\nt|hree");
        // Pieces that are not as many as those lines, or are not the
        // text between them, or not whole lines, are not used.
        for parts in [&[2usize, 3, 2][..], &[7], &[2, 2], &[1, 6], &[3, 4]] {
            let mut ed = editor("one\ntwo");
            carets(&mut ed, &[0, 4]);
            ed.insert_lines("a\nü\nc\n", parts);
            assert_eq!(marked(&ed), "a\nü\nc\n|one\na\nü\nc\n|two", "{parts:?}");
        }
    }

    #[test]
    fn a_steady_reveal_never_returns_to_the_line_start_in_one_go() {
        let mut ed = editor(&"x".repeat(120));
        ed.move_cursors(Motion::End, false);
        ed.left = 60;
        let at = ed.offset_at(0, 58);
        ed.select(0, at);
        ed.reveal_cursor_at_mouse(true);
        assert_eq!(ed.left, 58, "just far enough to show the cursor");
        ed.left = 60;
        ed.reveal_cursor();
        assert_eq!(ed.left, 54, "for the keyboard, four columns clear of it");
        // Where the others go back to column 0, the steady one does not.
        for (steadily, left) in [(true, 28), (false, 0)] {
            ed.left = 30;
            let at = ed.offset_at(0, 28);
            ed.select(0, at);
            ed.reveal_cursor_at_mouse(steadily);
            assert_eq!(ed.left, left);
        }
        ed.left = 30;
        ed.reveal_cursor();
        assert_eq!(ed.left, 0);
    }

    #[test]
    fn a_cursor_placed_with_the_mouse_in_view_leaves_the_view_alone() {
        let mut ed = editor(&"x".repeat(120));
        ed.move_cursors(Motion::End, false);
        for col in [30, 31, 68, 69] {
            ed.left = 30;
            let at = ed.offset_at(0, col);
            ed.select(at, at);
            ed.reveal_cursor_at_mouse(false);
            assert_eq!(ed.left, 30, "column {col} of 30..70");
        }
        let at = ed.offset_at(0, 73);
        ed.select(at, at);
        ed.reveal_cursor_at_mouse(false);
        assert_eq!(ed.left, 34, "the cursor on the last column in view");
    }

    #[test]
    fn several_cursors_type_and_delete_together() {
        let mut ed = editor("aa\nbb\ncc");
        carets(&mut ed, &[2, 5, 8]);
        ed.insert("!");
        assert_eq!(marked(&ed), "aa!|\nbb!|\ncc!|");
        ed.backspace();
        ed.backspace();
        assert_eq!(marked(&ed), "a|\nb|\nc|");
        ed.newline();
        assert_eq!(marked(&ed), "a\n|\nb\n|\nc\n|");
        ed.move_cursors(Motion::Left, false);
        ed.move_cursors(Motion::Left, true);
        assert_eq!(marked(&ed), "[a]\n\n[b]\n\n[c]\n");
        assert_eq!(ed.selected_text().as_deref(), Some("a\nb\nc"));
        ed.insert("xyz");
        assert_eq!(marked(&ed), "xyz|\n\nxyz|\n\nxyz|\n");
    }

    #[test]
    fn cursors_that_meet_become_one() {
        let mut ed = editor("ab");
        carets(&mut ed, &[1, 2]);
        ed.backspace();
        assert_eq!(marked(&ed), "|");
        assert_eq!(ed.sels.len(), 1);

        let mut ed = editor("one two");
        carets(&mut ed, &[5, 7]);
        ed.delete_word_left();
        assert_eq!(marked(&ed), "one |");

        let mut ed = editor("abc\ndef");
        carets(&mut ed, &[1, 5]);
        ed.move_cursors(Motion::DocStart, true);
        assert_eq!(marked(&ed), "[abc\nd]ef");
        assert_eq!(ed.sels.len(), 1);
    }

    #[test]
    fn the_view_follows_the_cursor() {
        let lines: Vec<String> = (0..100).map(|i| format!("line {i}")).collect();
        let mut ed = editor(&lines.join("\n"));
        for _ in 0..25 {
            ed.move_cursors(Motion::Down, false);
        }
        assert_eq!(ed.top, 16, "cursor line 25 is the last of 10 rows");
        ed.move_cursors(Motion::PageDown, false);
        assert_eq!(
            (ed.cursor().head, ed.top),
            (ed.doc.text.line_to_byte(34), 25)
        );
        ed.move_cursors(Motion::DocEnd, false);
        assert_eq!(ed.top, 90);
        ed.move_cursors(Motion::PageUp, false);
        assert_eq!(ed.top, 81);
        ed.move_cursors(Motion::DocStart, false);
        assert_eq!(ed.top, 0);

        ed.insert(&"x".repeat(100));
        assert_eq!(
            ed.left, 65,
            "cursor at column 100, four columns clear of the right edge"
        );
        ed.move_cursors(Motion::Home, false);
        assert_eq!(ed.left, 0);
    }

    #[test]
    fn page_moves_stop_on_the_first_and_last_line_keeping_the_column() {
        let lines: Vec<String> = (0..30).map(|i| format!("line number {i}")).collect();
        let mut ed = editor(&lines.join("\n"));
        let place = |ed: &Editor| ed.line_col(ed.cursor().head);
        ed.select(5, 5);
        for _ in 0..3 {
            ed.move_cursors(Motion::Down, false);
        }
        // A page is 9 lines here; only 3 are left above.
        ed.move_cursors(Motion::PageUp, false);
        assert_eq!(place(&ed), (0, 5));
        ed.move_cursors(Motion::PageUp, false);
        assert_eq!(
            place(&ed),
            (0, 0),
            "already on the first line: to its start"
        );
        let mut stops = Vec::new();
        for _ in 0..5 {
            ed.move_cursors(Motion::PageDown, false);
            stops.push(place(&ed));
        }
        assert_eq!(stops, [(9, 5), (18, 5), (27, 5), (29, 5), (29, 14)]);
    }

    #[test]
    fn up_and_down_keep_the_column_through_tabs_and_short_lines() {
        let text = "fn main() {\n    let total = 10;\n\tlet tabbed = 2;\n}\n\n\t\tdeep();\n    let last_one = 3;";
        let walk = |from_col: usize, motion: Motion, steps: usize| {
            let mut ed = editor(text);
            let line = if motion == Motion::Down { 1 } else { 6 };
            let at = ed.offset_at(line, from_col);
            ed.select(at, at);
            let mut cols = Vec::new();
            for _ in 0..steps {
                ed.move_cursors(motion, false);
                cols.push(ed.col_of(ed.cursor().head));
            }
            cols
        };
        // Column 10: reached again wherever the line is long enough, whether
        // it is indented with spaces, one tab or two.
        assert_eq!(walk(10, Motion::Down, 5), [10, 1, 0, 10, 10]);
        assert_eq!(walk(10, Motion::Up, 5), [10, 0, 1, 10, 10]);
        // Columns that fall inside a tab land on its nearer side, and the
        // column aimed for is not forgotten.
        assert_eq!(walk(6, Motion::Up, 4), [8, 0, 1, 6]);
        assert_eq!(walk(5, Motion::Up, 4), [4, 0, 1, 5]);
        assert_eq!(walk(2, Motion::Up, 4), [4, 0, 1, 4]);
        assert_eq!(walk(1, Motion::Up, 4), [0, 0, 1, 0]);
    }

    #[test]
    fn sideways_moves_start_a_new_column_to_keep() {
        let mut ed = editor("a long first line\nab\nanother long line");
        ed.select(12, 12);
        ed.move_cursors(Motion::Down, false);
        ed.move_cursors(Motion::Left, false);
        ed.move_cursors(Motion::Down, false);
        assert_eq!(ed.line_col(ed.cursor().head), (2, 1));
        ed.move_cursors(Motion::End, false);
        ed.move_cursors(Motion::Up, false);
        ed.move_cursors(Motion::Up, false);
        assert_eq!(ed.line_col(ed.cursor().head), (0, 17));
    }

    #[test]
    fn shift_extends_every_kind_of_move() {
        let lines: Vec<String> = (0..40)
            .map(|i| format!("    let value_{i} = compute({i}, other);"))
            .collect();
        let text = lines.join("\n");
        let all = [
            Motion::Left,
            Motion::Right,
            Motion::Up,
            Motion::Down,
            Motion::WordLeft,
            Motion::WordRight,
            Motion::Home,
            Motion::End,
            Motion::DocStart,
            Motion::DocEnd,
            Motion::PageUp,
            Motion::PageDown,
        ];
        for motion in all {
            let mut plain = editor(&text);
            let start = plain.offset_at(20, 16);
            plain.select(start, start);
            plain.move_cursors(motion, false);
            let target = plain.cursor().head;
            assert!(plain.cursor().is_empty(), "{motion:?}");
            assert_ne!(target, start, "{motion:?}");

            let mut ed = editor(&text);
            ed.select(start, start);
            ed.move_cursors(motion, true);
            assert_eq!(
                (ed.cursor().anchor, ed.cursor().head),
                (start, target),
                "{motion:?}"
            );
            assert_eq!(
                (ed.top, ed.left),
                (plain.top, plain.left),
                "{motion:?}: the view follows the same way"
            );
            // Carrying on keeps growing from the same place, and a plain
            // move lets go of the selection.
            ed.move_cursors(motion, true);
            assert_eq!(ed.cursor().anchor, start, "{motion:?}");
            ed.move_cursors(Motion::Up, false);
            assert!(ed.cursor().is_empty(), "{motion:?}");
        }
    }

    #[test]
    fn the_view_follows_up_and_down_one_line_at_a_time() {
        let lines: Vec<String> = (0..100).map(|i| format!("line {i}")).collect();
        let mut ed = editor(&lines.join("\n"));
        let line = |ed: &Editor| ed.doc.text.byte_to_line(ed.cursor().head);
        let mut tops = Vec::new();
        for _ in 0..12 {
            ed.move_cursors(Motion::Down, false);
            tops.push(ed.top);
        }
        assert_eq!(
            tops,
            [0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 2, 3],
            "nothing moves until the last row"
        );
        tops.clear();
        for _ in 0..11 {
            ed.move_cursors(Motion::Up, false);
            tops.push(ed.top);
        }
        assert_eq!(tops, [3, 3, 3, 3, 3, 3, 3, 3, 3, 2, 1]);

        // Paging keeps the cursor on the same row of the view.
        for _ in 0..3 {
            ed.move_cursors(Motion::Down, false);
        }
        assert_eq!((line(&ed), ed.top), (4, 1));
        ed.move_cursors(Motion::PageDown, false);
        assert_eq!((line(&ed), ed.top), (13, 10));
        ed.move_cursors(Motion::PageDown, false);
        assert_eq!((line(&ed), ed.top), (22, 19));
        ed.move_cursors(Motion::PageUp, false);
        ed.move_cursors(Motion::PageUp, false);
        assert_eq!(
            (line(&ed), ed.top),
            (4, 1),
            "and comes back to where it was"
        );
    }

    #[test]
    fn the_view_follows_sideways_without_lurching() {
        let long = "x".repeat(120);
        let mut ed = editor(&format!("{long}\nshort\n{long}\n        indented"));
        let step = |ed: &mut Editor, motion: Motion, times: usize| {
            for _ in 0..times {
                ed.move_cursors(motion, false);
            }
            (ed.col_of(ed.cursor().head), ed.left)
        };
        // 40 columns are in view. Nothing moves until the cursor is within
        // four columns of the edge; then the view goes one column per step.
        assert_eq!(step(&mut ed, Motion::Right, 35), (35, 0));
        assert_eq!(step(&mut ed, Motion::Right, 1), (36, 1));
        assert_eq!(step(&mut ed, Motion::Right, 1), (37, 2));
        // A long jump right stops with the cursor four columns clear.
        assert_eq!(step(&mut ed, Motion::End, 1), (120, 85));
        // Back along the line: the same on the left side.
        assert_eq!(step(&mut ed, Motion::Left, 31), (89, 85));
        assert_eq!(step(&mut ed, Motion::Left, 1), (88, 84));
        assert_eq!(step(&mut ed, Motion::Left, 1), (87, 83));
        // Onto a short line: back to column 0, not half-way.
        assert_eq!(step(&mut ed, Motion::Down, 1), (5, 0));
        // Onto the long line again, at the column kept from before.
        assert_eq!(step(&mut ed, Motion::Down, 1), (87, 52));
        assert_eq!(step(&mut ed, Motion::Down, 1), (16, 0));
        assert_eq!(step(&mut ed, Motion::Up, 1), (87, 52));
        assert_eq!(step(&mut ed, Motion::Home, 1), (0, 0));
        // A jump left to a column that cannot be shown together with
        // column 0 stops four columns short of the cursor.
        step(&mut ed, Motion::End, 1);
        let at = ed.offset_at(2, 60);
        ed.select(at, at);
        ed.reveal_cursor();
        assert_eq!(ed.left, 56);
    }

    #[test]
    fn scrolling_stops_at_the_ends() {
        let mut ed = editor(&"x\n".repeat(30));
        ed.scroll_by(-5, -5);
        assert_eq!((ed.top, ed.left), (0, 0));
        ed.scroll_by(1000, 1000);
        assert_eq!(
            (ed.top, ed.left),
            (21, 0),
            "31 lines, 10 rows; nothing wider than the view"
        );
        ed.rows = 50;
        ed.scroll_to(ed.top, ed.left);
        assert_eq!(ed.top, 0);
    }

    #[test]
    fn deleting_lines_pulls_the_view_back_into_the_text() {
        let mut ed = editor(&"x\n".repeat(100));
        ed.move_cursors(Motion::DocEnd, false);
        assert_eq!(ed.top, 91);
        ed.select_all();
        ed.insert("short");
        assert_eq!(ed.top, 0);
    }

    // ---- places ------------------------------------------------------------

    fn place(head: (usize, usize), anchor: (usize, usize), top: usize, left: usize) -> Place {
        Place {
            anchor,
            head,
            top,
            left,
        }
    }

    #[test]
    fn a_place_goes_back_exactly_onto_the_same_text() {
        let text: String = (1..=50)
            .map(|n| format!("line {n}\t{}\n", "wide ".repeat(n % 7 * 5)))
            .collect();
        let mut ed = editor(&text);
        // A selection made backwards across a tab, the view moved away
        // from it in both directions.
        let (anchor, head) = (ed.offset_at(30, 12), ed.offset_at(28, 3));
        ed.select(anchor, head);
        ed.widest = 200;
        ed.scroll_to(17, 23);
        let left = ed.place();
        assert_eq!(left, place((28, 3), (30, 12), 17, 23));

        let mut again = editor(&text);
        assert_eq!(again.restore_place(&left), Fit::Exact);
        assert_eq!(again.cursor(), Selection::new(anchor, head));
        assert_eq!((again.top, again.left), (17, 23));
        assert_eq!(again.place(), left);
        assert_eq!(again.widest, 158, "measured, to know how far left can go");

        // A column in the middle of a tab is where a cursor cannot be.
        let mut again = editor(&text);
        assert_eq!(
            again.restore_place(&place((0, 7), (0, 7), 0, 0)),
            Fit::CursorMoved
        );
        assert_eq!(again.line_col(again.cursor().head), (0, 8));
        assert_eq!(
            again.widest, 0,
            "not measured when the view starts at column 1"
        );
    }

    #[test]
    fn a_place_that_is_no_longer_there_goes_to_the_nearest() {
        // Fewer lines: the last line, at the same column or its end.
        let mut ed = editor("one\ntwo\nthree");
        assert_eq!(
            ed.restore_place(&place((7, 2), (7, 2), 5, 0)),
            Fit::CursorMoved
        );
        assert_eq!(marked(&ed), "one\ntwo\nth|ree");
        assert_eq!(ed.top, 0);
        assert_eq!(
            ed.restore_place(&place((7, 20), (2, 1), 0, 0)),
            Fit::CursorMoved
        );
        assert_eq!(marked(&ed), "one\ntwo\nt[hree]");

        // A shorter line: its end.
        assert_eq!(
            ed.restore_place(&place((1, 9), (1, 9), 0, 0)),
            Fit::CursorMoved
        );
        assert_eq!(marked(&ed), "one\ntwo|\nthree");

        // An empty text has one place.
        let mut ed = editor("");
        assert_eq!(
            ed.restore_place(&place((3, 3), (0, 0), 9, 9)),
            Fit::CursorMoved
        );
        assert_eq!((marked(&ed).as_str(), ed.top, ed.left), ("|", 0, 0));
        assert_eq!(
            ed.restore_place(&place(
                (usize::MAX, usize::MAX),
                (0, 0),
                usize::MAX,
                usize::MAX
            )),
            Fit::CursorMoved
        );

        // The cursor still fits but the first line shown has gone.
        let mut ed = editor(&"x\n".repeat(30));
        assert_eq!(
            ed.restore_place(&place((2, 1), (2, 1), 40, 0)),
            Fit::ViewMoved
        );
        assert_eq!(ed.top, 21, "the last ten lines of 31");
        // A view that only has to move because the window holds more
        // lines now is not worth a word.
        assert_eq!(ed.restore_place(&place((2, 1), (2, 1), 28, 0)), Fit::Exact);
        assert_eq!(ed.top, 21);

        // Sideways the view goes no further than the widest line there is
        // now, wherever in the text that line is.
        let mut ed = editor(&format!("short\n{}\n{}", "y".repeat(100), "x\n".repeat(30)));
        assert_eq!(
            ed.restore_place(&place((20, 0), (20, 0), 15, 60)),
            Fit::Exact
        );
        assert_eq!((ed.top, ed.left), (15, 60));
        let mut ed = editor(&format!("short\n{}\n{}", "y".repeat(50), "x\n".repeat(30)));
        assert_eq!(
            ed.restore_place(&place((20, 0), (20, 0), 15, 60)),
            Fit::Exact
        );
        assert_eq!((ed.top, ed.left), (15, 50 + 1 + SIDE_MARGIN - 40));
    }

    // ---- undo and redo ----------------------------------------------------

    /// Types `text` the way a keyboard does, one character at a time.
    fn keys(ed: &mut Editor, text: &str) {
        for ch in text.chars() {
            ed.type_text(&ch.to_string());
        }
    }

    /// Undoes until nothing is left, giving the marked text after each step.
    fn undo_all(ed: &mut Editor) -> Vec<String> {
        let mut seen = Vec::new();
        while ed.undo() {
            seen.push(marked(ed));
        }
        seen
    }

    fn redo_all(ed: &mut Editor) -> Vec<String> {
        let mut seen = Vec::new();
        while ed.redo() {
            seen.push(marked(ed));
        }
        seen
    }

    /// Lets a pause pass that is just long enough to end a step.
    fn pause(ed: &mut Editor) {
        ed.now_ms += UNDO_PAUSE_MS;
    }

    #[test]
    fn typing_without_a_pause_is_one_step_however_many_words() {
        let mut ed = editor("");
        keys(&mut ed, "one two  three, four");
        assert_eq!(undo_all(&mut ed), ["|"]);
        assert!(!ed.undo(), "nothing more to take back");
        assert_eq!(marked(&ed), "|");

        // Blanks are typing like anything else, wherever they come.
        keys(&mut ed, "  x\ty z ");
        assert_eq!(undo_all(&mut ed), ["|"]);
        ed.insert("pasted");
        keys(&mut ed, " rolls");
        assert_eq!(undo_all(&mut ed), ["pasted|", "|"]);

        // So is text that arrives several characters at once, as from an
        // input method.
        for piece in ["ab", "cd ", "ef", " ", "gh ij"] {
            ed.type_text(piece);
        }
        assert_eq!(undo_all(&mut ed), ["|"]);
    }

    #[test]
    fn a_pause_ends_a_step() {
        let mut ed = editor("");
        keys(&mut ed, "one ");
        ed.now_ms += UNDO_PAUSE_MS - 1;
        keys(&mut ed, "two");
        pause(&mut ed);
        keys(&mut ed, " three");
        pause(&mut ed);
        // The pause is counted from the key before, not from the first of
        // the run: slow typing with no gap that long stays one step.
        for ch in " four".chars() {
            ed.type_text(&ch.to_string());
            ed.now_ms += UNDO_PAUSE_MS - 1;
        }
        assert_eq!(marked(&ed), "one two three four|");
        assert_eq!(
            undo_all(&mut ed),
            ["one two three|", "one two|", "|"],
            "just under the pause joins, the pause itself does not"
        );

        // The same for runs of Backspace and of Delete.
        let mut ed = editor("abcdefgh");
        ed.move_cursors(Motion::End, false);
        ed.backspace();
        ed.backspace();
        pause(&mut ed);
        ed.backspace();
        ed.move_cursors(Motion::Home, false);
        ed.delete_forward();
        pause(&mut ed);
        ed.delete_forward();
        ed.delete_forward();
        assert_eq!(marked(&ed), "|de");
        assert_eq!(
            undo_all(&mut ed),
            ["|bcde", "|abcde", "abcdef|", "abcdefgh|"]
        );

        // Only editing is timed: a pause before an undo changes nothing.
        keys(&mut ed, "xy");
        pause(&mut ed);
        assert_eq!(undo_all(&mut ed), ["abcdefgh|"]);
    }

    #[test]
    fn a_step_ends_when_the_cursor_is_moved_or_something_is_selected() {
        let mut ed = editor("");
        keys(&mut ed, "abc");
        ed.move_cursors(Motion::Left, false);
        keys(&mut ed, "X");
        ed.move_cursors(Motion::Right, false);
        keys(&mut ed, "de");
        assert_eq!(marked(&ed), "abXcde|");
        assert_eq!(undo_all(&mut ed), ["abXc|", "ab|c", "|"]);

        // Also when the cursor comes back to where it was by another way.
        keys(&mut ed, "abc");
        ed.move_cursors(Motion::Left, true);
        ed.collapse();
        ed.move_cursors(Motion::DocEnd, false);
        keys(&mut ed, "def");
        assert_eq!(undo_all(&mut ed), ["abc|", "|"]);

        // Scrolling moves no cursor, so it ends nothing.
        keys(&mut ed, "abc");
        ed.scroll_by(1, 1);
        keys(&mut ed, "def");
        assert_eq!(undo_all(&mut ed), ["|"]);

        // Something in between that needs no cursor to move.
        keys(&mut ed, "abc");
        ed.seal_undo();
        keys(&mut ed, "def");
        assert_eq!(undo_all(&mut ed), ["abc|", "|"]);
    }

    #[test]
    fn runs_of_backspace_and_of_delete_are_one_step_each() {
        let mut ed = editor("one two three");
        ed.move_cursors(Motion::End, false);
        for _ in 0..7 {
            ed.backspace();
        }
        assert_eq!(marked(&ed), "one tw|");
        keys(&mut ed, "in");
        ed.move_cursors(Motion::Home, false);
        for _ in 0..4 {
            ed.delete_forward();
        }
        ed.backspace();
        assert_eq!(marked(&ed), "|twin", "a Backspace with nothing before it");
        ed.delete_forward();
        assert_eq!(
            undo_all(&mut ed),
            ["|one twin", "one tw|", "one two three|"],
            "the Delete after the idle Backspace went with the first four"
        );

        // Backspace then Delete at the same spot are different steps.
        let mut ed = editor("abcdef");
        carets(&mut ed, &[3]);
        ed.backspace();
        ed.backspace();
        ed.delete_forward();
        ed.delete_forward();
        ed.backspace();
        assert_eq!(marked(&ed), "|f");
        assert_eq!(undo_all(&mut ed), ["a|f", "a|def", "abc|def"]);
    }

    #[test]
    fn line_breaks_are_steps_of_their_own() {
        let mut ed = editor("");
        keys(&mut ed, "  one");
        ed.newline();
        keys(&mut ed, "two");
        ed.newline();
        ed.newline();
        assert_eq!(marked(&ed), "  one\n  two\n  \n  |");
        assert_eq!(
            undo_all(&mut ed),
            [
                "  one\n  two\n  |",
                "  one\n  two|",
                "  one\n  |",
                "  one|",
                "|",
            ]
        );

        // Backspace and Delete over a line break do not join a run.
        let mut ed = editor("ab\ncd\nef");
        carets(&mut ed, &[4]);
        for _ in 0..3 {
            ed.backspace();
        }
        assert_eq!(marked(&ed), "a|d\nef");
        for _ in 0..3 {
            ed.delete_forward();
        }
        assert_eq!(marked(&ed), "a|f");
        assert_eq!(
            undo_all(&mut ed),
            [
                "a|ef",
                "a|\nef",
                "a|d\nef",
                "ab|d\nef",
                "ab\n|d\nef",
                "ab\nc|d\nef",
            ]
        );
    }

    #[test]
    fn everything_but_plain_typing_and_deleting_is_a_step_of_its_own() {
        let mut ed = editor("");
        ed.insert("pasted ");
        ed.insert("twice ");
        keys(&mut ed, "typed");
        ed.insert(" pasted");
        keys(&mut ed, "!");
        assert_eq!(
            undo_all(&mut ed),
            [
                "pasted twice typed pasted|",
                "pasted twice typed|",
                "pasted twice |",
                "pasted |",
                "|"
            ]
        );

        let mut ed = editor("one two three four\nsecond\nthird");
        ed.move_cursors(Motion::End, false);
        ed.delete_word_left();
        ed.delete_word_left();
        ed.move_cursors(Motion::Home, false);
        ed.delete_word_right();
        ed.delete_word_right();
        let lines = ed.caret_lines().unwrap();
        ed.delete_lines(lines);
        ed.insert_lines("whole line\n", &[]);
        ed.insert_lines("another\n", &[]);
        assert_eq!(marked(&ed), "whole line\nanother\n|second\nthird");
        assert_eq!(
            undo_all(&mut ed),
            [
                "whole line\n|second\nthird",
                "|second\nthird",
                "|\nsecond\nthird",
                "|two \nsecond\nthird",
                "|one two \nsecond\nthird",
                "one two three |\nsecond\nthird",
                "one two three four|\nsecond\nthird",
            ]
        );
    }

    #[test]
    fn undo_puts_the_selection_back_and_redo_the_cursor_after_the_edit() {
        let mut ed = editor("the quick brown fox");
        ed.select(4, 9);
        keys(&mut ed, "slow old");
        assert_eq!(marked(&ed), "the slow old| brown fox");
        // Typing over a selection starts a step that the typing after it joins.
        assert!(ed.undo());
        assert_eq!(marked(&ed), "the [quick] brown fox");
        assert_eq!(
            ed.cursor(),
            Selection::new(4, 9),
            "anchor and head as they were"
        );
        assert_eq!(redo_all(&mut ed), ["the slow old| brown fox"]);

        // A selection made backwards comes back backwards.
        ed.select(22, 19);
        ed.insert("pasted");
        ed.undo();
        assert_eq!(ed.cursor(), Selection::new(22, 19));
        // Removing a selection is a step of its own, whatever removes it.
        ed.backspace();
        ed.backspace();
        ed.backspace();
        assert_eq!(marked(&ed), "the slow old brow|");
        ed.select(4, 8);
        ed.delete_forward();
        ed.delete_forward();
        assert_eq!(marked(&ed), "the |old brow");
        assert_eq!(
            undo_all(&mut ed)[..4],
            [
                "the | old brow",
                "the [slow] old brow",
                "the slow old brown |",
                "the slow old brown [fox]",
            ]
        );
    }

    #[test]
    fn redo_goes_forward_until_something_new_is_edited() {
        let mut ed = editor("");
        keys(&mut ed, "one ");
        pause(&mut ed);
        keys(&mut ed, "two ");
        pause(&mut ed);
        keys(&mut ed, "three");
        assert!(!ed.redo(), "nothing was undone");
        ed.undo();
        ed.undo();
        assert_eq!(marked(&ed), "one |");
        assert!(ed.redo());
        assert_eq!(marked(&ed), "one two |");
        // What is typed after an undo or a redo is a step of its own, even
        // straight away.
        keys(&mut ed, "2");
        assert!(!ed.redo(), "the step that was undone is gone for good");
        assert_eq!(marked(&ed), "one two 2|");
        assert_eq!(undo_all(&mut ed), ["one two |", "one |", "|"]);
        assert_eq!(redo_all(&mut ed), ["one |", "one two |", "one two 2|"]);
        ed.undo();
        ed.redo();
        keys(&mut ed, "3");
        ed.undo();
        assert_eq!(marked(&ed), "one two 2|");

        // Moving about between undo and redo loses nothing.
        ed.undo();
        ed.move_cursors(Motion::DocStart, false);
        ed.select_all();
        assert!(ed.redo());
        assert_eq!(marked(&ed), "one two 2|");
    }

    #[test]
    fn a_selection_put_beside_others_is_the_one_the_view_follows() {
        let mut ed = editor("abc def ghi");
        ed.select(8, 8);
        let kept = ed.sels.clone();
        ed.select_beside(&kept, 4, 4);
        assert_eq!(marked(&ed), "abc |def |ghi");
        assert_eq!(ed.cursor().head, 4);
        let kept = ed.sels.clone();
        ed.select_beside(&kept, 11, 9);
        assert_eq!(marked(&ed), "abc |def |g[hi]");
        assert_eq!(ed.cursor(), Selection::new(11, 9));

        // It stays that one while all of them move and type.
        ed.move_cursors(Motion::Left, false);
        ed.type_text("x");
        assert_eq!(marked(&ed), "abcx| defx| gx|hi");
        assert_eq!(ed.cursor().head, 12);

        // One that touches another becomes part of it, and the view
        // follows what the two have become.
        let kept = vec![Selection::new(0, 3), Selection::caret(9)];
        ed.select_beside(&kept, 2, 2);
        assert_eq!(marked(&ed), "[abc]x defx| gxhi");
        assert_eq!(ed.cursor(), Selection::new(0, 3));
        ed.select_beside(&kept, 9, 5);
        assert_eq!(marked(&ed), "[abc]x [defx] gxhi");
        assert_eq!(ed.cursor(), Selection::new(9, 5));

        // Two that only touch are one as well.
        let mut ed = editor("abcdef");
        ed.select(0, 3);
        let kept = ed.sels.clone();
        ed.select_beside(&kept, 3, 5);
        assert_eq!(ed.sels, [Selection::new(0, 5)]);
        ed.select_beside(&kept, 5, 3);
        assert_eq!(ed.sels, [Selection::new(5, 0)]);

        // So it does when the edits of two cursors run into each other,
        // whichever of the cursors it was.
        for (main, head) in [(5, 4), (7, 4), (9, 5)] {
            let mut ed = editor("one two x");
            carets(&mut ed, &[5, 7, 9]);
            ed.select_beside(&ed.sels.clone(), main, main);
            assert_eq!(ed.sels.len(), 3);
            ed.delete_word_left();
            assert_eq!(marked(&ed), "one | |");
            assert_eq!(ed.cursor().head, head, "from {main}");
        }

        let mut ed = editor("abc def ghi");
        carets(&mut ed, &[1, 5]);
        ed.select_beside(&ed.sels.clone(), 11, 8);
        ed.select_beside(&ed.sels.clone(), 3, 3);
        ed.keep_one();
        assert_eq!(marked(&ed), "abc| def ghi");
    }

    /// What is selected, as (start, end) pairs in the order of the text.
    fn ranges(ed: &Editor) -> Vec<(usize, usize)> {
        ed.sels.iter().map(|s| (s.start(), s.end())).collect()
    }

    #[test]
    fn the_next_place_with_the_selected_text_is_selected_too() {
        let mut ed = editor("ab cab abc ab");
        ed.select(4, 6);
        assert_eq!(marked(&ed), "ab c[ab] abc ab");
        // Wherever the text is, also inside a longer word; after the
        // last place comes the first.
        assert_eq!(ed.select_next(), Next::Added);
        assert_eq!(marked(&ed), "ab c[ab] [ab]c ab");
        assert_eq!(
            ed.cursor(),
            Selection::new(7, 9),
            "the view follows the new one"
        );
        assert_eq!(ed.select_next(), Next::Added);
        assert_eq!(ed.select_next(), Next::Added);
        assert_eq!(marked(&ed), "[ab] c[ab] [ab]c [ab]");
        assert_eq!(ed.cursor(), Selection::new(0, 2));
        assert_eq!(ed.select_next(), Next::Nowhere);
        assert_eq!(ed.sels.len(), 4);
        ed.type_text("x");
        assert_eq!(marked(&ed), "x| cx| x|c x|");
        ed.undo();
        assert_eq!(marked(&ed), "[ab] c[ab] [ab]c [ab]");

        // The case must be the same, and a selection made backwards is
        // followed by ones made backwards.
        let mut ed = editor("Ab ab AB ab");
        ed.select(5, 3);
        assert_eq!(ed.select_next(), Next::Added);
        assert_eq!(ed.sels, [Selection::new(5, 3), Selection::new(11, 9)]);
        assert_eq!(ed.select_next(), Next::Nowhere);

        // Letters of more than one byte, and text over a line break.
        let mut ed = editor("über\nüber\nüber\n");
        ed.select(4, 8);
        assert_eq!(ed.select_next(), Next::Added);
        assert_eq!(marked(&ed), "übe[r\nü]be[r\nü]ber\n");
        assert_eq!(ed.select_next(), Next::Nowhere);
    }

    #[test]
    fn a_place_that_runs_into_a_selection_is_passed_over() {
        // `aa` is in `aaaa` at 0, 1 and 2: the second lies across what
        // is selected, the third touches it and would become one with it.
        let mut ed = editor("aaaa");
        ed.select(0, 2);
        assert_eq!(ed.select_next(), Next::Blocked);
        assert_eq!(marked(&ed), "[aa]aa");

        // With one character between, there is room.
        let mut ed = editor("aaaaa aaaaaaaa");
        ed.select(0, 2);
        assert_eq!(ed.select_next(), Next::Added);
        assert_eq!(marked(&ed), "[aa]a[aa] aaaaaaaa");
        assert_eq!(ed.select_next(), Next::Added);
        assert_eq!(ed.select_next(), Next::Added);
        assert_eq!(ed.select_next(), Next::Added);
        assert_eq!(marked(&ed), "[aa]a[aa] [aa]a[aa]a[aa]");
        assert_eq!(ed.select_next(), Next::Blocked);
        assert_eq!(ed.sels.len(), 5);
        ed.type_text("b");
        assert_eq!(marked(&ed), "b|ab| b|ab|ab|");

        // From the middle: the place before the selection is as much in
        // the way as the one after it, also round the end of the text.
        let mut ed = editor("aaaaaaa");
        ed.select(2, 4);
        assert_eq!(ed.select_next(), Next::Added);
        assert_eq!(marked(&ed), "aa[aa]a[aa]");
        assert_eq!(ed.select_next(), Next::Blocked);
        let mut ed = editor("aaaaaaaa");
        ed.select(6, 8);
        assert_eq!(ed.select_next(), Next::Added);
        assert_eq!(ed.select_next(), Next::Added);
        assert_eq!(marked(&ed), "[aa]a[aa]a[aa]");
        assert_eq!(ed.select_next(), Next::Blocked);

        // A text that lies across itself otherwise, and a bare cursor in
        // the way.
        let mut ed = editor("abababab ab");
        ed.select(0, 3);
        assert_eq!(ed.select_next(), Next::Added);
        assert_eq!(marked(&ed), "[aba]b[aba]b ab");
        assert_eq!(ed.select_next(), Next::Blocked);
        let mut ed = editor("ab ab ab");
        ed.sels = vec![Selection::new(0, 2), Selection::caret(5)];
        assert_eq!(ed.select_next(), Next::Added);
        assert_eq!(marked(&ed), "[ab] ab| [ab]");
        assert_eq!(ed.select_next(), Next::Blocked);
    }

    #[test]
    fn a_cursor_takes_its_word_and_then_whole_words_only() {
        let mut ed = editor("count = recount(count_all, count); count");
        ed.select(2, 2);
        assert_eq!(ed.select_next(), Next::Words);
        assert_eq!(marked(&ed), "[count] = recount(count_all, count); count");
        assert_eq!(ed.select_next(), Next::Added);
        assert_eq!(ed.select_next(), Next::Added);
        assert_eq!(
            marked(&ed),
            "[count] = recount(count_all, [count]); [count]"
        );
        assert_eq!(ed.select_next(), Next::Nowhere);

        // The same word selected by hand is looked for everywhere.
        ed.select(0, 5);
        assert_eq!(ed.select_next(), Next::Added);
        assert_eq!(marked(&ed), "[count] = re[count](count_all, count); count");

        // Whole words only lasts while Ctrl+D alone changes what is
        // selected.
        ed.select(40, 40);
        assert_eq!(ed.select_next(), Next::Words);
        ed.move_cursors(Motion::Left, true);
        assert_eq!(marked(&ed), "count = recount(count_all, count); [coun]t");
        assert_eq!(ed.select_next(), Next::Added);
        assert_eq!(marked(&ed), "[coun]t = recount(count_all, count); [coun]t");

        // The word after the cursor, or else the one before it; several
        // cursors each take theirs, and one that is at no word stays.
        let mut ed = editor("one (two) + three");
        carets(&mut ed, &[3, 5, 10, 17]);
        assert_eq!(ed.select_next(), Next::Words);
        assert_eq!(marked(&ed), "[one] ([two]) |+ [three]");
        let mut ed = editor("one (two) + three");
        carets(&mut ed, &[4, 10]);
        assert_eq!(ed.select_next(), Next::NoWord);
        assert_eq!(marked(&ed), "one |(two) |+ three");

        // Two cursors in one word are one selection.
        let mut ed = editor("one two");
        carets(&mut ed, &[4, 6]);
        assert_eq!(ed.select_next(), Next::Words);
        assert_eq!(ranges(&ed), [(4, 7)]);
    }

    #[test]
    fn the_view_goes_to_the_place_that_was_added() {
        let mut text: String = (1..=300).map(|i| format!("line {i}\n")).collect();
        text.push_str("line 7\n");
        let mut ed = editor(&text);
        let at = text.find("line 7\n").unwrap();
        ed.select(at, at + 6);
        assert_eq!(ed.select_next(), Next::Added);
        assert_eq!(ed.line_col(ed.cursor().head), (69, 6), "line 70 comes next");
        assert_eq!(ed.top, 64, "in the middle of the 10 lines in view");
        // Round the end of the text, back to the first.
        // Lines 71 to 79, and the one after line 300.
        for _ in 0..10 {
            assert_eq!(ed.select_next(), Next::Added);
        }
        assert_eq!(ed.line_col(ed.cursor().head), (300, 6));
        assert_eq!(ed.top, 292, "as far down as the view goes");
        assert_eq!(ed.select_next(), Next::Nowhere);
        assert_eq!(ed.sels.len(), 12);
    }

    #[test]
    fn the_next_place_is_the_one_found_a_byte_at_a_time() {
        use crate::rope::tests::Rng;
        for seed in 1..=400u64 {
            let mut rng = Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15));
            let letters = ["a", "a", "b", "ab", " ", "é", "\n"];
            let text: String = (0..rng.below(60) + 2)
                .map(|_| letters[rng.below(letters.len())])
                .collect();
            let starts: Vec<usize> = text.char_indices().map(|(at, _)| at).collect();
            let start = starts[rng.below(starts.len())];
            let end = text[start..]
                .char_indices()
                .map(|(at, c)| start + at + c.len_utf8())
                .nth(rng.below(3))
                .unwrap_or(text.len());
            let what = &text[start..end];
            let mut ed = editor(&text);
            ed.select(start, end);
            let mut have = vec![(start, end)];
            let mut last = start;
            loop {
                // Every place the text is at, from the one after the
                // selection that was made last, round the end.
                let free = (1..=text.len())
                    .map(|step| (last + step) % text.len())
                    .filter(|&at| text.is_char_boundary(at) && text[at..].starts_with(what))
                    .map(|at| (at, at + what.len()))
                    .find(|hit| have.iter().all(|sel| hit.0 > sel.1 || sel.0 > hit.1));
                let came = ed.select_next();
                let Some(hit) = free else {
                    assert!(
                        matches!(came, Next::Nowhere | Next::Blocked),
                        "seed {seed}: {came:?} in {text:?} with {have:?}"
                    );
                    let elsewhere = starts.iter().any(|&at| {
                        text[at..].starts_with(what) && !have.contains(&(at, at + what.len()))
                    });
                    assert_eq!(
                        came == Next::Blocked,
                        elsewhere,
                        "seed {seed}: {text:?} {have:?}"
                    );
                    break;
                };
                assert_eq!(came, Next::Added, "seed {seed}: {text:?} with {have:?}");
                have.push(hit);
                last = hit.0;
                let mut sorted = have.clone();
                sorted.sort();
                assert_eq!(ranges(&ed), sorted, "seed {seed}: {text:?}, {what:?}");
                assert_eq!((ed.cursor().start(), ed.cursor().end()), hit);
            }
        }
    }

    #[test]
    fn a_cursor_is_added_on_the_line_below_or_above_in_the_same_column() {
        let mut ed = editor("abcdef\nab\n\nabcdef\nxy");
        ed.select(4, 4);
        assert!(ed.add_cursors(true));
        // A line that is shorter has it at its end, an empty one at its
        // start, and the next that is long enough in the column again.
        assert_eq!(marked(&ed), "abcd|ef\nab|\n\nabcdef\nxy");
        assert!(ed.add_cursors(true));
        assert_eq!(marked(&ed), "abcd|ef\nab|\n|\nabcdef\nxy");
        assert!(ed.add_cursors(true));
        assert_eq!(marked(&ed), "abcd|ef\nab|\n|\nabcd|ef\nxy");
        assert!(ed.add_cursors(true));
        assert_eq!(marked(&ed), "abcd|ef\nab|\n|\nabcd|ef\nxy|");
        assert_eq!(ed.cursor().head, 20, "the view follows the lowest");
        // Below the last line there is no line: nothing is added, and no
        // two are in one place however often it is pressed.
        for _ in 0..3 {
            assert!(!ed.add_cursors(true));
        }
        assert_eq!(ed.sels.len(), 5);
        assert_eq!(marked(&ed), "abcd|ef\nab|\n|\nabcd|ef\nxy|");
        ed.type_text("-");
        assert_eq!(marked(&ed), "abcd-|ef\nab-|\n-|\nabcd-|ef\nxy-|");

        // Upwards the same, from the last line to the first.
        let mut ed = editor("abcdef\nab\n\nabcdef\nxyz");
        ed.select(21, 21);
        for _ in 0..4 {
            assert!(ed.add_cursors(false));
        }
        assert_eq!(marked(&ed), "abc|def\nab|\n|\nabc|def\nxyz|");
        assert_eq!(ed.cursor().head, 3);
        assert!(!ed.add_cursors(false));
        assert_eq!(ed.sels.len(), 5);
        // Down again from all five adds nothing either: every place a
        // new one would come to has one.
        assert!(!ed.add_cursors(true));
        assert_eq!(marked(&ed), "abc|def\nab|\n|\nabc|def\nxyz|");

        // One line of a text has neither.
        let mut ed = editor("only");
        assert!(!ed.add_cursors(true));
        assert!(!ed.add_cursors(false));
        assert_eq!(marked(&ed), "|only");

        // A last line that is empty is a line.
        let mut ed = editor("ab\n");
        ed.select(1, 1);
        assert!(ed.add_cursors(true));
        assert_eq!(marked(&ed), "a|b\n|");
    }

    #[test]
    fn every_cursor_gets_one_below_and_those_that_meet_are_one() {
        // Two that are apart each get their own.
        let mut ed = editor("one\ntwo\nthree\nfour\nfive\nsix");
        carets(&mut ed, &[1, 15]);
        assert!(ed.add_cursors(true));
        assert_eq!(marked(&ed), "o|ne\nt|wo\nthree\nf|our\nf|ive\nsix");
        assert_eq!(ed.line_col(ed.cursor().head), (4, 1), "the lowest new one");
        assert!(ed.add_cursors(true));
        assert_eq!(marked(&ed), "o|ne\nt|wo\nt|hree\nf|our\nf|ive\ns|ix");
        // The first run has reached the second, in the same column.
        assert!(!ed.add_cursors(true));
        assert_eq!(ed.sels.len(), 6);
        // With one of two on the last line, the view goes to the new
        // one under the other.
        let mut ed = editor("one\ntwo\nthree\nfour");
        carets(&mut ed, &[1, 15]);
        assert!(ed.add_cursors(true));
        assert_eq!(marked(&ed), "o|ne\nt|wo\nthree\nf|our");
        assert_eq!(ed.line_col(ed.cursor().head), (1, 1));

        // Two in one line that come to the same end of a shorter line
        // are one there, in the column of the first from then on.
        let mut ed = editor("abcdefgh\nab\nabcdefgh");
        carets(&mut ed, &[3, 6]);
        assert!(ed.add_cursors(true));
        assert_eq!(marked(&ed), "abc|def|gh\nab|\nabcdefgh");
        assert!(ed.add_cursors(true));
        assert_eq!(marked(&ed), "abc|def|gh\nab|\nabc|defgh");

        // The column is counted in cells, so a tab is passed as a tab,
        // and a place in the middle of one goes to its nearer side.
        let mut ed = editor("abcdefgh\n\tx\n\t\t\nabcdefgh");
        ed.select(5, 5);
        for _ in 0..3 {
            assert!(ed.add_cursors(true));
        }
        assert_eq!(marked(&ed), "abcde|fgh\n\tx|\n\t|\t\nabcde|fgh");

        // A selection gets a bare cursor under its own cursor, and one
        // that would come into a selection is part of it.
        let mut ed = editor("abcdef\nabcdef\nabcdef");
        ed.select(1, 4);
        assert!(ed.add_cursors(true));
        assert_eq!(marked(&ed), "a[bcd]ef\nabcd|ef\nabcdef");
        let mut ed = editor("abcdef\nabcdef\nabcdef");
        ed.select(12, 2);
        assert!(!ed.add_cursors(true));
        assert_eq!(marked(&ed), "ab[cdef\nabcde]f\nabcdef");

        // The column kept is the one a cursor has from moving down
        // through a shorter line.
        let mut ed = editor("abcdef\nab\nabcdef\nabcdef");
        ed.select(5, 5);
        ed.move_cursors(Motion::Down, false);
        assert_eq!(marked(&ed), "abcdef\nab|\nabcdef\nabcdef");
        assert!(ed.add_cursors(true));
        assert!(ed.add_cursors(true));
        assert_eq!(marked(&ed), "abcdef\nab|\nabcde|f\nabcde|f");
        // And after typing, the one each cursor is in.
        ed.type_text("-");
        assert!(ed.add_cursors(false));
        assert_eq!(marked(&ed), "abc|def\nab-|\nabcde-|f\nabcde-|f");
    }

    #[test]
    fn the_view_goes_down_with_the_cursors_that_are_added() {
        let text: String = (1..=40).map(|i| format!("line {i}\n")).collect();
        let mut ed = editor(&text);
        ed.select(2, 2);
        for _ in 0..9 {
            ed.add_cursors(true);
        }
        assert_eq!(ed.top, 0);
        ed.add_cursors(true);
        assert_eq!(ed.top, 1, "the eleventh line is brought into view");
        assert_eq!(ed.line_col(ed.cursor().head), (10, 2));
        for _ in 0..40 {
            ed.add_cursors(true);
        }
        assert_eq!(
            ed.sels.len(),
            41,
            "one on each line, the empty last one too"
        );
        assert_eq!(ed.top, 31);
        // Upwards the view goes to the highest, though that line had
        // its cursor already.
        assert!(!ed.add_cursors(false));
        assert_eq!(ed.sels.len(), 41);
        assert_eq!(ed.line_col(ed.cursor().head), (0, 2));
        assert_eq!(ed.top, 0);
        // Undo comes back to all of them.
        ed.type_text("x");
        ed.select(0, 0);
        ed.undo();
        assert_eq!(ed.sels.len(), 41);
    }

    #[test]
    fn the_line_of_the_cursor_moves_down_and_up() {
        let mut ed = editor("one\ntwo\nthree\nfour");
        ed.select(5, 5);
        assert!(ed.move_lines(true));
        assert_eq!(marked(&ed), "one\nthree\nt|wo\nfour");
        assert!(ed.move_lines(true));
        assert_eq!(marked(&ed), "one\nthree\nfour\nt|wo");
        // It is the last line now, and stays that.
        let version = ed.doc.version();
        assert!(!ed.move_lines(true));
        assert_eq!(marked(&ed), "one\nthree\nfour\nt|wo");
        assert_eq!(ed.doc.version(), version);
        for _ in 0..3 {
            assert!(ed.move_lines(false));
        }
        assert_eq!(marked(&ed), "t|wo\none\nthree\nfour");
        assert!(!ed.move_lines(false));
        assert_eq!(marked(&ed), "t|wo\none\nthree\nfour");

        // Every press is a step of undo, and what did nothing is none.
        for _ in 0..3 {
            assert!(ed.undo());
        }
        assert_eq!(marked(&ed), "one\nthree\nfour\nt|wo");
        assert!(ed.undo());
        assert!(ed.undo());
        assert_eq!(marked(&ed), "one\nt|wo\nthree\nfour");
        assert!(!ed.undo());
        assert!(ed.redo());
        assert_eq!(marked(&ed), "one\nthree\nt|wo\nfour");

        // A text of one line has nowhere to move it, and is not changed.
        let mut ed = editor("only");
        assert!(!ed.move_lines(true));
        assert!(!ed.move_lines(false));
        assert!(!ed.doc.modified);

        // The line breaks stay between the lines: the last line has
        // none after it, whichever line that is.
        let mut ed = editor("one\ntwo");
        assert!(ed.move_lines(true));
        assert_eq!(marked(&ed), "two\n|one");
        assert!(ed.move_lines(false));
        assert_eq!(marked(&ed), "|one\ntwo");
        // After a last line break there is an empty line, a line like
        // any other.
        let mut ed = editor("one\ntwo\n");
        ed.select(6, 6);
        assert!(ed.move_lines(true));
        assert_eq!(marked(&ed), "one\n\ntw|o");
        assert!(!ed.move_lines(true));
        assert!(ed.move_lines(false));
        assert_eq!(marked(&ed), "one\ntw|o\n");

        // An empty line moves, and lines move past empty ones.
        let mut ed = editor("one\n\nthree");
        ed.select(4, 4);
        assert!(ed.move_lines(true));
        assert_eq!(marked(&ed), "one\nthree\n|");
        assert!(ed.move_lines(false));
        assert!(ed.move_lines(false));
        assert_eq!(marked(&ed), "|\none\nthree");
    }

    #[test]
    fn a_line_with_several_cursors_moves_once() {
        let mut ed = editor("one\ntwo words\nthree\nfour");
        carets(&mut ed, &[5, 8, 13]);
        assert!(ed.move_lines(true));
        assert_eq!(marked(&ed), "one\nthree\nt|wo |words|\nfour");
        assert!(ed.move_lines(true));
        assert_eq!(marked(&ed), "one\nthree\nfour\nt|wo |words|");
        assert!(!ed.move_lines(true));
        for _ in 0..3 {
            assert!(ed.move_lines(false));
        }
        assert_eq!(marked(&ed), "t|wo |words|\none\nthree\nfour");
        // What is typed then goes in at all three.
        ed.type_text("*");
        assert_eq!(text(&ed), "t*wo *words*\none\nthree\nfour");

        // A selection and a cursor on the same line.
        let mut ed = editor("one\ntwo words\nthree");
        ed.sels = vec![Selection::new(7, 4), Selection::caret(11)];
        assert!(ed.move_lines(false));
        assert_eq!(marked(&ed), "[two] wor|ds\none\nthree");
        assert_eq!(
            ed.sels[0],
            Selection::new(3, 0),
            "the cursor is at its start"
        );
    }

    #[test]
    fn lines_that_follow_each_other_move_as_one_block() {
        // Cursors on two neighbouring lines: the two do not change
        // places, they pass the next line together.
        let mut ed = editor("one\ntwo\nthree\nfour\nfive");
        carets(&mut ed, &[5, 9]);
        assert!(ed.move_lines(true));
        assert_eq!(marked(&ed), "one\nfour\nt|wo\nt|hree\nfive");
        assert!(ed.move_lines(false));
        assert!(ed.move_lines(false));
        assert_eq!(marked(&ed), "t|wo\nt|hree\none\nfour\nfive");

        // A selection over lines takes all of them, the line it ends in
        // too, and is still what is selected.
        let mut ed = editor("one\ntwo\nthree\nfour\nfive");
        ed.select(5, 10);
        assert!(ed.move_lines(true));
        assert_eq!(marked(&ed), "one\nfour\nt[wo\nth]ree\nfive");
        assert!(ed.move_lines(true));
        assert_eq!(marked(&ed), "one\nfour\nfive\nt[wo\nth]ree");
        assert!(!ed.move_lines(true));

        // One that ends at the very start of a line does not reach that
        // line: whole lines picked out, with their line breaks.
        let mut ed = editor("one\ntwo\nthree\nfour\nfive");
        ed.select(4, 14);
        assert!(ed.move_lines(true));
        assert_eq!(marked(&ed), "one\nfour\n[two\nthree\n]five");
        assert!(ed.move_lines(false));
        assert!(ed.move_lines(false));
        assert_eq!(marked(&ed), "[two\nthree\n]one\nfour\nfive");
        // As the last lines of the text they have no line break after
        // them to be part of it.
        for _ in 0..3 {
            assert!(ed.move_lines(true));
        }
        assert_eq!(marked(&ed), "one\nfour\nfive\n[two\nthree]");
        assert!(ed.move_lines(false));
        assert_eq!(marked(&ed), "one\nfour\n[two\nthree]\nfive");
    }

    #[test]
    fn blocks_that_are_apart_each_pass_a_line() {
        let whole = "one\ntwo\nthree\nfour\nfive\nsix";
        let mut ed = editor(whole);
        carets(&mut ed, &[1, 9, 15]);
        ed.main = 2;
        assert!(ed.move_lines(true));
        assert_eq!(marked(&ed), "two\no|ne\nfive\nt|hree\nf|our\nsix");
        assert_eq!(
            ed.line_col(ed.cursor().head),
            (4, 1),
            "still the same cursor"
        );
        assert!(ed.move_lines(true));
        assert_eq!(marked(&ed), "two\nfive\no|ne\nsix\nt|hree\nf|our");

        // The lower block is at the end: the upper one stays as well,
        // and the way back gives the text that was there.
        assert!(!ed.move_lines(true));
        assert_eq!(marked(&ed), "two\nfive\no|ne\nsix\nt|hree\nf|our");
        assert!(ed.move_lines(false));
        assert!(ed.move_lines(false));
        assert_eq!(marked(&ed), "o|ne\ntwo\nt|hree\nf|our\nfive\nsix");
        assert_eq!(text(&ed), whole);
        assert!(!ed.move_lines(false));
        assert_eq!(text(&ed), whole);

        // With one line between two blocks, that line is passed by the
        // upper one going down and by the lower one going up.
        let mut ed = editor("one\ntwo\nthree\nfour");
        carets(&mut ed, &[0, 8]);
        assert!(ed.move_lines(true));
        assert_eq!(marked(&ed), "two\n|one\nfour\n|three");
        let mut ed = editor("one\ntwo\nthree\nfour");
        carets(&mut ed, &[4, 14]);
        assert!(ed.move_lines(false));
        assert_eq!(marked(&ed), "|two\none\n|four\nthree");
    }

    #[test]
    fn the_view_goes_with_a_line_that_moves_out_of_it() {
        let lines: Vec<String> = (1..=40).map(|n| format!("line {n}")).collect();
        let mut ed = editor(&lines.join("\n"));
        let at = ed.offset_at(9, 2);
        ed.select(at, at);
        assert_eq!(ed.top, 0);
        assert!(ed.move_lines(true));
        assert_eq!(ed.line_col(ed.cursor().head), (10, 2));
        assert_eq!(ed.top, 1);
        for _ in 0..3 {
            assert!(ed.move_lines(false));
        }
        assert_eq!(ed.top, 1);
        for _ in 0..7 {
            assert!(ed.move_lines(false));
        }
        assert_eq!(ed.line_col(ed.cursor().head), (0, 2));
        assert_eq!(ed.top, 0);
    }

    /// The two ends of a selection, each as (line, byte in the line).
    type Ends = ((usize, usize), (usize, usize));

    /// What `move_lines` should make of `lines` and of `sels`, worked
    /// out on the list of lines; `None` when nothing may move.
    fn lines_moved(lines: &[&str], sels: &[Ends], down: bool) -> Option<(Vec<String>, Vec<Ends>)> {
        let mut touched = vec![false; lines.len()];
        for &(a, b) in sels {
            let (first, last) = (a.min(b), a.max(b));
            let to = if last.0 > first.0 && last.1 == 0 {
                last.0 - 1
            } else {
                last.0
            };
            touched[first.0..=to].fill(true);
        }
        if touched[if down { lines.len() - 1 } else { 0 }] {
            return None;
        }
        // The line after each run of touched lines goes in front of the
        // run, or the line before it behind.
        let mut new: Vec<String> = Vec::new();
        let mut at = 0;
        while at < lines.len() {
            let from = if down || touched[at] { at } else { at + 1 };
            let mut to = from;
            while to < lines.len() && touched[to] {
                to += 1;
            }
            let run = lines[from..to].iter().map(|line| line.to_string());
            if to == from {
                new.push(lines[at].to_string());
                at += 1;
            } else if down {
                new.push(lines[to].to_string());
                new.extend(run);
                at = to + 1;
            } else {
                new.extend(run);
                new.push(lines[at].to_string());
                at = to;
            }
        }
        let step = |(line, byte): (usize, usize)| {
            let line = if down { line + 1 } else { line - 1 };
            if line == lines.len() {
                // Past the last line: the end of the text.
                (line - 1, new[line - 1].len())
            } else {
                (line, byte)
            }
        };
        let sels = sels.iter().map(|&(a, b)| (step(a), step(b))).collect();
        Some((new, sels))
    }

    #[test]
    fn lines_move_as_they_do_in_a_list_of_lines() {
        use crate::rope::tests::Rng;
        let words = ["", "a", "bb", "é", "\tc d", "eee  "];
        for seed in 1..=600u64 {
            let mut rng = Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15));
            let lines: Vec<&str> = (0..rng.below(9) + 1)
                .map(|_| words[rng.below(words.len())])
                .collect();
            let whole = lines.join("\n");
            let mut ed = editor(&whole);
            // A few cursors and selections, wherever they fall.
            let places: Vec<usize> = (0..=whole.len())
                .filter(|&at| whole.is_char_boundary(at))
                .collect();
            let mut picked: Vec<usize> = (0..2 * (rng.below(3) + 1))
                .map(|_| places[rng.below(places.len())])
                .collect();
            picked.sort();
            ed.sels = picked
                .chunks(2)
                .map(|ends| match rng.below(3) {
                    0 => Selection::caret(ends[0]),
                    1 => Selection::new(ends[0], ends[1]),
                    _ => Selection::new(ends[1], ends[0]),
                })
                .collect();
            ed.normalize();

            for round in 0..6 {
                let down = rng.below(2) == 0;
                let before_text = text(&ed);
                let before: Vec<&str> = before_text.split('\n').collect();
                let place = |ed: &Editor, at: usize| {
                    let line = ed.doc.text.byte_to_line(at);
                    (line, at - ed.doc.text.line_to_byte(line))
                };
                let ends: Vec<Ends> = ed
                    .sels
                    .iter()
                    .map(|sel| (place(&ed, sel.anchor), place(&ed, sel.head)))
                    .collect();
                let marks = marked(&ed);
                let said = ed.move_lines(down);
                let wanted = lines_moved(&before, &ends, down);
                let case = format!("seed {seed} round {round} down {down}: {marks:?}");
                assert_eq!(said, wanted.is_some(), "{case}");
                let Some((new, sels)) = wanted else {
                    assert_eq!(marked(&ed), marks, "{case}");
                    continue;
                };
                assert_eq!(text(&ed), new.join("\n"), "{case}");
                let now: Vec<Ends> = ed
                    .sels
                    .iter()
                    .map(|sel| (place(&ed, sel.anchor), place(&ed, sel.head)))
                    .collect();
                assert_eq!(now, sels, "{case}");
                // And the other key puts the text back. The one case
                // where it does not: lines selected with the line break
                // after them, the last of them empty, that have become
                // the end of the text. Nothing is after that empty line
                // to select, so it is no longer one of them.
                let last = before.len() - 1;
                let left_behind = down
                    && before[last - 1].is_empty()
                    && ends.iter().any(|&(a, b)| a != b && a.max(b) == (last, 0));
                let mut back = editor(&text(&ed));
                back.sels = ed.sels.clone();
                assert!(back.move_lines(!down), "{case}");
                if !left_behind {
                    assert_eq!(text(&back), before_text, "{case}");
                }
            }
        }
    }

    #[test]
    fn the_line_of_the_cursor_is_copied_below_it() {
        let mut ed = editor("one\ntwo\nthree");
        ed.select(5, 5);
        ed.duplicate_lines();
        assert_eq!(marked(&ed), "one\ntwo\nt|wo\nthree");
        ed.duplicate_lines();
        assert_eq!(marked(&ed), "one\ntwo\ntwo\nt|wo\nthree");
        // What is typed goes into the copy.
        ed.type_text("*");
        assert_eq!(marked(&ed), "one\ntwo\ntwo\nt*|wo\nthree");
        // Every press is a step of undo.
        assert!(ed.undo());
        assert!(ed.undo());
        assert_eq!(marked(&ed), "one\ntwo\nt|wo\nthree");
        assert!(ed.undo());
        assert_eq!(marked(&ed), "one\nt|wo\nthree");
        assert!(!ed.undo());
        assert!(ed.redo());
        assert_eq!(marked(&ed), "one\ntwo\nt|wo\nthree");

        // The last line has no line break after it; its copy has none
        // either, and one is between the two.
        let mut ed = editor("one\ntwo");
        ed.select(7, 7);
        ed.duplicate_lines();
        assert_eq!(marked(&ed), "one\ntwo\ntwo|");
        let mut ed = editor("only");
        ed.duplicate_lines();
        assert_eq!(marked(&ed), "only\n|only");
        // An empty line, in the text, at its end and all there is.
        let mut ed = editor("one\n\nthree");
        ed.select(4, 4);
        ed.duplicate_lines();
        assert_eq!(marked(&ed), "one\n\n|\nthree");
        let mut ed = editor("one\n");
        ed.select(4, 4);
        ed.duplicate_lines();
        assert_eq!(marked(&ed), "one\n\n|");
        let mut ed = editor("");
        ed.duplicate_lines();
        assert_eq!(marked(&ed), "\n|");
        assert!(ed.doc.modified);
    }

    #[test]
    fn a_line_with_several_cursors_is_copied_once() {
        let mut ed = editor("one\ntwo words\nthree");
        carets(&mut ed, &[5, 8, 13]);
        ed.duplicate_lines();
        assert_eq!(marked(&ed), "one\ntwo words\nt|wo |words|\nthree");
        ed.duplicate_lines();
        assert_eq!(
            marked(&ed),
            "one\ntwo words\ntwo words\nt|wo |words|\nthree"
        );
        ed.type_text("*");
        assert_eq!(text(&ed), "one\ntwo words\ntwo words\nt*wo *words*\nthree");

        // A selection and a cursor on the same line: what is selected
        // is selected in the copy, the same way round.
        let mut ed = editor("one\ntwo words\nthree");
        ed.sels = vec![Selection::new(7, 4), Selection::caret(11)];
        ed.duplicate_lines();
        assert_eq!(marked(&ed), "one\ntwo words\n[two] wor|ds\nthree");
        assert_eq!(ed.sels[0], Selection::new(17, 14));
    }

    #[test]
    fn lines_that_follow_each_other_are_copied_as_one_block() {
        // Cursors on two neighbouring lines: the copy of both is under
        // both, not each line under itself.
        let mut ed = editor("one\ntwo\nthree\nfour");
        carets(&mut ed, &[5, 9]);
        ed.duplicate_lines();
        assert_eq!(marked(&ed), "one\ntwo\nthree\nt|wo\nt|hree\nfour");

        // A selection over lines takes all of them, the line it ends in
        // too.
        let mut ed = editor("one\ntwo\nthree\nfour");
        ed.select(5, 10);
        ed.duplicate_lines();
        assert_eq!(marked(&ed), "one\ntwo\nthree\nt[wo\nth]ree\nfour");

        // One that ends at the very start of a line does not reach that
        // line: whole lines picked out, with their line breaks.
        let mut ed = editor("one\ntwo\nthree\nfour");
        ed.select(4, 14);
        ed.duplicate_lines();
        assert_eq!(marked(&ed), "one\ntwo\nthree\n[two\nthree\n]four");
        // The same at the end of a text that ends in a line break.
        let mut ed = editor("one\ntwo\n");
        ed.select(4, 8);
        ed.duplicate_lines();
        assert_eq!(marked(&ed), "one\ntwo\n[two\n]");
        // All of the text.
        let mut ed = editor("one\ntwo");
        ed.select_all();
        ed.duplicate_lines();
        assert_eq!(marked(&ed), "one\ntwo\n[one\ntwo]");
    }

    #[test]
    fn blocks_that_are_apart_are_each_copied_below_themselves() {
        let mut ed = editor("one\ntwo\nthree\nfour\nfive");
        carets(&mut ed, &[1, 9, 15]);
        ed.main = 0;
        ed.duplicate_lines();
        assert_eq!(
            marked(&ed),
            "one\no|ne\ntwo\nthree\nfour\nt|hree\nf|our\nfive"
        );
        assert_eq!(
            ed.line_col(ed.cursor().head),
            (1, 1),
            "still the same cursor"
        );
        // With one line between them.
        let mut ed = editor("one\ntwo\nthree");
        carets(&mut ed, &[0, 8]);
        ed.duplicate_lines();
        assert_eq!(marked(&ed), "one\n|one\ntwo\nthree\n|three");
        assert!(ed.undo());
        assert_eq!(marked(&ed), "|one\ntwo\n|three");
    }

    #[test]
    fn the_view_goes_to_the_copy_of_a_line() {
        let lines: Vec<String> = (1..=40).map(|n| format!("line {n}")).collect();
        let mut ed = editor(&lines.join("\n"));
        let at = ed.offset_at(9, 2);
        ed.select(at, at);
        assert_eq!(ed.top, 0);
        ed.duplicate_lines();
        assert_eq!(ed.line_col(ed.cursor().head), (10, 2));
        assert_eq!(ed.top, 1);
        assert_eq!(ed.doc.text.line_count(), 41);
    }

    #[test]
    fn lines_are_copied_as_they_are_in_a_list_of_lines() {
        use crate::rope::tests::Rng;
        let words = ["", "a", "bb", "é", "\tc d", "eee  "];
        for seed in 1..=600u64 {
            let mut rng = Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15));
            let lines: Vec<&str> = (0..rng.below(9) + 1)
                .map(|_| words[rng.below(words.len())])
                .collect();
            let whole = lines.join("\n");
            let mut ed = editor(&whole);
            let places: Vec<usize> = (0..=whole.len())
                .filter(|&at| whole.is_char_boundary(at))
                .collect();
            let mut picked: Vec<usize> = (0..2 * (rng.below(3) + 1))
                .map(|_| places[rng.below(places.len())])
                .collect();
            picked.sort();
            ed.sels = picked
                .chunks(2)
                .map(|ends| match rng.below(3) {
                    0 => Selection::caret(ends[0]),
                    1 => Selection::new(ends[0], ends[1]),
                    _ => Selection::new(ends[1], ends[0]),
                })
                .collect();
            ed.normalize();

            for round in 0..3 {
                let before_text = text(&ed);
                let before: Vec<&str> = before_text.split('\n').collect();
                let place = |ed: &Editor, at: usize| {
                    let line = ed.doc.text.byte_to_line(at);
                    (line, at - ed.doc.text.line_to_byte(line))
                };
                let ends: Vec<Ends> = ed
                    .sels
                    .iter()
                    .map(|sel| (place(&ed, sel.anchor), place(&ed, sel.head)))
                    .collect();
                let case = format!("seed {seed} round {round}: {:?}", marked(&ed));

                // On the list: every run of touched lines once more
                // after itself, and each selection as many lines down
                // as were copied up to the end of its own run.
                let mut touched = vec![false; before.len()];
                for &(a, b) in &ends {
                    let (first, last) = (a.min(b), a.max(b));
                    let to = last.0 - usize::from(last.0 > first.0 && last.1 == 0);
                    touched[first.0..=to].fill(true);
                }
                let mut new: Vec<&str> = Vec::new();
                let mut down = vec![0; before.len()];
                let (mut at, mut copied) = (0, 0);
                while at < before.len() {
                    let mut to = at;
                    while to < before.len() && touched[to] {
                        to += 1;
                    }
                    if to == at {
                        down[at] = copied;
                        new.push(before[at]);
                        at += 1;
                    } else {
                        copied += to - at;
                        down[at..to].fill(copied);
                        new.extend(&before[at..to]);
                        new.extend(&before[at..to]);
                        at = to;
                    }
                }
                let wanted: Vec<Ends> = ends
                    .iter()
                    .map(|&(a, b)| {
                        // An end at the start of the line after the
                        // run goes with the run it closes.
                        let run = down[a.min(b).0];
                        ((a.0 + run, a.1), (b.0 + run, b.1))
                    })
                    .collect();

                ed.duplicate_lines();
                assert_eq!(text(&ed), new.join("\n"), "{case}");
                let now: Vec<Ends> = ed
                    .sels
                    .iter()
                    .map(|sel| (place(&ed, sel.anchor), place(&ed, sel.head)))
                    .collect();
                assert_eq!(now, wanted, "{case}");
                assert!(ed.undo(), "{case}");
                assert_eq!(text(&ed), before_text, "{case}");
                assert!(ed.redo(), "{case}");
            }
        }
    }

    #[test]
    fn undo_and_redo_go_back_to_the_cursor_the_view_followed() {
        let mut ed = editor("one\ntwo\nthree");
        ed.type_text("a");
        ed.select(1, 1);
        ed.select_beside(&ed.sels.clone(), 9, 9);
        ed.select_beside(&ed.sels.clone(), 5, 5);
        ed.type_text("b");
        assert_eq!(marked(&ed), "ab|one\nb|two\nb|three");
        assert_eq!(ed.cursor().head, 7);
        ed.select(0, 0);
        ed.undo();
        assert_eq!(marked(&ed), "a|one\n|two\n|three");
        assert_eq!(ed.cursor().head, 5);
        ed.undo();
        assert_eq!(marked(&ed), "|one\ntwo\nthree");
        ed.redo();
        ed.redo();
        assert_eq!(marked(&ed), "ab|one\nb|two\nb|three");
        assert_eq!(ed.cursor().head, 7);
    }

    #[test]
    fn several_cursors_are_undone_together() {
        let mut ed = editor("a\nb\nc");
        carets(&mut ed, &[1, 3, 5]);
        keys(&mut ed, "x y");
        assert_eq!(marked(&ed), "ax y|\nbx y|\ncx y|");
        ed.backspace();
        assert_eq!(undo_all(&mut ed), ["ax y|\nbx y|\ncx y|", "a|\nb|\nc|"]);
        assert_eq!(ed.sels.len(), 3);
    }

    #[test]
    fn line_ends_of_both_kinds_stay_as_they_are_through_the_commands() {
        fn saved(ed: &Editor) -> String {
            let mut out = Vec::new();
            ed.doc.write_to(&mut out).unwrap();
            String::from_utf8(out).unwrap()
        }
        // A Windows file in which one line ends as on Unix. No line has
        // a CR in it for the cursor to get behind.
        let file = "one\r\ntwo\nthree\r\nfour\r\n";
        let mut ed = editor(file);
        assert_eq!(marked(&ed), "|one\ntwo\nthree\nfour\n");
        ed.move_cursors(Motion::End, false);
        keys(&mut ed, "!");
        ed.newline();
        keys(&mut ed, "new");
        assert_eq!(saved(&ed), "one!\r\nnew\r\ntwo\nthree\r\nfour\r\n");
        // What is pasted gets the file's line ends, whichever it had.
        ed.insert("a\r\nb\nc");
        let pasted = "one!\r\nnewa\r\nb\r\nc\r\ntwo\nthree\r\nfour\r\n";
        assert_eq!(saved(&ed), pasted);
        // The odd line keeps its end when it is typed in and copied; the
        // copy is a new line.
        ed.move_cursors(Motion::Down, false);
        keys(&mut ed, "-");
        assert_eq!(saved(&ed), pasted.replace("two", "t-wo"));
        ed.duplicate_lines();
        let copied = pasted.replace("two\n", "t-wo\nt-wo\r\n");
        assert_eq!(saved(&ed), copied);
        // Two lines made one lose the line end between them.
        ed.move_cursors(Motion::End, false);
        ed.delete_forward();
        assert_eq!(saved(&ed), copied.replace("t-wo\r\nthree", "t-wothree"));
        // A line moved past others leaves the rest as they are.
        ed.move_cursors(Motion::DocEnd, false);
        ed.move_cursors(Motion::Up, false);
        assert!(ed.move_lines(false));
        let moved = "one!\r\nnewa\r\nb\r\nc\r\nt-wo\nfour\r\nt-wothree\r\n";
        assert_eq!(saved(&ed), moved);
        // Undo goes back to the file byte for byte, and redo forth again.
        while ed.undo() {}
        assert_eq!(saved(&ed), file);
        assert!(!ed.doc.modified);
        while ed.redo() {}
        assert_eq!(saved(&ed), moved);

        // All of them made one kind is a step of undo like any other,
        // and a line break after it is of that kind.
        assert!(ed.convert_line_ends(false));
        assert!(!ed.convert_line_ends(false), "they are already");
        ed.newline();
        assert_eq!(
            saved(&ed),
            moved.replace("\r\n", "\n").replace("four\n", "\nfour\n")
        );
        ed.undo();
        assert_eq!(saved(&ed), moved.replace("\r\n", "\n"));
        ed.undo();
        assert_eq!(saved(&ed), moved);
        assert!(ed.convert_line_ends(true));
        assert_eq!(saved(&ed), moved.replace("t-wo\n", "t-wo\r\n"));
        while ed.undo() {}
        assert_eq!(saved(&ed), file);
        assert!(!ed.doc.modified);
        while ed.redo() {}
        assert_eq!(saved(&ed), moved.replace("t-wo\n", "t-wo\r\n"));

        // A copy of the last line, which has no line end, gets the file's.
        let file = "one\ntwo\r\nthree\nlast";
        let mut ed = editor(file);
        ed.move_cursors(Motion::DocEnd, false);
        ed.duplicate_lines();
        assert_eq!(saved(&ed), "one\ntwo\r\nthree\nlast\nlast");
        ed.undo();
        assert_eq!(saved(&ed), file);
    }

    #[test]
    fn undoing_back_to_the_saved_text_makes_the_document_unmodified() {
        use crate::document::tests::TestDir;
        let dir = TestDir::new("undo-saved");
        let path = dir.file("a.txt");
        std::fs::write(&path, "start").unwrap();
        let mut ed = Editor::new(Document::open(&path).unwrap());
        ed.rows = 10;
        ed.cols = 40;
        ed.move_cursors(Motion::End, false);
        keys(&mut ed, " one");
        assert!(ed.doc.modified);
        ed.undo();
        assert_eq!(marked(&ed), "start|");
        assert!(!ed.doc.modified, "as it was opened");
        ed.redo();
        assert!(ed.doc.modified);

        // A save in the middle of a run of typing: what is typed next is a
        // new step, so undo can stop exactly at what was saved.
        keys(&mut ed, " tw");
        ed.doc.save().unwrap();
        assert!(!ed.doc.modified);
        keys(&mut ed, "o three");
        assert_eq!(marked(&ed), "start one two three|");
        ed.undo();
        assert_eq!(marked(&ed), "start one tw|");
        assert!(!ed.doc.modified, "exactly what is in the file");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "start one tw");
        // Further back is not what was saved either, nor is the text as
        // it was opened any more.
        ed.undo();
        assert_eq!(marked(&ed), "start one|");
        assert!(ed.doc.modified);
        assert_eq!(undo_all(&mut ed), ["start|"]);
        assert!(ed.doc.modified);
        // Forward again, the saved text is unmodified once more.
        for _ in 0..2 {
            ed.redo();
        }
        assert_eq!(marked(&ed), "start one tw|");
        assert!(!ed.doc.modified);
        ed.redo();
        assert!(ed.doc.modified);

        // The same text reached by typing is not known to be the same.
        ed.undo();
        keys(&mut ed, "x");
        ed.backspace();
        assert_eq!(marked(&ed), "start one tw|");
        assert!(ed.doc.modified);
        ed.undo();
        ed.undo();
        assert!(!ed.doc.modified);
    }

    #[test]
    fn the_oldest_steps_are_forgotten_past_the_limit() {
        let mut ed = editor("");
        for n in 0..UNDO_LIMIT + 5 {
            ed.insert(if n % 2 == 0 { "a" } else { "b" });
        }
        let mut steps = 0;
        while ed.undo() {
            steps += 1;
        }
        assert_eq!(steps, UNDO_LIMIT);
        assert_eq!(marked(&ed), "ababa|", "the first five cannot be taken back");
        assert!(ed.doc.modified, "so neither can the text as it was opened");
    }

    #[test]
    fn undo_brings_the_cursor_into_view() {
        let lines: String = (0..100).map(|n| format!("line {n}\n")).collect();
        let mut ed = editor(&lines);
        carets(&mut ed, &[lines.len()]);
        ed.reveal_cursor();
        keys(&mut ed, "end");
        ed.scroll_to(0, 0);
        ed.undo();
        assert_eq!(ed.top, 91, "the last ten lines");
        ed.scroll_to(0, 0);
        ed.redo();
        assert_eq!(ed.top, 91);
    }

    #[test]
    fn undo_and_redo_put_the_view_back_where_it_was() {
        // 100 lines of 60 characters, in a view of 10 lines and 40 columns.
        let lines: String = (0..100)
            .map(|n| format!("line {n:02} {}\n", "x".repeat(52)))
            .collect();
        let mut ed = editor(&lines);
        let at = |line: usize, col: usize| line * 61 + col;

        // Sideways: typing near the right edge takes the view along.
        ed.scroll_to(20, 0);
        ed.select(at(25, 30), at(25, 30));
        keys(&mut ed, "0123456789");
        assert_eq!((ed.top, ed.left), (20, 5));
        ed.undo();
        assert_eq!((ed.top, ed.left), (20, 0), "as before the typing");
        assert_eq!(ed.cursor().head, at(25, 30));
        ed.redo();
        assert_eq!((ed.top, ed.left), (20, 5), "as after it");
        ed.undo();

        // Up and down: a paste of 30 lines takes the view down.
        ed.select(at(22, 0), at(22, 0));
        ed.insert(&"new\n".repeat(30));
        assert_eq!((ed.top, ed.left), (43, 0));
        // From wherever the view has been moved to since.
        ed.scroll_to(90, 10);
        ed.undo();
        assert_eq!((ed.top, ed.left), (20, 0));
        ed.scroll_to(0, 0);
        ed.redo();
        assert_eq!((ed.top, ed.left), (43, 0));
        ed.undo();

        // A cursor in view near an edge, where a click put it, stays
        // there: the view does not move to keep columns clear of it.
        ed.scroll_to(20, 3);
        ed.select(at(25, 41), at(25, 41));
        keys(&mut ed, "y");
        assert_eq!((ed.top, ed.left), (20, 7));
        ed.undo();
        assert_eq!((ed.top, ed.left), (20, 3));
    }

    #[test]
    fn undo_shows_the_cursor_when_the_view_was_somewhere_else_before_the_step() {
        let lines: String = (0..100).map(|n| format!("line {n}\n")).collect();
        let mut ed = editor(&lines);
        // The cursor is on line 5 and the view was moved away from it:
        // what is typed brings the view to the cursor.
        ed.select(40, 40);
        ed.scroll_to(60, 0);
        keys(&mut ed, "x");
        assert_eq!(ed.top, 5);
        ed.scroll_to(80, 0);
        ed.undo();
        assert_eq!(ed.line_col(ed.cursor().head).0, 5);
        assert_eq!(ed.top, 5, "not at line 60, where line 5 cannot be seen");
    }

    /// Not part of the normal run: how long it takes to put a view back.
    ///   cargo test --offline --release -- --ignored --nocapture place_timing
    #[test]
    #[ignore]
    fn place_timing() {
        // A view that was moved sideways has every line measured.
        let far = place((10, 0), (10, 0), 10, 30);
        for (what, line) in [
            ("lines of 80", "x".repeat(79) + "\n"),
            ("lines of 4", "abc\n".to_string()),
        ] {
            let mut ed = editor(&line.repeat(5_000_000 / line.len()));
            let start = std::time::Instant::now();
            ed.restore_place(&far);
            println!(
                "5 MB in {what}: {} lines measured in {:.1?}",
                ed.doc.text.line_count(),
                start.elapsed()
            );
        }
    }

    /// Not part of the normal run: how long Ctrl+D takes in a long text.
    ///   cargo test --offline --release -- --ignored --nocapture next_place_timing
    #[test]
    #[ignore]
    fn next_place_timing() {
        // 30 MB of code-like lines with one word that is in it three
        // times: at the start, in the middle and at the end.
        let line = "    let total = entries.iter().map(|e| e.count).sum();\n";
        let half = line.repeat(15_000_000 / line.len());
        let text = format!("needle_x\n{half}needle_x\n{half}needle_x\n");
        let mut ed = editor(&text);
        ed.select(3, 3);
        for what in [
            "the word at the cursor",
            "15 MB on",
            "15 MB on",
            "nowhere else",
        ] {
            let start = std::time::Instant::now();
            let came = ed.select_next();
            println!("{what}: {came:?} in {:.1?}", start.elapsed());
        }
        // A word that is on every line, 500 times.
        ed.select(17, 22);
        let start = std::time::Instant::now();
        for _ in 0..500 {
            assert_eq!(ed.select_next(), Next::Added);
        }
        println!("500 places, a line apart: {:.1?}", start.elapsed());
        // And a text that lies across itself, a megabyte of it.
        let mut ed = editor(&"a".repeat(1_000_000));
        ed.select(0, 2);
        let start = std::time::Instant::now();
        for _ in 0..500 {
            assert_eq!(ed.select_next(), Next::Added);
        }
        println!("500 places in a megabyte of `a`: {:.1?}", start.elapsed());
    }

    /// Not part of the normal run: how long Alt+Down and Alt+Up take in
    /// a long text.
    ///   cargo test --offline --release -- --ignored --nocapture move_lines_timing
    #[test]
    #[ignore]
    fn move_lines_timing() {
        let line = "    let total = entries.iter().map(|e| e.count).sum();\n";
        let text = format!("first\n{}last", line.repeat(30_000_000 / line.len()));
        let mut ed = editor(&text);
        let timed = |ed: &mut Editor, what: &str, down: bool| {
            let start = std::time::Instant::now();
            assert!(ed.move_lines(down));
            println!("{what}: {:.1?}", start.elapsed());
        };
        ed.select(15_000_000, 15_000_000);
        timed(&mut ed, "one line in the middle, down", true);
        timed(&mut ed, "and up", false);
        // All of it but the first and the last line, as one block.
        ed.select(6, text.len() - 5);
        timed(&mut ed, "30 MB of lines, up", false);
        timed(&mut ed, "and down", true);
        timed(&mut ed, "and down", true);
        // A cursor on every third line of 3000.
        let at: Vec<usize> = (0..1000).map(|n| 10_000_000 + n * 3 * line.len()).collect();
        carets(&mut ed, &at);
        timed(&mut ed, "1000 lines that are apart, down", true);
        timed(&mut ed, "and up", false);
        let start = std::time::Instant::now();
        for _ in 0..7 {
            assert!(ed.undo());
        }
        println!("all seven undone: {:.1?}", start.elapsed());
        assert_eq!(text, ed.doc.text.to_string());
    }

    /// Not part of the normal run: how long Ctrl+Shift+D takes in a long
    /// text.
    ///   cargo test --offline --release -- --ignored --nocapture duplicate_lines_timing
    #[test]
    #[ignore]
    fn duplicate_lines_timing() {
        let line = "    let total = entries.iter().map(|e| e.count).sum();\n";
        let text = format!("first\n{}last", line.repeat(30_000_000 / line.len()));
        let mut ed = editor(&text);
        let timed = |ed: &mut Editor, what: &str| {
            let start = std::time::Instant::now();
            ed.duplicate_lines();
            println!("{what}: {:.1?}", start.elapsed());
        };
        ed.select(15_000_000, 15_000_000);
        timed(&mut ed, "one line in the middle");
        timed(&mut ed, "and again");
        // A cursor on every third line of 3000.
        let at: Vec<usize> = (0..1000).map(|n| 10_000_000 + n * 3 * line.len()).collect();
        carets(&mut ed, &at);
        timed(&mut ed, "1000 lines that are apart");
        // All of it but the first and the last line, as one block.
        ed.select(6, ed.doc.text.len() - 5);
        timed(&mut ed, "30 MB of lines");
        assert!(ed.doc.text.len() > 2 * 30_000_000 - 100);
        let start = std::time::Instant::now();
        for _ in 0..4 {
            assert!(ed.undo());
        }
        println!("all four undone: {:.1?}", start.elapsed());
        assert_eq!(text, ed.doc.text.to_string());
    }

    /// Not part of the normal run: how much memory a full undo history holds.
    ///   cargo test --offline --release -- --ignored --nocapture undo_history
    #[test]
    #[ignore]
    fn undo_history_memory() {
        fn resident_kb() -> u64 {
            let statm = std::fs::read_to_string("/proc/self/statm").unwrap();
            statm.split(' ').nth(1).unwrap().parse::<u64>().unwrap() * 4
        }
        let line = "a line of ordinary text, some forty bytes\n";
        let mut ed = editor(&line.repeat(5_000_000 / line.len()));
        let len = ed.doc.text.len();
        let before = resident_kb();
        let start = std::time::Instant::now();
        // Every step somewhere else in the text, the worst case: no two
        // steps share the part of the rope they had to copy.
        for n in 0..UNDO_LIMIT {
            carets(&mut ed, &[(n * 7919 * line.len()) % len]);
            ed.insert("x");
        }
        let took = start.elapsed();
        let held = resident_kb() - before;
        println!(
            "{UNDO_LIMIT} steps in a 5 MB text: {took:.1?}, {held} KB held, {:.1} KB a step",
            held as f64 / UNDO_LIMIT as f64
        );
        let start = std::time::Instant::now();
        let mut steps = 0;
        while ed.undo() {
            steps += 1;
        }
        println!("{steps} undone in {:.1?}", start.elapsed());
        assert_eq!(ed.doc.text.len(), len);
    }
}
