//! Find in the whole folder (Ctrl+Shift+F), as the window has it: a panel
//! above the status line with a box for what is looked for and the three
//! options of the find bar; under them a box for the files that are
//! looked in (`filter.rs`) and the option to look in what git ignores as
//! well; and below those what was found, file by file, every line that
//! has a hit with its number. Enter or a click on such a line opens the
//! file in a tab, at the hit. The searching itself is done by
//! `folder.rs`, in a thread of its own; here its results are taken as
//! they come in.

use super::*;
use crate::files::Scope;
use crate::filter::Filter;
use crate::folder::{Counts, Found, Hunt, Limits, Msg};
use crate::regex::Regex;
use std::time::Duration;

/// The panel has at most this many rows of results, and at most two
/// fifths of the lines that the text would have without it.
const RESULTS_ROWS: i32 = 12;
/// A panel of fewer cells than this is called "Folder", not "Find in
/// folder".
const RESULTS_WIDE_CELLS: i32 = 90;
/// At most this many of the thread's messages are taken in one go, so
/// that a search with a hit in every file does not keep a `Tick` busy.
const TAKE_MOST: usize = 4096;

/// A row of the list of results.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Row {
    /// A file that has hits: its name and how many.
    File(usize),
    /// A line of that file with a hit: which file, and which of the
    /// lines listed for it.
    Line(usize, usize),
    /// The remark that not all the lines of the file are listed.
    More(usize),
}

/// What a search of the folder was asked: what to look for, and in
/// which files.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Asked {
    query: Query,
    /// The files box, as it was written.
    files: String,
    ignored: bool,
}

/// The results panel: what is looked for in the folder, and what was
/// found.
pub(super) struct Results {
    /// The panel is on show.
    pub(super) shown: bool,
    /// The keyboard is the panel's.
    pub(super) focus: bool,
    /// With `focus`: the keys move through the list. Otherwise what is
    /// typed goes into `field`.
    in_list: bool,
    /// With `focus`, and never with `in_list`: what is typed goes into
    /// `filter`, not into `field`.
    in_files: bool,
    /// What is looked for.
    field: Field,
    /// All of `field` is picked out: what is typed next takes its place.
    all: bool,
    case: bool,
    word: bool,
    regex: bool,
    /// What is wrong with the pattern in `field`.
    error: Option<String>,
    /// The files box: which files are looked in. Empty: every file.
    filter: Field,
    filter_all: bool,
    /// What is wrong with what `filter` says.
    filter_error: Option<String>,
    /// What git ignores is looked in as well: everything below the
    /// folder is gone through.
    ignored: bool,
    /// What the list is the result of. Nothing before the first search.
    asked: Option<Asked>,
    /// The search, while it is going on.
    hunt: Option<Hunt>,
    /// The files with hits, in the order they were found in, and which
    /// of them have their lines folded away.
    files: Vec<Found>,
    folded: Vec<bool>,
    /// What the list shows, top to bottom.
    rows: Vec<Row>,
    /// The row that is picked out: the one Enter opens.
    picked: Option<usize>,
    /// First row shown.
    top: usize,
    /// The row that was clicked last, to tell a double click.
    clicked: Option<usize>,
    /// How many hits there are in `files`.
    hits: usize,
    counts: Counts,
    /// The search was stopped before it had been everywhere: the panel
    /// was closed on it.
    halted: bool,
    pub(super) limits: Limits,
    /// At most this many of the thread's messages are taken in one go.
    take_most: usize,
}

impl Default for Results {
    fn default() -> Results {
        Results {
            shown: false,
            focus: false,
            in_list: false,
            in_files: false,
            field: Field::default(),
            all: false,
            case: false,
            word: false,
            regex: false,
            error: None,
            filter: Field::default(),
            filter_all: false,
            filter_error: None,
            ignored: false,
            asked: None,
            hunt: None,
            files: Vec::new(),
            folded: Vec::new(),
            rows: Vec::new(),
            picked: None,
            top: 0,
            clicked: None,
            hits: 0,
            counts: Counts::default(),
            halted: false,
            limits: Limits::USUAL,
            take_most: TAKE_MOST,
        }
    }
}

/// Where the parts of the results panel are in the window.
pub(super) struct ResultsSpots {
    /// The top two rows: the box, the count, the options and the
    /// cross; under them the files box, what there is to say about it,
    /// and the option that goes with it.
    head: Rect,
    field: Rect,
    /// What stands before the box: nothing in a very narrow panel.
    label: &'static str,
    count_x: i32,
    count_end: i32,
    case: Rect,
    word: Rect,
    regex: Rect,
    case_label: &'static str,
    word_label: &'static str,
    regex_label: &'static str,
    close: Rect,
    /// The files box, and what stands before it.
    filter: Rect,
    filter_label: &'static str,
    note_x: i32,
    note_end: i32,
    ignored: Rect,
    ignored_label: &'static str,
    /// The line that says what the list is the result of.
    summary: Rect,
    /// The rows of results.
    list: Rect,
    /// The scroll bar of the list, which is there only when the rows do
    /// not all fit.
    bar: Option<Rect>,
}

/// "1 file", "2 files".
pub(super) fn counted(n: usize, one: &str, many: &str) -> String {
    format!("{} {}", grouped(n as u64), if n == 1 { one } else { many })
}

impl Results {
    /// What the box asks for: nothing while it is empty.
    fn query(&self) -> Option<Query> {
        (!self.field.text.is_empty()).then(|| Query {
            text: self.field.text.clone(),
            case: self.case,
            word: self.word,
            regex: self.regex,
        })
    }

    /// What Enter would ask now: nothing while the box is empty.
    fn asks(&self) -> Option<Asked> {
        Some(Asked {
            query: self.query()?,
            files: self.filter.text.trim().to_string(),
            ignored: self.ignored,
        })
    }

    /// After a box or an option changed: whether what is asked for, and
    /// what the files box says, can be read.
    fn check(&mut self) {
        self.error = match self.regex && !self.field.text.is_empty() {
            true => Regex::new(&self.field.text, !self.case, self.word).err(),
            false => None,
        };
        self.filter_error = Filter::read(&self.filter.text).err();
    }

    /// Whether the list is the result of what the boxes ask for now.
    fn up_to_date(&self) -> bool {
        self.asked.is_some() && self.asked == self.asks()
    }

    /// The box that is typed into, and whether all of it is picked out.
    fn typed_into(&mut self) -> (&mut Field, &mut bool) {
        match self.in_files {
            true => (&mut self.filter, &mut self.filter_all),
            false => (&mut self.field, &mut self.all),
        }
    }

    /// What stands beside the files box: what is wrong with it, to be
    /// read as a warning, or how it is written while it is empty.
    fn files_note(&self) -> (String, bool) {
        match &self.filter_error {
            Some(error) => (error.clone(), true),
            None if self.filter.text.trim().is_empty() => {
                ("every file; or such as *.rs, !tests/".to_string(), false)
            }
            None => (String::new(), false),
        }
    }

    /// The rows of file `index`, added to the list.
    fn push_rows(&mut self, index: usize) {
        self.rows.push(Row::File(index));
        if !self.folded[index] {
            let file = &self.files[index];
            self.rows
                .extend((0..file.lines.len()).map(|line| Row::Line(index, line)));
            if file.more_lines {
                self.rows.push(Row::More(index));
            }
        }
    }

    /// A file with hits has come in.
    fn add(&mut self, found: Found) {
        self.hits += found.hits;
        self.files.push(found);
        self.folded.push(false);
        self.push_rows(self.files.len() - 1);
    }

    /// Folds the lines of file `index` away, or brings them back. The
    /// row that is picked out stays the same one, or becomes the file's
    /// when it has gone.
    fn fold(&mut self, index: usize, folded: bool) {
        let picked = self.picked.and_then(|row| self.rows.get(row).copied());
        self.folded[index] = folded;
        self.rows.clear();
        for file in 0..self.files.len() {
            self.push_rows(file);
        }
        self.picked = picked.and_then(|picked| {
            let file = match picked {
                Row::File(file) | Row::Line(file, _) | Row::More(file) => file,
            };
            let at = |row: Row| self.rows.iter().position(|&other| other == row);
            at(picked).or_else(|| at(Row::File(file)))
        });
    }

    /// Drops what was found, and stops a search that is going on.
    fn clear(&mut self) {
        self.hunt = None;
        self.files.clear();
        self.folded.clear();
        self.rows.clear();
        self.picked = None;
        self.clicked = None;
        self.top = 0;
        self.hits = 0;
        self.counts = Counts::default();
        self.halted = false;
    }

    /// What stands beside the box: what is wrong with the pattern, or
    /// how many hits there are, and whether that is to be read as a
    /// warning.
    fn count(&self) -> (String, bool) {
        if self.field.text.is_empty() {
            return (String::new(), false);
        }
        if let Some(error) = &self.error {
            return (error.clone(), true);
        }
        if !self.up_to_date() {
            return ("Enter searches".to_string(), false);
        }
        let more = if self.counts.stopped || self.halted {
            "+"
        } else {
            ""
        };
        match self.hits {
            _ if self.hunt.is_some() => ("Searching".to_string(), false),
            0 if more.is_empty() => ("No results".to_string(), true),
            1 if more.is_empty() => ("1 result".to_string(), false),
            hits => (format!("{}{more} results", grouped(hits as u64)), false),
        }
    }

    /// The line under the boxes: how many hits in how many of the files
    /// that were searched, and what was left out; and what all that is
    /// the result of, when the boxes say something else by now. Before
    /// the first search, what Enter does.
    fn summary(&self, folder: &str) -> String {
        let Some(asked) = &self.asked else {
            let filtered = !self.filter.text.trim().is_empty();
            return match (self.ignored, filtered) {
                (true, false) => format!("Enter looks in every file under {folder}"),
                (false, false) => {
                    format!("Enter looks in the files under {folder} that git does not ignore")
                }
                (true, true) => {
                    format!("Enter looks in the files under {folder} that pass the filter")
                }
                (false, true) => format!(
                    "Enter looks in the files under {folder} that pass the filter and git does not ignore"
                ),
            };
        };
        let counts = &self.counts;
        // What was asked, as far as the boxes do not say it any more.
        let mut was = format!("\"{}\"", asked.query.text);
        if !asked.files.is_empty() {
            was += &format!(" in {}", asked.files);
        }
        let mut words = match (self.up_to_date(), self.hunt.is_some()) {
            (true, false) => String::new(),
            (true, true) => "Searching: ".to_string(),
            (false, false) => format!("For {was}: "),
            (false, true) => format!("Searching for {was}: "),
        };
        let searched = counted(counts.searched, "file", "files");
        words += &match self.hits {
            0 => format!("no results in {searched}"),
            hits => format!(
                "{} in {} of {searched}",
                counted(hits, "result", "results"),
                grouped(self.files.len() as u64)
            ),
        };
        if self.hunt.is_some() {
            words += " so far";
        }
        let left = &counts.left;
        let words_of = |of: &[(usize, &str, &str)]| -> Vec<String> {
            of.iter()
                .filter(|(n, ..)| *n > 0)
                .map(|&(n, one, many)| counted(n, one, many))
                .collect()
        };
        let mut left_out = words_of(&[
            (counts.binary, "binary", "binary"),
            (counts.unreadable, "unreadable", "unreadable"),
            (counts.too_big, "too big", "too big"),
            (left.unreadable, "unreadable folder", "unreadable folders"),
        ]);
        // What the filter did comes before what is left out at every
        // search: there is not always room for all of this.
        let filtered = words_of(&[
            (left.filtered_folders, "folder", "folders"),
            (left.filtered_files, "file", "files"),
        ]);
        if !filtered.is_empty() {
            left_out.push(format!("{} outside the filter", filtered.join(" and ")));
        }
        if left.git > 0 {
            left_out.push(".git".to_string());
        }
        left_out.extend(words_of(&[
            (left.caches, "cache folder", "cache folders"),
            (left.ignored_folders, "ignored folder", "ignored folders"),
            (left.ignored_files, "ignored file", "ignored files"),
        ]));
        if !left_out.is_empty() {
            words += &format!("; left out: {}", left_out.join(", "));
        }
        if counts.stopped {
            words += &format!(
                "; stopped at {} lines, there may be more",
                grouped(self.limits.lines as u64)
            );
        }
        if self.halted {
            words += "; stopped before the end";
        }
        if counts.broke {
            words += "; the search broke off";
        }
        words
    }

    /// How many cells the line numbers of file `index` take.
    fn digits(&self, index: usize) -> usize {
        let last = self.files[index].lines.last().map_or(0, |line| line.number);
        (last + 1).to_string().len()
    }

    /// What the row for a file says after its name.
    fn file_count(&self, index: usize) -> String {
        format!("({})", grouped(self.files[index].hits as u64))
    }

    fn more_words(&self, index: usize) -> String {
        format!(
            "(only the first {} with hits are listed)",
            counted(self.files[index].lines.len(), "line", "lines")
        )
    }
}

impl App {
    // ---- what the window around us needs to know ---------------------------

    /// The folder is being searched, by the thread that does that.
    pub fn folder_searching(&self) -> bool {
        self.results.hunt.is_some()
    }

