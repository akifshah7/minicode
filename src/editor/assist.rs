//! Help with typing code: closing brackets and quotes, indenting a new
//! line, lining a closing bracket up with the line that opened it,
//! turning lines into comments and back, and finding the partner of the
//! bracket at the cursor.
//!
//! What counts as code is asked of the scanners (see `brackets.rs`), so
//! none of this happens inside a string or a comment, and a bracket there
//! is not taken for one in the code.
//!
//! **Brackets and quotes.** `(`, `[`, `{`, `"` and `'` typed in code are
//! closed at once, with the cursor left between the two, when what follows
//! the cursor is the end of the line, a blank, a closing bracket or one of
//! `, ; : .`: in front of anything else the closing one would land in the
//! wrong place more often than the right one. A quote is not closed where
//! it would rather end something or be an apostrophe: after a letter or a
//! digit (unless that is a string prefix such as Python's `f`), after
//! another quote, after a backslash. `'` is not closed in Rust at all,
//! where it mostly starts a lifetime. In Python a third quote after two
//! makes a string in triple quotes and gets all three closing ones.
//!
//! The editor remembers which closing ones it put in (`Editor::pairs`),
//! for as long as the cursor stays between each of them and its opening
//! one. Typing such a one moves the cursor over it instead of adding a
//! second. Any other is typed as usual: a `)` before a `)` that was there
//! all along is one more `)`. Backspace over the opening one takes its
//! closing one along while there is nothing between them.
//!
//! **New lines.** Enter keeps the indentation of the line, and adds one
//! level when the last thing before the cursor, comments aside, is an
//! opening bracket in code, or a colon in Python. Between a bracket and
//! the one that closes it, the closing one goes on a line of its own
//! below, at the old indentation. A level is what the lines around use
//! (see `indent_unit`).
//!
//! **Closing brackets.** `)`, `]` or `}` typed as the first thing on a
//! line takes the indentation of the line that holds its partner. But
//! when only blanks and line breaks lie between the cursor and a closing
//! bracket that the editor put in itself, that one is the one being
//! typed: a block is closed once, not twice (see `own_closer_ahead`).
//!
//! **A selection.** `(`, `[`, `{`, `"` or `'` typed while something is
//! selected goes around it instead of replacing it, in any language and
//! also inside a string or a comment, and what was selected stays
//! selected.
//!
//! **Levels.** Tab puts in one level of indentation at the cursor: a tab
//! in a text that is indented with tabs, and otherwise spaces up to the
//! next stop, which is what the cursor is at when a whole number of
//! levels stands before it. Backspace takes spaces back to the stop
//! before, while nothing but blanks is in front of the cursor on its
//! line. With lines selected, Tab puts one level in front of each and
//! Shift+Tab takes one off; Shift+Tab does so for the line of a cursor
//! too. Lines keep their places relative to each other: the levels there
//! are counted from the start of the line, not to a stop.
//!
//! All of it is part of the edit that causes it, so that one undo takes
//! back the key and what the key brought with it.

use super::{Edit, EditKind, Editor, Put, Selection};
use crate::brackets::{self, Class, Found, closer, opener};
use crate::syntax::Lang;
use std::ops::Range;

/// A bracket next to the cursor and its partner.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Pair {
    /// Where the bracket at the cursor is.
    pub at: usize,
    /// Where its partner is; `None` when the text has none.
    pub partner: Option<usize>,
}

/// What a `Pair` was found for: the number of the text, the cursor and
/// the language.
pub(super) type PairKey = (u64, usize, Option<Lang>);

/// The characters that are not simply typed.
pub(super) fn is_helped(ch: char) -> bool {
    is_quote(ch) || closer(ch).is_some() || opener(ch).is_some()
}

fn is_quote(ch: char) -> bool {
    ch == '"' || ch == '\''
}

fn is_blank(ch: char) -> bool {
    ch == ' ' || ch == '\t'
}

/// How far below the cursor a closing bracket of the editor's own is
/// still looked for when one is typed on a blank line.
const BLANK_REACH: usize = 4096;

/// How much of the text around a line is looked at to tell what its
/// lines are indented with.
const UNIT_LINES: usize = 200;
const UNIT_BYTES: usize = 64 * 1024;

impl Editor {
    fn lang(&self) -> Option<Lang> {
        Lang::of(self.doc.path.as_deref(), &self.doc.text)
    }

    // ---- brackets and quotes ------------------------------------------------

    /// Types a bracket or a quote at every cursor. An opening bracket or
    /// a quote goes around what is selected, with its closing one after
    /// it, and the selection stays; that is a step of undo of its own.
    pub(super) fn type_helped(&mut self, ch: char) {
        let around = closer(ch).or(is_quote(ch).then_some(ch));
        let wraps = around.is_some() && self.sels.iter().any(|sel| !sel.is_empty());
        let kind = if wraps {
            EditKind::Other
        } else {
            EditKind::Typing
        };
        self.record(kind, |ed| {
            let lang = ed.lang();
            let mut edits = Vec::with_capacity(ed.sels.len() + 1);
            // For each selection: its first edit, and either how many
            // closing characters that puts in after the cursor, or which
            // way the selection it goes around was made.
            let mut plans: Vec<(usize, Result<usize, bool>)> = Vec::with_capacity(ed.sels.len());
            for sel in ed.sels.clone() {
                let first = edits.len();
                match around.filter(|_| !sel.is_empty()) {
                    Some(close) => {
                        edits.push(Edit::new(sel.start()..sel.start(), ch.to_string()));
                        edits.push(Edit {
                            range: sel.end()..sel.end(),
                            text: close.to_string(),
                            back: close.len_utf8(),
                        });
                        plans.push((first, Err(sel.head >= sel.anchor)));
                    }
                    None => {
                        let (edit, closing) = ed.typed(ch, sel, lang);
                        edits.push(edit);
                        plans.push((first, Ok(closing)));
                    }
                }
            }
            let count = edits.len();
            let carets = ed.apply_edits(edits);
            // Edits that ran into each other left plain cursors.
            if carets.len() != count {
                return;
            }
            let mut sels = Vec::with_capacity(plans.len());
            for (first, plan) in plans {
                let caret = carets[first];
                match plan {
                    Ok(closing) => {
                        for n in 0..closing {
                            ed.pairs.push((caret - 1, caret + n));
                        }
                        sels.push(Selection::caret(caret));
                    }
                    Err(true) => sels.push(Selection::new(caret, carets[first + 1])),
                    Err(false) => sels.push(Selection::new(carets[first + 1], caret)),
                }
            }
            if wraps {
                ed.sels = sels;
                ed.normalize();
                ed.keep_pairs();
                ed.reveal_cursor();
            }
        });
    }

    /// What typing `ch` at `sel` does to the text, and how many closing
    /// characters that puts in after the cursor.
    fn typed(&mut self, ch: char, sel: Selection, lang: Option<Lang>) -> (Edit, usize) {
        let plain = (Edit::new(sel.range(), ch.to_string()), 0);
        let text = &self.doc.text;
        let at = sel.start();
        let next = text.char_at(sel.end());
        let closes = opener(ch).is_some();

        // Over a closing one that was put in for the user.
        if sel.is_empty()
            && next == Some(ch)
            && (closes || is_quote(ch))
            && let Some(own) = self.pairs.iter().position(|&(_, close)| close == at)
        {
            self.pairs.remove(own);
            return (Edit::new(at + 1..at + 1, String::new()), 0);
        }
        if closes {
            let edit = if sel.is_empty() {
                self.own_closer_ahead(ch, at)
                    .or_else(|| self.closer_on_blank_line(ch, at))
            } else {
                None
            };
            return edit.map_or(plain, |edit| (edit, 0));
        }

        let room = next.is_none_or(|c| c.is_whitespace() || ")]},;:.".contains(c));
        let before = text.char_before(at);
        if !room || (lang == Some(Lang::Rust) && (ch == '\'' || before == Some('\''))) {
            return plain;
        }
        let mut closing = 1;
        if is_quote(ch) {
            let quotes = self.quotes_before(at, ch);
            if quotes == 2 && lang == Some(Lang::Python) {
                closing = 3;
            } else if quotes > 0 || before == Some('\\') || self.ends_a_word(at, lang) {
                return plain;
            }
        }
        if brackets::class_typed_at(&mut self.colours, &self.doc, at) != Class::Code {
            return plain;
        }
        let close = closer(ch).unwrap_or(ch);
        let mut new = String::from(ch);
        new.extend(std::iter::repeat_n(close, closing));
        let edit = Edit {
            range: sel.range(),
            text: new,
            back: closing,
        };
        (edit, closing)
    }

    /// How many `quote` characters stand right before `at`, up to three.
    fn quotes_before(&self, at: usize, quote: char) -> usize {
        let mut count = 0;
        while count < 3 && self.doc.text.char_before(at - count) == Some(quote) {
            count += 1;
        }
        count
    }

    /// A quote typed at `at` would follow a word that is not the prefix
    /// of a string: the apostrophe of `don't`, or the end of something.
    fn ends_a_word(&self, at: usize, lang: Option<Lang>) -> bool {
        let text = &self.doc.text;
        let is_word = |c: char| c.is_alphanumeric() || c == '_';
        let mut start = at;
        // No string prefix is longer than two characters.
        while at - start < 3
            && let Some(c) = text.char_before(start).filter(|&c| is_word(c))
        {
            start -= c.len_utf8();
        }
        start < at && !brackets::is_string_prefix(lang, &text.slice(start..at))
    }

    /// What a closing bracket typed at `at` does when one that the
    /// editor put in itself lies ahead with nothing but blanks and line
    /// breaks on the way: that is the one being typed, and it is not
    /// typed twice. On the same line the cursor goes over it. From a
    /// blank line the cursor goes to it and the blank lines go. From the
    /// end of a line of text it comes up to the cursor.
    fn own_closer_ahead(&mut self, ch: char, at: usize) -> Option<Edit> {
        let text = &self.doc.text;
        let close = self
            .pairs
            .iter()
            .map(|&(_, close)| close)
            .filter(|&close| {
                close > at
                    && close - at <= BLANK_REACH
                    && text.char_at(close) == Some(ch)
                    && text.slice(at..close).chars().all(char::is_whitespace)
            })
            .min()?;
        // A bracket typed into a comment or a string closes nothing.
        if brackets::class_typed_at(&mut self.colours, &self.doc, at) != Class::Code {
            return None;
        }
        let start = text.line_to_byte(text.byte_to_line(at));
        let its_line = text.line_to_byte(text.byte_to_line(close));
        let edit = if its_line == start {
            Edit::new(close + 1..close + 1, String::new())
        } else if text.slice(start..at).chars().all(is_blank) {
            Edit::new(start..close + 1, text.slice(its_line..close + 1))
        } else {
            Edit::new(at..close + 1, ch.to_string())
        };
        self.pairs.retain(|&(_, other)| other != close);
        Some(edit)
    }

