//! The quick opener (Ctrl+P) and go to line (Ctrl+G), as the window has
//! them: a box that hangs below the tab bar, over the text, with the
//! files that answer what is typed into it listed below, best first.
//! Enter opens the one that is picked out, in its tab if it has one.
//!
//! What is typed is a few letters of a file's path (`fuzzy.rs` says which
//! files they find and in which order), and after a colon, if there is
//! one, the number of a line: `apprs:120` opens `src/app/results.rs` at
//! line 120, and `:120` alone goes to that line of the text in front.
//! Ctrl+G is the opener with the colon typed already.
//!
//! The files are those below the folder of the file tree, listed by a
//! thread of its own (`files.rs`) every time the opener is opened. While
//! a later listing is going on, the list before it is what is offered.

use super::results::counted;
use super::*;
use crate::files::{File, Left, Listing, Msg};
use crate::fuzzy::Matcher;
use std::time::{Duration, Instant};

/// The opener lists at most this many files at a time, and is at most
/// this many cells wide.
const OPENER_ROWS: usize = 12;
const OPENER_CELLS: i32 = 76;
/// At most this many of the thread's batches of files are taken in one
/// go.
const TAKE_MOST: usize = 64;
/// While the folder is being listed, the window looks this often at the
/// files that have come in: the first of them are there in no time, and
/// the listing is over in a few of these.
pub(super) const OPENER_POLL_MS: u64 = 5;
/// While the folder is being listed for the first time, the files that
/// have come in are looked through this often, and when the last is in.
const OPENER_RANK_MS: u64 = 100;

/// How long the opener's work took, for timing reports.
#[derive(Clone, Debug, Default)]
pub struct OpenerTimes {
    /// For every listing of the folder that came to its end: how long it
    /// took from the key that opened the opener until the last file was
    /// taken, and how many files there were.
    pub listings: Vec<(Duration, usize)>,
    /// How often the files were looked through and put in order for
    /// what the box asked for, how long that took in all, and the
    /// longest that it took: for what, among how many files.
    pub rankings: u32,
    pub ranking_total: Duration,
    pub slowest_ranking: Duration,
    pub slowest_asked: String,
    pub slowest_files: usize,
}

/// The quick opener.
pub(super) struct Opener {
    /// It is on show, and has the keys.
    pub(super) shown: bool,
    field: Field,
    /// All of `field` is picked out: what is typed next takes its place.
    all: bool,
    /// The files below the folder: all of them as the last listing that
    /// came to its end found them, or, before the first one has, what it
    /// has found so far.
    files: Vec<File>,
    /// `files` is all of them.
    whole: bool,
    /// What that listing left out.
    left: Left,
    /// A listing that is going on, and when it was started.
    listing: Option<Listing>,
    listing_since: Option<Instant>,
    /// What it has found so far, while `files` is still the list before.
    coming: Vec<File>,
    /// The folder has been listed for the opener as it is open now.
    listed: bool,
    /// The files that answer what the box asks for, best first: each by
    /// its place in `files`.
    rows: Vec<u32>,
    /// The letters that `rows` are the answer to; nothing when they
    /// have to be looked for again whatever the box says.
    ranked_for: Option<String>,
    /// The row that is picked out, which Enter opens, and the first row
    /// shown.
    picked: usize,
    top: usize,
    /// When the files were last looked through because more had come
    /// in.
    ranked_ms: u64,
    /// What Enter could not do, said under the box until the box or the
    /// row that is picked changes.
    problem: Option<String>,
    /// A click on a row has just opened a file and closed the opener:
    /// the second click of a double click is not for the text that is
    /// now under the mouse.
    pub(super) clicked_shut: bool,
    /// At most this many files are listed.
    most: usize,
    times: OpenerTimes,
}

impl Default for Opener {
    fn default() -> Opener {
        Opener {
            shown: false,
            field: Field::default(),
            all: false,
            files: Vec::new(),
            whole: false,
            left: Left::default(),
            listing: None,
            listing_since: None,
            coming: Vec::new(),
            listed: false,
            rows: Vec::new(),
            ranked_for: None,
            picked: 0,
            top: 0,
            ranked_ms: 0,
            problem: None,
            clicked_shut: false,
            most: Listing::MOST,
            times: OpenerTimes::default(),
        }
    }
}

