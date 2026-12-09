//! One document together with its cursors and scroll position, and every
//! command that moves the cursors or changes the text.
//!
//! Positions are byte offsets into the text. Columns are screen cells: a tab
//! runs to the next tab stop and every other character takes one cell.
//!
//! All commands work on a list of selections, kept sorted and never
//! overlapping, so several cursors behave like one cursor applied in several
//! places.

mod assist;

pub use assist::Pair;

use crate::colour::Colouring;
use crate::document::Document;
use crate::find::Search;
use crate::rope::Rope;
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

/// One step of undo: what a single Ctrl+Z takes back. The step is kept as
/// the whole text from before it, which costs little because a copy of a
/// rope shares everything that did not change.
struct Step {
    kind: EditKind,
    before_text: Rope,
    before_version: u64,
    before_sels: Vec<Selection>,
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
    /// Sorted by position and never overlapping. There is always at least one.
    pub sels: Vec<Selection>,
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
}

impl Editor {
    pub fn new(doc: Document) -> Editor {
        Editor {
            doc,
            colours: Colouring::new(),
            found: Search::new(),
            sels: vec![Selection::caret(0)],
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
        }
    }

    fn text(&self) -> &Rope {
        &self.doc.text
    }

    /// The selection whose cursor the view follows.
    pub fn cursor(&self) -> Selection {
        self.sels[0]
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
        self.keep_pairs();
    }

    /// Selects `range` and shows it, as the find bar does with a hit. A
    /// line that is in view stays where it is; one that is not is put in
    /// the middle of the view, with the lines around it. Sideways the
    /// view follows the end of the range as it follows any cursor, and
    /// then goes back as far as it takes to show where the range starts.
    pub fn show(&mut self, range: Range<usize>) {
        self.select(range.start, range.end);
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
    /// however many they were.
    pub fn replace_text(&mut self, text: Rope, caret: usize) {
        self.record(EditKind::Other, |ed| {
            let caret = caret.min(text.len());
            ed.doc.set_text(text);
            ed.pairs.clear();
            ed.sels = vec![Selection::caret(caret)];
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

    /// Restores the order and no-overlap rule after cursors have moved.
    fn normalize(&mut self) {
        self.sels.sort_by_key(|s| (s.start(), s.end()));
        let mut out: Vec<Selection> = Vec::with_capacity(self.sels.len());
        for sel in self.sels.drain(..) {
            match out.last_mut() {
                Some(last)
                    if sel.start() < last.end()
                        || (sel.start() == last.end() && (sel.is_empty() || last.is_empty())) =>
                {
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
        }
        self.sels = out;
    }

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
        if self.continues(kind) {
            change(self);
            let (version, sels, now) = (self.doc.version(), self.sels.clone(), self.now_ms);
            let pairs = self.pairs.clone();
            if let Some(last) = self.undo.back_mut() {
                last.after_version = version;
                last.after_sels = sels;
                last.after_pairs = pairs;
                last.at_ms = now;
            }
            return;
        }
        let before_text = self.doc.text.clone();
        let before_version = self.doc.version();
        let before_sels = self.sels.clone();
        let before_pairs = self.pairs.clone();
        change(self);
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
            before_version,
            before_sels,
            before_pairs,
            after_pairs: self.pairs.clone(),
            after_text: None,
            after_version: self.doc.version(),
            after_sels: self.sels.clone(),
            at_ms: self.now_ms,
        });
    }

    /// Takes back the last step: the text and the selections are again
    /// what they were before it. False when there is nothing to take back.
    pub fn undo(&mut self) -> bool {
        let Some(mut step) = self.undo.pop_back() else {
            return false;
        };
        step.after_text = Some(self.doc.text.clone());
        self.doc
            .restore(step.before_text.clone(), step.before_version);
        self.sels = step.before_sels.clone();
        self.pairs = step.before_pairs.clone();
        self.redo.push(step);
        self.sealed = true;
        self.reveal_cursor();
        true
    }

    /// Does again the step that was last taken back. False when there is
    /// none, which is the case as soon as anything new has been edited.
    pub fn redo(&mut self) -> bool {
        let Some(mut step) = self.redo.pop() else {
            return false;
        };
        let Some(text) = step.after_text.take() else {
            return false;
        };
        self.doc.restore(text, step.after_version);
        self.sels = step.after_sels.clone();
        self.pairs = step.after_pairs.clone();
        self.undo.push_back(step);
        self.sealed = true;
        self.reveal_cursor();
        true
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
        for edit in edits {
            match merged.last_mut() {
                Some(last) if edit.range.start < last.range.end => {
                    last.range.end = last.range.end.max(edit.range.end);
                    last.text.push_str(&edit.text);
                    last.back = edit.back;
                }
                _ => merged.push(edit),
            }
        }
        // Last first, so earlier offsets stay valid while applying.
        for edit in merged.iter().rev() {
            self.doc.replace(edit.range.clone(), &edit.text);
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
    /// their own lines. With something selected it is an ordinary paste.
    pub fn insert_lines(&mut self, text: &str) {
        let Some(lines) = self.caret_lines() else {
            return self.insert(text);
        };
        self.record(EditKind::Other, |ed| ed.put_lines(text, lines));
    }

    fn put_lines(&mut self, text: &str, lines: Vec<Range<usize>>) {
        let text = self.doc.clean_input(text).into_owned();
        for span in lines.iter().rev() {
            self.doc.replace(span.start..span.start, &text);
        }
        for sel in &mut self.sels {
            let above = lines.iter().filter(|span| span.start <= sel.head).count();
            *sel = Selection::caret(sel.head + above * text.len());
        }
        self.pairs.clear();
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
        ed.insert_lines("new\r\n");
        assert_eq!(marked(&ed), "one\nnew\n  tw|o\nthree");
        // A cursor at the very start of its line also stays with its line.
        carets(&mut ed, &[0]);
        ed.insert_lines("top\n");
        assert_eq!(marked(&ed), "top\n|one\nnew\n  two\nthree");
        // Every cursor gets the lines, once per line.
        carets(&mut ed, &[4, 6, 21]);
        ed.insert_lines("-\n");
        assert_eq!(marked(&ed), "top\n-\n|on|e\nnew\n  two\n-\nthr|ee");
        // Onto a selection it is an ordinary paste.
        ed.select(0, 3);
        ed.insert_lines("x\n");
        assert_eq!(marked(&ed), "x\n|\n-\none\nnew\n  two\n-\nthree");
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
        ed.insert_lines("whole line\n");
        ed.insert_lines("another\n");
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