    /// What a closing bracket typed at `at` does when nothing but blanks
    /// stands before it on its line: it takes the indentation of the
    /// line that holds its partner. `None` when it is simply typed.
    fn closer_on_blank_line(&mut self, ch: char, at: usize) -> Option<Edit> {
        let text = &self.doc.text;
        let line = text.byte_to_line(at);
        let start = text.line_to_byte(line);
        let indent = text.slice(start..at);
        if !indent.chars().all(is_blank) {
            return None;
        }
        if brackets::class_typed_at(&mut self.colours, &self.doc, at) != Class::Code {
            return None;
        }
        let pair = (opener(ch)?, ch);
        let wanted = match brackets::opening(&mut self.colours, &self.doc, at, pair, Class::Code) {
            Found::At(open) => {
                let from = text.line_to_byte(text.byte_to_line(open));
                let mut to = from;
                while text.char_at(to).is_some_and(is_blank) {
                    to += 1;
                }
                text.slice(from..to)
            }
            // The partner is too far off to look for: one level back.
            Found::TooFar => {
                let unit = self.indent_unit(line);
                indent.strip_suffix(&unit)?.to_string()
            }
            Found::Nowhere => return None,
        };
        (wanted != indent).then(|| Edit::new(start..at, format!("{wanted}{ch}")))
    }

    /// Moves the remembered pairs along with an edit that replaces
    /// `range` by `len` bytes. A pair that loses either half is forgotten.
    pub(super) fn shift_pairs(&mut self, range: &Range<usize>, len: usize) {
        let moved = |at: usize| {
            if at >= range.end {
                Some(at + len - range.len())
            } else if at >= range.start {
                None
            } else {
                Some(at)
            }
        };
        self.pairs = self
            .pairs
            .iter()
            .filter_map(|&(open, close)| Some((moved(open)?, moved(close)?)))
            .collect();
    }

    /// Forgets the pairs that no cursor is between any more.
    pub(super) fn keep_pairs(&mut self) {
        let sels = &self.sels;
        self.pairs.retain(|&(open, close)| {
            sels.iter()
                .any(|sel| sel.is_empty() && open < sel.head && sel.head <= close)
        });
    }

    // ---- new lines ------------------------------------------------------------

    /// Enter: a line break and the indentation of the new line, at every
    /// cursor.
    pub(super) fn break_line(&mut self) {
        let lang = self.lang();
        let mut unit: Option<String> = None;
        let mut edits = Vec::with_capacity(self.sels.len());
        for sel in self.sels.clone() {
            let line_no = self.doc.text.byte_to_line(sel.start());
            let line = brackets::line(&mut self.colours, &self.doc, line_no);
            let bytes = line.text.as_bytes();
            let cursor = sel.start() - line.start;
            let blanks = bytes[..cursor]
                .iter()
                .take_while(|&&b| b == b' ' || b == b'\t')
                .count();
            let indent = &line.text[..blanks];
            // The last thing before the cursor that is neither a blank
            // nor part of a comment.
            let last = (0..cursor)
                .rev()
                .find(|&i| !is_blank(bytes[i] as char) && line.class_at(i) != Class::Comment)
                .filter(|&i| line.class_at(i) == Class::Code)
                .map(|i| bytes[i] as char);
            let opens =
                last.filter(|&c| closer(c).is_some() || (c == ':' && lang == Some(Lang::Python)));
            let mut edit = Edit::new(sel.range(), format!("\n{indent}"));
            if let Some(open) = opens {
                let unit = unit.get_or_insert_with(|| self.indent_unit(line_no));
                edit.text.push_str(unit);
                // Between a bracket and its closing one, the closing one
                // goes below.
                let text = &self.doc.text;
                let mut rest = sel.end();
                while text.char_at(rest).is_some_and(is_blank) {
                    rest += 1;
                }
                let in_code = rest - line.start >= line.text.len()
                    || line.class_at(rest - line.start) == Class::Code;
                if closer(open).is_some() && text.char_at(rest) == closer(open) && in_code {
                    edit.range.end = rest;
                    edit.text.push('\n');
                    edit.text.push_str(indent);
                    edit.back = 1 + indent.len();
                }
            }
            edits.push(edit);
        }
        self.apply_edits(edits);
    }

    /// What one level of indentation is around line `line`: a tab, or so
    /// many spaces.
    ///
    /// A line that is itself indented with a tab settles it. Otherwise the
    /// lines around are looked at: tabs if more of them start with a tab
    /// than with spaces, and else the step by which a line is most often
    /// indented further than the line before it. A step of one is never
    /// taken for a level; that is how the lines of a block comment sit
    /// under its first. A text that shows nothing gets four spaces in the
    /// languages where that is the custom, and a tab in C and in plain
    /// text.
    pub(super) fn indent_unit(&self, line: usize) -> String {
        self.unit_around(line, true)
    }

    /// The same without asking line `line` itself, unless it has a tab:
    /// for when its indentation is what is being changed, a space at a
    /// time perhaps, and says nothing yet.
    pub(super) fn unit_for_cursor(&self, line: usize) -> String {
        self.unit_around(line, false)
    }

    fn unit_around(&self, line: usize, own: bool) -> String {
        let first = line.saturating_sub(UNIT_LINES);
        let (mut tabs, mut spaces, mut own_tab) = (0, 0, false);
        // How often each step from 2 to 8 spaces was seen.
        let mut steps = [0usize; 9];
        let mut above: Option<usize> = None;
        let (mut at, mut read) = (first, 0);
        self.doc.text.each_line(first, |text| {
            let rest = text.trim_start_matches(is_blank);
            let lead = &text[..text.len() - rest.len()];
            if !rest.trim_end().is_empty() {
                if lead.contains('\t') {
                    tabs += 1;
                    own_tab |= at == line;
                    above = None;
                } else if own || at != line {
                    spaces += usize::from(lead.len() >= 2);
                    if let Some(step) = above.and_then(|above| lead.len().checked_sub(above))
                        && (2..=8).contains(&step)
                    {
                        steps[step] += 1;
                    }
                    above = Some(lead.len());
                }
            }
            at += 1;
            read += text.len() + 1;
            at <= line + UNIT_LINES && read < UNIT_BYTES
        });
        let step = (2..=8).rev().max_by_key(|&step| steps[step]).unwrap_or(4);
        if own_tab || tabs > spaces {
            "\t".to_string()
        } else if steps[step] > 0 {
            " ".repeat(step)
        } else if spaces > 0 || !matches!(self.lang(), Some(Lang::C) | None) {
            "    ".to_string()
        } else {
            "\t".to_string()
        }
    }

    // ---- comments -------------------------------------------------------------

    /// Ctrl+/: makes comments of the lines that the selections touch, or
    /// code again if they all are comments already. False when the
    /// language of the text has no comments.
    pub fn toggle_comment(&mut self) -> bool {
        let Some(signs) = brackets::comment_signs(self.lang()) else {
            return false;
        };
        self.record(EditKind::Other, |ed| ed.comment_lines(signs));
        true
    }

    /// The lines are those with a cursor or any part of a selection on
    /// them; a selection that ends at the very start of a line does not
    /// reach that line. Blank lines are passed over, unless all are
    /// blank. If every other line starts with the comment sign, the sign
    /// and one blank after it are taken off each. If not, each gets the
    /// sign and a blank, all in the same column: after the indentation
    /// the lines have in common. What was selected stays selected.
    fn comment_lines(&mut self, (open, close): (&str, &str)) {
        let lines = self.touched_lines();
        let (Some(&first), Some(&last)) = (lines.first(), lines.last()) else {
            return;
        };
        let text = &self.doc.text;

        // What is left of a line when its comment signs are taken off, as
        // the two stretches to remove; `None` if it is not a comment.
        let signs_of = |line: &str| -> Option<(Range<usize>, Range<usize>)> {
            let body = line.trim_end();
            let lead = body.len() - body.trim_start_matches(is_blank).len();
            let inner = body[lead..].strip_prefix(open)?.strip_suffix(close)?;
            let from = lead + open.len();
            let to = from + inner.len();
            let front = lead..from + usize::from(inner.starts_with(' '));
            let back = to
                - usize::from(!close.is_empty() && inner.len() > 1 && inner.ends_with(' '))
                ..body.len();
            Some((front, back))
        };
        let lead_of = |line: &str| line.len() - line.trim_start_matches(is_blank).len();

        // First what to do: whether all the lines are comments, and the
        // indentation they share.
        let mut all_comments = true;
        let mut any = false;
        let mut shared: Option<String> = None;
        let (mut at, mut next) = (first, 0);
        text.each_line(first, |line| {
            if lines.get(next) == Some(&at) {
                next += 1;
                if !line.trim().is_empty() {
                    any = true;
                    all_comments &= signs_of(line).is_some();
                    let lead = &line[..lead_of(line)];
                    let common = match &shared {
                        None => lead.len(),
                        Some(shared) => shared
                            .bytes()
                            .zip(lead.bytes())
                            .take_while(|(a, b)| a == b)
                            .count(),
                    };
                    shared = Some(lead[..common].to_string());
                }
            }
            at += 1;
            at <= last
        });
        let uncomment = any && all_comments;
        let column = shared.map_or(0, |shared| shared.len());

        // Then the new text of the lines, and every change as where it is
        // in the old text, how much goes there and how much comes in.
        let from = text.line_to_byte(first);
        let to = text.line_range(last).end;
        let mut new = String::with_capacity(to - from + lines.len() * 8);
        let mut changes: Vec<(usize, usize, usize)> = Vec::new();
        let (mut at, mut next, mut start) = (first, 0, from);
        text.each_line(first, |line| {
            let wanted = lines.get(next) == Some(&at);
            next += usize::from(wanted);
            let blank = line.trim().is_empty();
            if !wanted || (blank && any) {
                new.push_str(line);
            } else if uncomment {
                let (front, back) = signs_of(line).unwrap_or((0..0, 0..0));
                new.push_str(&line[..front.start]);
                new.push_str(&line[front.end..back.start]);
                new.push_str(&line[back.end..]);
                changes.push((start + front.start, front.len(), 0));
                if !back.is_empty() {
                    changes.push((start + back.start, back.len(), 0));
                }
            } else {
                let column = if blank { lead_of(line) } else { column };
                let body = line.trim_end_matches('\r');
                new.push_str(&body[..column]);
                new.push_str(open);
                new.push(' ');
                new.push_str(&body[column..]);
                changes.push((start + column, 0, open.len() + 1));
                if !close.is_empty() {
                    new.push(' ');
                    new.push_str(close);
                    changes.push((start + body.len(), 0, close.len() + 1));
                }
                new.push_str(&line[body.len()..]);
            }
            start += line.len() + 1;
            at += 1;
            if at <= last {
                new.push('\n');
            }
            at <= last
        });

        self.put_changed(from..to, &new, &changes);
    }

    // ---- whole lines ------------------------------------------------------------

