//! The minimap: the whole text shrunk into a narrow column at the right
//! edge of a pane, with the part that is on screen marked in it.
//!
//! A character is one pixel wide. A line is two pixels high while all the
//! lines fit that way, which is the text as it is on screen made eight
//! times smaller each way; one pixel high while they fit like that; and
//! in a longer text several lines share a row of pixels, as many as it
//! takes for the last line to be at the bottom of the column. How dark a
//! pixel is says how much of the character is in that part of its cell,
//! and its colour is the character's own (see `colour.rs`).
//!
//! A row that stands for several lines is made from a few of them, at
//! most `SAMPLES`, not from all: a column of some hundred rows is a few
//! hundred lines to read, however long the text is.
//!
//! What a line starts inside of, a comment or a string, decides its
//! colours, and the colouring knows it only at its marks, some time
//! after an edit. Where rows stand for fewer lines than marks are apart,
//! every line is read, one after the other, and what each starts inside
//! of follows from the one before: such a picture is exact whatever the
//! colouring has got to. Where rows stand for more, the lines shown are
//! the lines at marks, with the states that are noted there as they are
//! (`Colouring::noted`): nothing is read between a mark and a line, and
//! nothing to bring the marks up to date. That picture is made again
//! when the colouring has read the text to its end.
//!
//! The picture is kept (`Picture`) and made again only when the text, the
//! marks, the colours or the size of the column are no longer the ones it
//! was made from. Moving through the text only moves the mark of what is
//! on screen, which is not part of the picture. It is made a part at a
//! time (`Picture::work`): a frame makes as much of it as a few hundred
//! lines take to read and shows the rest as it was, and each `Tick`
//! after it goes on from there. After an edit that leaves the number of
//! lines as it was, the making starts at the row of the first changed
//! line and stops at the first row past the change that starts inside of
//! what it did before: all that follows is as it was.

use crate::canvas::stained;
use crate::colour::{Colouring, MARK_LINES};
use crate::font::Font;
use crate::rope::Rope;
use crate::syntax::{Kind, Sink, Span, State, scan};
use crate::theme::Theme;
use std::ops::Range;

/// The most columns of a line that are shown, and so the most pixels the
/// minimap is wide.
pub const COLS: usize = 80;
/// A pane gives the minimap this part of the room it has for text...
const SHARE: i32 = 5;
/// ...and none at all when that comes to fewer pixels than this.
const NARROWEST: i32 = 20;
/// The most lines that a row of pixels is made from.
const SAMPLES: usize = 4;
/// The mark of what is on screen is at least this many pixels high, so
/// that it can be seen and taken hold of in a very long text.
const WINDOW_LEAST: usize = 4;
/// Of a line longer than this, only the start is read, and its colours
/// are those of the start read by itself.
const WIDE_LINE: usize = 4096;
/// How much of such a line is read: more than the columns shown can
/// take, so that what a scanner looks ahead for is mostly there.
const START_BYTES: usize = COLS * 4 + 80;
/// What a seek, which finds a line by its number, counts for in a budget
/// of lines read.
const SEEK_LINES: usize = 4;
/// A reader that has nothing to learn from the lines it passes steps
/// over at most this many, and seeks for more.
const STEP_LINES: usize = 64;
/// How dark a pixel is for each pixel of the glyph in the part of the
/// cell it stands for, out of 255: for a half cell of 64 pixels, and for
/// a whole one of 128. Glyphs are thin, so this is more than their
/// share.
const INK_HALF: u32 = 12;
const INK_WHOLE: u32 = 9;

/// How wide the minimap is in a pane with `room` pixels for its text and
/// the minimap together, with the line down its left edge; 0 for a pane
/// too narrow to have one.
pub fn width(room: i32) -> i32 {
    let width = (room / SHARE).min(COLS as i32 + 1);
    if width < NARROWEST { 0 } else { width }
}

/// How the lines of a text are laid out down a column of pixels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rows {
    lines: usize,
    height: usize,
}

impl Rows {
    pub fn new(lines: usize, height: i32) -> Rows {
        Rows {
            lines: lines.max(1),
            height: height.max(0) as usize,
        }
    }

    /// How many rows of pixels a line has: 2 or 1, or 0 when there are
    /// more lines than rows and lines share them.
    pub fn pitch(&self) -> usize {
        if self.lines * 2 <= self.height {
            2
        } else if self.lines <= self.height {
            1
        } else {
            0
        }
    }

    /// How many rows the text takes, from the top of the column.
    pub fn count(&self) -> usize {
        match self.pitch() {
            0 => self.height,
            pitch => self.lines * pitch,
        }
    }

    /// The lines that `row` stands for: one, or those that share it.
    /// Every line is in one row or, with a pitch of 2, in two.
    pub fn lines_of(&self, row: usize) -> Range<usize> {
        match self.pitch() {
            0 if self.height == 0 => 0..self.lines,
            0 => {
                let at =
                    |row: usize| (row as u64 * self.lines as u64 / self.height as u64) as usize;
                at(row)..at(row + 1)
            }
            pitch => row / pitch..row / pitch + 1,
        }
    }

    /// The row that `line` is in, or the first of its two.
    pub fn row_of(&self, line: usize) -> usize {
        let line = line.min(self.lines - 1);
        match self.pitch() {
            0 if self.height == 0 => 0,
            0 => {
                let row = (line as u64 * self.height as u64 / self.lines as u64) as usize;
                row + usize::from(self.lines_of(row).end <= line)
            }
            pitch => line * pitch,
        }
    }

    /// How high the mark of a view of `shown` lines is where lines share
    /// rows, and how many lines the view can be moved down.
    fn shared(&self, shown: usize) -> (usize, usize) {
        let shown = shown.clamp(1, self.lines);
        let len = (self.height as u64 * shown as u64 / self.lines as u64) as usize;
        (len.max(WINDOW_LEAST).min(self.height), self.lines - shown)
    }

    /// The rows that stand for a view of `shown` lines from line `top`
    /// on: the first of them and how many. Where lines share rows the
    /// view is marked like the thumb of a scroll bar: at the bottom of
    /// the column when it is at the end of the text, whatever was added
    /// to its height to keep it in sight.
    pub fn window(&self, top: usize, shown: usize) -> (usize, usize) {
        match self.pitch() {
            0 => {
                let (len, most) = self.shared(shown);
                let top = top.min(most) as u64;
                let off = match most {
                    0 => 0,
                    _ => ((self.height - len) as u64 * top / most as u64) as usize,
                };
                (off, len)
            }
            pitch => {
                let top = top.min(self.lines - 1);
                let shown = shown.clamp(1, self.lines - top);
                (top * pitch, shown * pitch)
            }
        }
    }