    /// How many files the last search of the folder has read, and how
    /// many bytes of text were in them; for timing reports.
    pub fn folder_read(&self) -> (usize, u64) {
        (self.results.counts.searched, self.results.counts.bytes)
    }

    /// What the last search of the folder looked for, in words; for
    /// timing reports.
    pub fn folder_asked(&self) -> String {
        let Some(asked) = &self.results.asked else {
            return String::new();
        };
        let query = &asked.query;
        let mut how: Vec<&str> = Vec::new();
        if query.regex {
            how.push("as a pattern");
        }
        if query.case {
            how.push("match case");
        }
        if query.word {
            how.push("whole word");
        }
        let mut words = match how.is_empty() {
            true => format!("\"{}\"", query.text),
            false => format!("\"{}\" ({})", query.text, how.join(", ")),
        };
        if !asked.files.is_empty() {
            words += &format!(" in {}", asked.files);
        }
        if asked.ignored {
            words += ", ignored files too";
        }
        words
    }

    /// What the files box of the panel says at the start: what it said
    /// when the folder was last searched, in the run before.
    pub fn set_find_files(&mut self, files: String) {
        self.kept_find_files = files.clone();
        self.results.filter.text = files;
        self.results.filter.caret = self.results.filter.text.len();
        self.results.check();
    }

    /// Takes what the search of the folder has found since the last
    /// time, waiting up to `wait` for the first of it. Returns whether
    /// anything came in.
    pub fn results_take(&mut self, wait: Duration) -> bool {
        let results = &mut self.results;
        let mut wait = wait;
        let mut taken = 0;
        while taken < results.take_most
            && let Some(hunt) = &mut results.hunt
            && let Some(msg) = hunt.next(wait)
        {
            match msg {
                Msg::File(found) => results.add(found),
                Msg::Tally(counts) => results.counts = counts,
                Msg::Done(counts) => {
                    results.counts = counts;
                    results.hunt = None;
                }
            }
            wait = Duration::ZERO;
            taken += 1;
        }
        if taken > 0 {
            self.dirty = true;
        }
        taken > 0
    }

    // ---- geometry ---------------------------------------------------------

    /// How high the panel is, when it is on show and has all the room
    /// it wants: its two top rows, the line under them, and the rows.
    pub(super) fn results_height(&self, body: i32) -> i32 {
        let lh = self.line_h();
        let rows = (body / lh * 2 / 5).clamp(2, RESULTS_ROWS);
        (lh + 8) + (lh + 6) + (1 + rows) * lh
    }

    pub(super) fn results_spots(&self, lay: &Layout) -> ResultsSpots {
        let (cw, lh) = (self.cell_w(), self.line_h());
        let panel = lay.results;
        // The first row, and the second, as far as there is room.
        let first = (lh + 8).min(panel.h);
        let second = (lh + 6).min(panel.h - first);
        let head = Rect::new(panel.x, panel.y, panel.w, first + second);
        // Boxes stand clear of the edges of the row by three pixels.
        let (top, height) = (head.y + 3, (first - 6).max(0));
        let (files_top, files_height) = (head.y + first + 1, (second - 4).max(0));
        let cells = panel.w / cw;
        let wide = cells >= FIND_WIDE_CELLS.0;
        let (case_label, word_label, regex_label) = match wide {
            true => ("Match case", "Whole word", "Regex"),
            false => ("Aa", "Word", ".*"),
        };
        let ignored_label = if wide { "Ignored files" } else { "Ign" };
        let label = match cells {
            _ if cells >= RESULTS_WIDE_CELLS => "Find in folder",
            _ if cells >= FIND_WIDE_CELLS.1 => "Folder",
            _ => "",
        };
        let named = label.len() as i32;
        let field_x = head.x + cw + (named + i32::from(named > 0)) * cw;
        // From the right: the cross, the three options, the count; the
        // box gets what is left.
        let close = Rect::new(head.right() - 3 * cw, head.y, 3 * cw, head.h);
        let boxed = |right: i32, label: &str| {
            let w = (label.len() as i32 + 2) * cw;
            Rect::new(right - w, top, w, height)
        };
        let regex = boxed(close.x, regex_label);
        let word = boxed(regex.x - cw, word_label);
        let case = boxed(word.x - cw, case_label);
        let room = (case.x - field_x) / cw - 2;
        let (most, easy, least) = FIND_FIELD_CELLS;
        let count_cells = if room >= easy + FIND_COUNT_CELLS {
            FIND_COUNT_CELLS
        } else {
            let needed = self.results.count().0.chars().count() as i32;
            needed.min(room - least).max(0)
        };
        let field_cells = (room - count_cells).clamp(least, most);
        let field = Rect::new(field_x, top, field_cells * cw, height);
        // Under them: the files box below the box, its option below the
        // other options, and between them what there is to say.
        let filter = Rect::new(field.x, files_top, field.w, files_height);
        let ignored = {
            let w = (ignored_label.len() as i32 + 2) * cw;
            Rect::new(close.x - w, files_top, w, files_height)
        };
        let summary = Rect::new(
            panel.x,
            head.bottom(),
            panel.w,
            lh.min(panel.bottom() - head.bottom()),
        );
        let list = Rect::new(
            panel.x,
            summary.bottom(),
            panel.w,
            panel.bottom() - summary.bottom(),
        );
        let bar_w = (10 + 4 * self.scale).min(list.w);
        let fits = self.results.rows.len() <= (list.h / lh) as usize;
        let bar = (!fits).then(|| Rect::new(list.right() - bar_w, list.y, bar_w, list.h));
        ResultsSpots {
            head,
            field,
            label,
            count_x: field.right() + cw,
            count_end: case.x - cw,
            case,
            word,
            regex,
            case_label,
            word_label,
            regex_label,
            close,
            filter,
            filter_label: if named > 0 { "Files" } else { "" },
            note_x: filter.right() + cw,
            note_end: ignored.x - cw,
            ignored,
            ignored_label,
            summary,
            list,
            bar,
        }
    }

    /// How many whole rows of results fit in the panel.
    fn results_fit(&self) -> usize {
        let list = self.results_spots(&self.layout()).list;
        (list.h / self.line_h()) as usize
    }

    /// Keeps the first row shown in range, as after the panel changed
    /// its size or rows went.
    pub(super) fn clamp_results(&mut self) {
        let fit = self.results_fit();
        let results = &mut self.results;
        results.top = results.top.min(results.rows.len().saturating_sub(fit));
    }

    /// Moves the rows by the least that shows the one that is picked.
    fn reveal_picked(&mut self) {
        let fit = self.results_fit().max(1);
        let results = &mut self.results;
        if let Some(picked) = results.picked {
            results.top = results.top.clamp((picked + 1).saturating_sub(fit), picked);
        }
        self.clamp_results();
    }

    /// The row of results at a pixel.
    fn results_row_at(&self, x: i32, y: i32) -> Option<usize> {
        if !self.results.shown {
            return None;
        }
        let spots = self.results_spots(&self.layout());
        let on_bar = spots.bar.is_some_and(|bar| bar.contains(x, y));
        if !spots.list.contains(x, y) || on_bar {
            return None;
        }
        let index = self.results.top + ((y - spots.list.y) / self.line_h()) as usize;
        (index < self.results.rows.len()).then_some(index)
    }

    /// Where to click on a part of the results panel, for scripts:
    /// `text`, `files`, `case`, `word`, `regex`, `ignored`, `close`, or
    /// a number for that row of the rows in view, counted from 1.
    pub fn results_pixel(&self, part: &str) -> Option<(i32, i32)> {
        if !self.results.shown {
            return None;
        }
        let spots = self.results_spots(&self.layout());
        let rect = match part {
            "text" => spots.field,
            "files" => spots.filter,
            "ignored" => spots.ignored,
            "case" => spots.case,
            "word" => spots.word,
            "regex" => spots.regex,
            "close" => spots.close,
            number => {
                let row = number.parse::<usize>().ok()?.checked_sub(1)?;
                let lh = self.line_h();
                let in_view = row < (spots.list.h / lh) as usize
                    && self.results.top + row < self.results.rows.len();
                let y = spots.list.y + row as i32 * lh + lh / 2;
                return in_view.then_some((spots.list.x + 4 * self.cell_w(), y));
            }
        };
        (rect.w > 0).then_some((rect.x + rect.w / 2, rect.y + rect.h / 2))
    }

    // ---- commands ---------------------------------------------------------

    /// The name of the folder that is searched.
    fn results_folder(&self) -> String {
        match &self.tree {
            Some(tree) => tree.root_name(),
            None => String::new(),
        }
    }

    /// The cursor is at the hit of the row that is picked out, in the
    /// file of that row: where Enter on the row put it.
    fn at_picked_hit(&self) -> bool {
        let results = &self.results;
        let picked = results.picked.and_then(|row| results.rows.get(row));
        let Some(&Row::Line(file, line)) = picked else {
            return false;
        };
        let ed = self.editor();
        ed.cursor().range() == results.files[file].lines[line].hit
            && ed.doc.is_at(&results.files[file].path)
    }

    /// Ctrl+Shift+F: opens the results panel, or goes back to its box,
    /// with all of the box's text picked out so that typing replaces
    /// it. What is selected in the text, if it is within one line, is
    /// what the box asks for. Nothing is searched before Enter.
    pub(super) fn open_results(&mut self) {
        if self.tree.is_none() {
            return self.note("There is no folder to search");
        }
        let ed = self.editor();
        let range = ed.cursor().range();
        // A hit that was gone to is selected too, but is no new question.
        let is_hit = self.at_picked_hit();
        let seed = (!range.is_empty() && range.len() <= FIND_SEED_MOST && !is_hit)
            .then(|| ed.doc.text.slice(range))
            .filter(|text| !text.contains('\n'));
        let in_view = self.cursor_in_view();
        let results = &mut self.results;
        if let Some(text) = seed {
            results.field.text = match results.regex {
                true => regex::escape(&text),
                false => text,
            };
        }
        let was_shown = std::mem::replace(&mut results.shown, true);
        results.focus = true;
        results.in_list = false;
        results.in_files = false;
        results.filter_all = false;
        results.field.caret = results.field.text.len();
        results.all = !results.field.text.is_empty();
        results.check();
        self.find.focus = false;
        self.drag = Drag::None;
        if !was_shown {
            self.bar_resized(in_view);
        }
    }

    /// Esc, or a click on the cross: closes the panel and stops a
    /// search that is going on. What was found is kept, and shown again
    /// when the panel is.
    pub(super) fn close_results(&mut self) {
        let results = &mut self.results;
        results.shown = false;
        results.focus = false;
        results.in_list = false;
        results.in_files = false;
        results.all = false;
        results.filter_all = false;
        if results.hunt.take().is_some() {
            results.halted = true;
        }
        if matches!(self.drag, Drag::ResultsBar { .. }) {
            self.drag = Drag::None;
        }
        self.view_changed();
    }

    /// Enter in a box: searches the folder of the file tree, with what
    /// is below it, for what the box asks for, in the files that the
    /// files box and its option say. A search that is still going on is
    /// stopped for it. The files box is kept for the next run.
    fn results_start(&mut self) {
        let Some(asked) = self.results.asks() else {
            return;
        };
        if let Some(error) = &self.results.error {
            // The panel says so beside the box, where there may not be
            // room for all of it.
            let error = error.clone();
            return self.warn(error);
        }
        let filter = match Filter::read(&asked.files) {
            Ok(filter) => filter,
            Err(error) => return self.warn(format!("The files box cannot be used: {error}")),
        };
        let Some(tree) = &self.tree else {
            return;
        };
        let root = tree.root().to_path_buf();
        // A file that is open in a tab is searched as it is there.
        let open = self
            .tabs
            .iter()
            .filter_map(|ed| Some((ed.doc.real_path()?, ed.doc.text.clone())))
            .collect();
        let scope = Scope {
            ignored: asked.ignored,
            filter,
        };
        let results = &mut self.results;
        results.clear();
        results.hunt = Some(Hunt::start(
            root,
            scope,
            asked.query.clone(),
            open,
            results.limits,
        ));
        let files = asked.files.clone();
        results.asked = Some(asked);
        if files != self.kept_find_files {
            self.kept_find_files = files;
            if let Err(why) = self.keep_settings() {
                self.warn(format!("The files box will not be remembered: {why}"));
            }
        }
    }

    /// After an option changed: a list that was the result of what the
    /// box asks for is made again, for what it asks for now.
    fn results_option(&mut self, was_up_to_date: bool) {
        self.results.check();
        if was_up_to_date {
            self.results.clear();
            self.results.asked = None;
            self.results_start();
        }
    }

    fn results_toggle(&mut self, option: char) {
        let results = &mut self.results;
        let was = results.up_to_date();
        match option {
            'c' => results.case = !results.case,
            'w' => results.word = !results.word,
            'i' => results.ignored = !results.ignored,
            _ => results.regex = !results.regex,
        }
        self.results_option(was);
    }