    /// The lines with a cursor or any part of a selection on them, in
    /// order. A selection that ends at the very start of a line does not
    /// reach that line.
    fn touched_lines(&self) -> Vec<usize> {
        let text = &self.doc.text;
        let mut lines: Vec<usize> = Vec::new();
        for sel in &self.sels {
            let first = text.byte_to_line(sel.start());
            let mut last = text.byte_to_line(sel.end());
            if last > first && sel.end() == text.line_to_byte(last) {
                last -= 1;
            }
            let from = lines.last().map_or(first, |&done| first.max(done + 1));
            lines.extend(from..=last);
        }
        lines
    }

    /// Puts `new` in place of `range`, which is whole lines, where the
    /// two differ by `changes`: each a place in the old text, how many
    /// bytes go there and how many come in, in order. What was selected
    /// stays selected. A selection that starts where something comes in
    /// takes it in; a bare cursor there moves along with its text. A
    /// place in something that goes ends up where that was.
    fn put_changed(&mut self, range: Range<usize>, new: &str, changes: &[(usize, usize, usize)]) {
        let moved = |place: usize, stay: bool| -> usize {
            let mut shift = 0isize;
            for &(at, gone, come) in changes {
                if place < at {
                    break;
                }
                if place > at + gone {
                    shift += come as isize - gone as isize;
                } else if gone > 0 {
                    return (at as isize + shift) as usize;
                } else if !stay {
                    shift += come as isize;
                }
            }
            (place as isize + shift) as usize
        };
        let sels = self
            .sels
            .iter()
            .map(|sel| {
                let stay = !sel.is_empty();
                let (start, end) = (moved(sel.start(), stay), moved(sel.end(), false));
                if sel.head >= sel.anchor {
                    Selection::new(start, end)
                } else {
                    Selection::new(end, start)
                }
            })
            .collect();
        let puts = changes
            .iter()
            .filter(|&&(_, gone, come)| gone + come > 0)
            .map(|&(at, gone, come)| Put { at, gone, come })
            .collect();
        self.change_by(range, new, puts);
        self.pairs.clear();
        self.sels = sels;
        self.normalize();
        self.reveal_cursor();
    }

    // ---- levels -----------------------------------------------------------------

    /// How many columns one level of `unit` is.
    fn level_width(&self, unit: &str) -> usize {
        if unit == "\t" {
            self.tab_width
        } else {
            unit.len()
        }
    }

    /// Tab: one level of indentation at every cursor, in place of what
    /// is selected there; or, if a selection goes over a line break, in
    /// front of every line that the selections touch.
    pub fn indent(&mut self) {
        let text = &self.doc.text;
        let over_lines = self
            .sels
            .iter()
            .any(|sel| text.byte_to_line(sel.start()) != text.byte_to_line(sel.end()));
        if over_lines {
            return self.record(EditKind::Other, |ed| ed.shift_lines(true));
        }
        self.record(EditKind::Typing, |ed| {
            let line = ed.doc.text.byte_to_line(ed.sels[0].start());
            let unit = ed.unit_for_cursor(line);
            let width = ed.level_width(&unit);
            let edits = ed
                .sels
                .iter()
                .map(|sel| {
                    let level = if unit == "\t" {
                        unit.clone()
                    } else {
                        " ".repeat(width - ed.col_of(sel.start()) % width)
                    };
                    (sel.range(), level)
                })
                .collect();
            ed.apply(edits);
        });
    }

    /// Shift+Tab: one level of indentation off every line with a cursor
    /// or part of a selection on it.
    pub fn outdent(&mut self) {
        self.record(EditKind::Other, |ed| ed.shift_lines(false));
    }

    /// One level more, or one less, in front of the lines that the
    /// selections touch (see `touched_lines`).
    ///
    /// More: a line that starts with a tab gets a tab, any other what a
    /// level is around the first of the lines. Lines with nothing on
    /// them are left as they are. Less: blanks go from the start of the
    /// line until a level's width of them is gone, which a tab is taken
    /// to be however wide it is, or until the blanks end.
    fn shift_lines(&mut self, deeper: bool) {
        let lines = self.touched_lines();
        let (Some(&first), Some(&last)) = (lines.first(), lines.last()) else {
            return;
        };
        let unit = self.indent_unit(first);
        let width = self.level_width(&unit);
        let text = &self.doc.text;
        let from = text.line_to_byte(first);
        let to = text.line_range(last).end;
        let mut new = String::with_capacity(to - from + lines.len() * unit.len());
        let mut changes: Vec<(usize, usize, usize)> = Vec::new();
        let (mut at, mut next, mut start) = (first, 0, from);
        text.each_line(first, |line| {
            let wanted = lines.get(next) == Some(&at);
            next += usize::from(wanted);
            if !wanted {
                new.push_str(line);
            } else if deeper {
                if !line.trim().is_empty() {
                    let level = if line.starts_with('\t') { "\t" } else { &unit };
                    new.push_str(level);
                    changes.push((start, 0, level.len()));
                }
                new.push_str(line);
            } else {
                let (mut gone, mut cols) = (0, 0);
                for blank in line.bytes().take_while(|&b| is_blank(b as char)) {
                    if cols >= width {
                        break;
                    }
                    cols = if blank == b'\t' { width } else { cols + 1 };
                    gone += 1;
                }
                new.push_str(&line[gone..]);
                if gone > 0 {
                    changes.push((start, gone, 0));
                }
            }
            start += line.len() + 1;
            at += 1;
            if at <= last {
                new.push('\n');
            }
            at <= last
        });
        if !changes.is_empty() {
            self.put_changed(from..to, &new, &changes);
        }
    }

    /// Where a Backspace at `at` goes back to when it takes a level of
    /// indentation: the stop before, over the spaces that stand between,
    /// while nothing but blanks is in front of `at` on its line. `None`
    /// when it takes one character as anywhere else, which a tab is.
    /// `unit` is asked for what a level is on a line, if it comes to
    /// that.
    pub(super) fn level_before(
        &self,
        at: usize,
        unit: impl FnOnce(usize) -> String,
    ) -> Option<usize> {
        let text = &self.doc.text;
        if text.char_before(at) != Some(' ') || text.char_before(at - 1) != Some(' ') {
            return None;
        }
        let line = text.byte_to_line(at);
        let start = text.line_to_byte(line);
        let blank = text
            .chunks(start..at)
            .all(|chunk| chunk.bytes().all(|b| is_blank(b as char)));
        if !blank {
            return None;
        }
        let width = self.level_width(&unit(line));
        let col = self.col_of(at);
        let stop = (col - 1) / width * width;
        let mut from = at;
        while at - from < col - stop && text.char_before(from) == Some(' ') {
            from -= 1;
        }
        Some(from)
    }

    // ---- the bracket at the cursor ----------------------------------------------

    /// The bracket next to the cursor, if there is one cursor and nothing
    /// is selected, and where its partner is. The bracket before the
    /// cursor goes first: it is the one that was just typed. Nothing when
    /// the partner is too far off to look for (`brackets::REACH`), and
    /// nothing for a bracket in a comment or a string that has no partner
    /// there, which is no mistake.
    ///
    /// The answer is kept until the text, the cursor or the language
    /// changes, so that drawing the same picture again costs nothing.
    pub fn bracket_pair(&mut self) -> Option<Pair> {
        let [sel] = self.sels[..] else {
            return None;
        };
        if !sel.is_empty() {
            return None;
        }
        let key = (self.doc.version(), sel.head, self.lang());
        if let Some((kept, pair)) = self.shown_pair
            && kept == key
        {
            return pair;
        }
        let text = &self.doc.text;
        let is_bracket = |c: Option<char>| c.is_some_and(|c| closer(c).or(opener(c)).is_some());
        let at = if is_bracket(text.char_before(sel.head)) {
            Some(sel.head - 1)
        } else if is_bracket(text.char_at(sel.head)) {
            Some(sel.head)
        } else {
            None
        };
        let pair = at.and_then(
            |at| match brackets::partner(&mut self.colours, &self.doc, at) {
                (_, Found::At(partner)) => Some(Pair {
                    at,
                    partner: Some(partner),
                }),
                (Class::Code, Found::Nowhere) => Some(Pair { at, partner: None }),
                _ => None,
            },
        );
        self.shown_pair = Some((key, pair));
        pair
    }