/// The line that the box asks for, after its colon.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Line<'a> {
    /// There is no colon.
    No,
    /// Nothing after the colon yet.
    Blank,
    /// A number, counted from 1, and as it was typed. One too big to
    /// count with is the biggest there is.
    Number(usize, &'a str),
    /// Anything else.
    Junk(&'a str),
}

/// What the box asks for: the letters of a file's path, and a line.
fn asked(text: &str) -> (&str, Line<'_>) {
    let Some((name, line)) = text.split_once(':') else {
        return (text.trim(), Line::No);
    };
    let line = match line.trim() {
        "" => Line::Blank,
        digits if digits.bytes().all(|b| b.is_ascii_digit()) => {
            Line::Number(digits.parse().unwrap_or(usize::MAX), digits)
        }
        junk => Line::Junk(junk),
    };
    (name.trim(), line)
}

/// The box asks for a line of the text in front, and for no file.
fn only_a_line(name: &str, line: Line) -> bool {
    name.is_empty() && line != Line::No
}

/// That line `typed` is not there, in a text called `name` of `lines`
/// lines.
pub(super) fn no_line(typed: &str, name: &str, lines: usize) -> String {
    format!(
        "There is no line {typed}: {name} has {}",
        counted(lines, "line", "lines")
    )
}

/// What a listing left out, in words; nothing if it left nothing out.
fn left_words(left: &Left) -> String {
    let mut parts: Vec<String> = Vec::new();
    if left.git > 0 {
        parts.push(".git".to_string());
    }
    for (count, one, many) in [
        (left.caches, "cache folder", "cache folders"),
        (left.ignored_folders, "ignored folder", "ignored folders"),
        (left.ignored_files, "ignored file", "ignored files"),
        (left.unreadable, "unreadable folder", "unreadable folders"),
    ] {
        if count > 0 {
            parts.push(counted(count, one, many));
        }
    }
    parts.join(", ")
}

impl Opener {
    /// Looks through the files for what the box asks for and puts those
    /// that answer in order, the best first; of two that are as good the
    /// one with the shorter path, and then the one the tree has first.
    /// The first of them is picked out.
    fn rank(&mut self) {
        self.rows.clear();
        self.picked = 0;
        self.top = 0;
        let (name, line) = asked(&self.field.text);
        self.ranked_for = Some(name.to_string());
        if only_a_line(name, line) {
            return;
        }
        let mut matcher = Matcher::new(name);
        if matcher.is_empty() {
            self.rows.extend(0..self.files.len() as u32);
            return;
        }
        let start = Instant::now();
        let mut found: Vec<(i32, u32, u32)> = Vec::new();
        for (index, file) in self.files.iter().enumerate() {
            if let Some(score) = matcher.score(&file.path, file.mask) {
                found.push((-score, file.path.len() as u32, index as u32));
            }
        }
        found.sort_unstable();
        self.rows.extend(found.iter().map(|&(_, _, index)| index));
        let took = start.elapsed();
        let times = &mut self.times;
        times.rankings += 1;
        times.ranking_total += took;
        if took > times.slowest_ranking {
            times.slowest_ranking = took;
            times.slowest_asked = name.to_string();
            times.slowest_files = self.files.len();
        }
    }

    /// The path of the row that is picked out, if it is not the first:
    /// a row the user went to stays picked when the list changes.
    fn kept(&self) -> Option<String> {
        let row = *self.rows.get(self.picked).filter(|_| self.picked > 0)?;
        Some(self.files.get(row as usize)?.path.clone())
    }

    /// Lets go of the rows, which are the answer to nothing any more.
    fn forget_rows(&mut self) {
        self.rows.clear();
        self.ranked_for = None;
        self.picked = 0;
        self.top = 0;
    }

    /// Picks the row of the file at `path` out again, if it has one.
    fn pick(&mut self, path: &str) {
        let files = &self.files;
        let at = self
            .rows
            .iter()
            .position(|&row| files[row as usize].path == path);
        self.picked = at.unwrap_or(0);
    }
}

/// Where the parts of the opener are in the window.
pub(super) struct OpenerSpots {
    /// All of it.
    frame: Rect,
    /// The top row, with the box.
    head: Rect,
    field: Rect,
    /// The line under the box that says what the list is, or what is
    /// wrong.
    summary: Rect,
    /// The rows of files, and how many of them there are.
    list: Rect,
    fit: usize,
    /// The scroll bar of the list, which is there only when the files
    /// do not all fit.
    bar: Option<Rect>,
}

impl App {
    // ---- what the window around us needs to know ---------------------------

    /// The folder is being listed for the opener, by the thread that
    /// does that.
    pub fn opener_listing(&self) -> bool {
        self.opener.listing.is_some()
    }

    /// How long the opener's work took; for timing reports.
    pub fn opener_times(&self) -> &OpenerTimes {
        &self.opener.times
    }

    /// Takes the files that the listing of the folder has found since
    /// the last time, waiting up to `wait` for the first of them.
    /// Returns whether the list that is offered changed.
    pub fn opener_take(&mut self, wait: Duration) -> bool {
        let opener = &mut self.opener;
        if opener.listing.is_none() {
            return false;
        }
        let kept = opener.kept();
        let mut wait = wait;
        let (mut taken, mut changed, mut done) = (0, false, false);
        while taken < TAKE_MOST
            && let Some(listing) = &mut opener.listing
            && let Some(msg) = listing.next(wait)
        {
            match msg {
                Msg::Files(more) if opener.whole => opener.coming.extend(more),
                Msg::Files(more) => {
                    opener.files.extend(more);
                    changed = true;
                }
                Msg::Done(left) => {
                    if opener.whole {
                        opener.files = std::mem::take(&mut opener.coming);
                    }
                    opener.whole = true;
                    opener.left = left;
                    opener.listing = None;
                    if let Some(since) = opener.listing_since.take() {
                        let files = opener.files.len();
                        opener.times.listings.push((since.elapsed(), files));
                    }
                    changed = true;
                    done = true;
                }
            }
            wait = Duration::ZERO;
            taken += 1;
        }
        // A closed opener looks through its files when it is opened;
        // until then its rows are places in a list that may have gone.
        let due = done || self.now_ms.saturating_sub(opener.ranked_ms) >= OPENER_RANK_MS;
        if changed && opener.shown && due {
            opener.ranked_ms = self.now_ms;
            opener.rank();
            if let Some(path) = kept {
                opener.pick(&path);
            }
            self.opener_reveal();
        }
        if changed {
            self.dirty = true;
        }
        changed
    }

    /// Has the folder listed, if the opener is open, asks for a file,
    /// and has not had it listed since it was opened.
    fn opener_keep_up(&mut self) {
        let opener = &mut self.opener;
        let (name, line) = asked(&opener.field.text);
        let wanted = opener.shown && !opener.listed && !only_a_line(name, line);
        let Some(tree) = self.tree.as_ref().filter(|_| wanted) else {
            return;
        };
        opener.listed = true;
        // One that is still going on is as good as a new one.
        if opener.listing.is_none() {
            opener.coming.clear();
            opener.listing = Some(Listing::start(tree.root().to_path_buf(), opener.most));
            opener.listing_since = Some(Instant::now());
        }
    }

    // ---- geometry ---------------------------------------------------------

    pub(super) fn opener_spots(&self, lay: &Layout) -> OpenerSpots {
        let (cw, lh) = (self.cell_w(), self.line_h());
        // Below the tab bar, in the middle of the text and its line
        // numbers: of both panes, in a window that is split.
        let over = Rect::new(lay.panes.x, lay.tabs.bottom(), lay.panes.w - lay.vbar.w, 0);
        let w = (OPENER_CELLS * cw).min(over.w - 2 * cw).max(0);
        let x = over.x + (over.w - w) / 2;
        let y = over.y;
        let room = (lay.status.y - y).max(0);
        let head_h = (lh + 8).min(room);
        let summary_h = lh.min(room - head_h);
        // Under the last row there are four pixels, the frame among them.
        let rows_most = ((room - head_h - summary_h - 4) / lh).max(0) as usize;
        let fit = OPENER_ROWS.min(rows_most).min(self.opener.rows.len());
        let list_h = fit as i32 * lh;
        let frame = Rect::new(x, y, w, (head_h + summary_h + list_h + 4).min(room));
        let head = Rect::new(x, y, w, head_h);
        let field = Rect::new(x + cw, y + 3, (w - 2 * cw).max(0), (head_h - 6).max(0));
        let summary = Rect::new(x + 1, head.bottom(), (w - 2).max(0), summary_h);
        let list = Rect::new(x + 1, summary.bottom(), (w - 2).max(0), list_h);
        let bar_w = (10 + 4 * self.scale).min(list.w);
        let bar = (self.opener.rows.len() > fit && fit > 0)
            .then(|| Rect::new(list.right() - bar_w, list.y, bar_w, list.h));
        OpenerSpots {
            frame,
            head,
            field,
            summary,
            list,
            fit,
            bar,
        }
    }

    /// Whether a pixel is on the opener, which is over everything else
    /// there.
    pub(super) fn opener_at(&self, x: i32, y: i32) -> bool {
        self.opener.shown && self.opener_spots(&self.layout()).frame.contains(x, y)
    }

    /// Moves the rows by the least that shows the one that is picked,
    /// and keeps the first row shown in range.
    fn opener_reveal(&mut self) {
        let fit = self.opener_spots(&self.layout()).fit;
        let opener = &mut self.opener;
        let picked = opener.picked;
        opener.top = opener
            .top
            .clamp((picked + 1).saturating_sub(fit.max(1)), picked);
        opener.top = opener.top.min(opener.rows.len().saturating_sub(fit));
    }

    /// The first row shown, in range whatever the window's size is now.
    fn opener_top(&self, fit: usize) -> usize {
        let opener = &self.opener;
        opener.top.min(opener.rows.len().saturating_sub(fit))
    }

    /// The row of the list at a pixel.
    fn opener_row_at(&self, x: i32, y: i32) -> Option<usize> {
        if !self.opener.shown {
            return None;
        }
        let spots = self.opener_spots(&self.layout());
        let on_bar = spots.bar.is_some_and(|bar| bar.contains(x, y));
        if !spots.list.contains(x, y) || on_bar {
            return None;
        }
        let index = self.opener_top(spots.fit) + ((y - spots.list.y) / self.line_h()) as usize;
        (index < self.opener.rows.len()).then_some(index)
    }

    /// Where to click on a part of the opener, for scripts: `text` for
    /// its box, or a number for that row of the rows in view, from 1.
    pub fn opener_pixel(&self, part: &str) -> Option<(i32, i32)> {
        if !self.opener.shown {
            return None;
        }
        let spots = self.opener_spots(&self.layout());
        if part == "text" {
            let field = spots.field;
            return (field.w > 0).then_some((field.x + field.w / 2, field.y + field.h / 2));
        }
        let row = part.parse::<usize>().ok()?.checked_sub(1)?;
        let lh = self.line_h();
        let y = spots.list.y + row as i32 * lh + lh / 2;
        (row < spots.fit).then_some((spots.list.x + 4 * self.cell_w(), y))
    }

    // ---- commands ---------------------------------------------------------

    /// Ctrl+P, and with `line` Ctrl+G: opens the opener, for Ctrl+G with
    /// the colon in its box that a line number follows. In an opener
    /// that is open already, Ctrl+P picks out all of the box's text, so
    /// that typing replaces it, and Ctrl+G puts the colon after it.
    pub(super) fn open_opener(&mut self, line: bool) {
        if !line && self.tree.is_none() {
            return self.note("There is no folder to open files from");
        }
        let opener = &mut self.opener;
        if !std::mem::replace(&mut opener.shown, true) {
            opener.field = Field::default();
            opener.listed = false;
            opener.forget_rows();
        }
        if line && !opener.field.text.contains(':') {
            opener.field.text.push(':');
        }
        opener.field.caret = opener.field.text.len();
        opener.all = !line && !opener.field.text.is_empty();
        self.drag = Drag::None;
        self.opener_changed();
    }

    /// Esc, a click beside the opener, or a file that was opened:
    /// closes it. `to_text` gives the keys to the text; otherwise they
    /// go back to where they were.
    pub(super) fn close_opener(&mut self, to_text: bool) {
        let opener = &mut self.opener;
        opener.shown = false;
        opener.all = false;
        opener.problem = None;
        if matches!(self.drag, Drag::OpenerBar { .. }) {
            self.drag = Drag::None;
        }
        if to_text {
            self.find.focus = false;
            self.results.focus = false;
        }
        self.dirty = true;
    }

    /// After the box changed: the list is of what it asks for now. A
    /// change after the colon leaves the list, and the row that is
    /// picked in it, as they are.
    fn opener_changed(&mut self) {
        let opener = &mut self.opener;
        opener.problem = None;
        let (name, _) = asked(&opener.field.text);
        // With no letters, a colon is the difference between all the
        // files and none.
        if name.is_empty() || opener.ranked_for.as_deref() != Some(name) {
            opener.rank();
        }
        self.opener_keep_up();
    }

    /// Text typed into the box.
    pub(super) fn opener_type(&mut self, text: &str) {
        let opener = &mut self.opener;
        if std::mem::take(&mut opener.all) {
            opener.field = Field::default();
        }
        opener.field.insert(text);
        self.opener_changed();
    }

    /// Puts the cursor at the start of line `n` of the text in front,
    /// counted from 1, and shows it: where it is if it is in view, in
    /// the middle of the view if it is not. `typed` is the number as
    /// it was typed, for saying that there is no such line.
    fn go_to_line(&mut self, n: usize, typed: &str) -> Result<(), String> {
        let ed = self.editor_mut();
        let lines = ed.doc.text.line_count();
        if ed.doc.is_loading() && n > 0 {
            // The file may have that line when it has all been read:
            // the cursor goes there then, or the status line says no.
            ed.later = Some(Later::Line(n - 1, typed.to_string()));
            self.arrive(self.active);
            self.find.wanted = None;
            return Ok(());
        }
        if n == 0 || n > lines {
            return Err(no_line(typed, &ed.doc.name(), lines));
        }
        let at = ed.doc.text.line_to_byte(n - 1);
        ed.show(at..at);
        self.find.wanted = None;
        Ok(())
    }

    /// Enter, or a click on a row: opens the file that is picked out,
    /// in the tab that has it or in a new one, at the line that was
    /// asked for if one was; or, with no file asked for, goes to that
    /// line of the text in front. The opener then closes. It stays
    /// open, and says why, when there is no such line or what stands
    /// after the colon is no number.
    fn opener_go(&mut self) {
        let text = self.opener.field.text.clone();
        let (name, line) = asked(&text);
        self.opener.problem = None;
        if matches!(line, Line::Junk(_)) {
            return;
        }
        if only_a_line(name, line) {
            // What is wrong with the number stands under the box
            // already.
            if let Line::Number(n, typed) = line
                && self.go_to_line(n, typed).is_ok()
            {
                self.close_opener(true);
            }
            return;
        }
        let opener = &self.opener;
        let (Some(&row), Some(tree)) = (opener.rows.get(opener.picked), &self.tree) else {
            return;
        };
        let path = opener.files[row as usize].below(tree.root());
        self.open_file(&path);
        if !self.editor().doc.is_at(&path) {
            // It could not be opened, and the status line says why. The
            // list is out of date, then.
            self.opener.listed = false;
            return self.opener_keep_up();
        }
        if let Line::Number(n, typed) = line
            && let Err(why) = self.go_to_line(n, typed)
        {
            self.opener.problem = Some(why);
            return;
        }
        self.close_opener(true);
    }

    /// A key that moves through the list.
    fn opener_move(&mut self, key: Key) {
        let fit = self.opener_spots(&self.layout()).fit.max(1);
        let opener = &mut self.opener;
        let last = opener.rows.len().saturating_sub(1);
        let picked = opener.picked;
        let to = match key {
            Key::Up => picked.saturating_sub(1),
            Key::Down => picked + 1,
            Key::PageUp => picked.saturating_sub(fit),
            Key::PageDown => picked + fit,
            Key::Home => 0,
            Key::End => last,
            _ => picked,
        };
        opener.picked = to.min(last);
        opener.problem = None;
        self.opener_reveal();
    }

    /// Ctrl+V in the box: the first line of the clipboard.
    fn opener_paste(&mut self) {
        let text = self.clipboard.get().unwrap_or_else(|| self.copied.clone());
        let line = Field::one_line(&text);
        if !line.is_empty() {
            self.opener_type(&line);
        }
    }

    /// A key pressed while the opener is open. All keys are its own.
    pub(super) fn opener_key(&mut self, key: Key, mods: Mods) {
        let (ctrl, shift, alt) = (mods.ctrl, mods.shift, mods.alt);
        match key {
            Key::Escape => self.close_opener(false),
            Key::Enter => self.opener_go(),
            _ if alt => {}
            Key::Char('p') if ctrl && !shift => self.open_opener(false),
            Key::Char('g') if ctrl && !shift => self.open_opener(true),
            Key::Up | Key::Down | Key::PageUp | Key::PageDown if !ctrl => self.opener_move(key),
            // Home and End alone are the box's.
            Key::Home | Key::End if ctrl => self.opener_move(key),
            Key::Char('a') if ctrl && !shift => {
                self.opener.all = !self.opener.field.text.is_empty();
            }
            Key::Char('v') if ctrl && !shift => self.opener_paste(),
            Key::Insert if shift && !ctrl => self.opener_paste(),
            Key::Left | Key::Right | Key::Home | Key::End if !ctrl => {
                let opener = &mut self.opener;
                if std::mem::take(&mut opener.all) {
                    // Out of all the text, to one end of it.
                    let to_start = matches!(key, Key::Left | Key::Home);
                    opener.field.caret = if to_start { 0 } else { opener.field.text.len() };
                } else {
                    opener.field.key(key);
                }
            }
            Key::Backspace | Key::Delete if !ctrl => {
                let opener = &mut self.opener;
                if std::mem::take(&mut opener.all) {
                    opener.field = Field::default();
                } else {
                    opener.field.key(key);
                }
                self.opener_changed();
            }
            // Nothing else reaches the window while the opener is open.
            _ => {}
        }
    }

    /// A click on the opener: into the box, on the scroll bar, or on a
    /// row, which opens it.
    pub(super) fn opener_click(&mut self, x: i32, y: i32, clicks: u8) {
        let spots = self.opener_spots(&self.layout());
        if spots.field.contains(x, y) {
            // The nearest gap between two characters.
            let shift = self.field_shift(&self.opener.field, spots.field) as i32;
            let cell = (x - spots.field.x).max(0) / self.cell_w() + shift;
            let opener = &mut self.opener;
            let field = &mut opener.field;
            let chars = field.text.char_indices().map(|(at, _)| at);
            field.caret = chars
                .chain([field.text.len()])
                .nth(cell as usize)
                .unwrap_or(field.text.len());
            // A double click picks out all of it.
            opener.all = clicks >= 2 && !opener.field.text.is_empty();
        } else if let Some(bar) = spots.bar.filter(|bar| bar.contains(x, y)) {
            let top = self.opener_top(spots.fit);
            let opener = &mut self.opener;
            let (off, len) = thumb(bar.h, spots.fit, opener.rows.len(), top);
            let at = y - bar.y;
            if at >= off && at < off + len {
                self.drag = Drag::OpenerBar { grab: at - off };
            } else {
                let most = opener.rows.len().saturating_sub(spots.fit);
                opener.top = match at < off {
                    true => top.saturating_sub(spots.fit),
                    false => (top + spots.fit).min(most),
                };
            }
        } else if let Some(index) = self.opener_row_at(x, y) {
            self.opener.picked = index;
            self.opener_go();
            self.opener.clicked_shut = !self.opener.shown;
        }
    }

    /// The wheel over the opener moves its rows.
    pub(super) fn opener_wheel(&mut self, dy: i32) {
        let fit = self.opener_spots(&self.layout()).fit;
        let top = self.opener_top(fit) as i64 - (dy * WHEEL_LINES) as i64;
        let most = self.opener.rows.len().saturating_sub(fit);
        self.opener.top = (top.max(0) as usize).min(most);
    }

    /// The thumb of the opener's scroll bar, held `grab` pixels from
    /// its start, follows the mouse to `y`.
    pub(super) fn opener_drag(&mut self, grab: i32, y: i32) {
        let spots = self.opener_spots(&self.layout());
        if let Some(bar) = spots.bar {
            let rows = self.opener.rows.len();
            self.opener.top = thumb_to_pos(bar.h, spots.fit, rows, y - bar.y - grab);
        }
    }

    // ---- what stands under the box ----------------------------------------

    /// The line under the box: how many files there are and how many
    /// of them answer, or which line Enter goes to; and whether it says
    /// that something is wrong instead.
    fn opener_summary(&self) -> (String, bool) {
        let opener = &self.opener;
        if let Some(problem) = &opener.problem {
            return (problem.clone(), true);
        }
        let (name, line) = asked(&opener.field.text);
        if let Line::Junk(junk) = line {
            return (format!("\"{junk}\" is not a line number"), true);
        }
        if only_a_line(name, line) {
            let doc = &self.editor().doc;
            let lines = doc.text.line_count();
            let all = grouped(lines as u64);
            return match line {
                Line::Number(n, _) if (1..=lines).contains(&n) => (
                    format!("Enter goes to line {} of {all}", grouped(n as u64)),
                    false,
                ),
                Line::Number(_, typed) => (no_line(typed, &doc.name(), lines), true),
                _ => (format!("Go to line: type a number from 1 to {all}"), false),
            };
        }
        if self.tree.is_none() {
            return ("There is no folder to open files from".to_string(), true);
        }
        let reading = opener.listing.is_some() && !opener.whole;
        let none = opener.rows.is_empty() && !name.is_empty();
        let files = counted(opener.files.len(), "file", "files");
        let mut words = match (name.is_empty(), none, reading) {
            (true, ..) => files,
            (false, true, true) => format!("no file matches of {files}"),
            (false, true, false) => "No file matches".to_string(),
            (false, false, _) => format!("{} of {files}", grouped(opener.rows.len() as u64)),
        };
        if reading {
            words = format!("Reading the folder: {words} so far");
        }
        if let Line::Number(_, typed) = line
            && !opener.rows.is_empty()
        {
            words.push_str(&format!("; Enter opens the file at line {typed}"));
        }
        let left = left_words(&opener.left);
        if !left.is_empty() {
            words.push_str(&format!("; left out: {left}"));
        }
        if opener.left.cut {
            words.push_str("; there are more files than are listed");
        }
        if opener.left.broke {
            words.push_str("; the folder could not be read to its end");
        }
        (words, none && !reading)
    }

    // ---- for scripts ------------------------------------------------------

    /// The opener in words, for scripts: what its box asks for and what
    /// stands under it; then the files in view, each by its path below
    /// the folder with `[` `]` around the letters that were typed, and
    /// `->` before the one that is picked out.
    pub fn opener_lines(&self) -> Vec<String> {
        let opener = &self.opener;
        if !opener.shown {
            return vec!["the quick opener is closed".to_string()];
        }
        let (summary, _) = self.opener_summary();
        let mut lines = vec![format!("Quick open {:?}: {summary}", opener.field.text)];
        let fit = self.opener_spots(&self.layout()).fit;
        let top = self.opener_top(fit);
        let end = (top + fit).min(opener.rows.len());
        if top > 0 {
            lines.push(format!("  ({} above)", grouped(top as u64)));
        }
        let mut matcher = Matcher::new(asked(&opener.field.text).0);
        for index in top..end {
            let path = &opener.files[opener.rows[index] as usize].path;
            let places = matcher.places(path);
            let is = |at: usize| places.binary_search(&at).is_ok();
            let mut shown = String::new();
            let count = path.chars().count();
            for (at, c) in path.chars().enumerate() {
                if is(at) && (at == 0 || !is(at - 1)) {
                    shown.push('[');
                }
                shown.push(c);
                if is(at) && (at + 1 == count || !is(at + 1)) {
                    shown.push(']');
                }
            }
            let pick = if index == opener.picked { "->" } else { "  " };
            lines.push(format!("{pick}{shown}"));
        }
        if end < opener.rows.len() {
            let below = opener.rows.len() - end;
            lines.push(format!("  ({} below)", grouped(below as u64)));
        }
        lines
    }

    // ---- drawing ----------------------------------------------------------

    /// What `draw_opener` needs that only the whole window knows.
    pub(super) fn opener_view(&self, lay: &Layout) -> OpenerView {
        let opener = &self.opener;
        let spots = self.opener_spots(lay);
        let top = self.opener_top(spots.fit);
        let (summary, alarm) = self.opener_summary();
        let mut matcher = Matcher::new(asked(&opener.field.text).0);
        let rows = opener.rows.iter().skip(top).take(spots.fit);
        let rows = rows.map(|&row| {
            let path = &opener.files[row as usize].path;
            let places = matcher.places(path);
            let mut letters: Letters = path
                .chars()
                .enumerate()
                .map(|(at, c)| (c, places.binary_search(&at).is_ok()))
                .collect();
            // The name first, then the folder it is in, without the
            // slash between them.
            let name_at = letters
                .iter()
                .rposition(|&(c, _)| c == '/')
                .map_or(0, |at| at + 1);
            let name = letters.split_off(name_at);
            letters.pop();
            (name, letters)
        });
        OpenerView {
            shift: self.field_shift(&opener.field, spots.field) as i32,
            rows: rows.collect(),
            top,
            hover: self.opener_row_at(self.mouse.0, self.mouse.1),
            held: matches!(self.drag, Drag::OpenerBar { .. }),
            summary,
            alarm,
            spots,
        }
    }
}

/// The letters of a name, each with whether it is one that was typed.
type Letters = Vec<(char, bool)>;

/// The opener as it is to be drawn.
pub(super) struct OpenerView {
    spots: OpenerSpots,
    /// How many characters of the box's text are out of it on the left.
    shift: i32,
    summary: String,
    alarm: bool,
    /// The rows in view: the letters of the file's name and those of
    /// the folder it is in, each with whether it is one that was typed.
    rows: Vec<(Letters, Letters)>,
    /// The first row in view.
    top: usize,
    /// The row under the mouse.
    hover: Option<usize>,
    /// The thumb of the scroll bar is held.
    held: bool,
}

/// Draws the opener over what is in the window: the box, the line
/// under it, and the files in view, each with its name first and the
/// folder it is in after it, the letters that were typed picked out.
pub(super) fn draw_opener(pen: Pen, opener: &Opener, view: &OpenerView) {
    let Pen {
        canvas,
        font,
        theme,
        scale,
        caret_on,
        ..
    } = pen;
    let (cw, lh) = (CELL_W * scale, CELL_H * scale);
    let spots = &view.spots;
    let (frame, head) = (spots.frame, spots.head);
    let inside = |rect: Rect| Rect::new(rect.x + 1, rect.y + 1, rect.w - 2, rect.h - 2);
    let cells = |text: &str| text.chars().count() as i32;

    canvas.set_clip(frame);
    canvas.fill(frame, theme.tab_accent);
    canvas.fill(inside(frame), theme.tree_bg);
    canvas.fill(inside(head).intersect(inside(frame)), theme.status_bg);

    // The box.
    let field = &opener.field;
    canvas.fill(spots.field, theme.tab_accent);
    canvas.fill(inside(spots.field), theme.bg);
    canvas.set_clip(inside(spots.field).intersect(frame));
    let text_y = spots.field.y + (spots.field.h - lh) / 2;
    let x = spots.field.x + cw / 2 - view.shift * cw;
    if opener.all {
        canvas.fill(
            Rect::new(x, text_y, cells(&field.text) * cw, lh),
            theme.selection,
        );
    }
    draw_text(canvas, font, scale, x, text_y, &field.text, theme.fg);
    if caret_on {
        let before = cells(&field.text[..field.caret]);
        canvas.fill(
            Rect::new(x + before * cw - 1, text_y, scale + 1, lh),
            theme.caret,
        );
    }

    // The line under it.
    let summary = spots.summary;
    canvas
        .set_clip(Rect::new(summary.x, summary.y, summary.w - cw / 2, summary.h).intersect(frame));
    let color = if view.alarm {
        theme.status_alarm
    } else {
        theme.gutter_fg
    };
    let room = (summary.w / cw - 2).max(0) as usize;
    draw_text(
        canvas,
        font,
        scale,
        summary.x + cw,
        summary.y,
        &cut_to(&view.summary, room),
        color,
    );

    // The files.
    let list = spots.list;
    let bar_w = spots.bar.map_or(0, |bar| bar.w);
    let rows_w = list.w - bar_w;
    canvas.set_clip(Rect::new(list.x, list.y, rows_w, list.h).intersect(frame));
    for (at, (name, folder)) in view.rows.iter().enumerate() {
        let index = view.top + at;
        let y = list.y + at as i32 * lh;
        let whole = Rect::new(list.x, y, list.w, lh);
        if index == opener.picked {
            canvas.fill(whole, theme.tree_active);
            canvas.fill(Rect::new(list.x, y, 2 * scale, lh), theme.tab_accent);
        } else if view.hover == Some(index) {
            canvas.fill(whole, theme.tree_hover);
        }
        let mut x = list.x + cw;
        let end = list.x + rows_w - cw;
        let mut draw = |letters: &[(char, bool)], color: u32, x: &mut i32| {
            for (n, &(c, typed)) in letters.iter().enumerate() {
                // What does not fit ends in three dots.
                let left = letters.len() - n;
                let cut = *x + left as i32 * cw > end && *x + 4 * cw > end;
                if cut {
                    *x = draw_text(canvas, font, scale, *x, y, "...", theme.gutter_fg);
                    return;
                }
                if typed {
                    canvas.fill(Rect::new(*x, y, cw, lh), theme.find_hit);
                }
                if c != ' ' {
                    canvas.glyph(font.glyph(c), *x, y, scale, color);
                }
                *x += cw;
            }
        };
        draw(name, theme.fg, &mut x);
        x += 2 * cw;
        if x + 4 * cw <= end {
            draw(folder, theme.gutter_fg, &mut x);
        }
    }
    canvas.set_clip(frame);
    if let Some(bar) = spots.bar {
        canvas.fill(bar, theme.bar_track);
        let (off, len) = thumb(bar.h, spots.fit, opener.rows.len(), view.top);
        let color = if view.held {
            theme.bar_thumb_held
        } else {
            theme.bar_thumb
        };
        canvas.fill(Rect::new(bar.x + 2, bar.y + off, bar.w - 4, len), color);
    }
    canvas.reset_clip();
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::tests::TestDir;
    use crate::tree::tests::make;
    use std::fs;

    const CTRL: Mods = Mods::CTRL;
    const NONE: Mods = Mods::NONE;

    /// A window with one empty tab and the tree of `dir`, which gets
    /// the files in `files`, each with its text.
    fn app_in(dir: &TestDir, files: &[(&str, &str)]) -> App {
        for (name, text) in files {
            make(dir, &[name]);
            fs::write(dir.file(name), text).unwrap();
        }
        let editor = Editor::new(Document::empty());
        let mut app = App::new(editor, Box::new(MemoryClipboard::default()), 640, 424);
        app.blink = false;
        app.set_tree(Tree::new(dir.0.clone()), true);
        app
    }

    fn key(app: &mut App, key: Key, mods: Mods) {
        app.handle(Event::Key { key, mods });
    }

    fn typed(app: &mut App, text: &str) {
        for ch in text.chars() {
            app.handle(Event::Text(ch.to_string()));
        }
    }

    fn click_at(app: &mut App, (x, y): (i32, i32), clicks: u8) {
        app.handle(Event::MouseMove { x, y });
        for n in 1..=clicks {
            app.handle(Event::MouseDown {
                x,
                y,
                button: Button::Left,
                clicks: n,
                mods: NONE,
            });
            app.handle(Event::MouseUp {
                x,
                y,
                button: Button::Left,
            });
        }
    }

    fn click(app: &mut App, part: &str, clicks: u8) {
        let at = app.opener_pixel(part).expect("that part is in view");
        click_at(app, at, clicks);
    }

    /// Lets a listing of the folder come to its end.
    fn finish(app: &mut App) {
        while app.opener_listing() {
            app.opener_take(Duration::from_millis(50));
        }
        app.handle(Event::Tick);
    }

    /// Ctrl+P, the folder listed, and `text` typed into the box.
    fn open(app: &mut App, text: &str) {
        key(app, Key::Char('p'), CTRL);
        finish(app);
        typed(app, text);
    }

    /// The opener as scripts print it, without the first line.
    fn rows(app: &App) -> Vec<String> {
        app.opener_lines().split_off(1)
    }

    /// The first line of that, without what the box asks for.
    fn summary(app: &App) -> String {
        let first = app.opener_lines().remove(0);
        match first.split_once("\": ") {
            Some((_, summary)) => summary.to_string(),
            None => first,
        }
    }

    fn boxed(app: &App) -> String {
        app.opener.field.text.clone()
    }

    fn tab_names(app: &App) -> Vec<String> {
        app.tabs.iter().map(|tab| tab.doc.name()).collect()
    }

    /// The line and column of the cursor, from 1.
    fn cursor(app: &App) -> (usize, usize) {
        let ed = app.editor();
        let (line, col) = ed.line_col(ed.cursor().head);
        (line + 1, col + 1)
    }

    fn count_color(app: &App, rect: Rect, color: u32) -> usize {
        let mut n = 0;
        for y in rect.y..rect.bottom() {
            for x in rect.x..rect.right() {
                n += (app.canvas.pixel(x, y) == color) as usize;
            }
        }
        n
    }

    fn lines(count: usize) -> String {
        (1..=count).map(|n| format!("line {n}\n")).collect()
    }

    const FILES: [(&str, &str); 8] = [
        ("src/app.rs", "mod results;\n"),
        ("src/app/results.rs", "// results\n"),
        ("src/app/opener.rs", "// opener\n"),
        ("src/main.rs", "fn main() {}\n"),
        ("src/find.rs", "// find\n"),
        ("docs/notes.txt", "notes\n"),
        ("snapper/trees.txt", "trees\n"),
        ("README.md", "# Read me\n"),
    ];

    #[test]
    fn ctrl_p_opens_a_box_over_the_text_and_letters_find_files_best_first() {
        let dir = TestDir::new("opener-open");
        let mut app = app_in(&dir, &FILES);
        assert_eq!(app.opener_lines(), ["the quick opener is closed"]);
        let lay_before = app.layout();
        key(&mut app, Key::Char('p'), CTRL);
        // Nothing of the folder is known yet: it is being read.
        assert_eq!(
            app.opener_lines(),
            ["Quick open \"\": Reading the folder: 0 files so far"]
        );
        assert!(app.opener_listing());
        assert_eq!(
            app.wait_ms(),
            Some(OPENER_POLL_MS),
            "the window looks in on it"
        );
        finish(&mut app);
        assert!(!app.opener_listing());
        assert_eq!(app.wait_ms(), None);
        // With nothing typed: every file, in the order of the tree.
        assert_eq!(
            app.opener_lines(),
            [
                "Quick open \"\": 8 files",
                "->docs/notes.txt",
                "  snapper/trees.txt",
                "  src/app/opener.rs",
                "  src/app/results.rs",
                "  src/app.rs",
                "  src/find.rs",
                "  src/main.rs",
                "  README.md",
            ]
        );
        // The opener is over the text, below the tab bar and beside the
        // tree; nothing else in the window has moved for it.
        let lay = app.layout();
        assert_eq!(format!("{lay:?}"), format!("{lay_before:?}"));
        let spots = app.opener_spots(&lay);
        assert_eq!(spots.frame.y, lay.tabs.bottom());
        assert!(spots.frame.x > lay.panel.right() && spots.frame.right() < lay.vbar.x);
        assert_eq!(spots.fit, 8);
        assert!(spots.bar.is_none());
        assert!(spots.frame.bottom() < lay.status.y);

        typed(&mut app, "apprs");
        assert_eq!(
            app.opener_lines(),
            [
                "Quick open \"apprs\": 4 of 8 files",
                "->src/[app].[rs]",
                "  src/[app]/[r]e[s]ults.rs",
                "  src/[app]/opener.[rs]",
                "  sn[app]er/t[r]ee[s].txt",
            ]
        );
        // The list is as long as it has files, and the letters that
        // were typed are picked out in it.
        app.render();
        let spots = app.opener_spots(&app.layout());
        assert_eq!(spots.fit, 4);
        let theme = app.theme;
        let (cw, lh) = (app.cell_w(), app.line_h());
        let hit = count_color(&app, spots.list, theme.find_hit);
        assert!(hit > 0 && hit < 20 * cw as usize * lh as usize, "{hit}");
        let first = Rect::new(spots.list.x, spots.list.y, spots.list.w, lh);
        assert!(
            count_color(&app, first, theme.tree_active) > 0,
            "the first is picked"
        );
        // The one caret in the window is the box's.
        assert_eq!(count_color(&app, lay.text, theme.caret), lh as usize * 2);
        assert_eq!(count_color(&app, spots.field, theme.caret), lh as usize * 2);
        typed(&mut app, "q");
        assert_eq!(
            app.opener_lines(),
            ["Quick open \"apprsq\": No file matches"]
        );
        app.render();
        let spots = app.opener_spots(&app.layout());
        assert!(count_color(&app, spots.summary, theme.status_alarm) > 0);

        // Esc closes it. Nothing was typed into the text, and nothing
        // was opened.
        key(&mut app, Key::Escape, NONE);
        assert_eq!(app.opener_lines(), ["the quick opener is closed"]);
        assert_eq!(app.editor().doc.text.len(), 0);
        assert_eq!(app.tabs.len(), 1);
        app.render();
        assert_eq!(count_color(&app, lay.text, theme.find_hit), 0);
        // It starts empty the next time.
        open(&mut app, "");
        assert_eq!(boxed(&app), "");
        assert_eq!(rows(&app).len(), 8);
    }

    #[test]
    fn up_down_and_enter_open_the_file_or_go_to_the_tab_that_has_it() {
        let dir = TestDir::new("opener-enter");
        let mut app = app_in(&dir, &FILES);
        open(&mut app, "app");
        assert_eq!(
            rows(&app),
            [
                "->src/[app].rs",
                "  src/[app]/opener.rs",
                "  src/[app]/results.rs",
                "  sn[app]er/trees.txt",
            ]
        );
        key(&mut app, Key::Down, NONE);
        key(&mut app, Key::Down, NONE);
        assert_eq!(rows(&app)[2], "->src/[app]/results.rs");
        key(&mut app, Key::Up, NONE);
        assert_eq!(rows(&app)[1], "->src/[app]/opener.rs");
        // The ends of the list are where it stops.
        for _ in 0..3 {
            key(&mut app, Key::Up, NONE);
        }
        assert_eq!(rows(&app)[0], "->src/[app].rs");
        for _ in 0..9 {
            key(&mut app, Key::Down, NONE);
        }
        assert_eq!(rows(&app)[3], "->sn[app]er/trees.txt");
        key(&mut app, Key::Home, CTRL);
        assert_eq!(rows(&app)[0], "->src/[app].rs");
        key(&mut app, Key::End, CTRL);
        assert_eq!(rows(&app)[3], "->sn[app]er/trees.txt");
        key(&mut app, Key::PageUp, NONE);
        key(&mut app, Key::Down, NONE);
        key(&mut app, Key::Down, NONE);

        // Enter opens the file: here in place of the empty text.
        key(&mut app, Key::Enter, NONE);
        assert_eq!(app.opener_lines(), ["the quick opener is closed"]);
        assert_eq!(tab_names(&app), ["results.rs"]);
        assert_eq!(app.editor().doc.text.slice(0..10), "// results");
        // The keys are the text's again.
        typed(&mut app, "!");
        assert_eq!(app.editor().doc.text.slice(0..11), "!// results");
        key(&mut app, Key::Char('z'), CTRL);

        // Another file opens in a tab of its own.
        open(&mut app, "main");
        key(&mut app, Key::Enter, NONE);
        assert_eq!(tab_names(&app), ["results.rs", "main.rs"]);
        assert_eq!(app.active, 1);
        // A file that is open is gone to in its tab, as it is there.
        app.switch_to(0);
        typed(&mut app, "changed ");
        app.switch_to(1);
        open(&mut app, "apprs");
        key(&mut app, Key::Down, NONE);
        assert_eq!(rows(&app)[1], "->src/[app]/[r]e[s]ults.rs");
        key(&mut app, Key::Enter, NONE);
        assert_eq!(tab_names(&app), ["results.rs", "main.rs"]);
        assert_eq!(app.active, 0);
        assert!(app.editor().doc.modified);
        assert_eq!(app.editor().doc.text.slice(0..8), "changed ");
        assert_eq!(cursor(&app), (1, 9), "where the cursor was in that tab");

        // With no file that matches, Enter does nothing.
        open(&mut app, "zzz");
        key(&mut app, Key::Enter, NONE);
        assert_eq!(summary(&app), "No file matches");
        assert_eq!(tab_names(&app), ["results.rs", "main.rs"]);
        key(&mut app, Key::Escape, NONE);
        key(&mut app, Key::Char('z'), CTRL);
    }

    #[test]
    fn ctrl_g_or_a_colon_and_a_number_go_to_that_line() {
        let dir = TestDir::new("opener-line");
        let text = lines(200);
        let mut app = app_in(
            &dir,
            &[("long.txt", text.as_str()), ("short.txt", "one\ntwo")],
        );
        open(&mut app, "long");
        key(&mut app, Key::Enter, NONE);
        assert_eq!(cursor(&app), (1, 1));

        // Ctrl+G is the opener with a colon in it, and no files.
        key(&mut app, Key::Char('g'), CTRL);
        assert_eq!(
            app.opener_lines(),
            ["Quick open \":\": Go to line: type a number from 1 to 201"]
        );
        assert!(!app.opener_listing(), "no file is asked for");
        typed(&mut app, "120");
        assert_eq!(summary(&app), "Enter goes to line 120 of 201");
        key(&mut app, Key::Enter, NONE);
        assert_eq!(app.opener_lines(), ["the quick opener is closed"]);
        assert_eq!(cursor(&app), (120, 1));
        // The line was out of view, and is in the middle of it now.
        let ed = app.editor();
        assert_eq!(ed.top, 119 - ed.rows / 2);
        assert!(ed.cursor().is_empty());
        typed(&mut app, "!");
        let at = app.editor().doc.text.line_to_byte(119);
        assert_eq!(app.editor().doc.text.slice(at..at + 9), "!line 120");
        key(&mut app, Key::Char('z'), CTRL);

        // A line that is in view is gone to where it is.
        let top = app.editor().top;
        key(&mut app, Key::Char('p'), CTRL);
        typed(&mut app, ":125");
        key(&mut app, Key::Enter, NONE);
        assert_eq!(cursor(&app), (125, 1));
        assert_eq!(app.editor().top, top);
        // The last line, which is the empty one after the last line end.
        key(&mut app, Key::Char('g'), CTRL);
        typed(&mut app, " 201 ");
        key(&mut app, Key::Enter, NONE);
        assert_eq!(cursor(&app), (201, 1));

        // Numbers of lines that are not there, and what is no number,
        // are said so under the box, and Enter leaves all as it is.
        for (typed_in, says) in [
            ("202", "There is no line 202: long.txt has 201 lines"),
            ("0", "There is no line 0: long.txt has 201 lines"),
            (
                "99999999999999999999999999",
                "There is no line 99999999999999999999999999: long.txt has 201 lines",
            ),
            ("12a", "\"12a\" is not a line number"),
            ("-5", "\"-5\" is not a line number"),
            ("1.5", "\"1.5\" is not a line number"),
            ("1:1", "\"1:1\" is not a line number"),
            ("twelve", "\"twelve\" is not a line number"),
        ] {
            key(&mut app, Key::Char('g'), CTRL);
            typed(&mut app, typed_in);
            assert_eq!(summary(&app), says);
            app.render();
            let spots = app.opener_spots(&app.layout());
            let alarm = app.theme.status_alarm;
            assert!(count_color(&app, spots.summary, alarm) > 0, "{typed_in}");
            key(&mut app, Key::Enter, NONE);
            assert_eq!(summary(&app), says, "after Enter");
            assert_eq!(boxed(&app), format!(":{typed_in}"));
            assert_eq!(cursor(&app), (201, 1), "{typed_in}");
            assert_eq!(
                app.status_line().matches("line").count(),
                1,
                "not in the status line"
            );
            key(&mut app, Key::Escape, NONE);
        }
        // What is wrong can be put right in the box.
        key(&mut app, Key::Char('g'), CTRL);
        typed(&mut app, "2020");
        assert_eq!(
            summary(&app),
            "There is no line 2020: long.txt has 201 lines"
        );
        key(&mut app, Key::Backspace, NONE);
        key(&mut app, Key::Backspace, NONE);
        assert_eq!(summary(&app), "Enter goes to line 20 of 201");
        key(&mut app, Key::Enter, NONE);
        assert_eq!(cursor(&app), (20, 1));

        // After the letters of a file: the file, at that line.
        open(&mut app, "short:2");
        assert_eq!(
            app.opener_lines(),
            [
                "Quick open \"short:2\": 1 of 2 files; Enter opens the file at line 2",
                "->[short].txt",
            ]
        );
        key(&mut app, Key::Enter, NONE);
        assert_eq!(tab_names(&app), ["long.txt", "short.txt"]);
        assert_eq!(app.active, 1);
        assert_eq!(cursor(&app), (2, 1));
        assert_eq!(app.opener_lines(), ["the quick opener is closed"]);
        // A line the file does not have: the file is opened, the
        // opener stays and says so, and a number that is there goes.
        app.switch_to(0);
        open(&mut app, "short:3");
        key(&mut app, Key::Enter, NONE);
        assert_eq!(app.active, 1);
        assert_eq!(
            app.opener_lines(),
            [
                "Quick open \"short:3\": There is no line 3: short.txt has 2 lines",
                "->[short].txt",
            ]
        );
        assert_eq!(cursor(&app), (2, 1));
        key(&mut app, Key::Backspace, NONE);
        typed(&mut app, "1");
        assert_eq!(
            summary(&app),
            "1 of 2 files; Enter opens the file at line 1"
        );
        key(&mut app, Key::Enter, NONE);
        assert_eq!(cursor(&app), (1, 1));
        assert_eq!(app.opener_lines(), ["the quick opener is closed"]);
        // The file that is picked stays picked while the line is typed,
        // and when Ctrl+G puts the colon in.
        app.switch_to(0);
        open(&mut app, "t");
        key(&mut app, Key::Down, NONE);
        assert_eq!(rows(&app), ["  long.[t]xt", "->short.[t]xt"]);
        typed(&mut app, ":7");
        assert_eq!(rows(&app), ["  long.[t]xt", "->short.[t]xt"]);
        key(&mut app, Key::Backspace, NONE);
        key(&mut app, Key::Backspace, NONE);
        key(&mut app, Key::Char('g'), CTRL);
        typed(&mut app, "2");
        assert_eq!(boxed(&app), "t:2");
        assert_eq!(rows(&app), ["  long.[t]xt", "->short.[t]xt"]);
        key(&mut app, Key::Enter, NONE);
        assert_eq!(app.active, 1);
        assert_eq!(cursor(&app), (2, 1));
        // Another letter is another list, with its first file picked.
        open(&mut app, "t");
        key(&mut app, Key::Down, NONE);
        typed(&mut app, "x");
        assert_eq!(rows(&app), ["->long.[tx]t", "  short.[tx]t"]);
        // Ctrl+G opens the opener for a line, and with the colon gone
        // it lists the files of the folder like any other.
        key(&mut app, Key::Escape, NONE);
        key(&mut app, Key::Char('g'), CTRL);
        assert!(rows(&app).is_empty() && !app.opener_listing());
        key(&mut app, Key::Backspace, NONE);
        assert!(app.opener_listing());
        finish(&mut app);
        assert_eq!(rows(&app), ["->long.txt", "  short.txt"]);
        key(&mut app, Key::Escape, NONE);
        // What is no number is said before anything is opened.
        app.switch_to(0);
        open(&mut app, "short:x");
        assert_eq!(summary(&app), "\"x\" is not a line number");
        key(&mut app, Key::Enter, NONE);
        assert_eq!(app.active, 0);
        assert_eq!(summary(&app), "\"x\" is not a line number");
        // A colon with nothing after it yet is the file alone.
        key(&mut app, Key::Backspace, NONE);
        assert_eq!(summary(&app), "1 of 2 files");
        key(&mut app, Key::Enter, NONE);
        assert_eq!(app.active, 1);
    }

    #[test]
    fn go_to_line_needs_no_folder_but_opening_files_does() {
        let editor = Editor::new(Document::from_bytes(lines(9).into_bytes()));
        let mut app = App::new(editor, Box::new(MemoryClipboard::default()), 640, 424);
        app.blink = false;
        key(&mut app, Key::Char('p'), CTRL);
        assert_eq!(app.opener_lines(), ["the quick opener is closed"]);
        assert!(
            app.status_line()
                .contains("There is no folder to open files from")
        );
        assert!(!app.alarmed());
        key(&mut app, Key::Char('g'), CTRL);
        typed(&mut app, "7");
        assert_eq!(summary(&app), "Enter goes to line 7 of 10");
        key(&mut app, Key::Enter, NONE);
        assert_eq!(cursor(&app), (7, 1));
        // Without its colon the box asks for a file, and there are none.
        key(&mut app, Key::Char('g'), CTRL);
        key(&mut app, Key::Backspace, NONE);
        typed(&mut app, "a");
        assert_eq!(
            app.opener_lines(),
            ["Quick open \"a\": There is no folder to open files from"]
        );
        assert!(!app.opener_listing());
        key(&mut app, Key::Enter, NONE);
        assert_eq!(boxed(&app), "a");
        // A text of one line has one line.
        key(&mut app, Key::Escape, NONE);
        key(&mut app, Key::Char('n'), CTRL);
        key(&mut app, Key::Char('g'), CTRL);
        assert_eq!(summary(&app), "Go to line: type a number from 1 to 1");
        typed(&mut app, "2");
        assert_eq!(summary(&app), "There is no line 2: untitled has 1 line");
    }

    #[test]
    fn what_git_ignores_is_not_offered_and_the_opener_says_what_it_left_out() {
        let dir = TestDir::new("opener-ignored");
        let mut app = app_in(
            &dir,
            &[
                (".git/HEAD", "ref\n"),
                (".git/objects/ap/prs", "x"),
                (".gitignore", "*.o\n/out/\n"),
                (
                    "target/CACHEDIR.TAG",
                    "Signature: 8a477f597d28d172789f06886806bc55\n",
                ),
                ("target/debug/app.rs", "x"),
                ("target/debug/deps/apprs-1234.d", "x"),
                ("out/app.rs", "x"),
                ("src/app.rs", "x"),
                ("src/app.o", "x"),
                ("src/apprs.o", "x"),
            ],
        );
        open(&mut app, "apprs");
        assert_eq!(
            app.opener_lines(),
            [
                "Quick open \"apprs\": 1 of 2 files; left out: .git, 1 cache folder, \
                 1 ignored folder, 2 ignored files",
                "->src/[app].[rs]",
            ]
        );
        key(&mut app, Key::Backspace, NONE);
        key(&mut app, Key::Backspace, NONE);
        key(&mut app, Key::Backspace, NONE);
        key(&mut app, Key::Backspace, NONE);
        key(&mut app, Key::Backspace, NONE);
        assert_eq!(rows(&app), ["->src/app.rs", "  .gitignore"]);
    }

    #[test]
    fn the_folder_is_listed_again_every_time_the_opener_is_opened() {
        let dir = TestDir::new("opener-again");
        let mut app = app_in(
            &dir,
            &[("a/one.txt", "1\n"), ("a/two.txt", "2\n"), ("b.txt", "b\n")],
        );
        open(&mut app, "");
        assert_eq!(rows(&app), ["->a/one.txt", "  a/two.txt", "  b.txt"]);
        key(&mut app, Key::Escape, NONE);
        fs::write(dir.file("a/three.txt"), "3\n").unwrap();
        fs::remove_file(dir.file("b.txt")).unwrap();

        // The list from the last time is offered at once, while the
        // folder is read again.
        key(&mut app, Key::Char('p'), CTRL);
        assert!(app.opener_listing());
        assert_eq!(
            app.opener_lines(),
            [
                "Quick open \"\": 3 files",
                "->a/one.txt",
                "  a/two.txt",
                "  b.txt"
            ]
        );
        // A row the user has gone to stays picked when the new list
        // comes in.
        key(&mut app, Key::Down, NONE);
        finish(&mut app);
        assert_eq!(
            app.opener_lines(),
            [
                "Quick open \"\": 3 files",
                "  a/one.txt",
                "  a/three.txt",
                "->a/two.txt"
            ]
        );
        // One listing for each time it was opened, and no more: not
        // for every letter.
        typed(&mut app, "t");
        assert!(!app.opener_listing());
        assert_eq!(app.opener_times().listings.len(), 2);
        assert_eq!(app.opener_times().listings[1].1, 3);
        assert!(app.opener_times().rankings >= 1);
        key(&mut app, Key::Escape, NONE);

        // A file that has gone since the folder was listed: the status
        // line says so, and the list is made again.
        open(&mut app, "one");
        fs::remove_file(dir.file("a/one.txt")).unwrap();
        key(&mut app, Key::Enter, NONE);
        assert!(app.alarmed());
        assert!(
            app.status_line().contains("Cannot open one.txt"),
            "{}",
            app.status_line()
        );
        assert_eq!(tab_names(&app), ["untitled"]);
        finish(&mut app);
        assert_eq!(app.opener_lines(), ["Quick open \"one\": No file matches"]);
        // Closed while the folder is being read, the reading goes on to
        // its end, for the next time.
        key(&mut app, Key::Escape, NONE);
        fs::write(dir.file("a/one.txt"), "1\n").unwrap();
        key(&mut app, Key::Char('p'), CTRL);
        key(&mut app, Key::Escape, NONE);
        assert!(app.opener_listing());
        assert_eq!(app.wait_ms(), Some(OPENER_POLL_MS));
        finish(&mut app);
        assert_eq!(app.opener_lines(), ["the quick opener is closed"]);
        key(&mut app, Key::Char('p'), CTRL);
        assert_eq!(rows(&app), ["->a/one.txt", "  a/three.txt", "  a/two.txt"]);
        finish(&mut app);
    }

    #[test]
    fn the_box_is_typed_into_like_a_line_and_keeps_the_keys_from_the_window() {
        let dir = TestDir::new("opener-box");
        let mut app = app_in(&dir, &FILES);
        typed(&mut app, "text");
        open(&mut app, "mian");
        assert_eq!(summary(&app), "No file matches");
        key(&mut app, Key::Left, NONE);
        key(&mut app, Key::Backspace, NONE);
        key(&mut app, Key::Left, NONE);
        typed(&mut app, "a");
        assert_eq!(boxed(&app), "main");
        assert_eq!(rows(&app), ["->src/[main].rs"]);
        key(&mut app, Key::Home, NONE);
        key(&mut app, Key::Delete, NONE);
        assert_eq!(boxed(&app), "ain");
        key(&mut app, Key::End, NONE);
        typed(&mut app, "é");
        assert_eq!(boxed(&app), "ainé");
        key(&mut app, Key::Backspace, NONE);
        // Ctrl+A picks out all of it: what is typed next replaces it.
        key(&mut app, Key::Char('a'), CTRL);
        assert!(app.opener.all);
        typed(&mut app, "find");
        assert_eq!(boxed(&app), "find");
        assert_eq!(rows(&app), ["->src/[find].rs"]);
        // So does Ctrl+P in an opener that is open; and Ctrl+G puts
        // the colon after what is there.
        key(&mut app, Key::Char('p'), CTRL);
        assert!(app.opener.all);
        key(&mut app, Key::Right, NONE);
        assert!(!app.opener.all);
        typed(&mut app, "x");
        assert_eq!(boxed(&app), "findx");
        key(&mut app, Key::Backspace, NONE);
        key(&mut app, Key::Char('g'), CTRL);
        assert_eq!(boxed(&app), "find:");
        key(&mut app, Key::Char('g'), CTRL);
        assert_eq!(boxed(&app), "find:", "only one colon");
        assert!(!app.opener.all);
        typed(&mut app, "1");
        assert_eq!(
            summary(&app),
            "1 of 8 files; Enter opens the file at line 1"
        );
        // The first line of what was copied is pasted.
        app.clipboard.set("read\nme");
        key(&mut app, Key::Char('a'), CTRL);
        key(&mut app, Key::Char('v'), CTRL);
        assert_eq!(boxed(&app), "read");
        assert_eq!(rows(&app), ["->[READ]ME.md"]);
        // Spaces separate words, which are looked for one by one.
        key(&mut app, Key::Char('a'), CTRL);
        typed(&mut app, "rs app");
        assert_eq!(
            rows(&app),
            [
                "->src/[app].[rs]",
                "  src/[app]/opener.[rs]",
                "  src/[app]/results.[rs]",
                "  sn[app]er/t[r]ee[s].txt",
            ]
        );
        // A click puts the caret into the box, a double click picks
        // out all of its text.
        let (x, y) = app.opener_pixel("text").unwrap();
        let start = app.opener_spots(&app.layout()).field.x;
        let cw = app.cell_w();
        click_at(&mut app, (start + cw / 2 + 2 * cw + 1, y), 1);
        assert_eq!(app.opener.field.caret, 2);
        click_at(&mut app, (x, y), 1);
        assert_eq!(app.opener.field.caret, 6, "past the end is the end");
        click_at(&mut app, (x, y), 2);
        assert!(app.opener.all);

        // None of the window's own keys get through: no tab was made
        // or closed, nothing was typed, saved or searched for.
        for (k, mods) in [
            (Key::Char('n'), CTRL),
            (Key::Char('w'), CTRL),
            (Key::Char('f'), CTRL),
            (Key::Char('h'), CTRL),
            (Key::Char('b'), CTRL),
            (Key::Char('z'), CTRL),
            (Key::Char('q'), CTRL),
            (Key::Tab, CTRL),
            (Key::Tab, NONE),
            (Key::F(3), NONE),
        ] {
            key(&mut app, k, mods);
        }
        assert_eq!(tab_names(&app), ["untitled"]);
        assert_eq!(app.editor().doc.text.slice(0..4), "text");
        assert_eq!(app.editor().doc.text.len(), 4);
        assert!(!app.quit && !app.find.shown && app.tree_shown);
        assert_eq!(boxed(&app), "rs app");
        assert!(app.opener.shown);
        key(&mut app, Key::Escape, NONE);
        key(&mut app, Key::Char('z'), CTRL);
    }

    #[test]
    fn a_click_opens_a_file_and_one_beside_the_opener_closes_it() {
        let dir = TestDir::new("opener-mouse");
        let text = lines(60);
        let mut app = app_in(&dir, &FILES);
        fs::write(dir.file("src/main.rs"), &text).unwrap();
        open(&mut app, "s");
        // The row under the mouse is shown as such.
        let (x, y) = app.opener_pixel("3").unwrap();
        app.handle(Event::MouseMove { x, y });
        app.render();
        let lh = app.line_h();
        let list = app.opener_spots(&app.layout()).list;
        let third = Rect::new(list.x, list.y + 2 * lh, list.w, lh);
        assert!(count_color(&app, third, app.theme.tree_hover) > 0);
        // Over the opener the pointer is an arrow, though there is
        // text below it.
        assert!(app.layout().text.contains(x, y));
        assert_eq!(app.pointer(), Pointer::Arrow);
        // A double click on a file opens it, and its second click is
        // not one on the text that is under the mouse then.
        let name = rows(&app)[2].replace(['[', ']'], "");
        assert_eq!(name, "  src/main.rs");
        click(&mut app, "3", 2);
        assert_eq!(app.opener_lines(), ["the quick opener is closed"]);
        assert_eq!(tab_names(&app), ["main.rs"]);
        assert!(app.editor().cursor().is_empty(), "no word was selected");
        assert_eq!(cursor(&app), (1, 1));
        assert!(app.opener_pixel("1").is_none());
        // The keys are the text's.
        typed(&mut app, "x");
        assert_eq!(app.editor().doc.text.slice(0..7), "xline 1");
        key(&mut app, Key::Char('z'), CTRL);

        // A click beside the opener closes it, and is a click on what
        // is there: here it puts the cursor into the text.
        open(&mut app, "s");
        let at = app.cell_to_pixel(20, 3).unwrap();
        assert!(!app.opener_at(at.0, at.1));
        app.handle(Event::MouseMove { x: at.0, y: at.1 });
        assert_eq!(app.pointer(), Pointer::Text);
        click_at(&mut app, at, 1);
        assert_eq!(app.opener_lines(), ["the quick opener is closed"]);
        assert_eq!(cursor(&app), (20, 3));
        // A click on the opener where it has no file does nothing, and
        // is not one on the text below it either.
        open(&mut app, "zzz");
        let spots = app.opener_spots(&app.layout());
        let (x, y) = (spots.summary.x + 4, spots.summary.y + 2);
        assert!(app.opener_at(x, y));
        click_at(&mut app, (x, y), 1);
        assert!(app.opener.shown);
        assert_eq!(cursor(&app), (20, 3));
        app.handle(Event::MouseDown {
            x,
            y,
            button: Button::Middle,
            clicks: 1,
            mods: NONE,
        });
        assert!(app.opener.shown);
        assert_eq!(app.tabs.len(), 1);
        key(&mut app, Key::Escape, NONE);
    }

    /// `count` files in the folder of `dir`, named so that all of them
    /// have an `f` and a number.
    fn many(dir: &TestDir, count: usize) {
        let names: Vec<String> = (0..count)
            .map(|n| format!("d{}/f{n:03}.txt", n / 10))
            .collect();
        let names: Vec<&str> = names.iter().map(String::as_str).collect();
        make(dir, &names);
    }

    #[test]
    fn a_long_list_scrolls_with_the_keys_the_wheel_and_its_bar() {
        let dir = TestDir::new("opener-long");
        many(&dir, 100);
        let mut app = app_in(&dir, &[]);
        open(&mut app, "f");
        let spots = app.opener_spots(&app.layout());
        assert_eq!(spots.fit, OPENER_ROWS);
        let bar = spots.bar.expect("a scroll bar");
        assert_eq!(summary(&app), "100 of 100 files");
        let shown = rows(&app);
        assert_eq!(shown.len(), 13);
        assert_eq!(shown[0], "->d0/[f]000.txt");
        assert_eq!(shown[12], "  (88 below)");
        // Down past the last row in view moves the rows.
        for _ in 0..12 {
            key(&mut app, Key::Down, NONE);
        }
        let shown = rows(&app);
        assert_eq!(shown[0], "  (1 above)");
        assert_eq!(shown[12], "->d1/[f]012.txt");
        assert_eq!(shown[13], "  (87 below)");
        key(&mut app, Key::PageDown, NONE);
        assert_eq!(rows(&app)[12], "->d2/[f]024.txt");
        key(&mut app, Key::End, CTRL);
        let shown = rows(&app);
        assert_eq!(shown.len(), 13);
        assert_eq!(shown[0], "  (88 above)");
        assert_eq!(shown[12], "->d9/[f]099.txt");
        key(&mut app, Key::PageUp, NONE);
        assert_eq!(rows(&app)[1], "->d8/[f]087.txt");
        key(&mut app, Key::Home, CTRL);
        assert_eq!(rows(&app)[0], "->d0/[f]000.txt");

        // The wheel moves the rows and leaves the pick where it is;
        // beside the opener it moves what is there.
        let (x, y) = app.opener_pixel("5").unwrap();
        app.handle(Event::MouseMove { x, y });
        app.handle(Event::Wheel {
            dx: 0,
            dy: -2,
            mods: NONE,
        });
        let shown = rows(&app);
        assert_eq!(shown[0], "  (6 above)");
        assert_eq!(shown[1], "  d0/[f]006.txt");
        app.handle(Event::Wheel {
            dx: 0,
            dy: 50,
            mods: NONE,
        });
        assert_eq!(rows(&app)[0], "->d0/[f]000.txt");
        app.handle(Event::Wheel {
            dx: 0,
            dy: -50,
            mods: NONE,
        });
        assert_eq!(rows(&app)[0], "  (88 above)");
        // A click on a row that the wheel brought in opens that one.
        click(&mut app, "1", 1);
        assert_eq!(tab_names(&app), ["f088.txt"]);

        // The thumb of the bar is dragged, and a click beside it moves
        // the rows by a page.
        open(&mut app, "f");
        app.render();
        assert!(count_color(&app, bar, app.theme.bar_thumb) > 0);
        let (bx, by) = (bar.x + bar.w / 2, bar.y + 2);
        app.handle(Event::MouseMove { x: bx, y: by });
        app.handle(Event::MouseDown {
            x: bx,
            y: by,
            button: Button::Left,
            clicks: 1,
            mods: NONE,
        });
        app.render();
        assert!(count_color(&app, bar, app.theme.bar_thumb_held) > 0);
        app.handle(Event::MouseMove {
            x: bx,
            y: bar.bottom() + 40,
        });
        assert_eq!(rows(&app)[0], "  (88 above)");
        app.handle(Event::MouseMove { x: bx, y: by - 40 });
        assert_eq!(rows(&app)[0], "->d0/[f]000.txt");
        app.handle(Event::MouseUp {
            x: bx,
            y: by,
            button: Button::Left,
        });
        click_at(&mut app, (bx, bar.bottom() - 2), 1);
        assert_eq!(rows(&app)[0], "  (12 above)");
        click_at(&mut app, (bx, bar.y + 1), 1);
        assert_eq!(rows(&app)[0], "->d0/[f]000.txt");
        assert!(app.opener.shown, "the bar is part of the opener");
        key(&mut app, Key::Escape, NONE);
    }

    #[test]
    fn the_opener_is_opened_from_the_find_bar_and_the_panel_and_gives_the_keys_back() {
        let dir = TestDir::new("opener-keys");
        let mut app = app_in(&dir, &FILES);
        typed(&mut app, "some text");
        // From the find bar: Esc in the opener gives the keys back to it.
        key(&mut app, Key::Char('f'), CTRL);
        typed(&mut app, "some");
        key(&mut app, Key::Char('p'), CTRL);
        finish(&mut app);
        assert!(app.opener.shown && app.find.shown && app.find.focus);
        typed(&mut app, "m");
        assert_eq!(app.find.field.text, "some", "typed into the opener");
        // The find bar's box is not drawn as the one that has the keys.
        app.render();
        let lay = app.layout();
        let accent = app.theme.tab_accent;
        assert_eq!(count_color(&app, lay.find, accent), 0);
        key(&mut app, Key::Escape, NONE);
        assert!(!app.opener.shown && app.find.shown && app.find.focus);
        typed(&mut app, "!");
        assert_eq!(app.find.field.text, "some!");
        // Esc again is the find bar's.
        key(&mut app, Key::Escape, NONE);
        assert!(!app.find.shown);

        // From the results panel, box and list; and go to line from
        // both, which gives the keys to the text.
        key(
            &mut app,
            Key::Char('f'),
            Mods {
                shift: true,
                ..CTRL
            },
        );
        assert!(app.results.focus);
        key(&mut app, Key::Char('p'), CTRL);
        finish(&mut app);
        assert!(app.opener.shown);
        key(&mut app, Key::Escape, NONE);
        assert!(
            app.results.shown && app.results.focus,
            "Esc closed the opener only"
        );
        key(&mut app, Key::Char('g'), CTRL);
        typed(&mut app, "1");
        key(&mut app, Key::Enter, NONE);
        assert!(app.results.shown && !app.results.focus);
        typed(&mut app, "?");
        assert_eq!(app.editor().doc.text.slice(0..10), "?some text");
        key(&mut app, Key::Char('z'), CTRL);
        key(&mut app, Key::Char('z'), CTRL);
        // A file name being typed for Save As keeps the keys.
        key(
            &mut app,
            Key::Char('s'),
            Mods {
                shift: true,
                ..CTRL
            },
        );
        key(&mut app, Key::Char('p'), CTRL);
        assert!(!app.opener.shown);
    }

    /// Not part of the normal run: how long it takes to look through
    /// the files of a big folder for what is typed, a letter at a time.
    ///   cargo test --offline --release -- --ignored --nocapture opener_timing
    #[test]
    #[ignore = "timing run on 200,000 file names"]
    fn opener_timing() {
        let words = [
            "app", "results", "opener", "main", "find", "folder", "tree", "rope",
        ];
        for count in [20_000usize, 200_000] {
            let files = (0..count).map(|n| {
                let (a, b) = (words[n % 8], words[n / 8 % 8]);
                File::new(format!("crates/c{:03}/src/{a}/{b}_{n}.rs", n % 400))
            });
            let mut opener = Opener {
                files: files.collect(),
                ..Opener::default()
            };
            opener
                .files
                .push(File::new("src/app/results.rs".to_string()));
            println!("{} files:", opener.files.len());
            for asked in [
                "a",
                "ap",
                "app",
                "appr",
                "apprs",
                "c123 res 77",
                "zq",
                "src/app/r",
            ] {
                opener.field.text = asked.to_string();
                let start = Instant::now();
                opener.rank();
                let took = start.elapsed();
                let first = opener
                    .rows
                    .first()
                    .map(|&row| opener.files[row as usize].path.as_str());
                println!(
                    "  {asked:12} {took:>10.2?}  {:>7} match, first {}",
                    opener.rows.len(),
                    first.unwrap_or("-")
                );
            }
        }
    }

    #[test]
    fn the_opener_fits_a_window_of_any_size() {
        let dir = TestDir::new("opener-sizes");
        many(&dir, 40);
        let mut app = app_in(
            &dir,
            &[("a-very-long-name-of-a-file-that-does-not-fit.txt", "x")],
        );
        open(&mut app, "f");
        for (w, h) in [
            (640, 424),
            (300, 200),
            (200, 120),
            (120, 60),
            (60, 40),
            (30, 20),
            (1, 1),
            (0, 0),
            (2000, 1200),
        ] {
            app.handle(Event::Resize { w, h });
            for scale in 1..=3 {
                app.set_scale(scale);
                app.render();
                let lay = app.layout();
                let spots = app.opener_spots(&lay);
                let frame = spots.frame;
                assert!(frame.w >= 0 && frame.h >= 0, "{w}x{h}");
                assert!(
                    frame.y >= lay.tabs.bottom() && frame.bottom() <= lay.status.y,
                    "{w}x{h}"
                );
                assert!(frame.x >= lay.gutter.x && frame.right() <= lay.vbar.x.max(frame.x));
                assert!(spots.list.bottom() <= frame.bottom(), "{w}x{h} at {scale}");
                let _ = app.opener_lines();
                key(&mut app, Key::PageDown, NONE);
                key(&mut app, Key::Up, NONE);
                app.handle(Event::MouseMove { x: w / 2, y: h / 3 });
                app.handle(Event::Wheel {
                    dx: 0,
                    dy: -1,
                    mods: NONE,
                });
                app.render();
            }
            app.set_scale(1);
        }
        // In a wide window it is no wider than it needs to be, and the
        // long name is cut where the row ends.
        let lay = app.layout();
        let spots = app.opener_spots(&lay);
        assert_eq!(spots.frame.w, OPENER_CELLS * app.cell_w());
        assert_eq!(spots.fit, OPENER_ROWS);
        app.handle(Event::Resize { w: 420, h: 300 });
        key(&mut app, Key::Char('a'), CTRL);
        typed(&mut app, "very");
        app.render();
        let spots = app.opener_spots(&app.layout());
        assert_eq!(rows(&app).len(), 1);
        let cw = app.cell_w();
        let beside = Rect::new(spots.frame.right(), spots.frame.y, cw, spots.frame.h);
        assert!(app.layout().vbar.x >= beside.right());
        assert_eq!(
            count_color(&app, beside, app.theme.fg),
            0,
            "nothing past the frame"
        );
        let last = Rect::new(
            spots.frame.right() - 5 * cw,
            spots.list.y,
            5 * cw,
            spots.list.h,
        );
        assert!(
            count_color(&app, last, app.theme.gutter_fg) > 0,
            "three dots"
        );
        // The picture is the same however often it is drawn.
        let first = app.canvas.px.clone();
        app.render();
        assert!(first == app.canvas.px);
    }
}