    /// Text typed into the box, or the files box, whichever has the
    /// keys. Typing while the keys are the list's goes into the box
    /// too, and takes the keys there.
    pub(super) fn results_type(&mut self, text: &str) {
        let results = &mut self.results;
        results.in_list = false;
        let (field, all) = results.typed_into();
        if std::mem::take(all) {
            *field = Field::default();
        }
        field.insert(text);
        results.check();
    }

    /// Tab and Shift+Tab: the keys go round the box, the files box and
    /// the list, if the list has rows.
    fn results_tab(&mut self, forward: bool) {
        let results = &mut self.results;
        let at = match (results.in_list, results.in_files) {
            (true, _) => 2,
            (false, true) => 1,
            (false, false) => 0,
        };
        let stops = if results.rows.is_empty() { 2 } else { 3 };
        let to = match forward {
            true => (at + 1) % stops,
            false => (at + stops - 1) % stops,
        };
        results.all = false;
        results.filter_all = false;
        match to {
            2 => self.results_to_list(),
            to => {
                results.in_list = false;
                results.in_files = to == 1;
            }
        }
    }

    /// Ctrl+V in the box: the first line of the clipboard.
    fn results_paste(&mut self) {
        let text = self.clipboard.get().unwrap_or_else(|| self.copied.clone());
        let line = Field::one_line(&text);
        if !line.is_empty() {
            self.results_type(&line);
        }
    }

    /// Enter or a click on row `index`. A line with a hit is opened: the
    /// file in its tab, or in a new one, with the hit selected and in
    /// view; `to_text` gives the keys to the text as well. A file's row
    /// folds its lines away or brings them back.
    fn results_go(&mut self, index: usize, to_text: bool) {
        let results = &mut self.results;
        match results.rows.get(index).copied() {
            Some(Row::File(file)) => {
                results.picked = Some(index);
                results.fold(file, !results.folded[file]);
                self.clamp_results();
            }
            Some(Row::Line(file, line)) => {
                results.picked = Some(index);
                let path = results.files[file].path.clone();
                let line = results.files[file].lines[line].clone();
                self.open_file(&path);
                if !self.editor().doc.is_at(&path) {
                    // It could not be opened; the status line says why.
                    return;
                }
                self.find.wanted = None;
                let ed = self.editor_mut();
                if line.still_in(&ed.doc.text) {
                    ed.show(line.hit.clone());
                } else {
                    // The text is not what was searched: the line with
                    // that number, as near as there is one.
                    let text = &ed.doc.text;
                    let at = text.line_to_byte(line.number.min(text.line_count() - 1));
                    ed.show(at..at);
                    let name = ed.doc.name();
                    self.note(format!("{name} has changed since it was searched"));
                }
                if to_text {
                    self.results.focus = false;
                }
            }
            Some(Row::More(_)) | None => {}
        }
    }

    /// F4 and Shift+F4: opens the next line with a hit after the row
    /// that is picked out, or the one before it, going round at the
    /// ends of the list. The keys stay where they are.
    fn results_step(&mut self, forward: bool) {
        let rows = &self.results.rows;
        let count = rows.len();
        let is_line = |index: &usize| matches!(rows[*index], Row::Line(..));
        let next = match (self.results.picked, forward) {
            (Some(picked), true) => (1..=count).map(|by| (picked + by) % count).find(is_line),
            (Some(picked), false) => (1..=count)
                .map(|by| (picked + count - by) % count)
                .find(is_line),
            (None, true) => (0..count).find(is_line),
            (None, false) => (0..count).rev().find(is_line),
        };
        match next {
            Some(index) => {
                self.results_go(index, false);
                self.reveal_picked();
            }
            None => self.note("No results to go to"),
        }
    }

    /// A key that moves through the list.
    fn results_move(&mut self, key: Key) {
        let fit = self.results_fit().max(1);
        let results = &mut self.results;
        let last = results.rows.len().saturating_sub(1);
        let Some(picked) = results.picked else {
            results.picked = (!results.rows.is_empty()).then_some(0);
            return self.reveal_picked();
        };
        let to = match key {
            // Up from the first row is back into the box.
            Key::Up if picked == 0 => {
                results.in_list = false;
                return;
            }
            Key::Up => picked - 1,
            Key::Down => picked + 1,
            Key::PageUp => picked.saturating_sub(fit),
            Key::PageDown => picked + fit,
            Key::Home => 0,
            Key::End => last,
            // Left folds a file's lines away, and from a line goes to
            // its file; Right brings them back.
            Key::Left | Key::Right => match results.rows[picked] {
                Row::File(file) => {
                    results.fold(file, key == Key::Left);
                    picked
                }
                Row::Line(file, _) | Row::More(file) if key == Key::Left => results
                    .rows
                    .iter()
                    .position(|&row| row == Row::File(file))
                    .unwrap_or(picked),
                _ => picked,
            },
            _ => picked,
        };
        results.picked = Some(to.min(last));
        self.reveal_picked();
    }

    /// The keys go to the list, if it has rows: to the row that is
    /// picked out, or the first.
    fn results_to_list(&mut self) {
        let results = &mut self.results;
        if results.rows.is_empty() {
            return;
        }
        results.in_list = true;
        results.in_files = false;
        results.all = false;
        results.filter_all = false;
        results.picked = results.picked.or(Some(0));
        self.reveal_picked();
    }

    /// A key pressed while the results panel is open. Returns whether
    /// the panel took it; if not, it is a key like any other.
    pub(super) fn results_key(&mut self, key: Key, mods: Mods) -> bool {
        if !self.results.shown {
            return false;
        }
        let (ctrl, shift, alt) = (mods.ctrl, mods.shift, mods.alt);
        let in_list = self.results.in_list;
        match key {
            // These work wherever the keyboard is. Esc closes the find
            // bar first, if the keys are not the panel's.
            Key::F(4) => self.results_step(!shift),
            Key::Escape if self.results.focus || !self.find.shown => self.close_results(),
            _ if !self.results.focus => return false,
            // From here on the keyboard is the panel's.
            Key::Char(option @ ('c' | 'w' | 'r' | 'i')) if alt && !ctrl => {
                self.results_toggle(option)
            }
            _ if alt => {}
            // What works on the window and its tabs is not the panel's
            // to take.
            Key::Char(
                's' | 'w' | 'q' | 'n' | 'b' | 't' | 'f' | 'h' | 'p' | 'g' | '=' | '+' | '-' | '0'
                | '\\',
            )
            | Key::Tab
                if ctrl =>
            {
                return false;
            }
            // Between the boxes and the list.
            Key::Tab => self.results_tab(!shift),
            Key::Enter if in_list => {
                if let Some(picked) = self.results.picked {
                    self.results_go(picked, true);
                }
            }
            Key::Up
            | Key::Down
            | Key::PageUp
            | Key::PageDown
            | Key::Home
            | Key::End
            | Key::Left
            | Key::Right
                if in_list && !ctrl =>
            {
                self.results_move(key)
            }
            _ if in_list => {}
            Key::Enter => self.results_start(),
            Key::Down if !ctrl => self.results_to_list(),
            Key::Char('a') if ctrl && !shift => {
                let (field, all) = self.results.typed_into();
                *all = !field.text.is_empty();
            }
            Key::Char('v') if ctrl && !shift => self.results_paste(),
            Key::Insert if shift && !ctrl => self.results_paste(),
            Key::Left | Key::Right | Key::Home | Key::End if !ctrl => {
                let (field, all) = self.results.typed_into();
                if std::mem::take(all) {
                    // Out of all the text, to one end of it.
                    let to_start = matches!(key, Key::Left | Key::Home);
                    field.caret = if to_start { 0 } else { field.text.len() };
                } else {
                    field.key(key);
                }
            }
            Key::Backspace | Key::Delete if !ctrl => {
                let results = &mut self.results;
                let (field, all) = results.typed_into();
                if std::mem::take(all) {
                    *field = Field::default();
                } else {
                    field.key(key);
                }
                results.check();
            }
            // Nothing else reaches the text while the panel has the keys.
            _ => {}
        }
        true
    }

    /// A click in the results panel: on an option or the cross, into
    /// the box, on the scroll bar, or on a row, which opens it.
    pub(super) fn results_click(&mut self, x: i32, y: i32, clicks: u8) {
        let spots = self.results_spots(&self.layout());
        if spots.close.contains(x, y) {
            return self.close_results();
        }
        // The second click of a double click on a row is not a click of
        // its own: a file's lines would fold away and come back, and a
        // line that was opened would lose the keys to the panel again.
        let row = self.results_row_at(x, y);
        let again = clicks > 1 && row.is_some() && self.results.clicked == row;
        self.results.clicked = row;
        if again {
            return;
        }
        self.results.focus = true;
        self.find.focus = false;
        if spots.case.contains(x, y) {
            self.results_toggle('c');
        } else if spots.word.contains(x, y) {
            self.results_toggle('w');
        } else if spots.regex.contains(x, y) {
            self.results_toggle('r');
        } else if spots.ignored.contains(x, y) {
            self.results_toggle('i');
        } else if spots.field.contains(x, y) || spots.filter.contains(x, y) {
            let in_files = spots.filter.contains(x, y);
            let boxed = if in_files { spots.filter } else { spots.field };
            let results = &self.results;
            let typed = if in_files {
                &results.filter
            } else {
                &results.field
            };
            // The nearest gap between two characters.
            let shift = self.field_shift(typed, boxed) as i32;
            let cell = (x - boxed.x).max(0) / self.cell_w() + shift;
            let results = &mut self.results;
            results.in_list = false;
            results.in_files = in_files;
            results.all = false;
            results.filter_all = false;
            let (field, all) = results.typed_into();
            let chars = field.text.char_indices().map(|(at, _)| at);
            field.caret = chars
                .chain([field.text.len()])
                .nth(cell as usize)
                .unwrap_or(field.text.len());
            // A double click picks out all of it.
            *all = clicks >= 2 && !field.text.is_empty();
        } else if let Some(bar) = spots.bar.filter(|bar| bar.contains(x, y)) {
            let fit = self.results_fit();
            let results = &mut self.results;
            let (off, len) = thumb(bar.h, fit, results.rows.len(), results.top);
            let at = y - bar.y;
            if at >= off && at < off + len {
                self.drag = Drag::ResultsBar { grab: at - off };
            } else {
                let page = fit.max(1);
                results.top = match at < off {
                    true => results.top.saturating_sub(page),
                    false => results.top + page,
                };
                self.clamp_results();
            }
        } else if let Some(index) = row {
            self.results.in_list = true;
            self.results.all = false;
            self.results_go(index, true);
        }
    }

    /// The wheel over the panel moves its rows.
    pub(super) fn results_wheel(&mut self, dy: i32) {
        let top = self.results.top as i64 - (dy * WHEEL_LINES) as i64;
        self.results.top = top.max(0) as usize;
        self.clamp_results();
    }

    /// The thumb of the panel's scroll bar, held `grab` pixels from its
    /// start, follows the mouse to `y`.
    pub(super) fn results_drag(&mut self, grab: i32, y: i32) {
        let fit = self.results_fit();
        if let Some(bar) = self.results_spots(&self.layout()).bar {
            let rows = self.results.rows.len();
            self.results.top = thumb_to_pos(bar.h, fit, rows, y - bar.y - grab);
        }
    }

    // ---- for scripts ------------------------------------------------------

    /// The results panel in words, for scripts: what the box asks for
    /// and what stands beside it, the options, and where the keys go;
    /// what the files box says, what stands beside that, and its
    /// option; then the line under the boxes, and the rows in view: `v` before a
    /// file whose lines are listed and `>` before one whose lines are
    /// folded away, each line with its number and `[` `]` around its
    /// hits, and `->` before the row that is picked out.
    pub fn results_lines(&self) -> Vec<String> {
        let results = &self.results;
        if !results.shown {
            return vec!["the results panel is closed".to_string()];
        }
        let (count, _) = results.count();
        let on = |on: bool| if on { "on" } else { "off" };
        let mut lines = vec![format!(
            "Find in folder {:?}: {}  |  match case {}, whole word {}, regex {}  |  keys go to the {}",
            results.field.text,
            if count.is_empty() {
                "nothing asked for"
            } else {
                &count
            },
            on(results.case),
            on(results.word),
            on(results.regex),
            match (results.focus, results.in_list, results.in_files) {
                (true, true, _) => "list",
                (true, false, true) => "files box",
                (true, false, false) => "box",
                (false, ..) => "text",
            },
        )];
        let (note, _) = results.files_note();
        lines.push(format!(
            "  Files {:?}{}{note}  |  ignored files {}",
            results.filter.text,
            if note.is_empty() { "" } else { ": " },
            on(results.ignored),
        ));
        lines.push(format!("  {}", results.summary(&self.results_folder())));
        let end = (results.top + self.results_fit()).min(results.rows.len());
        if results.top > 0 {
            lines.push(format!("  ({} rows above)", grouped(results.top as u64)));
        }
        for (index, row) in results.rows.iter().enumerate().take(end).skip(results.top) {
            let body = match *row {
                Row::File(file) => format!(
                    "{} {} {}",
                    if results.folded[file] { '>' } else { 'v' },
                    results.files[file].name,
                    results.file_count(file)
                ),
                Row::Line(file, line) => {
                    let line = &results.files[file].lines[line];
                    let mut shown = line.shown.clone();
                    // Last first, so the places of the earlier marks
                    // stay right.
                    for mark in line.marks.iter().rev() {
                        shown.insert(mark.end, ']');
                        shown.insert(mark.start, '[');
                    }
                    format!(
                        "  {:>width$}: {}{shown}{}",
                        line.number + 1,
                        if line.cut_front { "..." } else { "" },
                        if line.cut_end { "..." } else { "" },
                        width = results.digits(file),
                    )
                }
                Row::More(file) => format!("  {}", results.more_words(file)),
            };
            let pick = if results.picked == Some(index) {
                "->"
            } else {
                "  "
            };
            lines.push(format!("{pick}{body}"));
        }
        if end < results.rows.len() {
            let below = results.rows.len() - end;
            lines.push(format!("  ({} rows below)", grouped(below as u64)));
        }
        lines
    }