    /// The first line of a view of `shown` lines whose mark begins `y`
    /// rows down the column, as nearly as there is one: what `window`
    /// says, the other way round.
    pub fn top_at(&self, y: i32, shown: usize) -> usize {
        let y = y.max(0) as usize;
        match self.pitch() {
            0 => {
                let (len, most) = self.shared(shown);
                let span = self.height - len;
                if span == 0 {
                    return 0;
                }
                ((y.min(span) as u64 * most as u64 + span as u64 / 2) / span as u64) as usize
            }
            pitch => (y / pitch).min(self.lines - 1),
        }
    }
}

/// A character of a line made small: its colour, and how dark the upper
/// and the lower half of its cell are.
#[derive(Clone, Copy, Default)]
struct Cell {
    colour: u32,
    upper: u8,
    lower: u8,
}

/// Reads lines for the picture, going down the text.
struct Reader<'a> {
    text: &'a Rope,
    colours: &'a Colouring,
    font: &'a Font,
    theme: &'a Theme,
    tab_width: usize,
    /// The line that is read next, the byte it starts at, and what it
    /// starts inside of, if that is known. `pos` is not known before
    /// the first seek.
    at: usize,
    pos: Option<usize>,
    state: Option<State>,
    /// The line read last, or the start of it if it is longer than
    /// `WIDE_LINE`; then `wide` is set.
    line: String,
    wide: bool,
    spans: Vec<Span>,
    /// How many bytes went through a scanner.
    read: usize,
    /// How many lines were read, with a few more for every seek.
    fed: usize,
    /// A line of a text that has a language was gone to without
    /// knowing what it starts inside of.
    blind: bool,
}

impl Reader<'_> {
    fn seek(&mut self, line: usize, state: Option<State>) {
        self.at = line;
        self.pos = Some(self.text.line_to_byte(line));
        self.state = state;
        self.fed += SEEK_LINES;
    }

    /// Reads the line the reader is at into `line` and goes to the next.
    fn next_line(&mut self) {
        self.line.clear();
        self.wide = false;
        let end = self.text.len();
        let mut pos = self.pos.unwrap_or_else(|| self.text.line_to_byte(self.at));
        while let Some(piece) = self.text.chunks(pos..end).next() {
            let (part, ended) = match piece.find('\n') {
                Some(to) => (&piece[..to], true),
                None => (piece, false),
            };
            if !self.wide {
                self.line.push_str(part);
                if self.line.len() > WIDE_LINE {
                    self.wide = true;
                    self.line
                        .truncate(self.line.floor_char_boundary(START_BYTES));
                }
            }
            pos += part.len() + usize::from(ended);
            if ended {
                break;
            }
        }
        self.pos = Some(pos);
        self.at += 1;
        self.fed += 1;
    }

    /// Steps over lines up to `line`, following what they leave open.
    fn pass_to(&mut self, line: usize) {
        while self.at < line {
            self.next_line();
            self.state = match (self.state, self.colours.lang()) {
                (Some(state), Some(lang)) if !self.wide => {
                    self.read += self.line.len() + 1;
                    Some(scan(lang, state, &self.line, &mut Sink::none()))
                }
                _ => None,
            };
        }
    }

    /// Goes to `line` and returns what it starts inside of, if that can
    /// be told. With `chain` it is told by reading on from the line the
    /// reader is at or, when the reader is elsewhere or has lost the
    /// thread, from the last mark of the colouring before `line` that is
    /// sure to be right, however far back that is. Without `chain` it is
    /// told only when it costs no reading: at a mark, as that is noted,
    /// or right after the line read last.
    fn go_to(&mut self, line: usize, chain: bool) -> Option<State> {
        self.find(line, chain);
        self.blind |= self.state.is_none() && self.colours.lang().is_some();
        self.state
    }

    fn find(&mut self, line: usize, chain: bool) {
        let here = self.pos.is_some() && self.at <= line;
        let near = here && line - self.at <= STEP_LINES;
        if chain {
            if !here || self.state.is_none() {
                match self.colours.sure(self.text, line) {
                    // A mark further back than the reader has nothing
                    // to add: the reader came by it.
                    Some((_, mark, state)) if !here || mark >= self.at => {
                        self.seek(mark, Some(state))
                    }
                    Some(_) => {}
                    None if near => {}
                    None => self.seek(line, None),
                }
            }
            self.pass_to(line);
            return;
        }
        match self.colours.noted(self.text, line) {
            Some((_, mark, state)) if mark == line => {
                if !(here && self.at == line && self.state.is_some()) {
                    self.seek(line, Some(state));
                }
            }
            _ if here && self.at == line => {}
            _ => self.seek(line, None),
        }
    }

    /// Reads the line the reader is at and makes it small: fills
    /// `cells` with its first columns.
    fn shrink(&mut self, cells: &mut [Cell]) {
        cells.fill(Cell::default());
        let state = self.state;
        self.next_line();
        self.spans.clear();
        self.state = None;
        if let (Some(state), Some(lang)) = (state, self.colours.lang()) {
            // Of a line that was cut short, the colours are those of its
            // start by itself, and what it leaves open is not known.
            let mut sink = Sink::new(&mut self.spans, 0, START_BYTES);
            let next = scan(lang, state, &self.line, &mut sink);
            self.read += self.line.len() + 1;
            self.state = (!self.wide).then_some(next);
        }
        let (mut col, mut span) = (0, 0);
        for (at, ch) in self.line.char_indices() {
            if col >= cells.len() {
                break;
            }
            if ch == '\t' {
                col += self.tab_width - col % self.tab_width;
                continue;
            }
            if ch != ' ' {
                while span < self.spans.len() && self.spans[span].end <= at {
                    span += 1;
                }
                let kind = match self.spans.get(span) {
                    Some(found) if found.start <= at => found.kind,
                    _ => Kind::Plain,
                };
                let (upper, lower) = self.font.halves(ch);
                cells[col] = Cell {
                    colour: self.theme.syntax(kind) & 0xFF_FFFF,
                    upper,
                    lower,
                };
            }
            col += 1;
        }
    }

    /// The lines that a row standing for `lines` is made from: a few of
    /// them, evenly apart. Where there are so many that a mark of the
    /// colouring is among them, each is the line at the next mark, whose
    /// state is noted and needs no reading, and one after the last mark
    /// is left out.
    fn samples(&self, lines: Range<usize>, out: &mut Vec<usize>) {
        out.clear();
        let count = lines.len().min(SAMPLES);
        for i in 0..count {
            let mut line = lines.start + i * lines.len() / count;
            if lines.len() >= MARK_LINES {
                match self.colours.noted_in(self.text, line..lines.end) {
                    Some((_, mark, _)) => line = mark,
                    None if out.is_empty() => {}
                    None => break,
                }
            }
            if out.last() != Some(&line) {
                out.push(line);
            }
        }
    }
}