    /// Whether the colouring has now read as far as a view that was
    /// drawn before it had (see `Colouring::take_reached`). The bracket
    /// at the cursor was looked for without knowing what is a comment
    /// there, and is looked for again.
    pub fn colours_reached(&mut self) -> bool {
        let reached = self.colours.take_reached();
        if reached {
            self.shown_pair = None;
        }
        reached
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::marked;
    use super::super::{Motion, UNDO_PAUSE_MS};
    use super::*;
    use crate::colour::tests::doc;

    /// An editor on a file called `name` that holds `text`, with the
    /// cursor where `text` has a `|`.
    fn on(name: &str, text: &str) -> Editor {
        let head = text.find('|').expect("a | for the cursor");
        let mut ed = Editor::new(doc(name, &text.replacen('|', "", 1)));
        ed.rows = 20;
        ed.cols = 60;
        ed.select(head, head);
        ed
    }

    /// Types `text` the way a keyboard does, a key at a time, with Enter
    /// for every line break.
    fn keys(ed: &mut Editor, text: &str) {
        for ch in text.chars() {
            if ch == '\n' {
                ed.newline();
            } else {
                ed.type_text(&ch.to_string());
            }
        }
    }

    /// What `text`, typed into the file `name` as it stands, leaves.
    fn after(name: &str, start: &str, text: &str) -> String {
        let mut ed = on(name, start);
        keys(&mut ed, text);
        marked(&ed)
    }

    // ---- brackets and quotes ------------------------------------------------

    #[test]
    fn brackets_and_quotes_are_closed_and_typed_over() {
        let mut ed = on("a.rs", "|");
        keys(&mut ed, "call(");
        assert_eq!(marked(&ed), "call(|)");
        keys(&mut ed, "[");
        assert_eq!(marked(&ed), "call([|])");
        keys(&mut ed, "\"");
        assert_eq!(marked(&ed), "call([\"|\"])");
        keys(&mut ed, "one");
        assert_eq!(marked(&ed), "call([\"one|\"])");
        keys(&mut ed, "\"");
        assert_eq!(marked(&ed), "call([\"one\"|])");
        keys(&mut ed, "]");
        assert_eq!(marked(&ed), "call([\"one\"]|)");
        keys(&mut ed, ", {");
        assert_eq!(marked(&ed), "call([\"one\"], {|})");
        keys(&mut ed, "})");
        assert_eq!(marked(&ed), "call([\"one\"], {})|");
        // Typed blind, the line comes out as it was typed.
        assert_eq!(
            after("a.py", "|", "print(names[0], {'a': \"b\"})"),
            "print(names[0], {'a': \"b\"})|"
        );
    }

    #[test]
    fn a_closing_one_that_was_there_before_is_not_typed_over() {
        assert_eq!(after("a.rs", "call(|)", ")"), "call()|)");
        assert_eq!(after("a.rs", "let s = \"|\";", "\""), "let s = \"\"|\";");
        // Nor one of the editor's own once the cursor has left the pair.
        let mut ed = on("a.rs", "|");
        keys(&mut ed, "(a");
        ed.move_cursors(Motion::Right, false);
        ed.move_cursors(Motion::Left, false);
        keys(&mut ed, ")");
        assert_eq!(marked(&ed), "(a)|)");
        // Moving about within the pair keeps it.
        let mut ed = on("a.rs", "|");
        keys(&mut ed, "(ab");
        ed.move_cursors(Motion::Left, false);
        ed.move_cursors(Motion::Right, false);
        keys(&mut ed, ")");
        assert_eq!(marked(&ed), "(ab)|");
        // Each closing one is typed over once.
        keys(&mut ed, ")");
        assert_eq!(marked(&ed), "(ab))|");
    }

    #[test]
    fn a_pair_goes_along_with_a_line_that_is_moved() {
        // The line with the pair moves, down and up.
        let mut ed = on("a.rs", "one\n|\nthree\nfour");
        keys(&mut ed, "call(a");
        assert!(ed.move_lines(true));
        assert_eq!(marked(&ed), "one\nthree\ncall(a|)\nfour");
        keys(&mut ed, ")");
        assert_eq!(marked(&ed), "one\nthree\ncall(a)|\nfour");
        let mut ed = on("a.rs", "one\ntwo\n|\nfour");
        keys(&mut ed, "[");
        assert!(ed.move_lines(false));
        assert!(ed.move_lines(false));
        keys(&mut ed, "]");
        assert_eq!(marked(&ed), "[]|\none\ntwo\nfour");

        // A line taken out from between the two halves of a pair has
        // left it: the closing one is not typed over from there.
        let mut ed = on("a.rs", "|\nlast");
        keys(&mut ed, "{\nx");
        assert_eq!(marked(&ed), "{\n    x|\n}\nlast");
        assert!(ed.move_lines(true));
        assert_eq!(marked(&ed), "{\n}\n    x|\nlast");
        keys(&mut ed, "}");
        assert_eq!(marked(&ed), "{\n}\n    x}|\nlast");
    }

    #[test]
    fn a_pair_goes_with_the_cursor_into_the_copy_of_its_line() {
        let mut ed = on("a.rs", "one\n|\nthree");
        keys(&mut ed, "call(a");
        ed.duplicate_lines();
        assert_eq!(marked(&ed), "one\ncall(a)\ncall(a|)\nthree");
        keys(&mut ed, ")");
        assert_eq!(marked(&ed), "one\ncall(a)\ncall(a)|\nthree");
        // And is typed over once.
        keys(&mut ed, ")");
        assert_eq!(marked(&ed), "one\ncall(a)\ncall(a))|\nthree");

        // A line copied between the two halves of a pair is still
        // between them.
        let mut ed = on("a.rs", "|\nlast");
        keys(&mut ed, "{\nx");
        ed.duplicate_lines();
        assert_eq!(marked(&ed), "{\n    x\n    x|\n}\nlast");
        ed.move_cursors(Motion::Right, false);
        keys(&mut ed, "}");
        assert_eq!(marked(&ed), "{\n    x\n    x\n}|\nlast");
    }

    #[test]
    fn nothing_is_closed_inside_a_string_or_a_comment() {
        assert_eq!(after("a.rs", "let s = \"a|\";", "("), "let s = \"a(|\";");
        assert_eq!(after("a.rs", "let s = \"a|\";", "'"), "let s = \"a'|\";");
        assert_eq!(after("a.rs", "x(); // see |", "(\"["), "x(); // see (\"[|");
        assert_eq!(
            after("a.rs", "/* open\n   still |", "{"),
            "/* open\n   still {|"
        );
        assert_eq!(after("a.c", "char c = '|';", "("), "char c = '(|';");
        assert_eq!(after("a.py", "# note |", "(\""), "# note (\"|");
        assert_eq!(after("a.py", "'''doc\n|", "(\""), "'''doc\n(\"|");
        assert_eq!(after("a.json", "{\"a|\": 1}", "["), "{\"a[|\": 1}");
        assert_eq!(after("a.md", "<!-- hidden |", "("), "<!-- hidden (|");
        // After the string or the comment has ended it is code again.
        assert_eq!(after("a.rs", "let s = \"a\"; |", "("), "let s = \"a\"; (|)");
        assert_eq!(after("a.c", "/* done */ |", "\""), "/* done */ \"|\"");
        assert_eq!(after("a.json", "{\"a\": |}", "\""), "{\"a\": \"|\"}");
        // A string that ends is ended by the quote, not given a third.
        assert_eq!(after("a.py", "s = 'abc|", "'"), "s = 'abc'|");
    }

    #[test]
    fn nothing_is_closed_in_front_of_text() {
        assert_eq!(after("a.rs", "|name", "("), "(|name");
        assert_eq!(after("a.rs", "|name", "\""), "\"|name");
        assert_eq!(after("a.rs", "|(x)", "("), "(|(x)");
        // But in front of a blank, a closing bracket or a separator.
        assert_eq!(after("a.rs", "f(|)", "["), "f([|])");
        assert_eq!(after("a.rs", "f(|, 2)", "\""), "f(\"|\", 2)");
        assert_eq!(after("a.rs", "let a = | + 1;", "("), "let a = (|) + 1;");
        assert_eq!(after("a.rs", "let a = |;", "["), "let a = [|];");
    }

    #[test]
    fn a_quote_is_closed_only_where_it_opens_something() {
        // An apostrophe.
        assert_eq!(after("a.txt", "don|", "'t"), "don't|");
        assert_eq!(after("a.md", "the cat|", "'s"), "the cat's|");
        assert_eq!(
            after("a.md", "she said |", "\"hello\""),
            "she said \"hello\"|"
        );
        // String prefixes are not words.
        assert_eq!(after("a.py", "s = f|", "\""), "s = f\"|\"");
        assert_eq!(after("a.py", "s = rb|", "'"), "s = rb'|'");
        assert_eq!(after("a.py", "s = fig|", "'"), "s = fig'|");
        assert_eq!(after("a.rs", "let s = br|", "\""), "let s = br\"|\"");
        assert_eq!(after("a.c", "p = L|", "\""), "p = L\"|\"");
        // After a quote or a backslash nothing opens.
        assert_eq!(after("a.c", "s = \"a\"|", "\""), "s = \"a\"\"|");
        assert_eq!(after("a.txt", "a \\|", "\""), "a \\\"|");
        // Rust's ' is mostly a lifetime, and the character after it is
        // inside a character constant more often than not.
        assert_eq!(after("a.rs", "fn f<|", "'a>() {"), "fn f<'a>() {|}");
        assert_eq!(after("a.rs", "let c = |", "'('"), "let c = '('|");
        assert_eq!(after("a.c", "char c = |", "'('"), "char c = '('|");
    }

    #[test]
    fn three_quotes_in_python_get_three() {
        let mut ed = on("a.py", "def f():\n    |");
        keys(&mut ed, "\"\"\"");
        assert_eq!(marked(&ed), "def f():\n    \"\"\"|\"\"\"");
        keys(&mut ed, "Does it.");
        keys(&mut ed, "\"\"\"");
        assert_eq!(marked(&ed), "def f():\n    \"\"\"Does it.\"\"\"|");
        // Not elsewhere, and not when the three end a string.
        assert_eq!(after("a.rs", "let s = |", "\"\"\""), "let s = \"\"\"|");
        assert_eq!(after("a.py", "s = '''doc|", "'''"), "s = '''doc'''|");
    }

    #[test]
    fn backspace_takes_an_empty_pair_together() {
        let mut ed = on("a.rs", "|");
        keys(&mut ed, "f(\"");
        assert_eq!(marked(&ed), "f(\"|\")");
        ed.backspace();
        assert_eq!(marked(&ed), "f(|)");
        ed.backspace();
        assert_eq!(marked(&ed), "f|");
        // Not while something is in it, and not a pair that was there.
        keys(&mut ed, "(x");
        ed.move_cursors(Motion::Left, false);
        ed.backspace();
        assert_eq!(marked(&ed), "f|x)");
        let mut ed = on("a.rs", "f(|)");
        ed.backspace();
        assert_eq!(marked(&ed), "f|)");
    }

    #[test]
    fn a_closed_bracket_is_one_step_of_undo_with_its_typing() {
        let mut ed = on("a.rs", "let a = |;");
        keys(&mut ed, "(");
        assert_eq!(marked(&ed), "let a = (|);");
        assert!(ed.undo());
        assert_eq!(marked(&ed), "let a = |;");
        assert!(!ed.undo(), "one step, not one for each bracket");
        assert!(ed.redo());
        assert_eq!(marked(&ed), "let a = (|);");

        // Typing on, over the closing one and beyond, stays one step.
        let mut ed = on("a.rs", "|");
        keys(&mut ed, "f(a[0])");
        assert_eq!(marked(&ed), "f(a[0])|");
        keys(&mut ed, ";");
        assert!(ed.undo());
        assert_eq!(marked(&ed), "|");
        assert!(!ed.undo());

        // A closing one typed over after a pause changes no text, so it
        // is no step, and what is typed next starts one.
        let mut ed = on("a.rs", "|");
        keys(&mut ed, "(");
        ed.now_ms += UNDO_PAUSE_MS;
        keys(&mut ed, ")");
        keys(&mut ed, ";");
        assert!(ed.undo());
        assert_eq!(marked(&ed), "()|");
        assert!(ed.undo());
        assert_eq!(marked(&ed), "|");
    }

    #[test]
    fn a_pair_that_comes_back_with_undo_or_redo_can_be_typed_over_again() {
        let mut ed = on("a.rs", "|");
        keys(&mut ed, "fn f() {");
        ed.newline();
        assert_eq!(marked(&ed), "fn f() {\n    |\n}");
        // Enter taken back and pressed again: still one closing brace.
        assert!(ed.undo());
        assert_eq!(marked(&ed), "fn f() {|}");
        keys(&mut ed, "\na();\n}");
        assert_eq!(marked(&ed), "fn f() {\n    a();\n}|");
        // All of it taken back and done again, and then the last step
        // taken back once more: the brace is the editor's own again.
        while ed.undo() {}
        while ed.redo() {}
        assert_eq!(marked(&ed), "fn f() {\n    a();\n}|");
        assert!(ed.undo());
        assert_eq!(marked(&ed), "fn f() {\n    a();\n    |\n}");
        keys(&mut ed, "}");
        assert_eq!(marked(&ed), "fn f() {\n    a();\n}|");
    }

    #[test]
    fn several_cursors_each_get_their_pair() {
        let mut ed = on("a.rs", "a|\nb\n");
        ed.sels = vec![Selection::caret(1), Selection::caret(3)];
        keys(&mut ed, "(x)");
        assert_eq!(marked(&ed), "a(x)|\nb(x)|\n");
    }

    #[test]
    fn random_keys_in_random_texts_keep_the_pairs_true_and_undo_whole() {
        use crate::rope::tests::Rng;
        use crate::syntax::tests::random_line;
        let mut rng = Rng(0xA551_57ED);
        for round in 0..60 {
            let name = ["a.rs", "a.c", "a.py", "a.json", "a.md", "a.txt"][round % 6];
            let lines: Vec<String> = (0..rng.below(50)).map(|_| random_line(&mut rng)).collect();
            let start = lines.join("\n");
            let mut ed = on(name, &format!("|{start}"));
            for _ in 0..300 {
                match rng.below(27) {
                    0..=9 => {
                        const KEYS: [&str; 14] = [
                            "(", ")", "[", "]", "{", "}", "\"", "'", "x", " ", ":", "é", "\\", "/",
                        ];
                        ed.type_text(KEYS[rng.below(KEYS.len())]);
                    }
                    10..=11 => ed.newline(),
                    12..=13 => ed.backspace(),
                    14 => ed.delete_forward(),
                    15 => ed.move_cursors(Motion::Left, rng.below(4) == 0),
                    16 => ed.move_cursors(Motion::Right, rng.below(4) == 0),
                    17 => ed.move_cursors(Motion::Up, rng.below(4) == 0),
                    18 => ed.move_cursors(Motion::Down, rng.below(4) == 0),
                    19 => {
                        // To the start of some other line.
                        let line = rng.below(ed.doc.text.line_count());
                        let at = ed.doc.text.line_to_byte(line);
                        ed.select(at, at);
                    }
                    20 => {
                        ed.toggle_comment();
                    }
                    21 => {
                        ed.undo();
                    }
                    22 => {
                        ed.redo();
                    }
                    23..=24 => ed.indent(),
                    25 => ed.outdent(),
                    _ => ed.now_ms += UNDO_PAUSE_MS,
                }
                // Every remembered pair is a pair in the text, with a
                // cursor between its two halves.
                let text = ed.doc.text.to_string();
                for &(open, close) in &ed.pairs {
                    let (first, second) = (text.as_bytes()[open], text.as_bytes()[close]);
                    assert!(open < close, "{:?} in {text:?}", ed.pairs);
                    assert!(
                        closer(first as char) == Some(second as char)
                            || (is_quote(first as char) && first == second),
                        "{:?} in {text:?}",
                        ed.pairs
                    );
                }
                for sel in &ed.sels {
                    assert!(text.is_char_boundary(sel.head) && text.is_char_boundary(sel.anchor));
                }
                ed.bracket_pair();
            }
            while ed.undo() {}
            assert_eq!(ed.doc.text.to_string(), start, "round {round}");
        }
    }

    // ---- new lines ------------------------------------------------------------

    #[test]
    fn enter_goes_one_level_deeper_after_an_opening_bracket() {
        assert_eq!(after("a.rs", "fn main() {|", "\n"), "fn main() {\n    |");
        assert_eq!(
            after("a.rs", "    let a = [|", "\n"),
            "    let a = [\n        |"
        );
        assert_eq!(after("a.rs", "call(|", "\n"), "call(\n    |");
        // Blanks and a comment after the bracket do not hide it.
        assert_eq!(
            after("a.rs", "if a {  // why|", "\n"),
            "if a {  // why\n    |"
        );
        assert_eq!(
            after("a.c", "if (a) { /* why */ |", "\n"),
            "if (a) { /* why */ \n\t|"
        );
        // A bracket in a comment or a string opens nothing.
        assert_eq!(after("a.rs", "// see {|", "\n"), "// see {\n|");
        assert_eq!(
            after("a.rs", "    let s = \"{|", "\n"),
            "    let s = \"{\n    |"
        );
        // Nor does anything else.
        assert_eq!(after("a.rs", "    a();|", "\n"), "    a();\n    |");
        assert_eq!(after("a.rs", "    a {}|", "\n"), "    a {}\n    |");
        // In the middle of a line, what is before the cursor decides.
        assert_eq!(after("a.rs", "f(|a, b)", "\n"), "f(\n    |a, b)");
        assert_eq!(after("a.rs", "    f(a,| b)", "\n"), "    f(a,\n    | b)");
    }

    #[test]
    fn enter_goes_one_level_deeper_after_a_colon_in_python_only() {
        assert_eq!(after("a.py", "def f(x):|", "\n"), "def f(x):\n    |");
        assert_eq!(
            after("a.py", "    if x:  # why|", "\n"),
            "    if x:  # why\n        |"
        );
        assert_eq!(after("a.py", "x = [|", "\n"), "x = [\n    |");
        assert_eq!(after("a.py", "s = 'a:|", "\n"), "s = 'a:\n|");
        assert_eq!(after("a.py", "# note:|", "\n"), "# note:\n|");
        assert_eq!(after("a.py", "x = 1|", "\n"), "x = 1\n|");
        assert_eq!(after("a.rs", "'outer:|", "\n"), "'outer:\n|");
        assert_eq!(after("a.c", "    case 1:|", "\n"), "    case 1:\n    |");
        assert_eq!(after("a.txt", "Dear all:|", "\n"), "Dear all:\n|");
    }

    #[test]
    fn enter_between_two_brackets_puts_the_closing_one_below() {
        assert_eq!(
            after("a.rs", "fn main() {|}", "\n"),
            "fn main() {\n    |\n}"
        );
        assert_eq!(
            after("a.rs", "    call(|);", "\n"),
            "    call(\n        |\n    );"
        );
        assert_eq!(
            after("a.json", "{\"a\": [|]}", "\n"),
            "{\"a\": [\n    |\n]}"
        );
        // Blanks between the two go.
        assert_eq!(after("a.rs", "x = {|  }", "\n"), "x = {\n    |\n}");
        // Typed from nothing, with the closing ones put in on the way.
        assert_eq!(
            after("a.rs", "|", "fn main() {\nlet a = [\n1,"),
            "fn main() {\n    let a = [\n        1,|\n    ]\n}"
        );
        // Another closing bracket stays where it is.
        assert_eq!(after("a.rs", "f(a[|)", "\n"), "f(a[\n    |)");
    }

    #[test]
    fn a_level_is_what_the_lines_around_use() {
        let two = "{\n  \"a\": {\n    \"b\": 1\n  },\n  \"c\": [|\n}";
        assert_eq!(
            after("a.json", two, "\n"),
            two.replace("|", "\n    |"),
            "two spaces a level"
        );
        let tabs = "int f(void)\n{\n\tif (a) {|\n\t}\n}\n";
        assert_eq!(after("a.c", tabs, "\n"), tabs.replace("|", "\n\t\t|"));
        // The lines of a block comment sit one space in; that is no level.
        let c = "/*\n * A comment.\n */\nint f(void)\n{|\n    return 1;\n}\n";
        assert_eq!(after("a.c", c, "\n"), c.replace("|", "\n    |"));
        // A file that shows nothing: four spaces, or a tab in C and in
        // plain text.
        assert_eq!(after("a.py", "if x:|", "\n"), "if x:\n    |");
        assert_eq!(after("a.md", "list [|", "\n"), "list [\n    |");
        assert_eq!(after("a.c", "int f(void) {|", "\n"), "int f(void) {\n\t|");
        assert_eq!(after("a.txt", "group {|", "\n"), "group {\n\t|");
        // A line that is itself indented with a tab goes on with tabs.
        let mixed = "fn a() {\n    b();\n}\nfn c() {\n\tif d {|\n";
        assert_eq!(after("a.rs", mixed, "\n"), mixed.replace("|", "\n\t\t|"));
    }

    #[test]
    fn enter_with_its_indentation_is_one_step_of_undo() {
        let mut ed = on("a.rs", "fn main() {|}");
        ed.newline();
        assert_eq!(marked(&ed), "fn main() {\n    |\n}");
        assert!(ed.undo());
        assert_eq!(marked(&ed), "fn main() {|}");
        assert!(!ed.undo());
        assert!(ed.redo());
        assert_eq!(marked(&ed), "fn main() {\n    |\n}");
    }

    // ---- closing brackets -------------------------------------------------------

    #[test]
    fn a_closing_bracket_goes_back_to_the_indentation_of_its_partner() {
        assert_eq!(
            after("a.rs", "fn f() {\n    a();\n    |", "}"),
            "fn f() {\n    a();\n}|"
        );
        let nested = "impl A {\n    fn f() {\n        if a {\n            b();\n            |";
        assert_eq!(
            after("a.rs", nested, "}"),
            "impl A {\n    fn f() {\n        if a {\n            b();\n        }|"
        );
        assert_eq!(
            after("a.rs", nested, "}\n}\n}"),
            "impl A {\n    fn f() {\n        if a {\n            b();\n        }\n    }\n}|"
        );
        assert_eq!(
            after("a.py", "x = f(\n    1,\n    |", ")"),
            "x = f(\n    1,\n)|"
        );
        assert_eq!(
            after("a.c", "int a[] = {\n\t1,\n\t|", "}"),
            "int a[] = {\n\t1,\n}|"
        );
        // Also further in than it was.
        assert_eq!(after("a.rs", "    if a {\n|", "}"), "    if a {\n    }|");
        // Brackets of other kinds, and brackets that are not code, are
        // not its partner.
        assert_eq!(
            after(
                "a.rs",
                "fn f() {\n    g(\n        \"{\", // {\n        |",
                "}"
            ),
            "fn f() {\n    g(\n        \"{\", // {\n}|"
        );
        // Without a partner, in a comment, or after other text on the
        // line, it is simply typed.
        assert_eq!(after("a.rs", "a();\n    |", "}"), "a();\n    }|");
        assert_eq!(after("a.rs", "{\n/* a\n    |", "}"), "{\n/* a\n    }|");
        assert_eq!(after("a.rs", "{\n    a |", "}"), "{\n    a }|");
    }

    #[test]
    fn a_closing_bracket_typed_below_one_put_in_for_it_closes_once() {
        // The `}` was put in when the `{` was typed. Typing it at the
        // end of the block goes to that one.
        assert_eq!(
            after("a.rs", "|", "fn f() {\na();\n}"),
            "fn f() {\n    a();\n}|"
        );
        assert_eq!(
            after("a.rs", "|", "fn f() {\nif a {\nb();\n}\nc();\n}\n"),
            "fn f() {\n    if a {\n        b();\n    }\n    c();\n}\n|"
        );
        assert_eq!(after("a.rs", "|", "f(\n1,\n)"), "f(\n    1,\n)|");
        // An empty block.
        assert_eq!(after("a.rs", "|", "fn f() {\n}"), "fn f() {\n}|");
        // Typed at the end of the last line, it comes up to there.
        assert_eq!(after("a.rs", "|", "f(\n1)"), "f(\n    1)|");
        // With blanks only between, on one line, the cursor goes over.
        assert_eq!(after("a.rs", "|", "f( )"), "f( )|");
        // Text in between: a bracket of its own.
        assert_eq!(after("a.rs", "|x", "f(1)"), "f(1)|x");
        // So is one typed at the end of a comment or into a string.
        assert_eq!(
            after("a.py", "|", "f(\n1,  # not )"),
            "f(\n    1,  # not )|\n)"
        );
        assert_eq!(after("a.rs", "|", "f(\n\"a)"), "f(\n    \"a)|\"\n)");
        let mut ed = on("a.rs", "|");
        keys(&mut ed, "f(a, b");
        ed.move_cursors(Motion::WordLeft, false);
        keys(&mut ed, ")");
        assert_eq!(marked(&ed), "f(a, )|b)");
    }

    #[test]
    fn a_closing_bracket_and_its_indentation_are_one_step_of_undo() {
        let mut ed = on("a.rs", "fn f() {\n    a();\n    |");
        keys(&mut ed, "}");
        assert_eq!(marked(&ed), "fn f() {\n    a();\n}|");
        assert!(ed.undo());
        assert_eq!(marked(&ed), "fn f() {\n    a();\n    |");
        assert!(!ed.undo());
    }

    // ---- comments -------------------------------------------------------------

    /// An editor on `text`, where `[` and `]` are around what is
    /// selected, or `|` is at the cursor.
    fn selected(name: &str, text: &str) -> Editor {
        let Some(start) = text.find('[') else {
            return on(name, text);
        };
        let end = text.find(']').expect("a ] for the [") - 1;
        let mut ed = on(name, &text.replacen('[', "|", 1).replacen(']', "", 1));
        ed.select(start, end);
        ed
    }

    /// The text as a save would write it.
    fn saved(ed: &Editor) -> String {
        let mut out = Vec::new();
        ed.doc.write_to(&mut out).unwrap();
        String::from_utf8(out).unwrap()
    }

    fn toggled(name: &str, text: &str) -> String {
        let mut ed = selected(name, text);
        assert!(ed.toggle_comment());
        marked(&ed)
    }

    #[test]
    fn the_line_of_the_cursor_becomes_a_comment_and_code_again() {
        assert_eq!(toggled("a.rs", "    let a| = 1;\n"), "    // let a| = 1;\n");
        assert_eq!(toggled("a.rs", "    // let a| = 1;\n"), "    let a| = 1;\n");
        assert_eq!(toggled("a.rs", "    //let a| = 1;\n"), "    let a| = 1;\n");
        assert_eq!(toggled("a.py", "x = 1|"), "# x = 1|");
        assert_eq!(toggled("a.py", "# x = 1|"), "x = 1|");
        assert_eq!(toggled("a.c", "\tint a;|\n"), "\t// int a;|\n");
        assert_eq!(toggled("a.json", "  \"a\": 1,|\n"), "  // \"a\": 1,|\n");
        assert_eq!(toggled("a.md", "Some |text.\n"), "<!-- Some |text. -->\n");
        assert_eq!(toggled("a.md", "<!-- Some |text. -->\n"), "Some |text.\n");
        // A cursor before the sign moves along with its line; one in the
        // sign that goes ends up where the sign was.
        assert_eq!(toggled("a.rs", "|a();"), "// |a();");
        assert_eq!(toggled("a.rs", "  /|/ a();"), "  |a();");
        // An empty line gets the sign, ready for the comment.
        assert_eq!(toggled("a.rs", "a();\n    |\n"), "a();\n    // |\n");
    }

    #[test]
    fn selected_lines_are_commented_together_in_one_column() {
        let code = "fn f() {\n    [if a {\n        b();\n\n    }]\n}\n";
        let comment = "fn f() {\n    [// if a {\n    //     b();\n\n    // }]\n}\n";
        assert_eq!(toggled("a.rs", code), comment);
        assert_eq!(toggled("a.rs", comment), code);
        // If one of them is not a comment yet, all get the sign.
        assert_eq!(
            toggled("a.py", "[# a = 1\nb = 2]\n"),
            "[# # a = 1\n# b = 2]\n"
        );
        // A selection that ends at the start of a line leaves it alone.
        assert_eq!(toggled("a.py", "[a = 1\n]b = 2\n"), "[# a = 1\n]b = 2\n");
        // One that starts where the sign goes takes the sign in.
        assert_eq!(
            toggled("a.c", "a();\n[b();\nc]();\n"),
            "a();\n[// b();\n// c]();\n"
        );
        // Markdown's comments close as well.
        assert_eq!(
            toggled("a.md", "[one\n\ntwo]\n"),
            "[<!-- one -->\n\n<!-- two -->]\n"
        );
        assert_eq!(
            toggled("a.md", "[<!-- one -->\n\n<!-- two -->]\n"),
            "[one\n\ntwo]\n"
        );
    }

    #[test]
    fn comment_signs_go_in_one_step_of_undo_and_leave_no_trace() {
        let text = "fn f() {\n    [a();\n    b();]\n}\n";
        let mut ed = selected("a.rs", text);
        assert!(ed.toggle_comment());
        assert_eq!(marked(&ed), "fn f() {\n    [// a();\n    // b();]\n}\n");
        assert!(ed.undo());
        assert_eq!(marked(&ed), text);
        assert!(!ed.undo());
        assert!(ed.redo());
        assert!(ed.toggle_comment());
        assert_eq!(marked(&ed), text);
        // Mixed line ends are kept, also by Markdown's closing sign.
        let mut ed = selected("a.md", "[one\r\ntwo]\n");
        assert_eq!(saved(&ed), "one\r\ntwo\n", "kept as they are");
        assert!(ed.toggle_comment());
        assert_eq!(saved(&ed), "<!-- one -->\r\n<!-- two -->\n");
        assert!(ed.toggle_comment());
        assert_eq!(saved(&ed), "one\r\ntwo\n");
    }

    #[test]
    fn plain_text_has_no_comments() {
        let mut ed = on("a.txt", "some |text\n");
        assert!(!ed.toggle_comment());
        assert_eq!(marked(&ed), "some |text\n");
        assert!(!ed.undo());
    }

    // ---- a selection -----------------------------------------------------------

    #[test]
    fn a_bracket_or_quote_typed_over_a_selection_goes_around_it() {
        let mut ed = selected("a.rs", "let a = [b + c];");
        ed.type_text("(");
        assert_eq!(marked(&ed), "let a = ([b + c]);");
        ed.type_text("\"");
        assert_eq!(marked(&ed), "let a = (\"[b + c]\");");
        ed.type_text("{");
        assert_eq!(marked(&ed), "let a = (\"{[b + c]}\");");
        // Also where nothing is closed by itself: in a comment, in a
        // string, and the ' of Rust.
        let around = |name: &str, text: &str, ch: &str| {
            let mut ed = selected(name, text);
            ed.type_text(ch);
            marked(&ed)
        };
        assert_eq!(around("a.rs", "// see [this]", "\""), "// see \"[this]\"");
        assert_eq!(around("a.py", "s = 'a [b] c'", "("), "s = 'a ([b]) c'");
        assert_eq!(around("a.rs", "let c = [x];", "'"), "let c = '[x]';");
        assert_eq!(around("a.txt", "the [cat] sat", "'"), "the '[cat]' sat");
        // Over lines, and with text right behind it.
        assert_eq!(
            around("a.rs", "f();\n[g();\nh();]i();\n", "{"),
            "f();\n{[g();\nh();]}i();\n"
        );
        // A selection made backwards stays backwards.
        let mut ed = on("a.rs", "let a = b|;");
        ed.select(9, 8);
        ed.type_text("(");
        assert_eq!(marked(&ed), "let a = ([b]);");
        assert_eq!((ed.sels[0].anchor, ed.sels[0].head), (10, 9));
    }

    #[test]
    fn anything_else_typed_over_a_selection_replaces_it() {
        let mut ed = on("a.rs", "f(x|)");
        ed.select(2, 3);
        ed.type_text(")");
        assert_eq!(marked(&ed), "f()|)");
        let mut ed = on("a.rs", "f(x|)");
        ed.select(2, 3);
        ed.type_text("y");
        assert_eq!(marked(&ed), "f(y|)");
        // Text that is pasted or typed in one piece is not a key.
        let mut ed = on("a.rs", "f(x|)");
        ed.select(2, 3);
        ed.insert("(");
        assert_eq!(marked(&ed), "f((|)");
    }

    #[test]
    fn what_goes_around_a_selection_is_one_step_of_undo() {
        let text = "let a = [b + c];";
        let mut ed = selected("a.rs", text);
        ed.type_text("(");
        ed.type_text("\"");
        assert_eq!(marked(&ed), "let a = (\"[b + c]\");");
        assert!(ed.undo());
        assert_eq!(marked(&ed), "let a = ([b + c]);");
        assert!(ed.undo());
        assert_eq!(marked(&ed), text);
        assert!(!ed.undo(), "one step each, not one for each half");
        assert!(ed.redo());
        assert_eq!(marked(&ed), "let a = ([b + c]);");
        // What is typed next replaces the selection, in a step of its
        // own; the closing one that went around is not typed over.
        keys(&mut ed, "x)");
        assert_eq!(marked(&ed), "let a = (x)|);");
        assert!(ed.undo());
        assert_eq!(marked(&ed), "let a = ([b + c]);");
        assert!(ed.undo());
        assert_eq!(marked(&ed), text);
    }

    #[test]
    fn several_selections_are_each_gone_around_and_a_cursor_gets_its_pair() {
        let mut ed = on("a.rs", "a b c |");
        ed.sels = vec![
            Selection::new(0, 1),
            Selection::new(2, 3),
            Selection::caret(6),
        ];
        ed.type_text("(");
        assert_eq!(marked(&ed), "([a]) ([b]) c (|)");
        ed.type_text("\"");
        assert_eq!(marked(&ed), "(\"[a]\") (\"[b]\") c (\"|\")");
        assert!(ed.undo());
        assert!(ed.undo());
        assert_eq!(marked(&ed), "[a] [b] c |");
        // Two selections that touch.
        let mut ed = on("a.rs", "ab|");
        ed.sels = vec![Selection::new(0, 1), Selection::new(1, 2)];
        ed.type_text("{");
        assert_eq!(marked(&ed), "{[a]}{[b]}");
    }

    // ---- levels -----------------------------------------------------------------

    fn tabbed(name: &str, text: &str) -> String {
        let mut ed = selected(name, text);
        ed.indent();
        marked(&ed)
    }

    fn untabbed(name: &str, text: &str) -> String {
        let mut ed = selected(name, text);
        ed.outdent();
        marked(&ed)
    }

    fn backspaced(name: &str, text: &str) -> String {
        let mut ed = on(name, text);
        ed.backspace();
        marked(&ed)
    }

    #[test]
    fn tab_puts_in_one_level_of_what_the_text_uses() {
        let py = "def f():\n    if a:\n        b = 1\n";
        assert_eq!(
            tabbed("a.py", &format!("{py}|c = 2\n")),
            format!("{py}    |c = 2\n")
        );
        let json = "{\n  \"a\": {\n    \"b\": 1\n  },\n";
        assert_eq!(
            tabbed("a.json", &format!("{json}|\"c\": 2\n")),
            format!("{json}  |\"c\": 2\n")
        );
        let c = "int f(void)\n{\n\tif (a)\n\t\treturn 1;\n";
        assert_eq!(
            tabbed("a.c", &format!("{c}\t|return 0;\n")),
            format!("{c}\t\t|return 0;\n")
        );
        // A text that shows nothing: what is usual for the language.
        assert_eq!(tabbed("a.py", "|"), "    |");
        assert_eq!(tabbed("a.rs", "|"), "    |");
        assert_eq!(tabbed("a.c", "|"), "\t|");
        assert_eq!(tabbed("a.txt", "|"), "\t|");
    }

    #[test]
    fn tab_with_spaces_goes_to_the_next_stop() {
        let py = "def f():\n    a = 1\n";
        assert_eq!(
            tabbed("a.py", &format!("{py}  |b = 2\n")),
            format!("{py}    |b = 2\n")
        );
        assert_eq!(
            tabbed("a.py", &format!("{py}     |b = 2\n")),
            format!("{py}        |b = 2\n")
        );
        // Also behind text: `a = 1` ends in column 9, the stop is 12.
        assert_eq!(
            tabbed("a.py", &format!("{py}    c = 3|# d\n")),
            format!("{py}    c = 3   |# d\n")
        );
        // What is selected within a line goes for it.
        assert_eq!(
            tabbed("a.py", &format!("{py}  [b = 2]\n")),
            format!("{py}    |\n")
        );
        // Every cursor to its own stop.
        let mut ed = on("a.py", &format!("{py}|x\nyy = 1\n"));
        ed.sels = vec![Selection::caret(py.len()), Selection::caret(py.len() + 8)];
        ed.indent();
        assert_eq!(marked(&ed), format!("{py}    |x\nyy = 1  |\n"));
        // The line of the cursor does not say what a level is: here it
        // is three further in than the line above it.
        assert_eq!(
            tabbed("a.py", &format!("{py}       |b = 2\n")),
            format!("{py}        |b = 2\n")
        );
    }

    #[test]
    fn backspace_in_the_indentation_takes_a_level() {
        let py = "def f():\n    if a:\n";
        assert_eq!(
            backspaced("a.py", &format!("{py}        |b = 1\n")),
            format!("{py}    |b = 1\n")
        );
        assert_eq!(
            backspaced("a.py", &format!("{py}    |b = 1\n")),
            format!("{py}|b = 1\n")
        );
        // Then, as ever, the line break.
        assert_eq!(
            backspaced("a.py", &format!("{py}|b = 1\n")),
            "def f():\n    if a:|b = 1\n"
        );
        // From between stops, to the stop before.
        assert_eq!(
            backspaced("a.py", &format!("{py}         |b\n")),
            format!("{py}        |b\n")
        );
        assert_eq!(
            backspaced("a.py", &format!("{py}       |b\n")),
            format!("{py}    |b\n")
        );
        assert_eq!(
            backspaced("a.py", &format!("{py}  |b\n")),
            format!("{py}|b\n")
        );
        // With the cursor inside the indentation, what is before it.
        assert_eq!(
            backspaced("a.py", &format!("{py}    |    b\n")),
            format!("{py}|    b\n")
        );
        // On a line with nothing else, as Enter leaves it.
        assert_eq!(after("a.py", "def f():|", "\n"), "def f():\n    |");
        assert_eq!(backspaced("a.py", "def f():\n    |"), "def f():\n|");
        // Two spaces a level.
        let json = "{\n  \"a\": {\n    \"b\": 1,\n";
        assert_eq!(
            backspaced("a.json", &format!("{json}    |\"c\": 2\n")),
            format!("{json}  |\"c\": 2\n")
        );
        // Behind text a space is a space.
        assert_eq!(
            backspaced("a.py", &format!("{py}    b =    |1\n")),
            format!("{py}    b =   |1\n")
        );
    }

    #[test]
    fn backspace_takes_a_tab_and_the_spaces_after_tabs() {
        let c = "int f(void)\n{\n\tif (a)\n";
        assert_eq!(
            backspaced("a.c", &format!("{c}\t\t|g();\n")),
            format!("{c}\t|g();\n")
        );
        assert_eq!(
            backspaced("a.c", &format!("{c}\t|g();\n")),
            format!("{c}|g();\n")
        );
        // Spaces that line something up after the tabs go to the tab.
        assert_eq!(
            backspaced("a.c", &format!("{c}\t\t   |b);\n")),
            format!("{c}\t\t|b);\n")
        );
        // Spaces alone are taken a tab's width at a time.
        assert_eq!(
            backspaced("a.c", &format!("{c}      |g();\n")),
            format!("{c}    |g();\n")
        );
        assert_eq!(
            backspaced("a.c", &format!("{c}    |g();\n")),
            format!("{c}|g();\n")
        );
    }

    #[test]
    fn a_level_typed_or_taken_is_one_step_of_undo() {
        let py = "def f():\n    a = 1\n";
        let mut ed = on("a.py", &format!("{py}|b = 2\n"));
        ed.indent();
        assert_eq!(marked(&ed), format!("{py}    |b = 2\n"));
        assert!(ed.undo());
        assert_eq!(marked(&ed), format!("{py}|b = 2\n"));
        assert!(!ed.undo(), "one step, not one for each space");
        assert!(ed.redo());
        ed.now_ms += UNDO_PAUSE_MS;
        ed.backspace();
        assert_eq!(marked(&ed), format!("{py}|b = 2\n"));
        assert!(ed.undo());
        assert_eq!(marked(&ed), format!("{py}    |b = 2\n"));
        assert!(ed.undo());
        assert!(!ed.undo());

        // Like other keys, Tab is part of the typing around it, and
        // Backspace of a run of Backspaces.
        let mut ed = on("a.py", &format!("{py}|"));
        ed.indent();
        ed.indent();
        keys(&mut ed, "b");
        assert_eq!(marked(&ed), format!("{py}        b|"));
        assert!(ed.undo());
        assert_eq!(marked(&ed), format!("{py}|"));
        assert!(!ed.undo());
        let mut ed = on("a.py", &format!("{py}        |b"));
        ed.backspace();
        ed.backspace();
        assert_eq!(marked(&ed), format!("{py}|b"));
        assert!(ed.undo());
        assert_eq!(marked(&ed), format!("{py}        |b"));
        assert!(!ed.undo());
    }

    #[test]
    fn tab_and_shift_tab_move_the_selected_lines_a_level() {
        let out = "def f():\n    a = 1\n[b = 2\n\nc = 3]\nd = 4\n";
        let inside = "def f():\n    a = 1\n[    b = 2\n\n    c = 3]\nd = 4\n";
        assert_eq!(tabbed("a.py", out), inside, "the empty line stays empty");
        assert_eq!(untabbed("a.py", inside), out);
        // From the middle of one line to the middle of another.
        assert_eq!(
            tabbed("a.py", "def f():\n    a = 1\nb [= 2\nc =] 3\n"),
            "def f():\n    a = 1\n    b [= 2\n    c =] 3\n"
        );
        // A selection that ends at the start of a line leaves it alone.
        assert_eq!(
            tabbed("a.py", "def f():\n    a = 1\n[b = 2\n]c = 3\n"),
            "def f():\n    a = 1\n[    b = 2\n]c = 3\n"
        );
        // Tabs.
        let c = "int f(void)\n{\n[\tg();\n\th();]\n}\n";
        let deeper = "int f(void)\n{\n[\t\tg();\n\t\th();]\n}\n";
        assert_eq!(tabbed("a.c", c), deeper);
        assert_eq!(untabbed("a.c", deeper), c);
        // Two spaces.
        assert_eq!(
            tabbed("a.json", "{\n  \"a\": 1,\n[\"b\": 2,\n\"c\": 3]\n}\n"),
            "{\n  \"a\": 1,\n[  \"b\": 2,\n  \"c\": 3]\n}\n"
        );
    }

    #[test]
    fn lines_moved_a_level_keep_their_places_to_each_other() {
        // The second line is lined up under the `a`, five columns in.
        let call = "def f():\n    if e:\n        pass\n[g(a,\n  b)\nh(c,\n       d)]\n";
        let deeper =
            "def f():\n    if e:\n        pass\n[    g(a,\n      b)\n    h(c,\n           d)]\n";
        assert_eq!(tabbed("a.py", call), deeper);
        assert_eq!(untabbed("a.py", deeper), call);
        // A line with less than a level loses what it has, one with none
        // stays, and if none has any there is nothing to undo.
        assert_eq!(
            untabbed("a.py", call),
            "def f():\n    if e:\n        pass\n[g(a,\nb)\nh(c,\n   d)]\n"
        );
        let mut ed = selected("a.py", "[a = 1\nb = 2]\n");
        ed.outdent();
        assert_eq!(marked(&ed), "[a = 1\nb = 2]\n");
        assert!(!ed.undo());
        assert!(!ed.doc.modified);
    }

    #[test]
    fn a_line_that_starts_with_a_tab_is_moved_by_a_tab() {
        // In a text of spaces, and a line of spaces in a text of tabs.
        let mixed = "def f():\n    a = 1\n[    b = 2\n\tc = 3]\n";
        assert_eq!(
            tabbed("a.py", mixed),
            "def f():\n    a = 1\n[        b = 2\n\t\tc = 3]\n"
        );
        assert_eq!(
            untabbed("a.py", mixed),
            "def f():\n    a = 1\n[b = 2\nc = 3]\n"
        );
        let c = "int f(void)\n{\n\tg();\n[    h();\n\ti();]\n}\n";
        assert_eq!(
            tabbed("a.c", c),
            "int f(void)\n{\n\tg();\n[\t    h();\n\t\ti();]\n}\n"
        );
        assert_eq!(
            untabbed("a.c", c),
            "int f(void)\n{\n\tg();\n[h();\ni();]\n}\n"
        );
        // Spaces before a tab that the tab swallows go with it.
        assert_eq!(untabbed("a.c", "\tg();\n  \th();|\n"), "\tg();\nh();|\n");
    }

    #[test]
    fn shift_tab_takes_a_level_off_the_line_of_the_cursor() {
        let py = "def f():\n    if a:\n";
        assert_eq!(
            untabbed("a.py", &format!("{py}        b = |1\n")),
            format!("{py}    b = |1\n")
        );
        // A cursor in what goes ends up at the start of the line.
        assert_eq!(
            untabbed("a.py", &format!("{py}  |      b = 1\n")),
            format!("{py}|    b = 1\n")
        );
        assert_eq!(
            untabbed("a.py", &format!("{py}      |  b = 1\n")),
            format!("{py}  |  b = 1\n")
        );
        // A line with nothing but its indentation.
        assert_eq!(
            untabbed("a.py", &format!("{py}        |")),
            format!("{py}    |")
        );
        // Two cursors on one line take one level, and two in what goes
        // become one.
        let mut ed = on("a.py", &format!("{py}        b = 1|\n"));
        ed.sels = vec![
            Selection::caret(py.len() + 1),
            Selection::caret(py.len() + 3),
        ];
        ed.outdent();
        assert_eq!(marked(&ed), format!("{py}|    b = 1\n"));
    }

    #[test]
    fn several_selections_move_all_their_lines() {
        let mut ed = on("a.py", "def f():\n    a = 1\nb\nc\nd\ne|\n");
        // `b` to `c`, and a cursor before `e`.
        ed.sels = vec![Selection::new(19, 22), Selection::caret(25)];
        ed.indent();
        assert_eq!(
            marked(&ed),
            "def f():\n    a = 1\n[    b\n    c]\nd\n    |e\n"
        );
        ed.outdent();
        assert_eq!(marked(&ed), "def f():\n    a = 1\n[b\nc]\nd\n|e\n");
    }

    #[test]
    fn lines_moved_a_level_are_one_step_of_undo() {
        let text = "def f():\n    a = 1\n[b = 2\nc = 3]\n";
        let mut ed = selected("a.py", text);
        ed.indent();
        ed.indent();
        assert_eq!(
            marked(&ed),
            "def f():\n    a = 1\n[        b = 2\n        c = 3]\n"
        );
        ed.outdent();
        let once = "def f():\n    a = 1\n[    b = 2\n    c = 3]\n";
        assert_eq!(marked(&ed), once);
        assert!(ed.undo());
        assert!(ed.undo());
        assert_eq!(marked(&ed), once);
        assert!(ed.undo());
        assert_eq!(marked(&ed), text);
        assert!(!ed.undo(), "one step for each key, not one for each line");
        assert!(!ed.doc.modified);
        assert!(ed.redo());
        assert_eq!(marked(&ed), once);
        // Mixed line ends are kept.
        let mut ed = selected("a.py", "[a\r\nb]\n");
        ed.indent();
        assert_eq!(saved(&ed), "    a\r\n    b\n");
        ed.outdent();
        assert_eq!(saved(&ed), "a\r\nb\n");
    }

    // ---- the bracket at the cursor ----------------------------------------------

    /// The text with `<` and `>` put around the bracket at the cursor
    /// and around its partner; `!` after one that has none.
    fn shown(name: &str, text: &str) -> String {
        let mut ed = on(name, text);
        let mut out = ed.doc.text.to_string();
        let Some(pair) = ed.bracket_pair() else {
            return out;
        };
        let mut places = vec![pair.at];
        places.extend(pair.partner);
        places.sort();
        for at in places.into_iter().rev() {
            out.insert(at + 1, if pair.partner.is_some() { '>' } else { '!' });
            out.insert(at, '<');
        }
        out
    }

    #[test]
    fn the_bracket_at_the_cursor_and_its_partner_are_found() {
        assert_eq!(shown("a.rs", "f(|a[0], b)"), "f<(>a[0], b<)>");
        assert_eq!(shown("a.rs", "f(a[0], b)|"), "f<(>a[0], b<)>");
        assert_eq!(shown("a.rs", "f(a|[0], b)"), "f(a<[>0<]>, b)");
        assert_eq!(shown("a.rs", "f(a[0|], b)"), "f(a<[>0<]>, b)");
        assert_eq!(shown("a.rs", "f(a[|0], b)"), "f(a<[>0<]>, b)");
        // Between two brackets, the one before the cursor.
        assert_eq!(shown("a.rs", "f(g()|)"), "f(g<(><)>)");
        assert_eq!(shown("a.rs", "f(a)|(b)"), "f<(>a<)>(b)");
        // Not next to one.
        assert_eq!(shown("a.rs", "f(a, |b)"), "f(a, b)");
        // Over lines, past brackets that are not code.
        assert_eq!(
            shown("a.rs", "fn f() {|\n    g(\"}\"); // }\n}\n"),
            "fn f() <{>\n    g(\"}\"); // }\n<}>\n"
        );
        assert_eq!(
            shown("a.py", "x = [\n    ']',  # ]\n]|\n"),
            "x = <[>\n    ']',  # ]\n<]>\n"
        );
        // One without a partner; in a comment or a string that is
        // nothing to point out.
        assert_eq!(shown("a.rs", "f(a]|)"), "f(a<]!)");
        assert_eq!(shown("a.rs", "f(|"), "f<(!");
        assert_eq!(shown("a.rs", "f(\"a]|\") // b)"), "f(\"a]\") // b)");
        assert_eq!(shown("a.rs", "f(\"a]\") // b)|"), "f(\"a]\") // b)");
        assert_eq!(shown("a.rs", "f(\"[a]|\") // (b)"), "f(\"<[>a<]>\") // (b)");
        // In plain text too.
        assert_eq!(shown("a.txt", "see (the [note]|)"), "see (the <[>note<]>)");
    }

    #[test]
    fn nothing_is_shown_while_something_is_selected_or_for_several_cursors() {
        let mut ed = on("a.rs", "f(|a)");
        assert!(ed.bracket_pair().is_some());
        ed.move_cursors(Motion::Right, true);
        assert_eq!(ed.bracket_pair(), None);
        ed.sels = vec![Selection::caret(2), Selection::caret(4)];
        assert_eq!(ed.bracket_pair(), None);
    }

    #[test]
    fn the_pair_is_found_again_only_when_something_changed() {
        let body = "    call(1, [2, 3]);\n".repeat(500);
        let mut ed = on("a.rs", &format!("fn f() {{|\n{body}}}\n"));
        let pair = ed.bracket_pair().expect("a pair");
        assert_eq!(pair.partner, Some(ed.doc.text.len() - 2));
        let read = ed.colours.read;
        assert_eq!(ed.bracket_pair(), Some(pair));
        assert_eq!(ed.colours.read, read, "asked again, nothing is read");
        // An edit between the two moves the partner.
        ed.move_cursors(Motion::Down, false);
        ed.move_cursors(Motion::Home, false);
        assert_eq!(ed.bracket_pair(), None);
        ed.type_text("x");
        ed.move_cursors(Motion::Up, false);
        ed.move_cursors(Motion::End, false);
        let pair = ed.bracket_pair().expect("a pair");
        assert_eq!(pair.partner, Some(ed.doc.text.len() - 2));
        // An undo that takes the closing one away leaves it alone.
        ed.move_cursors(Motion::DocEnd, false);
        ed.backspace();
        ed.backspace();
        ed.move_cursors(Motion::DocStart, false);
        ed.move_cursors(Motion::End, false);
        let alone = ed.bracket_pair().expect("a bracket");
        assert_eq!((alone.at, alone.partner), (pair.at, None));
    }

    #[test]
    #[ignore = "timing run on a 30 MB text"]
    fn typing_help_timing() {
        use crate::colour::tests::rust_text;
        use std::time::Instant;
        let text = format!("mod sums {{\n{}}}\n", rust_text(30 * 1024 * 1024 / 190));
        let mut ed = Editor::new(doc("big.rs", &text));
        ed.rows = 60;
        ed.cols = 120;
        let (bytes, lines) = (ed.doc.text.len(), ed.doc.text.line_count());
        println!("{} MB of Rust, {lines} lines", bytes >> 20);
        // The background work is done: every line's state is known.
        let t = Instant::now();
        ed.colours.mark_at(&ed.doc, usize::MAX);
        println!("read to the end once: {:.0?}", t.elapsed());
        let timed = |ed: &mut Editor, what: &str, f: &mut dyn FnMut(&mut Editor)| {
            let (t, was) = (Instant::now(), ed.colours.read);
            f(ed);
            let took = t.elapsed();
            println!("{what}: {took:.1?}, {} bytes read", ed.colours.read - was);
        };

        // The outermost pair is out of reach from either end.
        ed.select(10, 10);
        timed(&mut ed, "partner of the first {, not found", &mut |ed| {
            assert_eq!(ed.bracket_pair(), None);
        });
        timed(&mut ed, "the same asked again", &mut |ed| {
            assert_eq!(ed.bracket_pair(), None);
        });
        ed.select(bytes - 1, bytes - 1);
        timed(&mut ed, "partner of the last }, not found", &mut |ed| {
            assert_eq!(ed.bracket_pair(), None);
        });

        // In the middle: a function's braces, and the keys that get help.
        let line = lines / 2 / 10 * 10 + 2;
        let at = ed.doc.text.line_range(line).end;
        assert_eq!(ed.doc.text.char_before(at), Some('{'));
        ed.select(at, at);
        timed(&mut ed, "partner of a function's {", &mut |ed| {
            assert!(ed.bracket_pair().is_some_and(|pair| pair.partner.is_some()));
        });
        timed(&mut ed, "Enter after the {", &mut |ed| ed.newline());
        timed(&mut ed, "( typed and closed", &mut |ed| ed.type_text("("));
        timed(&mut ed, ") typed over", &mut |ed| ed.type_text(")"));
        timed(&mut ed, "\" typed and closed", &mut |ed| ed.type_text("\""));
        ed.type_text("\"");
        timed(&mut ed, "Enter", &mut |ed| ed.newline());
        timed(&mut ed, "} typed, back to the fn", &mut |ed| {
            ed.type_text("}")
        });
        let brace = ed.cursor().head - 1;
        assert_eq!(ed.doc.text.char_before(brace), Some('\n'), "out to the fn");
        timed(&mut ed, "Ctrl+/ on one line", &mut |ed| {
            ed.toggle_comment();
        });
        timed(&mut ed, "Ctrl+/ on 1,000 lines", &mut |ed| {
            ed.select(at, ed.doc.text.line_to_byte(line + 1000));
            ed.toggle_comment();
        });
        timed(&mut ed, "undo of that", &mut |ed| {
            ed.undo();
        });
        timed(&mut ed, "Ctrl+/ on every line", &mut |ed| {
            ed.select_all();
            ed.toggle_comment();
        });
        timed(&mut ed, "undo of that", &mut |ed| {
            ed.undo();
        });
        // Levels: at the cursor, and in front of lines.
        ed.select(at + 1, at + 1);
        // The first edits after a whole text was put back cost a little
        // more, whatever they are.
        timed(&mut ed, "a letter, first after that undo", &mut |ed| {
            ed.type_text("x")
        });
        ed.now_ms += UNDO_PAUSE_MS;
        timed(&mut ed, "a letter, after a pause", &mut |ed| {
            ed.type_text("x")
        });
        ed.now_ms += UNDO_PAUSE_MS;
        ed.select(at + 1, at + 1);
        timed(&mut ed, "Tab at the start of a line", &mut |ed| ed.indent());
        timed(&mut ed, "Backspace over that level", &mut |ed| {
            ed.backspace()
        });
        timed(&mut ed, "Tab on 1,000 lines", &mut |ed| {
            ed.select(at, ed.doc.text.line_to_byte(line + 1000));
            ed.indent();
        });
        timed(&mut ed, "Shift+Tab on them", &mut |ed| ed.outdent());
        timed(&mut ed, "Tab on every line", &mut |ed| {
            ed.select_all();
            ed.indent();
        });
        timed(&mut ed, "Shift+Tab on every line", &mut |ed| ed.outdent());
        timed(&mut ed, "undo of that", &mut |ed| {
            ed.undo();
        });
        timed(&mut ed, "( around all of the text", &mut |ed| {
            ed.type_text("(")
        });
        while ed.undo() {}
        assert!(ed.doc.text.to_string() == text);
    }
}