    // ---- drawing ----------------------------------------------------------

    /// What `draw_results` needs that only the whole window knows.
    pub(super) fn results_view(&self, lay: &Layout) -> ResultsView {
        let spots = self.results_spots(lay);
        let (count, count_alarm) = self.results.count();
        let (note, note_alarm) = self.results.files_note();
        ResultsView {
            shift: self.field_shift(&self.results.field, spots.field) as i32,
            filter_shift: self.field_shift(&self.results.filter, spots.filter) as i32,
            note,
            note_alarm,
            summary: self.results.summary(&self.results_folder()),
            hover: self.results_row_at(self.mouse.0, self.mouse.1),
            held: matches!(self.drag, Drag::ResultsBar { .. }),
            has_keys: self.results.shown
                && self.results.focus
                && self.prompt.is_none()
                && !self.opener.shown,
            count,
            count_alarm,
            spots,
        }
    }
}

/// The results panel as it is to be drawn.
pub(super) struct ResultsView {
    spots: ResultsSpots,
    /// How many characters of the box's text are out of it on the left.
    shift: i32,
    count: String,
    count_alarm: bool,
    /// The same for the files box, and what stands beside it.
    filter_shift: i32,
    note: String,
    note_alarm: bool,
    summary: String,
    /// The row under the mouse.
    hover: Option<usize>,
    /// The thumb of the scroll bar is held.
    held: bool,
    /// The keyboard is the panel's.
    pub(super) has_keys: bool,
}

/// What everything in the window is drawn with.
pub(super) struct Pen<'a> {
    pub(super) canvas: &'a mut Canvas,
    pub(super) font: &'a Font,
    pub(super) theme: &'a Theme,
    pub(super) scale: i32,
    pub(super) mouse: (i32, i32),
    pub(super) caret_on: bool,
}