/// What a picture is made from.
struct Source {
    text: Rope,
    shifts: u64,
    theme: Theme,
    tab_width: usize,
    width: usize,
    rows: Rows,
}

/// The picture of a text in a minimap, without the mark of what is on
/// screen.
#[derive(Default)]
pub struct Picture {
    source: Option<Source>,
    /// Rows of `width` pixels, as many as the text takes (`Rows::count`):
    /// the colour of each, and in its top byte how dark it is, out of
    /// 255. See `Canvas::stain`.
    ink: Vec<u32>,
    /// The same on the background of the text, as it is on screen
    /// outside the mark.
    flat: Vec<u32>,
    /// For every row, what the first line it was made from started
    /// inside of, as far as that was known.
    states: Vec<Option<State>>,
    /// The rows that are still as they were made from an earlier
    /// source: `work` has them to do.
    todo: Range<usize>,
    /// From this row on, `work` may stop at a row that starts inside of
    /// what it did before (`states`): the lines from there on are the
    /// ones the rows were made from.
    stop_from: usize,
    /// Where the reader was when `work` last ran out of its budget.
    carried: Option<(usize, Option<State>)>,
    /// Some row was made from what the colouring had noted at its
    /// marks, or without knowing what its lines start inside of: the
    /// picture is to be made again when the colouring knows more. One
    /// in which every line was read from a state that is sure is right
    /// whatever the colouring finds out later.
    by_marks: bool,
}

impl Picture {
    /// See the field.
    pub fn ink(&self) -> &[u32] {
        &self.ink
    }

    /// See the field.
    pub fn flat(&self) -> &[u32] {
        &self.flat
    }

    /// There are rows left for `work` to make.
    pub fn pending(&self) -> bool {
        !self.todo.is_empty()
    }

    /// Whether the picture is one in the colours of `theme`.
    pub fn is_in(&self, theme: &Theme) -> bool {
        self.source
            .as_ref()
            .is_some_and(|source| source.theme == *theme)
    }

    /// Forgets the picture: the next one asked for is made anew.
    pub fn forget(&mut self) {
        *self = Picture::default();
    }

    /// Says what the picture is to be of: `text` as its colours are
    /// noted now, in the colours of `theme`, `width` pixels wide for a
    /// column `height` pixels high. What of the picture there is that
    /// still holds is kept, and the rest is left for `work`. `colours`
    /// must have seen `text`.
    pub fn aim(
        &mut self,
        text: &Rope,
        colours: &Colouring,
        theme: &Theme,
        tab_width: usize,
        (width, height): (i32, i32),
    ) {
        let width = width.max(0) as usize;
        let rows = Rows::new(text.line_count(), height);
        let count = rows.count();
        let all = (0..count, usize::MAX);
        let old = self.source.take().filter(|old| {
            (old.theme, old.tab_width, old.width, old.rows.height)
                == (*theme, tab_width, width, rows.height)
        });
        let (todo, stop_from) = match old {
            None => {
                self.ink.clear();
                self.flat.clear();
                self.states.clear();
                all
            }
            // Another number of lines: every row may stand for other
            // lines than it did.
            Some(old) if old.rows != rows => all,
            Some(old) if old.text.same_as(text) => {
                // The same text. What the colouring has learnt about it
                // since is taken up once it has read to the end, if the
                // picture owes anything to that.
                if old.shifts == colours.shifts() || colours.pending() || !self.by_marks {
                    self.source = Some(old);
                    return;
                }
                all
            }
            Some(old) => {
                // The same lines but for some that changed: from the
                // row of the first of them on, as far as it matters.
                let (start, end) = old.text.common_ends(text);
                // The colouring may set new marks up to their spacing
                // past the change, and rows are made from lines at marks.
                let first = rows.row_of(text.byte_to_line(start));
                let last = text.byte_to_line(text.len() - end) + MARK_LINES;
                let after = rows.row_of(last) + rows.pitch().max(1);
                // Rows still to make from the text before this one are
                // made from this one, and the making may stop only past
                // both changes.
                match self.todo.is_empty() {
                    true => (first..count, after),
                    false => (self.todo.start.min(first)..count, self.stop_from.max(after)),
                }
            }
        };
        // Rows that are kept until they are made again show what they
        // showed; new ones show nothing.
        self.ink.resize(width * count, 0);
        self.flat.resize(width * count, theme.bg & 0xFF_FFFF);
        self.states.resize(count, None);
        if todo.start == 0 && stop_from == usize::MAX {
            self.by_marks = false;
        }
        (self.todo, self.stop_from) = (todo, stop_from);
        self.carried = None;
        self.source = Some(Source {
            text: text.clone(),
            shifts: colours.shifts(),
            theme: *theme,
            tab_width,
            width,
            rows,
        });
    }

