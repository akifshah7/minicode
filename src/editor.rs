//! One document together with its cursors and scroll position, and every
//! command that moves the cursors or changes the text.
//!
//! Positions are byte offsets into the text. Columns are screen cells: a tab
//! runs to the next tab stop and every other character takes one cell.
//!
//! All commands work on a list of selections, kept sorted and never
//! overlapping, so several cursors behave like one cursor applied in several
//! places.

use crate::document::Document;
use crate::rope::Rope;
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

pub struct Editor {
    pub doc: Document,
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
}

impl Editor {
    pub fn new(doc: Document) -> Editor {
        Editor {
            doc,
            sels: vec![Selection::caret(0)],
            top: 0,
            left: 0,
            rows: 1,
            cols: 1,
            widest: 0,
            tab_width: 4,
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
        match motion {
            Motion::PageUp => self.scroll_by(-page, 0),
            Motion::PageDown => self.scroll_by(page, 0),
            _ => {}
        }
        self.reveal_cursor();
    }

    /// Replaces all selections with one.
    pub fn select(&mut self, anchor: usize, head: usize) {
        self.sels = vec![Selection::new(anchor, head)];
    }

    pub fn select_all(&mut self) {
        self.select(0, self.text().len());
    }

    /// Drops the selections, leaving each cursor where it is.
    pub fn collapse(&mut self) {
        for sel in &mut self.sels {
            sel.anchor = sel.head;
        }
        self.normalize();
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

    // ---- changing the text ------------------------------------------------

    /// Applies one replacement per selection, given in selection order, and
    /// leaves a cursor after each piece of new text.
    fn apply(&mut self, edits: Vec<(Range<usize>, String)>) {
        // Ranges from neighbouring cursors can run into each other (two
        // cursors deleting the same word); such edits become one.
        let mut merged: Vec<(Range<usize>, String)> = Vec::with_capacity(edits.len());
        for (range, text) in edits {
            match merged.last_mut() {
                Some((last, last_text)) if range.start < last.end => {
                    last.end = last.end.max(range.end);
                    last_text.push_str(&text);
                }
                _ => merged.push((range, text)),
            }
        }
        // Last first, so earlier offsets stay valid while applying.
        for (range, text) in merged.iter().rev() {
            self.doc.replace(range.clone(), text);
        }
        let mut shift = 0isize;
        self.sels.clear();
        for (range, text) in &merged {
            let at = (range.start as isize + shift) as usize + text.len();
            self.sels.push(Selection::caret(at));
            shift += text.len() as isize - range.len() as isize;
        }
        self.normalize();
        self.reveal_cursor();
    }

    /// Types or pastes `text` at every cursor, replacing what is selected.
    pub fn insert(&mut self, text: &str) {
        let text = self.doc.clean_input(text).into_owned();
        let edits = self
            .sels
            .iter()
            .map(|s| (s.range(), text.clone()))
            .collect();
        self.apply(edits);
    }

    /// Starts a new line that keeps the indentation of the current one.
    pub fn newline(&mut self) {
        let edits = self
            .sels
            .iter()
            .map(|s| {
                let start = self.line_start(s.start());
                let mut text = String::from("\n");
                let mut at = start;
                while at < s.start() {
                    match self.text().char_at(at) {
                        Some(c @ (' ' | '\t')) => text.push(c),
                        _ => break,
                    }
                    at += 1;
                }
                (s.range(), text)
            })
            .collect();
        self.apply(edits);
    }

    /// Deletes each selection, or for a bare cursor the range `reach` gives.
    fn delete_with(&mut self, reach: impl Fn(&Editor, usize) -> Range<usize>) {
        let edits = self
            .sels
            .iter()
            .map(|s| {
                (
                    if s.is_empty() {
                        reach(self, s.head)
                    } else {
                        s.range()
                    },
                    String::new(),
                )
            })
            .collect();
        self.apply(edits);
    }

    pub fn backspace(&mut self) {
        self.delete_with(|ed, at| ed.prev(at)..at);
    }

    pub fn delete_forward(&mut self) {
        self.delete_with(|ed, at| at..ed.next(at));
    }

    pub fn delete_word_left(&mut self) {
        self.delete_with(|ed, at| ed.word_left(at)..at);
    }

    pub fn delete_word_right(&mut self) {
        self.delete_with(|ed, at| at..ed.word_right(at));
    }

    /// Deletes what is selected and nothing else.
    pub fn delete_selected(&mut self) {
        self.delete_with(|_, at| at..at);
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
        let text = self.doc.clean_input(text).into_owned();
        for span in lines.iter().rev() {
            self.doc.replace(span.start..span.start, &text);
        }
        for sel in &mut self.sels {
            let above = lines.iter().filter(|span| span.start <= sel.head).count();
            *sel = Selection::caret(sel.head + above * text.len());
        }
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
    fn marked(ed: &Editor) -> String {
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
}