/// Draws the results panel: its top row as the find bar's, the line
/// that sums up what was found, and the rows in view.
pub(super) fn draw_results(pen: Pen, results: &Results, view: &ResultsView) {
    let Pen {
        canvas,
        font,
        theme,
        scale,
        mouse,
        caret_on,
    } = pen;
    let (cw, lh) = (CELL_W * scale, CELL_H * scale);
    let spots = &view.spots;
    let head = spots.head;
    let panel = Rect::new(head.x, head.y, head.w, spots.list.bottom() - head.y);
    let text_y = |boxed: Rect| boxed.y + (boxed.h - lh) / 2;
    let inside = |rect: Rect| Rect::new(rect.x + 1, rect.y + 1, rect.w - 2, rect.h - 2);
    let cells = |text: &str| text.chars().count() as i32;

    // The top row.
    canvas.fill(head, theme.status_bg);
    canvas.fill(Rect::new(head.x, head.y, head.w, 1), theme.status_edge);
    canvas.set_clip(head);
    let first_y = text_y(spots.field);
    draw_text(
        canvas,
        font,
        scale,
        head.x + cw,
        first_y,
        spots.label,
        theme.status_fg,
    );
    let second_y = text_y(spots.filter);
    draw_text(
        canvas,
        font,
        scale,
        head.x + cw,
        second_y,
        spots.filter_label,
        theme.status_fg,
    );
    let typing = view.has_keys && !results.in_list;
    // The two boxes, each with what stands beside it.
    for (boxed, field, all, shift, in_box, said, said_x, said_end, alarm, calm) in [
        (
            spots.field,
            &results.field,
            results.all,
            view.shift,
            typing && !results.in_files,
            &view.count,
            spots.count_x,
            spots.count_end,
            view.count_alarm,
            theme.status_fg,
        ),
        (
            spots.filter,
            &results.filter,
            results.filter_all,
            view.filter_shift,
            typing && results.in_files,
            &view.note,
            spots.note_x,
            spots.note_end,
            view.note_alarm,
            theme.gutter_fg,
        ),
    ] {
        let y = text_y(boxed);
        let edge = if in_box {
            theme.tab_accent
        } else {
            theme.tab_edge
        };
        canvas.fill(boxed, edge);
        canvas.fill(inside(boxed), theme.bg);
        canvas.set_clip(inside(boxed).intersect(head));
        let x = boxed.x + cw / 2 - shift * cw;
        if all && in_box {
            let all = Rect::new(x, y, cells(&field.text) * cw, lh);
            canvas.fill(all, theme.selection);
        }
        draw_text(canvas, font, scale, x, y, &field.text, theme.fg);
        if in_box && caret_on {
            let before = cells(&field.text[..field.caret]);
            canvas.fill(
                Rect::new(x + before * cw - 1, y, scale + 1, lh),
                theme.caret,
            );
        }
        let said_w = said_end - said_x;
        canvas.set_clip(Rect::new(said_x, boxed.y, said_w, boxed.h).intersect(head));
        let color = if alarm { theme.status_alarm } else { calm };
        draw_text(
            canvas,
            font,
            scale,
            said_x,
            y,
            &cut_to(said, (said_w / cw).max(0) as usize),
            color,
        );
        canvas.set_clip(head);
    }
    for (rect, label, on) in [
        (spots.case, spots.case_label, results.case),
        (spots.word, spots.word_label, results.word),
        (spots.regex, spots.regex_label, results.regex),
        (spots.ignored, spots.ignored_label, results.ignored),
    ] {
        let (edge, ground, color) = if on {
            (theme.tab_accent, theme.find_on, theme.fg)
        } else {
            (theme.tab_edge, theme.status_bg, theme.tab_fg)
        };
        canvas.fill(rect, edge);
        canvas.fill(inside(rect), ground);
        draw_text(canvas, font, scale, rect.x + cw, text_y(rect), label, color);
    }
    let cross = spots.close;
    if cross.contains(mouse.0, mouse.1) {
        canvas.fill(
            Rect::new(cross.x + cw / 2, spots.field.y, 2 * cw, spots.field.h),
            theme.tab_hover,
        );
    }
    canvas.glyph(
        font.glyph('x'),
        cross.x + cw,
        first_y - scale,
        scale,
        theme.tab_fg,
    );

    // The line that sums up, and the rows.
    let below = Rect::new(
        panel.x,
        head.bottom(),
        panel.w,
        panel.bottom() - head.bottom(),
    );
    canvas.set_clip(below);
    canvas.fill(below, theme.tree_bg);
    canvas.set_clip(Rect::new(
        spots.summary.x,
        spots.summary.y,
        spots.summary.w - cw / 2,
        spots.summary.h,
    ));
    let room = (spots.summary.w / cw - 2).max(0) as usize;
    draw_text(
        canvas,
        font,
        scale,
        spots.summary.x + cw,
        spots.summary.y,
        &cut_to(&view.summary, room),
        theme.gutter_fg,
    );
    let list = spots.list;
    let bar_w = spots.bar.map_or(0, |bar| bar.w);
    canvas.set_clip(Rect::new(list.x, list.y, list.w - bar_w, list.h));
    let fit = (list.h / lh) as usize;
    let rows = results.rows.iter().enumerate().skip(results.top);
    for (index, row) in rows.take(fit + 1) {
        let y = list.y + (index - results.top) as i32 * lh;
        let whole = Rect::new(list.x, y, list.w, lh);
        let is_picked = results.picked == Some(index);
        if is_picked {
            canvas.fill(whole, theme.tree_active);
            if view.has_keys && results.in_list {
                // The keys are the list's: Enter opens this row.
                canvas.fill(Rect::new(list.x, y, 2 * scale, lh), theme.tab_accent);
            }
        } else if view.hover == Some(index) && !matches!(row, Row::More(_)) {
            canvas.fill(whole, theme.tree_hover);
        }
        let x = list.x + cw / 2;
        match *row {
            Row::File(file) => {
                draw_triangle(canvas, x, y, scale, !results.folded[file], theme.tab_fg);
                let name = &results.files[file].name;
                let after = draw_text(canvas, font, scale, x + 2 * cw, y, name, theme.fg);
                let count = results.file_count(file);
                draw_text(canvas, font, scale, after + cw, y, &count, theme.gutter_fg);
            }
            Row::Line(file, line) => {
                let line = &results.files[file].lines[line];
                let number = format!("{:>width$}", line.number + 1, width = results.digits(file));
                let mut x = draw_text(canvas, font, scale, x + 3 * cw, y, &number, theme.gutter_fg);
                x += 2 * cw;
                if line.cut_front {
                    x = draw_text(canvas, font, scale, x, y, "...", theme.gutter_fg);
                }
                // The marks come in order, as the text does. A hit
                // without text is a thin line before the character it
                // is at, drawn on top of the text.
                let mut marks = line.marks.iter().cloned().peekable();
                let mut thin = Vec::new();
                for (at, ch) in line.shown.char_indices().chain([(line.shown.len(), ' ')]) {
                    while let Some(mark) = marks.peek().cloned().filter(|mark| mark.start <= at) {
                        if mark.is_empty() {
                            thin.push(x);
                        } else if at < mark.end {
                            canvas.fill(Rect::new(x, y, cw, lh), theme.find_hit);
                            break;
                        }
                        marks.next();
                    }
                    if at == line.shown.len() {
                        break;
                    }
                    if ch != ' ' && ch != '\t' {
                        canvas.glyph(font.glyph(ch), x, y, scale, theme.fg);
                    }
                    x += cw;
                    if x >= list.right() {
                        break;
                    }
                }
                for x in thin {
                    canvas.fill(Rect::new(x - 1, y, scale + 1, lh), theme.find_current_edge);
                }
                if line.cut_end {
                    draw_text(canvas, font, scale, x, y, "...", theme.gutter_fg);
                }
            }
            Row::More(file) => {
                let words = results.more_words(file);
                draw_text(canvas, font, scale, x + 3 * cw, y, &words, theme.gutter_fg);
            }
        }
    }
    canvas.set_clip(below);
    if let Some(bar) = spots.bar {
        canvas.fill(bar, theme.bar_track);
        let (off, len) = thumb(bar.h, fit, results.rows.len(), results.top);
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
    use crate::settings::Settings;
    use crate::theme::Which;
    use crate::tree::tests::make;
    use std::fs;
    use std::os::unix::fs::PermissionsExt;

    const CTRL: Mods = Mods::CTRL;
    const SHIFT: Mods = Mods::SHIFT;
    const NONE: Mods = Mods::NONE;
    const ALT: Mods = Mods {
        alt: true,
        ..Mods::NONE
    };
    const CTRL_SHIFT: Mods = Mods {
        shift: true,
        ..Mods::CTRL
    };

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

    fn click(app: &mut App, part: &str, clicks: u8) {
        let (x, y) = app.results_pixel(part).expect("that part is in view");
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

    /// Lets a search of the folder come to its end.
    fn finish(app: &mut App) {
        while app.folder_searching() {
            app.results_take(Duration::from_millis(50));
        }
        app.handle(Event::Tick);
    }

    /// Ctrl+Shift+F, `text` typed into the box, Enter, and the search
    /// left to finish.
    fn search(app: &mut App, text: &str) {
        key(app, Key::Char('f'), CTRL_SHIFT);
        typed(app, text);
        key(app, Key::Enter, NONE);
        finish(app);
    }

    /// The panel as scripts print it: its first line cut down to what
    /// stands beside the box and where the keys go, then the rest,
    /// without the line of the files box.
    fn panel(app: &App) -> Vec<String> {
        let mut lines = app.results_lines();
        let parts: Vec<&str> = lines[0].split("  |  ").collect();
        if let [asked, _, keys] = parts[..] {
            lines[0] = format!("{asked}  |  {keys}");
        }
        if lines.len() > 1 {
            assert!(lines[1].starts_with("  Files "), "{}", lines[1]);
            lines.remove(1);
        }
        lines
    }

    /// The line of the files box, as scripts print it.
    fn files_line(app: &App) -> String {
        app.results_lines()[1].trim_start().to_string()
    }

    fn selected(app: &App) -> String {
        let ed = app.editor();
        ed.doc.text.slice(ed.cursor().range())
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

    const FILES: [(&str, &str); 5] = [
        (
            "notes.txt",
            "a total of three\nnothing here\n\tthe Total, and the total again\n",
        ),
        ("src/main.rs", "fn main() {\n    let total = 1;\n}\n"),
        ("src/lib/sum.rs", "// totals\nfn sum() -> u64 {\n    0\n}\n"),
        ("README.md", "# No such word\n"),
        ("empty.txt", ""),
    ];

    #[test]
    fn ctrl_shift_f_opens_a_panel_and_enter_searches_every_file_below_the_folder() {
        let dir = TestDir::new("results-search");
        let mut app = app_in(&dir, &FILES);
        assert_eq!(app.results_lines(), ["the results panel is closed"]);
        let text_before = app.layout().text;
        key(&mut app, Key::Char('f'), CTRL_SHIFT);
        // The panel is above the status line, beside the file tree, and
        // takes its height off the text.
        let lay = app.layout();
        assert_eq!(lay.results, Rect::new(224, 196, 416, 206));
        assert_eq!(lay.text.bottom() + lay.hbar.h, lay.results.y);
        assert_eq!(lay.text.h, text_before.h - 206);
        assert_eq!(lay.results.bottom(), lay.status.y);
        assert_eq!(
            panel(&app),
            [
                "Find in folder \"\": nothing asked for  |  keys go to the box",
                "  Enter looks in the files under test-results-search that git does not ignore",
            ]
        );
        // What is typed goes into the box, not into the text, and
        // nothing is searched before Enter.
        typed(&mut app, "total");
        assert_eq!(app.editor().doc.text.len(), 0);
        assert!(!app.folder_searching());
        assert_eq!(
            panel(&app)[0],
            "Find in folder \"total\": Enter searches  |  keys go to the box"
        );
        key(&mut app, Key::Enter, NONE);
        assert!(app.folder_searching());
        finish(&mut app);
        assert_eq!(
            panel(&app),
            [
                "Find in folder \"total\": 5 results  |  keys go to the box",
                "  5 results in 3 of 5 files",
                "  v src/lib/sum.rs (1)",
                "    1: // [total]s",
                "  v src/main.rs (1)",
                "    2: let [total] = 1;",
                "  v notes.txt (3)",
                "    1: a [total] of three",
                "    3: the [Total], and the [total] again",
            ]
        );
        assert_eq!(app.tab_line(), "[untitled]");

        // In the picture: the hits are marked, each on its line.
        app.render();
        let spots = app.results_spots(&app.layout());
        let row = |n: i32| Rect::new(spots.list.x, spots.list.y + n * 16, spots.list.w, 16);
        let marked = |app: &App, n: i32| count_color(app, row(n), app.theme.find_hit);
        assert_eq!(marked(&app, 0), 0);
        assert!(marked(&app, 1) > 0);
        assert!(
            marked(&app, 6) > marked(&app, 5),
            "two hits on the last line"
        );
        assert_eq!(marked(&app, 7), 0);
        // The caret is in the box, and none is in the text.
        assert!(count_color(&app, spots.field, app.theme.caret) > 0);
        assert_eq!(count_color(&app, app.layout().text, app.theme.caret), 0);

        // What is nowhere is said to be nowhere, as a warning.
        key(&mut app, Key::Char('a'), CTRL);
        typed(&mut app, "zebra");
        key(&mut app, Key::Enter, NONE);
        finish(&mut app);
        assert_eq!(
            panel(&app),
            [
                "Find in folder \"zebra\": No results  |  keys go to the box",
                "  no results in 5 files",
            ]
        );
        assert!(app.results.count().1);
        // Enter on an empty box searches nothing and keeps what is there.
        key(&mut app, Key::Backspace, NONE);
        key(&mut app, Key::Backspace, NONE);
        key(&mut app, Key::Char('a'), CTRL);
        key(&mut app, Key::Delete, NONE);
        key(&mut app, Key::Enter, NONE);
        assert!(!app.folder_searching());
        assert_eq!(
            panel(&app),
            [
                "Find in folder \"\": nothing asked for  |  keys go to the box",
                "  For \"zebra\": no results in 5 files",
            ]
        );
    }

    #[test]
    fn enter_or_a_click_on_a_line_opens_the_file_in_a_tab_at_the_hit() {
        let dir = TestDir::new("results-open");
        let mut app = app_in(&dir, &FILES);
        search(&mut app, "total");
        // Down goes from the box into the list; Enter opens the line.
        key(&mut app, Key::Down, NONE);
        key(&mut app, Key::Down, NONE);
        assert_eq!(
            panel(&app)[0],
            "Find in folder \"total\": 5 results  |  keys go to the list"
        );
        assert_eq!(panel(&app)[3], "->  1: // [total]s");
        key(&mut app, Key::Enter, NONE);
        // The empty tab the window started with gives way to the file.
        assert_eq!(app.tab_line(), "[sum.rs]");
        assert_eq!(selected(&app), "total");
        assert_eq!(app.editor().line_col(app.editor().cursor().start()), (0, 3));
        // The keys are the text's now: what is typed replaces the hit.
        assert_eq!(
            panel(&app)[0],
            "Find in folder \"total\": 5 results  |  keys go to the text"
        );
        typed(&mut app, "sum");
        assert_eq!(app.editor().doc.text.slice(0..7), "// sums");
        key(&mut app, Key::Char('z'), CTRL);

        // A click on a line opens it too: a second tab.
        click(&mut app, "7", 1);
        assert_eq!(app.tab_line(), "sum.rs  [notes.txt]");
        assert_eq!(selected(&app), "Total");
        assert_eq!(app.editor().line_col(app.editor().cursor().start()), (2, 8));
        assert_eq!(panel(&app)[8], "->  3: the [Total], and the [total] again");
        assert_eq!(
            panel(&app)[0],
            "Find in folder \"total\": 5 results  |  keys go to the text"
        );
        // A file that has a tab is shown in that tab.
        click(&mut app, "2", 1);
        assert_eq!(app.tab_line(), "[sum.rs]  notes.txt");
        click(&mut app, "4", 2);
        assert_eq!(app.tab_line(), "sum.rs  notes.txt  [main.rs]");
        assert_eq!(selected(&app), "total");
        assert_eq!(app.editor().line_col(app.editor().cursor().start()), (1, 8));

        // The row that is picked out, and the one under the mouse, are
        // drawn apart from the others.
        app.handle(Event::MouseMove {
            x: 300,
            y: app.results_pixel("7").unwrap().1,
        });
        app.render();
        let spots = app.results_spots(&app.layout());
        let row = |n: i32| Rect::new(spots.list.x, spots.list.y + n * 16, 8, 16);
        assert_eq!(count_color(&app, row(3), app.theme.tree_active), 8 * 16);
        assert_eq!(count_color(&app, row(6), app.theme.tree_hover), 8 * 16);
        assert_eq!(count_color(&app, row(5), app.theme.tree_bg), 8 * 16);
    }

    #[test]
    fn the_options_are_those_of_the_find_bar_and_a_change_searches_again() {
        let dir = TestDir::new("results-options");
        let mut app = app_in(&dir, &FILES);
        search(&mut app, "total");
        let first = |app: &App| app.results_lines()[0].clone();
        assert_eq!(
            first(&app),
            "Find in folder \"total\": 5 results  |  match case off, whole word off, regex off  |  \
             keys go to the box"
        );
        // Alt+C, or a click on the option: capitals count.
        key(&mut app, Key::Char('c'), ALT);
        assert!(app.folder_searching(), "the list is made again");
        finish(&mut app);
        assert_eq!(
            first(&app),
            "Find in folder \"total\": 4 results  |  match case on, whole word off, regex off  |  \
             keys go to the box"
        );
        assert_eq!(panel(&app)[8], "    3: the Total, and the [total] again");
        click(&mut app, "word", 1);
        finish(&mut app);
        assert_eq!(
            panel(&app),
            [
                "Find in folder \"total\": 3 results  |  keys go to the box",
                "  3 results in 2 of 5 files",
                "  v src/main.rs (1)",
                "    2: let [total] = 1;",
                "  v notes.txt (2)",
                "    1: a [total] of three",
                "    3: the Total, and the [total] again",
            ]
        );
        key(&mut app, Key::Char('w'), ALT);
        click(&mut app, "case", 1);
        finish(&mut app);
        assert_eq!(
            panel(&app)[0],
            "Find in folder \"total\": 5 results  |  keys go to the box"
        );

        // A pattern, with Alt+R or a click on "Regex".
        key(&mut app, Key::Char('a'), CTRL);
        typed(&mut app, r"\bt\w+l\b|fn (\w+)");
        // The box has changed: the options do not search on their own.
        key(&mut app, Key::Char('r'), ALT);
        assert!(!app.folder_searching());
        assert_eq!(
            first(&app),
            "Find in folder \"\\\\bt\\\\w+l\\\\b|fn (\\\\w+)\": Enter searches  |  match case off, \
             whole word off, regex on  |  keys go to the box"
        );
        key(&mut app, Key::Enter, NONE);
        finish(&mut app);
        assert_eq!(
            panel(&app)[1..],
            [
                "  6 results in 3 of 5 files",
                "  v src/lib/sum.rs (1)",
                "    2: [fn sum]() -> u64 {",
                "  v src/main.rs (2)",
                "    1: [fn main]() {",
                "    2: let [total] = 1;",
                "  v notes.txt (3)",
                "    1: a [total] of three",
                "    3: the [Total], and the [total] again",
            ]
        );

        // A pattern that cannot be read says why beside the box, as it
        // is typed, and Enter searches nothing: the list stays.
        key(&mut app, Key::Char('a'), CTRL);
        typed(&mut app, "(total");
        assert_eq!(
            panel(&app)[0],
            "Find in folder \"(total\": ( is not closed  |  keys go to the box"
        );
        assert!(app.results.count().1, "as a warning");
        key(&mut app, Key::Enter, NONE);
        assert!(!app.folder_searching());
        assert!(app.status_line().contains("( is not closed"));
        assert!(app.alarmed());
        assert_eq!(app.results_lines().len(), 11);
        // As text it is looked for like any other.
        click(&mut app, "regex", 1);
        assert!(!app.folder_searching());
        assert_eq!(
            panel(&app)[0],
            "Find in folder \"(total\": Enter searches  |  keys go to the box"
        );
        key(&mut app, Key::Enter, NONE);
        finish(&mut app);
        assert_eq!(panel(&app)[1], "  no results in 5 files");
    }

    #[test]
    fn binary_and_unreadable_files_are_left_out_and_the_panel_says_how_many() {
        let dir = TestDir::new("results-left-out");
        let mut app = app_in(
            &dir,
            &[
                ("a.txt", "the word\n"),
                ("locked.txt", "the word nobody may read\n"),
                (
                    "locked/inside.txt",
                    "the word in a folder nobody may read\n",
                ),
                ("picture.png", "\u{89}PNG\r\n\u{1a}\n\0\0\0\rIHDR the word"),
                ("program", "\u{7f}ELF\0\0\0 the word"),
            ],
        );
        let mode = |name: &str, mode: u32| {
            fs::set_permissions(dir.file(name), fs::Permissions::from_mode(mode)).unwrap();
        };
        mode("locked.txt", 0o000);
        mode("locked", 0o000);
        search(&mut app, "word");
        mode("locked", 0o755);
        assert_eq!(
            panel(&app),
            [
                "Find in folder \"word\": 1 result  |  keys go to the box",
                "  1 result in 1 of 1 file; left out: 2 binary, 1 unreadable, \
                 1 unreadable folder",
                "  v a.txt (1)",
                "    1: the [word]",
            ]
        );
        // A file that is too long to be read is counted as that.
        app.results.limits.bytes = 12;
        key(&mut app, Key::Enter, NONE);
        finish(&mut app);
        assert_eq!(
            panel(&app)[1],
            "  1 result in 1 of 1 file; left out: 4 too big"
        );
    }

    /// A folder of `count` files, each with `lines` lines that have a hit.
    fn many(dir: &TestDir, count: usize, lines: usize) {
        let text: String = (0..lines)
            .map(|n| format!("line {n} has a word\n"))
            .collect();
        for n in 0..count {
            fs::write(dir.file(&format!("file-{n:04}.txt")), &text).unwrap();
        }
    }

    #[test]
    fn a_file_s_lines_fold_away_and_a_long_list_scrolls() {
        let dir = TestDir::new("results-list");
        many(&dir, 6, 4);
        let mut app = app_in(&dir, &[]);
        app.results.limits.lines_a_file = 3;
        search(&mut app, "word");
        // Six files, of each three lines and the remark that there are
        // more: thirty rows, of which nine fit.
        assert_eq!(
            panel(&app),
            [
                "Find in folder \"word\": 24 results  |  keys go to the box",
                "  24 results in 6 of 6 files",
                "  v file-0000.txt (4)",
                "    1: line 0 has a [word]",
                "    2: line 1 has a [word]",
                "    3: line 2 has a [word]",
                "    (only the first 3 lines with hits are listed)",
                "  v file-0001.txt (4)",
                "    1: line 0 has a [word]",
                "    2: line 1 has a [word]",
                "    3: line 2 has a [word]",
                "  (21 rows below)",
            ]
        );
        // Enter or a click on a file folds its lines away; again brings
        // them back. The second click of a double click does nothing.
        click(&mut app, "1", 2);
        assert_eq!(
            panel(&app)[2..5],
            [
                "->> file-0000.txt (4)",
                "  v file-0001.txt (4)",
                "    1: line 0 has a [word]",
            ]
        );
        assert_eq!(
            panel(&app)[0],
            "Find in folder \"word\": 24 results  |  keys go to the list"
        );
        assert_eq!(app.tab_line(), "[untitled]");
        key(&mut app, Key::Enter, NONE);
        assert_eq!(
            panel(&app)[2..4],
            ["->v file-0000.txt (4)", "    1: line 0 has a [word]"]
        );
        // Left folds, and from a line goes to its file; Right unfolds.
        key(&mut app, Key::Down, NONE);
        key(&mut app, Key::Down, NONE);
        assert_eq!(panel(&app)[4], "->  2: line 1 has a [word]");
        key(&mut app, Key::Left, NONE);
        assert_eq!(panel(&app)[2], "->v file-0000.txt (4)");
        key(&mut app, Key::Left, NONE);
        assert_eq!(
            panel(&app)[2..4],
            ["->> file-0000.txt (4)", "  v file-0001.txt (4)"]
        );
        key(&mut app, Key::Right, NONE);
        assert_eq!(
            panel(&app)[2..4],
            ["->v file-0000.txt (4)", "    1: line 0 has a [word]"]
        );
        // The remark is a row that opens nothing.
        key(&mut app, Key::Down, NONE);
        key(&mut app, Key::Down, NONE);
        key(&mut app, Key::Down, NONE);
        key(&mut app, Key::Down, NONE);
        assert_eq!(
            panel(&app)[6],
            "->  (only the first 3 lines with hits are listed)"
        );
        key(&mut app, Key::Enter, NONE);
        assert_eq!(app.tab_line(), "[untitled]");
        assert_eq!(
            panel(&app)[0],
            "Find in folder \"word\": 24 results  |  keys go to the list"
        );

        // The keys move the row that is picked out, and the list with it.
        key(&mut app, Key::PageDown, NONE);
        assert_eq!(
            panel(&app)[2..],
            [
                "  (5 rows above)",
                "  v file-0001.txt (4)",
                "    1: line 0 has a [word]",
                "    2: line 1 has a [word]",
                "    3: line 2 has a [word]",
                "    (only the first 3 lines with hits are listed)",
                "  v file-0002.txt (4)",
                "    1: line 0 has a [word]",
                "    2: line 1 has a [word]",
                "->  3: line 2 has a [word]",
                "  (16 rows below)",
            ]
        );
        key(&mut app, Key::End, NONE);
        assert_eq!(panel(&app)[2], "  (21 rows above)");
        assert_eq!(
            panel(&app).last().unwrap(),
            "->  (only the first 3 lines with hits are listed)"
        );
        key(&mut app, Key::Down, NONE);
        assert_eq!(
            panel(&app).last().unwrap(),
            "->  (only the first 3 lines with hits are listed)"
        );
        key(&mut app, Key::Home, NONE);
        assert_eq!(panel(&app)[2], "->v file-0000.txt (4)");
        // Up from the first row is back into the box. Tab goes round:
        // the files box, the list, the box; and Shift+Tab the other
        // way.
        key(&mut app, Key::Up, NONE);
        let keys = |app: &App| {
            panel(app)[0]
                .rsplit("keys go to the ")
                .next()
                .unwrap()
                .to_string()
        };
        assert_eq!(
            panel(&app)[0],
            "Find in folder \"word\": 24 results  |  keys go to the box"
        );
        let mut round = Vec::new();
        for mods in [NONE, NONE, NONE, SHIFT, SHIFT, SHIFT] {
            key(&mut app, Key::Tab, mods);
            round.push(keys(&app));
        }
        assert_eq!(
            round,
            ["files box", "list", "box", "list", "files box", "box"]
        );

        // The wheel over the panel moves the rows, and stops at the ends.
        let (x, y) = app.results_pixel("4").unwrap();
        app.handle(Event::MouseMove { x, y });
        let wheel = |app: &mut App, dy: i32| {
            app.handle(Event::Wheel {
                dx: 0,
                dy,
                mods: NONE,
            })
        };
        wheel(&mut app, -1);
        assert_eq!(panel(&app)[2], "  (3 rows above)");
        assert_eq!(app.editor().top, 0, "the text stays where it is");
        wheel(&mut app, -20);
        assert_eq!(panel(&app)[2], "  (21 rows above)");
        wheel(&mut app, 30);
        assert_eq!(panel(&app)[2], "->v file-0000.txt (4)");

        // The scroll bar: a click below the thumb goes a page down, and
        // the thumb can be dragged to the end.
        app.render();
        let bar = app
            .results_spots(&app.layout())
            .bar
            .expect("the rows do not all fit");
        let press = |app: &mut App, x: i32, y: i32| {
            app.handle(Event::MouseMove { x, y });
            app.handle(Event::MouseDown {
                x,
                y,
                button: Button::Left,
                clicks: 1,
                mods: NONE,
            });
        };
        let release = |app: &mut App, x: i32, y: i32| {
            app.handle(Event::MouseUp {
                x,
                y,
                button: Button::Left,
            });
        };
        press(&mut app, bar.x + 4, bar.bottom() - 3);
        release(&mut app, bar.x + 4, bar.bottom() - 3);
        assert_eq!(panel(&app)[2], "  (9 rows above)");
        let (off, len) = thumb(bar.h, 9, 30, 9);
        press(&mut app, bar.x + 4, bar.y + off + len / 2);
        app.handle(Event::MouseMove {
            x: bar.x + 4,
            y: bar.bottom() + 50,
        });
        assert_eq!(panel(&app)[2], "  (21 rows above)");
        release(&mut app, bar.x + 4, bar.bottom() + 50);
        // With all files folded the rows fit, and the bar goes.
        let (x, y) = app.results_pixel("1").unwrap();
        app.handle(Event::MouseMove { x, y });
        wheel(&mut app, 30);
        for file in 1..=6 {
            click(&mut app, &file.to_string(), 1);
        }
        app.handle(Event::Tick);
        assert_eq!(app.results.rows.len(), 6);
        assert!(app.results_spots(&app.layout()).bar.is_none());
        assert_eq!(app.results.top, 0);
    }

    #[test]
    fn f4_goes_from_hit_to_hit_and_esc_closes_the_panel_which_keeps_what_it_found() {
        let dir = TestDir::new("results-step");
        let mut app = app_in(&dir, &FILES);
        // Nothing to go to yet.
        key(&mut app, Key::Char('f'), CTRL_SHIFT);
        key(&mut app, Key::F(4), NONE);
        assert!(app.status_line().contains("No results to go to"));
        search(&mut app, "total");
        // F4 opens the first line with a hit, then the next, whatever
        // has the keys; the keys stay where they are.
        key(&mut app, Key::F(4), NONE);
        assert_eq!(app.tab_line(), "[sum.rs]");
        assert_eq!(
            panel(&app)[0],
            "Find in folder \"total\": 5 results  |  keys go to the box"
        );
        key(&mut app, Key::F(4), NONE);
        assert_eq!(app.tab_line(), "sum.rs  [main.rs]");
        assert_eq!(panel(&app)[5], "->  2: let [total] = 1;");
        key(&mut app, Key::F(4), NONE);
        key(&mut app, Key::F(4), NONE);
        assert_eq!(app.tab_line(), "sum.rs  main.rs  [notes.txt]");
        assert_eq!(selected(&app), "Total");
        // Round at the end, and Shift+F4 the other way.
        key(&mut app, Key::F(4), NONE);
        assert_eq!(app.tab_line(), "[sum.rs]  main.rs  notes.txt");
        key(&mut app, Key::F(4), SHIFT);
        assert_eq!(app.tab_line(), "sum.rs  main.rs  [notes.txt]");
        assert_eq!(panel(&app)[8], "->  3: the [Total], and the [total] again");
        // A file whose lines are folded away is passed over.
        click(&mut app, "5", 1);
        assert_eq!(panel(&app)[6..], ["->> notes.txt (3)"]);
        key(&mut app, Key::F(4), SHIFT);
        assert_eq!(app.tab_line(), "sum.rs  [main.rs]  notes.txt");

        // With the keys in the text, F4 still works, and so does typing.
        click(&mut app, "4", 1);
        assert_eq!(
            panel(&app)[0],
            "Find in folder \"total\": 5 results  |  keys go to the text"
        );
        typed(&mut app, "sum");
        assert_eq!(app.editor().doc.text.slice(16..27), "let sum = 1");
        key(&mut app, Key::F(4), SHIFT);
        assert_eq!(app.tab_line(), "[sum.rs]  main.rs *  notes.txt");

        // Esc closes the panel from wherever the keys are, and gives
        // the text its lines back. What was found is kept: Ctrl+Shift+F
        // shows it again, with the box's text picked out.
        let with_panel = app.layout().text.h;
        key(&mut app, Key::Escape, NONE);
        assert_eq!(app.results_lines(), ["the results panel is closed"]);
        assert_eq!(app.layout().text.h, with_panel + 206);
        assert_eq!(app.layout().results.h, 0);
        key(&mut app, Key::F(4), NONE);
        assert_eq!(
            app.tab_line(),
            "[sum.rs]  main.rs *  notes.txt",
            "F4 is the panel's"
        );
        key(&mut app, Key::Char('f'), CTRL_SHIFT);
        assert_eq!(
            panel(&app)[0],
            "Find in folder \"total\": 5 results  |  keys go to the box"
        );
        assert_eq!(panel(&app).len(), 7);
        typed(&mut app, "sum");
        assert_eq!(
            panel(&app)[0],
            "Find in folder \"sum\": Enter searches  |  keys go to the box"
        );
        // The cross closes it too.
        click(&mut app, "close", 1);
        assert_eq!(app.results_lines(), ["the results panel is closed"]);
    }

    #[test]
    fn the_window_goes_on_working_while_the_folder_is_searched() {
        let dir = TestDir::new("results-meanwhile");
        // The window takes a hundred files at a time here, so that a
        // search of four hundred is not over after the first of them.
        many(&dir, 400, 1);
        let mut app = app_in(&dir, &[("zz-last.txt", "the last word\n")]);
        app.results.take_most = 100;
        key(&mut app, Key::Char('f'), CTRL_SHIFT);
        typed(&mut app, "word");
        key(&mut app, Key::Enter, NONE);
        assert!(app.folder_searching());
        assert_eq!(
            panel(&app)[0],
            "Find in folder \"word\": Searching  |  keys go to the box"
        );
        assert_eq!(
            app.wait_ms(),
            Some(RESULTS_POLL_MS),
            "the window looks in on it"
        );
        // Meanwhile the text is typed into, and a tab is made.
        let (x, y) = app.cell_to_pixel(1, 1).unwrap();
        app.handle(Event::MouseDown {
            x,
            y,
            button: Button::Left,
            clicks: 1,
            mods: NONE,
        });
        typed(&mut app, "typed meanwhile");
        key(&mut app, Key::Char('n'), CTRL);
        typed(&mut app, "and more");
        assert_eq!(app.tab_line(), "untitled *  [untitled *]");
        assert_eq!(app.editor().doc.text.to_string(), "and more");
        assert!(app.folder_searching());
        assert_eq!(app.results.files.len(), 0, "nothing was taken yet");
        // What has been found so far is taken at a `Tick`: the list
        // grows while the search goes on, and what is listed can be
        // opened already.
        app.render();
        assert!(app.results_take(Duration::from_secs(60)));
        assert!(app.needs_redraw());
        app.handle(Event::Tick);
        let so_far = app.results.files.len();
        assert!(so_far > 0 && so_far <= 200, "{so_far} files so far");
        assert!(app.folder_searching());
        assert!(panel(&app)[1].starts_with("  Searching: "));
        assert!(panel(&app)[1].ends_with(" so far"));
        click(&mut app, "2", 1);
        assert_eq!(app.tab_line(), "untitled *  untitled *  [file-0000.txt]");
        assert_eq!(selected(&app), "word");
        finish(&mut app);
        assert_eq!(
            panel(&app)[..4],
            [
                "Find in folder \"word\": 401 results  |  keys go to the text",
                "  401 results in 401 of 401 files",
                "  v file-0000.txt (1)",
                "->  1: line 0 has a [word]",
            ]
        );
        assert_eq!(app.wait_ms(), None);
        // Nothing more comes in, and nothing is drawn for nothing.
        app.render();
        app.handle(Event::Tick);
        assert!(!app.needs_redraw());

        // A search that is asked for while another is going on takes
        // its place: the list is that of the new one alone.
        click(&mut app, "text", 2);
        typed(&mut app, "word");
        key(&mut app, Key::Enter, NONE);
        key(&mut app, Key::Char('a'), CTRL);
        typed(&mut app, "last");
        key(&mut app, Key::Enter, NONE);
        finish(&mut app);
        assert_eq!(
            panel(&app),
            [
                "Find in folder \"last\": 1 result  |  keys go to the box",
                "  1 result in 1 of 401 files",
                "  v zz-last.txt (1)",
                "    1: the [last] word",
            ]
        );
        // Esc stops a search that is going on, and the panel says so
        // when it is opened again.
        key(&mut app, Key::Char('a'), CTRL);
        typed(&mut app, "word");
        key(&mut app, Key::Enter, NONE);
        app.handle(Event::Tick);
        key(&mut app, Key::Escape, NONE);
        assert!(!app.folder_searching());
        assert_eq!(app.wait_ms(), None);
        key(&mut app, Key::Char('f'), CTRL_SHIFT);
        let lines = panel(&app);
        assert!(lines[0].contains("+ results"), "{}", lines[0]);
        assert!(
            lines[1].ends_with("; stopped before the end"),
            "{}",
            lines[1]
        );
    }

    #[test]
    fn a_file_that_is_open_is_searched_as_it_is_in_its_tab() {
        let dir = TestDir::new("results-tabs");
        let mut app = app_in(&dir, &FILES);
        app.open_file(&dir.file("src/main.rs"));
        // Typed, and not saved.
        key(&mut app, Key::End, CTRL);
        typed(&mut app, "// the grand total");
        search(&mut app, "grand");
        assert_eq!(
            panel(&app)[1..],
            [
                "  1 result in 1 of 5 files",
                "  v src/main.rs (1)",
                "    4: // the [grand] total",
            ]
        );
        key(&mut app, Key::Down, NONE);
        key(&mut app, Key::Down, NONE);
        key(&mut app, Key::Enter, NONE);
        assert_eq!(app.tab_line(), "[main.rs *]");
        assert_eq!(selected(&app), "grand");

        // A text that was edited after the search: the hit is not where
        // it was, so the line with that number is gone to, and the
        // status line says why.
        key(&mut app, Key::Home, CTRL);
        typed(&mut app, "// a new first line");
        key(&mut app, Key::Enter, NONE);
        key(&mut app, Key::F(4), NONE);
        assert_eq!(selected(&app), "");
        assert_eq!(app.editor().line_col(app.editor().cursor().head), (3, 0));
        assert_eq!(
            app.status_line(),
            "main.rs *   main.rs has changed since it was searched  |  \
             Ln 4, Col 1   5 lines   UTF-8   LF   Rust"
        );
        assert!(!app.alarmed());
        // Searched again, it is found where it is now.
        key(&mut app, Key::Char('f'), CTRL_SHIFT);
        key(&mut app, Key::Enter, NONE);
        finish(&mut app);
        key(&mut app, Key::F(4), NONE);
        assert_eq!(selected(&app), "grand");
        assert_eq!(app.editor().line_col(app.editor().cursor().start()), (4, 7));

        // A file that has gone since the search is not opened.
        search(&mut app, "three");
        fs::remove_file(dir.file("notes.txt")).unwrap();
        key(&mut app, Key::F(4), NONE);
        assert_eq!(app.tab_line(), "[main.rs *]");
        assert!(
            app.status_line()
                .contains("Cannot open notes.txt: it is no longer there")
        );
        assert!(app.alarmed());
        // And a file that is shorter now is opened at its last line.
        search(&mut app, "sum");
        fs::write(dir.file("src/lib/sum.rs"), "// all gone").unwrap();
        key(&mut app, Key::F(4), NONE);
        assert_eq!(app.tab_line(), "main.rs *  [sum.rs]");
        key(&mut app, Key::F(4), NONE);
        assert_eq!(app.editor().line_col(app.editor().cursor().head), (0, 0));
        assert!(
            app.status_line()
                .contains("sum.rs has changed since it was searched")
        );
    }

    #[test]
    fn the_box_is_typed_into_like_a_line_and_takes_what_is_selected() {
        let dir = TestDir::new("results-box");
        let mut app = app_in(&dir, &FILES);
        app.open_file(&dir.file("notes.txt"));
        let asked = |app: &App| app.results.field.text.clone();
        // What is selected in the text is what the box asks for.
        for _ in 0..7 {
            key(&mut app, Key::Right, SHIFT);
        }
        assert_eq!(selected(&app), "a total");
        key(&mut app, Key::Char('f'), CTRL_SHIFT);
        assert_eq!(asked(&app), "a total");
        // All of it is picked out: what is typed takes its place.
        typed(&mut app, "tot");
        assert_eq!(asked(&app), "tot");
        key(&mut app, Key::Home, NONE);
        typed(&mut app, "a ");
        key(&mut app, Key::End, NONE);
        typed(&mut app, "al");
        key(&mut app, Key::Left, NONE);
        key(&mut app, Key::Backspace, NONE);
        key(&mut app, Key::Delete, NONE);
        assert_eq!(asked(&app), "a tot");
        // Ctrl+V pastes the first line of the clipboard.
        app.clipboard.set("al of\nand a second line");
        key(&mut app, Key::Char('v'), CTRL);
        assert_eq!(asked(&app), "a total of");
        // Keys for the text do not reach it; keys for the window do.
        key(&mut app, Key::Char('x'), CTRL);
        key(&mut app, Key::Char('z'), CTRL);
        key(&mut app, Key::Delete, CTRL);
        key(&mut app, Key::PageDown, NONE);
        assert_eq!(app.editor().doc.text.len(), 62);
        assert!(!app.editor().doc.modified);
        assert_eq!(selected(&app), "a total");
        key(&mut app, Key::Char('n'), CTRL);
        assert_eq!(app.tab_line(), "notes.txt  [untitled]");
        assert_eq!(
            panel(&app)[0],
            "Find in folder \"a total of\": Enter searches  |  keys go to the box"
        );
        key(&mut app, Key::Char('w'), CTRL);
        // A click puts the caret between two characters; a double click
        // picks all of it out.
        click(&mut app, "text", 1);
        let spots = app.results_spots(&app.layout());
        let (x, y) = (spots.field.x + 4 + 3 * 8 - 1, spots.field.y + 8);
        app.handle(Event::MouseDown {
            x,
            y,
            button: Button::Left,
            clicks: 1,
            mods: NONE,
        });
        typed(&mut app, "_");
        assert_eq!(asked(&app), "a t_otal of");
        click(&mut app, "text", 2);
        typed(&mut app, "the");
        assert_eq!(asked(&app), "the");

        // After Enter on a line, the hit is selected: Ctrl+Shift+F does
        // not take it for a new question.
        key(&mut app, Key::Char('a'), CTRL);
        typed(&mut app, "THE");
        key(&mut app, Key::Enter, NONE);
        finish(&mut app);
        key(&mut app, Key::Down, NONE);
        key(&mut app, Key::Down, NONE);
        key(&mut app, Key::Enter, NONE);
        assert_eq!(selected(&app), "the");
        key(&mut app, Key::Char('f'), CTRL_SHIFT);
        assert_eq!(asked(&app), "THE");
        // Something else that is selected is one.
        click(&mut app, "2", 1);
        key(&mut app, Key::Right, NONE);
        for _ in 0..6 {
            key(&mut app, Key::Right, SHIFT);
        }
        assert_eq!(selected(&app), " Total");
        key(&mut app, Key::Char('f'), CTRL_SHIFT);
        assert_eq!(asked(&app), " Total");
        // With "Regex" on, what is selected is asked for as it stands.
        key(&mut app, Key::Char('r'), ALT);
        click(&mut app, "2", 1);
        key(&mut app, Key::End, NONE);
        typed(&mut app, " (1+1)");
        for _ in 0..5 {
            key(&mut app, Key::Left, SHIFT);
        }
        assert_eq!(selected(&app), "(1+1)");
        key(&mut app, Key::Char('f'), CTRL_SHIFT);
        assert_eq!(asked(&app), r"\(1\+1\)");
    }

    #[test]
    fn the_panel_and_the_find_bar_are_open_together_and_one_of_them_has_the_keys() {
        let dir = TestDir::new("results-and-find");
        let mut app = app_in(&dir, &FILES);
        app.open_file(&dir.file("notes.txt"));
        search(&mut app, "total");
        // Ctrl+F opens the find bar above the panel and takes the keys.
        key(&mut app, Key::Char('f'), CTRL);
        let lay = app.layout();
        assert_eq!(lay.find.bottom(), lay.results.y);
        assert_eq!(lay.text.bottom() + lay.hbar.h, lay.find.y);
        typed(&mut app, "the");
        assert!(app.find_line().starts_with("Find \"the\": 1 of 2"));
        assert_eq!(app.results.field.text, "total");
        assert_eq!(
            panel(&app)[0],
            "Find in folder \"total\": 5 results  |  keys go to the text"
        );
        // Alt+C is the find bar's while it has the keys.
        key(&mut app, Key::Char('c'), ALT);
        assert!(app.find_line().contains("match case on"));
        assert!(app.results_lines()[0].contains("match case off"));
        // Ctrl+Shift+F gives them to the panel, and Alt+C with them.
        key(&mut app, Key::Char('f'), CTRL_SHIFT);
        assert!(app.find_line().ends_with("keys go to the text"));
        key(&mut app, Key::Char('c'), ALT);
        finish(&mut app);
        assert!(app.results_lines()[0].contains("match case on"));
        assert!(app.find_line().contains("match case on"));
        typed(&mut app, "x");
        assert_eq!(app.find_line().split(':').next(), Some("Find \"the\""));
        // F3 is still the find bar's, F4 the panel's.
        key(&mut app, Key::F(3), NONE);
        assert_eq!(selected(&app), "the");
        // A click into the find bar gives the keys back to it.
        let (x, y) = app.find_pixel("text").unwrap();
        app.handle(Event::MouseDown {
            x,
            y,
            button: Button::Left,
            clicks: 1,
            mods: NONE,
        });
        assert!(app.find_line().ends_with("keys go to the bar"));
        assert!(app.results_lines()[0].ends_with("keys go to the text"));
        app.render();
        // Esc closes the find bar first, then the panel.
        key(&mut app, Key::Escape, NONE);
        assert_eq!(app.find_line(), "the find bar is closed");
        assert_ne!(app.results_lines(), ["the results panel is closed"]);
        key(&mut app, Key::Escape, NONE);
        assert_eq!(app.results_lines(), ["the results panel is closed"]);
        // But with the keys in the panel, Esc closes the panel.
        key(&mut app, Key::Char('f'), CTRL);
        key(&mut app, Key::Char('f'), CTRL_SHIFT);
        key(&mut app, Key::Escape, NONE);
        assert_eq!(app.results_lines(), ["the results panel is closed"]);
        assert_ne!(app.find_line(), "the find bar is closed");
    }

    const TOTALS: [(&str, &str); 6] = [
        ("src/main.rs", "let total = 1;\n"),
        ("src/notes.md", "what the total is\n"),
        ("tests/it.rs", "assert_eq!(total, 1);\n"),
        ("README.md", "# The total\n"),
        (".gitignore", "/build\n"),
        ("build/out.txt", "the total that was built\n"),
    ];

    #[test]
    fn what_git_ignores_is_not_searched_until_the_option_takes_it_in() {
        let dir = TestDir::new("results-ignored");
        let mut app = app_in(&dir, &TOTALS);
        fs::create_dir(dir.file(".git")).unwrap();
        fs::write(dir.file(".git/config"), "total = yes\n").unwrap();
        key(&mut app, Key::Char('f'), CTRL_SHIFT);
        assert_eq!(
            app.results_lines()[1..],
            [
                "  Files \"\": every file; or such as *.rs, !tests/  |  ignored files off",
                "  Enter looks in the files under test-results-ignored that git does not ignore",
            ]
        );
        typed(&mut app, "total");
        key(&mut app, Key::Enter, NONE);
        finish(&mut app);
        assert_eq!(
            panel(&app),
            [
                "Find in folder \"total\": 4 results  |  keys go to the box",
                "  4 results in 4 of 5 files; left out: .git, 1 ignored folder",
                "  v src/main.rs (1)",
                "    1: let [total] = 1;",
                "  v src/notes.md (1)",
                "    1: what the [total] is",
                "  v tests/it.rs (1)",
                "    1: assert_eq!([total], 1);",
                "  v README.md (1)",
                "    1: # The [total]",
            ]
        );

        // Alt+I, like the other options, searches again at once: now
        // everything below the folder, as the file tree shows it.
        key(&mut app, Key::Char('i'), ALT);
        assert!(app.folder_searching());
        finish(&mut app);
        assert_eq!(
            panel(&app)[..4],
            [
                "Find in folder \"total\": 6 results  |  keys go to the box",
                "  6 results in 6 of 7 files",
                "  v .git/config (1)",
                "    1: [total] = yes",
            ]
        );
        assert!(files_line(&app).ends_with("|  ignored files on"));
        app.render();
        let spots = app.results_spots(&app.layout());
        assert!(count_color(&app, spots.ignored, app.theme.find_on) > 100);
        // A click on it turns it off again.
        click(&mut app, "ignored", 1);
        assert!(app.folder_searching());
        finish(&mut app);
        assert_eq!(
            panel(&app)[1],
            "  4 results in 4 of 5 files; left out: .git, 1 ignored folder"
        );
        assert!(files_line(&app).ends_with("|  ignored files off"));
        app.render();
        assert_eq!(count_color(&app, spots.ignored, app.theme.find_on), 0);

        // Before a search has been made, the line under the boxes says
        // what Enter would look in.
        let dir = TestDir::new("results-ignored-words");
        let mut app = app_in(&dir, &TOTALS);
        key(&mut app, Key::Char('f'), CTRL_SHIFT);
        let mut said = vec![panel(&app)[1].clone()];
        key(&mut app, Key::Char('i'), ALT);
        assert!(!app.folder_searching(), "nothing is asked for yet");
        said.push(panel(&app)[1].clone());
        key(&mut app, Key::Tab, NONE);
        typed(&mut app, "*.rs");
        said.push(panel(&app)[1].clone());
        key(&mut app, Key::Char('i'), ALT);
        said.push(panel(&app)[1].clone());
        let under = "under test-results-ignored-words";
        assert_eq!(
            said,
            [
                format!("  Enter looks in the files {under} that git does not ignore"),
                format!("  Enter looks in every file {under}"),
                format!("  Enter looks in the files {under} that pass the filter"),
                format!(
                    "  Enter looks in the files {under} that pass the filter and git does not ignore"
                ),
            ]
        );
    }

    #[test]
    fn the_files_box_names_the_files_that_are_looked_in_and_says_when_it_cannot_be_read() {
        let dir = TestDir::new("results-files-box");
        let mut app = app_in(&dir, &TOTALS);
        search(&mut app, "total");
        assert_eq!(
            panel(&app)[1],
            "  4 results in 4 of 5 files; left out: 1 ignored folder"
        );
        // Tab goes to the files box. What is typed there searches
        // nothing: the list is the one that was made without it, and
        // says so.
        key(&mut app, Key::Tab, NONE);
        typed(&mut app, "*.rs, !tests/");
        assert_eq!(
            app.results_lines()[..3],
            [
                "Find in folder \"total\": Enter searches  |  match case off, whole word off, \
                 regex off  |  keys go to the files box",
                "  Files \"*.rs, !tests/\"  |  ignored files off",
                "  For \"total\": 4 results in 4 of 5 files; left out: 1 ignored folder",
            ]
        );
        assert!(!app.folder_searching());
        // Enter in the files box searches, as it does in the box.
        key(&mut app, Key::Enter, NONE);
        finish(&mut app);
        assert_eq!(
            panel(&app),
            [
                "Find in folder \"total\": 1 result  |  keys go to the files box",
                "  1 result in 1 of 1 file; left out: 1 folder and 3 files outside the filter, \
                 1 ignored folder",
                "  v src/main.rs (1)",
                "    1: let [total] = 1;",
            ]
        );
        // The box is typed into like the other: all of it picked out
        // and typed over, and a list that is of another filter says of
        // which.
        key(&mut app, Key::Char('a'), CTRL);
        typed(&mut app, "*.mdx");
        key(&mut app, Key::Backspace, NONE);
        key(&mut app, Key::Home, NONE);
        typed(&mut app, " ");
        assert_eq!(files_line(&app), "Files \" *.md\"  |  ignored files off");
        assert_eq!(
            panel(&app)[1],
            "  For \"total\" in *.rs, !tests/: 1 result in 1 of 1 file; left out: 1 folder and \
             3 files outside the filter, 1 ignored folder"
        );
        key(&mut app, Key::Enter, NONE);
        finish(&mut app);
        assert_eq!(
            panel(&app)[..3],
            [
                "Find in folder \"total\": 2 results  |  keys go to the files box",
                "  2 results in 2 of 2 files; left out: 3 files outside the filter, \
                 1 ignored folder",
                "  v src/notes.md (1)",
            ]
        );
        // Blanks around what the box says are no other filter.
        typed(&mut app, " ");
        assert_eq!(
            panel(&app)[0],
            "Find in folder \"total\": 2 results  |  keys go to the files box"
        );
        // With the option, the filter is laid on what git ignores too.
        key(&mut app, Key::Char('a'), CTRL);
        typed(&mut app, "*.txt");
        key(&mut app, Key::Enter, NONE);
        finish(&mut app);
        assert_eq!(
            panel(&app)[..2],
            [
                "Find in folder \"total\": No results  |  keys go to the files box",
                "  no results in 0 files; left out: 5 files outside the filter, 1 ignored folder",
            ]
        );
        key(&mut app, Key::Char('i'), ALT);
        finish(&mut app);
        assert_eq!(
            panel(&app)[1..],
            [
                "  1 result in 1 of 1 file; left out: 5 files outside the filter",
                "  v build/out.txt (1)",
                "    1: the [total] that was built",
            ]
        );
        key(&mut app, Key::Char('i'), ALT);
        finish(&mut app);

        // Down goes into the list from here as well, and what is typed
        // there goes into the box, not into the files box.
        key(&mut app, Key::Char('a'), CTRL);
        typed(&mut app, "*.rs");
        key(&mut app, Key::Enter, NONE);
        finish(&mut app);
        key(&mut app, Key::Down, NONE);
        assert!(panel(&app)[0].ends_with("keys go to the list"));
        typed(&mut app, "s");
        assert_eq!(
            panel(&app)[0],
            "Find in folder \"totals\": Enter searches  |  keys go to the box"
        );
        assert_eq!(files_line(&app), "Files \"*.rs\"  |  ignored files off");
        key(&mut app, Key::Backspace, NONE);
        // A click in the files box puts the keys and the caret there; a
        // double click picks all of it out.
        click(&mut app, "files", 1);
        assert!(panel(&app)[0].ends_with("keys go to the files box"));
        app.render();
        let spots = app.results_spots(&app.layout());
        assert!(count_color(&app, spots.filter, app.theme.tab_accent) > 100);
        assert_eq!(count_color(&app, spots.field, app.theme.tab_accent), 0);
        click(&mut app, "files", 2);
        app.render();
        assert!(count_color(&app, spots.filter, app.theme.selection) > 100);
        typed(&mut app, "[a-z");

        // A filter that cannot be read says why beside its box, as it
        // is typed, and Enter searches nothing: the list stays.
        assert_eq!(
            files_line(&app),
            "Files \"[a-z\": \"[a-z\": [ is not closed  |  ignored files off"
        );
        app.render();
        let note = Rect::new(spots.note_x, spots.filter.y, 200, spots.filter.h);
        assert!(count_color(&app, note, app.theme.status_alarm) > 50);
        let before = panel(&app)[1..].to_vec();
        key(&mut app, Key::Enter, NONE);
        assert!(!app.folder_searching());
        assert!(app.alarmed());
        assert!(
            app.status_line()
                .contains("The files box cannot be used: \"[a-z\": [ is not closed"),
            "{}",
            app.status_line()
        );
        assert_eq!(panel(&app)[1..], before);
        // Nor does an option search with it.
        click(&mut app, "case", 1);
        assert!(!app.folder_searching());
        click(&mut app, "case", 1);
        // Put right, it is used.
        typed(&mut app, "]*.rs");
        assert_eq!(
            files_line(&app),
            "Files \"[a-z]*.rs\"  |  ignored files off"
        );
        app.render();
        assert_eq!(count_color(&app, note, app.theme.status_alarm), 0);
        key(&mut app, Key::Enter, NONE);
        finish(&mut app);
        assert_eq!(
            panel(&app)[1],
            "  2 results in 2 of 2 files; left out: 3 files outside the filter, 1 ignored folder"
        );
    }

    #[test]
    fn the_files_box_is_remembered_for_the_next_run_as_it_was_last_searched_with() {
        let dir = TestDir::new("results-files-kept");
        // The settings are kept outside the folder that is searched.
        let project = TestDir(dir.file("project"));
        let settings = dir.file("state/settings");
        let load = || Settings::load(&settings).map(|kept| (kept.theme, kept.find_files));
        let mut app = app_in(&project, &TOTALS);
        app.set_themes(None, Which::Light, Some(settings.clone()));
        search(&mut app, "total");
        key(&mut app, Key::Tab, NONE);
        typed(&mut app, "*.rs");
        assert!(!settings.exists(), "nothing was searched with it yet");
        key(&mut app, Key::Enter, NONE);
        finish(&mut app);
        assert_eq!(load(), Ok((Which::Light, "*.rs".to_string())));
        // The theme is kept beside it, and keeps it.
        key(&mut app, Key::Char('t'), CTRL);
        assert_eq!(load(), Ok((Which::Dark, "*.rs".to_string())));
        // Typed over but not searched with, and the option: neither is
        // what the next run starts with.
        typed(&mut app, ", *.md");
        key(&mut app, Key::Char('i'), ALT);
        assert_eq!(load(), Ok((Which::Dark, "*.rs".to_string())));
        drop(app);

        // The next run, as `main` starts it.
        let next = |kept: &str| {
            let mut app = app_in(&project, &[]);
            app.set_find_files(kept.to_string());
            app.set_themes(None, Which::Dark, Some(settings.clone()));
            app
        };
        let mut app = next(&load().unwrap().1);
        search(&mut app, "total");
        assert_eq!(files_line(&app), "Files \"*.rs\"  |  ignored files off");
        assert_eq!(
            panel(&app)[1],
            "  2 results in 2 of 2 files; left out: 3 files outside the filter, 1 ignored folder"
        );
        // Emptied and searched with: forgotten.
        key(&mut app, Key::Tab, NONE);
        key(&mut app, Key::Char('a'), CTRL);
        key(&mut app, Key::Delete, NONE);
        key(&mut app, Key::Enter, NONE);
        finish(&mut app);
        assert_eq!(load(), Ok((Which::Dark, String::new())));
        assert_eq!(
            fs::read_to_string(&settings).unwrap(),
            "minicode settings 1\ntheme dark\n"
        );

        // One that was kept and cannot be read is shown as it is, and
        // the panel says what is wrong with it.
        let mut app = next("*.{rs,md}");
        key(&mut app, Key::Char('f'), CTRL_SHIFT);
        assert_eq!(
            files_line(&app),
            "Files \"*.{rs,md}\": \"*.{rs\": { is not understood: name each, as in \
             \"*.rs, *.md\"  |  ignored files off"
        );

        // Where it cannot be kept, the search is made and that is said.
        fs::remove_file(&settings).unwrap();
        fs::remove_dir(dir.file("state")).unwrap();
        fs::write(dir.file("state"), "in the way").unwrap();
        let mut app = next("");
        key(&mut app, Key::Char('f'), CTRL_SHIFT);
        typed(&mut app, "total");
        key(&mut app, Key::Tab, NONE);
        typed(&mut app, "*.md");
        key(&mut app, Key::Enter, NONE);
        assert!(app.alarmed());
        let status = app.status_line();
        assert!(
            status.contains("The files box will not be remembered: "),
            "{status}"
        );
        finish(&mut app);
        assert_eq!(
            panel(&app)[0],
            "Find in folder \"total\": 2 results  |  keys go to the files box"
        );
        // Once is enough: the next search with it says nothing.
        key(&mut app, Key::Char('s'), CTRL);
        key(&mut app, Key::Enter, NONE);
        finish(&mut app);
        assert!(
            !app.status_line().contains("remembered"),
            "{}",
            app.status_line()
        );
    }

    #[test]
    fn the_panel_fits_a_window_of_any_size_and_needs_a_folder() {
        let dir = TestDir::new("results-sizes");
        many(&dir, 3, 2);
        let mut app = app_in(&dir, &[]);
        search(&mut app, "word");
        key(&mut app, Key::Down, NONE);
        // Wide: the names in full.
        app.handle(Event::Resize { w: 1200, h: 700 });
        let spots = app.results_spots(&app.layout());
        assert_eq!(
            (spots.label, spots.case_label, spots.regex_label),
            ("Find in folder", "Match case", "Regex")
        );
        assert_eq!(
            app.layout().results.h,
            24 + 22 + 13 * 16,
            "twelve rows at the most"
        );
        app.render();
        // Narrower and narrower, lower and lower: nothing breaks, and
        // the box keeps some room.
        for (w, h) in [
            (640, 424),
            (500, 300),
            (330, 200),
            (200, 120),
            (90, 60),
            (20, 20),
            (1, 1),
        ] {
            app.handle(Event::Resize { w, h });
            app.render();
            let lay = app.layout();
            let spots = app.results_spots(&lay);
            assert!(lay.results.bottom() <= lay.status.y, "{w}x{h}");
            assert!(
                lay.results.y >= lay.tabs.bottom().min(lay.status.y),
                "{w}x{h}"
            );
            assert!(spots.list.bottom() <= lay.status.y, "{w}x{h}");
            if w == 500 {
                assert_eq!((spots.label, spots.case_label), ("", "Aa"));
                assert!(spots.field.w >= 6 * 8);
            }
            key(&mut app, Key::Down, NONE);
            key(&mut app, Key::PageDown, NONE);
            app.handle(Event::Wheel {
                dx: 0,
                dy: -1,
                mods: NONE,
            });
            app.render();
        }
        // At twice the size, everything is twice as big.
        app.handle(Event::Resize { w: 1280, h: 848 });
        key(&mut app, Key::Char('='), CTRL);
        assert_eq!(app.layout().results, Rect::new(448, 412, 832, 398));
        app.render();

        // Without a file tree there is no folder to search.
        let editor = Editor::new(Document::empty());
        let mut app = App::new(editor, Box::new(MemoryClipboard::default()), 640, 424);
        key(&mut app, Key::Char('f'), CTRL_SHIFT);
        assert_eq!(app.results_lines(), ["the results panel is closed"]);
        assert!(app.status_line().contains("There is no folder to search"));
    }
}