    /// Makes rows that are left to make, from the top, until all are
    /// made or `budget` lines of the text were read for them: always
    /// one row at least.
    /// Returns how many bytes of text went through a scanner.
    pub fn work(&mut self, colours: &Colouring, font: &Font, budget: usize) -> usize {
        let Some(source) = &self.source else {
            return 0;
        };
        let (width, rows) = (source.width, source.rows);
        if width == 0 {
            self.todo = 0..0;
        }
        let (at, state) = self.carried.take().unwrap_or((usize::MAX, None));
        let mut reader = Reader {
            text: &source.text,
            colours,
            font,
            theme: &source.theme,
            tab_width: source.tab_width.max(1),
            at,
            pos: None,
            state,
            line: String::new(),
            wide: false,
            spans: Vec::new(),
            read: 0,
            fed: 0,
            blind: false,
        };
        if at != usize::MAX {
            reader.seek(at, state);
        }
        let ground = source.theme.bg & 0xFF_FFFF;
        let dark = |count: u32, each: u32| (count * each).min(255);
        let pitch = rows.pitch().max(1);
        let mut cells = vec![Cell::default(); width.min(COLS)];
        let mut lines = Vec::new();
        let mut sums = vec![[0u32; 4]; cells.len()];
        // At least one row, however small the budget.
        while !self.todo.is_empty() {
            let row = self.todo.start;
            let group = rows.lines_of(row);
            // Rows of fewer lines than marks are apart are read line
            // after line.
            let chain = group.len() < MARK_LINES;
            reader.samples(group, &mut lines);
            let state = reader.go_to(lines[0], chain);
            if row >= self.stop_from && state == self.states[row] {
                self.todo = 0..0;
                break;
            }
            self.by_marks |= !chain;
            let pixels = &mut self.ink[row * width..(row + pitch) * width];
            pixels.fill(0);
            if rows.pitch() > 0 {
                reader.shrink(&mut cells);
                let (first, second) = pixels.split_at_mut(width);
                for (col, cell) in cells.iter().enumerate() {
                    let (upper, lower) = (cell.upper as u32, cell.lower as u32);
                    if pitch == 2 {
                        first[col] = cell.colour | dark(upper, INK_HALF) << 24;
                        second[col] = cell.colour | dark(lower, INK_HALF) << 24;
                    } else {
                        first[col] = cell.colour | dark(upper + lower, INK_WHOLE) << 24;
                    }
                }
            } else {
                // Lines share the row: every pixel is the mean of what
                // the lines taken for it have there, in darkness and,
                // each by its darkness, in colour.
                sums.fill([0; 4]);
                for (i, &line) in lines.iter().enumerate() {
                    if i > 0 {
                        reader.go_to(line, chain);
                    }
                    reader.shrink(&mut cells);
                    for (sum, cell) in sums.iter_mut().zip(&cells) {
                        let much = dark(cell.upper as u32 + cell.lower as u32, INK_WHOLE);
                        sum[0] += much;
                        for (part, shift) in sum[1..].iter_mut().zip([16, 8, 0]) {
                            *part += much * ((cell.colour >> shift) & 0xFF);
                        }
                    }
                }
                for (pixel, sum) in pixels.iter_mut().zip(&sums) {
                    if sum[0] > 0 {
                        let part = |i: usize| (sum[i] + sum[0] / 2) / sum[0];
                        *pixel = (sum[0] / lines.len() as u32) << 24
                            | part(1) << 16
                            | part(2) << 8
                            | part(3);
                    }
                }
            }
            let flat = &mut self.flat[row * width..(row + pitch) * width];
            for (flat, &ink) in flat.iter_mut().zip(pixels.iter()) {
                *flat = stained(ground, ink);
            }
            self.states[row..row + pitch].fill(state);
            self.todo.start += pitch;
            if reader.fed >= budget {
                break;
            }
        }
        if !self.todo.is_empty() {
            self.carried = Some((reader.at, reader.state));
        }
        self.by_marks |= reader.blind;
        reader.read
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::colour::tests::{doc, rust_text};
    use crate::document::Document;
    use crate::rope::tests::Rng;
    use crate::syntax::tests::random_line;

    const INK: u32 = 0xFF_FFFF;

    /// Brings `picture` up to date with `doc`, reading about `budget`
    /// lines at a time, and returns how many times that took.
    fn update(
        picture: &mut Picture,
        doc: &Document,
        colours: &mut Colouring,
        size: (i32, i32),
        budget: usize,
    ) -> usize {
        colours.follow(doc);
        picture.aim(&doc.text, colours, &Theme::light(), 4, size);
        let mut times = 0;
        while picture.pending() {
            let read = picture.work(colours, &Font::builtin(), budget);
            colours.count_read(read);
            times += 1;
            assert!(times < 100_000, "the picture is never whole");
        }
        times
    }

    /// The picture of `doc` made from nothing in one go, with what
    /// `colours` has noted.
    fn made(doc: &Document, colours: &mut Colouring, size: (i32, i32)) -> Picture {
        let mut picture = Picture::default();
        assert!(update(&mut picture, doc, colours, size, usize::MAX) <= 1);
        picture
    }

    /// The same with the colouring read to its end first.
    fn sure(doc: &Document, size: (i32, i32)) -> Picture {
        let mut colours = Colouring::new();
        while colours.catch_up(doc, usize::MAX) {}
        made(doc, &mut colours, size)
    }

    /// The darkness of the pixels of a row, and their colours.
    fn row(picture: &Picture, width: usize, row: usize) -> (Vec<u32>, Vec<u32>) {
        let pixels = &picture.ink()[row * width..(row + 1) * width];
        (
            pixels.iter().map(|pixel| pixel >> 24).collect(),
            pixels.iter().map(|pixel| pixel & INK).collect(),
        )
    }

    #[test]
    fn a_pane_gives_a_fifth_of_its_room_and_at_most_eighty_columns() {
        assert_eq!(width(586), 81);
        assert_eq!(width(405), 81);
        assert_eq!(width(404), 80);
        assert_eq!(width(265), 53);
        assert_eq!(width(100), 20);
        assert_eq!(width(99), 0);
        assert_eq!(width(0), 0);
        assert_eq!(width(-5), 0);
    }

    #[test]
    fn lines_have_two_rows_or_one_or_share_them() {
        for (lines, height, pitch, count) in [
            (1, 378, 2, 2),
            (189, 378, 2, 378),
            (190, 378, 1, 190),
            (378, 378, 1, 378),
            (379, 378, 0, 378),
            (12_345, 378, 0, 378),
            (1_200_000, 654, 0, 654),
            (5, 3, 0, 3),
            (5, 0, 0, 0),
            (0, 10, 2, 2),
        ] {
            let rows = Rows::new(lines, height);
            assert_eq!(
                (rows.pitch(), rows.count()),
                (pitch, count),
                "{lines} in {height}"
            );
            // The rows stand for all the lines, in order, none left out.
            let mut next = 0;
            for row in 0..count {
                let of = rows.lines_of(row);
                assert!(!of.is_empty(), "{lines} in {height}, row {row}");
                match pitch {
                    2 if row % 2 == 1 => assert_eq!(of, next - 1..next),
                    _ => {
                        assert_eq!(of.start, next, "{lines} in {height}, row {row}");
                        next = of.end;
                    }
                }
            }
            assert_eq!(next, if count == 0 { 0 } else { lines.max(1) });
            // And every line is found in its row.
            let step = (lines / 997).max(1);
            for line in (0..lines).step_by(step).chain(lines.checked_sub(1)) {
                let found = rows.row_of(line);
                if count > 0 {
                    assert!(rows.lines_of(found).contains(&line), "{line} of {lines}");
                    assert!(found == 0 || !rows.lines_of(found - 1).contains(&line) || pitch == 2);
                }
            }
            assert_eq!(
                rows.row_of(usize::MAX),
                rows.row_of(lines.saturating_sub(1))
            );
        }
    }

    #[test]
    fn the_view_is_marked_where_its_lines_are() {
        // With rows of their own, the lines in view are the rows marked.
        let rows = Rows::new(100, 378);
        assert_eq!(rows.window(0, 22), (0, 44));
        assert_eq!(rows.window(30, 22), (60, 44));
        assert_eq!(rows.window(78, 22), (156, 44));
        assert_eq!(rows.window(95, 22), (190, 10), "five lines are left");
        assert_eq!(rows.window(500, 22), (198, 2));
        assert_eq!(rows.window(0, 0), (0, 2));
        assert_eq!(Rows::new(300, 378).window(100, 22), (100, 22));
        assert_eq!(
            Rows::new(3, 378).window(0, 22),
            (0, 6),
            "a view of more than there is"
        );
        for top in 0..100 {
            assert_eq!(rows.top_at(rows.window(top, 22).0 as i32, 22), top);
            assert_eq!(rows.top_at(2 * top as i32 + 1, 22), top);
        }
        assert_eq!(rows.top_at(-40, 22), 0);
        assert_eq!(rows.top_at(100_000, 22), 99);

        // Where lines share rows, the mark is as high as its share of the
        // text, comes down evenly, and is at the bottom at the end.
        let rows = Rows::new(3780, 378);
        assert_eq!(rows.window(0, 40), (0, 4));
        assert_eq!(rows.window(1000, 40), (100, 4));
        assert_eq!(rows.window(3740, 40), (374, 4));
        assert_eq!(rows.window(9999, 40), (374, 4));
        assert_eq!(Rows::new(756, 378).window(378, 100), (189, 50));
        for (lines, height, shown) in [
            (3780, 378, 40),
            (1_200_000, 654, 40),
            (400, 378, 22),
            (5000, 7, 3),
            (9, 3, 9),
            (9, 3, 20),
        ] {
            let rows = Rows::new(lines, height);
            let most = lines.saturating_sub(shown);
            let mut before = 0;
            for top in (0..=most).step_by((most / 500).max(1)).chain([most]) {
                let (off, len) = rows.window(top, shown);
                assert!(len >= 1 && off + len <= height as usize, "{top} of {lines}");
                assert!(off >= before, "{top} of {lines}");
                before = off;
                // Taken hold of and let go, the mark is where it was, or
                // as near as a row of pixels tells lines apart.
                let back = rows.top_at(off as i32, shown);
                assert!(back.abs_diff(top) <= lines / (height as usize - len).max(1) + 1);
            }
            assert_eq!(
                rows.window(most, shown).0 + rows.window(most, shown).1,
                height as usize
            );
            assert_eq!(rows.top_at(0, shown), 0);
            assert_eq!(rows.top_at(-3, shown), 0);
            assert_eq!(rows.top_at(height, shown), most);
            assert_eq!(rows.top_at(height * 9, shown), most);
        }
        // The least it is high, in a very long text.
        assert_eq!(
            Rows::new(1_200_000, 654).window(600_000, 40).1,
            WINDOW_LEAST
        );
        assert_eq!(Rows::new(1_200_000, 2).window(0, 40), (0, 2));
        assert_eq!(Rows::new(1_200_000, 0).window(0, 40), (0, 0));
        assert_eq!(Rows::new(1_200_000, 0).top_at(5, 40), 0);
    }

    #[test]
    fn a_short_text_is_drawn_two_rows_a_line_and_a_pixel_a_character() {
        let theme = Theme::light();
        let text = "HH\n\n\t H\u{e9}\n// x\n";
        let doc = doc("a.rs", text);
        let picture = sure(&doc, (80, 100));
        assert_eq!(picture.ink().len(), 80 * 10, "five lines, the last empty");
        let font = Font::builtin();
        let (upper, lower) = font.halves('H');
        let dark = |count: u8| (count as u32 * INK_HALF).min(255);
        assert!(dark(upper) > 0 && dark(lower) > 0);
        // Line 1: two letters, and nothing after them.
        let (much, _) = row(&picture, 80, 0);
        assert_eq!(much[..3], [dark(upper), dark(upper), 0]);
        let (much, colours) = row(&picture, 80, 1);
        assert_eq!(much[..3], [dark(lower), dark(lower), 0]);
        // All in capitals: a named value.
        assert_eq!(colours[..2], [theme.number; 2]);
        assert!(much[2..].iter().all(|&much| much == 0));
        // Line 2 is empty. In line 3 a tab goes to the next stop, and a
        // character the font does not have is its box.
        for empty in [2, 3] {
            assert!(row(&picture, 80, empty).0.iter().all(|&much| much == 0));
        }
        let (much, _) = row(&picture, 80, 4);
        let boxed = font.halves('\u{e9}').0;
        assert_eq!(much[..7], [0, 0, 0, 0, 0, dark(upper), dark(boxed)]);
        // Line 4 is a comment, with a gap in it.
        let (much, colours) = row(&picture, 80, 6);
        let slash = dark(font.halves('/').0);
        assert_eq!(much[..5], [slash, slash, 0, dark(font.halves('x').0), 0]);
        assert_eq!(colours[..2], [theme.comment; 2]);
        assert_eq!(colours[3], theme.comment);
        // What is shown outside the mark is that on the background.
        let flat: Vec<u32> = picture
            .ink()
            .iter()
            .map(|&ink| stained(theme.bg, ink))
            .collect();
        assert_eq!(picture.flat(), flat);
        assert_eq!(picture.flat()[2], theme.bg);

        // A long line is cut at the width of the picture, a narrow
        // picture sooner.
        let long = "H".repeat(200);
        let doc = Document::from_bytes(long.clone().into_bytes());
        for (wide, cols) in [(80, 80), (30, 30), (200, 80)] {
            let picture = sure(&doc, (wide, 100));
            let (much, colours) = row(&picture, wide as usize, 0);
            assert_eq!(much.iter().filter(|&&much| much > 0).count(), cols);
            assert!(much[..cols].iter().all(|&much| much == dark(upper)));
            assert_eq!(colours[0], theme.fg, "no language, no colours");
        }
        // No width, no picture.
        let mut picture = sure(&doc, (0, 100));
        assert!(picture.ink().is_empty() && !picture.pending());
        picture.forget();
        assert!(!picture.pending());
    }

    #[test]
    fn what_a_line_starts_inside_of_follows_from_the_lines_before() {
        let theme = Theme::light();
        let doc = doc("a.rs", "/*\nhh\n*/\nhh\n\"\\\nhh\";\nhh");
        for height in [100, 10] {
            let picture = sure(&doc, (80, height));
            let pitch = Rows::new(7, height).pitch();
            let colour = |line: usize| row(&picture, 80, line * pitch).1[0];
            assert_eq!(colour(1), theme.comment);
            assert_eq!(colour(3), theme.fg);
            assert_eq!(colour(5), theme.string);
            assert_eq!(colour(6), theme.fg);
        }
    }

    #[test]
    fn lines_that_share_a_row_are_averaged() {
        // Every fourth line has a letter, the others nothing.
        let text = "H\n\n\n\n".repeat(100);
        let plain = Document::from_bytes(text.trim_end_matches('\n').as_bytes().to_vec());
        assert_eq!(plain.text.line_count(), 397);
        let font = Font::builtin();
        let (upper, lower) = font.halves('H');
        let whole = ((upper + lower) as u32 * INK_WHOLE).min(255);
        // A row a line.
        let picture = sure(&plain, (80, 400));
        assert_eq!(picture.ink().len(), 80 * 397);
        for line in 0..397 {
            let (much, _) = row(&picture, 80, line);
            assert_eq!(much[0], if line % 4 == 0 { whole } else { 0 });
        }
        // Four lines a row: a quarter as dark, in the colour of the one.
        let picture = sure(&plain, (80, 100));
        assert_eq!(Rows::new(397, 100).lines_of(1), 3..7);
        for line in 0..100 {
            let (much, colours) = row(&picture, 80, line);
            let lines = Rows::new(397, 100).lines_of(line);
            let count = lines.len().min(SAMPLES) as u32;
            assert!(lines.len() <= 4, "all of the lines are looked at");
            assert_eq!((much[0], much[1]), (whole / count, 0), "row {line}");
            assert_eq!(colours[0], Theme::light().fg);
        }
        // Two colours on a row give the one between them.
        let doc = doc("a.rs", "HH\n//\n");
        let picture = sure(&doc, (80, 1));
        let (much, colours) = row(&picture, 80, 0);
        assert!(much[0] > 0 && much[1] > 0 && much[2] == 0);
        let theme = Theme::light();
        let between = |shift: u32| {
            let (one, other) = (
                (theme.number >> shift) & 0xFF,
                (theme.comment >> shift) & 0xFF,
            );
            ((colours[0] >> shift) & 0xFF).clamp(one.min(other), one.max(other))
        };
        assert_eq!(
            colours[0],
            between(16) << 16 | between(8) << 8 | between(0),
            "{:06X}",
            colours[0]
        );
        assert!(colours[0] != theme.number && colours[0] != theme.comment);
    }

    #[test]
    fn a_long_text_is_drawn_from_the_lines_at_the_marks_as_far_as_it_was_read() {
        let theme = Theme::light();
        let doc = doc("big.rs", &rust_text(4000));
        assert_eq!(doc.text.line_count(), 40_001);
        let rows = Rows::new(40_001, 300);
        assert!(rows.lines_of(7).len() > 3 * MARK_LINES);

        // Nothing read yet but the first line: a line of each row, in
        // the colour of plain text, and nothing read for it.
        let mut colours = Colouring::new();
        let picture = made(&doc, &mut colours, (80, 300));
        assert!(colours.read < 100, "{}", colours.read);
        assert!(colours.pending());
        for line in 1..300 {
            let (much, tints) = row(&picture, 80, line);
            assert!(much.iter().any(|&much| much > 0), "row {line}");
            assert!(tints.iter().all(|&tint| tint == 0 || tint == theme.fg));
        }
        // Read to the end, the same picture is made again, in colour,
        // from the lines at the marks: nothing is read between them.
        let mut picture = picture;
        colours.catch_up(&doc, 300_000);
        update(&mut picture, &doc, &mut colours, (80, 300), usize::MAX);
        assert!(
            !picture.pending(),
            "not before the text was read to its end"
        );
        assert!(
            row(&picture, 80, 250)
                .1
                .iter()
                .all(|&tint| tint == 0 || tint == theme.fg)
        );
        while colours.catch_up(&doc, usize::MAX) {}
        let before = colours.read;
        assert_eq!(
            update(&mut picture, &doc, &mut colours, (80, 300), usize::MAX),
            1
        );
        assert!(colours.read - before < 300 * SAMPLES as u64 * 60);
        for line in 0..300 {
            let (much, tints) = row(&picture, 80, line);
            assert!(much.iter().any(|&much| much > 0), "row {line}");
            assert!(
                tints.iter().any(|&tint| tint != 0 && tint != theme.fg),
                "row {line}"
            );
        }
        assert_eq!(picture.ink(), sure(&doc, (80, 300)).ink());
        // And is left alone while nothing changes.
        assert_eq!(
            update(&mut picture, &doc, &mut colours, (80, 300), usize::MAX),
            0
        );
    }

    #[test]
    fn a_row_is_made_from_a_few_of_its_lines_and_in_a_long_text_from_those_at_marks() {
        let doc = doc("big.rs", &rust_text(1000));
        let (font, theme) = (Font::builtin(), Theme::light());
        let mut colours = Colouring::new();
        colours.follow(&doc);
        let samples = |colours: &Colouring, lines: Range<usize>| {
            let reader = Reader {
                text: &doc.text,
                colours,
                font: &font,
                theme: &theme,
                tab_width: 4,
                at: 0,
                pos: None,
                state: None,
                line: String::new(),
                wide: false,
                spans: Vec::new(),
                read: 0,
                fed: 0,
                blind: false,
            };
            let mut out = Vec::new();
            reader.samples(lines, &mut out);
            out
        };
        // Fewer lines than marks are apart: evenly from all of them.
        assert_eq!(samples(&colours, 500..501), [500]);
        assert_eq!(samples(&colours, 500..503), [500, 501, 502]);
        assert_eq!(samples(&colours, 500..510), [500, 502, 505, 507]);
        assert_eq!(samples(&colours, 500..531), [500, 507, 515, 523]);
        // More, in a part that was not read yet: the first of them.
        assert_eq!(samples(&colours, 500..532), [500]);
        assert_eq!(samples(&colours, 500..5000), [500]);
        // Read: the lines at the marks, each once, as many as there are
        // after each of four places evenly apart.
        while colours.catch_up(&doc, usize::MAX) {}
        let mark = |line: usize| colours.noted(&doc.text, line).unwrap().1;
        assert_eq!((mark(500), mark(511), mark(512)), (480, 480, 512));
        assert_eq!(samples(&colours, 500..532), [512]);
        assert_eq!(samples(&colours, 500..510), [500, 502, 505, 507]);
        assert_eq!(samples(&colours, 512..544), [512]);
        assert_eq!(samples(&colours, 513..546), [544]);
        assert_eq!(samples(&colours, 500..580), [512, 544, 576]);
        assert_eq!(samples(&colours, 500..700), [512, 576, 608, 672]);
        assert_eq!(samples(&colours, 0..10_001), [0, 2528, 5024, 7520]);
        // No mark among them, as in one long line and its neighbours.
        assert_eq!(samples(&colours, 513..544), [513, 520, 528, 536]);
    }

    #[test]
    fn a_picture_made_a_part_at_a_time_is_the_same_picture() {
        let mut rng = Rng(77);
        let lines: Vec<String> = (0..3000).map(|_| random_line(&mut rng)).collect();
        let doc = doc("a.rs", &lines.join("\n"));
        for height in [7000, 4000, 1000, 250, 40, 3] {
            let whole = sure(&doc, (64, height));
            let mut colours = Colouring::new();
            while colours.catch_up(&doc, usize::MAX) {}
            let mut picture = Picture::default();
            let times = update(&mut picture, &doc, &mut colours, (64, height), 50);
            assert!(times > 5 || height < 40, "{times} at {height}");
            assert!(picture.ink() == whole.ink(), "at {height}");
            assert!(picture.flat() == whole.flat(), "at {height}");
            // Where every line is read, the same without the marks.
            if Rows::new(3000, height).lines_of(0).len() < MARK_LINES {
                let mut colours = Colouring::new();
                let mut picture = Picture::default();
                update(&mut picture, &doc, &mut colours, (64, height), 50);
                assert!(picture.ink() == whole.ink(), "unread at {height}");
            }
        }
    }

    /// Changes `doc` somewhere: within a line or, one time in `breaks`,
    /// by a line more or less.
    fn edit(doc: &mut Document, rng: &mut Rng, breaks: usize) {
        let lines = doc.text.line_count();
        let line = rng.below(lines);
        let range = doc.text.line_range(line);
        if rng.below(breaks) == 0 {
            match rng.below(2) {
                0 if line + 1 < lines => doc.replace(range.end..range.end + 1, ""),
                _ => doc.replace(range.start..range.start, "\n"),
            }
            return;
        }
        if rng.below(5) == 0 {
            // Something at either end of a stretch of lines.
            let last = doc.text.line_range((line + rng.below(90)).min(lines - 1));
            let between = doc.text.slice(range.start..last.end);
            let new = format!("{}{between}{}", random_line(rng), random_line(rng));
            doc.replace(range.start..last.end, &new);
            return;
        }
        let text = doc.text.slice(range.clone());
        let mut cuts: Vec<usize> = (0..2)
            .map(|_| text.floor_char_boundary(rng.below(text.len() + 1)))
            .collect();
        cuts.sort();
        let new = match rng.below(4) {
            0 => String::new(),
            _ => random_line(rng),
        };
        doc.replace(range.start + cuts[0]..range.start + cuts[1], &new);
    }

    #[test]
    fn after_any_edits_the_picture_is_the_one_made_from_nothing() {
        for (seed, lines, height, breaks) in [
            (1, 300, 700, 5),
            (2, 300, 700, usize::MAX),
            (3, 300, 400, 5),
            (4, 300, 400, usize::MAX),
            (5, 700, 200, usize::MAX),
            (6, 700, 200, 8),
            (7, 2500, 100, usize::MAX),
            (8, 2500, 100, 30),
        ] {
            let mut rng = Rng(seed);
            let name = ["a.rs", "a.c", "a.py", "a.md", "a.txt"][seed as usize % 5];
            let text: Vec<String> = (0..lines).map(|_| random_line(&mut rng)).collect();
            let mut doc = doc(name, &text.join("\n"));
            let mut colours = Colouring::new();
            let mut picture = Picture::default();
            update(&mut picture, &doc, &mut colours, (40, height), usize::MAX);
            for step in 0..70 {
                for _ in 0..1 + rng.below(3) {
                    edit(&mut doc, &mut rng, breaks);
                }
                // The colouring is anywhere between not having looked
                // at the change and having read to the end, and the
                // picture may be at work on the one before.
                colours.follow(&doc);
                match rng.below(4) {
                    0 => _ = colours.catch_up(&doc, rng.below(4000)),
                    1 => while colours.catch_up(&doc, usize::MAX) {},
                    _ => {}
                }
                picture.aim(&doc.text, &colours, &Theme::light(), 4, (40, height));
                if rng.below(4) == 0 {
                    picture.work(&colours, &Font::builtin(), 1 + rng.below(40));
                    continue;
                }
                update(
                    &mut picture,
                    &doc,
                    &mut colours,
                    (40, height),
                    1 + rng.below(200),
                );
                let whole = sure(&doc, (40, height));
                assert!(
                    picture.ink() == whole.ink(),
                    "seed {seed}, step {step}: {:?}",
                    (0..whole.ink().len() / 40)
                        .find(|&r| row(&picture, 40, r) != row(&whole, 40, r))
                );
                assert!(picture.flat() == whole.flat());
            }
        }
    }

    #[test]
    fn after_edits_in_a_long_text_the_picture_follows_the_marks() {
        let mut rng = Rng(9);
        let text: Vec<String> = (0..20_000).map(|_| random_line(&mut rng)).collect();
        let mut doc = doc("a.rs", &text.join("\n"));
        let mut colours = Colouring::new();
        let mut picture = Picture::default();
        for step in 0..60 {
            edit(&mut doc, &mut rng, 6);
            // Once the colouring has read to the end again, the picture
            // is the one that would be made from nothing with its marks.
            while colours.catch_up(&doc, 1 + rng.below(200_000)) {
                update(
                    &mut picture,
                    &doc,
                    &mut colours,
                    (40, 100),
                    1 + rng.below(500),
                );
            }
            update(
                &mut picture,
                &doc,
                &mut colours,
                (40, 100),
                1 + rng.below(500),
            );
            let whole = made(&doc, &mut colours, (40, 100));
            assert!(
                picture.ink() == whole.ink(),
                "step {step}: {:?}",
                (0..100).find(|&r| row(&picture, 40, r) != row(&whole, 40, r))
            );
        }
    }

    #[test]
    fn an_edit_within_a_line_makes_only_its_rows_again() {
        let mut doc = doc("big.rs", &rust_text(1000));
        let lines = doc.text.line_count();
        for height in [20_100, 10_001, 2000, 400, 100] {
            let mut colours = Colouring::new();
            while colours.catch_up(&doc, usize::MAX) {}
            let mut picture = made(&doc, &mut colours, (80, height));
            // A letter in the middle of the text: a few lines are read,
            // and the picture is whole again at once.
            let at = doc.text.line_to_byte(lines / 2 + 2) + 8;
            doc.replace(at..at, "x");
            colours.follow(&doc);
            let before = colours.read;
            assert_eq!(
                update(&mut picture, &doc, &mut colours, (80, height), 300),
                1
            );
            assert!(
                colours.read - before < 6000,
                "{} at {height}",
                colours.read - before
            );
            assert!(
                picture.ink() == sure(&doc, (80, height)).ink(),
                "at {height}"
            );
            // A comment opened there changes all that follows: the rest
            // of the picture is made again, a part at a time.
            doc.replace(at..at, "/*");
            let times = update(&mut picture, &doc, &mut colours, (80, height), 300);
            while colours.catch_up(&doc, usize::MAX) {}
            let more = update(&mut picture, &doc, &mut colours, (80, height), 300);
            assert!(times + more > 3, "{times} and {more} at {height}");
            assert!(
                picture.ink() == sure(&doc, (80, height)).ink(),
                "at {height}"
            );
            doc.replace(at..at + 3, "");
            while colours.catch_up(&doc, usize::MAX) {}
            update(&mut picture, &doc, &mut colours, (80, height), 300);
            assert!(
                picture.ink() == sure(&doc, (80, height)).ink(),
                "at {height}"
            );
        }
    }

    #[test]
    fn rows_of_few_lines_do_not_go_by_marks_that_an_edit_has_left_behind() {
        let theme = Theme::light();
        let mut doc = doc("a.rs", &rust_text(100));
        let mut colours = Colouring::new();
        while colours.catch_up(&doc, usize::MAX) {}
        let mut picture = made(&doc, &mut colours, (80, 1100));
        let colour = |picture: &Picture, line: usize| row(picture, 80, line).1[0];
        assert_eq!(colour(&picture, 501), theme.keyword, "fn");
        // A comment is opened near the top, and the colouring does not
        // get to read on: its marks further down say what was.
        let at = doc.text.line_to_byte(10);
        doc.replace(at..at, "/*");
        update(&mut picture, &doc, &mut colours, (80, 1100), 100);
        assert!(colours.pending());
        assert_eq!(colours.noted(&doc.text, 500).unwrap().2, State::default());
        assert_eq!(colour(&picture, 501), theme.comment);
        // An edit far below it starts from a mark that is sure.
        let at = doc.text.line_to_byte(501);
        doc.replace(at..at, "x");
        update(&mut picture, &doc, &mut colours, (80, 1100), 100);
        assert_eq!(colour(&picture, 501), theme.comment);
        assert!(picture.ink() == sure(&doc, (80, 1100)).ink());
    }

    #[test]
    fn rows_made_from_marks_are_made_again_where_an_edit_moves_a_mark() {
        // A line less than the marks were set for: the mark after it is
        // 31 lines from the one before.
        let mut doc = doc("a.rs", &rust_text(960));
        let mut colours = Colouring::new();
        while colours.catch_up(&doc, usize::MAX) {}
        let gone = doc.text.line_range(660);
        doc.replace(gone.start..gone.end + 1, "");
        while colours.catch_up(&doc, usize::MAX) {}
        assert_eq!(doc.text.line_count(), 9600);
        let mark = |colours: &Colouring, line: usize| colours.noted(&doc.text, line).unwrap().1;
        assert_eq!((mark(&colours, 672), mark(&colours, 703)), (671, 703));
        // 96 lines to a row: row 7 starts at line 672 and is made from
        // the line at the mark on 703.
        let mut picture = made(&doc, &mut colours, (80, 100));
        assert_eq!(Rows::new(9600, 100).lines_of(7), 672..768);
        // The lines up to that mark are changed, which takes the mark
        // away, and the colouring sets one on 672.
        let (from, to) = (doc.text.line_to_byte(645), doc.text.line_range(671).end);
        let lines = doc.text.slice(from..to);
        let mut doc = doc;
        doc.replace(from..to, &format!("x{lines}y"));
        while colours.catch_up(&doc, usize::MAX) {}
        assert_eq!(colours.noted(&doc.text, 672).unwrap().1, 672);
        let before = row(&picture, 80, 7);
        update(&mut picture, &doc, &mut colours, (80, 100), usize::MAX);
        assert_ne!(row(&picture, 80, 7), before, "row 7 is made from line 672");
        assert!(picture.ink() == made(&doc, &mut colours, (80, 100)).ink());
    }

    #[test]
    fn of_a_very_long_line_only_the_start_is_read() {
        let theme = Theme::light();
        let long = "\u{e9}".repeat(300_000);
        let text =
            format!("// one\n{long}\n// two\nlet a = \"{long}\";\n// three\n/* {long}\nfour");
        let doc = doc("a.rs", &text);
        for height in [100, 7, 2] {
            let mut colours = Colouring::new();
            let mut picture = made(&doc, &mut colours, (80, height));
            // What follows a long line is not known before the
            // colouring has been there.
            assert!(colours.read < 4000, "{}", colours.read);
            while colours.catch_up(&doc, usize::MAX) {}
            let before = colours.read;
            update(&mut picture, &doc, &mut colours, (80, height), 3);
            assert!(colours.read - before < 4000, "{}", colours.read - before);
            if height == 100 {
                let colour = |line: usize, col: usize| row(&picture, 80, line * 2).1[col];
                let much = |line: usize| row(&picture, 80, line * 2).0;
                assert_eq!(colour(0, 0), theme.comment);
                assert!(
                    much(1).iter().all(|&much| much > 0),
                    "the first 80 of the long line"
                );
                assert_eq!(colour(2, 0), theme.comment);
                assert_eq!(colour(3, 0), theme.keyword);
                assert_eq!(colour(3, 20), theme.string);
                assert_eq!(colour(4, 0), theme.comment);
                assert_eq!(
                    colour(6, 0),
                    theme.comment,
                    "inside the comment that was opened"
                );
            }
        }
    }
}
