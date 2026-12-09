//! The editor window: turns input events into editor commands and draws
//! the file tree, the tab bar, the line numbers, the text, the scroll bars
//! and the status line. Each tab is an `Editor`, so it has its own text, cursor and scroll
//! position; one of them is the active tab, which gets the input. A window
//! that is split shows the active tab in two panes side by side; the pane
//! that has the keys is the one the tab's `Editor` stands for, and the
//! other one is drawn, and scrolled, by letting the two change places for
//! the moment (`in_other_pane`).
//!
//! Nothing here knows about the real window. Events come in through
//! `handle`, the picture goes out through `canvas`, so the whole editor can
//! run and be tested without a screen.

use crate::canvas::{Canvas, Rect, stained};
use crate::colour::{Painted, SLICE_BYTES};
use crate::document::{Document, Grown};
use crate::editor::{Editor, Fit, Later, Motion, Next, Pair, Place, Selection};
use crate::event::{Button, Event, Key, Mods};
use crate::find::{Query, ReplaceAll};
use crate::font::{CELL_H, CELL_W, Font};
use crate::minimap::{self, Picture, Rows};
use crate::regex::{self, Part};
use crate::session::{Session, Tab};
use crate::settings::Settings;
use crate::syntax::{self, Lang};
use crate::theme::{self, Source, Theme, Which};
use crate::tree::{Kind, Tree};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::time::Duration;

mod opener;
mod results;
use opener::{OPENER_POLL_MS, Opener, draw_opener};
use results::{Pen, Results, draw_results};

pub trait Clipboard {
    fn get(&mut self) -> Option<String>;
    /// Offers `text` to other programs. Returns false when it could not be
    /// offered; the clipboard must then be left empty, not holding older text.
    fn set(&mut self, text: &str) -> bool;
}

/// A clipboard that lives only inside the program.
#[cfg(test)]
#[derive(Default)]
pub struct MemoryClipboard(pub Option<String>);

#[cfg(test)]
impl Clipboard for MemoryClipboard {
    fn get(&mut self) -> Option<String> {
        self.0.clone()
    }

    fn set(&mut self, text: &str) -> bool {
        self.0 = Some(text.to_string());
        true
    }
}

/// Where each part of the window is, in pixels.
#[derive(Clone, Copy, Debug)]
pub struct Layout {
    /// The file tree down the left side; no width when it is hidden.
    pub panel: Rect,
    /// The top of the panel, with the folder's name, level with the tab bar.
    pub tree_head: Rect,
    /// The rows of the tree.
    pub tree_list: Rect,
    /// The tab bar along the top: in a window that is split, the one
    /// over the pane that has the keys.
    pub tabs: Rect,
    /// All the room for the text, below the tab bars: one pane with its
    /// line numbers and scroll bars, or two of them side by side.
    pub panes: Rect,
    /// In a window that is split, the pane that does not have the keys,
    /// the tab bar over it, and the line between the two; without width
    /// otherwise. The parts that follow are those of the pane that has
    /// the keys.
    pub beside: Rect,
    pub beside_tabs: Rect,
    pub divider: Rect,
    pub gutter: Rect,
    /// The text area, including a small margin on its left.
    pub text: Rect,
    /// Where the first shown column starts.
    pub text_x: i32,
    /// The minimap, between the text and its scroll bar, from the top
    /// of the text to the bottom of the pane; no width in a pane that
    /// is too narrow for one.
    pub map: Rect,
    pub vbar: Rect,
    pub hbar: Rect,
    pub corner: Rect,
    /// The find bar, below the text; no height while it is closed.
    pub find: Rect,
    /// The results panel of find in the whole folder, below the find
    /// bar and above the status line; no height while it is closed.
    pub results: Rect,
    pub status: Rect,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pointer {
    Arrow,
    Text,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Unit {
    Char,
    Word,
    Line,
}

enum Drag {
    None,
    /// Selecting text. `origin` is what the first click selected; the
    /// selection always covers it and grows by `unit` towards the mouse.
    /// `kept` is what was selected before and stays beside it: every
    /// selection there was for a Ctrl+click, none for any other. All of
    /// these are places in the text numbered `version`; once the text
    /// is another, the drag is over. `still` is the half of a cell the
    /// button went down on, until the mouse leaves it: so long the press
    /// is a click, which selects no more and scrolls nothing.
    Text {
        origin: Range<usize>,
        unit: Unit,
        kept: Vec<Selection>,
        version: u64,
        still: Option<(i32, i32)>,
    },
    /// Dragging a scroll bar thumb, held `grab` pixels from its start.
    VBar {
        grab: i32,
    },
    HBar {
        grab: i32,
    },
    /// Dragging the mark of what is on screen in the minimap, held
    /// `grab` pixels from its top.
    Map {
        grab: i32,
    },
    /// The same for the scroll bar of the file tree.
    TreeBar {
        grab: i32,
    },
    /// And for the one of the results panel.
    ResultsBar {
        grab: i32,
    },
    /// And for the one of the quick opener.
    OpenerBar {
        grab: i32,
    },
}

/// Where one tab is in the window. With more tabs than fit, part or all of
/// it lies outside the tab bar.
#[derive(Clone, Copy, Debug)]
pub struct TabSpot {
    pub tab: Rect,
    /// The cross that closes the tab.
    pub close: Rect,
}

/// One line of text being typed, with a caret: the file name of Save As,
/// and what the find bar looks for.
#[derive(Default)]
struct Field {
    text: String,
    /// Byte offset of the caret in `text`.
    caret: usize,
}

impl Field {
    fn insert(&mut self, text: &str) {
        self.text.insert_str(self.caret, text);
        self.caret += text.len();
    }

    /// The character boundary before the caret, or after it.
    fn step(&self, forward: bool) -> usize {
        if forward {
            let next = self.text[self.caret..].chars().next();
            self.caret + next.map_or(0, char::len_utf8)
        } else {
            let prev = self.text[..self.caret].chars().next_back();
            self.caret - prev.map_or(0, char::len_utf8)
        }
    }

    /// A key that moves the caret or takes a character out. Returns
    /// whether `key` was one of those.
    fn key(&mut self, key: Key) -> bool {
        match key {
            Key::Left => self.caret = self.step(false),
            Key::Right => self.caret = self.step(true),
            Key::Home => self.caret = 0,
            Key::End => self.caret = self.text.len(),
            Key::Backspace => {
                let from = self.step(false);
                self.text.replace_range(from..self.caret, "");
                self.caret = from;
            }
            Key::Delete => {
                let to = self.step(true);
                self.text.replace_range(self.caret..to, "");
            }
            _ => return false,
        }
        true
    }

    /// The first line of `text` without its control characters: what a
    /// paste puts into a field, which holds one line.
    fn one_line(text: &str) -> String {
        let line = text.lines().next().unwrap_or("");
        line.chars().filter(|c| !c.is_control()).collect()
    }
}

/// A file name being typed into the status line for Save As.
struct Prompt {
    field: Field,
    /// Enter was pressed on the name of a file that exists; pressing it
    /// again replaces that file.
    replace_armed: bool,
}

/// The find bar: what is looked for in the tab in front, and how.
#[derive(Default)]
struct Find {
    /// The bar is on show, and what it finds is marked in the text.
    shown: bool,
    /// The keyboard is the bar's: what is typed goes into `field`.
    focus: bool,
    /// What is looked for.
    field: Field,
    /// What a hit is replaced with.
    with: Field,
    /// The bar has its second row, for replacing.
    replacing: bool,
    /// With `focus`: what is typed goes into `with`, not into `field`.
    in_with: bool,
    /// All of the box that has the keys is picked out, as after Ctrl+F:
    /// what is typed next takes its place.
    all: bool,
    /// Capitals and small letters are told apart.
    case: bool,
    /// Only whole words are found.
    word: bool,
    /// What is looked for is a pattern (`regex.rs`), and `$1` in what
    /// replaces a hit is what its first group took.
    regex: bool,
    /// Every hit is being replaced.
    job: Option<AllJob>,
    /// A hit to go to as soon as the search has got far enough to say
    /// which one it is.
    wanted: Option<Wanted>,
    /// When the bar was last drawn with a search still going on, so that
    /// the count is shown growing without a frame for every slice.
    progress_ms: u64,
}

/// Replace all, under way. It is done in slices, as the search is, and
/// goes into the text in one piece at its end; anything the user does
/// before that stops it.
enum AllJob {
    /// The search has to get to the end of the text first.
    Waits,
    Runs(ReplaceAll),
}

#[derive(Clone, Copy)]
enum Wanted {
    /// The first hit that starts here or later, and past the last hit of
    /// the text the first one.
    From(usize),
    /// The last hit that starts before here, and before the first hit of
    /// the text the last one.
    Before(usize),
}

/// Where the parts of the find bar are in the window.
struct FindSpots {
    /// The box the text looked for is typed into.
    field: Rect,
    /// Where the count of hits is written, and where its room ends.
    count_x: i32,
    count_end: i32,
    case: Rect,
    word: Rect,
    regex: Rect,
    /// What the three options are called: in full, or short in a narrow
    /// bar.
    case_label: &'static str,
    word_label: &'static str,
    regex_label: &'static str,
    /// What stands before the box: nothing in a very narrow bar.
    label: &'static str,
    close: Rect,
    /// The arrow that opens and closes the second row.
    more: Rect,
    /// The second row: the box for what a hit is replaced with, what
    /// stands before it, and the two buttons. Of no size without it.
    with: Rect,
    with_label: &'static str,
    one: Rect,
    all: Rect,
    one_label: &'static str,
    all_label: &'static str,
}

/// How a pane is to be drawn, apart from what its text and its cursors
/// are.
struct Look {
    /// It is the pane that has the keys: the line of the cursor is
    /// picked out.
    keys: bool,
    /// The cursors are drawn.
    carets: bool,
    /// The bracket at the cursor and its partner, to be picked out.
    pair: Option<Pair>,
    /// A scroll bar is held by the mouse.
    held_v: bool,
    held_h: bool,
    /// So is the mark in the minimap.
    held_map: bool,
}

/// What the last input left waiting for a second, confirming request.
#[derive(Clone, Copy)]
struct Armed {
    quit: bool,
    close: bool,
}

const PROMPT_LABEL: &str = "Save as: ";
const PROMPT_HINT: &str = "Enter saves, Esc cancels";
const FIND_LABEL: &str = "Find";
const REPLACE_LABEL: &str = "Replace";
/// Cells of the find bar kept free for the count of hits, so that the
/// box beside it does not change its width as the count does.
const FIND_COUNT_CELLS: i32 = 18;
/// The text the find bar looks for has a box of at most this many cells.
/// With fewer than the second number left for it, the count gets only the
/// room it needs, and the box what is left, down to the third.
const FIND_FIELD_CELLS: (i32, i32, i32) = (40, 10, 6);
/// A find bar of fewer cells than this has short names on its options,
/// and one of fewer than the second number has no "Find" before its box.
const FIND_WIDE_CELLS: (i32, i32) = (80, 44);
/// How much text is searched right when the find bar asks for something,
/// before the key that asked returns: all of a file of ordinary size.
const FIND_FIRST_BYTES: usize = 256 * 1024;
/// How much of the rest is searched at each `Tick`.
const FIND_SLICE_BYTES: usize = 1024 * 1024;
/// While a search is going on, the count in the bar is drawn this often.
const FIND_PROGRESS_MS: u64 = 100;
/// More selected text than this is not taken for what Ctrl+F looks for.
const FIND_SEED_MOST: usize = 1000;
/// Longer file names are cut to this many characters on their tab.
const TAB_NAME_MAX: usize = 28;
/// Width of the file tree in character cells, window permitting.
const TREE_CELLS: i32 = 28;
/// Cells a row of the tree moves right for each folder it is inside.
const TREE_INDENT: i32 = 2;
/// How much of the colour of a scroll bar's thumb the mark of what is on
/// screen has in the minimap, out of 255; the rest is the background.
const MAP_WINDOW: u32 = 110;
/// How many lines of the text are read for the picture in a minimap
/// while a frame is drawn, and at each `Tick` after it, until the
/// picture is whole (see `minimap.rs`).
const MAP_FRAME_LINES: usize = 512;
const MAP_TICK_LINES: usize = 4096;
/// And for the picture of a tab that the pane did not show before, or
/// in a theme that was not in use: enough for a file of 8,000 lines.
const MAP_NEW_LINES: usize = 8192;
const BLINK_MS: u64 = 530;
const AUTOSCROLL_MS: u64 = 50;
/// While the folder is being searched, the window looks this often at
/// what has been found so far.
const RESULTS_POLL_MS: u64 = 25;

/// How often the window looks for more of a file that is being read.
const LOAD_POLL_MS: u64 = 15;
const WHEEL_LINES: i32 = 3;
const WHEEL_COLS: i32 = 6;
const MAX_SCALE: i32 = 4;
/// Above this many selected bytes the status line shows the size in bytes
/// instead of counting characters on every frame.
const COUNT_LIMIT: usize = 64 * 1024;
/// Of a line longer than this many bytes, only the colours of the part in
/// view are worked out and kept.
const WIDE_LINE: usize = 4096;

pub struct App {
    /// The open tabs, left to right. There is always at least one.
    pub tabs: Vec<Editor>,
    /// Which of `tabs` is shown and gets the input.
    pub active: usize,
    pub canvas: Canvas,
    pub clipboard: Box<dyn Clipboard>,
    /// Whether the cursor blinks. Off for scripts, so pictures do not depend on timing.
    pub blink: bool,
    pub quit: bool,
    font: Font,
    /// The colours everything is drawn in: one of the two themes.
    theme: Theme,
    /// Which of the two it is.
    which_theme: Which,
    /// The theme file, if this run reads one, and what became of reading
    /// it last.
    themes_file: Option<PathBuf>,
    theme_source: Source,
    /// Where the choice of theme is kept for the next start, if this run
    /// keeps it.
    settings_file: Option<PathBuf>,
    /// The files box of find in the whole folder as the settings have
    /// it: as it was when the folder was last searched.
    kept_find_files: String,
    scale: i32,
    width: i32,
    height: i32,
    /// What this program last copied, in case the system clipboard is unavailable.
    copied: String,
    /// That copy was whole lines taken with nothing selected, which paste
    /// puts back as whole lines: how long the pieces of it are that were
    /// taken at one cursor each.
    copied_lines: Option<Vec<usize>>,
    message: String,
    /// The message reports something that went wrong.
    alarm: bool,
    drag: Drag,
    mouse: (i32, i32),
    now_ms: u64,
    last_input_ms: u64,
    last_autoscroll_ms: u64,
    caret_drawn: bool,
    /// A quit was asked for with unsaved changes; asking again confirms it.
    quit_armed: bool,
    /// Closing the active tab was asked for with unsaved changes in it;
    /// asking again confirms it.
    close_armed: bool,
    /// Pixels by which the row of tabs is moved left, when they do not all fit.
    tab_scroll: i32,
    prompt: Option<Prompt>,
    find: Find,
    /// Find in the whole folder: its panel, and what was found.
    results: Results,
    /// The quick opener, and go to line.
    opener: Opener,
    /// The file tree, if a folder was given to show.
    tree: Option<Tree>,
    tree_shown: bool,
    /// The row of the tree that was clicked last, to tell a double click.
    tree_clicked: Option<usize>,
    /// Where a click has just changed the line ends, until the mouse
    /// leaves it or something else is done: the next click there changes
    /// them again, though the words are shorter now and have moved, or a
    /// message has their place.
    ends_held: Option<Rect>,
    /// The window is split in two panes, side by side, that each show
    /// the text of a tab: the same one or two different ones.
    split: bool,
    /// Which of the two the keys go to: 0 the left one, 1 the right one.
    /// `active` is the tab that pane shows and `tab_scroll` belongs to
    /// its row of tabs; the cursors and the scroll position of that pane
    /// are the ones the tab's `Editor` has; see `editor/pane.rs`.
    focus: usize,
    /// What the other pane has of its own.
    aside: Aside,
    /// The syntax colours of the lines last drawn; kept for its storage.
    painted: Painted,
    /// The picture in the minimap of the left pane and of the right
    /// one, kept from frame to frame for as long as it is right.
    maps: [Picture; 2],
    /// Which tab each of the two is a picture of.
    map_tabs: [Option<usize>; 2],
    /// The frame being drawn is for a picture of the window: the
    /// minimaps are made to their end for it.
    whole_maps: bool,
    dirty: bool,
}

/// What the pane that does not have the keys has of its own, besides its
/// part of the window: the tab it shows, and how far its row of tabs is
/// moved left. In a window that is not split it is not used.
#[derive(Clone, Copy, Default)]
struct Aside {
    tab: usize,
    tab_scroll: i32,
}

/// Where the right end of the status line starts when it is `right`, with
/// cells `cw` wide; none when the `message` beside the file's `name` is
/// too long to stand beside it, and has its place.
fn status_right_x(status: Rect, cw: i32, name: &str, message: &str, right: &str) -> Option<i32> {
    let right_x = status.right() - cw - right.chars().count() as i32 * cw;
    let left_cells = 1 + name.chars().count() + 3 + message.chars().count() + 2;
    (message.is_empty() || left_cells as i32 * cw <= right_x).then_some(right_x)
}

/// `text` in at most `room` characters, visibly cut when it is longer.
fn cut_to(text: &str, room: usize) -> String {
    if text.chars().count() <= room {
        return text.to_string();
    }
    text.chars()
        .take(room.saturating_sub(3))
        .collect::<String>()
        + "..."
}

/// A file name as typed into the prompt: `~/` stands for the home folder.
fn typed_path(text: &str) -> PathBuf {
    match (text.strip_prefix("~/"), std::env::var_os("HOME")) {
        (Some(rest), Some(home)) => Path::new(&home).join(rest),
        _ => PathBuf::from(text),
    }
}

/// Position and length of a scroll bar thumb along a track `track` pixels
/// long, showing `view` out of `total` units starting at `pos`.
fn thumb(track: i32, view: usize, total: usize, pos: usize) -> (i32, i32) {
    if total <= view || track <= 0 {
        return (0, track.max(0));
    }
    let len = ((track as u64 * view as u64 / total as u64) as i32).max(24.min(track));
    let max_pos = (total - view) as u64;
    let off = ((track - len) as u64 * (pos as u64).min(max_pos) / max_pos) as i32;
    (off, len)
}

/// The scroll position that puts the thumb `off` pixels along the track.
fn thumb_to_pos(track: i32, view: usize, total: usize, off: i32) -> usize {
    let (_, len) = thumb(track, view, total, 0);
    let span = track - len;
    if total <= view || span <= 0 {
        return 0;
    }
    let max_pos = (total - view) as u64;
    ((off.clamp(0, span) as u64 * max_pos + span as u64 / 2) / span as u64) as usize
}

/// Brings the picture of a minimap `size` pixels wide and high nearer
/// to what it should show of the text of `editor` as that is now, by
/// reading about `budget` lines. Returns whether there was anything left
/// to make.
fn map_work(
    picture: &mut Picture,
    editor: &mut Editor,
    font: &Font,
    theme: &Theme,
    size: (i32, i32),
    budget: usize,
) -> bool {
    editor.colours.follow(&editor.doc);
    picture.aim(
        &editor.doc.text,
        &editor.colours,
        theme,
        editor.tab_width,
        size,
    );
    if !picture.pending() {
        return false;
    }
    let read = picture.work(&editor.colours, font, budget);
    editor.colours.count_read(read);
    true
}

/// 1234567 as "1,234,567".
fn grouped(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, d) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(d);
    }
    out
}

fn draw_text(
    canvas: &mut Canvas,
    font: &Font,
    scale: i32,
    x: i32,
    y: i32,
    text: &str,
    color: u32,
) -> i32 {
    let mut x = x;
    for ch in text.chars() {
        if ch != ' ' {
            canvas.glyph(font.glyph(ch), x, y, scale, color);
        }
        x += CELL_W * scale;
    }
    x
}

/// The triangle before a folder in the file tree, and before a file in
/// the results panel: pointing down when what belongs to it is listed
/// below it, right when it is not.
fn draw_triangle(canvas: &mut Canvas, x: i32, y: i32, scale: i32, open: bool, color: u32) {
    let rows = if open { 4 } else { 7i32 };
    for r in 0..rows {
        let (dx, dy, len) = if open {
            (r, 7 + r, 7 - 2 * r)
        } else {
            (2, 5 + r, 4 - (3 - r).abs())
        };
        canvas.fill(
            Rect::new(x + dx * scale, y + dy * scale, len * scale, scale),
            color,
        );
    }
}

/// Selects and shows the hit that the search of the folder found on
/// the line `hit`. False when the text is not what was searched: then
/// the cursor goes to the line with that number, as near as there is
/// one.
fn show_hit(ed: &mut Editor, hit: &crate::folder::Line) -> bool {
    if hit.still_in(&ed.doc.text) {
        ed.show(hit.hit.clone());
        return true;
    }
    let text = &ed.doc.text;
    let at = text.line_to_byte(hit.number.min(text.line_count() - 1));
    ed.show(at..at);
    false
}

impl App {
    pub fn new(editor: Editor, clipboard: Box<dyn Clipboard>, width: i32, height: i32) -> App {
        let message = if editor.doc.is_new && editor.doc.path.is_some() {
            "New file".to_string()
        } else {
            String::new()
        };
        let mut app = App {
            tabs: vec![editor],
            active: 0,
            canvas: Canvas::new(width, height),
            clipboard,
            blink: true,
            quit: false,
            font: Font::builtin(),
            theme: Theme::light(),
            which_theme: Which::Light,
            themes_file: None,
            theme_source: Source::BuiltIn,
            settings_file: None,
            kept_find_files: String::new(),
            scale: 1,
            width,
            height,
            copied: String::new(),
            copied_lines: None,
            message,
            alarm: false,
            drag: Drag::None,
            mouse: (-1, -1),
            now_ms: 0,
            last_input_ms: 0,
            last_autoscroll_ms: 0,
            caret_drawn: false,
            quit_armed: false,
            close_armed: false,
            tab_scroll: 0,
            prompt: None,
            find: Find::default(),
            results: Results::default(),
            opener: Opener::default(),
            tree: None,
            tree_shown: false,
            tree_clicked: None,
            ends_held: None,
            split: false,
            focus: 0,
            aside: Aside::default(),
            painted: Painted::default(),
            maps: Default::default(),
            map_tabs: [None; 2],
            whole_maps: false,
            dirty: true,
        };
        app.sync_view();
        app
    }

    /// The active tab.
    pub fn editor(&self) -> &Editor {
        &self.tabs[self.active]
    }

    pub fn editor_mut(&mut self) -> &mut Editor {
        &mut self.tabs[self.active]
    }

    /// Adds a tab at the right end without switching to it.
    pub fn add_tab(&mut self, editor: Editor) {
        self.tabs.push(editor);
        self.dirty = true;
    }

    /// Gives the window a file tree, on show or hidden until Ctrl+B.
    pub fn set_tree(&mut self, tree: Tree, shown: bool) {
        self.tree = Some(tree);
        self.tree_shown = shown;
        self.view_changed();
    }

    /// The tab that has the file at `path` open, if any.
    fn tab_with(&self, path: &Path) -> Option<usize> {
        self.tabs.iter().position(|ed| ed.doc.is_at(path))
    }

    pub fn any_unsaved(&self) -> bool {
        self.tabs.iter().any(|ed| ed.doc.modified)
    }

    /// What a later run needs to start as this one is now: the tabs that
    /// show a file on disk, with the cursor and the view of each, and the
    /// file tree. A text without a file is not part of it, nor is a new
    /// file that was never saved.
    pub fn session(&self) -> Session {
        let mut session = Session::default();
        for (index, ed) in self.tabs.iter().enumerate() {
            if index == self.active {
                // For a tab that is left out, the one after it.
                session.active = session.tabs.len();
            }
            if let Some(path) = ed.doc.path.as_ref().filter(|_| !ed.doc.is_new) {
                session.tabs.push(Tab {
                    path: std::path::absolute(path).unwrap_or_else(|_| path.clone()),
                    // Of a file that is still being read, the place it
                    // is to have when it has been.
                    place: match &ed.later {
                        Some(Later::Place(place)) => *place,
                        _ => ed.place(),
                    },
                });
            }
        }
        session.active = session.active.min(session.tabs.len().saturating_sub(1));
        if let Some(tree) = &self.tree {
            session.tree_root = Some(tree.root().to_path_buf());
            session.tree_shown = self.tree_shown;
            session.tree_top = tree.top;
            session.tree_open = tree.open_folders();
        }
        session
    }

    /// Puts the cursor and the view of tab `index` back where `place`
    /// says, as nearly as its text and the window as it is now allow.
    pub fn restore_place(&mut self, index: usize, place: &Place) -> Fit {
        if self.tabs[index].doc.is_loading() {
            // A file that is still being read may not have that place
            // yet: the cursor goes there when it has.
            self.tabs[index].later = Some(Later::Place(*place));
            self.arrive(index);
            return Fit::Exact;
        }
        let fit = self.in_tab(index, |app| app.editor_mut().restore_place(place));
        self.dirty = true;
        fit
    }

    /// Does `work` with tab `index` in the place of the one in front.
    /// The room for the text depends on the tab: the line numbers of a
    /// longer text are wider.
    fn in_tab<T>(&mut self, index: usize, work: impl FnOnce(&mut App) -> T) -> T {
        let active = std::mem::replace(&mut self.active, index);
        self.sync_view();
        let done = work(self);
        self.active = active;
        self.sync_view();
        done
    }

    /// How many bytes and lines of text the tabs have, for timing
    /// reports.
    pub fn sizes(&self) -> (usize, usize) {
        let texts = self.tabs.iter().map(|ed| &ed.doc.text);
        texts.fold((0, 0), |(bytes, lines), text| {
            (bytes + text.len(), lines + text.line_count())
        })
    }

    /// A view was drawn without its colours and is waiting for them:
    /// the ticks that follow get them.
    pub fn colours_owed(&self) -> bool {
        let owed = |tab: usize| self.tabs[tab].colours.owed();
        owed(self.active) || (self.split && owed(self.aside.tab))
    }

    /// A file is still being read, in any tab.
    pub fn loading(&self) -> bool {
        self.tabs.iter().any(|ed| ed.doc.is_loading())
    }

    /// Takes what has been read since the last look of every file that
    /// is still being read, waiting up to `wait` for more of the one in
    /// front. A file that turns out to be no text, or that cannot be
    /// read to its end, loses its tab, and the status line says why.
    /// Returns whether anything came.
    pub fn loads_take(&mut self, wait: Duration) -> bool {
        let mut any = false;
        let mut index = 0;
        while index < self.tabs.len() {
            let ed = &mut self.tabs[index];
            let before = ed.doc.version();
            let wait = if index == self.active {
                wait
            } else {
                Duration::ZERO
            };
            match ed.take_loaded(wait) {
                Grown::Nothing => {}
                Grown::Failed(why) => {
                    let what = match &ed.doc.path {
                        Some(_) => format!("Cannot open {}", ed.doc.name()),
                        None => "Cannot read what was piped in".to_string(),
                    };
                    self.close_tab(index, false);
                    self.warn(format!("{what}: {why}"));
                    any = true;
                    continue;
                }
                grown => {
                    any = true;
                    let now = ed.doc.version();
                    // More text at the end is no edit: a selection that
                    // is being dragged goes on.
                    if let Drag::Text { version, .. } = &mut self.drag
                        && index == self.active
                        && *version == before
                        && !matches!(grown, Grown::Changed(_))
                    {
                        *version = now;
                    }
                    self.arrive(index);
                }
            }
            index += 1;
        }
        any
    }

    /// Carries out what was wanted of tab `index` when its file had
    /// been read far enough, if it has been now.
    fn arrive(&mut self, index: usize) {
        let Some(later) = self.tabs[index].take_later() else {
            return;
        };
        self.dirty = true;
        let note = self.in_tab(index, |app| {
            let ed = app.editor_mut();
            let name = ed.doc.name();
            match later {
                Later::Place(place) => match ed.restore_place(&place) {
                    Fit::Exact => None,
                    Fit::CursorMoved => Some(format!("{name} has changed: the cursor was moved")),
                    Fit::ViewMoved => Some(format!("{name} has changed: the view was moved")),
                },
                Later::Line(line, typed) => {
                    let lines = ed.doc.text.line_count();
                    if line >= lines {
                        return Some(opener::no_line(&typed, &name, lines));
                    }
                    let at = ed.doc.text.line_to_byte(line);
                    ed.show(at..at);
                    None
                }
                Later::Hit(hit) => (!show_hit(ed, &hit))
                    .then(|| format!("{name} has changed since it was searched")),
            }
        });
        if let Some(note) = note.filter(|_| index == self.active) {
            self.note(note);
        }
    }

    /// Shows `text` in the status line until the next key press or click.
    pub fn note(&mut self, text: impl Into<String>) {
        self.message = text.into();
        self.alarm = false;
        self.dirty = true;
    }

    /// The same, for something that went wrong: shown in the warning colour.
    pub fn warn(&mut self, text: impl Into<String>) {
        self.note(text);
        self.alarm = true;
    }

    // ---- geometry ---------------------------------------------------------

    fn cell_w(&self) -> i32 {
        CELL_W * self.scale
    }

    fn line_h(&self) -> i32 {
        CELL_H * self.scale
    }

    /// The status line is reporting something that went wrong.
    #[cfg(test)]
    pub fn alarmed(&self) -> bool {
        self.alarm && !self.message.is_empty()
    }

    #[cfg(test)]
    pub fn scale(&self) -> i32 {
        self.scale
    }

    pub fn set_scale(&mut self, scale: i32) {
        self.scale = scale.clamp(1, MAX_SCALE);
        self.sync_view();
        self.editor_mut().reveal_cursor();
        self.reveal_tabs();
        self.dirty = true;
    }

    pub fn layout(&self) -> Layout {
        self.layout_of(self.focus)
    }

    /// The layout with the parts of `pane` where those of the pane that
    /// has the keys are, and the other one beside it.
    fn layout_of(&self, pane: usize) -> Layout {
        let (cw, lh) = (self.cell_w(), self.line_h());
        let (w, h) = (self.width.max(0), self.height.max(0));
        let bar = 10 + 4 * self.scale;
        let status_h = (lh + 6).min(h);
        let status = Rect::new(0, h - status_h, w, status_h);
        // The tree takes its width off the left, but never more than half.
        let panel_w = if self.tree_shown && self.tree.is_some() {
            (TREE_CELLS * cw).min(w / 2)
        } else {
            0
        };
        let panel = Rect::new(0, 0, panel_w, status.y);
        let (x, w) = (panel_w, w - panel_w);
        let tabs_h = (lh + 8).min(status.y);
        let body_y = tabs_h;
        // The results panel takes its height off the bottom of the text,
        // and above it the find bar its own: a row, or two with the one
        // for replacing.
        let results_h = if self.results.shown {
            let room = status.y - body_y;
            self.results_height(room).min(room)
        } else {
            0
        };
        let results = Rect::new(x, status.y - results_h, w, results_h);
        let find_h = if self.find.shown {
            let rows = 1 + i32::from(self.find.replacing);
            (rows * (lh + 6) + 2).min(results.y - body_y)
        } else {
            0
        };
        let find = Rect::new(x, results.y - find_h, w, find_h);
        let body_h = find.y - body_y;
        let panes = Rect::new(x, body_y, w, body_h);
        // Split, each pane has half of the room, less the line between.
        let line = i32::from(self.split).min(w);
        let half = if self.split { (w - line) / 2 } else { w };
        // The line between them goes up through the tabs: each pane has
        // its own row of them.
        let divider = Rect::new(x + half, 0, line, body_y + body_h);
        let (left, right) = (
            Rect::new(x, body_y, half, body_h),
            Rect::new(divider.right(), body_y, w - half - line, body_h),
        );
        let (here, beside) = if pane == 0 {
            (left, right)
        } else {
            (right, left)
        };
        let (x, w) = (here.x, here.w);
        let tabs = Rect::new(x, 0, w, tabs_h);
        let beside_tabs = Rect::new(beside.x, 0, beside.w, tabs_h);

        // The line numbers are as wide as those of the tab the pane shows.
        let tab = match self.split && pane != self.focus {
            true => self.tabs.get(self.aside.tab).unwrap_or(self.editor()),
            false => self.editor(),
        };
        let digits = tab.doc.lines_expected().to_string().len().max(3) as i32;
        let gutter_w = ((digits + 2) * cw).min(w);
        let vbar_w = bar.min(w - gutter_w);
        let hbar_h = bar.min(body_h);
        let map_w = minimap::width(w - gutter_w - vbar_w);
        let text = Rect::new(
            x + gutter_w,
            body_y,
            w - gutter_w - map_w - vbar_w,
            body_h - hbar_h,
        );
        Layout {
            panel,
            tree_head: Rect::new(0, 0, panel_w, tabs.h),
            // The last column of the panel is the line that divides it
            // from the rest.
            tree_list: Rect::new(0, body_y, (panel_w - 1).max(0), body_h),
            tabs,
            panes,
            beside,
            beside_tabs,
            divider,
            gutter: Rect::new(x, body_y, gutter_w, body_h),
            text,
            text_x: text.x + cw / 2,
            map: Rect::new(text.right(), body_y, map_w, body_h),
            vbar: Rect::new(text.right() + map_w, body_y, vbar_w, text.h),
            hbar: Rect::new(text.x, text.bottom(), text.w, hbar_h),
            corner: Rect::new(text.right() + map_w, text.bottom(), vbar_w, hbar_h),
            find,
            results,
            status,
        }
    }

    /// Tells the active tab how many whole lines and columns the text area
    /// holds, and first of all which pane has the keys: its cursors and
    /// its scroll position are the ones the tab works with.
    fn sync_view(&mut self) {
        let (pane, alone) = (self.focus, !self.same_in_both());
        self.editor_mut().show_in(pane, alone);
        let lay = self.layout();
        let (cw, lh, now) = (self.cell_w(), self.line_h(), self.now_ms);
        let ed = self.editor_mut();
        ed.rows = (lay.text.h / lh) as usize;
        ed.cols = ((lay.text.right() - lay.text_x).max(0) / cw) as usize;
        ed.now_ms = now;
    }

    /// After the room for the text changed: keeps everything in range.
    fn view_changed(&mut self) {
        self.drag = Drag::None;
        self.settle();
        self.clamp_tree();
        self.clamp_results();
        self.dirty = true;
    }

    /// Keeps the scroll position of the text and of the row of tabs in
    /// range, in both panes of a window that is split.
    fn settle(&mut self) {
        self.sync_view();
        self.editor_mut().scroll_by(0, 0);
        self.reveal_tabs();
    }

    /// Keeps the active tab of each pane in view in its row of tabs,
    /// after the tabs or the room for them changed.
    fn reveal_tabs(&mut self) {
        self.reveal_tab();
        if self.split {
            self.in_other_pane(App::reveal_tab);
        }
    }

    // ---- file tree geometry -------------------------------------------------

    /// The tree, when it is on show.
    fn shown_tree(&self) -> Option<&Tree> {
        self.tree.as_ref().filter(|_| self.tree_shown)
    }

    /// How many whole rows of the tree fit in the panel.
    fn tree_fit(&self) -> usize {
        (self.layout().tree_list.h / self.line_h()) as usize
    }

    /// The scroll bar of the tree, which is there only when the rows do
    /// not all fit.
    fn tree_bar(&self) -> Option<Rect> {
        let tree = self.shown_tree()?;
        let list = self.layout().tree_list;
        let w = (10 + 4 * self.scale).min(list.w);
        (tree.rows.len() > self.tree_fit()).then(|| Rect::new(list.right() - w, list.y, w, list.h))
    }

    fn clamp_tree(&mut self) {
        let fit = self.tree_fit();
        if let Some(tree) = &mut self.tree {
            tree.top = tree.top.min(tree.rows.len().saturating_sub(fit));
        }
    }

    /// The row of the tree at a pixel.
    fn tree_row_at(&self, x: i32, y: i32) -> Option<usize> {
        let tree = self.shown_tree()?;
        let list = self.layout().tree_list;
        let on_bar = self.tree_bar().is_some_and(|bar| bar.contains(x, y));
        if !list.contains(x, y) || on_bar {
            return None;
        }
        let index = tree.top + ((y - list.y) / self.line_h()) as usize;
        (index < tree.rows.len()).then_some(index)
    }

    /// A pixel on the row for `name`, a path below the tree's folder, if
    /// that row is in view. Scripts use this to click in the tree.
    pub fn tree_pixel(&self, name: &str) -> Option<(i32, i32)> {
        let tree = self.shown_tree()?;
        let index = tree.find(name)?;
        if index < tree.top || index >= tree.top + self.tree_fit() {
            return None;
        }
        let list = self.layout().tree_list;
        let lh = self.line_h();
        let (x, y) = (
            list.x + self.cell_w(),
            list.y + (index - tree.top) as i32 * lh + lh / 2,
        );
        list.contains(x, y).then_some((x, y))
    }

    /// The tree as text, for scripts: the folder's name, then the rows in
    /// view, indented as they are drawn, `>` before a closed folder and `v`
    /// before an open one.
    pub fn tree_lines(&self) -> Vec<String> {
        let Some(tree) = self.shown_tree() else {
            return vec!["(the file tree is hidden)".to_string()];
        };
        let front = self.editor().doc.real_path();
        let end = (tree.top + self.tree_fit()).min(tree.rows.len());
        let mut lines = vec![tree.root_name()];
        if tree.top > 0 {
            lines.push(format!("  ({} rows above)", grouped(tree.top as u64)));
        }
        for row in &tree.rows[tree.top..end] {
            let mark = match row.kind {
                Kind::Folder { open: false } => "> ",
                Kind::Folder { open: true } => "v ",
                Kind::File | Kind::Note { .. } => "  ",
            };
            let is_front = row.kind == Kind::File && front.as_ref() == Some(&row.path);
            lines.push(format!(
                "  {}{mark}{}{}",
                "  ".repeat(row.depth),
                row.name,
                if is_front {
                    "   <- the tab in front"
                } else {
                    ""
                }
            ));
        }
        if end < tree.rows.len() {
            let below = tree.rows.len() - end;
            lines.push(format!("  ({} rows below)", grouped(below as u64)));
        }
        lines
    }

    /// The name on a tab.
    fn tab_name(doc: &Document) -> String {
        cut_to(&doc.name(), TAB_NAME_MAX)
    }

    /// Where each tab is. A tab is its name with three cells on either
    /// side: the left ones hold the dot for unsaved changes, the right ones
    /// the cross that closes it.
    pub fn tab_spots(&self) -> Vec<TabSpot> {
        self.tab_spots_in(self.layout().tabs, self.tab_scroll)
    }

    /// Where each tab is in the tab bar `bar`, with the row of them
    /// moved left by `scroll` pixels.
    fn tab_spots_in(&self, bar: Rect, scroll: i32) -> Vec<TabSpot> {
        let (cw, lh) = (self.cell_w(), self.line_h());
        let mut x = bar.x - scroll;
        self.tabs
            .iter()
            .map(|ed| {
                let cells = App::tab_name(&ed.doc).chars().count() as i32 + 6;
                let tab = Rect::new(x, bar.y, cells * cw, bar.h);
                x = tab.right();
                let close = Rect::new(
                    tab.right() - 5 * cw / 2,
                    tab.y + (tab.h - lh) / 2,
                    2 * cw,
                    lh,
                );
                TabSpot { tab, close }
            })
            .collect()
    }

    /// The tab at a pixel, and whether the pixel is on its close cross.
    fn tab_at(&self, x: i32, y: i32) -> Option<(usize, bool)> {
        if !self.layout().tabs.contains(x, y) {
            return None;
        }
        let spots = self.tab_spots();
        let index = spots.iter().position(|spot| spot.tab.contains(x, y))?;
        Some((index, spots[index].close.contains(x, y)))
    }

    /// How far the row of tabs can be moved left.
    fn max_tab_scroll(&self) -> i32 {
        let spots = self.tab_spots();
        let total = spots.last().map_or(0, |s| s.tab.right()) - spots[0].tab.x;
        (total - self.layout().tabs.w).max(0)
    }

    /// Moves the row of tabs by the least that shows the whole active tab.
    fn reveal_tab(&mut self) {
        let lay = self.layout();
        let tab = self.tab_spots()[self.active].tab;
        let start = tab.x - lay.tabs.x + self.tab_scroll;
        let scroll = self.tab_scroll.max(start + tab.w - lay.tabs.w).min(start);
        self.tab_scroll = scroll.clamp(0, self.max_tab_scroll());
    }

    /// A pixel on tab `number` (counted from 1), or on its close cross, if
    /// that is in view. Scripts use this to click on tabs.
    pub fn tab_pixel(&self, number: usize, close: bool) -> Option<(i32, i32)> {
        self.tab_pixel_in(self.layout().tabs, self.tab_scroll, number, close)
    }

    fn tab_pixel_in(
        &self,
        bar: Rect,
        scroll: i32,
        number: usize,
        close: bool,
    ) -> Option<(i32, i32)> {
        let spots = self.tab_spots_in(bar, scroll);
        let spot = spots.get(number.checked_sub(1)?)?;
        let x = if close {
            spot.close.x + spot.close.w / 2
        } else {
            spot.tab.x + self.cell_w()
        };
        let y = spot.tab.y + spot.tab.h / 2;
        bar.contains(x, y).then_some((x, y))
    }

    /// The tab bar as text, for scripts: the names in order, the active one
    /// in brackets, a star on those with unsaved changes. In a window
    /// that is split, the bar of the left pane and that of the right
    /// one, each with the tab its pane shows in brackets.
    pub fn tab_line(&self) -> String {
        let row = |shown: usize| {
            let names: Vec<String> = self
                .tabs
                .iter()
                .enumerate()
                .map(|(i, ed)| {
                    let star = if ed.doc.modified { " *" } else { "" };
                    let name = format!("{}{star}", ed.doc.name());
                    if i == shown {
                        format!("[{name}]")
                    } else {
                        name
                    }
                })
                .collect();
            names.join("  ")
        };
        if !self.split {
            return row(self.active);
        }
        let (left, right) = match self.focus {
            0 => (self.active, self.aside.tab),
            _ => (self.aside.tab, self.active),
        };
        format!("left: {}; right: {}", row(left), row(right))
    }

    /// A pixel on tab `number` of the row of tabs over pane `pane`, both
    /// counted from 1, or on its close cross, if that is in view: for
    /// scripts to click on a tab of either pane.
    pub fn pane_tab_pixel(&self, pane: usize, number: usize, close: bool) -> Option<(i32, i32)> {
        if !self.split || !(1..=2).contains(&pane) {
            return None;
        }
        if pane - 1 == self.focus {
            self.tab_pixel(number, close)
        } else {
            let bar = self.layout().beside_tabs;
            self.tab_pixel_in(bar, self.aside.tab_scroll, number, close)
        }
    }

    /// Goes on making the picture in the minimap of pane `pane` (0 or
    /// 1), if it is not whole or the text or what is noted of its
    /// colours has moved on since. Returns whether there was anything to
    /// make.
    fn map_step(&mut self, pane: usize) -> bool {
        let map = self.layout_of(pane).map;
        if map.w == 0 {
            return false;
        }
        let tab = if pane == self.focus {
            self.active
        } else {
            self.aside.tab
        };
        // The picture of a tab that the pane has only just come to is
        // left to the frame.
        if self.map_tabs[pane] != Some(tab) {
            return false;
        }
        let App {
            tabs,
            maps,
            font,
            theme,
            ..
        } = self;
        let size = (map.w - 1, map.h);
        map_work(
            &mut maps[pane],
            &mut tabs[tab],
            font,
            theme,
            size,
            MAP_TICK_LINES,
        )
    }

    /// The same for the minimap of each pane there is.
    fn maps_step(&mut self) -> bool {
        let here = self.map_step(self.focus);
        let there = self.split && self.map_step(1 - self.focus);
        here || there
    }

    /// A minimap on show has a picture that is not whole yet.
    fn maps_pending(&self) -> bool {
        self.maps[self.focus].pending() || (self.split && self.maps[1 - self.focus].pending())
    }

    /// A pixel in the minimap of the pane that has the keys, on the row
    /// that `line` (from 1) is in, for scripts to click on; none when
    /// the pane has no minimap or the text no such line.
    pub fn map_pixel(&self, line: usize) -> Option<(i32, i32)> {
        self.map_pixel_in(self.focus, line)
    }

    /// The same for pane `pane`, counted from 1 at the left.
    pub fn pane_map_pixel(&self, pane: usize, line: usize) -> Option<(i32, i32)> {
        let panes = if self.split { 2 } else { 1 };
        (1..=panes)
            .contains(&pane)
            .then(|| self.map_pixel_in(pane - 1, line))?
    }

    fn map_pixel_in(&self, pane: usize, line: usize) -> Option<(i32, i32)> {
        let map = self.layout_of(pane).map;
        let tab = if pane == self.focus {
            self.active
        } else {
            self.aside.tab
        };
        let lines = self.tabs[tab].doc.text.line_count();
        let line = line.checked_sub(1).filter(|&line| line < lines)?;
        let row = Rows::new(lines, map.h).row_of(line) as i32;
        (map.w > 0 && row < map.h).then(|| (map.x + map.w / 2, map.y + row))
    }

    /// The minimaps in words, for scripts: of each pane how big its
    /// minimap is, how the lines of the text fit into it, and which of
    /// its rows are marked for the lines on screen.
    pub fn map_line(&mut self) -> String {
        let pane = |app: &mut App| {
            let map = app.layout().map;
            if map.w == 0 {
                return "none".to_string();
            }
            let ed = app.editor();
            let lines = ed.doc.text.line_count();
            let fit = Rows::new(lines, map.h);
            let pitch = match fit.pitch() {
                0 => format!("{:.1} lines a row", lines as f64 / map.h as f64),
                1 => "1 row a line".to_string(),
                rows => format!("{rows} rows a line"),
            };
            let (off, len) = fit.window(ed.top, ed.rows);
            format!(
                "{} by {}, {pitch}, lines {} to {} at rows {} to {}",
                map.w - 1,
                map.h,
                ed.top + 1,
                (ed.top + ed.rows).min(lines),
                off + 1,
                off + len
            )
        };
        self.sync_view();
        if !self.split {
            return pane(self);
        }
        let here = pane(self);
        let there = self.in_other_pane(pane);
        let (left, right) = if self.focus == 0 {
            (here, there)
        } else {
            (there, here)
        };
        format!("left: {left}; right: {right}")
    }

    /// The text position at a pixel: the nearest gap between characters,
    /// or with `under` the character the pixel is on. With `within_view` a
    /// pixel outside the text area counts as the nearest one inside it.
    fn offset_at_pixel(&self, x: i32, y: i32, under: bool, within_view: bool) -> usize {
        let lay = self.layout();
        let (cw, lh) = (self.cell_w(), self.line_h());
        let ed = self.editor();
        let (mut x, mut y) = (x, y);
        if within_view {
            x = x.clamp(
                lay.text_x,
                lay.text_x.max(lay.text_x + ed.cols as i32 * cw - 1),
            );
            y = y.clamp(
                lay.text.y,
                lay.text.y.max(lay.text.y + ed.rows as i32 * lh - 1),
            );
        }
        let last_line = ed.doc.text.line_count() as i64 - 1;
        let row = ed.top as i64 + (y - lay.text.y).div_euclid(lh) as i64;
        if row > last_line {
            // Below the last line there is only the end of the text.
            return ed.doc.text.len();
        }
        let line = row.max(0) as usize;
        // Pixels from the start of the line, whatever part of it is in view.
        let along = (ed.left as i64 * cw as i64 + (x - lay.text_x) as i64).max(0) as usize;
        if under {
            ed.offset_of_cell(line, along / cw as usize)
        } else {
            ed.offset_near(line, along, cw as usize)
        }
    }

    /// The pixel at the left edge of column `col` on line `line` (both
    /// counted from 1), if that place is in view. Scripts use this to click
    /// on text without knowing the layout.
    pub fn cell_to_pixel(&self, line: usize, col: usize) -> Option<(i32, i32)> {
        let lay = self.layout();
        let ed = self.editor();
        let (line, col) = (line.checked_sub(1)?, col.checked_sub(1)?);
        if line < ed.top || line >= ed.top + ed.rows || col < ed.left || col >= ed.left + ed.cols {
            return None;
        }
        let x = lay.text_x + (col - ed.left) as i32 * self.cell_w();
        let y = lay.text.y + (line - ed.top) as i32 * self.line_h() + self.line_h() / 2;
        Some((x, y))
    }

    fn vthumb(&self, lay: &Layout) -> (i32, i32) {
        thumb(
            lay.vbar.h,
            self.editor().rows,
            self.editor().doc.text.line_count(),
            self.editor().top,
        )
    }

    /// Where the mark of what is on screen is in the minimap `lay.map`:
    /// how far down it, and how high.
    fn map_window(&self, lay: &Layout) -> (i32, i32) {
        let ed = self.editor();
        let fit = Rows::new(ed.doc.text.line_count(), lay.map.h);
        let (off, len) = fit.window(ed.top, ed.rows);
        (off as i32, len as i32)
    }

    fn hthumb(&self, lay: &Layout) -> (i32, i32) {
        thumb(
            lay.hbar.w,
            self.editor().cols,
            self.editor().content_cols(),
            self.editor().left,
        )
    }

    // ---- what the window around us needs to know ---------------------------

    pub fn title(&self) -> String {
        let doc = &self.editor().doc;
        format!(
            "{}{} - minicode",
            if doc.modified { "*" } else { "" },
            doc.name()
        )
    }

    pub fn pointer(&self) -> Pointer {
        let (x, y) = self.mouse;
        let on_text = self.layout().text.contains(x, y)
            || (self.split && self.layout_of(1 - self.focus).text.contains(x, y));
        if on_text && !self.opener_at(x, y) {
            Pointer::Text
        } else {
            Pointer::Arrow
        }
    }

    pub fn set_time(&mut self, ms: u64) {
        self.now_ms = ms;
    }

    pub fn time(&self) -> u64 {
        self.now_ms
    }

    /// Where the mouse was last seen.
    pub fn mouse(&self) -> (i32, i32) {
        self.mouse
    }

    /// How long the window may sleep before the next `Tick` is due; `None`
    /// when nothing happens until there is input.
    pub fn wait_ms(&self) -> Option<u64> {
        let wait = if self.autoscrolling() {
            Some(AUTOSCROLL_MS)
        } else if self.blink {
            Some(BLINK_MS - self.now_ms.saturating_sub(self.last_input_ms) % BLINK_MS)
        } else {
            None
        };
        // The threads that search the folder, list its files and read a
        // big file do not wake the window; the window looks in on them.
        let look = match (
            self.opener_listing(),
            self.loading(),
            self.folder_searching(),
        ) {
            (true, _, _) => OPENER_POLL_MS,
            (false, true, _) => LOAD_POLL_MS,
            (false, false, true) => RESULTS_POLL_MS,
            (false, false, false) => return wait,
        };
        Some(wait.map_or(look, |ms| ms.min(look)))
    }

    pub fn needs_redraw(&self) -> bool {
        self.dirty
    }

    /// How many bytes of text have been read for colouring and for the
    /// typing help so far, in all tabs; for timing reports.
    pub fn colour_read(&self) -> u64 {
        self.tabs.iter().map(|tab| tab.colours.read).sum()
    }

    /// There is colouring or searching left to do in the tab in front,
    /// colouring in the tab of the other pane, whose minimap waits for
    /// it, or a minimap whose picture is not whole. Each `Tick` does a
    /// slice of these: the window should not sleep but come back for the
    /// next slice as soon as it has looked for input.
    pub fn has_work(&self) -> bool {
        let beside = self.split && self.tabs[self.aside.tab].colours.pending();
        self.editor().colours.pending() || beside || self.searching() || self.maps_pending()
    }

    /// The find bar's search has not been through the whole text yet, or
    /// it is replacing every hit and has not done them all.
    pub fn searching(&self) -> bool {
        self.editor().found.pending() || self.find.job.is_some()
    }

    /// Every hit is being replaced, and the new text is not in place yet.
    pub fn replacing(&self) -> bool {
        self.find.job.is_some()
    }

    /// How many bytes of text the find bar's searches have read so far;
    /// for timing reports.
    pub fn find_read(&self) -> u64 {
        self.tabs.iter().map(|tab| tab.found.read).sum()
    }

    fn caret_on(&self) -> bool {
        !self.blink || (self.now_ms.saturating_sub(self.last_input_ms) / BLINK_MS).is_multiple_of(2)
    }

    /// Which half of which cell of the text area a pixel is in, counted
    /// from the top left of the area: a mouse that stays in one points
    /// at the same gap between characters and at the same character.
    fn half_cell(&self, x: i32, y: i32) -> (i32, i32) {
        let lay = self.layout();
        (
            (2 * (x - lay.text_x)).div_euclid(self.cell_w()),
            (y - lay.text.y).div_euclid(self.line_h()),
        )
    }

    /// A text selection is being dragged with the mouse outside the whole
    /// lines and columns in view. A line cut off by the bottom edge counts
    /// as outside, so that dragging onto it brings it in. A button that
    /// went down out there is no drag until the mouse has moved.
    fn autoscrolling(&self) -> bool {
        let lay = self.layout();
        let ed = self.editor();
        let whole = Rect::new(
            lay.text_x,
            lay.text.y,
            ed.cols as i32 * self.cell_w(),
            ed.rows as i32 * self.line_h(),
        );
        matches!(self.drag, Drag::Text { still: None, .. })
            && !whole.contains(self.mouse.0, self.mouse.1)
    }

    // ---- input ------------------------------------------------------------

    pub fn handle(&mut self, event: Event) {
        self.sync_view();
        let at_tick = matches!(event, Event::Tick);
        match event {
            Event::Key { key, mods } => {
                let armed = self.begin_input();
                self.opener.clicked_shut = false;
                if self.prompt.is_some() {
                    self.prompt_key(key, mods);
                } else if self.opener.shown {
                    self.opener_key(key, mods);
                } else if !self.results_key(key, mods) && !self.find_key(key, mods) {
                    // A key for the text: the cursor is where the user
                    // puts it, not at a hit still being looked for.
                    self.find.wanted = None;
                    self.key(key, mods, armed);
                }
            }
            Event::Text(text) => {
                self.begin_input();
                let text: String = text.chars().filter(|c| !c.is_control()).collect();
                match &mut self.prompt {
                    _ if text.is_empty() => {}
                    Some(prompt) => {
                        prompt.replace_armed = false;
                        prompt.field.insert(&text);
                    }
                    None if self.opener.shown => self.opener_type(&text),
                    None if self.results.shown && self.results.focus => self.results_type(&text),
                    None if self.find.shown && self.find.focus => self.find_type(&text),
                    None => {
                        self.find.wanted = None;
                        self.editor_mut().type_text(&text);
                    }
                }
            }
            Event::MouseDown {
                x,
                y,
                button,
                clicks,
                mods,
            } => {
                // As the status line is now: a message or a file name
                // that is in their place goes with this very click.
                let on_ends = [self.line_ends_spot(), self.ends_held]
                    .into_iter()
                    .flatten()
                    .find(|spot| spot.contains(x, y));
                let armed = self.begin_input();
                self.mouse = (x, y);
                // A click anywhere drops a file name that was being typed.
                self.prompt = None;
                // Only a click of its own confirms closing a tab with unsaved
                // changes, not the second half of a double click.
                let armed = Armed {
                    close: armed.close && clicks <= 1,
                    ..armed
                };
                // The opener is over everything else: a click on it is
                // its own, and one beside it closes it and then does
                // what it does without it. When a click on a row has
                // opened a file, the second click of a double click
                // does nothing.
                let on_opener = self.opener_at(x, y);
                let after_opener = std::mem::take(&mut self.opener.clicked_shut) && clicks > 1;
                if self.opener.shown && !on_opener {
                    self.close_opener(false);
                }
                match button {
                    _ if after_opener => {}
                    Button::Left if on_opener => self.opener_click(x, y, clicks),
                    _ if on_opener => {}
                    Button::Left if on_ends.is_some() => {
                        self.convert_line_ends();
                        self.ends_held = on_ends;
                    }
                    Button::Left => self.mouse_down(x, y, clicks, mods, armed),
                    Button::Middle => {
                        // A tab in the row of either pane.
                        let tab = match self.tab_at(x, y) {
                            None if self.layout().beside_tabs.contains(x, y) => {
                                self.in_other_pane(|app| app.tab_at(x, y))
                            }
                            tab => tab,
                        };
                        if let Some((index, _)) = tab {
                            self.close_tab(index, armed.close);
                        }
                    }
                    Button::Right => {}
                }
            }
            Event::MouseUp { x, y, button } => {
                self.mouse = (x, y);
                if button == Button::Left {
                    self.drag = Drag::None;
                }
            }
            Event::MouseMove { x, y } => {
                self.mouse = (x, y);
                if self.ends_held.is_some_and(|spot| !spot.contains(x, y)) {
                    self.ends_held = None;
                }
                self.mouse_drag(true);
            }
            Event::Wheel { dx, dy, mods } => {
                self.ends_held = None;
                self.tabs[self.active].later = None;
                if mods.ctrl {
                    self.set_scale(self.scale + dy.signum());
                } else if self.opener_at(self.mouse.0, self.mouse.1) {
                    self.opener_wheel(dy);
                } else if self.layout().panel.contains(self.mouse.0, self.mouse.1) {
                    // Over the file tree the wheel moves its rows.
                    if let Some(tree) = &mut self.tree {
                        let top = tree.top as i64 - (dy * WHEEL_LINES) as i64;
                        tree.top = top.max(0) as usize;
                    }
                    self.clamp_tree();
                } else if self.layout().results.contains(self.mouse.0, self.mouse.1) {
                    self.results_wheel(dy);
                } else if self.layout().tabs.contains(self.mouse.0, self.mouse.1) {
                    // Over the tab bar the wheel moves the row of tabs.
                    let by = (dx - dy) * WHEEL_COLS * self.cell_w();
                    self.tab_scroll = (self.tab_scroll + by).clamp(0, self.max_tab_scroll());
                } else if self
                    .layout()
                    .beside_tabs
                    .contains(self.mouse.0, self.mouse.1)
                {
                    let by = (dx - dy) * WHEEL_COLS * self.cell_w();
                    self.in_other_pane(|app| {
                        app.tab_scroll = (app.tab_scroll + by).clamp(0, app.max_tab_scroll());
                    });
                } else {
                    let (lines, cols) = if mods.shift {
                        (0, (-dy * WHEEL_COLS) as isize)
                    } else {
                        ((-dy * WHEEL_LINES) as isize, (dx * WHEEL_COLS) as isize)
                    };
                    // The wheel moves the pane it is over, and leaves
                    // the keys where they are.
                    if self.layout().beside.contains(self.mouse.0, self.mouse.1) {
                        self.in_other_pane(|app| app.editor_mut().scroll_by(lines, cols));
                    } else {
                        self.editor_mut().scroll_by(lines, cols);
                    }
                }
            }
            Event::Resize { w, h } => {
                self.ends_held = None;
                self.width = w;
                self.height = h;
                self.settle();
                self.clamp_tree();
                self.clamp_results();
            }
            Event::Redraw => {}
            Event::Tick => {
                // What a line starts inside of is worked out ahead for
                // the whole text, so that a jump to any part of it finds
                // its colours ready. Nothing in view changes by it.
                let ed = &mut self.tabs[self.active];
                ed.colours.catch_up(&ed.doc, SLICE_BYTES);
                // With one exception: a view that was drawn without
                // colours, because the reading was too far from it
                // for a frame, gets them when it has got there.
                let mut reached = ed.colours_reached();
                if self.split && !self.same_in_both() {
                    let ed = &mut self.tabs[self.aside.tab];
                    ed.colours.catch_up(&ed.doc, SLICE_BYTES);
                    reached |= ed.colours_reached();
                }
                // The find bar's search goes on in the same way.
                let mut found_more = self.find_work() || reached;
                // And so does the making of the pictures in the minimaps:
                // of what a frame left to make, and of what has since
                // been learnt about the colours of text out of view.
                found_more |= self.maps_step();
                // What the search of the folder has found since is taken
                // from its thread.
                found_more |= self.results_take(Duration::ZERO);
                // And the files of the folder from the thread that
                // lists them for the opener.
                found_more |= self.opener_take(Duration::ZERO);
                // And more of a file that is still being read.
                found_more |= self.loads_take(Duration::ZERO);
                if self.autoscrolling()
                    && self.now_ms.saturating_sub(self.last_autoscroll_ms) >= AUTOSCROLL_MS
                {
                    self.last_autoscroll_ms = self.now_ms;
                    self.mouse_drag(false);
                } else if !found_more && self.caret_on() == self.caret_drawn {
                    return;
                }
            }
            Event::CloseRequest => {
                self.prompt = None;
                let armed = self.quit_armed;
                self.ask_to_quit(armed);
            }
        }
        // Whatever this did to the text, the tabs or the find bar, the
        // bar's search is of the text in front as it is now.
        self.find_keep_up(at_tick);
        self.dirty = true;
        for ed in &mut self.tabs {
            if std::mem::take(&mut ed.refused) {
                let name = ed.doc.name();
                self.message =
                    format!("{name} is still being read: it can be edited when it is all here");
                self.alarm = false;
            }
        }
    }

    /// Common start of anything the user does on purpose. Returns what was
    /// waiting to be confirmed; anything but the confirmation cancels it.
    fn begin_input(&mut self) -> Armed {
        self.last_input_ms = self.now_ms;
        self.message.clear();
        self.ends_held = None;
        // The cursor is where the user puts it, not where it was to go
        // once the file had been read that far.
        self.tabs[self.active].later = None;
        if self.find.job.take().is_some() {
            self.note("Replace all was stopped");
        }
        Armed {
            quit: std::mem::take(&mut self.quit_armed),
            close: std::mem::take(&mut self.close_armed),
        }
    }

    fn key(&mut self, key: Key, mods: Mods, armed: Armed) {
        if mods.alt {
            let down = key == Key::Down;
            match (mods.ctrl, mods.shift, key) {
                // Ctrl+Alt+Down and Up: a cursor more, a line down or up.
                (true, false, Key::Down | Key::Up) => {
                    if !self.editor_mut().add_cursors(down) {
                        self.note(if down {
                            "No place below for another cursor"
                        } else {
                            "No place above for another cursor"
                        });
                    }
                }
                // Alt+Down and Up: the lines of the cursors, a line down
                // or up.
                (false, false, Key::Down | Key::Up) => {
                    if !self.editor_mut().move_lines(down) {
                        self.note(if down {
                            "Nothing moved: the last line cannot go down"
                        } else {
                            "Nothing moved: the first line cannot go up"
                        });
                    }
                }
                _ => {}
            }
            return;
        }
        let (ctrl, shift) = (mods.ctrl, mods.shift);
        let ed = &mut self.tabs[self.active];
        match key {
            Key::Left => ed.move_cursors(if ctrl { Motion::WordLeft } else { Motion::Left }, shift),
            Key::Right => ed.move_cursors(
                if ctrl {
                    Motion::WordRight
                } else {
                    Motion::Right
                },
                shift,
            ),
            Key::Up if ctrl => ed.scroll_by(-1, 0),
            Key::Down if ctrl => ed.scroll_by(1, 0),
            Key::Up => ed.move_cursors(Motion::Up, shift),
            Key::Down => ed.move_cursors(Motion::Down, shift),
            Key::Home => ed.move_cursors(if ctrl { Motion::DocStart } else { Motion::Home }, shift),
            Key::End => ed.move_cursors(if ctrl { Motion::DocEnd } else { Motion::End }, shift),
            Key::PageUp => ed.move_cursors(Motion::PageUp, shift),
            Key::PageDown => ed.move_cursors(Motion::PageDown, shift),
            Key::Enter => ed.newline(),
            Key::Backspace if ctrl => ed.delete_word_left(),
            Key::Backspace => ed.backspace(),
            Key::Delete if shift => self.cut(),
            Key::Delete if ctrl => ed.delete_word_right(),
            Key::Delete => ed.delete_forward(),
            Key::Tab if ctrl => self.next_tab(!shift),
            Key::Tab if shift => ed.outdent(),
            Key::Tab => ed.indent(),
            Key::Insert if ctrl => self.copy(),
            Key::Insert if shift => self.paste(),
            // Esc leaves one cursor of several, and then drops what is
            // selected.
            Key::Escape if ed.sels.len() > 1 => ed.keep_one(),
            Key::Escape => ed.collapse(),
            Key::F(3) => self.find_step(!shift),
            Key::F(6) => self.next_pane(),
            Key::Char('\\') if ctrl => self.toggle_split(),
            Key::Char('=' | '+') if ctrl => self.set_scale(self.scale + 1),
            Key::Char('-') if ctrl => self.set_scale(self.scale - 1),
            Key::Char('0') if ctrl => self.set_scale(1),
            Key::Char('s') if ctrl && shift => self.ask_save_as(),
            Key::Char('z') if ctrl && shift => self.redo(),
            Key::Char('d') if ctrl && shift => ed.duplicate_lines(),
            Key::Char('f') if ctrl && shift => self.open_results(),
            Key::Char('/') if ctrl => {
                if !ed.toggle_comment() {
                    self.note("Plain text has no comments to make of these lines");
                }
            }
            Key::Char(c) if ctrl && !shift => match c {
                'a' => ed.select_all(),
                'd' => self.select_next(),
                'c' => self.copy(),
                'x' => self.cut(),
                'v' => self.paste(),
                's' => self.save(),
                'z' => self.undo(),
                'y' => self.redo(),
                'n' => self.new_tab(),
                'b' => self.toggle_tree(),
                'f' => self.open_find(false),
                'h' => self.open_find(true),
                'p' => self.open_opener(false),
                'g' => self.open_opener(true),
                't' => self.switch_theme(),
                'w' => self.close_tab(self.active, armed.close),
                'q' => self.ask_to_quit(armed.quit),
                _ => {}
            },
            _ => {}
        }
    }

    /// Ctrl+D: the next place with the selected text is selected too.
    fn select_next(&mut self) {
        match self.editor_mut().select_next() {
            Next::Words | Next::Added => {}
            Next::NoWord => self.note("No word at the cursor to select"),
            Next::Nowhere => self.note("Nothing more to select: the text is nowhere else"),
            Next::Blocked => {
                self.note("Nothing more to select: elsewhere the text runs into a selection")
            }
        }
    }

    /// Ctrl+Z: takes back the last step of editing in the active tab.
    fn undo(&mut self) {
        if !self.editor_mut().undo() {
            self.note("Nothing to undo");
        }
    }

    /// Ctrl+Y or Ctrl+Shift+Z: does again what was last taken back.
    fn redo(&mut self) {
        if !self.editor_mut().redo() {
            self.note("Nothing to redo");
        }
    }

    // ---- themes -----------------------------------------------------------

    /// Says which theme file to read, if any, which of its two themes to
    /// use, and where to keep that choice when it changes. Reads the
    /// file. Returns where the themes now come from, which tells whether
    /// the file could be used.
    pub fn set_themes(
        &mut self,
        themes_file: Option<PathBuf>,
        which: Which,
        settings_file: Option<PathBuf>,
    ) -> &Source {
        self.themes_file = themes_file;
        self.settings_file = settings_file;
        self.which_theme = which;
        self.read_themes();
        &self.theme_source
    }

    /// Reads the theme file and takes the colours of the theme in use
    /// from it, or from the built-in themes if it cannot be used.
    fn read_themes(&mut self) {
        let (themes, source) = theme::load(self.themes_file.as_deref());
        self.theme = themes.get(self.which_theme);
        self.theme_source = source;
        self.dirty = true;
    }

    /// Writes what is remembered from one run to the next where it is
    /// kept, if this run keeps it.
    fn keep_settings(&self) -> Result<(), String> {
        match &self.settings_file {
            Some(file) => Settings {
                theme: self.which_theme,
                find_files: self.kept_find_files.clone(),
            }
            .save(file),
            None => Ok(()),
        }
    }

    /// Ctrl+T: the other theme. The theme file is read again for it, so
    /// that this is also how a change made to the file comes into the
    /// window, and the choice is kept for the next start at once.
    fn switch_theme(&mut self) {
        self.which_theme = self.which_theme.other();
        self.read_themes();
        let kept = self.keep_settings();
        let words = self.theme_line();
        if let Err(why) = kept {
            self.warn(format!("{words}. It will not be remembered: {why}"));
        } else if matches!(self.theme_source, Source::Broken(..)) {
            self.warn(words);
        } else {
            self.note(words);
        }
    }

    /// Which theme is in use and where it comes from, in words for the
    /// status line: "Dark theme, built in".
    pub fn theme_line(&self) -> String {
        let mut words = format!(
            "{} theme, {}",
            self.which_theme.name(),
            self.theme_source.words()
        );
        words[..1].make_ascii_uppercase();
        words
    }

    // ---- tabs -------------------------------------------------------------

    /// Makes tab `index` the active one: the one that the pane with the
    /// keys shows. The other pane of a window that is split goes on
    /// showing what it shows. The tab left behind keeps its cursor and
    /// scroll position, since those live in its `Editor`.
    pub fn switch_to(&mut self, index: usize) {
        if index != self.active {
            // What is typed after coming back is a new step of undo.
            self.editor_mut().seal_undo();
            // Only the tab in front is searched; the one that comes to
            // the front is searched from its top.
            self.editor_mut().found.clear();
            self.find.wanted = None;
            self.active = index;
            self.drag = Drag::None;
            self.sync_view();
            // The window may have changed size since this tab was in front.
            self.editor_mut().scroll_by(0, 0);
        }
        self.reveal_tab();
        self.dirty = true;
    }

    // ---- the two panes ----------------------------------------------------

    /// Ctrl+\: splits the window into two panes side by side, each with
    /// its own row of tabs, its own cursors and its own scroll position;
    /// or, split already, makes it whole again. The new pane starts as
    /// the one it was split from, on the same tab, and gets the keys. Of
    /// two panes, the one that has the keys is the one that stays, with
    /// the tab it shows.
    fn toggle_split(&mut self) {
        if self.split {
            let stays = self.focus;
            for ed in &mut self.tabs {
                if ed.has_other() && ed.pane() != stays {
                    ed.flip();
                }
                ed.close_other();
            }
            self.split = false;
            self.focus = 0;
        } else {
            self.editor_mut().seal_undo();
            self.split = true;
            self.focus = 1;
            self.aside = Aside {
                tab: self.active,
                tab_scroll: self.tab_scroll,
            };
        }
        self.find.wanted = None;
        self.view_changed();
    }

    /// Both panes of a window that is split show the same tab.
    fn same_in_both(&self) -> bool {
        self.split && self.aside.tab == self.active
    }

    /// The two panes change places: what was the other pane's own is in
    /// the fields for the pane that has the keys, and the other way
    /// round. `sync_view` has to follow.
    fn swap_panes(&mut self) {
        self.focus = 1 - self.focus;
        std::mem::swap(&mut self.active, &mut self.aside.tab);
        std::mem::swap(&mut self.tab_scroll, &mut self.aside.tab_scroll);
    }

    /// F6: the keys go to the other pane.
    fn next_pane(&mut self) {
        if self.split {
            self.focus_pane(1 - self.focus);
        } else {
            self.note("One pane: Ctrl+\\ splits the window in two");
        }
    }

    /// Gives the keys to `pane`, with its cursors where they were left.
    fn focus_pane(&mut self, pane: usize) {
        if !self.split || pane == self.focus {
            return;
        }
        // What is typed after coming back is a new step of undo.
        self.editor_mut().seal_undo();
        if !self.same_in_both() {
            // As when the tab is changed: only the text in front is
            // searched, and the one that comes to the front from its top.
            self.editor_mut().found.clear();
        }
        self.find.wanted = None;
        self.drag = Drag::None;
        self.swap_panes();
        self.sync_view();
        self.editor_mut().scroll_by(0, 0);
        self.dirty = true;
    }

    /// Does `work` with the pane that does not have the keys in the
    /// place of the one that has: its tab, its cursors, its scroll
    /// position and its part of the window. Nothing else changes hands.
    fn in_other_pane<T>(&mut self, work: impl FnOnce(&mut App) -> T) -> T {
        self.swap_panes();
        self.sync_view();
        self.editor_mut().scroll_by(0, 0);
        let done = work(self);
        self.swap_panes();
        self.sync_view();
        done
    }

    /// The two panes in words, for scripts: which lines each shows, where
    /// its cursor is, and which of them has the keys.
    pub fn panes_line(&mut self) -> String {
        let pane = |app: &mut App| {
            let ed = app.editor();
            let (line, col) = ed.line_col(ed.cursor().head);
            let last = (ed.top + ed.rows).min(ed.doc.text.line_count());
            format!(
                "lines {} to {}, cursor at {}:{}",
                ed.top + 1,
                last,
                line + 1,
                col + 1
            )
        };
        if !self.split {
            return format!("one pane: {}", pane(self));
        }
        self.sync_view();
        let here = pane(self);
        let there = self.in_other_pane(pane);
        let (left, right) = if self.focus == 0 {
            (here, there)
        } else {
            (there, here)
        };
        let keys = ["left", "right"][self.focus];
        format!("two panes, keys in the {keys} one; left: {left}; right: {right}")
    }

    /// The middle of the text of pane `number`, counted from 1 at the
    /// left, for scripts to click on; none when there is no such pane.
    pub fn pane_pixel(&self, number: usize) -> Option<(i32, i32)> {
        let panes = if self.split { 2 } else { 1 };
        if number == 0 || number > panes {
            return None;
        }
        let text = self.layout_of(number - 1).text;
        (text.w > 0 && text.h > 0).then(|| (text.x + text.w / 2, text.y + text.h / 2))
    }

    /// Ctrl+Tab and Ctrl+Shift+Tab: the tab to the right or left, going
    /// round at the ends.
    fn next_tab(&mut self, forward: bool) {
        let count = self.tabs.len();
        let step = if forward { 1 } else { count - 1 };
        self.switch_to((self.active + step) % count);
    }

    /// Opens an empty text without a file name in a new tab at the right end.
    fn new_tab(&mut self) {
        self.tabs.push(Editor::new(Document::empty()));
        self.switch_to(self.tabs.len() - 1);
    }

    /// Closes tab `index`. One with unsaved changes is shown and the
    /// status line asks first; `armed` says this is the request repeated.
    /// Closing the last tab leaves an empty one in its place.
    fn close_tab(&mut self, index: usize, armed: bool) {
        if self.tabs[index].doc.modified && !(armed && index == self.active) {
            self.switch_to(index);
            self.close_armed = true;
            // What to press comes first and the name last: the window as
            // it opens has 60 cells for this at zoom 2, and a line that
            // is too long is cut at its end.
            self.warn(format!(
                "Ctrl+W again closes without saving, Ctrl+S saves {}",
                self.tabs[index].doc.name()
            ));
            return;
        }
        self.tabs.remove(index);
        self.find.wanted = None;
        if self.tabs.is_empty() {
            self.tabs.push(Editor::new(Document::empty()));
        }
        // Closing the tab that a pane shows moves that pane to the one
        // that takes its place.
        let last = self.tabs.len() - 1;
        let next = |tab: usize| if index < tab { tab - 1 } else { tab.min(last) };
        self.active = next(self.active);
        self.aside.tab = next(self.aside.tab);
        self.drag = Drag::None;
        self.settle();
    }

    // ---- file tree --------------------------------------------------------

    /// Ctrl+B: hides the file tree, or shows it again as the folder is now.
    fn toggle_tree(&mut self) {
        if self.tree.is_none() {
            return;
        }
        self.tree_shown = !self.tree_shown;
        if self.tree_shown {
            self.refresh_tree();
        }
        self.view_changed();
    }

    /// Reads the folders that are open in the tree again.
    fn refresh_tree(&mut self) {
        if let Some(tree) = &mut self.tree {
            tree.refresh();
        }
        self.clamp_tree();
    }

    /// A click on row `index` of the tree: a folder opens or closes, a
    /// file opens in a tab.
    fn tree_click(&mut self, index: usize) {
        let Some(row) = self.tree.as_ref().and_then(|tree| tree.rows.get(index)) else {
            return;
        };
        match row.kind {
            Kind::Folder { .. } => {
                let name = row.name.clone();
                let problem = self.tree.as_mut().and_then(|tree| tree.toggle(index));
                if let Some(why) = problem {
                    self.warn(format!("Cannot open the folder {name}: {why}"));
                }
                self.clamp_tree();
            }
            Kind::File => {
                let path = row.path.clone();
                self.open_file(&path);
            }
            Kind::Note { .. } => {}
        }
    }

    /// Shows the file at `path`: in the tab that has it, if one does, and
    /// otherwise in a new tab. The file has to be there; when it cannot be
    /// opened the status line says why and no tab is made.
    pub fn open_file(&mut self, path: &Path) {
        if let Some(index) = self.tab_with(path) {
            self.switch_to(index);
            return;
        }
        match Document::open_existing(path) {
            Ok(doc) => {
                // An empty text that was never given a name or typed into
                // makes way for the file; anything else keeps its tab.
                let front = &self.editor().doc;
                let unused = front.path.is_none() && !front.modified && !front.is_loading();
                if unused && front.text.len() == 0 {
                    self.tabs[self.active] = Editor::new(doc);
                    self.view_changed();
                } else {
                    self.tabs.push(Editor::new(doc));
                    self.switch_to(self.tabs.len() - 1);
                }
            }
            Err(why) => {
                let name = path.file_name().unwrap_or(path.as_os_str());
                self.warn(format!("Cannot open {}: {why}", name.to_string_lossy()));
                // The file was listed, so the list is out of date.
                self.refresh_tree();
            }
        }
    }

    // ---- the find bar -----------------------------------------------------

    /// What the find bar asks for in the tab in front: nothing while it
    /// is closed or empty.
    fn find_query(&self) -> Option<Query> {
        let find = &self.find;
        (find.shown && !find.field.text.is_empty()).then(|| Query {
            text: find.field.text.clone(),
            case: find.case,
            word: find.word,
            regex: find.regex,
        })
    }

    /// Tells the search of the tab in front what the bar asks for, which
    /// also brings it up to date with the text of the tab as it is now.
    fn find_follow(&mut self) {
        let query = self.find_query();
        let ed = &mut self.tabs[self.active];
        ed.found.set(&ed.doc.text, query.as_ref());
    }

    /// Searches up to `budget` more bytes, and goes to the hit that was
    /// asked for if it is known by now.
    fn find_search(&mut self, budget: usize) {
        self.find_follow();
        self.tabs[self.active].found.work(budget);
        self.find_settle();
    }

    /// After every key and click: the search is of the text in front as
    /// it is now, and the start of that text has been searched. For a
    /// file of ordinary size that is all of it, so its hits are complete
    /// before the next frame; the rest of a long one is left to `Tick`.
    /// The same goes for replacing every hit, except at a `Tick`, which
    /// has done its slice of that (`at_tick`).
    fn find_keep_up(&mut self, at_tick: bool) {
        self.find_follow();
        if !at_tick {
            self.replace_work(FIND_FIRST_BYTES);
        }
        let start = FIND_FIRST_BYTES.saturating_sub(self.editor().found.upto());
        self.find_search(start);
        // What is wrong with a pattern stands in the bar where the count
        // would. If there is no room for all of it there, the status
        // line has it too.
        if self.message.is_empty()
            && self.prompt.is_none()
            && let Some(error) = self.editor().found.error()
        {
            let spots = self.find_spots(&self.layout());
            let room = (spots.count_end - spots.count_x) / self.cell_w();
            if error.chars().count() as i32 > room {
                let error = error.to_string();
                self.warn(error);
            }
        }
    }

    /// A slice of the search, or of replacing every hit, at a `Tick`.
    /// Returns whether the window is to be drawn again for it: when it
    /// has come to its end or has gone to a hit, and now and then to show
    /// the count growing.
    fn find_work(&mut self) -> bool {
        if !self.searching() {
            return false;
        }
        let before = self.editor().cursor();
        self.find_search(FIND_SLICE_BYTES);
        self.replace_work(FIND_SLICE_BYTES);
        let due = self.now_ms.saturating_sub(self.find.progress_ms) >= FIND_PROGRESS_MS;
        if due {
            self.find.progress_ms = self.now_ms;
        }
        due || !self.searching() || self.editor().cursor() != before
    }

    /// Goes to the hit that is wanted, if the search has got far enough
    /// to know which one that is: selects it and brings it into view.
    fn find_settle(&mut self) {
        let Some(wanted) = self.find.wanted else {
            return;
        };
        let ed = &mut self.tabs[self.active];
        let (hits, done) = (ed.found.hits(), !ed.found.pending());
        let last = hits.len().checked_sub(1);
        let hit = match wanted {
            Wanted::From(from) => match hits.partition_point(|&hit| hit < from) {
                index if index < hits.len() => Some(index),
                // None from there on: round to the first of all.
                _ if done => last.map(|_| 0),
                _ => return,
            },
            Wanted::Before(before) => {
                if !done && ed.found.upto() < before {
                    return;
                }
                match hits.partition_point(|&hit| hit < before).checked_sub(1) {
                    Some(index) => Some(index),
                    // None before there: round to the last of all.
                    None if done => last,
                    None => return,
                }
            }
        };
        self.find.wanted = None;
        if let Some(hit) = hit {
            let range = ed.found.hit(hit);
            ed.show(range);
        }
    }

    /// The line the cursor is on is in view.
    fn cursor_in_view(&self) -> bool {
        let ed = self.editor();
        let (line, _) = ed.line_col(ed.cursor().head);
        line >= ed.top && line < ed.top + ed.rows
    }

    /// After the bar came, went or changed its height, which it takes
    /// off the last lines of the view: the cursor is not left behind it
    /// if it was in view before.
    fn bar_resized(&mut self, in_view: bool) {
        self.view_changed();
        if in_view {
            self.editor_mut().reveal_cursor();
        }
    }

    /// Ctrl+F: opens the find bar, or goes back to it, with all of its
    /// text picked out so that typing replaces it. What is selected in
    /// the text, if it is within one line, is what the bar asks for.
    /// Ctrl+H is the same with the row for replacing (`replace`).
    fn open_find(&mut self, replace: bool) {
        let ed = self.editor();
        let range = ed.cursor().range();
        // A hit that was gone to is selected too, but is no new question.
        let is_hit = self.find.shown && ed.found.index_of(&range).is_some();
        let seed = (!range.is_empty() && range.len() <= FIND_SEED_MOST && !is_hit)
            .then(|| ed.doc.text.slice(range))
            .filter(|text| !text.contains('\n'));
        let in_view = self.cursor_in_view();
        if let Some(text) = seed {
            // As a pattern, what is selected is still what is looked for.
            self.find.field.text = match self.find.regex {
                true => regex::escape(&text),
                false => text,
            };
        }
        let was_shown = std::mem::replace(&mut self.find.shown, true);
        let was_replacing = self.find.replacing;
        self.find.replacing |= replace;
        self.find.focus = true;
        self.results.focus = false;
        self.find.in_with = false;
        self.find.field.caret = self.find.field.text.len();
        self.find.all = !self.find.field.text.is_empty();
        self.find.wanted = None;
        self.drag = Drag::None;
        if !was_shown || self.find.replacing != was_replacing {
            self.bar_resized(in_view);
        }
    }

    /// A click on the arrow at the left of the bar: the row for
    /// replacing comes or goes.
    fn toggle_replacing(&mut self) {
        let in_view = self.cursor_in_view();
        self.find.replacing = !self.find.replacing;
        if std::mem::take(&mut self.find.in_with) {
            self.find.all = false;
        }
        self.bar_resized(in_view);
    }

    /// Esc: closes the find bar and takes the marks off the text. What
    /// is selected stays selected, and the bar keeps what it asked for
    /// and what it replaced with until it is opened again.
    fn close_find(&mut self) {
        self.find.shown = false;
        self.find.focus = false;
        self.find.replacing = false;
        self.find.in_with = false;
        self.find.all = false;
        self.find.wanted = None;
        self.find.job = None;
        for ed in &mut self.tabs {
            ed.found.clear();
        }
        self.view_changed();
    }

    /// After the bar's text or one of its options changed: searches for
    /// what it asks for now, and goes to the first hit from where the
    /// cursor, or what is selected, starts. A hit that is selected and
    /// still is one therefore stays, while more of it is typed.
    fn find_changed(&mut self) {
        let from = self.editor().cursor().start();
        self.find.wanted = self.find_query().map(|_| Wanted::From(from));
    }

    /// The box of the bar that has the keys.
    fn bar_field(&mut self) -> &mut Field {
        match self.find.in_with {
            true => &mut self.find.with,
            false => &mut self.find.field,
        }
    }

    /// After the text of that box changed. What a hit is replaced with
    /// changes nothing about the hits.
    fn bar_changed(&mut self) {
        if !self.find.in_with {
            self.find_changed();
        }
    }

    /// Text typed into the bar.
    fn find_type(&mut self, text: &str) {
        let all = std::mem::take(&mut self.find.all);
        let field = self.bar_field();
        if all {
            *field = Field::default();
        }
        field.insert(text);
        self.bar_changed();
    }

    /// Enter, Shift+Enter, F3 and Shift+F3: goes to the next hit after
    /// the cursor, or to the one before it, and round at the ends of
    /// the text. F3 also brings back a bar that was closed.
    fn find_step(&mut self, forward: bool) {
        if !std::mem::replace(&mut self.find.shown, true) {
            self.view_changed();
        }
        if self.find.field.text.is_empty() {
            // Nothing to look for yet: the bar waits for it.
            self.find.focus = true;
            self.results.focus = false;
            self.find.in_with = false;
            return;
        }
        let ed = self.editor();
        let cursor = ed.cursor();
        // A hit without text that the cursor is at is not the next one.
        let at_empty_hit = cursor.is_empty() && ed.found.index_of(&cursor.range()).is_some();
        self.find.wanted = Some(if forward {
            Wanted::From(cursor.end() + usize::from(at_empty_hit))
        } else {
            Wanted::Before(cursor.start())
        });
    }

    /// What every hit is replaced with, as the bar has it: text as it
    /// stands, or with a pattern, text in which `$1` is what the first
    /// group took.
    fn replace_parts(&self) -> Vec<Part> {
        let ed = self.editor();
        let with = ed.doc.clean_input(&self.find.with.text);
        match self.find.regex {
            true => regex::template(&with, ed.found.groups()),
            false if with.is_empty() => Vec::new(),
            false => vec![Part::Text(with.into_owned())],
        }
    }

    /// Whether there is something to replace hits of: the bar asks for
    /// something, and it can be read. If not, the status line says so,
    /// unless the bar does already.
    fn can_replace(&mut self) -> bool {
        self.find_follow();
        if self.editor().doc.is_loading() {
            // Said by `handle`, as for any other edit.
            self.editor_mut().refused = true;
            return false;
        }
        if self.find_query().is_none() {
            self.note("Nothing to replace: the bar asks for nothing");
            return false;
        }
        self.editor().found.error().is_none()
    }

    /// Enter in the box for replacing, or a click on "Replace": the hit
    /// the cursor is at is replaced, as one step of undo, and the next
    /// one is gone to. With the cursor somewhere else, it only goes to
    /// the next hit, so that what is replaced has been seen first.
    fn replace_one(&mut self) {
        if !self.can_replace() {
            return;
        }
        let parts = self.replace_parts();
        let ed = &mut self.tabs[self.active];
        let range = ed.cursor().range();
        let Some(index) = ed.found.index_of(&range) else {
            return self.find_step(true);
        };
        let with = ed.found.replacement(index, &parts);
        // After a hit without text, the next one starts a character on.
        let on = match range.is_empty() {
            true => ed.doc.text.char_at(range.start).map_or(1, char::len_utf8),
            false => 0,
        };
        ed.replace(range, &with);
        self.find.wanted = Some(Wanted::From(ed.cursor().head + on));
    }

    /// Ctrl+Alt+Enter, or a click on "Replace all": every hit is
    /// replaced, and one Ctrl+Z takes all of it back.
    fn replace_all(&mut self) {
        if !self.find.replacing {
            // What the hits would be replaced with is not on show.
            return self.open_find(true);
        }
        if self.can_replace() {
            self.find.wanted = None;
            self.find.job = Some(AllJob::Waits);
        }
    }

    /// Goes on with replacing every hit, for about as long as a search
    /// of `budget` bytes takes: first the search has to be through the
    /// text, then the new text is put together a slice at a time, and
    /// when it is whole it takes the place of the old one in one edit.
    fn replace_work(&mut self, budget: usize) {
        let parts = match self.find.job {
            Some(AllJob::Waits) if !self.editor().found.pending() => self.replace_parts(),
            Some(AllJob::Runs(_)) => Vec::new(),
            _ => return,
        };
        let ed = &mut self.tabs[self.active];
        let Some(job) = &mut self.find.job else {
            return;
        };
        if let AllJob::Waits = job {
            if ed.found.hits().is_empty() {
                self.find.job = None;
                return self.note("Nothing to replace");
            }
            *job = AllJob::Runs(ed.found.replace_all(parts, ed.cursor().head));
        }
        let AllJob::Runs(run) = job else {
            return;
        };
        match ed.found.replace_more(run, budget) {
            Some(false) => {}
            Some(true) => {
                let more = match ed.found.cut_short() {
                    true => "; there may be more",
                    false => "",
                };
                if let Some(AllJob::Runs(run)) = self.find.job.take()
                    && let Some((text, caret, count, puts)) = ed.found.replaced(run)
                {
                    ed.replace_text(text, caret, puts);
                    let places = if count == 1 { "place" } else { "places" };
                    self.note(format!(
                        "Replaced in {} {places}{more}",
                        grouped(count as u64)
                    ));
                }
            }
            None => {
                self.find.job = None;
                self.note("Replace all was stopped");
            }
        }
    }

    /// A key pressed while the find bar is open. Returns whether the bar
    /// took it; if not, it is a key like any other.
    fn find_key(&mut self, key: Key, mods: Mods) -> bool {
        if !self.find.shown {
            return false;
        }
        let (ctrl, shift, alt) = (mods.ctrl, mods.shift, mods.alt);
        // These work wherever the keyboard is.
        match key {
            Key::Escape => self.close_find(),
            Key::F(3) => self.find_step(!shift),
            Key::Char('c') if alt && !ctrl => {
                self.find.case = !self.find.case;
                self.find_changed();
            }
            Key::Char('w') if alt && !ctrl => {
                self.find.word = !self.find.word;
                self.find_changed();
            }
            Key::Char('r') if alt && !ctrl => {
                self.find.regex = !self.find.regex;
                self.find_changed();
            }
            Key::Enter if ctrl && alt => self.replace_all(),
            _ if !self.find.focus => return false,
            // From here on the keyboard is the bar's.
            _ if alt => {}
            Key::Enter if self.find.in_with && !shift => self.replace_one(),
            Key::Enter => self.find_step(!shift),
            // From one box to the other, with all of its text picked out.
            Key::Tab if !ctrl && self.find.replacing => {
                self.find.in_with = !self.find.in_with;
                let field = self.bar_field();
                field.caret = field.text.len();
                self.find.all = !self.bar_field().text.is_empty();
            }
            Key::Char('a') if ctrl && !shift => {
                self.find.all = !self.bar_field().text.is_empty();
            }
            Key::Char('v') if ctrl && !shift => self.find_paste(),
            Key::Insert if shift && !ctrl => self.find_paste(),
            // What works on the window and its tabs, not on the text, is
            // not the bar's to take. Nor are undo and redo: what was
            // replaced from here is taken back from here.
            Key::Char(
                's' | 'w' | 'q' | 'n' | 'b' | 't' | 'f' | 'h' | 'p' | 'g' | 'z' | 'y' | '=' | '+'
                | '-' | '0' | '\\',
            )
            | Key::Tab
                if ctrl =>
            {
                return false;
            }
            Key::Left | Key::Right | Key::Home | Key::End if !ctrl => {
                let all = std::mem::take(&mut self.find.all);
                let field = self.bar_field();
                if all {
                    // Out of all the text, to one end of it.
                    let to_start = matches!(key, Key::Left | Key::Home);
                    field.caret = if to_start { 0 } else { field.text.len() };
                } else {
                    field.key(key);
                }
            }
            Key::Backspace | Key::Delete if !ctrl => {
                let all = std::mem::take(&mut self.find.all);
                let field = self.bar_field();
                if all {
                    *field = Field::default();
                } else {
                    field.key(key);
                }
                self.bar_changed();
            }
            // Nothing else reaches the text while the bar has the keys.
            _ => {}
        }
        true
    }

    /// Ctrl+V in the bar: the first line of the clipboard.
    fn find_paste(&mut self) {
        let text = self.clipboard.get().unwrap_or_else(|| self.copied.clone());
        let line = Field::one_line(&text);
        if !line.is_empty() {
            self.find_type(&line);
        }
    }

    /// Where the parts of the find bar are.
    fn find_spots(&self, lay: &Layout) -> FindSpots {
        let (cw, lh) = (self.cell_w(), self.line_h());
        let bar = lay.find;
        let replacing = self.find.replacing;
        // Boxes stand clear of the edges of their row by three pixels.
        let row_h = (lh + 8).min(bar.h);
        let (top, height) = (bar.y + 3, (row_h - 6).max(0));
        let cells = bar.w / cw;
        let wide = cells >= FIND_WIDE_CELLS.0;
        let (case_label, word_label, regex_label) = match wide {
            true => ("Match case", "Whole word", "Regex"),
            false => ("Aa", "Word", ".*"),
        };
        let (label, with_label) = match cells >= FIND_WIDE_CELLS.1 {
            true => (FIND_LABEL, REPLACE_LABEL),
            false => ("", ""),
        };
        // From the left: the arrow, then what the box is called; with
        // both rows, as wide as the longer of the two names. A very
        // narrow bar has neither.
        let named = match replacing {
            true => label.len().max(with_label.len()),
            false => label.len(),
        } as i32;
        let more = Rect::new(bar.x, bar.y, 2 * cw * i32::from(named > 0), row_h);
        let field_x = bar.x + cw + (named + 2 * i32::from(named > 0)) * cw;
        // From the right: the cross, the three options, the count; the
        // box for the text gets what is left.
        let close = Rect::new(bar.right() - 3 * cw, bar.y, 3 * cw, row_h);
        let boxed = |right: i32, top: i32, label: &str| {
            let w = (label.len() as i32 + 2) * cw;
            Rect::new(right - w, top, w, height)
        };
        let regex = boxed(close.x, top, regex_label);
        let word = boxed(regex.x - cw, top, word_label);
        let case = boxed(word.x - cw, top, case_label);
        // Cells for the box and the count, with one between them and one
        // after them.
        let room = (case.x - field_x) / cw - 2;
        let (most, easy, least) = FIND_FIELD_CELLS;
        let count_cells = if room >= easy + FIND_COUNT_CELLS {
            FIND_COUNT_CELLS
        } else {
            let needed = self.find_count().0.chars().count() as i32;
            needed.min(room - least).max(0)
        };
        let field_cells = (room - count_cells).clamp(least, most);
        let field = Rect::new(field_x, top, field_cells * cw, height);
        // The second row: a box as wide as the first, then the buttons.
        let (one_label, all_label) = match wide {
            true => ("Replace", "Replace all"),
            false => ("One", "All"),
        };
        let none = Rect::new(bar.x, bar.y, 0, 0);
        let (with, one, all) = match replacing {
            true => {
                let second = top + lh + 6;
                let with = Rect::new(field_x, second, field.w, height);
                let after = |left: i32, label: &str| {
                    let right = left + (label.len() as i32 + 2) * cw;
                    boxed(right, second, label)
                };
                let one = after(with.right() + cw, one_label);
                (with, one, after(one.right() + cw, all_label))
            }
            false => (none, none, none),
        };
        FindSpots {
            field,
            count_x: field.right() + cw,
            count_end: case.x - cw,
            case,
            word,
            regex,
            case_label,
            word_label,
            regex_label,
            label,
            close,
            more,
            with,
            with_label,
            one,
            all,
            one_label,
            all_label,
        }
    }

    /// How many characters of the text of a box of the bar are out of
    /// it on the left, so that the caret is in it.
    fn field_shift(&self, field: &Field, boxed: Rect) -> usize {
        let room = (boxed.w / self.cell_w()).max(2) as usize - 1;
        let typed = &field.text[..field.caret];
        (typed.chars().count() + 1).saturating_sub(room)
    }

    /// A click in the find bar: on an option, a button, the arrow or the
    /// cross, or into one of the two texts, where it puts the caret. All
    /// but the last two give the bar the keys.
    fn find_click(&mut self, x: i32, y: i32, clicks: u8) {
        let spots = self.find_spots(&self.layout());
        if spots.close.contains(x, y) {
            return self.close_find();
        }
        if spots.more.contains(x, y) {
            return self.toggle_replacing();
        }
        self.find.focus = true;
        self.results.focus = false;
        if spots.case.contains(x, y) {
            self.find.case = !self.find.case;
            self.find_changed();
        } else if spots.word.contains(x, y) {
            self.find.word = !self.find.word;
            self.find_changed();
        } else if spots.regex.contains(x, y) {
            self.find.regex = !self.find.regex;
            self.find_changed();
        } else if spots.one.contains(x, y) {
            self.replace_one();
        } else if spots.all.contains(x, y) {
            self.replace_all();
        } else {
            let (boxed, in_with) = match spots.with.contains(x, y) {
                true => (spots.with, true),
                false if spots.field.contains(x, y) => (spots.field, false),
                false => return,
            };
            self.find.in_with = in_with;
            // The nearest gap between two characters.
            let cw = self.cell_w();
            let typed = match in_with {
                true => &self.find.with,
                false => &self.find.field,
            };
            let shift = self.field_shift(typed, boxed) as i32;
            let cell = (x - boxed.x).max(0) / cw + shift;
            let field = self.bar_field();
            let chars = field.text.char_indices().map(|(at, _)| at);
            field.caret = chars
                .chain([field.text.len()])
                .nth(cell as usize)
                .unwrap_or(field.text.len());
            // A double click picks out all of it.
            self.find.all = clicks >= 2 && !self.bar_field().text.is_empty();
        }
    }

    /// Where to click on a part of the find bar, for scripts: `case`,
    /// `word`, `regex`, `close`, `text`, `more`, and with the row for
    /// replacing `replace`, `one` and `all`.
    pub fn find_pixel(&self, part: &str) -> Option<(i32, i32)> {
        if !self.find.shown {
            return None;
        }
        let spots = self.find_spots(&self.layout());
        let rect = match part {
            "case" => spots.case,
            "word" => spots.word,
            "regex" => spots.regex,
            "close" => spots.close,
            "text" => spots.field,
            "more" => spots.more,
            "replace" => spots.with,
            "one" => spots.one,
            "all" => spots.all,
            _ => return None,
        };
        (rect.w > 0).then_some((rect.x + rect.w / 2, rect.y + rect.h / 2))
    }

    /// What the bar says about the hits: which one the cursor is at and
    /// how many there are, or what is wrong with the pattern, and whether
    /// that is to be read as a warning.
    fn find_count(&self) -> (String, bool) {
        let ed = self.editor();
        if self.find.field.text.is_empty() {
            return (String::new(), false);
        }
        if let Some(error) = ed.found.error() {
            return (error.to_string(), true);
        }
        let (count, searching) = (ed.found.hits().len() as u64, ed.found.pending());
        if let Some(job) = &self.find.job {
            let done = match job {
                AllJob::Runs(run) => run.done() as u64,
                AllJob::Waits => 0,
            };
            return (format!("Replacing {}%", done * 100 / count.max(1)), false);
        }
        // While the search goes on there may be more, and so there may
        // when it stopped at the most hits it keeps.
        let more = if searching || ed.found.cut_short() {
            "+"
        } else {
            ""
        };
        match ed.found.index_of(&ed.cursor().range()) {
            Some(index) => (
                format!("{} of {}{more}", grouped(index as u64 + 1), grouped(count)),
                false,
            ),
            None if count == 0 && searching => ("Searching".to_string(), false),
            None if count == 0 => ("No results".to_string(), true),
            None if count == 1 && more.is_empty() => ("1 result".to_string(), false),
            None => (format!("{}{more} results", grouped(count)), false),
        }
    }

    /// The find bar in words, for scripts: what it asks for, what it
    /// found or what is wrong with it, its options, how many hits are
    /// marked in the lines in view, what it replaces with if that row is
    /// there, and whether the keys go to it or to the text.
    pub fn find_line(&mut self) -> String {
        if !self.find.shown {
            return "the find bar is closed".to_string();
        }
        self.find_keep_up(false);
        let (count, _) = self.find_count();
        let on = |on: bool| if on { "on" } else { "off" };
        let ed = &mut self.tabs[self.active];
        // The lines in view, without the break that ends the last one.
        let text = &ed.doc.text;
        let below = ed.top + ed.rows;
        let end = match below < text.line_count() {
            true => text.line_to_byte(below) - 1,
            false => text.len(),
        };
        let mut marked = Vec::new();
        ed.found
            .hits_in(text.line_to_byte(ed.top)..end, &mut marked);
        let with = match self.find.replacing {
            true => format!("replace with {:?}  |  ", self.find.with.text),
            false => String::new(),
        };
        format!(
            "Find {:?}: {}  |  match case {}, whole word {}, regex {}  |  {} marked in view  |  {with}keys go to the {}",
            self.find.field.text,
            if count.is_empty() {
                "nothing asked for"
            } else {
                &count
            },
            on(self.find.case),
            on(self.find.word),
            on(self.find.regex),
            marked.len(),
            match (self.find.focus, self.find.in_with) {
                (true, true) => "replace box",
                (true, false) => "bar",
                (false, _) => "text",
            },
        )
    }

    // ---- the file name prompt ---------------------------------------------

    /// Asks in the status line for a file name to save the active tab
    /// under, starting from the one it has.
    fn ask_save_as(&mut self) {
        let text = match &self.editor().doc.path {
            Some(path) => path.to_string_lossy().into_owned(),
            None => String::new(),
        };
        self.prompt = Some(Prompt {
            field: Field {
                caret: text.len(),
                text,
            },
            replace_armed: false,
        });
        self.drag = Drag::None;
    }

    /// A key pressed while a file name is being typed.
    fn prompt_key(&mut self, key: Key, mods: Mods) {
        let Some(prompt) = &mut self.prompt else {
            return;
        };
        let replace_armed = std::mem::take(&mut prompt.replace_armed);
        let paste = match key {
            Key::Char('v') => mods.ctrl && !mods.shift && !mods.alt,
            Key::Insert => mods.shift,
            _ => false,
        };
        match key {
            Key::Escape => self.prompt = None,
            Key::Enter => self.save_as(replace_armed),
            _ if paste => {
                let text = self.clipboard.get().unwrap_or_else(|| self.copied.clone());
                // A file name is one line.
                prompt.field.insert(&Field::one_line(&text));
            }
            _ => {
                prompt.field.key(key);
            }
        }
    }

    /// Enter in the prompt: saves the active tab under the name typed,
    /// which becomes its file. The prompt stays open when that fails, so
    /// the name can be corrected.
    fn save_as(&mut self, replace_armed: bool) {
        let Some(prompt) = &self.prompt else {
            return;
        };
        let typed = prompt.field.text.trim().to_string();
        if typed.is_empty() {
            self.warn("Type a file name first, or press Esc to cancel");
            return;
        }
        let path = typed_path(&typed);
        let name = match path.file_name() {
            Some(name) => name.to_string_lossy().into_owned(),
            None => typed.clone(),
        };
        let own = self.tabs[self.active].doc.is_at(&path);
        if !own && self.tab_with(&path).is_some() {
            // Two tabs on one file would overwrite each other's work.
            self.warn(format!("NOT SAVED: {name} is open in another tab"));
            return;
        }
        if !own && !replace_armed && path.is_file() {
            if let Some(prompt) = &mut self.prompt {
                prompt.replace_armed = true;
            }
            self.warn(format!(
                "{name} already exists: Enter again replaces it, Esc cancels"
            ));
            return;
        }
        match self.editor_mut().doc.save_as(&path) {
            Ok(bytes) => {
                self.prompt = None;
                let name = self.editor().doc.name();
                self.note(format!("Saved {name} ({} bytes)", grouped(bytes)));
                self.reveal_tabs();
                self.refresh_tree();
            }
            Err(why) => self.warn(format!("NOT SAVED: {why}")),
        }
    }

    // ---- clipboard and files ----------------------------------------------

    /// Copies the selection, or with nothing selected the whole line the
    /// cursor is on.
    fn copy(&mut self) {
        match self.editor().caret_lines() {
            Some(lines) => self.take_lines(&lines, false),
            None => {
                let text = self.editor().selected_text().unwrap_or_default();
                self.put_on_clipboard(text, None);
            }
        }
    }

    fn cut(&mut self) {
        match self.editor().caret_lines() {
            Some(lines) => {
                self.take_lines(&lines, true);
                self.editor_mut().delete_lines(lines);
            }
            None => {
                self.copy();
                self.editor_mut().delete_selected();
            }
        }
    }

    /// Puts whole lines on the clipboard and says which, since nothing on
    /// screen shows what was taken. The lines of each cursor are a piece
    /// of their own, to be pasted at one cursor again. When they are cut,
    /// lines that follow one another leave one cursor behind between
    /// them, and are one piece.
    fn take_lines(&mut self, lines: &[Range<usize>], cut: bool) {
        let ed = self.editor();
        let text = ed.lines_text(lines);
        if text == "\n" {
            // An empty line is not worth losing the clipboard for.
            return;
        }
        let mut parts: Vec<usize> = Vec::with_capacity(lines.len());
        let mut before: Option<&Range<usize>> = None;
        for span in lines {
            let len = ed.lines_text(std::slice::from_ref(span)).len();
            match parts.last_mut() {
                Some(last) if cut && before.is_some_and(|b| b.end == span.start) => *last += len,
                _ => parts.push(len),
            }
            before = Some(span);
        }
        let verb = if cut { "Cut" } else { "Copied" };
        match lines {
            [one] => {
                let line = ed.doc.text.byte_to_line(one.start);
                self.note(format!("{verb} line {}", grouped(line as u64 + 1)));
            }
            _ => self.note(format!("{verb} {} lines", lines.len())),
        }
        self.put_on_clipboard(text, Some(parts));
    }

    fn put_on_clipboard(&mut self, text: String, whole_lines: Option<Vec<usize>>) {
        if !self.clipboard.set(&text) {
            self.warn(format!(
                "Copied {} bytes for pasting in minicode only: too much for the system clipboard",
                grouped(text.len() as u64)
            ));
        }
        self.copied = text;
        self.copied_lines = whole_lines;
    }

    fn paste(&mut self) {
        let text = self.clipboard.get().unwrap_or_else(|| self.copied.clone());
        if text.is_empty() {
            return;
        }
        // Lines copied here with nothing selected go back in as lines, above
        // the cursor's line, instead of splitting that line in two. Anything
        // that reached the clipboard another way is pasted at the cursor.
        match &self.copied_lines {
            Some(parts) if text == self.copied => self.tabs[self.active].insert_lines(&text, parts),
            _ => self.editor_mut().insert(&text),
        }
    }

    fn save(&mut self) {
        if self.editor().doc.path.is_none() {
            // A text without a file name is asked for one.
            self.ask_save_as();
            return;
        }
        let is_new = self.editor().doc.is_new;
        match self.editor_mut().doc.save() {
            Ok(bytes) => {
                let name = self.editor().doc.name();
                self.note(format!("Saved {name} ({} bytes)", grouped(bytes)));
                if is_new {
                    // The file has just appeared in its folder.
                    self.refresh_tree();
                }
            }
            Err(why) => self.warn(format!("NOT SAVED: {why}")),
        }
    }

    fn ask_to_quit(&mut self, armed: bool) {
        let unsaved: Vec<usize> = (0..self.tabs.len())
            .filter(|&i| self.tabs[i].doc.modified)
            .collect();
        if unsaved.is_empty() || armed {
            self.quit = true;
            return;
        }
        self.quit_armed = true;
        if unsaved == [self.active] {
            self.warn("Ctrl+Q again quits without saving, Ctrl+S saves");
            return;
        }
        // Ctrl+S would save only the tab in front, so the others are named.
        let mut names: Vec<String> = unsaved
            .iter()
            .take(3)
            .map(|&i| self.tabs[i].doc.name())
            .collect();
        if unsaved.len() > 3 {
            names.push(format!("{} more", unsaved.len() - 3));
        }
        self.warn(format!(
            "Ctrl+Q again quits without saving {}",
            names.join(", ")
        ));
    }

    fn mouse_down(&mut self, x: i32, y: i32, clicks: u8, mods: Mods, armed: Armed) {
        // A click in the other pane takes the keys there, and is then a
        // click like any other.
        let lay = self.layout();
        if lay.beside.contains(x, y) || lay.beside_tabs.contains(x, y) {
            self.focus_pane(1 - self.focus);
        }
        let lay = self.layout();
        if let Some((index, on_close)) = self.tab_at(x, y) {
            if on_close {
                self.close_tab(index, armed.close);
            } else {
                self.switch_to(index);
            }
        } else if lay.tabs.contains(x, y) {
            // The empty part of the tab bar.
        } else if lay.find.contains(x, y) {
            self.find_click(x, y, clicks);
        } else if lay.results.contains(x, y) {
            self.results_click(x, y, clicks);
        } else if let Some(bar) = self.tree_bar().filter(|bar| bar.contains(x, y)) {
            let (fit, rows, top) = match &self.tree {
                Some(tree) => (self.tree_fit(), tree.rows.len(), tree.top),
                None => return,
            };
            let (off, len) = thumb(bar.h, fit, rows, top);
            let at = y - bar.y;
            if at >= off && at < off + len {
                self.drag = Drag::TreeBar { grab: at - off };
            } else if let Some(tree) = &mut self.tree {
                let page = fit.max(1);
                tree.top = if at < off {
                    tree.top.saturating_sub(page)
                } else {
                    tree.top + page
                };
                self.clamp_tree();
            }
        } else if let Some(index) = self.tree_row_at(x, y) {
            // The second click of a double click is not a click of its
            // own: a folder would open and shut again.
            let again = clicks > 1 && self.tree_clicked == Some(index);
            self.tree_clicked = Some(index);
            if !again {
                self.tree_click(index);
            }
        } else if lay.panel.contains(x, y) {
            // The top of the panel, or the room below the last row.
        } else if lay.map.contains(x, y) {
            // On the mark of what is on screen, the mark is taken hold
            // of where it is. Anywhere else it comes to the mouse by its
            // middle, and is held there.
            let (off, len) = self.map_window(&lay);
            let at = y - lay.map.y;
            if at >= off && at < off + len {
                self.drag = Drag::Map { grab: at - off };
            } else {
                self.drag = Drag::Map { grab: len / 2 };
                self.mouse_drag(true);
            }
        } else if lay.vbar.contains(x, y) {
            let (off, len) = self.vthumb(&lay);
            let at = y - lay.vbar.y;
            let page = self.editor().rows.max(1) as isize;
            if at < off {
                self.editor_mut().scroll_by(-page, 0);
            } else if at >= off + len {
                self.editor_mut().scroll_by(page, 0);
            } else {
                self.drag = Drag::VBar { grab: at - off };
            }
        } else if lay.hbar.contains(x, y) {
            let (off, len) = self.hthumb(&lay);
            let at = x - lay.hbar.x;
            let page = self.editor().cols.max(1) as isize;
            if at < off {
                self.editor_mut().scroll_by(0, -page);
            } else if at >= off + len {
                self.editor_mut().scroll_by(0, page);
            } else {
                self.drag = Drag::HBar { grab: at - off };
            }
        } else if lay.text.contains(x, y) || (lay.gutter.contains(x, y) && y < lay.text.bottom()) {
            // The keyboard goes with the click: to the text, also while
            // the find bar and the results panel stay open.
            self.find.focus = false;
            self.results.focus = false;
            self.find.wanted = None;
            // A click on a line number selects the whole line.
            let unit = match clicks {
                _ if x < lay.text.x => Unit::Line,
                0 | 1 => Unit::Char,
                2 => Unit::Word,
                _ => Unit::Line,
            };
            let at = self.offset_at_pixel(x, y, unit != Unit::Char, true);
            let origin = match unit {
                Unit::Char => {
                    let anchor = if mods.shift {
                        self.editor().cursor().anchor
                    } else {
                        at
                    };
                    anchor..anchor
                }
                Unit::Word => self.editor().word_range(at),
                Unit::Line => self.editor().line_span(at),
            };
            // With Ctrl the click adds a cursor to those there are. With
            // Shift as well it is a Shift+click.
            let kept = if mods.ctrl && !mods.shift {
                self.editor().sels.clone()
            } else {
                Vec::new()
            };
            self.drag = Drag::Text {
                origin,
                unit,
                kept,
                version: self.editor().doc.version(),
                still: Some(self.half_cell(x, y)),
            };
            self.select_towards(at);
            self.editor_mut().reveal_cursor_at_mouse(false);
        }
    }

    /// Continues whatever the held mouse button started. `within_view` keeps
    /// a text selection inside the visible text; without it the selection
    /// follows the mouse out of the view and the view scrolls after it.
    fn mouse_drag(&mut self, within_view: bool) {
        let (x, y) = self.mouse;
        let lay = self.layout();
        match self.drag {
            Drag::None => {}
            Drag::Text { unit, still, .. } => {
                // The press may have moved the view, and then the mouse
                // is over other text than it went down on without
                // having moved.
                if still == Some(self.half_cell(x, y)) {
                    return;
                }
                if let Drag::Text { still, .. } = &mut self.drag {
                    *still = None;
                }
                let at = self.offset_at_pixel(x, y, unit != Unit::Char, within_view);
                self.select_towards(at);
                self.editor_mut().reveal_cursor_at_mouse(!within_view);
            }
            Drag::VBar { grab } => {
                let ed = self.editor_mut();
                let top = thumb_to_pos(
                    lay.vbar.h,
                    ed.rows,
                    ed.doc.text.line_count(),
                    y - lay.vbar.y - grab,
                );
                ed.scroll_to(top, ed.left);
            }
            Drag::HBar { grab } => {
                let ed = self.editor_mut();
                let left = thumb_to_pos(
                    lay.hbar.w,
                    ed.cols,
                    ed.content_cols(),
                    x - lay.hbar.x - grab,
                );
                ed.scroll_to(ed.top, left);
            }
            Drag::Map { grab } => {
                let ed = self.editor_mut();
                let fit = Rows::new(ed.doc.text.line_count(), lay.map.h);
                let top = fit.top_at(y - lay.map.y - grab, ed.rows);
                ed.scroll_to(top, ed.left);
            }
            Drag::TreeBar { grab } => {
                let fit = self.tree_fit();
                if let (Some(bar), Some(tree)) = (self.tree_bar(), &mut self.tree) {
                    tree.top = thumb_to_pos(bar.h, fit, tree.rows.len(), y - bar.y - grab);
                }
            }
            Drag::ResultsBar { grab } => self.results_drag(grab, y),
            Drag::OpenerBar { grab } => self.opener_drag(grab, y),
        }
    }

    /// Selects from where the drag started to the unit under `at`.
    fn select_towards(&mut self, at: usize) {
        let Drag::Text {
            origin,
            unit,
            kept,
            version,
            ..
        } = &self.drag
        else {
            return;
        };
        if *version != self.editor().doc.version() {
            self.drag = Drag::None;
            return;
        }
        let target = match unit {
            Unit::Char => at..at,
            Unit::Word => self.editor().word_range(at),
            Unit::Line => self.editor().line_span(at),
        };
        let (anchor, head) = if target.start < origin.start {
            (origin.end, target.start)
        } else {
            (origin.start, target.end.max(origin.end))
        };
        self.tabs[self.active].select_beside(kept, anchor, head);
    }

    // ---- drawing ----------------------------------------------------------

    /// The two ends of the status line: the file name (starred when there
    /// are unsaved changes), and the cursor position with the facts about
    /// the file. And which characters of the right end say what line
    /// ends the file has.
    fn status_words(&self) -> (String, String, Range<usize>) {
        let ed = self.editor();
        let doc = &ed.doc;
        let mut name = format!("{}{}", doc.name(), if doc.modified { " *" } else { "" });
        match doc.loaded() {
            Some((read, Some(size))) => {
                let part = read * 100 / size.max(1);
                name.push_str(&format!(" (reading, {}%)", part.min(99)));
            }
            Some((read, None)) => name.push_str(&format!(" (reading, {} MB so far)", read >> 20)),
            None => {}
        }
        let (line, col) = ed.line_col(ed.cursor().head);
        let mut right = format!(
            "Ln {}, Col {}",
            grouped(line as u64 + 1),
            grouped(col as u64 + 1)
        );
        let selected_bytes: usize = ed.sels.iter().map(|s| s.range().len()).sum();
        if selected_bytes > COUNT_LIMIT {
            right.push_str(&format!("   Sel {} bytes", grouped(selected_bytes as u64)));
        } else if selected_bytes > 0 {
            let chars: usize = ed
                .sels
                .iter()
                .flat_map(|s| doc.text.chunks(s.range()))
                .map(|c| c.chars().count())
                .sum();
            right.push_str(&format!("   Sel {}", grouped(chars as u64)));
        }
        if ed.sels.len() > 1 {
            right.push_str(&format!("   {} cursors", ed.sels.len()));
        }
        let lines = doc.text.line_count();
        right.push_str(&format!(
            "   {} line{}   {}   ",
            grouped(lines as u64),
            if lines == 1 { "" } else { "s" },
            doc.encoding.label(),
        ));
        let ends = right.chars().count();
        right.push_str(doc.line_end_label());
        let ends = ends..right.chars().count();
        if let Some(lang) = Lang::of(doc.path.as_deref(), &doc.text) {
            right.push_str(&format!("   {}", lang.name()));
        }
        (name, right, ends)
    }

    /// Where the status line says what line ends the file has, with a
    /// cell of room on either side: a click there changes them. Nowhere
    /// while a file name is asked for, or a message has the place of the
    /// right end.
    fn line_ends_spot(&self) -> Option<Rect> {
        if self.prompt.is_some() {
            return None;
        }
        let (status, cw) = (self.layout().status, self.cell_w());
        let (name, right, ends) = self.status_words();
        let right_x = status_right_x(status, cw, &name, &self.message, &right)?;
        Some(Rect::new(
            right_x + (ends.start as i32 - 1) * cw,
            status.y + 1,
            (ends.len() as i32 + 2) * cw,
            status.h - 1,
        ))
    }

    /// The middle of that part of the status line, for a script to click
    /// on.
    pub fn line_ends_pixel(&self) -> Option<(i32, i32)> {
        let spot = self.line_ends_spot()?;
        Some((spot.x + spot.w / 2, spot.y + spot.h / 2))
    }

    /// A click on the line ends in the status line: a file with both
    /// kinds gets the kind most of it has throughout, and a file of one
    /// kind gets the other.
    fn convert_line_ends(&mut self) {
        let doc = &self.editor().doc;
        let (mixed, lines) = (doc.has_mixed_line_ends(), doc.text.line_count());
        let crlf = doc.is_crlf() == mixed;
        self.editor_mut().convert_line_ends(crlf);
        let now = self.editor().doc.line_end_label();
        self.note(match lines {
            1 => format!("New lines will end in {now}"),
            _ => format!("All line ends are now {now}"),
        });
    }

    /// The status line as text: what is on its left, a bar, what is on its right.
    pub fn status_line(&self) -> String {
        let (name, right, _) = self.status_words();
        if let Some(prompt) = &self.prompt {
            let words = if self.message.is_empty() {
                PROMPT_HINT
            } else {
                &self.message
            };
            format!("{PROMPT_LABEL}{}  |  {words}", prompt.field.text)
        } else if self.message.is_empty() {
            format!("{name}  |  {right}")
        } else {
            format!("{name}   {}  |  {right}", self.message)
        }
    }

    /// The lines of text in view, for scripts, with `|` where a cursor is
    /// and `[` and `]` around what is selected.
    pub fn text_lines(&self) -> Vec<String> {
        let ed = self.editor();
        let text = &ed.doc.text;
        let end = text.line_count().min(ed.top + ed.rows);
        let lines = (ed.top..end).map(|line| {
            let range = text.line_range(line);
            let mut marks: Vec<(usize, char)> = Vec::new();
            for sel in &ed.sels {
                if sel.is_empty() {
                    marks.push((sel.head, '|'));
                } else {
                    marks.push((sel.start(), '['));
                    marks.push((sel.end(), ']'));
                }
            }
            let mut out = text.slice(range.clone());
            // Last first, so the places of the earlier marks stay right.
            for (at, mark) in marks.into_iter().rev() {
                if range.start <= at && at <= range.end {
                    out.insert(at - range.start, mark);
                }
            }
            out
        });
        lines.collect()
    }

    /// The bracket next to the cursor and its partner, to be shown. Not
    /// looked for while the cursor's line is out of view: the search
    /// reads the text up to that line, which a view elsewhere in a big
    /// file has no other reason to do.
    fn bracket_pair(&mut self) -> Option<Pair> {
        let ed = &mut self.tabs[self.active];
        let line = ed.doc.text.byte_to_line(ed.cursor().head);
        (ed.top..=ed.top + ed.rows)
            .contains(&line)
            .then(|| ed.bracket_pair())
            .flatten()
    }

    /// What is shown of the brackets at the cursor, in words, for scripts.
    pub fn bracket_line(&mut self) -> String {
        let Some(pair) = self.bracket_pair() else {
            return "no bracket is picked out".to_string();
        };
        let ed = self.editor();
        let place = |at: usize| {
            let (line, col) = ed.line_col(at);
            let ch = ed.doc.text.char_at(at).unwrap_or(' ');
            format!("{ch} at {}:{}", line + 1, col + 1)
        };
        match pair.partner {
            Some(partner) => format!("{} pairs with {}", place(pair.at), place(partner)),
            None => format!("{} has no partner", place(pair.at)),
        }
    }

    /// The syntax colours of the lines in view, for scripts: each line of
    /// text followed by a line with one letter under every character that
    /// has a colour (see `syntax::Kind::letter`).
    pub fn colour_lines(&mut self) -> Vec<String> {
        let ed = &mut self.tabs[self.active];
        let mut painted = Painted::default();
        // As they are once the reading has got to the view, which a
        // frame does not wait for.
        ed.colours.mark_at(&ed.doc, ed.top);
        ed.colours
            .paint(&ed.doc, ed.top, ed.rows, &[], &mut painted);
        let mut out = Vec::new();
        ed.doc.text.each_line(ed.top, |line| {
            let row = out.len() / 2;
            out.push(line.to_string());
            out.push(syntax::letters(line, painted.row(row)));
            row + 1 < ed.rows
        });
        out
    }

    /// Draws the whole window into `canvas` for a picture of it that
    /// does not depend on how much time there was: with the minimaps
    /// made to their end, which a frame leaves to the `Tick`s after it.
    pub fn render_whole(&mut self) {
        self.whole_maps = true;
        self.render();
        self.whole_maps = false;
    }

    /// Draws the whole window into `canvas`.
    pub fn render(&mut self) {
        self.draw_window();
        // The opener is drawn last, over what is under it.
        if self.opener.shown {
            let view = self.opener_view(&self.layout());
            let pen = Pen {
                canvas: &mut self.canvas,
                font: &self.font,
                theme: &self.theme,
                scale: self.scale,
                mouse: self.mouse,
                caret_on: self.caret_drawn,
            };
            draw_opener(pen, &self.opener, &view);
        }
    }

    /// Draws the row of tabs of a pane in `lay.tabs`: the active one is
    /// joined to the text below it, the others sit on the bar. A dot
    /// before the name marks unsaved changes. The line along the top of
    /// the active tab has its colour in the pane that has the `keys`,
    /// and is pale in the other one.
    fn draw_tabs(&mut self, lay: &Layout, keys: bool) {
        let (cw, lh, scale) = (self.cell_w(), self.line_h(), self.scale);
        let spots = self.tab_spots();
        let App {
            canvas,
            tabs,
            active,
            font,
            theme,
            mouse,
            ..
        } = self;
        let accent = if keys {
            theme.tab_accent
        } else {
            theme.gutter_fg
        };
        canvas.fill(lay.tabs, theme.tab_bar);
        canvas.fill(
            Rect::new(lay.tabs.x, lay.tabs.bottom() - 1, lay.tabs.w, 1),
            theme.tab_edge,
        );
        canvas.set_clip(lay.tabs);
        for (index, (spot, ed)) in spots.iter().zip(tabs.iter()).enumerate() {
            let tab = spot.tab;
            if tab.right() <= lay.tabs.x || tab.x >= lay.tabs.right() {
                continue;
            }
            let fg = if index == *active {
                canvas.fill(tab, theme.bg);
                canvas.fill(Rect::new(tab.x, tab.y, tab.w, 2 * scale), accent);
                theme.fg
            } else {
                theme.tab_fg
            };
            canvas.fill(Rect::new(tab.right() - 1, tab.y, 1, tab.h), theme.tab_edge);
            let text_y = tab.y + (tab.h - lh) / 2 + scale;
            if ed.doc.modified {
                let size = 6 * scale;
                let x = tab.x + cw + (cw - size) / 2;
                let y = tab.y + (tab.h - size) / 2 + scale;
                canvas.fill(
                    Rect::new(x + scale, y, size - 2 * scale, size),
                    theme.tab_unsaved,
                );
                canvas.fill(
                    Rect::new(x, y + scale, size, size - 2 * scale),
                    theme.tab_unsaved,
                );
            }
            draw_text(
                canvas,
                font,
                scale,
                tab.x + 3 * cw,
                text_y,
                &App::tab_name(&ed.doc),
                fg,
            );
            if spot.close.contains(mouse.0, mouse.1) {
                canvas.fill(spot.close, theme.tab_hover);
            }
            canvas.glyph(
                font.glyph('x'),
                tab.right() - 2 * cw,
                text_y - scale,
                scale,
                fg,
            );
        }
        canvas.reset_clip();
    }

    /// Draws a pane: the line numbers, the text and the scroll bars of
    /// the active tab as its `Editor` has them now, in the parts of the
    /// window that `lay` gives the pane that has the keys.
    fn draw_pane(&mut self, lay: &Layout, look: Look) {
        let (cw, lh, scale) = (self.cell_w(), self.line_h(), self.scale);
        let App {
            canvas,
            tabs,
            active,
            font,
            theme,
            painted,
            maps,
            map_tabs,
            focus,
            whole_maps,
            ..
        } = self;
        let editor = &mut tabs[*active];

        // A snapshot of the text; cheap, and it lets the editor be updated below.
        let text = editor.doc.text.clone();
        let line_count = text.line_count();
        let (top, left) = (editor.top, editor.left);
        let shown_rows = ((lay.text.h + lh - 1) / lh) as usize;
        let end_col = left + (lay.text.w / cw) as usize + 1;
        let cursor = editor.cursor();
        let (cursor_line, cursor_col) = editor.line_col(cursor.head);

        // Line numbers.
        canvas.fill(lay.gutter, theme.gutter_bg);
        canvas.set_clip(Rect::new(
            lay.gutter.x,
            lay.text.y,
            lay.gutter.w,
            lay.text.h,
        ));
        for row in 0..shown_rows {
            let line = top + row;
            if line >= line_count {
                break;
            }
            let number = (line + 1).to_string();
            let x = lay.gutter.right() - cw - number.len() as i32 * cw;
            let color = if look.keys && line == cursor_line {
                theme.gutter_current
            } else {
                theme.gutter_fg
            };
            draw_text(
                canvas,
                font,
                scale,
                x,
                lay.text.y + row as i32 * lh,
                &number,
                color,
            );
        }

        // Text, with the selections behind it.
        canvas.set_clip(lay.text);
        let view_start = text.line_to_byte(top);
        let view_end = text.line_to_byte(top + shown_rows);
        let selected: Vec<Range<usize>> = editor
            .sels
            .iter()
            .filter(|s| !s.is_empty() && s.start() <= view_end && s.end() >= view_start)
            .map(|s| s.range())
            .collect();
        let is_selected = |at: usize| selected.iter().any(|r| r.contains(&at));

        // The colours of the lines in view. Of a very long line only the
        // part in view: a character is at most four bytes and at least
        // one column.
        let wide: Vec<(usize, Range<usize>)> = (top..line_count.min(top + shown_rows))
            .filter_map(|line| {
                let range = text.line_range(line);
                (range.len() > WIDE_LINE).then(|| {
                    let from = editor.offset_of_cell(line, left) - range.start;
                    (line, from..from + (end_col - left + 1) * 4)
                })
            })
            .collect();
        editor
            .colours
            .paint(&editor.doc, top, shown_rows, &wide, painted);

        // Where the find bar's text occurs in the lines in view, and which
        // of those hits the cursor is at: the one that is selected.
        // Of a very long line, again, only those in the part in view.
        let mut marks = Vec::new();
        for line in top..line_count.min(top + shown_rows) {
            let range = text.line_range(line);
            let part = match wide.iter().find(|(long, _)| *long == line) {
                Some((_, part)) => range.start + part.start..range.end.min(range.start + part.end),
                None => range,
            };
            editor.found.hits_in(part, &mut marks);
        }
        // A hit without text is a line before the character it is at,
        // thicker for the one the cursor is at, drawn like a cursor on
        // top of the text: where each is, and whether it is that one.
        let mut thin: Vec<(i32, i32, bool)> = Vec::new();
        let current = editor
            .found
            .index_of(&cursor.range())
            .map(|_| cursor.start());
        let mut mark = 0;

        let mut widest = editor.widest;
        for row in 0..shown_rows {
            let line = top + row;
            if line >= line_count {
                break;
            }
            let y = lay.text.y + row as i32 * lh;
            if look.keys && line == cursor_line {
                canvas.fill(Rect::new(lay.text.x, y, lay.text.w, lh), theme.current_line);
            }
            let range = text.line_range(line);
            let x_of = |col: usize| lay.text_x + (col as i64 - left as i64) as i32 * cw;
            let mut col = 0;
            let mut at = range.start;
            let mut cut_short = false;
            // The spans of the line come in order; `span` is the first
            // that does not end before the character being drawn.
            let spans = painted.row(row);
            let mut span = 0;
            'line: for chunk in text.chunks(range.clone()) {
                for ch in chunk.chars() {
                    let width = editor.cells(ch, col);
                    if col + width > left {
                        if is_selected(at) {
                            canvas.fill(
                                Rect::new(x_of(col), y, width as i32 * cw, lh),
                                theme.selection,
                            );
                        }
                        // The marks come in order, as the text does.
                        while marks.get(mark).is_some_and(|hit| {
                            hit.end <= at && !(hit.is_empty() && hit.start == at)
                        }) {
                            mark += 1;
                        }
                        if let Some(hit) = marks.get(mark).filter(|hit| hit.start <= at) {
                            let cell = Rect::new(x_of(col), y, width as i32 * cw, lh);
                            if hit.is_empty() {
                                thin.push((cell.x, y, current == Some(hit.start)));
                                mark += 1;
                            } else if current == Some(hit.start) {
                                // With a line around the whole hit: along
                                // every cell, and down its two ends.
                                let first = (at == hit.start) as i32;
                                let last = (at + ch.len_utf8() == hit.end) as i32;
                                canvas.fill(cell, theme.find_current_edge);
                                canvas.fill(
                                    Rect::new(
                                        cell.x + first * scale,
                                        y + scale,
                                        cell.w - (first + last) * scale,
                                        lh - 2 * scale,
                                    ),
                                    theme.find_current,
                                );
                            } else {
                                canvas.fill(cell, theme.find_hit);
                            }
                        }
                        if let Some(pair) = look.pair
                            && (at == pair.at || Some(at) == pair.partner)
                        {
                            let (inside, edge) = if pair.partner.is_some() {
                                (theme.bracket, theme.bracket_edge)
                            } else {
                                (theme.bracket_alone, theme.bracket_alone_edge)
                            };
                            let cell = Rect::new(x_of(col), y, cw, lh);
                            canvas.fill(cell, edge);
                            canvas.fill(
                                Rect::new(
                                    cell.x + scale,
                                    y + scale,
                                    cw - 2 * scale,
                                    lh - 2 * scale,
                                ),
                                inside,
                            );
                        }
                        let off = at - range.start;
                        while span < spans.len() && spans[span].end <= off {
                            span += 1;
                        }
                        let kind = match spans.get(span) {
                            Some(found) if found.start <= off => found.kind,
                            _ => syntax::Kind::Plain,
                        };
                        let color = theme.syntax(kind);
                        if ch != ' ' && ch != '\t' {
                            canvas.glyph(font.glyph(ch), x_of(col), y, scale, color);
                        }
                        if kind == syntax::Kind::Error {
                            let line =
                                Rect::new(x_of(col), y + 14 * scale, width as i32 * cw, scale);
                            canvas.fill(line, color);
                        }
                    }
                    col += width;
                    at += ch.len_utf8();
                    if col >= end_col {
                        cut_short = true;
                        break 'line;
                    }
                }
            }
            if cut_short {
                widest = widest.max(editor.line_width(line));
            } else {
                widest = widest.max(col);
                // A selected line break shows as one more selected cell.
                if range.end < text.len() && is_selected(range.end) && col >= left {
                    canvas.fill(Rect::new(x_of(col), y, cw, lh), theme.selection);
                }
                // So does a line break that is part of a hit, and a hit
                // without text at the end of the line is a line there.
                while marks.get(mark).is_some_and(|hit| {
                    hit.end <= range.end && !(hit.is_empty() && hit.start == range.end)
                }) {
                    mark += 1;
                }
                if let Some(hit) = marks.get(mark).filter(|hit| hit.start <= range.end)
                    && col >= left
                {
                    if hit.is_empty() {
                        thin.push((x_of(col), y, current == Some(hit.start)));
                        mark += 1;
                    } else {
                        let ground = match current == Some(hit.start) {
                            true => theme.find_current,
                            false => theme.find_hit,
                        };
                        canvas.fill(Rect::new(x_of(col), y, cw, lh), ground);
                    }
                }
            }
        }
        editor.widest = widest;
        for (x, y, current) in thin {
            let w = if current { 2 * scale + 1 } else { scale + 1 };
            canvas.fill(Rect::new(x - 1, y, w, lh), theme.find_current_edge);
        }

        // Cursors: a bar in the gap before the character, paler in the
        // pane that does not have the keys.
        let caret = if look.keys {
            theme.caret
        } else {
            theme.gutter_fg
        };
        if look.carets {
            for sel in &editor.sels {
                let (line, col) = if *sel == cursor {
                    (cursor_line, cursor_col)
                } else {
                    editor.line_col(sel.head)
                };
                if line >= top && line < top + shown_rows && col >= left && col < end_col {
                    let x = lay.text_x + (col - left) as i32 * cw - 1;
                    canvas.fill(
                        Rect::new(x, lay.text.y + (line - top) as i32 * lh, scale + 1, lh),
                        caret,
                    );
                }
            }
        }

        // The minimap: a line down its left edge, the mark of what is
        // on screen, and over that the picture of the text.
        canvas.reset_clip();
        if lay.map.w > 0 {
            let within = Rect::new(lay.map.x + 1, lay.map.y, lay.map.w - 1, lay.map.h);
            // The picture of another tab than the pane showed, or in
            // another theme, has nothing to show meanwhile: more is
            // read for it with the frame, which is a frame after a
            // click or a key that is seldom pressed.
            let picture = &mut maps[*focus];
            let new = map_tabs[*focus] != Some(*active) || !picture.is_in(theme);
            if new {
                picture.forget();
                map_tabs[*focus] = Some(*active);
            }
            let budget = match (*whole_maps, new) {
                (true, _) => usize::MAX,
                (false, true) => MAP_NEW_LINES,
                (false, false) => MAP_FRAME_LINES,
            };
            map_work(picture, editor, font, theme, (within.w, within.h), budget);
            canvas.fill(lay.map, theme.bg);
            canvas.fill(
                Rect::new(lay.map.x, lay.map.y, 1, lay.map.h),
                theme.gutter_bg,
            );
            canvas.copy(within, picture.flat());
            let (off, len) = Rows::new(line_count, within.h).window(top, editor.rows);
            let thumb = if look.held_map {
                theme.bar_thumb_held
            } else {
                theme.bar_thumb
            };
            let window = Rect::new(within.x, within.y + off as i32, within.w, len as i32);
            canvas.fill(window, stained(theme.bg, MAP_WINDOW << 24 | thumb));
            let ink = picture.ink().get(off * within.w as usize..);
            canvas.stain(window, ink.unwrap_or(&[]));
        } else {
            maps[*focus].forget();
            map_tabs[*focus] = None;
        }

        // Scroll bars.
        canvas.fill(lay.vbar, theme.bar_track);
        canvas.fill(lay.hbar, theme.bar_track);
        canvas.fill(lay.corner, theme.bar_track);
        if line_count > editor.rows {
            let (off, len) = thumb(lay.vbar.h, editor.rows, line_count, top);
            let color = if look.held_v {
                theme.bar_thumb_held
            } else {
                theme.bar_thumb
            };
            canvas.fill(
                Rect::new(lay.vbar.x + 2, lay.vbar.y + off, lay.vbar.w - 4, len),
                color,
            );
        }
        if editor.content_cols() > editor.cols {
            let (off, len) = thumb(lay.hbar.w, editor.cols, editor.content_cols(), left);
            let color = if look.held_h {
                theme.bar_thumb_held
            } else {
                theme.bar_thumb
            };
            canvas.fill(
                Rect::new(lay.hbar.x + off, lay.hbar.y + 2, len, lay.hbar.h - 4),
                color,
            );
        }
        canvas.reset_clip();
    }

    /// Draws everything but the opener.
    fn draw_window(&mut self) {
        self.sync_view();
        self.editor_mut().scroll_by(0, 0);
        // The hits are those of the text as it is now.
        self.find_follow();
        let lay = self.layout();
        let bar_spots = self.find_spots(&lay);
        let (find_count, find_alarm) = self.find_count();
        let find_shift = self.field_shift(&self.find.field, bar_spots.field) as i32;
        let with_shift = self.field_shift(&self.find.with, bar_spots.with) as i32;
        let (cw, lh, scale) = (self.cell_w(), self.line_h(), self.scale);
        let caret_on = self.caret_on();
        self.caret_drawn = caret_on;
        self.dirty = false;
        let pair = self.bracket_pair();
        if (self.canvas.w, self.canvas.h) != (self.width.max(1), self.height.max(1)) {
            self.canvas.resize(self.width, self.height);
        }
        let held_v = matches!(self.drag, Drag::VBar { .. });
        let held_h = matches!(self.drag, Drag::HBar { .. });
        let held_map = matches!(self.drag, Drag::Map { .. });
        let (name, right, _) = self.status_words();
        let ends_hover = self
            .line_ends_spot()
            .filter(|spot| spot.contains(self.mouse.0, self.mouse.1) || self.ends_held.is_some());
        self.clamp_tree();
        let tree_bar = self.tree_bar();
        let tree_hover = self.tree_row_at(self.mouse.0, self.mouse.1);
        let tree_fit = self.tree_fit();
        let held_tree = matches!(self.drag, Drag::TreeBar { .. });
        let shown_tree = self.tree_shown;
        let results_view = self.results.shown.then(|| self.results_view(&lay));
        let App {
            canvas,
            tabs,
            active,
            font,
            theme,
            tree,
            ..
        } = self;

        canvas.reset_clip();
        canvas.fill(Rect::new(0, 0, canvas.w, canvas.h), theme.bg);

        // The file tree: the folder's name on top, then one row per entry,
        // moved right by its depth, with a triangle before each folder.
        if let Some(tree) = tree.as_ref().filter(|_| shown_tree) {
            let (head, list) = (lay.tree_head, lay.tree_list);
            canvas.fill(lay.panel, theme.tree_bg);
            canvas.fill(head, theme.tab_bar);
            canvas.fill(
                Rect::new(head.x, head.bottom() - 1, head.w, 1),
                theme.tab_edge,
            );
            canvas.set_clip(Rect::new(head.x, head.y, head.w - cw / 2, head.h));
            draw_text(
                canvas,
                font,
                scale,
                head.x + cw,
                head.y + (head.h - lh) / 2 + scale,
                &tree.root_name(),
                theme.fg,
            );
            let bar_w = tree_bar.map_or(0, |bar| bar.w);
            canvas.set_clip(Rect::new(list.x, list.y, list.w - bar_w, list.h));
            // The file in the active tab is picked out, if it is listed.
            let front = tabs[*active].doc.real_path();
            let rows = tree.rows.iter().enumerate().skip(tree.top);
            for (index, row) in rows.take(tree_fit + 1) {
                let y = list.y + (index - tree.top) as i32 * lh;
                let whole = Rect::new(list.x, y, list.w, lh);
                let is_note = matches!(row.kind, Kind::Note { .. });
                if row.kind == Kind::File && front.as_ref() == Some(&row.path) {
                    canvas.fill(whole, theme.tree_active);
                } else if tree_hover == Some(index) && !is_note {
                    canvas.fill(whole, theme.tree_hover);
                }
                let x = list.x + cw / 2 + row.depth as i32 * TREE_INDENT * cw;
                let color = match row.kind {
                    Kind::Folder { open } => {
                        draw_triangle(canvas, x, y, scale, open, theme.tab_fg);
                        theme.fg
                    }
                    Kind::File => theme.fg,
                    Kind::Note { alarm: true } => theme.status_alarm,
                    Kind::Note { alarm: false } => theme.gutter_fg,
                };
                draw_text(canvas, font, scale, x + 2 * cw, y, &row.name, color);
            }
            canvas.reset_clip();
            if let Some(bar) = tree_bar {
                canvas.fill(bar, theme.bar_track);
                let (off, len) = thumb(bar.h, tree_fit, tree.rows.len(), tree.top);
                let color = if held_tree {
                    theme.bar_thumb_held
                } else {
                    theme.bar_thumb
                };
                canvas.fill(Rect::new(bar.x + 2, bar.y + off, bar.w - 4, len), color);
            }
            canvas.fill(
                Rect::new(lay.panel.right() - 1, lay.panel.y, 1, lay.panel.h),
                theme.tab_edge,
            );
        }

        canvas.reset_clip();
        // The text: the pane that has the keys and, in a window that is
        // split, the other one beside it, with a line between the two.
        // While a file name is being typed the only cursor shown is the
        // one in the prompt, and while the find bar, the results panel
        // or the opener has the keys, the one there.
        let find_has_keys =
            self.find.shown && self.find.focus && self.prompt.is_none() && !self.opener.shown;
        let results_have_keys = results_view.as_ref().is_some_and(|view| view.has_keys);
        let text_has_keys =
            self.prompt.is_none() && !find_has_keys && !results_have_keys && !self.opener.shown;
        self.draw_tabs(&lay, true);
        self.draw_pane(
            &lay,
            Look {
                keys: true,
                carets: caret_on && text_has_keys,
                pair,
                held_v,
                held_h,
                held_map,
            },
        );
        if self.split {
            self.in_other_pane(|app| {
                let lay = app.layout();
                app.draw_tabs(&lay, false);
                app.draw_pane(
                    &lay,
                    Look {
                        keys: false,
                        carets: true,
                        pair: None,
                        held_v: false,
                        held_h: false,
                        held_map: false,
                    },
                );
            });
            self.canvas.fill(lay.divider, self.theme.tab_edge);
        }
        let App {
            canvas,
            font,
            theme,
            message,
            alarm,
            prompt,
            mouse,
            find,
            results,
            ..
        } = self;

        // The find bar: an arrow for its second row, the text looked for
        // in a box, the count of hits or what is wrong with the pattern,
        // the three options and a cross to close it; in the second row
        // what a hit is replaced with, and the two buttons.
        if find.shown {
            let bar = lay.find;
            canvas.fill(bar, theme.status_bg);
            canvas.fill(Rect::new(bar.x, bar.y, bar.w, 1), theme.status_edge);
            canvas.set_clip(bar);
            let text_y = |boxed: Rect| boxed.y + (boxed.h - lh) / 2;
            let inside = |rect: Rect| Rect::new(rect.x + 1, rect.y + 1, rect.w - 2, rect.h - 2);
            let cells = |text: &str| text.chars().count() as i32;
            let first_y = text_y(bar_spots.field);
            // The arrow points down while the second row is there.
            let arrow = if find.replacing { 'v' } else { '>' };
            if bar_spots.more.contains(mouse.0, mouse.1) {
                canvas.fill(
                    Rect::new(bar.x + 2, bar_spots.field.y, 2 * cw - 4, bar_spots.field.h),
                    theme.tab_hover,
                );
            }
            if bar_spots.more.w > 0 {
                canvas.glyph(
                    font.glyph(arrow),
                    bar.x + cw / 2,
                    first_y,
                    scale,
                    theme.tab_fg,
                );
            }
            // The two boxes. The one the keys go to has the accent's
            // colour around it, and the caret.
            let boxes = [
                (
                    bar_spots.field,
                    bar_spots.label,
                    &find.field,
                    find_shift,
                    false,
                ),
                (
                    bar_spots.with,
                    bar_spots.with_label,
                    &find.with,
                    with_shift,
                    true,
                ),
            ];
            for (boxed, label, field, shift, is_with) in boxes {
                if boxed.w <= 0 {
                    continue;
                }
                let y = text_y(boxed);
                draw_text(
                    canvas,
                    font,
                    scale,
                    bar.x + 2 * cw,
                    y,
                    label,
                    theme.status_fg,
                );
                let has_keys = find_has_keys && find.in_with == is_with;
                let edge = if has_keys {
                    theme.tab_accent
                } else {
                    theme.tab_edge
                };
                canvas.fill(boxed, edge);
                canvas.fill(inside(boxed), theme.bg);
                canvas.set_clip(inside(boxed).intersect(bar));
                let x = boxed.x + cw / 2 - shift * cw;
                if find.all && has_keys {
                    let all = Rect::new(x, y, cells(&field.text) * cw, lh);
                    canvas.fill(all, theme.selection);
                }
                draw_text(canvas, font, scale, x, y, &field.text, theme.fg);
                if has_keys && caret_on {
                    let before = cells(&field.text[..field.caret]);
                    canvas.fill(
                        Rect::new(x + before * cw - 1, y, scale + 1, lh),
                        theme.caret,
                    );
                }
                canvas.set_clip(bar);
            }
            let count_w = bar_spots.count_end - bar_spots.count_x;
            canvas.set_clip(Rect::new(bar_spots.count_x, bar.y, count_w, bar.h));
            let color = if find_alarm {
                theme.status_alarm
            } else {
                theme.status_fg
            };
            draw_text(
                canvas,
                font,
                scale,
                bar_spots.count_x,
                first_y,
                &cut_to(&find_count, (count_w / cw).max(0) as usize),
                color,
            );
            canvas.set_clip(bar);
            // Options are lit while they are on; buttons only under the
            // mouse.
            for (rect, label, on) in [
                (bar_spots.case, bar_spots.case_label, find.case),
                (bar_spots.word, bar_spots.word_label, find.word),
                (bar_spots.regex, bar_spots.regex_label, find.regex),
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
            for (rect, label) in [
                (bar_spots.one, bar_spots.one_label),
                (bar_spots.all, bar_spots.all_label),
            ] {
                if rect.w <= 0 {
                    continue;
                }
                let ground = if rect.contains(mouse.0, mouse.1) {
                    theme.tab_hover
                } else {
                    theme.status_bg
                };
                canvas.fill(rect, theme.tab_edge);
                canvas.fill(inside(rect), ground);
                draw_text(
                    canvas,
                    font,
                    scale,
                    rect.x + cw,
                    text_y(rect),
                    label,
                    theme.fg,
                );
            }
            let cross = bar_spots.close;
            if cross.contains(mouse.0, mouse.1) {
                canvas.fill(
                    Rect::new(
                        cross.x + cw / 2,
                        bar_spots.field.y,
                        2 * cw,
                        bar_spots.field.h,
                    ),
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
            canvas.reset_clip();
        }

        if let Some(view) = &results_view {
            let pen = Pen {
                canvas: &mut *canvas,
                font: &*font,
                theme: &*theme,
                scale,
                mouse: *mouse,
                caret_on,
            };
            draw_results(pen, results, view);
        }

        // Status line: file and messages on the left, position on the right.
        canvas.fill(lay.status, theme.status_bg);
        canvas.fill(
            Rect::new(lay.status.x, lay.status.y, lay.status.w, 1),
            theme.status_edge,
        );
        let text_y = lay.status.y + 1 + (lay.status.h - 1 - lh) / 2;
        let color = if *alarm {
            theme.status_alarm
        } else {
            theme.status_note
        };
        let room = ((lay.status.w / cw) as usize).saturating_sub(2);
        if let Some(prompt) = prompt {
            // A file name being typed has the line to itself, with what to
            // press, or what went wrong, at the right end.
            let asked = format!("{PROMPT_LABEL}{}", prompt.field.text);
            let (words, words_color) = if message.is_empty() {
                (PROMPT_HINT, theme.gutter_fg)
            } else {
                (message.as_str(), color)
            };
            let words_cells = words.chars().count();
            let beside = asked.chars().count() + 3 + words_cells <= room;
            if !message.is_empty() && !beside {
                // No room for both: the message first, and the next key
                // brings the name back.
                draw_text(
                    canvas,
                    font,
                    scale,
                    cw,
                    text_y,
                    &cut_to(message, room),
                    color,
                );
                return;
            }
            if beside {
                let x = lay.status.right() - cw - words_cells as i32 * cw;
                draw_text(canvas, font, scale, x, text_y, words, words_color);
            }
            // A name longer than the line is shown up to the caret.
            let typed = &prompt.field.text[..prompt.field.caret];
            let caret_cell = PROMPT_LABEL.len() + typed.chars().count();
            let shift = (caret_cell + 1).saturating_sub(room);
            canvas.set_clip(Rect::new(
                cw - 1,
                lay.status.y,
                room as i32 * cw + 1,
                lay.status.h,
            ));
            let x = cw - (shift as i32) * cw;
            draw_text(canvas, font, scale, x, text_y, &asked, theme.status_fg);
            if caret_on {
                canvas.fill(
                    Rect::new(x + caret_cell as i32 * cw - 1, text_y, scale + 1, lh),
                    theme.caret,
                );
            }
            canvas.reset_clip();
            return;
        }
        let right_x = lay.status.right() - cw - right.chars().count() as i32 * cw;
        // A message that does not fit beside the position takes its place:
        // being told why a save failed matters more than the column number.
        let left_cells = 1 + name.chars().count() + 3 + message.chars().count() + 2;
        let message_wins = status_right_x(lay.status, cw, &name, message, &right).is_none();
        let mut shown = message.clone();
        let mut show_name = true;
        if message_wins {
            // Still too long for the whole line: the file name goes next, and
            // as a last resort the end of the message, visibly cut.
            show_name = left_cells - 3 <= room;
            shown = cut_to(&shown, room);
        } else {
            // The line ends can be clicked on, and show it under the mouse.
            if let Some(spot) = ends_hover {
                canvas.fill(spot, theme.tab_hover);
            }
            draw_text(
                canvas,
                font,
                scale,
                right_x,
                text_y,
                &right,
                theme.status_fg,
            );
            canvas.set_clip(Rect::new(
                lay.status.x,
                lay.status.y,
                right_x - 2 * cw,
                lay.status.h,
            ));
        }
        let mut x = cw;
        if show_name {
            x = draw_text(canvas, font, scale, x, text_y, &name, theme.status_fg) + 3 * cw;
        }
        draw_text(canvas, font, scale, x, text_y, &shown, color);
        canvas.reset_clip();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::Document;
    use crate::document::tests::{Fed, TestDir};
    use crate::editor::UNDO_PAUSE_MS;

    const CTRL: Mods = Mods::CTRL;
    const SHIFT: Mods = Mods::SHIFT;
    const NONE: Mods = Mods::NONE;

    fn app(text: &str) -> App {
        let editor = Editor::new(Document::from_bytes(text.as_bytes().to_vec()));
        let mut app = App::new(editor, Box::new(MemoryClipboard::default()), 640, 424);
        app.blink = false;
        app
    }

    fn text(app: &App) -> String {
        app.editor().doc.text.to_string()
    }

    fn key(app: &mut App, key: Key, mods: Mods) {
        app.handle(Event::Key { key, mods });
    }

    fn typed(app: &mut App, text: &str) {
        app.handle(Event::Text(text.to_string()));
    }

    fn press(app: &mut App, line: usize, col: usize, clicks: u8, mods: Mods) {
        let (x, y) = app.cell_to_pixel(line, col).expect("cell is in view");
        app.handle(Event::MouseDown {
            x,
            y,
            button: Button::Left,
            clicks,
            mods,
        });
    }

    fn release(app: &mut App) {
        let (x, y) = app.mouse;
        app.handle(Event::MouseUp {
            x,
            y,
            button: Button::Left,
        });
    }

    fn click(app: &mut App, line: usize, col: usize) {
        press(app, line, col, 1, NONE);
        release(app);
    }

    fn move_to(app: &mut App, line: usize, col: usize) {
        let (x, y) = app.cell_to_pixel(line, col).expect("cell is in view");
        app.handle(Event::MouseMove { x, y });
    }

    fn selection(app: &App) -> String {
        app.editor().selected_text().unwrap_or_default()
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

    #[test]
    fn layout_fills_the_window_without_overlap() {
        let app = app("hello");
        let lay = app.layout();
        assert_eq!(lay.tabs, Rect::new(0, 0, 640, 24));
        assert_eq!(lay.gutter, Rect::new(0, 24, 40, 378));
        assert_eq!(lay.text, Rect::new(40, 24, 505, 364));
        assert_eq!(lay.map, Rect::new(545, 24, 81, 378));
        assert_eq!(lay.vbar, Rect::new(626, 24, 14, 364));
        assert_eq!(lay.hbar, Rect::new(40, 388, 505, 14));
        assert_eq!(lay.corner, Rect::new(626, 388, 14, 14));
        assert_eq!(lay.status, Rect::new(0, 402, 640, 22));
        assert_eq!((app.editor().rows, app.editor().cols), (22, 62));
    }

    #[test]
    fn keys_and_text_edit_the_document() {
        let mut app = app("");
        // The line after the `{` is indented by Enter, and the `}` goes
        // back out by itself.
        typed(&mut app, "fn main() {");
        key(&mut app, Key::Enter, NONE);
        typed(&mut app, "body");
        key(&mut app, Key::Enter, NONE);
        typed(&mut app, "}");
        assert_eq!(text(&app), "fn main() {\n\tbody\n}");
        key(&mut app, Key::Up, NONE);
        key(&mut app, Key::End, NONE);
        key(
            &mut app,
            Key::Left,
            Mods {
                ctrl: true,
                shift: true,
                alt: false,
            },
        );
        typed(&mut app, "x");
        assert_eq!(text(&app), "fn main() {\n\tx\n}");
        key(&mut app, Key::Home, CTRL);
        key(&mut app, Key::Delete, CTRL);
        assert_eq!(text(&app), "main() {\n\tx\n}");
    }

    #[test]
    fn tab_replaces_a_selection_within_a_line_and_indents_several_lines() {
        let mut app = app("one two\nthree\n");
        app.editor_mut().select(4, 7);
        key(&mut app, Key::Tab, NONE);
        assert_eq!(text(&app), "one \t\nthree\n");
        app.editor_mut().select(0, 8);
        key(&mut app, Key::Tab, NONE);
        assert_eq!(text(&app), "\tone \t\n\tthree\n");
        assert_eq!(selection(&app), "\tone \t\n\tth");
        assert!(app.message.is_empty());
        key(&mut app, Key::Tab, SHIFT);
        assert_eq!(text(&app), "one \t\nthree\n");
        assert_eq!(selection(&app), "one \t\nth");
        // Ctrl+Z, once for each key.
        key(&mut app, Key::Char('z'), CTRL);
        assert_eq!(text(&app), "\tone \t\n\tthree\n");
        key(&mut app, Key::Char('z'), CTRL);
        assert_eq!(text(&app), "one \t\nthree\n");
        key(&mut app, Key::Char('z'), CTRL);
        assert_eq!(text(&app), "one two\nthree\n");
    }

    #[test]
    fn movement_keys_with_and_without_shift() {
        let lines: Vec<String> = (1..=60)
            .map(|i| format!("    let v{i} = call({i});"))
            .collect();
        let mut app = app(&lines.join("\n"));
        let both = Mods {
            ctrl: true,
            shift: true,
            alt: false,
        };
        let place = |app: &App| app.status_line().split("  |  ").nth(1).unwrap().to_string();

        key(&mut app, Key::Down, NONE);
        key(&mut app, Key::Home, NONE);
        assert_eq!(place(&app), "Ln 2, Col 5   60 lines   UTF-8   LF");
        key(&mut app, Key::Home, NONE);
        assert_eq!(place(&app), "Ln 2, Col 1   60 lines   UTF-8   LF");
        key(&mut app, Key::Right, CTRL);
        key(&mut app, Key::Right, CTRL);
        assert_eq!(place(&app), "Ln 2, Col 9   60 lines   UTF-8   LF");
        key(&mut app, Key::Right, both);
        assert_eq!(place(&app), "Ln 2, Col 12   Sel 3   60 lines   UTF-8   LF");
        assert_eq!(selection(&app), "v2 ");
        key(&mut app, Key::Left, both);
        key(&mut app, Key::Left, both);
        assert_eq!(selection(&app), "let ");
        key(&mut app, Key::End, SHIFT);
        assert_eq!(selection(&app), "v2 = call(2);");
        key(&mut app, Key::Home, SHIFT);
        assert_eq!(selection(&app), "let ");
        key(&mut app, Key::Home, SHIFT);
        assert_eq!(selection(&app), "    let ");

        // 22 rows are in view, so a page is 21 lines.
        key(&mut app, Key::PageDown, NONE);
        assert_eq!(place(&app), "Ln 23, Col 1   60 lines   UTF-8   LF");
        key(&mut app, Key::PageDown, SHIFT);
        assert_eq!(
            place(&app),
            "Ln 44, Col 1   Sel 504   60 lines   UTF-8   LF"
        );
        key(&mut app, Key::PageUp, SHIFT);
        assert_eq!(selection(&app), "");
        key(&mut app, Key::Down, SHIFT);
        key(&mut app, Key::Up, SHIFT);
        key(&mut app, Key::Up, SHIFT);
        assert_eq!(selection(&app), "    let v22 = call(22);\n");
        assert_eq!(app.editor().cursor().head, app.editor().cursor().start());

        key(&mut app, Key::End, CTRL);
        assert_eq!(place(&app), "Ln 60, Col 24   60 lines   UTF-8   LF");
        key(&mut app, Key::Home, both);
        assert_eq!(
            place(&app),
            "Ln 1, Col 1   Sel 1,421   60 lines   UTF-8   LF"
        );
        key(&mut app, Key::Home, CTRL);
        key(&mut app, Key::End, both);
        assert_eq!(selection(&app).len(), 1421);
        assert_eq!(
            app.status_line(),
            "untitled  |  Ln 60, Col 24   Sel 1,421   60 lines   UTF-8   LF"
        );
    }

    #[test]
    fn control_characters_and_shortcut_letters_are_not_typed() {
        let mut app = app("");
        typed(&mut app, "a\u{3}\u{7f}b");
        key(&mut app, Key::Char('c'), NONE);
        key(&mut app, Key::Char('k'), CTRL);
        key(
            &mut app,
            Key::Char('a'),
            Mods {
                ctrl: false,
                shift: false,
                alt: true,
            },
        );
        assert_eq!(text(&app), "ab");
    }

    #[test]
    fn copy_cut_and_paste_go_through_the_clipboard() {
        let mut app = app("one two");
        key(
            &mut app,
            Key::Right,
            Mods {
                ctrl: true,
                shift: true,
                alt: false,
            },
        );
        key(&mut app, Key::Char('c'), CTRL);
        key(&mut app, Key::End, NONE);
        key(&mut app, Key::Char('v'), CTRL);
        assert_eq!(text(&app), "one twoone ");
        key(&mut app, Key::Char('a'), CTRL);
        key(&mut app, Key::Char('x'), CTRL);
        assert_eq!(text(&app), "");
        key(&mut app, Key::Char('v'), CTRL);
        key(&mut app, Key::Char('v'), CTRL);
        assert_eq!(text(&app), "one twoone one twoone ");

        // Text from another program arrives with its own line ends.
        app.clipboard.set("a\r\nb");
        key(&mut app, Key::Char('a'), CTRL);
        key(&mut app, Key::Insert, SHIFT);
        assert_eq!(text(&app), "a\nb");
    }

    #[test]
    fn paste_falls_back_to_the_last_copy_when_the_clipboard_is_empty() {
        struct Broken;
        impl Clipboard for Broken {
            fn get(&mut self) -> Option<String> {
                None
            }
            fn set(&mut self, _: &str) -> bool {
                false
            }
        }
        let mut app = app("abc");
        app.clipboard = Box::new(Broken);
        key(&mut app, Key::Char('a'), CTRL);
        key(&mut app, Key::Char('c'), CTRL);
        assert!(
            app.message
                .starts_with("Copied 3 bytes for pasting in minicode only")
        );
        key(&mut app, Key::End, NONE);
        key(&mut app, Key::Char('v'), CTRL);
        assert_eq!(text(&app), "abcabc");
    }

    #[test]
    fn save_writes_the_file_and_reports_it() {
        let dir = TestDir::new("app-save");
        let path = dir.file("a.txt");
        std::fs::write(&path, "first\n").unwrap();
        let mut app = App::new(
            Editor::new(Document::open(&path).unwrap()),
            Box::new(MemoryClipboard::default()),
            640,
            400,
        );
        key(&mut app, Key::End, CTRL);
        typed(&mut app, "second");
        assert_eq!(app.title(), "*a.txt - minicode");
        key(&mut app, Key::Char('s'), CTRL);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "first\nsecond");
        assert_eq!(app.message, "Saved a.txt (12 bytes)");
        assert_eq!(app.title(), "a.txt - minicode");
    }

    #[test]
    fn a_windows_file_with_a_stray_unix_line_is_saved_as_a_windows_file() {
        let dir = TestDir::new("app-save-line-ends");
        let path = dir.file("dos.txt");
        std::fs::write(&path, "one\r\ntwo\nthree\r\nfour\r\n").unwrap();
        let mut app = App::new(
            Editor::new(Document::open(&path).unwrap()),
            Box::new(MemoryClipboard::default()),
            640,
            400,
        );
        assert!(
            app.status_line()
                .ends_with("5 lines   UTF-8   CRLF (mixed)")
        );
        // End is the end of what the line says: nothing typed there comes
        // between the CR and the LF, and Enter adds both.
        key(&mut app, Key::End, NONE);
        typed(&mut app, "!");
        key(&mut app, Key::Enter, NONE);
        typed(&mut app, "new");
        app.clipboard.set("a\nb");
        key(&mut app, Key::Char('v'), CTRL);
        key(&mut app, Key::Char('s'), CTRL);
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            "one!\r\nnewa\r\nb\r\ntwo\nthree\r\nfour\r\n"
        );
        assert_eq!(app.message, "Saved dos.txt (32 bytes)");
        // With the Unix line joined to the next, all of the file is one kind.
        key(&mut app, Key::Down, NONE);
        key(&mut app, Key::End, NONE);
        key(&mut app, Key::Delete, NONE);
        assert!(app.status_line().ends_with("6 lines   UTF-8   CRLF"));
        key(&mut app, Key::Char('z'), CTRL);
        assert!(
            app.status_line()
                .ends_with("7 lines   UTF-8   CRLF (mixed)")
        );
        // What is copied leaves with plain line breaks, as from any file.
        key(&mut app, Key::Char('a'), CTRL);
        key(&mut app, Key::Char('c'), CTRL);
        assert_eq!(
            app.clipboard.get().as_deref(),
            Some("one!\nnewa\nb\ntwo\nthree\nfour\n")
        );
    }

    #[test]
    fn a_click_on_the_line_ends_in_the_status_line_changes_them_all() {
        let dir = TestDir::new("app-line-ends-click");
        let path = dir.file("dos.txt");
        let file = "one\r\ntwo\nthree\r\nfour\r\n";
        std::fs::write(&path, file).unwrap();
        let mut app = App::new(
            Editor::new(Document::open(&path).unwrap()),
            Box::new(MemoryClipboard::default()),
            640,
            400,
        );
        app.blink = false;
        let ends = |app: &App| app.status_line().rsplit("   ").next().unwrap().to_string();
        let on_disk = || std::fs::read_to_string(&path).unwrap();
        let click_ends = |app: &mut App, button: Button| {
            let spot = app.line_ends_pixel().expect("the line ends are shown");
            click_at(app, spot, button);
        };
        assert_eq!(ends(&app), "CRLF (mixed)");

        // The first click makes all of a mixed file the kind most of it
        // is. Nothing is written before the file is saved.
        click_ends(&mut app, Button::Left);
        assert_eq!(ends(&app), "CRLF");
        assert_eq!(app.message, "All line ends are now CRLF");
        assert_eq!(app.title(), "*dos.txt - minicode");
        assert_eq!(text(&app), "one\ntwo\nthree\nfour\n");
        assert_eq!(on_disk(), file);
        key(&mut app, Key::Char('s'), CTRL);
        assert_eq!(on_disk(), "one\r\ntwo\r\nthree\r\nfour\r\n");
        assert_eq!(app.title(), "dos.txt - minicode");

        // The next one makes them the other kind, and what is typed
        // after it goes with them.
        click_ends(&mut app, Button::Left);
        assert_eq!(ends(&app), "LF");
        assert_eq!(app.message, "All line ends are now LF");
        key(&mut app, Key::End, NONE);
        key(&mut app, Key::Enter, NONE);
        key(&mut app, Key::Char('s'), CTRL);
        assert_eq!(on_disk(), "one\n\ntwo\nthree\nfour\n");

        // Each is a step of undo, back to the file as it was opened.
        key(&mut app, Key::Char('z'), CTRL);
        assert_eq!((text(&app).len(), ends(&app).as_str()), (19, "LF"));
        key(&mut app, Key::Char('z'), CTRL);
        assert_eq!(ends(&app), "CRLF");
        key(&mut app, Key::Char('z'), CTRL);
        assert_eq!(ends(&app), "CRLF (mixed)");
        key(&mut app, Key::Char('s'), CTRL);
        assert_eq!(on_disk(), file);
        key(&mut app, Key::Char('y'), CTRL);
        assert_eq!(ends(&app), "CRLF");
        assert_eq!(app.title(), "*dos.txt - minicode");

        // Only the left button does it, and only on those words.
        click_ends(&mut app, Button::Right);
        click_ends(&mut app, Button::Middle);
        let spot = app.line_ends_spot().unwrap();
        click_at(&mut app, (spot.x - 1, spot.y + 2), Button::Left);
        click_at(&mut app, (spot.right(), spot.y + 2), Button::Left);
        assert_eq!(ends(&app), "CRLF");
        // They show under the mouse that they can be clicked on.
        let hover = app.theme.tab_hover;
        app.render();
        assert_eq!(count_color(&app, spot, hover), 0);
        app.handle(Event::MouseMove {
            x: spot.x,
            y: spot.y,
        });
        app.render();
        assert!(count_color(&app, spot, hover) > 100);

        // A message that has taken their place is not clicked through,
        // nor is a file name that is being asked for.
        let at = app.line_ends_pixel().unwrap();
        app.warn("NOT SAVED: ".to_string() + &"a long reason ".repeat(5));
        assert_eq!(app.line_ends_pixel(), None);
        click_at(&mut app, at, Button::Left);
        assert_eq!((ends(&app).as_str(), app.message.as_str()), ("CRLF", ""));
        key(&mut app, Key::Char('s'), CTRL_SHIFT);
        assert_eq!(app.line_ends_pixel(), None);
        click_at(&mut app, at, Button::Left);
        assert!(app.prompt.is_none());
        assert_eq!(ends(&app), "CRLF");
        click_at(&mut app, at, Button::Left);
        assert_eq!(ends(&app), "LF");

        // A text without a line break: the kind is for the lines to come.
        key(&mut app, Key::Char('n'), CTRL);
        typed(&mut app, "new");
        click_ends(&mut app, Button::Left);
        assert_eq!(app.message, "New lines will end in CRLF");
        key(&mut app, Key::Enter, NONE);
        let mut out = Vec::new();
        app.editor().doc.write_to(&mut out).unwrap();
        assert_eq!(out, b"new\r\n");
    }

    #[test]
    fn a_latin1_file_shows_its_letters_and_is_saved_as_latin1() {
        let dir = TestDir::new("app-latin1");
        let path = dir.file("menu.txt");
        let file = b"\r\ncaf\xE9 cr\xE8me \xC0 la carte\r\nGr\xFC\xDFe \x93so\x94 \xBFno?\r\n";
        std::fs::write(&path, file).unwrap();
        let mut app = App::new(
            Editor::new(Document::open(&path).unwrap()),
            Box::new(MemoryClipboard::default()),
            640,
            400,
        );
        app.blink = false;
        assert!(app.status_line().ends_with("4 lines   Latin-1   CRLF"));
        let lines = ["café crème À la carte", "Grüße \u{93}so\u{94} ¿no?"];
        assert_eq!(text(&app), format!("\n{}\n{}\n", lines[0], lines[1]));

        // Each character is drawn as the font has it, to the pixel. The
        // two bytes that are no characters of Latin-1 are boxes.
        app.render();
        let (font, lay, fg) = (Font::builtin(), app.layout(), app.theme.fg);
        let drawn = |app: &App, line: i32, col: i32| -> [u8; 16] {
            let (x, y) = (lay.text_x + col * 8, lay.text.y + line * 16);
            std::array::from_fn(|row| {
                (0..8).fold(0, |bits, i| {
                    bits << 1 | u8::from(app.canvas.pixel(x + i, y + row as i32) == fg)
                })
            })
        };
        let boxed = *font.glyph('\u{1}');
        for (line, words) in lines.iter().enumerate() {
            for (col, ch) in words.chars().enumerate() {
                let glyph = drawn(&app, line as i32 + 1, col as i32);
                assert_eq!(glyph, *font.glyph(ch), "{ch:?}");
                assert_eq!(glyph == boxed, ('\u{80}'..'\u{A0}').contains(&ch), "{ch:?}");
            }
        }

        // What is typed is saved a byte a character, and a character
        // Latin-1 has no byte for as a question mark. The rest of the
        // file is as it was.
        key(&mut app, Key::Down, NONE);
        typed(&mut app, "né à Æ €, ");
        key(&mut app, Key::Char('s'), CTRL);
        let edited = b"\r\nn\xE9 \xE0 \xC6 ?, caf\xE9 cr\xE8me \xC0 la carte\r\nGr\xFC\xDFe \x93so\x94 \xBFno?\r\n";
        assert_eq!(std::fs::read(&path).unwrap(), edited);
        assert!(app.status_line().ends_with("Latin-1   CRLF"));
        // Under another name it is the same file.
        let copy = dir.file("copy.txt");
        ask_save_as(&mut app, copy.to_str().unwrap());
        key(&mut app, Key::Enter, NONE);
        assert_eq!(std::fs::read(&copy).unwrap(), edited);
        let again = Document::open(&copy).unwrap();
        assert_eq!(again.encoding.label(), "Latin-1");
        assert_eq!(again.text.to_string(), text(&app));
    }

    #[test]
    fn a_utf16_file_is_read_edited_and_saved_as_utf16() {
        let utf16 = |text: &str| -> Vec<u8> {
            let text = format!("\u{FEFF}{text}");
            text.encode_utf16().flat_map(u16::to_be_bytes).collect()
        };
        let dir = TestDir::new("app-utf16");
        let path = dir.file("notes.txt");
        std::fs::write(&path, utf16("\r\nGröße: 5 µm\r\n")).unwrap();
        let mut app = App::new(
            Editor::new(Document::open(&path).unwrap()),
            Box::new(MemoryClipboard::default()),
            640,
            400,
        );
        app.blink = false;
        assert!(app.status_line().ends_with("3 lines   UTF-16 BE   CRLF"));
        assert_eq!(text(&app), "\nGröße: 5 µm\n");
        // It is on screen as text: the first letters of its second line.
        app.render();
        let (font, lay, fg) = (Font::builtin(), app.layout(), app.theme.fg);
        for (col, ch) in "Größe".chars().enumerate() {
            let (x, y) = (lay.text_x + col as i32 * 8, lay.text.y + 16);
            let dots: u32 = font.glyph(ch).iter().map(|row| row.count_ones()).sum();
            assert_eq!(count_color(&app, Rect::new(x, y, 8, 16), fg), dots as usize);
        }
        // What is typed and pasted goes in whole, and the file is saved
        // as it was read: the same mark, the same order, the same line ends.
        key(&mut app, Key::Down, NONE);
        typed(&mut app, "€ ");
        key(&mut app, Key::End, NONE);
        key(&mut app, Key::Enter, NONE);
        app.clipboard.set("𝄞 →");
        key(&mut app, Key::Char('v'), CTRL);
        key(&mut app, Key::Char('s'), CTRL);
        let saved = utf16("\r\n€ Größe: 5 µm\r\n𝄞 →\r\n");
        assert_eq!(std::fs::read(&path).unwrap(), saved);
        assert_eq!(app.message, "Saved notes.txt (48 bytes)");
        assert!(app.status_line().ends_with("UTF-16 BE   CRLF"));
        // The line ends are converted in it as in any file.
        key(&mut app, Key::Home, NONE);
        let spot = app.line_ends_pixel().unwrap();
        click_at(&mut app, spot, Button::Left);
        key(&mut app, Key::Char('s'), CTRL);
        let unix = utf16("\n€ Größe: 5 µm\n𝄞 →\n");
        assert_eq!(std::fs::read(&path).unwrap(), unix);
    }

    /// An editor on a text that is read from what the test sends, as
    /// a big file is read from the disk, under the name `name`.
    fn fed(dir: &TestDir, name: &str) -> (App, std::sync::mpsc::Sender<Vec<u8>>) {
        let (mut doc, to) = Fed::document();
        doc.path = Some(dir.file(name));
        let mut app = App::new(
            Editor::new(doc),
            Box::new(MemoryClipboard::default()),
            640,
            400,
        );
        app.blink = false;
        (app, to)
    }

    /// Lets the window take what is read, as its ticks do, until `done`.
    fn read_until(app: &mut App, done: impl Fn(&App) -> bool) {
        for _ in 0..2000 {
            if done(app) {
                return;
            }
            app.loads_take(Duration::from_millis(10));
            app.handle(Event::Tick);
        }
        panic!("nothing more was read: {}", app.status_line());
    }

    fn numbered(lines: std::ops::Range<usize>) -> Vec<u8> {
        let lines: String = lines.map(|n| format!("line {n}\n")).collect();
        lines.into_bytes()
    }

    #[test]
    fn a_file_that_is_still_being_read_is_shown_and_moved_in_but_not_edited() {
        let dir = TestDir::new("app-reading");
        let (mut app, to) = fed(&dir, "big.txt");
        assert!(app.loading() && app.wait_ms() == Some(LOAD_POLL_MS));
        assert!(
            app.status_line()
                .starts_with("big.txt (reading, 0 MB so far)  |")
        );
        to.send(numbered(0..50)).unwrap();
        read_until(&mut app, |app| app.editor().doc.text.len() > 0);
        assert!(app.needs_redraw());
        assert_eq!(app.editor().doc.text.line_count(), 51);
        assert!(app.status_line().contains("51 lines   UTF-8   LF"));

        // The cursor moves and text is selected and copied as in any file.
        key(&mut app, Key::Down, NONE);
        key(&mut app, Key::End, Mods::SHIFT);
        key(&mut app, Key::Char('c'), CTRL);
        assert_eq!(app.clipboard.get().as_deref(), Some("line 1"));
        // Nothing changes the text: not typing, not a key, not a paste,
        // not a click on the line ends.
        let before = text(&app);
        typed(&mut app, "x");
        let wait = "big.txt is still being read: it can be edited when it is all here";
        assert_eq!(app.message, wait);
        assert!(!app.alarmed());
        key(&mut app, Key::Right, NONE);
        assert_eq!(app.message, "");
        for (press, mods) in [
            (Key::Enter, NONE),
            (Key::Backspace, NONE),
            (Key::Delete, NONE),
            (Key::Tab, NONE),
            (Key::Char('v'), CTRL),
            (Key::Char('x'), CTRL),
            (Key::Char('z'), CTRL),
            (Key::Char('d'), CTRL_SHIFT),
            (Key::Char('/'), CTRL),
        ] {
            key(&mut app, press, mods);
            assert_eq!(text(&app), before, "after {press:?}");
        }
        key(&mut app, Key::Left, NONE);
        let spot = app.line_ends_pixel().unwrap();
        click_at(&mut app, spot, Button::Left);
        assert_eq!(app.message, wait);
        assert!(app.status_line().ends_with("UTF-8   LF"));
        assert!(!app.editor().doc.modified && !app.any_unsaved());
        // And nothing writes the start of the file over the file.
        key(&mut app, Key::Char('s'), CTRL);
        assert_eq!(app.message, "NOT SAVED: it is still being read");
        assert!(!dir.file("big.txt").exists());

        // The find bar finds in it, and replaces nothing.
        key(&mut app, Key::Char('h'), CTRL);
        typed(&mut app, "line 4");
        assert!(app.find_line().contains("of 11"), "{}", app.find_line());
        key(&mut app, Key::Tab, NONE);
        typed(&mut app, "row");
        key(&mut app, Key::Enter, NONE);
        assert_eq!(app.message, wait);
        key(&mut app, Key::Enter, CTRL_ALT);
        assert_eq!(app.message, wait);
        assert!(!app.replacing());
        key(&mut app, Key::Escape, NONE);
        assert_eq!(text(&app), before);

        // More of it comes in at the end, and the cursor stays put.
        let place = where_is(&app);
        to.send(numbered(50..300)).unwrap();
        read_until(&mut app, |app| app.editor().doc.text.line_count() == 301);
        assert_eq!(where_is(&app), place);
        assert!(app.loading());
        // The end of what there is so far can be gone to.
        key(&mut app, Key::End, CTRL);
        assert_eq!(where_is(&app), (301, 1));

        // When all of it is there it is a file like any other.
        drop(to);
        read_until(&mut app, |app| !app.loading());
        assert_eq!(app.wait_ms(), None);
        assert!(app.status_line().starts_with("big.txt  |"));
        typed(&mut app, "the end");
        key(&mut app, Key::Char('s'), CTRL);
        let saved = std::fs::read_to_string(dir.file("big.txt")).unwrap();
        assert!(saved.starts_with("line 0\n") && saved.ends_with("line 299\nthe end"));
        key(&mut app, Key::Char('z'), CTRL);
        assert_eq!(text(&app).len(), saved.len() - 7);
    }

    #[test]
    fn the_cursor_goes_where_it_was_asked_to_when_the_file_has_been_read_that_far() {
        let dir = TestDir::new("app-reading-later");
        let (mut app, to) = fed(&dir, "big.txt");
        // A session puts the cursor back where it was.
        let place = Place {
            anchor: (500, 2),
            head: (500, 5),
            top: 490,
            left: 0,
        };
        assert_eq!(app.restore_place(0, &place), Fit::Exact);
        assert_eq!(
            app.session().tabs[0].place,
            place,
            "kept for the next session"
        );
        to.send(numbered(0..100)).unwrap();
        read_until(&mut app, |app| app.editor().doc.text.len() > 0);
        // Not as near as the text so far allows: when it is there.
        assert_eq!((where_is(&app), app.editor().top), ((1, 1), 0));
        to.send(numbered(100..2000)).unwrap();
        read_until(&mut app, |app| app.editor().doc.text.line_count() > 2000);
        assert_eq!((where_is(&app), app.editor().top), ((501, 6), 490));
        assert_eq!(selection(&app), "ne ");
        assert_eq!(app.message, "");

        // A line that is asked for.
        key(&mut app, Key::Char('g'), CTRL);
        typed(&mut app, "5000");
        key(&mut app, Key::Enter, NONE);
        assert!(!app.opener.shown);
        assert_eq!(where_is(&app), (501, 6));
        to.send(numbered(2000..6000)).unwrap();
        read_until(&mut app, |app| app.editor().doc.text.line_count() > 6000);
        assert_eq!(where_is(&app), (5000, 1));
        assert!(app.editor().top < 4999 && 4999 < app.editor().top + app.editor().rows);

        // Whoever moves the cursor meanwhile has it where they put it.
        key(&mut app, Key::Char('g'), CTRL);
        typed(&mut app, "9000");
        key(&mut app, Key::Enter, NONE);
        key(&mut app, Key::Up, NONE);
        to.send(numbered(6000..10_000)).unwrap();
        read_until(&mut app, |app| app.editor().doc.text.line_count() > 10_000);
        assert_eq!(where_is(&app), (4999, 1));

        // A line that the search of the folder found a hit on, when
        // the file was still as it was searched: the hit is selected.
        let all = String::from_utf8(numbered(0..20_000)).unwrap();
        let hit = |number: usize, shown: &str| {
            let start = all.find(&format!("line {number}\n")).unwrap();
            Later::Hit(Box::new(crate::folder::Line {
                number,
                start,
                hit: start + 5..start + 10,
                shown: shown.to_string(),
                at: start,
                cut_front: false,
                cut_end: false,
                marks: vec![5..10],
            }))
        };
        app.editor_mut().later = Some(hit(12_000, "line 12000"));
        app.arrive(0);
        assert_eq!(where_is(&app), (4999, 1));
        to.send(numbered(10_000..13_000)).unwrap();
        read_until(&mut app, |app| app.editor().doc.text.line_count() > 13_000);
        assert_eq!(
            (where_is(&app), selection(&app)),
            ((12_001, 11), "12000".into())
        );
        assert_eq!(app.message, "");
        // And one that is not what was found there: its line, and a word
        // about it.
        app.editor_mut().later = Some(hit(15_000, "other 15000"));
        to.send(numbered(13_000..16_000)).unwrap();
        read_until(&mut app, |app| app.editor().doc.text.line_count() > 16_000);
        assert_eq!(where_is(&app), (15_001, 1));
        assert_eq!(app.message, "big.txt has changed since it was searched");
        key(&mut app, Key::Char('g'), CTRL);
        typed(&mut app, "4999");
        key(&mut app, Key::Enter, NONE);

        // A line that the file turns out not to have.
        key(&mut app, Key::Char('g'), CTRL);
        typed(&mut app, "20000");
        key(&mut app, Key::Enter, NONE);
        drop(to);
        read_until(&mut app, |app| !app.loading());
        assert_eq!(where_is(&app), (4999, 1));
        assert_eq!(
            app.message,
            "There is no line 20000: big.txt has 16,001 lines"
        );
    }

    #[test]
    fn a_file_that_turns_out_to_be_no_text_loses_its_tab() {
        let dir = TestDir::new("app-reading-fails");
        let (mut app, to) = fed(&dir, "big.bin");
        to.send(numbered(0..100)).unwrap();
        read_until(&mut app, |app| app.editor().doc.text.len() > 0);
        key(&mut app, Key::Down, NONE);
        to.send(b"and then \0\0\0".to_vec()).unwrap();
        read_until(&mut app, |app| !app.loading());
        // The only tab makes way for an empty text without a name, so
        // that nothing typed can land on the file.
        assert_eq!(app.tab_line(), "[untitled]");
        assert_eq!(text(&app), "");
        assert_eq!(
            app.message,
            "Cannot open big.bin: it is a binary file, not text"
        );
        assert!(app.alarmed());
        typed(&mut app, "typed");
        assert!(app.editor().doc.path.is_none());

        // Beside other tabs it goes, wherever it is, and they stay.
        let mut app = app_with(&["a.txt", "b.txt"]);
        let (mut doc, to) = Fed::document();
        doc.path = Some(dir.file("big.bin"));
        app.add_tab(Editor::new(doc));
        assert_eq!(app.tab_line(), "[a.txt]  b.txt  big.bin");
        to.send(b"\xFF\xFEa\0b".to_vec()).unwrap();
        drop(to);
        read_until(&mut app, |app| !app.loading());
        assert_eq!(app.tab_line(), "[a.txt]  b.txt");
        assert_eq!(
            app.message,
            "Cannot open big.bin: it starts as UTF-16 text but ends in half a character"
        );
    }

    #[test]
    fn a_file_that_is_latin1_after_all_keeps_the_cursor_on_its_line() {
        let dir = TestDir::new("app-reading-latin1");
        let (mut app, to) = fed(&dir, "names.txt");
        let lines = "Zoë née Müller\n".repeat(40);
        to.send(lines.into_bytes()).unwrap();
        read_until(&mut app, |app| app.editor().doc.text.len() > 0);
        key(&mut app, Key::Down, NONE);
        key(&mut app, Key::Down, NONE);
        key(&mut app, Key::End, NONE);
        assert_eq!(where_is(&app), (3, 15));
        to.send(b"Ren\xE9\n".to_vec()).unwrap();
        read_until(&mut app, |app| app.status_line().contains("Latin-1"));
        // Every é before it is two letters now, as the bytes say.
        assert!(text(&app).starts_with("ZoÃ« nÃ©e MÃ¼ller\n"));
        assert!(text(&app).ends_with("René\n"));
        assert_eq!(where_is(&app).0, 3);
        drop(to);
        read_until(&mut app, |app| !app.loading());
        typed(&mut app, "!");
        key(&mut app, Key::Char('s'), CTRL);
        let saved = std::fs::read(dir.file("names.txt")).unwrap();
        assert!(saved.ends_with(b"Ren\xE9\n") && saved.starts_with("Zoë née Müller\n".as_bytes()));
    }

    #[test]
    fn a_selection_is_dragged_on_while_more_of_the_file_comes_in() {
        let dir = TestDir::new("app-reading-drag");
        let (mut app, to) = fed(&dir, "big.txt");
        to.send(numbered(0..10)).unwrap();
        read_until(&mut app, |app| app.editor().doc.text.len() > 0);
        press(&mut app, 1, 1, 1, NONE);
        move_to(&mut app, 2, 5);
        assert_eq!(selection(&app), "line 0\nline");
        to.send(numbered(10..500)).unwrap();
        read_until(&mut app, |app| app.editor().doc.text.line_count() > 500);
        move_to(&mut app, 3, 5);
        assert_eq!(selection(&app), "line 0\nline 1\nline");
        release(&mut app);
        drop(to);
    }

    #[test]
    fn text_that_comes_in_through_a_pipe_is_in_no_file_and_counts_as_unsaved() {
        let (doc, to) = Fed::document();
        let mut app = App::new(
            Editor::new(doc),
            Box::new(MemoryClipboard::default()),
            640,
            400,
        );
        assert_eq!(
            app.status_line(),
            "untitled (reading, 0 MB so far)  |  Ln 1, Col 1   1 line   UTF-8   LF"
        );
        to.send(b"piped\r\n".to_vec()).unwrap();
        read_until(&mut app, |app| app.editor().doc.text.len() > 0);
        // A file that is opened meanwhile gets a tab of its own.
        let dir = TestDir::new("app-reading-pipe");
        std::fs::write(dir.file("other.txt"), "other").unwrap();
        app.open_file(&dir.file("other.txt"));
        assert_eq!(app.tab_line(), "untitled  [other.txt]");
        assert!(!app.any_unsaved());
        drop(to);
        read_until(&mut app, |app| !app.loading());
        assert_eq!(app.tab_line(), "untitled *  [other.txt]");
        key(&mut app, Key::Tab, CTRL);
        assert_eq!(
            app.status_line(),
            "untitled *  |  Ln 1, Col 1   2 lines   UTF-8   CRLF"
        );
        key(&mut app, Key::Char('q'), CTRL);
        assert!(!app.quit, "{}", app.message);
    }

    #[test]
    fn the_line_ends_are_clicked_again_where_they_were_clicked() {
        let mut app = app("one\r\ntwo\nthree\r\n");
        let ends = |app: &App| app.status_line().rsplit("   ").next().unwrap().to_string();
        // The words get shorter under the mouse, which need not go after
        // them for the second click.
        let at = app.line_ends_pixel().unwrap();
        click_at(&mut app, at, Button::Left);
        assert_eq!(ends(&app), "CRLF");
        let spot = app.line_ends_spot().unwrap();
        assert!(!spot.contains(at.0, at.1));
        app.render();
        assert!(count_color(&app, spot, app.theme.tab_hover) > 100);
        click_at(&mut app, at, Button::Left);
        assert_eq!(ends(&app), "LF");
        // Once it has been elsewhere, the words are where they are.
        app.handle(Event::MouseMove { x: 0, y: 0 });
        click_at(&mut app, at, Button::Left);
        assert_eq!(ends(&app), "LF");
        app.render();
        let spot = app.line_ends_spot().unwrap();
        assert_eq!(count_color(&app, spot, app.theme.tab_hover), 0);

        // In a narrow window what the click says takes the place of the
        // words. The next click is still for them, until the mouse goes.
        app.handle(Event::Resize { w: 400, h: 424 });
        let at = app.line_ends_pixel().unwrap();
        click_at(&mut app, at, Button::Left);
        assert_eq!(app.message, "All line ends are now CRLF");
        assert_eq!(app.line_ends_pixel(), None);
        click_at(&mut app, at, Button::Left);
        assert_eq!(app.message, "All line ends are now LF");
        app.handle(Event::MouseMove { x: 0, y: 0 });
        click_at(&mut app, at, Button::Left);
        assert_eq!((ends(&app).as_str(), app.message.as_str()), ("LF", ""));
        // A key between two clicks ends it too.
        click_at(&mut app, at, Button::Left);
        key(&mut app, Key::Right, NONE);
        assert_eq!(ends(&app), "CRLF");
        app.note("A message long enough to have the place of the words");
        click_at(&mut app, at, Button::Left);
        assert_eq!(ends(&app), "CRLF");
    }

    #[test]
    fn a_failed_save_says_why_and_keeps_the_edits() {
        use std::os::unix::fs::PermissionsExt;
        let dir = TestDir::new("app-save-fails");
        let path = dir.file("locked.txt");
        std::fs::write(&path, "original\n").unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o444)).unwrap();
        let mut app = App::new(
            Editor::new(Document::open(&path).unwrap()),
            Box::new(MemoryClipboard::default()),
            640,
            400,
        );
        typed(&mut app, "my edit ");
        key(&mut app, Key::Char('s'), CTRL);
        assert_eq!(app.message, "NOT SAVED: the file is read-only");
        assert_eq!(text(&app), "my edit original\n");
        assert_eq!(app.title(), "*locked.txt - minicode");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "original\n");
        // Unsaved work is still guarded when quitting.
        key(&mut app, Key::Char('q'), CTRL);
        assert!(!app.quit);

        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
        key(&mut app, Key::Char('s'), CTRL);
        assert_eq!(app.message, "Saved locked.txt (17 bytes)");
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            "my edit original\n"
        );
    }

    #[test]
    fn a_long_message_takes_the_place_of_the_position() {
        let mut app = app("text");
        let theme = Theme::light();
        let status = app.layout().status;
        let right_end = Rect::new(status.right() - 150, status.y, 150, status.h);
        let left_end = Rect::new(0, status.y, 80, status.h);

        app.note("Short");
        assert!(app.needs_redraw());
        app.render();
        assert!(count_color(&app, right_end, theme.status_fg) > 20);
        assert_eq!(count_color(&app, right_end, theme.status_note), 0);
        assert!(
            count_color(&app, status, theme.status_note) > 20,
            "notes have their own colour"
        );
        assert_eq!(count_color(&app, status, theme.status_alarm), 0);

        // 78 cells are free in a 640 pixel window. This needs the whole line.
        app.warn(format!(
            "NOT SAVED: the folder {} does not exist",
            "long/".repeat(6)
        ));
        app.render();
        assert_eq!(count_color(&app, right_end, theme.status_fg), 0);
        assert!(
            count_color(&app, right_end, theme.status_alarm) > 20,
            "warnings are red"
        );
        assert!(
            count_color(&app, left_end, theme.status_fg) > 20,
            "the file name is still there"
        );

        // Longer than the line even without the file name: cut, ending in dots.
        app.warn(format!(
            "NOT SAVED: the folder {} does not exist",
            "long/".repeat(20)
        ));
        app.render();
        assert_eq!(
            count_color(&app, status, theme.status_fg),
            0,
            "no room for the name"
        );
        let dot = Font::builtin()
            .glyph('.')
            .iter()
            .map(|r| r.count_ones() as usize)
            .sum::<usize>();
        let last_three = Rect::new(8 + 75 * 8, status.y, 24, status.h);
        assert_eq!(count_color(&app, last_three, theme.status_alarm), 3 * dot);
        assert_eq!(
            count_color(
                &app,
                Rect::new(8 + 78 * 8, status.y, 8, status.h),
                theme.status_alarm
            ),
            0
        );

        // The next key press brings the position back.
        key(&mut app, Key::Right, NONE);
        app.render();
        assert!(count_color(&app, right_end, theme.status_fg) > 20);
    }

    #[test]
    fn quitting_with_unsaved_changes_needs_a_second_request() {
        let mut app = app("text");
        key(&mut app, Key::Char('q'), CTRL);
        assert!(app.quit, "nothing to lose: quit at once");

        let mut app = self::app("text");
        typed(&mut app, "x");
        key(&mut app, Key::Char('q'), CTRL);
        assert!(!app.quit);
        assert!(app.message.starts_with("Ctrl+Q again quits without saving"));
        key(&mut app, Key::Left, NONE);
        assert!(app.message.is_empty());
        app.handle(Event::CloseRequest);
        assert!(
            !app.quit,
            "doing something else in between cancels the request"
        );
        app.handle(Event::Tick);
        app.handle(Event::MouseMove { x: 5, y: 5 });
        app.handle(Event::CloseRequest);
        assert!(app.quit);
    }

    #[test]
    fn clicking_puts_the_cursor_at_the_nearest_character_boundary() {
        let mut app = app("hello world\n\tsecond line\nthird");
        click(&mut app, 1, 7);
        assert_eq!(app.editor().cursor().head, 6);

        // Left half of a cell goes before the character, right half after.
        let (x, y) = app.cell_to_pixel(1, 3).unwrap();
        app.handle(Event::MouseDown {
            x: x + 3,
            y,
            button: Button::Left,
            clicks: 1,
            mods: NONE,
        });
        assert_eq!(app.editor().cursor().head, 2);
        app.handle(Event::MouseDown {
            x: x + 4,
            y,
            button: Button::Left,
            clicks: 1,
            mods: NONE,
        });
        assert_eq!(app.editor().cursor().head, 3);
        release(&mut app);

        // Past the end of a line.
        click(&mut app, 1, 40);
        assert_eq!(app.editor().cursor().head, 11);
        // In a tab: the nearer side.
        click(&mut app, 2, 2);
        assert_eq!(app.editor().col_of(app.editor().cursor().head), 0);
        click(&mut app, 2, 4);
        assert_eq!(app.editor().col_of(app.editor().cursor().head), 4);
    }

    #[test]
    fn dragging_and_shift_click_select() {
        let mut app = app("hello world\nsecond line\nthird");
        press(&mut app, 1, 7, 1, NONE);
        move_to(&mut app, 2, 4);
        assert_eq!(selection(&app), "world\nsec");
        move_to(&mut app, 1, 3);
        assert_eq!(selection(&app), "llo ");
        assert_eq!(
            app.editor().cursor().head,
            2,
            "the cursor follows the mouse"
        );
        release(&mut app);
        move_to(&mut app, 3, 1);
        assert_eq!(
            selection(&app),
            "llo ",
            "moving without the button held changes nothing"
        );

        press(&mut app, 3, 3, 1, SHIFT);
        release(&mut app);
        assert_eq!(selection(&app), "world\nsecond line\nth");
        typed(&mut app, "!");
        assert_eq!(text(&app), "hello !ird");
    }

    #[test]
    fn ctrl_click_adds_a_cursor_and_typing_goes_to_both() {
        let mut app = app("alpha one\nbeta two\ngamma three");
        click(&mut app, 1, 6);
        press(&mut app, 3, 6, 1, CTRL);
        release(&mut app);
        assert_eq!(app.text_lines(), ["alpha| one", "beta two", "gamma| three"]);
        assert_eq!(where_is(&app), (3, 6), "the status line is at the new one");
        assert!(app.status_line().contains("2 cursors"));

        // Both are drawn: two bars, each two pixels wide and a line high.
        app.render();
        let lay = app.layout();
        assert_eq!(
            count_color(&app, lay.text, Theme::light().caret),
            2 * 2 * 16
        );

        for ch in ["n", "o", " "] {
            typed(&mut app, ch);
        }
        assert_eq!(text(&app), "alphano  one\nbeta two\ngammano  three");
        key(&mut app, Key::Backspace, NONE);
        key(&mut app, Key::Delete, NONE);
        assert_eq!(text(&app), "alphanoone\nbeta two\ngammanothree");
        key(&mut app, Key::Enter, NONE);
        assert_eq!(
            app.text_lines(),
            ["alphano", "|one", "beta two", "gammano", "|three"]
        );
        key(&mut app, Key::End, SHIFT);
        assert_eq!(selection(&app), "one\nthree");

        // Every step is taken back in both places at once.
        for _ in 0..4 {
            key(&mut app, Key::Char('z'), CTRL);
        }
        assert_eq!(app.text_lines(), ["alpha| one", "beta two", "gamma| three"]);
        assert_eq!(where_is(&app), (3, 6));

        // A third, and a click on a place that has a cursor already.
        press(&mut app, 2, 1, 1, CTRL);
        release(&mut app);
        press(&mut app, 1, 6, 1, CTRL);
        release(&mut app);
        assert_eq!(
            app.text_lines(),
            ["alpha| one", "|beta two", "gamma| three"]
        );
        assert_eq!(where_is(&app), (1, 6));

        // A click without Ctrl starts again with one cursor.
        click(&mut app, 2, 5);
        assert_eq!(app.text_lines(), ["alpha one", "beta| two", "gamma three"]);
        assert!(!app.status_line().contains("cursors"));
    }

    #[test]
    fn cursors_that_run_into_each_other_become_one() {
        // One at the end of a line, one at the start of the next.
        let two = ["alpha one|", "|beta two", "gamma"];
        let mut app = app("alpha one\nbeta two\ngamma");
        click(&mut app, 1, 10);
        press(&mut app, 2, 1, 1, CTRL);
        release(&mut app);
        assert_eq!(app.text_lines(), two);

        // The first Backspace takes the `e` and the line break, and the
        // two are in one place: from here on there is one cursor.
        key(&mut app, Key::Backspace, NONE);
        assert_eq!(app.text_lines(), ["alpha on|beta two", "gamma"]);
        assert_eq!(app.editor().sels.len(), 1);
        assert!(!app.status_line().contains("cursors"));
        key(&mut app, Key::Backspace, NONE);
        key(&mut app, Key::Backspace, NONE);
        assert_eq!(app.text_lines(), ["alpha |beta two", "gamma"]);
        typed(&mut app, "x");
        assert_eq!(text(&app), "alpha xbeta two\ngamma");

        // Undo gives back both, where they were.
        for _ in 0..3 {
            key(&mut app, Key::Char('z'), CTRL);
        }
        assert_eq!(app.text_lines(), two);
        assert_eq!(where_is(&app), (2, 1));

        // Delete brings them together from the other side, and a key
        // that moves both to one place without changing anything.
        key(&mut app, Key::Delete, NONE);
        assert_eq!(app.text_lines(), ["alpha one|eta two", "gamma"]);
        typed(&mut app, "x");
        assert_eq!(text(&app), "alpha onexeta two\ngamma");
        key(&mut app, Key::Char('z'), CTRL);
        key(&mut app, Key::Char('z'), CTRL);
        assert_eq!(app.text_lines(), two);
        key(&mut app, Key::Right, NONE);
        assert_eq!(app.text_lines(), ["alpha one", "|b|eta two", "gamma"]);
        key(&mut app, Key::Home, NONE);
        assert_eq!(app.text_lines(), ["alpha one", "|beta two", "gamma"]);
        typed(&mut app, "x");
        assert_eq!(text(&app), "alpha one\nxbeta two\ngamma");
    }

    #[test]
    fn selections_that_grow_into_each_other_become_one() {
        let mut app = app("alpha beta gamma\nsecond");
        press(&mut app, 1, 2, 2, NONE);
        release(&mut app);
        press(&mut app, 1, 8, 1, CTRL);
        release(&mut app);
        press(&mut app, 1, 8, 2, CTRL);
        release(&mut app);
        assert_eq!(app.text_lines(), ["[alpha] [beta] gamma", "second"]);

        // As soon as they touch they are one, with the cursor at its
        // far end: side by side they would look like one and type twice.
        key(&mut app, Key::Right, SHIFT);
        assert_eq!(app.text_lines(), ["[alpha beta ]gamma", "second"]);
        assert_eq!(app.editor().sels.len(), 1);
        assert!(app.status_line().contains("Sel 11   2 lines"));
        assert_eq!(where_is(&app), (1, 12));
        key(&mut app, Key::Right, SHIFT);
        assert_eq!(app.text_lines(), ["[alpha beta g]amma", "second"]);
        typed(&mut app, "x");
        assert_eq!(text(&app), "xamma\nsecond");
        key(&mut app, Key::Char('z'), CTRL);
        assert_eq!(app.text_lines(), ["[alpha beta g]amma", "second"]);

        // The other way, with Shift+Left: the cursor is at the near end.
        click(&mut app, 1, 6);
        press(&mut app, 1, 11, 1, CTRL);
        release(&mut app);
        for _ in 0..4 {
            key(&mut app, Key::Left, SHIFT);
        }
        assert_eq!(app.text_lines(), ["a[lpha] [beta] gamma", "second"]);
        key(&mut app, Key::Left, SHIFT);
        assert_eq!(app.text_lines(), ["[alpha beta] gamma", "second"]);
        assert_eq!(app.editor().sels.len(), 1);
        assert_eq!(where_is(&app), (1, 1));
        key(&mut app, Key::Right, SHIFT);
        assert_eq!(app.text_lines(), ["a[lpha beta] gamma", "second"]);

        // Two lines, each by a triple click, the second with Ctrl.
        press(&mut app, 1, 4, 3, NONE);
        release(&mut app);
        press(&mut app, 2, 4, 3, CTRL);
        release(&mut app);
        assert_eq!(app.text_lines(), ["[alpha beta gamma", "second]"]);
        assert_eq!(app.editor().sels.len(), 1);

        // A selection dragged with Ctrl up to another and no further.
        press(&mut app, 1, 2, 2, NONE);
        release(&mut app);
        press(&mut app, 1, 11, 1, CTRL);
        move_to(&mut app, 1, 6);
        release(&mut app);
        assert_eq!(app.text_lines(), ["[alpha beta] gamma", "second"]);
        assert_eq!(app.editor().sels.len(), 1);
        typed(&mut app, "x");
        assert_eq!(text(&app), "x gamma\nsecond");
        key(&mut app, Key::Char('z'), CTRL);

        // Two in one line that both go to its end.
        click(&mut app, 1, 3);
        press(&mut app, 1, 9, 1, CTRL);
        release(&mut app);
        key(&mut app, Key::End, SHIFT);
        assert_eq!(app.text_lines(), ["al[pha beta gamma]", "second"]);
        assert_eq!(app.editor().sels.len(), 1);
        key(&mut app, Key::Backspace, NONE);
        assert_eq!(text(&app), "al\nsecond");
    }

    #[test]
    fn ctrl_d_selects_the_next_place_with_the_selected_text() {
        let mut app = app("total = total + subtotal;\nprint(total);");
        click(&mut app, 1, 3);
        key(&mut app, Key::Char('d'), CTRL);
        assert_eq!(
            app.text_lines(),
            ["[total] = total + subtotal;", "print(total);"]
        );
        key(&mut app, Key::Char('d'), CTRL);
        key(&mut app, Key::Char('d'), CTRL);
        assert_eq!(
            app.text_lines(),
            ["[total] = [total] + subtotal;", "print([total]);"]
        );
        assert!(app.status_line().contains("Sel 15   3 cursors"));
        assert_eq!(where_is(&app), (2, 12));
        assert_eq!(message(&app), "");
        key(&mut app, Key::Char('d'), CTRL);
        assert_eq!(
            message(&app),
            "Nothing more to select: the text is nowhere else"
        );
        assert_eq!(app.editor().sels.len(), 3);
        for ch in ["s", "u", "m"] {
            typed(&mut app, ch);
        }
        assert_eq!(text(&app), "sum = sum + subtotal;\nprint(sum);");
        key(&mut app, Key::Char('z'), CTRL);
        assert_eq!(
            app.text_lines(),
            ["[total] = [total] + subtotal;", "print([total]);"]
        );

        // Selected with the mouse, the text is taken wherever it is.
        press(&mut app, 1, 1, 2, NONE);
        release(&mut app);
        for _ in 0..3 {
            key(&mut app, Key::Char('d'), CTRL);
        }
        assert_eq!(
            app.text_lines(),
            ["[total] = [total] + sub[total];", "print([total]);"]
        );

        // Where there is no word, nothing happens.
        click(&mut app, 1, 7);
        key(&mut app, Key::Char('d'), CTRL);
        assert_eq!(message(&app), "No word at the cursor to select");
        assert_eq!(
            app.text_lines(),
            ["total |= total + subtotal;", "print(total);"]
        );
    }

    #[test]
    fn ctrl_d_passes_over_a_place_that_runs_into_a_selection() {
        // `aa` selected at the start of `aaaa`: it is there again one
        // character on and two, across the selection and right beside it.
        {
            let mut app = app("aaaa");
            press(&mut app, 1, 1, 1, NONE);
            move_to(&mut app, 1, 3);
            release(&mut app);
            key(&mut app, Key::Char('d'), CTRL);
            assert_eq!(app.text_lines(), ["[aa]aa"]);
            assert_eq!(
                message(&app),
                "Nothing more to select: elsewhere the text runs into a selection"
            );
            typed(&mut app, "b");
            assert_eq!(text(&app), "baa");
        }

        // With a character between, there is room for another.
        let mut app = app("aaaa aaaaa");
        press(&mut app, 1, 1, 1, NONE);
        move_to(&mut app, 1, 3);
        release(&mut app);
        key(&mut app, Key::Char('d'), CTRL);
        key(&mut app, Key::Char('d'), CTRL);
        assert_eq!(app.text_lines(), ["[aa]aa [aa]a[aa]"]);
        assert_eq!(message(&app), "");
        key(&mut app, Key::Char('d'), CTRL);
        assert_eq!(app.text_lines(), ["[aa]aa [aa]a[aa]"]);
        assert_eq!(
            message(&app),
            "Nothing more to select: elsewhere the text runs into a selection"
        );
        typed(&mut app, "b");
        assert_eq!(text(&app), "baa bab");
    }

    #[test]
    fn ctrl_alt_down_and_up_add_cursors_in_the_column() {
        let ctrl_alt = Mods {
            ctrl: true,
            shift: false,
            alt: true,
        };
        let four = ["alpha o|ne", "beta|", "|", "gamma t|hree"];
        let mut app = app("alpha one\nbeta\n\ngamma three");
        click(&mut app, 1, 8);
        for _ in 0..3 {
            key(&mut app, Key::Down, ctrl_alt);
        }
        // At the end of the shorter line, at the start of the empty one,
        // and in the column again where the line is long enough.
        assert_eq!(app.text_lines(), four);
        assert!(app.status_line().contains("Ln 4, Col 8   4 cursors"));
        assert_eq!(message(&app), "");
        app.render();
        let lay = app.layout();
        assert_eq!(
            count_color(&app, lay.text, Theme::light().caret),
            4 * 2 * 16
        );

        // On the last line there is no line below: pressed again and
        // again, it adds nothing and says so.
        for _ in 0..3 {
            key(&mut app, Key::Down, ctrl_alt);
            assert_eq!(message(&app), "No place below for another cursor");
            assert_eq!(app.text_lines(), four);
        }
        typed(&mut app, "X");
        assert_eq!(text(&app), "alpha oXne\nbetaX\nX\ngamma tXhree");
        key(&mut app, Key::Char('z'), CTRL);
        assert_eq!(app.text_lines(), four);

        // Esc leaves the lowest, which was put last; and up again.
        key(&mut app, Key::Escape, NONE);
        assert_eq!(app.text_lines(), ["alpha one", "beta", "", "gamma t|hree"]);
        for _ in 0..3 {
            key(&mut app, Key::Up, ctrl_alt);
        }
        assert_eq!(app.text_lines(), four);
        assert_eq!(where_is(&app), (1, 8));
        key(&mut app, Key::Up, ctrl_alt);
        assert_eq!(message(&app), "No place above for another cursor");
        assert_eq!(app.text_lines(), four);

        // With Shift as well it is another key.
        click(&mut app, 1, 8);
        let with_shift = Mods {
            shift: true,
            ..ctrl_alt
        };
        key(&mut app, Key::Down, with_shift);
        assert_eq!(app.editor().sels.len(), 1);
        assert_eq!(where_is(&app), (1, 8));
    }

    #[test]
    fn ctrl_shift_d_copies_the_lines_of_the_cursors() {
        let ctrl_shift = Mods {
            ctrl: true,
            shift: true,
            alt: false,
        };
        let whole = "one\ntwo words\nthree";
        let mut app = app(whole);
        // Two cursors on one line: the line is there once more.
        click(&mut app, 2, 2);
        press(&mut app, 2, 7, 1, CTRL);
        release(&mut app);
        key(&mut app, Key::Char('d'), ctrl_shift);
        assert_eq!(
            app.text_lines(),
            ["one", "two words", "t|wo wo|rds", "three"]
        );
        assert!(app.status_line().contains("Ln 3, Col 7   2 cursors"));
        assert_eq!(message(&app), "");
        key(&mut app, Key::Char('d'), ctrl_shift);
        assert_eq!(
            app.text_lines(),
            ["one", "two words", "two words", "t|wo wo|rds", "three"]
        );

        // What is typed goes into the last copy, and Ctrl+Z takes back
        // the typing and then a copy at a time.
        typed(&mut app, "-");
        assert_eq!(text(&app), "one\ntwo words\ntwo words\nt-wo wo-rds\nthree");
        key(&mut app, Key::Char('z'), CTRL);
        key(&mut app, Key::Char('z'), CTRL);
        assert_eq!(
            app.text_lines(),
            ["one", "two words", "t|wo wo|rds", "three"]
        );
        key(&mut app, Key::Char('z'), CTRL);
        assert_eq!(text(&app), whole);
        assert_eq!(app.text_lines(), ["one", "t|wo wo|rds", "three"]);
        key(&mut app, Key::Char('z'), CTRL);
        assert_eq!(message(&app), "Nothing to undo");

        // Lines picked out by a drag are copied together, and the copy
        // is what is picked out.
        press(&mut app, 1, 2, 1, NONE);
        move_to(&mut app, 2, 4);
        release(&mut app);
        key(&mut app, Key::Char('d'), ctrl_shift);
        assert_eq!(
            app.text_lines(),
            ["one", "two words", "o[ne", "two] words", "three"]
        );
        assert_eq!(selection(&app), "ne\ntwo");

        // Ctrl+D without Shift is still the next place with that text.
        key(&mut app, Key::Escape, NONE);
        press(&mut app, 1, 1, 2, NONE);
        release(&mut app);
        key(&mut app, Key::Char('d'), CTRL);
        assert_eq!(
            app.text_lines(),
            ["[one]", "two words", "[one]", "two words", "three"]
        );

        // While the keys are the find bar's, no line is copied.
        let copied = text(&app);
        key(&mut app, Key::Char('f'), CTRL);
        key(&mut app, Key::Char('d'), ctrl_shift);
        assert_eq!(text(&app), copied);
    }

    #[test]
    fn alt_down_and_up_move_the_lines_of_the_cursors() {
        let alt = Mods {
            ctrl: false,
            shift: false,
            alt: true,
        };
        let whole = "one\ntwo words\nthree\nfour";
        let mut app = app(whole);
        // Two cursors on one line: the line goes down once.
        click(&mut app, 2, 2);
        press(&mut app, 2, 7, 1, CTRL);
        release(&mut app);
        key(&mut app, Key::Down, alt);
        assert_eq!(app.text_lines(), ["one", "three", "t|wo wo|rds", "four"]);
        assert!(app.status_line().contains("Ln 3, Col 7   2 cursors"));
        assert_eq!(message(&app), "");
        assert!(app.editor().doc.modified);
        key(&mut app, Key::Down, alt);
        assert_eq!(app.text_lines(), ["one", "three", "four", "t|wo wo|rds"]);

        // At the end it stays, and says so, as often as it is asked.
        for _ in 0..2 {
            key(&mut app, Key::Down, alt);
            assert_eq!(message(&app), "Nothing moved: the last line cannot go down");
            assert_eq!(app.text_lines(), ["one", "three", "four", "t|wo wo|rds"]);
        }
        for _ in 0..3 {
            key(&mut app, Key::Up, alt);
            assert_eq!(message(&app), "");
        }
        assert_eq!(app.text_lines(), ["t|wo wo|rds", "one", "three", "four"]);
        key(&mut app, Key::Up, alt);
        assert_eq!(message(&app), "Nothing moved: the first line cannot go up");
        assert_eq!(app.text_lines(), ["t|wo wo|rds", "one", "three", "four"]);

        // What is typed goes into the line where it is now, and Ctrl+Z
        // takes back the typing and then a line at a time.
        typed(&mut app, "-");
        assert_eq!(text(&app), "t-wo wo-rds\none\nthree\nfour");
        key(&mut app, Key::Char('z'), CTRL);
        key(&mut app, Key::Char('z'), CTRL);
        assert_eq!(app.text_lines(), ["one", "t|wo wo|rds", "three", "four"]);
        for _ in 0..4 {
            key(&mut app, Key::Char('z'), CTRL);
        }
        assert_eq!(text(&app), whole);
        assert_eq!(app.text_lines(), ["one", "t|wo wo|rds", "three", "four"]);
        assert_eq!(message(&app), "");
        key(&mut app, Key::Char('z'), CTRL);
        assert_eq!(message(&app), "Nothing to undo");

        // Lines picked out by a drag go together and stay picked out.
        press(&mut app, 2, 5, 1, NONE);
        move_to(&mut app, 3, 3);
        release(&mut app);
        key(&mut app, Key::Down, alt);
        assert_eq!(app.text_lines(), ["one", "four", "two [words", "th]ree"]);
        assert_eq!(selection(&app), "words\nth");

        // Alt+Shift+Down is not this key.
        let alt_shift = Mods { shift: true, ..alt };
        key(&mut app, Key::Up, alt_shift);
        assert_eq!(app.text_lines(), ["one", "four", "two [words", "th]ree"]);

        // While the keys are the find bar's, no line moves.
        let moved = text(&app);
        key(&mut app, Key::Char('f'), CTRL);
        key(&mut app, Key::Up, alt);
        assert_eq!(text(&app), moved);
        assert_eq!(message(&app), "");
    }

    #[test]
    fn escape_leaves_the_cursor_placed_last_and_then_drops_its_selection() {
        let mut app = app("alpha one\nbeta two\ngamma three");
        click(&mut app, 3, 1);
        press(&mut app, 1, 1, 2, CTRL);
        release(&mut app);
        press(&mut app, 2, 6, 1, CTRL);
        move_to(&mut app, 2, 9);
        release(&mut app);
        assert_eq!(
            app.text_lines(),
            ["[alpha] one", "beta [two]", "|gamma three"]
        );
        key(&mut app, Key::Escape, NONE);
        assert_eq!(app.text_lines(), ["alpha one", "beta [two]", "gamma three"]);
        key(&mut app, Key::Escape, NONE);
        assert_eq!(app.text_lines(), ["alpha one", "beta two|", "gamma three"]);
    }

    #[test]
    fn ctrl_with_a_drag_or_a_double_click_adds_a_selection() {
        let mut app = app("alpha one\nbeta two\ngamma three");
        press(&mut app, 1, 1, 2, NONE);
        release(&mut app);
        assert_eq!(selection(&app), "alpha");

        // The mouse hardly ever keeps still between press and release.
        let (x, y) = app.cell_to_pixel(2, 6).unwrap();
        press(&mut app, 2, 6, 1, CTRL);
        app.handle(Event::MouseMove { x: x + 1, y: y + 1 });
        release(&mut app);
        assert_eq!(
            app.text_lines(),
            ["[alpha] one", "beta |two", "gamma three"]
        );

        // Dragged, the new one grows and shrinks beside the others, and
        // is one with those it runs into for as long as it does.
        press(&mut app, 3, 7, 1, CTRL);
        move_to(&mut app, 3, 10);
        assert_eq!(selection(&app), "alpha\nthr");
        move_to(&mut app, 2, 3);
        assert_eq!(
            app.text_lines(),
            ["[alpha] one", "be[ta two", "gamma ]three"]
        );
        move_to(&mut app, 1, 3);
        assert_eq!(app.text_lines(), ["[alpha one", "beta two", "gamma ]three"]);
        move_to(&mut app, 3, 4);
        release(&mut app);
        assert_eq!(
            app.text_lines(),
            ["[alpha] one", "beta |two", "gam[ma ]three"]
        );
        assert_eq!(where_is(&app), (3, 4));

        // A word, by the two clicks a double click arrives as; a line, by
        // its number.
        click(&mut app, 1, 1);
        press(&mut app, 2, 7, 1, CTRL);
        release(&mut app);
        press(&mut app, 2, 7, 2, CTRL);
        release(&mut app);
        assert_eq!(
            app.text_lines(),
            ["|alpha one", "beta [two]", "gamma three"]
        );
        let (_, y) = app.cell_to_pixel(3, 1).unwrap();
        app.handle(Event::MouseDown {
            x: 10,
            y,
            button: Button::Left,
            clicks: 1,
            mods: CTRL,
        });
        release(&mut app);
        assert_eq!(
            app.text_lines(),
            ["|alpha one", "beta [two]", "[gamma three]"]
        );
        typed(&mut app, "-");
        assert_eq!(text(&app), "-alpha one\nbeta -\n-");

        // With Shift as well it is a Shift+click, which leaves one.
        let both = Mods {
            ctrl: true,
            shift: true,
            alt: false,
        };
        press(&mut app, 1, 4, 1, both);
        release(&mut app);
        assert_eq!(app.editor().sels.len(), 1);
        assert!(!selection(&app).is_empty());
    }

    #[test]
    fn the_view_stays_with_the_cursor_that_was_placed_last() {
        let lines: String = (1..=200).map(|i| format!("line {i}\n")).collect();
        let mut app = app(&lines);
        click(&mut app, 3, 5);
        app.handle(Event::Wheel {
            dx: 0,
            dy: -40,
            mods: NONE,
        });
        let top = app.editor().top;
        assert!(top > 100, "top is {top}");
        press(&mut app, top + 5, 5, 1, CTRL);
        release(&mut app);
        assert_eq!(app.editor().top, top, "a click moves nothing");
        assert_eq!(where_is(&app), (top + 5, 5));
        typed(&mut app, "X");
        key(&mut app, Key::Backspace, NONE);
        typed(&mut app, "Y");
        key(&mut app, Key::Right, NONE);
        assert_eq!(app.editor().top, top, "nor does typing at both");
        assert!(text(&app).starts_with("line 1\nline 2\nlineY 3\n"));
        assert_eq!(app.text_lines()[4], format!("lineY |{}", top + 5));

        // Undo and redo come back to it too.
        key(&mut app, Key::Char('z'), CTRL);
        key(&mut app, Key::Char('y'), CTRL);
        assert_eq!(app.editor().top, top);
        assert_eq!(where_is(&app), (top + 5, 6));

        // The other way round: the one further up was placed last.
        key(&mut app, Key::Home, CTRL);
        click(&mut app, 3, 5);
        app.handle(Event::Wheel {
            dx: 0,
            dy: -40,
            mods: NONE,
        });
        click(&mut app, top + 5, 5);
        app.handle(Event::Wheel {
            dx: 0,
            dy: 60,
            mods: NONE,
        });
        assert_eq!(app.editor().top, 0);
        press(&mut app, 3, 5, 1, CTRL);
        release(&mut app);
        typed(&mut app, "Z");
        assert_eq!(app.editor().top, 0);
        assert_eq!(where_is(&app), (3, 6));
        assert_eq!(app.editor().sels.len(), 2);
    }

    #[test]
    fn a_drag_is_over_once_the_text_was_edited_under_it() {
        // With Ctrl held and without: the places the drag remembers are
        // no longer places in the text.
        for held in [CTRL, NONE] {
            let mut app = app("alpha one\nbeta two\ngamma three");
            click(&mut app, 1, 1);
            press(&mut app, 3, 12, 1, held);
            for _ in 0..8 {
                key(&mut app, Key::Backspace, NONE);
            }
            assert_eq!(text(&app), "alpha one\nbeta two\ngam");
            let before = app.editor().sels.clone();
            move_to(&mut app, 3, 2);
            assert_eq!(app.editor().sels, before, "nothing is selected by it");
            release(&mut app);
            typed(&mut app, "!");
            app.render();
            assert!(text(&app).ends_with("\ngam!"));
        }
    }

    #[test]
    fn double_click_selects_words_and_triple_click_lines() {
        let mut app = app("alpha beta gamma\nsecond line\nthird");
        press(&mut app, 1, 8, 2, NONE);
        assert_eq!(selection(&app), "beta");
        release(&mut app);
        // Anywhere on a letter picks its word, even the right half of the last one.
        let (x, y) = app.cell_to_pixel(1, 5).unwrap();
        app.handle(Event::MouseDown {
            x: x + 7,
            y,
            button: Button::Left,
            clicks: 2,
            mods: NONE,
        });
        assert_eq!(selection(&app), "alpha");
        app.handle(Event::MouseDown {
            x: x + 8,
            y,
            button: Button::Left,
            clicks: 2,
            mods: NONE,
        });
        assert_eq!(selection(&app), " ");
        release(&mut app);
        press(&mut app, 1, 8, 2, NONE);
        move_to(&mut app, 1, 14);
        assert_eq!(
            selection(&app),
            "beta gamma",
            "a double-click drag grows by words"
        );
        move_to(&mut app, 1, 2);
        assert_eq!(selection(&app), "alpha beta");
        release(&mut app);

        press(&mut app, 2, 3, 3, NONE);
        assert_eq!(selection(&app), "second line\n");
        move_to(&mut app, 1, 3);
        assert_eq!(selection(&app), "alpha beta gamma\nsecond line\n");
        release(&mut app);
    }

    /// Clicks `dx` pixels right of the left edge of a cell and gives the
    /// line and column (from 1) the cursor went to.
    fn click_in(app: &mut App, line: usize, col: usize, dx: i32) -> (usize, usize) {
        let (x, y) = app.cell_to_pixel(line, col).expect("cell is in view");
        app.handle(Event::MouseDown {
            x: x + dx,
            y,
            button: Button::Left,
            clicks: 1,
            mods: NONE,
        });
        release(app);
        where_is(app)
    }

    fn where_is(app: &App) -> (usize, usize) {
        let (line, col) = app.editor().line_col(app.editor().cursor().head);
        (line + 1, col + 1)
    }

    fn message(app: &App) -> String {
        app.message.clone()
    }

    #[test]
    fn clicks_in_tabs_land_on_the_nearer_side() {
        // Two tabs, covering columns 1-4 and 5-8; cells are 8 pixels wide.
        let mut app = app("fn main() {\n\t\tdeep(1);\n}");
        assert_eq!(click_in(&mut app, 2, 1, 0), (2, 1));
        assert_eq!(click_in(&mut app, 2, 2, 7), (2, 1), "pixel 15 of 32");
        assert_eq!(click_in(&mut app, 2, 3, 0), (2, 5), "pixel 16 of 32");
        assert_eq!(click_in(&mut app, 2, 4, 7), (2, 5));
        assert_eq!(click_in(&mut app, 2, 6, 7), (2, 5));
        assert_eq!(click_in(&mut app, 2, 7, 0), (2, 9));
        assert_eq!(click_in(&mut app, 2, 9, 3), (2, 9), "left half of the d");
        assert_eq!(click_in(&mut app, 2, 9, 4), (2, 10), "right half of the d");

        // A double click anywhere in the tabs selects the run of them.
        press(&mut app, 2, 6, 2, NONE);
        release(&mut app);
        assert_eq!(selection(&app), "\t\t");
    }

    #[test]
    fn clicks_past_the_text_go_to_the_nearest_end() {
        let mut app = app("fn main() {\n\tbody();\n}\n\nlast");
        assert_eq!(click_in(&mut app, 1, 30, 0), (1, 12), "past a line end");
        assert_eq!(
            click_in(&mut app, 2, 60, 0),
            (2, 12),
            "past a line with a tab"
        );
        assert_eq!(click_in(&mut app, 4, 20, 0), (4, 1), "on an empty line");
        assert_eq!(click_in(&mut app, 12, 3, 0), (5, 5), "below the last line");

        // Double and triple clicks out there take the nearest word and line.
        press(&mut app, 2, 60, 2, NONE);
        release(&mut app);
        assert_eq!(selection(&app), "();");
        press(&mut app, 2, 60, 3, NONE);
        release(&mut app);
        assert_eq!(selection(&app), "\tbody();\n");
        press(&mut app, 12, 3, 2, NONE);
        release(&mut app);
        assert_eq!(selection(&app), "last");
        press(&mut app, 12, 3, 3, NONE);
        release(&mut app);
        assert_eq!(selection(&app), "last");
    }

    #[test]
    fn clicks_count_from_the_scrolled_position() {
        let mut app = app(&long_text());
        app.handle(Event::Wheel {
            dx: 0,
            dy: -4,
            mods: NONE,
        });
        app.render();
        app.handle(Event::Wheel {
            dx: 0,
            dy: -5,
            mods: SHIFT,
        });
        assert_eq!((app.editor().top, app.editor().left), (12, 30));
        assert_eq!(click_in(&mut app, 19, 40, 0), (19, 40));
        assert_eq!(click_in(&mut app, 19, 40, 5), (19, 41));
        assert_eq!((app.editor().top, app.editor().left), (12, 30));
        // The end of a short line is out of view on the left; the view goes to it.
        assert_eq!(click_in(&mut app, 20, 50, 0), (20, 9));
        assert_eq!((app.editor().top, app.editor().left), (12, 0));
    }

    #[test]
    fn copy_and_cut_with_nothing_selected_take_the_whole_line() {
        let mut app = app("one\n  two words\nthree");
        click(&mut app, 2, 6);
        key(&mut app, Key::Char('c'), CTRL);
        assert_eq!(app.clipboard.get().as_deref(), Some("  two words\n"));
        assert_eq!(text(&app), "one\n  two words\nthree");
        assert_eq!(message(&app), "Copied line 2");
        assert_eq!(where_is(&app), (2, 6), "copying moves nothing");

        // Pasted back, the line goes in above and the cursor stays in its line.
        key(&mut app, Key::Char('v'), CTRL);
        assert_eq!(text(&app), "one\n  two words\n  two words\nthree");
        assert_eq!(where_is(&app), (3, 6));

        key(&mut app, Key::Char('x'), CTRL);
        assert_eq!(text(&app), "one\n  two words\nthree");
        assert_eq!(app.clipboard.get().as_deref(), Some("  two words\n"));
        assert_eq!(message(&app), "Cut line 3");
        assert_eq!(where_is(&app), (3, 1));

        // The last line has no line break of its own.
        key(&mut app, Key::Delete, SHIFT);
        assert_eq!(text(&app), "one\n  two words");
        assert_eq!(app.clipboard.get().as_deref(), Some("three\n"));
        assert_eq!(where_is(&app), (2, 12));
        key(&mut app, Key::Insert, SHIFT);
        assert_eq!(text(&app), "one\nthree\n  two words");
        assert_eq!(where_is(&app), (3, 12));

        // Over a selection the copied line replaces what is selected.
        press(&mut app, 1, 2, 2, NONE);
        release(&mut app);
        key(&mut app, Key::Char('v'), CTRL);
        assert_eq!(text(&app), "three\n\nthree\n  two words");
        assert_eq!(where_is(&app), (2, 1));
    }

    #[test]
    fn a_line_with_two_cursors_is_cut_and_pasted_once() {
        let whole = "one\ntwo words\nthree\nfour";
        let mut app = app(whole);
        click(&mut app, 2, 2);
        press(&mut app, 2, 7, 1, CTRL);
        release(&mut app);
        assert_eq!(app.text_lines(), ["one", "t|wo wo|rds", "three", "four"]);

        // Cut: the line goes once, and the line below is left alone.
        key(&mut app, Key::Char('x'), CTRL);
        assert_eq!(text(&app), "one\nthree\nfour");
        assert_eq!(app.clipboard.get().as_deref(), Some("two words\n"));
        assert_eq!(message(&app), "Cut line 2");
        assert_eq!(app.text_lines(), ["one", "|three", "four"]);

        // Pasted back, it is there once.
        key(&mut app, Key::Char('v'), CTRL);
        assert_eq!(text(&app), whole);
        key(&mut app, Key::Char('z'), CTRL);
        key(&mut app, Key::Char('z'), CTRL);
        assert_eq!(app.text_lines(), ["one", "t|wo wo|rds", "three", "four"]);

        // Copied, it is on the clipboard once, and pasted once above
        // the line, with both cursors where they were in it.
        key(&mut app, Key::Char('c'), CTRL);
        assert_eq!(app.clipboard.get().as_deref(), Some("two words\n"));
        key(&mut app, Key::Char('v'), CTRL);
        assert_eq!(
            app.text_lines(),
            ["one", "two words", "t|wo wo|rds", "three", "four"]
        );
    }

    #[test]
    fn lines_cut_at_several_cursors_go_back_where_they_were() {
        let whole = "one\ntwo\nthree\nfour\nfive\nsix";
        /// Puts a cursor on each of `lines`, the first by a click.
        fn cursors(app: &mut App, lines: &[usize]) {
            click(app, lines[0], 2);
            for &line in &lines[1..] {
                press(app, line, 3, 1, CTRL);
                release(app);
            }
        }

        // Lines 2 and 4, which are apart: a cursor stays where each was,
        // and each gets its own line back.
        let mut app = app(whole);
        cursors(&mut app, &[2, 4]);
        key(&mut app, Key::Char('x'), CTRL);
        assert_eq!(app.text_lines(), ["one", "|three", "|five", "six"]);
        assert_eq!(app.clipboard.get().as_deref(), Some("two\nfour\n"));
        assert_eq!(message(&app), "Cut 2 lines");
        key(&mut app, Key::Char('v'), CTRL);
        assert_eq!(text(&app), whole);
        assert_eq!(
            app.text_lines(),
            ["one", "two", "|three", "four", "|five", "six"]
        );
        // One Ctrl+Z for the paste, one for the cut.
        key(&mut app, Key::Char('z'), CTRL);
        assert_eq!(text(&app), "one\nthree\nfive\nsix");
        key(&mut app, Key::Char('z'), CTRL);
        assert_eq!(text(&app), whole);

        // Lines 2 and 3, one after the other: one cursor is left, and
        // it gets both.
        cursors(&mut app, &[2, 3]);
        key(&mut app, Key::Char('x'), CTRL);
        assert_eq!(app.text_lines(), ["one", "|four", "five", "six"]);
        key(&mut app, Key::Char('v'), CTRL);
        assert_eq!(text(&app), whole);

        // Lines 2, 3 and 5: two cursors, the first for two lines.
        cursors(&mut app, &[2, 3, 5]);
        key(&mut app, Key::Char('x'), CTRL);
        assert_eq!(app.text_lines(), ["one", "|four", "|six"]);
        assert_eq!(app.clipboard.get().as_deref(), Some("two\nthree\nfive\n"));
        key(&mut app, Key::Char('v'), CTRL);
        assert_eq!(text(&app), whole);

        // Pasted a second time, each cursor gets its lines again.
        key(&mut app, Key::Char('v'), CTRL);
        assert_eq!(
            text(&app),
            "one\ntwo\nthree\ntwo\nthree\nfour\nfive\nfive\nsix"
        );
    }

    #[test]
    fn lines_copied_at_several_cursors_are_shared_out_among_as_many() {
        // Copied at two cursors and pasted at the same two: each line
        // once more above itself.
        let mut app = app("one\ntwo\nthree\nfour");
        click(&mut app, 1, 2);
        press(&mut app, 3, 2, 1, CTRL);
        release(&mut app);
        key(&mut app, Key::Char('c'), CTRL);
        assert_eq!(app.clipboard.get().as_deref(), Some("one\nthree\n"));
        assert_eq!(message(&app), "Copied 2 lines");
        key(&mut app, Key::Char('v'), CTRL);
        assert_eq!(text(&app), "one\none\ntwo\nthree\nthree\nfour");

        // At one cursor, or at three, there is no sharing out: all of it
        // goes in at each.
        click(&mut app, 3, 1);
        key(&mut app, Key::Char('v'), CTRL);
        assert_eq!(text(&app), "one\none\none\nthree\ntwo\nthree\nthree\nfour");
        key(&mut app, Key::Char('z'), CTRL);
        click(&mut app, 1, 1);
        press(&mut app, 3, 1, 1, CTRL);
        release(&mut app);
        press(&mut app, 6, 1, 1, CTRL);
        release(&mut app);
        key(&mut app, Key::Char('v'), CTRL);
        assert_eq!(
            text(&app),
            "one\nthree\none\none\none\nthree\ntwo\nthree\nthree\none\nthree\nfour"
        );
        key(&mut app, Key::Char('z'), CTRL);

        // One line copied goes in at every cursor.
        click(&mut app, 3, 1);
        key(&mut app, Key::Char('c'), CTRL);
        click(&mut app, 1, 1);
        press(&mut app, 6, 1, 1, CTRL);
        release(&mut app);
        key(&mut app, Key::Char('v'), CTRL);
        assert_eq!(text(&app), "two\none\none\ntwo\nthree\nthree\ntwo\nfour");

        // Text that came to the clipboard from elsewhere is not lines
        // of this editor's, however it reads: it goes in at the cursors,
        // which are before `one` and `four`.
        app.clipboard.set("A\nB\n");
        key(&mut app, Key::Char('v'), CTRL);
        assert_eq!(
            text(&app),
            "two\nA\nB\none\none\ntwo\nthree\nthree\ntwo\nA\nB\nfour"
        );
    }

    #[test]
    fn text_from_elsewhere_is_pasted_at_the_cursor_even_after_a_line_copy() {
        let mut app = app("alpha\nbeta");
        click(&mut app, 2, 3);
        key(&mut app, Key::Char('c'), CTRL);
        app.clipboard.set("X\nY");
        key(&mut app, Key::Char('v'), CTRL);
        assert_eq!(text(&app), "alpha\nbeX\nYta");
        assert_eq!(where_is(&app), (3, 2));

        // A selection copied afterwards is no longer a line copy either.
        key(&mut app, Key::Home, SHIFT);
        key(&mut app, Key::Char('c'), CTRL);
        key(&mut app, Key::End, NONE);
        key(&mut app, Key::Char('v'), CTRL);
        assert_eq!(text(&app), "alpha\nbeX\nYtaY");
    }

    #[test]
    fn an_empty_line_is_not_copied_over_the_clipboard() {
        let mut app = app("a\n\nb");
        app.clipboard.set("keep");
        click(&mut app, 2, 1);
        key(&mut app, Key::Char('c'), CTRL);
        assert_eq!(app.clipboard.get().as_deref(), Some("keep"));
        assert_eq!(message(&app), "");
        key(&mut app, Key::Char('x'), CTRL);
        assert_eq!(text(&app), "a\nb", "cutting still removes the line");
        assert_eq!(app.clipboard.get().as_deref(), Some("keep"));
        key(&mut app, Key::Char('v'), CTRL);
        assert_eq!(text(&app), "a\nkeepb");
    }

    #[test]
    fn typing_and_pasting_replace_the_selection() {
        let mut app = app("alpha beta gamma\nlast");
        press(&mut app, 1, 8, 2, NONE);
        release(&mut app);
        typed(&mut app, "B");
        assert_eq!(text(&app), "alpha B gamma\nlast");
        assert_eq!(where_is(&app), (1, 8));

        // Several lines from another program: the cursor ends after them.
        app.clipboard.set("1\r\n\t2\r\n3 end");
        press(&mut app, 1, 10, 2, NONE);
        release(&mut app);
        assert_eq!(selection(&app), "gamma");
        key(&mut app, Key::Char('v'), CTRL);
        assert_eq!(text(&app), "alpha B 1\n\t2\n3 end\nlast");
        assert_eq!(where_is(&app), (3, 6));
        assert_eq!(selection(&app), "");
        assert_eq!(
            app.status_line(),
            "untitled *  |  Ln 3, Col 6   4 lines   UTF-8   LF"
        );

        // A selection across lines, replaced by Enter and by Backspace.
        press(&mut app, 1, 7, 1, NONE);
        move_to(&mut app, 3, 2);
        release(&mut app);
        key(&mut app, Key::Enter, NONE);
        assert_eq!(text(&app), "alpha \n end\nlast");
        key(&mut app, Key::Char('a'), CTRL);
        key(&mut app, Key::Backspace, NONE);
        assert_eq!(text(&app), "");
    }

    #[test]
    fn a_long_paste_brings_its_end_into_view() {
        let mut app = app("first\nlast");
        let pasted: String = (1..=50).map(|i| format!("pasted {i}\n")).collect();
        app.clipboard.set(&format!("{pasted}tail"));
        click(&mut app, 2, 1);
        key(&mut app, Key::Char('v'), CTRL);
        assert_eq!(where_is(&app), (52, 5));
        assert_eq!(app.editor().doc.text.line_count(), 52);
        assert_eq!(
            app.editor().top + app.editor().rows,
            52,
            "the cursor is on the bottom row"
        );
        assert!(text(&app).ends_with("pasted 50\ntaillast"));
    }

    #[test]
    fn clicking_a_line_number_selects_the_line() {
        let mut app = app("one\ntwo\nthree");
        let (_, y) = app.cell_to_pixel(2, 1).unwrap();
        app.handle(Event::MouseDown {
            x: 10,
            y,
            button: Button::Left,
            clicks: 1,
            mods: NONE,
        });
        assert_eq!(selection(&app), "two\n");
        let (_, y) = app.cell_to_pixel(3, 1).unwrap();
        app.handle(Event::MouseMove { x: 10, y });
        assert_eq!(selection(&app), "two\nthree");
    }

    #[test]
    fn other_mouse_buttons_do_not_move_the_cursor() {
        let mut app = app("hello world");
        let (x, y) = app.cell_to_pixel(1, 5).unwrap();
        app.handle(Event::MouseDown {
            x,
            y,
            button: Button::Right,
            clicks: 1,
            mods: NONE,
        });
        app.handle(Event::MouseDown {
            x,
            y,
            button: Button::Middle,
            clicks: 1,
            mods: NONE,
        });
        assert_eq!(app.editor().cursor().head, 0);
    }

    fn long_text() -> String {
        (1..=200)
            .map(|i| format!("line {i} {}\n", "abcdefghij".repeat(i % 20)))
            .collect()
    }

    #[test]
    fn the_wheel_scrolls_both_ways_and_stops_at_the_ends() {
        let mut app = app(&long_text());
        app.render();
        app.handle(Event::Wheel {
            dx: 0,
            dy: -2,
            mods: NONE,
        });
        assert_eq!(app.editor().top, 6);
        assert_eq!(
            app.editor().cursor().head,
            0,
            "scrolling leaves the cursor alone"
        );
        app.handle(Event::Wheel {
            dx: 0,
            dy: 5,
            mods: NONE,
        });
        assert_eq!(app.editor().top, 0);
        app.handle(Event::Wheel {
            dx: 0,
            dy: -1000,
            mods: NONE,
        });
        assert_eq!(app.editor().top, 201 - 22);

        // Sideways: as far as the widest line seen so far.
        app.handle(Event::Wheel {
            dx: 0,
            dy: 1000,
            mods: NONE,
        });
        app.render();
        assert_eq!(app.editor().widest, 198, "line 19 is the widest in view");
        app.handle(Event::Wheel {
            dx: 0,
            dy: -1,
            mods: SHIFT,
        });
        assert_eq!((app.editor().top, app.editor().left), (0, 6));
        app.handle(Event::Wheel {
            dx: 1000,
            dy: 0,
            mods: NONE,
        });
        assert_eq!(
            app.editor().left,
            203 - 62,
            "the widest line, the cursor cell, the margin"
        );
        app.handle(Event::Wheel {
            dx: 0,
            dy: 1000,
            mods: SHIFT,
        });
        assert_eq!(app.editor().left, 0);
        key(&mut app, Key::Down, CTRL);
        assert_eq!(app.editor().top, 1);
    }

    #[test]
    fn scroll_bars_drag_and_page() {
        let mut app = app(&long_text());
        app.render();
        let lay = app.layout();
        let x = lay.vbar.x + 5;
        // Grab the thumb at the top and pull it to the bottom and beyond.
        app.handle(Event::MouseDown {
            x,
            y: lay.vbar.y + 5,
            button: Button::Left,
            clicks: 1,
            mods: NONE,
        });
        app.handle(Event::MouseMove {
            x,
            y: lay.vbar.y + 5 + lay.vbar.h / 2,
        });
        let middle = app.editor().top;
        assert!((95..=105).contains(&middle), "top is {middle}");
        app.handle(Event::MouseMove {
            x: x - 300,
            y: 5000,
        });
        assert_eq!(app.editor().top, 201 - 22);
        app.handle(Event::MouseUp {
            x,
            y: 5000,
            button: Button::Left,
        });
        app.handle(Event::MouseMove {
            x,
            y: lay.vbar.y + 5,
        });
        assert_eq!(
            app.editor().top,
            201 - 22,
            "released: the bar no longer follows"
        );
        // A click on the track above the thumb goes back one page.
        app.handle(Event::MouseDown {
            x,
            y: lay.vbar.y + 5,
            button: Button::Left,
            clicks: 1,
            mods: NONE,
        });
        assert_eq!(app.editor().top, 201 - 22 - 22);
        app.handle(Event::MouseUp {
            x,
            y: lay.vbar.y + 5,
            button: Button::Left,
        });
        assert_eq!(app.editor().cursor().head, 0);

        // The same along the bottom.
        app.handle(Event::Wheel {
            dx: 0,
            dy: 1000,
            mods: NONE,
        });
        app.render();
        let y = lay.hbar.y + 5;
        app.handle(Event::MouseDown {
            x: lay.hbar.x + 5,
            y,
            button: Button::Left,
            clicks: 1,
            mods: NONE,
        });
        app.handle(Event::MouseMove { x: 5000, y });
        assert_eq!(app.editor().left, app.editor().max_left());
        assert!(app.editor().left > 100);
        app.handle(Event::MouseUp {
            x: 5000,
            y,
            button: Button::Left,
        });
        app.handle(Event::MouseDown {
            x: lay.hbar.x + 5,
            y,
            button: Button::Left,
            clicks: 1,
            mods: NONE,
        });
        assert_eq!(app.editor().left, app.editor().max_left() - 62);
    }

    #[test]
    fn dragging_outside_the_text_scrolls_while_time_passes() {
        let mut app = app(&long_text());
        press(&mut app, 3, 2, 1, NONE);
        let below = app.layout().text.bottom() + 40;
        app.handle(Event::MouseMove { x: 100, y: below });
        assert_eq!(
            app.editor().top,
            0,
            "moving the mouse alone does not scroll"
        );
        assert_eq!(app.wait_ms(), Some(AUTOSCROLL_MS));
        for step in 1..=5 {
            app.set_time(step * AUTOSCROLL_MS);
            app.handle(Event::Tick);
        }
        assert!(app.editor().top >= 5, "top is {}", app.editor().top);
        let top = app.editor().top;
        app.handle(Event::Tick);
        assert_eq!(app.editor().top, top, "no time passed, no scrolling");
        assert!(selection(&app).lines().count() > 22);
        release(&mut app);
        assert_eq!(app.wait_ms(), None);
    }

    /// Lets `ticks` autoscroll steps pass.
    fn hold(app: &mut App, ticks: u64) {
        for _ in 0..ticks {
            app.set_time(app.time() + AUTOSCROLL_MS);
            app.handle(Event::Tick);
        }
    }

    #[test]
    fn dragging_below_and_above_keeps_scrolling_and_extending() {
        let mut app = app(&long_text());
        let lay = app.layout();
        press(&mut app, 3, 6, 1, NONE);
        let from = app.editor().cursor().head;
        let rows = app.editor().rows;

        // Just below the text: one line a step, the cursor on the bottom row.
        app.handle(Event::MouseMove {
            x: 200,
            y: lay.text.y + rows as i32 * 16 + 2,
        });
        for step in 1..=10 {
            hold(&mut app, 1);
            assert_eq!(app.editor().top, step);
            assert_eq!(where_is(&app).0, step + rows);
            assert_eq!(app.editor().cursor().anchor, from);
        }
        // Further out it goes faster.
        app.handle(Event::MouseMove {
            x: 200,
            y: lay.text.y + rows as i32 * 16 + 2 + 3 * 16,
        });
        hold(&mut app, 5);
        assert_eq!(app.editor().top, 30);
        // Held long enough it reaches the end of the text and stays there.
        hold(&mut app, 100);
        assert_eq!(app.editor().top, app.editor().max_top());
        assert_eq!(app.editor().cursor().head, text(&app).len());
        assert_eq!(app.editor().cursor().anchor, from);

        // Above the text: back up, a line a step, the cursor on the top row.
        let top = app.editor().top;
        app.handle(Event::MouseMove {
            x: 200,
            y: lay.text.y - 5,
        });
        hold(&mut app, 3);
        assert_eq!(app.editor().top, top - 3);
        assert_eq!(where_is(&app).0, top - 3 + 1);
        // All the way: past where the drag began, so the selection turns round.
        hold(&mut app, 300);
        assert_eq!(app.editor().top, 0);
        assert_eq!(where_is(&app).0, 1);
        assert_eq!(app.editor().cursor().anchor, from);
        assert!(app.editor().cursor().head < from);
        release(&mut app);
        let (top, sel) = (app.editor().top, selection(&app));
        hold(&mut app, 5);
        assert_eq!((app.editor().top, selection(&app)), (top, sel));
    }

    #[test]
    fn dragging_past_the_sides_keeps_scrolling_and_extending() {
        let mut app = app(&long_text());
        let lay = app.layout();
        // Line 19 is 198 characters long.
        press(&mut app, 19, 3, 1, NONE);
        let (_, y) = app.cell_to_pixel(19, 3).unwrap();
        app.handle(Event::MouseMove {
            x: lay.text.right() + 3,
            y,
        });
        let mut seen = (app.editor().left, where_is(&app).1);
        for _ in 0..5 {
            hold(&mut app, 1);
            let now = (app.editor().left, where_is(&app).1);
            assert!(now.0 > seen.0 && now.0 <= seen.0 + 8, "{seen:?} to {now:?}");
            assert!(now.1 > seen.1, "{seen:?} to {now:?}");
            seen = now;
        }
        hold(&mut app, 100);
        assert_eq!(where_is(&app), (19, 199), "the end of the line");
        assert_eq!(
            app.editor().left + app.editor().cols,
            199,
            "with the cursor on the last column in view"
        );
        assert_eq!(selection(&app).len(), 196);

        // Back past the left edge, into the line numbers: an even pace, not
        // one leap to the start of the line.
        app.handle(Event::MouseMove {
            x: lay.text.x - 10,
            y,
        });
        let mut left = app.editor().left;
        for _ in 0..5 {
            hold(&mut app, 1);
            assert!(app.editor().left < left && app.editor().left + 8 >= left);
            assert!(
                where_is(&app).1 > app.editor().left,
                "the cursor is in view"
            );
            left = app.editor().left;
        }
        hold(&mut app, 100);
        assert_eq!(app.editor().left, 0);
        assert_eq!(where_is(&app), (19, 1));
        assert_eq!(
            selection(&app),
            "li",
            "from the start of the line to where the drag began"
        );
        release(&mut app);
    }

    #[test]
    fn a_click_held_at_the_right_edge_is_not_a_drag() {
        let lay = app(&long_text()).layout();
        // Line 19 is 198 characters long, 62 whole columns of it in view.
        let whole = lay.text_x + 62 * 8;
        assert!(whole < lay.text.right(), "part of a column is in view");
        // In that part of a column, and on the right half of the last
        // whole one: held still, and let go a pixel from the press.
        for x in [whole + 1, whole - 3] {
            for jitter in [0, 1] {
                let mut app = app(&long_text());
                let (_, y) = app.cell_to_pixel(19, 3).unwrap();
                press_at(&mut app, (x, y));
                let (at, left) = (where_is(&app), app.editor().left);
                assert_eq!(at, (19, 63), "after the last whole column");
                assert_eq!(app.wait_ms(), None, "at {x}: nothing to scroll for");
                hold(&mut app, 5);
                app.handle(Event::MouseMove {
                    x: x + jitter,
                    y: y + jitter,
                });
                hold(&mut app, 5);
                assert_eq!(selection(&app), "", "at {x}, moved by {jitter}");
                assert_eq!((where_is(&app), app.editor().left), (at, left));
                release(&mut app);
                typed(&mut app, "X");
                let line = text(&app).lines().nth(18).unwrap().to_string();
                assert_eq!(line.len(), 199, "nothing was typed over");
                assert_eq!(line.find('X'), Some(62));
            }
        }
    }

    #[test]
    fn a_click_held_on_the_line_cut_off_at_the_bottom_is_not_a_drag() {
        let mut app = app(&long_text());
        let lay = app.layout();
        let rows = app.editor().rows;
        let y = lay.text.y + rows as i32 * 16 + 4;
        assert!(y < lay.text.bottom(), "part of a line is in view");
        press_at(&mut app, (100, y));
        let at = where_is(&app);
        assert_eq!(app.wait_ms(), None);
        hold(&mut app, 5);
        app.handle(Event::MouseMove { x: 101, y: y + 1 });
        hold(&mut app, 5);
        assert_eq!(selection(&app), "");
        assert_eq!((where_is(&app), app.editor().top), (at, 0));
        release(&mut app);
        let before = text(&app).len();
        typed(&mut app, "X");
        assert_eq!(text(&app).len(), before + 1, "nothing was typed over");
    }

    #[test]
    fn a_drag_begun_at_the_edge_scrolls_once_the_mouse_has_moved() {
        let mut app = app(&long_text());
        let lay = app.layout();
        let x = lay.text_x + 62 * 8 + 1;
        let (_, y) = app.cell_to_pixel(19, 3).unwrap();
        press_at(&mut app, (x, y));
        let left = app.editor().left;
        // Down the same part of a column to the next line, which is 8
        // characters long.
        app.handle(Event::MouseMove { x, y: y + 16 });
        assert_eq!(app.wait_ms(), Some(AUTOSCROLL_MS));
        assert_eq!(where_is(&app), (20, 9));
        assert_eq!(selection(&app).len(), 198 - 62 + 1 + 8);
        // And back: the line goes on past the edge, and so does the drag.
        app.handle(Event::MouseMove { x, y });
        hold(&mut app, 3);
        assert!(app.editor().left > left, "left is {}", app.editor().left);
        assert!(!selection(&app).is_empty());
        release(&mut app);
        assert_eq!(app.wait_ms(), None);
    }

    #[test]
    fn resizing_keeps_everything_in_range() {
        let mut app = app(&long_text());
        key(&mut app, Key::End, CTRL);
        assert_eq!(app.editor().top, 201 - 22);
        app.handle(Event::Resize { w: 900, h: 700 });
        app.render();
        assert_eq!((app.canvas.w, app.canvas.h), (900, 700));
        assert_eq!(app.editor().rows, 40);
        assert_eq!(
            app.editor().top,
            201 - 40,
            "a taller window shows more lines, not blank space"
        );

        // Absurdly small windows must still draw.
        for (w, h) in [(120, 60), (30, 30), (8, 300), (300, 8), (1, 1), (0, 0)] {
            app.handle(Event::Resize { w, h });
            app.render();
            key(&mut app, Key::PageUp, NONE);
            app.handle(Event::MouseDown {
                x: 0,
                y: 0,
                button: Button::Left,
                clicks: 1,
                mods: NONE,
            });
            app.handle(Event::MouseMove { x: 50, y: 50 });
            app.handle(Event::MouseUp {
                x: 50,
                y: 50,
                button: Button::Left,
            });
            app.handle(Event::Wheel {
                dx: 1,
                dy: -1,
                mods: NONE,
            });
            typed(&mut app, "x");
            app.render();
        }
    }

    #[test]
    fn the_picture_shows_text_cursor_selection_and_status() {
        let mut app = app("Hi\nsecond");
        app.render();
        let lay = app.layout();
        let theme = Theme::light();
        let cell =
            |line: i32, col: i32| Rect::new(lay.text_x + col * 8, lay.text.y + line * 16, 8, 16);

        // 'H' is drawn in the first cell, in the text colour, on the current-line colour.
        let h_dots: usize = Font::builtin()
            .glyph('H')
            .iter()
            .map(|r| r.count_ones() as usize)
            .sum();
        // The cursor bar covers the H's left stem (column 0 of the cell).
        assert_eq!(count_color(&app, cell(0, 0), theme.fg), h_dots - 10);
        assert_eq!(
            app.canvas.pixel(lay.text_x - 1, lay.text.y + 8),
            theme.caret
        );
        assert_eq!(app.canvas.pixel(lay.text_x, lay.text.y + 8), theme.caret);
        assert_eq!(
            app.canvas.pixel(lay.text_x + 9, lay.text.y + 1),
            theme.current_line
        );
        assert_eq!(app.canvas.pixel(lay.text_x + 9, lay.text.y + 17), theme.bg);
        assert_eq!(
            count_color(&app, cell(1, 6), theme.fg),
            0,
            "nothing after the end of a line"
        );

        // Line numbers: the current one dark, the others grey.
        assert!(
            count_color(
                &app,
                Rect::new(0, lay.text.y, lay.gutter.w, 16),
                theme.gutter_current
            ) > 5
        );
        assert!(
            count_color(
                &app,
                Rect::new(0, lay.text.y + 16, lay.gutter.w, 16),
                theme.gutter_fg
            ) > 5
        );
        assert_eq!(
            count_color(
                &app,
                Rect::new(0, lay.text.y + 32, lay.gutter.w, 300),
                theme.gutter_fg
            ),
            0
        );

        // Select "i\nsec": the cells and the line break are highlighted.
        key(&mut app, Key::Right, NONE);
        for _ in 0..5 {
            key(&mut app, Key::Right, SHIFT);
        }
        app.render();
        assert_eq!(
            app.canvas.pixel(lay.text_x + 2, lay.text.y + 1),
            theme.bg,
            "H is not selected"
        );
        assert_eq!(
            app.canvas.pixel(lay.text_x + 8 + 7, lay.text.y + 1),
            theme.selection
        );
        assert_eq!(
            app.canvas.pixel(lay.text_x + 16 + 4, lay.text.y + 1),
            theme.selection,
            "the line break"
        );
        assert_eq!(
            app.canvas.pixel(lay.text_x + 24 + 4, lay.text.y + 1),
            theme.bg
        );
        assert_eq!(
            app.canvas.pixel(lay.text_x + 16 + 5, lay.text.y + 17),
            theme.selection
        );
        assert_eq!(
            app.canvas.pixel(lay.text_x + 24 + 4, lay.text.y + 17),
            theme.current_line
        );

        // The status line has dark text at both ends.
        let status_left = Rect::new(0, lay.status.y, 100, lay.status.h);
        let status_right = Rect::new(lay.status.right() - 100, lay.status.y, 100, lay.status.h);
        assert!(count_color(&app, status_left, theme.status_fg) > 20);
        assert!(count_color(&app, status_right, theme.status_fg) > 20);
    }

    #[test]
    fn the_cursor_blinks_only_when_asked_to() {
        let mut app = app("x");
        let lay = app.layout();
        let caret = Theme::light().caret;
        app.blink = true;
        app.render();
        assert_eq!(app.canvas.pixel(lay.text_x - 1, lay.text.y + 8), caret);
        assert_eq!(app.wait_ms(), Some(BLINK_MS));
        app.set_time(BLINK_MS - 1);
        app.handle(Event::Tick);
        assert!(!app.needs_redraw());
        app.set_time(BLINK_MS + 1);
        app.handle(Event::Tick);
        assert!(app.needs_redraw());
        app.render();
        assert_ne!(app.canvas.pixel(lay.text_x - 1, lay.text.y + 8), caret);
        // Any key shows the cursor again at once.
        key(&mut app, Key::Right, NONE);
        app.render();
        assert_eq!(app.canvas.pixel(lay.text_x + 7, lay.text.y + 8), caret);
    }

    #[test]
    fn zoom_scales_the_text() {
        let mut app = app("Hi");
        key(&mut app, Key::Char('='), CTRL);
        assert_eq!(app.scale(), 2);
        assert_eq!((app.editor().rows, app.editor().cols), (10, 28));
        app.render();
        app.handle(Event::Wheel {
            dx: 0,
            dy: 1,
            mods: CTRL,
        });
        assert_eq!(app.scale(), 3);
        for _ in 0..10 {
            key(&mut app, Key::Char('+'), CTRL);
        }
        assert_eq!(app.scale(), MAX_SCALE);
        app.render();
        key(&mut app, Key::Char('0'), CTRL);
        key(&mut app, Key::Char('-'), CTRL);
        assert_eq!(app.scale(), 1);
    }

    #[test]
    fn scroll_bar_thumb_maths() {
        assert_eq!(thumb(100, 10, 5, 0), (0, 100), "everything fits");
        assert_eq!(thumb(100, 10, 40, 0), (0, 25));
        assert_eq!(thumb(100, 10, 40, 30), (75, 25));
        assert_eq!(thumb(100, 10, 40, 999), (75, 25));
        assert_eq!(
            thumb(100, 10, 1_000_000, 0).1,
            24,
            "never too small to grab"
        );
        assert_eq!(thumb(10, 10, 1_000_000, 500_000), (0, 10));
        for pos in [0, 1, 7, 15, 29, 30] {
            let (off, _) = thumb(1000, 10, 40, pos);
            assert_eq!(thumb_to_pos(1000, 10, 40, off), pos);
        }
        assert_eq!(thumb_to_pos(100, 10, 40, -50), 0);
        assert_eq!(thumb_to_pos(100, 10, 40, 500), 30);
        // Positions in a file of a hundred million lines do not overflow.
        assert_eq!(thumb(2000, 50, 100_000_000, 99_999_950), (2000 - 24, 24));
        assert_eq!(grouped(1234567), "1,234,567");
        assert_eq!(grouped(999), "999");
    }

    // ---- tabs -------------------------------------------------------------

    /// A document that looks as if it was opened from `name`.
    fn named(name: &str, text: &str) -> Editor {
        let mut doc = Document::from_bytes(text.as_bytes().to_vec());
        doc.path = Some(PathBuf::from(name));
        Editor::new(doc)
    }

    /// An app with one tab per name, each holding its own name as text.
    fn app_with(names: &[&str]) -> App {
        let mut editors = names.iter().map(|name| named(name, name));
        let first = editors.next().unwrap();
        let mut app = App::new(first, Box::new(MemoryClipboard::default()), 640, 424);
        app.blink = false;
        for editor in editors {
            app.add_tab(editor);
        }
        app
    }

    fn click_at(app: &mut App, (x, y): (i32, i32), button: Button) {
        app.handle(Event::MouseMove { x, y });
        app.handle(Event::MouseDown {
            x,
            y,
            button,
            clicks: 1,
            mods: NONE,
        });
        app.handle(Event::MouseUp { x, y, button });
    }

    fn click_tab(app: &mut App, number: usize) {
        let at = app.tab_pixel(number, false).expect("tab is in view");
        click_at(app, at, Button::Left);
    }

    fn click_close(app: &mut App, number: usize) {
        let at = app.tab_pixel(number, true).expect("cross is in view");
        click_at(app, at, Button::Left);
    }

    const CTRL_SHIFT: Mods = Mods {
        ctrl: true,
        shift: true,
        alt: false,
    };

    #[test]
    fn a_tab_that_was_behind_while_the_window_grew_shows_nothing_past_its_end() {
        let mut app = app(&long_text());
        app.add_tab(named("b.txt", "short"));
        key(&mut app, Key::End, CTRL);
        let top = app.editor().top;
        assert_eq!(top, app.editor().max_top());
        key(&mut app, Key::Tab, CTRL);
        app.handle(Event::Resize { w: 640, h: 824 });
        key(&mut app, Key::Tab, CTRL);
        assert_eq!(app.editor().top, top - 400 / CELL_H as usize);
        assert_eq!(app.editor().top, app.editor().max_top());
    }

    #[test]
    fn ctrl_tab_goes_round_the_tabs_both_ways() {
        let mut app = app_with(&["a.txt", "b.txt", "c.txt"]);
        assert_eq!(app.tab_line(), "[a.txt]  b.txt  c.txt");
        key(&mut app, Key::Tab, CTRL);
        assert_eq!(app.tab_line(), "a.txt  [b.txt]  c.txt");
        assert_eq!(text(&app), "b.txt");
        assert_eq!(app.title(), "b.txt - minicode");
        assert!(app.status_line().starts_with("b.txt  |"));
        key(&mut app, Key::Tab, CTRL);
        key(&mut app, Key::Tab, CTRL);
        assert_eq!(app.active, 0, "after the last tab comes the first");
        key(&mut app, Key::Tab, CTRL_SHIFT);
        assert_eq!(app.active, 2, "and before the first the last");
        key(&mut app, Key::Tab, CTRL_SHIFT);
        assert_eq!(app.active, 1);
        assert_eq!(
            (text(&app), app.any_unsaved()),
            ("b.txt".to_string(), false),
            "switching types nothing"
        );

        // With one tab there is nowhere to go.
        let mut app = self::app("alone");
        key(&mut app, Key::Tab, CTRL);
        assert_eq!((app.active, text(&app)), (0, "alone".to_string()));
    }

    #[test]
    fn each_tab_keeps_its_own_cursor_selection_and_scroll() {
        let mut app = app(&long_text());
        app.add_tab(named("b.txt", "one\ntwo\nthree"));
        app.handle(Event::Wheel {
            dx: 0,
            dy: -20,
            mods: NONE,
        });
        click(&mut app, 70, 5);
        key(&mut app, Key::Right, SHIFT);
        let first = (app.editor().top, app.editor().cursor());
        assert_eq!(first.0, 60);
        assert_eq!(where_is(&app), (70, 6));

        key(&mut app, Key::Tab, CTRL);
        assert_eq!((app.editor().top, where_is(&app)), (0, (1, 1)));
        key(&mut app, Key::Down, NONE);
        key(&mut app, Key::End, NONE);
        typed(&mut app, "!");
        assert_eq!(text(&app), "one\ntwo!\nthree");

        click_tab(&mut app, 1);
        assert_eq!((app.editor().top, app.editor().cursor()), first);
        assert_eq!(text(&app), long_text(), "typing went to the other tab only");
        click_tab(&mut app, 2);
        assert_eq!(where_is(&app), (2, 5));

        // A drag begun in one tab does not carry on in the next.
        press(&mut app, 1, 1, 1, NONE);
        key(&mut app, Key::Tab, CTRL);
        move_to(&mut app, 75, 10);
        assert_eq!(app.editor().cursor(), first.1);
    }

    #[test]
    fn clicking_a_tab_switches_to_it_and_its_cross_closes_it() {
        let mut app = app_with(&["a.txt", "b.txt", "c.txt"]);
        click_tab(&mut app, 3);
        assert_eq!(app.tab_line(), "a.txt  b.txt  [c.txt]");
        click_tab(&mut app, 3);
        assert_eq!(app.active, 2, "a click on the active tab changes nothing");

        // Closing a tab to the left keeps the same tab active.
        click_close(&mut app, 1);
        assert_eq!(app.tab_line(), "b.txt  [c.txt]");
        // Closing the active tab moves to the one that takes its place, or
        // to the new last one.
        click_tab(&mut app, 1);
        key(&mut app, Key::Char('w'), CTRL);
        assert_eq!(app.tab_line(), "[c.txt]");
        app.add_tab(named("d.txt", ""));
        app.add_tab(named("e.txt", ""));
        click_tab(&mut app, 3);
        let at = app.tab_pixel(3, false).unwrap();
        click_at(&mut app, at, Button::Middle);
        assert_eq!(
            app.tab_line(),
            "c.txt  [d.txt]",
            "the middle button closes too"
        );
        click_close(&mut app, 1);
        assert_eq!(app.tab_line(), "[d.txt]");

        // The last tab closed leaves an empty unnamed text.
        key(&mut app, Key::Char('w'), CTRL);
        assert_eq!(app.tab_line(), "[untitled]");
        assert!(text(&app).is_empty() && !app.any_unsaved());

        // The empty part of the bar and the other buttons do nothing.
        let mut app = app_with(&["a.txt", "b.txt"]);
        let (x, y) = app.tab_pixel(2, false).unwrap();
        click_at(&mut app, (600, y), Button::Left);
        click_at(&mut app, (600, y), Button::Middle);
        click_at(&mut app, (x, y), Button::Right);
        assert_eq!(app.tab_line(), "[a.txt]  b.txt");
    }

    #[test]
    fn closing_a_tab_with_unsaved_changes_needs_a_second_request() {
        let mut app = app_with(&["a.txt", "b.txt", "c.txt"]);
        typed(&mut app, "x");
        key(&mut app, Key::Char('w'), CTRL);
        assert_eq!(app.tab_line(), "[a.txt *]  b.txt  c.txt");
        assert_eq!(
            app.message,
            "Ctrl+W again closes without saving, Ctrl+S saves a.txt"
        );
        assert!(app.alarm);
        // Anything else in between cancels the request.
        key(&mut app, Key::Right, NONE);
        assert!(app.message.is_empty());
        key(&mut app, Key::Char('w'), CTRL);
        assert_eq!(app.tabs.len(), 3);
        key(&mut app, Key::Tab, CTRL);
        key(&mut app, Key::Tab, CTRL_SHIFT);
        key(&mut app, Key::Char('w'), CTRL);
        assert_eq!(app.tabs.len(), 3, "so does going away and coming back");
        assert_eq!(text(&app), "xa.txt", "and nothing was lost");
        // Asked twice in a row, it closes.
        key(&mut app, Key::Char('w'), CTRL);
        assert_eq!(app.tab_line(), "[b.txt]  c.txt");

        // The cross of a tab that is not in front: the tab is shown first,
        // so that what would be lost can be seen.
        click_tab(&mut app, 2);
        typed(&mut app, "y");
        click_tab(&mut app, 1);
        click_close(&mut app, 2);
        assert_eq!(app.tab_line(), "b.txt  [c.txt *]");
        assert!(app.message.ends_with("Ctrl+S saves c.txt"));
        // A request for one tab does not confirm closing another.
        click_close(&mut app, 1);
        assert_eq!(app.tab_line(), "[c.txt *]");
        click_close(&mut app, 1);
        assert_eq!(app.tab_line(), "[c.txt *]", "the last click only asked");
        click_close(&mut app, 1);
        assert_eq!(app.tab_line(), "[untitled]");

        // A double click on the cross asks once; it does not ask and answer.
        let mut app = app_with(&["a.txt", "b.txt"]);
        typed(&mut app, "x");
        let (x, y) = app.tab_pixel(1, true).unwrap();
        for clicks in [1, 2, 3] {
            app.handle(Event::MouseDown {
                x,
                y,
                button: Button::Left,
                clicks,
                mods: NONE,
            });
            app.handle(Event::MouseUp {
                x,
                y,
                button: Button::Left,
            });
        }
        assert_eq!(app.tab_line(), "[a.txt *]  b.txt");
        assert!(app.message.ends_with("Ctrl+S saves a.txt"));
        click_close(&mut app, 1);
        assert_eq!(app.tab_line(), "[b.txt]");

        // Saved changes are nothing to ask about.
        let dir = TestDir::new("app-close-saved");
        let mut app = app_with(&["a.txt"]);
        app.add_tab(Editor::new(Document::open(&dir.file("b.txt")).unwrap()));
        key(&mut app, Key::Tab, CTRL);
        typed(&mut app, "kept");
        key(&mut app, Key::Char('s'), CTRL);
        key(&mut app, Key::Char('w'), CTRL);
        assert_eq!(app.tab_line(), "[a.txt]");
        assert_eq!(std::fs::read_to_string(dir.file("b.txt")).unwrap(), "kept");
    }

    #[test]
    fn what_to_press_about_unsaved_changes_fits_the_status_line_at_zoom_2() {
        // The window as it opens, 1000 pixels wide: at zoom 2 the status
        // line has 62 cells and keeps one free at either end.
        let shown = |app: &App| {
            let room = (app.layout().status.w / app.cell_w()) as usize - 2;
            assert_eq!(room, 60);
            cut_to(&app.message, room)
        };
        let mut app = app_with(&["app.ini", "b.txt", "a-long-name-for-a-config-file.toml"]);
        app.handle(Event::Resize { w: 1000, h: 700 });
        app.set_scale(2);
        typed(&mut app, "x");
        key(&mut app, Key::Char('w'), CTRL);
        assert_eq!(
            shown(&app),
            "Ctrl+W again closes without saving, Ctrl+S saves app.ini"
        );
        key(&mut app, Key::Char('q'), CTRL);
        assert_eq!(
            shown(&app),
            "Ctrl+Q again quits without saving, Ctrl+S saves"
        );
        // A name too long for the line loses its end, not what to press.
        key(&mut app, Key::Tab, CTRL_SHIFT);
        typed(&mut app, "x");
        key(&mut app, Key::Char('w'), CTRL);
        assert_eq!(
            shown(&app),
            "Ctrl+W again closes without saving, Ctrl+S saves a-long-n..."
        );
        // And so do the names of the tabs that a quit would lose.
        key(&mut app, Key::Tab, CTRL);
        key(&mut app, Key::Tab, CTRL);
        key(&mut app, Key::Char('q'), CTRL);
        assert_eq!(
            shown(&app),
            "Ctrl+Q again quits without saving app.ini, a-long-name-fo..."
        );
    }

    #[test]
    fn quitting_asks_about_unsaved_changes_in_any_tab() {
        let mut app = app_with(&["a.txt", "b.txt", "c.txt", "d.txt", "e.txt"]);
        key(&mut app, Key::Tab, CTRL);
        typed(&mut app, "x");
        key(&mut app, Key::Tab, CTRL);
        key(&mut app, Key::Char('q'), CTRL);
        assert!(!app.quit, "the unsaved tab is not the one in front");
        assert_eq!(app.message, "Ctrl+Q again quits without saving b.txt");
        for _ in 0..3 {
            typed(&mut app, "x");
            key(&mut app, Key::Tab, CTRL);
        }
        key(&mut app, Key::Char('q'), CTRL);
        assert_eq!(
            app.message,
            "Ctrl+Q again quits without saving b.txt, c.txt, d.txt, 1 more"
        );
        key(&mut app, Key::Char('q'), CTRL);
        assert!(app.quit);
    }

    #[test]
    fn a_new_tab_is_named_by_saving_it() {
        let dir = TestDir::new("app-save-as");
        let path = dir.file("new.txt");
        let mut app = app_with(&["a.txt"]);
        key(&mut app, Key::Char('n'), CTRL);
        assert_eq!(app.tab_line(), "a.txt  [untitled]");
        typed(&mut app, "hello");
        assert_eq!(app.tab_line(), "a.txt  [untitled *]");

        // Ctrl+S on a text without a file name asks for one.
        key(&mut app, Key::Char('s'), CTRL);
        assert_eq!(app.status_line(), "Save as:   |  Enter saves, Esc cancels");
        key(&mut app, Key::Enter, NONE);
        assert_eq!(
            app.message,
            "Type a file name first, or press Esc to cancel"
        );
        typed(&mut app, path.to_str().unwrap());
        assert_eq!(text(&app), "hello", "the name is not typed into the text");
        key(&mut app, Key::Enter, NONE);
        assert_eq!(app.message, "Saved new.txt (5 bytes)");
        assert_eq!(app.tab_line(), "a.txt  [new.txt]");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "hello");
        assert!(app.status_line().starts_with("new.txt   Saved"));

        // From now on Ctrl+S saves there without asking.
        typed(&mut app, "!");
        key(&mut app, Key::Char('s'), CTRL);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "hello!");

        // Esc and a click leave the prompt without saving anything.
        key(&mut app, Key::Char('s'), CTRL_SHIFT);
        assert_eq!(
            app.status_line(),
            format!("Save as: {}  |  Enter saves, Esc cancels", path.display())
        );
        typed(&mut app, ".bak");
        key(&mut app, Key::Escape, NONE);
        key(&mut app, Key::Char('s'), CTRL_SHIFT);
        typed(&mut app, ".bak");
        click(&mut app, 1, 1);
        typed(&mut app, ">");
        assert_eq!(text(&app), ">hello!");
        assert_eq!(app.tab_line(), "a.txt  [new.txt *]");
        assert_eq!(std::fs::read_dir(&dir.0).unwrap().count(), 1);
    }

    /// Opens the prompt on the active tab with `name` in place of what is there.
    fn ask_save_as(app: &mut App, name: &str) {
        key(app, Key::Char('s'), CTRL_SHIFT);
        key(app, Key::End, NONE);
        while app
            .prompt
            .as_ref()
            .is_some_and(|p| !p.field.text.is_empty())
        {
            key(app, Key::Backspace, NONE);
        }
        typed(app, name);
    }

    #[test]
    fn save_as_does_not_replace_a_file_without_asking() {
        let dir = TestDir::new("app-save-as-existing");
        let (mine, theirs) = (dir.file("mine.txt"), dir.file("theirs.txt"));
        std::fs::write(&mine, "mine").unwrap();
        std::fs::write(&theirs, "theirs").unwrap();
        let mut app = App::new(
            Editor::new(Document::open(&mine).unwrap()),
            Box::new(MemoryClipboard::default()),
            640,
            424,
        );
        typed(&mut app, "new ");

        ask_save_as(&mut app, theirs.to_str().unwrap());
        key(&mut app, Key::Enter, NONE);
        assert_eq!(
            app.message,
            "theirs.txt already exists: Enter again replaces it, Esc cancels"
        );
        assert_eq!(std::fs::read_to_string(&theirs).unwrap(), "theirs");
        // Changing the name withdraws the confirmation.
        typed(&mut app, "x");
        key(&mut app, Key::Backspace, NONE);
        key(&mut app, Key::Enter, NONE);
        assert_eq!(std::fs::read_to_string(&theirs).unwrap(), "theirs");
        key(&mut app, Key::Enter, NONE);
        assert_eq!(app.message, "Saved theirs.txt (8 bytes)");
        assert_eq!(std::fs::read_to_string(&theirs).unwrap(), "new mine");
        assert_eq!(std::fs::read_to_string(&mine).unwrap(), "mine");
        assert_eq!(app.tab_line(), "[theirs.txt]");

        // Its own file needs no confirmation, however the name is written.
        typed(&mut app, "more ");
        let roundabout = dir.0.join("../test-app-save-as-existing/theirs.txt");
        ask_save_as(&mut app, roundabout.to_str().unwrap());
        key(&mut app, Key::Enter, NONE);
        assert_eq!(app.message, "Saved theirs.txt (13 bytes)");

        // A file that is open in another tab is not saved over at all.
        app.add_tab(Editor::new(Document::open(&mine).unwrap()));
        ask_save_as(&mut app, mine.to_str().unwrap());
        key(&mut app, Key::Enter, NONE);
        key(&mut app, Key::Enter, NONE);
        assert_eq!(app.message, "NOT SAVED: mine.txt is open in another tab");
        assert_eq!(std::fs::read_to_string(&mine).unwrap(), "mine");

        // A save that fails leaves the prompt open and the tab as it was.
        assert!(app.prompt.is_some());
        key(&mut app, Key::Escape, NONE);
        typed(&mut app, "edit ");
        ask_save_as(&mut app, dir.file("nowhere/x.txt").to_str().unwrap());
        key(&mut app, Key::Enter, NONE);
        assert!(app.message.starts_with("NOT SAVED: the folder"));
        assert!(app.message.ends_with("nowhere does not exist"));
        assert_eq!(app.tab_line(), "[theirs.txt *]  mine.txt");
        ask_save_as(&mut app, dir.0.to_str().unwrap());
        key(&mut app, Key::Enter, NONE);
        assert_eq!(app.message, "NOT SAVED: it is a folder");
        assert!(app.prompt.is_some());
        // Corrected, the same prompt saves.
        typed(&mut app, "/third.txt");
        key(&mut app, Key::Enter, NONE);
        assert_eq!(app.message, "Saved third.txt (18 bytes)");
        assert_eq!(app.tab_line(), "[third.txt]  mine.txt");
        assert_eq!(
            std::fs::read_to_string(&theirs).unwrap(),
            "new more mine",
            "the file it had before stays as last saved"
        );
    }

    #[test]
    fn the_file_name_prompt_is_edited_like_a_line_of_text() {
        let mut app = app("text");
        app.clipboard.set("pasted\nsecond line");
        key(&mut app, Key::Char('s'), CTRL);
        let name = |app: &App| app.prompt.as_ref().unwrap().field.text.clone();
        typed(&mut app, "néw.txt");
        key(&mut app, Key::Home, NONE);
        key(&mut app, Key::Delete, NONE);
        key(&mut app, Key::Right, NONE);
        key(&mut app, Key::Backspace, NONE);
        assert_eq!(name(&app), "w.txt", "a whole character at a time");
        key(&mut app, Key::Backspace, NONE);
        key(&mut app, Key::Left, NONE);
        typed(&mut app, "ne");
        key(&mut app, Key::End, NONE);
        key(&mut app, Key::Delete, NONE);
        key(&mut app, Key::Right, NONE);
        key(&mut app, Key::Left, NONE);
        key(&mut app, Key::Left, NONE);
        key(&mut app, Key::Char('v'), CTRL);
        assert_eq!(name(&app), "new.tpastedxt", "one line of the clipboard");
        // Shortcuts of the editor do not reach the text meanwhile.
        key(&mut app, Key::Char('a'), CTRL);
        key(&mut app, Key::Char('x'), CTRL);
        key(&mut app, Key::Char('w'), CTRL);
        key(&mut app, Key::Char('n'), CTRL);
        key(&mut app, Key::Tab, CTRL);
        assert_eq!((text(&app), app.tabs.len()), ("text".to_string(), 1));

        // The name and its caret are drawn in the status line, and the
        // text has no caret of its own meanwhile.
        app.render();
        let lay = app.layout();
        let theme = Theme::light();
        let caret_x = 8 + ("Save as: new.tpasted".len() as i32) * 8 - 1;
        assert_eq!(app.canvas.pixel(caret_x, lay.status.y + 10), theme.caret);
        assert_eq!(count_color(&app, lay.text, theme.caret), 0);
        let hint = Rect::new(lay.status.right() - 200, lay.status.y, 200, lay.status.h);
        assert!(count_color(&app, hint, theme.gutter_fg) > 20);

        // A name longer than the line still shows its end and the caret.
        typed(&mut app, &"long/".repeat(20));
        app.render();
        let room = (lay.status.w / 8 - 2) * 8;
        assert_eq!(count_color(&app, hint, theme.gutter_fg), 0);
        assert_eq!(
            app.canvas.pixel(8 + room - 9, lay.status.y + 10),
            theme.caret
        );

        // Closing the window while a name is being typed still asks first.
        key(&mut app, Key::Escape, NONE);
        typed(&mut app, "x");
        key(&mut app, Key::Char('s'), CTRL);
        app.handle(Event::CloseRequest);
        assert!(!app.quit && app.prompt.is_none());
        assert!(app.message.starts_with("Ctrl+Q again quits without saving"));
    }

    #[test]
    fn the_tab_bar_shows_names_the_active_tab_and_unsaved_changes() {
        let mut app = app_with(&["a.txt", "b.txt", "c.txt"]);
        let theme = Theme::light();
        app.render();
        let spots = app.tab_spots();
        assert_eq!(spots[0].tab, Rect::new(0, 0, 88, 24));
        assert_eq!(spots[1].tab.x, 88, "side by side");
        for spot in &spots {
            assert!(spot.tab.contains(spot.close.x, spot.close.y));
            assert!(
                spot.tab
                    .contains(spot.close.right() - 1, spot.close.bottom() - 1)
            );
        }
        let colors = |app: &App, n: usize| {
            let tab = app.tab_spots()[n].tab;
            (
                count_color(app, tab, theme.tab_accent) > 0,
                count_color(app, tab, theme.bg) > 0,
                count_color(app, tab, theme.tab_unsaved) > 0,
            )
        };
        assert_eq!(colors(&app, 0), (true, true, false), "active and saved");
        assert_eq!(colors(&app, 1), (false, false, false));
        assert!(count_color(&app, spots[0].tab, theme.fg) > 30, "its name");
        assert!(count_color(&app, spots[1].tab, theme.tab_fg) > 30);
        assert_eq!(
            count_color(
                &app,
                Rect::new(spots[2].tab.right(), 0, 300, 24),
                theme.tab_bar
            ),
            300 * 23,
            "nothing after the last tab but the bar and its edge"
        );

        // An edit puts the dot on that tab only; it stays when another
        // tab is in front and goes when the edit is saved.
        key(&mut app, Key::Tab, CTRL);
        typed(&mut app, "x");
        app.render();
        assert_eq!(colors(&app, 0), (false, false, false));
        assert_eq!(colors(&app, 1), (true, true, true));
        assert_eq!(
            count_color(&app, app.tab_spots()[1].tab, theme.tab_unsaved),
            32
        );
        key(&mut app, Key::Tab, CTRL);
        app.render();
        assert_eq!(colors(&app, 1), (false, false, true));
        assert_eq!(colors(&app, 2), (true, true, false));

        // The cross under the mouse is picked out.
        let (x, y) = app.tab_pixel(1, true).unwrap();
        app.handle(Event::MouseMove { x, y });
        app.render();
        assert!(count_color(&app, spots[0].close, theme.tab_hover) > 100);
        assert_eq!(count_color(&app, spots[1].close, theme.tab_hover), 0);
        assert_eq!(app.pointer(), Pointer::Arrow);

        // A very long name is cut on its tab.
        let long = "a-very-long-file-name-that-goes-on-and-on.txt";
        let app = app_with(&[long]);
        assert_eq!(app.tab_spots()[0].tab.w, (TAB_NAME_MAX as i32 + 6) * 8);
        assert_eq!(app.title(), format!("{long} - minicode"));
    }

    #[test]
    fn more_tabs_than_fit_keep_the_active_one_in_view() {
        let names: Vec<String> = (1..=12).map(|n| format!("file-{n:02}.txt")).collect();
        let names: Vec<&str> = names.iter().map(String::as_str).collect();
        let mut app = app_with(&names);
        let bar = app.layout().tabs;
        let in_view = |app: &App| {
            let tab = app.tab_spots()[app.active].tab;
            tab.x >= bar.x && tab.right() <= bar.right()
        };
        assert!(app.tab_pixel(12, false).is_none(), "640 pixels hold five");
        for n in 1..12 {
            key(&mut app, Key::Tab, CTRL);
            assert_eq!(app.active, n);
            assert!(in_view(&app), "tab {n} going right");
        }
        assert_eq!(
            app.tab_spots()[11].tab.right(),
            bar.right(),
            "moved no further than needed"
        );
        key(&mut app, Key::Tab, CTRL);
        assert_eq!((app.active, app.tab_spots()[0].tab.x), (0, 0));
        for n in (0..12).rev() {
            key(&mut app, Key::Tab, CTRL_SHIFT);
            assert!(in_view(&app), "tab {n} going left");
        }

        // The wheel over the bar moves the row of tabs, not the text.
        app.handle(Event::MouseMove { x: 300, y: 10 });
        app.handle(Event::Wheel {
            dx: 0,
            dy: -1000,
            mods: NONE,
        });
        assert_eq!(app.tab_spots()[11].tab.right(), bar.right());
        assert_eq!(app.editor().top, 0);
        click_tab(&mut app, 12);
        assert_eq!(app.active, 11);
        app.handle(Event::Wheel {
            dx: 0,
            dy: 1000,
            mods: NONE,
        });
        assert_eq!(app.tab_spots()[0].tab.x, 0);
        app.render();

        // Closing tabs, a wider window and a new tab keep things in view.
        app.handle(Event::Wheel {
            dx: 0,
            dy: -1000,
            mods: NONE,
        });
        for _ in 0..8 {
            key(&mut app, Key::Char('w'), CTRL);
            assert!(in_view(&app));
            assert!(app.tab_spots()[0].tab.x <= 0);
        }
        assert_eq!(app.tab_spots()[0].tab.x, 0, "no gap left at the right");
        for name in &names {
            app.add_tab(named(name, ""));
        }
        key(&mut app, Key::Tab, CTRL_SHIFT);
        assert!(in_view(&app));
        app.handle(Event::Resize { w: 3000, h: 424 });
        assert_eq!(app.tab_spots()[0].tab.x, 0);
        app.handle(Event::Resize { w: 300, h: 424 });
        assert!(app.tab_spots()[app.active].tab.right() <= 300);
        key(&mut app, Key::Char('n'), CTRL);
        assert_eq!(app.active, app.tabs.len() - 1);
        assert!(app.tab_spots()[app.active].tab.right() <= 300);
        // Zoomed in, a single tab can be wider than the window.
        for _ in 0..3 {
            key(&mut app, Key::Char('='), CTRL);
            app.render();
        }
        key(&mut app, Key::Tab, CTRL);
        assert_eq!(app.tab_spots()[0].tab.x, 0);
        app.handle(Event::Resize { w: 20, h: 20 });
        app.render();
    }

    // ---- file tree --------------------------------------------------------

    /// An app with one empty unnamed tab and a tree on a fresh folder
    /// holding `names` (a name ending in `/` is a folder).
    fn tree_app(dir: &TestDir, names: &[&str]) -> App {
        crate::tree::tests::make(dir, names);
        let mut app = app("");
        app.set_tree(Tree::new(dir.0.clone()), true);
        app
    }

    fn click_tree(app: &mut App, name: &str) {
        let at = app.tree_pixel(name).expect("the row is in view");
        click_at(app, at, Button::Left);
    }

    /// The tree as text without its first line, the folder's name.
    fn tree_rows(app: &App) -> Vec<String> {
        app.tree_lines()[1..].to_vec()
    }

    #[test]
    fn the_file_tree_takes_its_room_on_the_left_and_ctrl_b_gives_it_back() {
        let dir = TestDir::new("app-tree-layout");
        let mut app = app("hello world");
        let before = app.layout();
        key(&mut app, Key::Char('b'), CTRL);
        assert_eq!(app.layout().text, before.text, "no tree, nothing to show");
        assert_eq!(app.tree_lines(), ["(the file tree is hidden)"]);

        crate::tree::tests::make(&dir, &["a.txt"]);
        app.set_tree(Tree::new(dir.0.clone()), true);
        let lay = app.layout();
        assert_eq!(lay.panel, Rect::new(0, 0, 224, 402));
        assert_eq!(lay.tree_head, Rect::new(0, 0, 224, 24));
        assert_eq!(lay.tree_list, Rect::new(0, 24, 223, 378));
        assert_eq!(lay.tabs, Rect::new(224, 0, 416, 24));
        assert_eq!(lay.gutter, Rect::new(224, 24, 40, 378));
        assert_eq!(lay.text, Rect::new(264, 24, 290, 364));
        assert_eq!(lay.map, Rect::new(554, 24, 72, 378));
        assert_eq!(lay.status, before.status, "the status line keeps its width");
        assert_eq!((app.editor().rows, app.editor().cols), (22, 35));
        assert_eq!(app.tab_spots()[0].tab.x, 224);
        // Clicks in the text still land on the character under them.
        click(&mut app, 1, 7);
        assert_eq!(where_is(&app), (1, 7));
        assert_eq!(app.pointer(), Pointer::Text);
        app.handle(Event::MouseMove { x: 100, y: 100 });
        assert_eq!(app.pointer(), Pointer::Arrow);

        // Hidden, the window is laid out exactly as without a tree.
        key(&mut app, Key::Char('b'), CTRL);
        let hidden = app.layout();
        assert_eq!(hidden.panel.w, 0);
        assert_eq!(
            (hidden.tabs, hidden.gutter, hidden.text, hidden.vbar),
            (before.tabs, before.gutter, before.text, before.vbar)
        );
        assert_eq!(app.editor().cols, 62);
        assert_eq!(app.tree_pixel("a.txt"), None);
        // A click where the tree was goes to the text.
        click_at(&mut app, (100, 30), Button::Left);
        assert_eq!(where_is(&app), (1, 8));
        assert_eq!(app.tabs.len(), 1);
        key(&mut app, Key::Char('b'), CTRL);
        assert_eq!(app.layout().panel.w, 224);

        // It never takes more than half the window, and zooms with the text.
        app.handle(Event::Resize { w: 300, h: 424 });
        assert_eq!(app.layout().panel.w, 150);
        app.handle(Event::Resize { w: 2000, h: 424 });
        key(&mut app, Key::Char('='), CTRL);
        assert_eq!(app.layout().panel.w, 448);
        for (w, h) in [(40, 40), (1, 1), (0, 0)] {
            app.handle(Event::Resize { w, h });
            app.render();
            click_at(&mut app, (0, 0), Button::Left);
        }
    }

    #[test]
    fn clicking_a_folder_in_the_tree_opens_and_closes_it() {
        let dir = TestDir::new("app-tree-folders");
        let mut app = tree_app(&dir, &["src/deep/inner.rs", "src/main.rs", "notes.txt"]);
        assert_eq!(
            app.tree_lines(),
            ["test-app-tree-folders", "  > src", "    notes.txt"]
        );
        click_tree(&mut app, "src");
        click_tree(&mut app, "src/deep");
        let open = [
            "  v src",
            "    v deep",
            "        inner.rs",
            "      main.rs",
            "    notes.txt",
        ];
        assert_eq!(tree_rows(&app), open);
        assert_eq!(app.tabs.len(), 1, "folders are not opened in tabs");
        assert!(app.message.is_empty());

        // A double click is one click: the folder does not open and shut.
        click_tree(&mut app, "src/deep");
        assert_eq!(tree_rows(&app).len(), 4);
        let (x, y) = app.tree_pixel("src/deep").unwrap();
        for clicks in [1, 2] {
            app.handle(Event::MouseDown {
                x,
                y,
                button: Button::Left,
                clicks,
                mods: NONE,
            });
        }
        assert_eq!(tree_rows(&app), open);

        // Closing the outer folder hides the inner one; it comes back closed.
        click_tree(&mut app, "src");
        assert_eq!(tree_rows(&app), ["  > src", "    notes.txt"]);
        click_tree(&mut app, "src");
        assert_eq!(tree_rows(&app)[1], "    > deep");

        // The top of the panel and the room below the rows do nothing,
        // nor do the other mouse buttons.
        let lay = app.layout();
        click_at(&mut app, (50, 10), Button::Left);
        click_at(&mut app, (50, lay.tree_list.bottom() - 5), Button::Left);
        let at = app.tree_pixel("src").unwrap();
        click_at(&mut app, at, Button::Right);
        click_at(&mut app, at, Button::Middle);
        assert_eq!(tree_rows(&app).len(), 4);
        assert_eq!((app.tabs.len(), text(&app)), (1, String::new()));
    }

    #[test]
    fn clicking_a_file_in_the_tree_opens_it_or_goes_to_its_tab() {
        let dir = TestDir::new("app-tree-files");
        let mut app = tree_app(&dir, &["src/main.rs", "src/lib.rs", "notes.txt"]);
        click_tree(&mut app, "src");

        // The empty text the editor started with makes way for the first file.
        click_tree(&mut app, "notes.txt");
        assert_eq!(app.tab_line(), "[notes.txt]");
        assert_eq!(text(&app), "notes.txt");
        click_tree(&mut app, "src/main.rs");
        click_tree(&mut app, "src/lib.rs");
        assert_eq!(app.tab_line(), "notes.txt  main.rs  [lib.rs]");
        assert_eq!(text(&app), "src/lib.rs");
        assert_eq!(
            tree_rows(&app),
            [
                "  v src",
                "      lib.rs   <- the tab in front",
                "      main.rs",
                "    notes.txt"
            ]
        );

        // A file that is open is not opened again: its tab comes to the
        // front as it was left.
        key(&mut app, Key::End, NONE);
        typed(&mut app, " edited");
        click_tree(&mut app, "notes.txt");
        assert_eq!(app.tab_line(), "[notes.txt]  main.rs  lib.rs *");
        click_tree(&mut app, "src/lib.rs");
        assert_eq!(app.tab_line(), "notes.txt  main.rs  [lib.rs *]");
        assert_eq!(text(&app), "src/lib.rs edited");
        assert_eq!(where_is(&app), (1, 18));
        click_tree(&mut app, "src/lib.rs");
        assert_eq!(app.tabs.len(), 3);

        // Also when the tab got the file under another spelling of its path.
        let roundabout = dir.0.join("src/../src/./main.rs");
        let mut app = tree_app(&dir, &[]);
        typed(&mut app, "kept");
        app.add_tab(Editor::new(Document::open(&roundabout).unwrap()));
        click_tree(&mut app, "src");
        click_tree(&mut app, "src/main.rs");
        assert_eq!(app.tab_line(), "untitled *  [main.rs]");
        assert!(tree_rows(&app)[2].ends_with("main.rs   <- the tab in front"));
        // A text that was typed into is not replaced, named or not.
        click_tree(&mut app, "notes.txt");
        key(&mut app, Key::Tab, CTRL);
        click_tree(&mut app, "src/lib.rs");
        assert_eq!(app.tab_line(), "untitled *  main.rs  notes.txt  [lib.rs]");
        assert_eq!(app.tabs[0].doc.text.to_string(), "kept");
    }

    #[test]
    fn what_has_gone_before_the_click_is_reported_and_taken_off_the_tree() {
        use std::os::unix::fs::PermissionsExt;
        let dir = TestDir::new("app-tree-vanish");
        let mut app = tree_app(
            &dir,
            &[
                "old/inside.txt",
                "gone.txt",
                "open.txt",
                "program.bin",
                "secret.txt",
                "stays.txt",
                "turns-into-a-folder",
            ],
        );
        click_tree(&mut app, "open.txt");

        // A file deleted after it was listed: no tab, and above all no new
        // empty file of that name.
        std::fs::remove_file(dir.file("gone.txt")).unwrap();
        click_tree(&mut app, "gone.txt");
        assert_eq!(app.message, "Cannot open gone.txt: it is no longer there");
        assert!(app.alarm);
        assert_eq!(app.tab_line(), "[open.txt]");
        assert_eq!(app.tree_pixel("gone.txt"), None, "the row has gone too");
        assert!(!dir.file("gone.txt").exists());

        // A folder deleted after it was listed.
        std::fs::remove_dir_all(dir.file("old")).unwrap();
        click_tree(&mut app, "old");
        assert_eq!(
            app.message,
            "Cannot open the folder old: it is no longer there"
        );
        assert_eq!(app.tree_pixel("old"), None);

        // A file replaced by a folder of the same name, and files that are
        // there but cannot be edited.
        std::fs::remove_file(dir.file("turns-into-a-folder")).unwrap();
        std::fs::create_dir(dir.file("turns-into-a-folder")).unwrap();
        click_tree(&mut app, "turns-into-a-folder");
        assert_eq!(
            app.message,
            "Cannot open turns-into-a-folder: it is a folder, not a file"
        );
        assert_eq!(tree_rows(&app)[0], "  > turns-into-a-folder");
        std::fs::write(dir.file("program.bin"), b"\x7fELF\0\0").unwrap();
        click_tree(&mut app, "program.bin");
        assert_eq!(
            app.message,
            "Cannot open program.bin: it is a binary file, not text"
        );
        let secret = dir.file("secret.txt");
        std::fs::set_permissions(&secret, std::fs::Permissions::from_mode(0o000)).unwrap();
        click_tree(&mut app, "secret.txt");
        assert_eq!(
            app.message,
            "Cannot open secret.txt: you have no permission to read it"
        );
        assert_eq!(app.tab_line(), "[open.txt]", "none of these got a tab");
        assert_eq!(
            tree_rows(&app),
            [
                "  > turns-into-a-folder",
                "    open.txt   <- the tab in front",
                "    program.bin",
                "    secret.txt",
                "    stays.txt"
            ]
        );

        // A file that has gone from the disk but is open in a tab: the
        // tab still holds the text, so the click goes there.
        click_tree(&mut app, "stays.txt");
        std::fs::remove_file(dir.file("open.txt")).unwrap();
        click_tree(&mut app, "open.txt");
        assert_eq!(app.tab_line(), "[open.txt]  stays.txt");
        assert!(app.message.is_empty());
        assert_eq!(text(&app), "open.txt");
    }

    #[test]
    fn a_folder_that_may_not_be_read_opens_onto_the_reason() {
        use std::os::unix::fs::PermissionsExt;
        let dir = TestDir::new("app-tree-locked");
        let mut app = tree_app(&dir, &["locked/secret.txt", "plain/file.txt"]);
        let locked = dir.file("locked");
        std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o000)).unwrap();
        click_tree(&mut app, "locked");
        assert_eq!(
            app.message,
            "Cannot open the folder locked: you have no permission to read it"
        );
        click_tree(&mut app, "plain");
        assert!(app.message.is_empty());
        assert_eq!(
            tree_rows(&app),
            [
                "  v locked",
                "      (no permission to read)",
                "  v plain",
                "      file.txt"
            ]
        );
        // The reason is drawn in the warning colour, and a click on it
        // does nothing.
        app.render();
        let lay = app.layout();
        let theme = Theme::light();
        let row = |n: i32| Rect::new(0, lay.tree_list.y + n * 16, lay.tree_list.w, 16);
        assert!(count_color(&app, row(1), theme.status_alarm) > 50);
        assert_eq!(count_color(&app, row(0), theme.status_alarm), 0);
        click_at(&mut app, (60, lay.tree_list.y + 24), Button::Left);
        assert_eq!(tree_rows(&app).len(), 4);

        // Hiding and showing the tree reads the folders again.
        std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o755)).unwrap();
        std::fs::write(dir.file("plain/added.txt"), "").unwrap();
        key(&mut app, Key::Char('b'), CTRL);
        key(&mut app, Key::Char('b'), CTRL);
        assert_eq!(
            tree_rows(&app),
            [
                "  v locked",
                "      secret.txt",
                "  v plain",
                "      added.txt",
                "      file.txt"
            ]
        );
    }

    #[test]
    fn a_folder_with_more_entries_than_fit_scrolls() {
        let dir = TestDir::new("app-tree-long");
        let mut names: Vec<String> = (0..300).map(|n| format!("many/file-{n:03}.txt")).collect();
        names.push("last.txt".to_string());
        let names: Vec<&str> = names.iter().map(String::as_str).collect();
        let mut app = tree_app(&dir, &names);
        assert!(app.tree_bar().is_none(), "two rows need no scroll bar");
        click_tree(&mut app, "many");
        let rows = tree_rows(&app);
        assert_eq!(rows.len(), 24, "23 rows fit, and a line says what is below");
        assert_eq!(rows[1], "      file-000.txt");
        assert_eq!(rows[23], "  (279 rows below)");
        assert_eq!(app.tree_pixel("many/file-100.txt"), None, "not in view");

        // The wheel over the tree moves its rows and leaves the text alone.
        let (x, y) = app.tree_pixel("many/file-010.txt").unwrap();
        app.handle(Event::MouseMove { x, y });
        app.handle(Event::Wheel {
            dx: 0,
            dy: -10,
            mods: NONE,
        });
        assert_eq!(
            tree_rows(&app)[..2],
            ["  (30 rows above)", "      file-029.txt"]
        );
        assert_eq!(app.editor().top, 0);
        click_tree(&mut app, "many/file-040.txt");
        assert_eq!(app.tab_line(), "[file-040.txt]");
        app.handle(Event::Wheel {
            dx: 0,
            dy: -1000,
            mods: NONE,
        });
        let rows = tree_rows(&app);
        assert_eq!(rows[0], "  (279 rows above)");
        assert_eq!(rows[23], "    last.txt", "stops at the last row");
        app.handle(Event::Wheel {
            dx: 0,
            dy: 1000,
            mods: NONE,
        });
        assert_eq!(tree_rows(&app)[0], "  v many");

        // The scroll bar: drag the thumb to the bottom and back, click
        // below it for a page.
        app.render();
        let bar = app.tree_bar().expect("302 rows do not fit");
        let theme = Theme::light();
        assert!(count_color(&app, bar, theme.bar_thumb) > 100);
        let x = bar.x + 5;
        app.handle(Event::MouseDown {
            x,
            y: bar.y + 5,
            button: Button::Left,
            clicks: 1,
            mods: NONE,
        });
        app.handle(Event::MouseMove { x, y: 5000 });
        assert_eq!(tree_rows(&app)[23], "    last.txt");
        app.render();
        assert!(count_color(&app, bar, theme.bar_thumb_held) > 100);
        app.handle(Event::MouseMove { x: 400, y: -500 });
        app.handle(Event::MouseUp {
            x: 400,
            y: -500,
            button: Button::Left,
        });
        assert_eq!(tree_rows(&app)[1], "      file-000.txt");
        assert_eq!(app.editor().cursor().head, 0, "the text was not dragged");
        click_at(&mut app, (x, bar.bottom() - 5), Button::Left);
        assert_eq!(
            tree_rows(&app)[..2],
            ["  (23 rows above)", "      file-022.txt"]
        );
        click_at(&mut app, (x, bar.y + 1), Button::Left);
        assert_eq!(tree_rows(&app)[0], "  v many");

        // Shutting the folder while far down brings the rows back into view.
        app.handle(Event::MouseMove { x: 50, y: 100 });
        app.handle(Event::Wheel {
            dx: 0,
            dy: -1000,
            mods: NONE,
        });
        key(&mut app, Key::Char('b'), CTRL);
        std::fs::remove_dir_all(dir.file("many")).unwrap();
        key(&mut app, Key::Char('b'), CTRL);
        assert_eq!(tree_rows(&app), ["    last.txt"]);
        assert!(app.tree_bar().is_none());
        app.render();
    }

    #[test]
    fn a_file_saved_for_the_first_time_appears_in_the_tree() {
        let dir = TestDir::new("app-tree-save");
        let mut app = tree_app(&dir, &["sub/", "a.txt"]);
        click_tree(&mut app, "sub");
        typed(&mut app, "text");
        key(&mut app, Key::Char('s'), CTRL);
        typed(&mut app, dir.file("sub/made.txt").to_str().unwrap());
        key(&mut app, Key::Enter, NONE);
        assert_eq!(app.message, "Saved made.txt (4 bytes)");
        assert_eq!(
            tree_rows(&app),
            [
                "  v sub",
                "      made.txt   <- the tab in front",
                "    a.txt"
            ]
        );
        // So does a file that was named on the command line before it existed.
        app.add_tab(Editor::new(Document::open(&dir.file("later.txt")).unwrap()));
        key(&mut app, Key::Tab, CTRL);
        assert_eq!(app.tree_pixel("later.txt"), None);
        typed(&mut app, "x");
        key(&mut app, Key::Char('s'), CTRL);
        assert_eq!(tree_rows(&app)[3], "    later.txt   <- the tab in front");
    }

    #[test]
    fn the_tree_is_drawn_with_triangles_names_and_the_open_file_picked_out() {
        let dir = TestDir::new("app-tree-picture");
        let mut app = tree_app(&dir, &["shut/x", "wide/inner.txt", "file.txt"]);
        click_tree(&mut app, "wide");
        click_tree(&mut app, "file.txt");
        app.handle(Event::MouseMove { x: 400, y: 200 });
        app.render();
        let lay = app.layout();
        let theme = Theme::light();
        let row = |n: i32| Rect::new(0, lay.tree_list.y + n * 16, lay.tree_list.w, 16);
        // Rows: shut, wide, inner.txt, file.txt.
        let mark = |n: i32| Rect::new(4, row(n).y, 8, 16);
        assert_eq!(count_color(&app, mark(0), theme.tab_fg), 16, "closed");
        assert_eq!(count_color(&app, mark(1), theme.tab_fg), 16, "open");
        assert_eq!(count_color(&app, row(0), theme.tab_fg), 16);
        assert_eq!(
            count_color(&app, row(2), theme.tab_fg),
            0,
            "files have none"
        );
        // The closed one is taller than wide, the open one wider than tall.
        let extent = |app: &App, n: i32| {
            let m = mark(n);
            let on = |x, y| app.canvas.pixel(x, y) == theme.tab_fg;
            let cols = (m.x..m.right()).filter(|&x| (m.y..m.bottom()).any(|y| on(x, y)));
            let rows = (m.y..m.bottom()).filter(|&y| (m.x..m.right()).any(|x| on(x, y)));
            (cols.count(), rows.count())
        };
        assert_eq!(extent(&app, 0), (4, 7));
        assert_eq!(extent(&app, 1), (7, 4));
        // Names: a folder's two cells in, a file inside it two more.
        let ink = |app: &App, r: Rect| count_color(app, r, theme.fg);
        assert!(ink(&app, Rect::new(20, row(0).y, 32, 16)) > 20);
        assert_eq!(ink(&app, Rect::new(4, row(2).y, 32, 16)), 0);
        assert!(ink(&app, Rect::new(36, row(2).y, 72, 16)) > 40);
        // The file in the active tab has its row picked out, no other.
        assert!(count_color(&app, row(3), theme.tree_active) > 2000);
        assert_eq!(count_color(&app, row(2), theme.tree_active), 0);
        assert!(count_color(&app, row(2), theme.tree_bg) > 2000);
        // The folder's name is on top, and a line divides the panel off.
        assert!(ink(&app, lay.tree_head) > 100);
        assert_eq!(
            count_color(&app, Rect::new(223, 0, 1, 402), theme.tab_edge),
            402
        );
        assert_eq!(count_color(&app, lay.text, theme.tree_bg), 0);

        // The row under the mouse is picked out more quietly.
        let (x, y) = app.tree_pixel("shut").unwrap();
        app.handle(Event::MouseMove { x, y });
        app.render();
        assert!(count_color(&app, row(0), theme.tree_hover) > 2000);
        assert_eq!(count_color(&app, row(1), theme.tree_hover), 0);

        // Hidden, nothing of it is left.
        key(&mut app, Key::Char('b'), CTRL);
        app.render();
        let all = Rect::new(0, 0, 640, 424);
        assert_eq!(count_color(&app, all, theme.tree_bg), 0);
        assert_eq!(count_color(&app, all, theme.tree_active), 0);
    }

    // ---- undo and redo ----------------------------------------------------

    /// Types `text` one character at a time, as a keyboard does.
    fn keys(app: &mut App, text: &str) {
        for ch in text.chars() {
            typed(app, &ch.to_string());
        }
    }

    const UNDO: (Key, Mods) = (Key::Char('z'), CTRL);
    const REDO: (Key, Mods) = (Key::Char('y'), CTRL);

    fn press_key(app: &mut App, (k, mods): (Key, Mods)) {
        key(app, k, mods);
    }

    /// Lets `ms` pass with nothing done.
    fn idle(app: &mut App, ms: u64) {
        app.set_time(app.time() + ms);
        app.handle(Event::Tick);
    }

    #[test]
    fn ctrl_z_takes_typing_back_a_run_at_a_time_and_ctrl_y_brings_it_back() {
        let mut app = app("");
        keys(&mut app, "one two");
        key(&mut app, Key::Enter, NONE);
        key(&mut app, Key::Tab, NONE);
        keys(&mut app, "three");
        idle(&mut app, UNDO_PAUSE_MS - 1);
        keys(&mut app, " four");
        idle(&mut app, UNDO_PAUSE_MS);
        keys(&mut app, " five");
        assert_eq!(text(&app), "one two\n\tthree four five");
        let mut seen = Vec::new();
        for _ in 0..4 {
            press_key(&mut app, UNDO);
            seen.push(app.text_lines().join("/"));
        }
        assert_eq!(
            seen,
            ["one two/\tthree four|", "one two/|", "one two|", "|"],
            "the Tab key is typing, Enter is a step of its own, a pause ends one"
        );
        assert!(app.message.is_empty());
        assert_eq!(
            app.title(),
            "untitled - minicode",
            "nothing unsaved is left"
        );
        press_key(&mut app, UNDO);
        assert_eq!(app.message, "Nothing to undo");
        assert!(!app.alarm);

        press_key(&mut app, REDO);
        assert_eq!(text(&app), "one two");
        key(&mut app, Key::Char('z'), CTRL_SHIFT);
        assert_eq!(text(&app), "one two\n");
        for _ in 0..2 {
            press_key(&mut app, REDO);
        }
        assert_eq!(app.text_lines(), ["one two", "\tthree four five|"]);
        assert!(app.message.is_empty());
        press_key(&mut app, REDO);
        assert_eq!(app.message, "Nothing to redo");
        key(&mut app, Key::Char('z'), CTRL_SHIFT);
        assert_eq!(app.message, "Nothing to redo");
        assert_eq!(text(&app), "one two\n\tthree four five");
    }

    #[test]
    fn undo_puts_back_what_was_cut_pasted_and_typed_over() {
        let mut app = app("alpha beta gamma\nsecond line\n");
        // Cut a word, paste it at the end of the line, type over another.
        press(&mut app, 1, 8, 2, NONE);
        release(&mut app);
        assert_eq!(selection(&app), "beta");
        key(&mut app, Key::Char('x'), CTRL);
        key(&mut app, Key::End, NONE);
        key(&mut app, Key::Char('v'), CTRL);
        press(&mut app, 1, 2, 2, NONE);
        release(&mut app);
        keys(&mut app, "A B");
        // A whole line cut with nothing selected, and pasted back lower down.
        key(&mut app, Key::Char('x'), CTRL);
        key(&mut app, Key::Down, NONE);
        key(&mut app, Key::Char('v'), CTRL);
        assert_eq!(text(&app), "second line\nA B  gammabeta\n");
        let mut seen = Vec::new();
        for _ in 0..5 {
            press_key(&mut app, UNDO);
            seen.push(app.text_lines().join("/"));
        }
        assert_eq!(
            seen,
            [
                "second line/|",
                "A B|  gammabeta/second line/",
                "[alpha]  gammabeta/second line/",
                "alpha  gamma|/second line/",
                "alpha [beta] gamma/second line/",
            ]
        );
        assert!(app.status_line().contains("Sel 4"), "selected again");
        assert!(!app.any_unsaved());
        // And forward again to the same text, the cursor after each edit.
        for _ in 0..5 {
            press_key(&mut app, REDO);
        }
        assert_eq!(app.text_lines().join("/"), "second line/A B  gammabeta/|");
    }

    #[test]
    fn every_tab_has_its_own_undo() {
        let mut app = app_with(&["a.txt", "b.txt"]);
        keys(&mut app, "A1 ");
        key(&mut app, Key::Tab, CTRL);
        press_key(&mut app, UNDO);
        assert_eq!(app.message, "Nothing to undo", "nothing was typed here");
        keys(&mut app, "B1 B2 ");
        key(&mut app, Key::Tab, CTRL);
        assert_eq!(text(&app), "A1 a.txt");
        // Leaving the tab ended the step: what is typed now is a new one,
        // though it carries straight on at the same place.
        keys(&mut app, "A2");
        assert_eq!(text(&app), "A1 A2a.txt");
        press_key(&mut app, UNDO);
        assert_eq!(text(&app), "A1 a.txt");
        press_key(&mut app, UNDO);
        press_key(&mut app, UNDO);
        assert_eq!(text(&app), "a.txt");
        assert_eq!(app.tab_line(), "[a.txt]  b.txt *");
        assert_eq!(app.tabs[1].doc.text.to_string(), "B1 B2 b.txt");
        key(&mut app, Key::Tab, CTRL);
        press_key(&mut app, UNDO);
        assert_eq!(text(&app), "b.txt");
        press_key(&mut app, REDO);
        key(&mut app, Key::Tab, CTRL);
        press_key(&mut app, REDO);
        assert_eq!(text(&app), "A1 a.txt", "each redo is its own tab's too");
        assert_eq!(app.tab_line(), "[a.txt *]  b.txt *");
    }

    #[test]
    fn undoing_back_to_the_last_save_clears_the_unsaved_mark() {
        let dir = TestDir::new("app-undo-save");
        let path = dir.file("a.txt");
        std::fs::write(&path, "one").unwrap();
        let mut app = App::new(
            Editor::new(Document::open(&path).unwrap()),
            Box::new(MemoryClipboard::default()),
            640,
            424,
        );
        app.blink = false;
        let theme = Theme::light();
        let dots = |app: &mut App| {
            app.render();
            count_color(app, app.tab_spots()[0].tab, theme.tab_unsaved)
        };
        key(&mut app, Key::End, NONE);
        keys(&mut app, " two");
        assert_eq!((app.tab_line().as_str(), dots(&mut app)), ("[a.txt *]", 32));
        key(&mut app, Key::Char('s'), CTRL);
        assert_eq!(dots(&mut app), 0);
        // Typed straight on after the save, without a pause or a move.
        keys(&mut app, "2 three");
        assert_eq!(text(&app), "one two2 three");
        assert_eq!(dots(&mut app), 32);
        assert_eq!(app.title(), "*a.txt - minicode");

        press_key(&mut app, UNDO);
        assert_eq!(text(&app), "one two", "exactly what was saved");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "one two");
        assert_eq!((app.tab_line().as_str(), dots(&mut app)), ("[a.txt]", 0));
        assert_eq!(app.title(), "a.txt - minicode");
        assert!(app.status_line().starts_with("a.txt  |"));
        // Nothing to lose now: closing and quitting do not ask.
        key(&mut app, Key::Char('q'), CTRL);
        assert!(app.quit);
        app.quit = false;

        // Further back than the save there are unsaved changes again, and
        // forward to it there are none.
        press_key(&mut app, UNDO);
        assert_eq!(text(&app), "one");
        assert_eq!((app.tab_line().as_str(), dots(&mut app)), ("[a.txt *]", 32));
        key(&mut app, Key::Char('q'), CTRL);
        assert!(!app.quit);
        press_key(&mut app, REDO);
        assert_eq!(app.tab_line(), "[a.txt]");
        press_key(&mut app, REDO);
        assert_eq!(app.tab_line(), "[a.txt *]");

        // A save further back moves the mark with it.
        press_key(&mut app, UNDO);
        press_key(&mut app, UNDO);
        key(&mut app, Key::Char('s'), CTRL);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "one");
        press_key(&mut app, REDO);
        assert_eq!(
            app.tab_line(),
            "[a.txt *]",
            "what was saved before is not now"
        );
        press_key(&mut app, UNDO);
        assert_eq!(app.tab_line(), "[a.txt]");
    }

    #[test]
    fn undo_shows_where_it_happened_and_keeps_out_of_the_file_name_prompt() {
        let mut app = app(&long_text());
        key(&mut app, Key::End, CTRL);
        keys(&mut app, "the end");
        app.handle(Event::Wheel {
            dx: 0,
            dy: 1000,
            mods: NONE,
        });
        assert_eq!(app.editor().top, 0);
        press_key(&mut app, UNDO);
        assert_eq!(app.editor().top, 201 - 22, "the view goes to the cursor");
        assert_eq!(app.text_lines().last().unwrap(), "|");
        press_key(&mut app, REDO);

        // While a file name is asked for, the keys belong to the prompt.
        key(&mut app, Key::Char('s'), CTRL);
        keys(&mut app, "name");
        press_key(&mut app, UNDO);
        press_key(&mut app, REDO);
        assert_eq!(app.prompt.as_ref().unwrap().field.text, "name");
        assert!(text(&app).ends_with("the end"));
        key(&mut app, Key::Escape, NONE);
        press_key(&mut app, UNDO);
        assert!(!text(&app).ends_with("the end"));
    }

    // ---- syntax colours -------------------------------------------------------

    /// How many pixels of each of the given colours the character cell at
    /// `line` and `col` of the view has.
    fn cell_colors<const N: usize>(app: &App, line: i32, col: i32, colors: [u32; N]) -> [usize; N] {
        let lay = app.layout();
        let cell = Rect::new(lay.text_x + col * 8, lay.text.y + line * 16, 8, 16);
        colors.map(|color| count_color(app, cell, color))
    }

    /// Whether the character at `line` and `col` of the view is drawn in
    /// `color` and in no part in the plain text colour.
    fn drawn_in(app: &App, line: i32, col: i32, color: u32) -> bool {
        let [wanted, plain] = cell_colors(app, line, col, [color, Theme::light().fg]);
        wanted > 0 && (plain == 0 || color == Theme::light().fg)
    }

    #[test]
    fn text_is_drawn_in_the_colours_of_its_language() {
        let text = "fn f() { 12 } // why\nlet s = \"a\\n\";\n";
        let mut app = app_with(&["a.txt"]);
        app.tabs[0] = named("a.rs", text);
        app.add_tab(named("a.txt", text));
        app.render();
        let theme = Theme::light();
        // fn f() { 12 } // why
        assert!(drawn_in(&app, 0, 1, theme.keyword));
        assert!(drawn_in(&app, 0, 3, theme.function));
        assert!(drawn_in(&app, 0, 4, theme.fg));
        assert!(drawn_in(&app, 0, 9, theme.number));
        assert!(drawn_in(&app, 0, 14, theme.comment));
        assert!(drawn_in(&app, 0, 19, theme.comment));
        // let s = "a\n";
        assert!(drawn_in(&app, 1, 0, theme.keyword));
        assert!(drawn_in(&app, 1, 4, theme.fg));
        assert!(drawn_in(&app, 1, 9, theme.string));
        assert!(drawn_in(&app, 1, 11, theme.escape));
        assert!(drawn_in(&app, 1, 12, theme.string));
        assert!(drawn_in(&app, 1, 13, theme.fg));
        assert!(app.status_line().ends_with("3 lines   UTF-8   LF   Rust"));

        // The same text in a file that is no language: all one colour.
        app.switch_to(1);
        app.render();
        for col in [1, 3, 9, 14] {
            assert!(drawn_in(&app, 0, col, theme.fg), "column {col}");
        }
        assert!(app.status_line().ends_with("3 lines   UTF-8   LF"));
        assert!(!app.has_work());

        // Selected text keeps its colours.
        app.switch_to(0);
        key(&mut app, Key::Char('a'), CTRL);
        app.render();
        assert!(drawn_in(&app, 0, 1, theme.keyword));
        assert!(cell_colors(&app, 0, 1, [theme.selection])[0] > 50);
    }

    #[test]
    fn what_a_language_does_not_allow_is_underlined() {
        let mut app = app_with(&["a.txt"]);
        app.tabs[0] = named("a.json", "\n[yes, 1]\n\"a b\n");
        app.render();
        let theme = Theme::light();
        let underline = |app: &App, line: i32, col: i32| {
            let lay = app.layout();
            let row = Rect::new(lay.text_x + col * 8, lay.text.y + line * 16 + 14, 8, 1);
            count_color(app, row, theme.error)
        };
        assert!(drawn_in(&app, 1, 1, theme.error));
        assert_eq!(underline(&app, 1, 1), 8);
        assert_eq!(underline(&app, 1, 3), 8);
        for col in [0, 4, 5, 6] {
            assert_eq!(underline(&app, 1, col), 0, "column {col}");
        }
        assert!(drawn_in(&app, 1, 6, theme.number));
        // A string that is not closed: the blank in it is underlined too.
        for col in 0..4 {
            assert_eq!(underline(&app, 2, col), 8, "column {col}");
        }
        assert_eq!(underline(&app, 2, 4), 0);
    }

    #[test]
    fn a_jump_far_ahead_of_the_colouring_is_drawn_plain_and_then_in_colour() {
        // A comment of 3.4 MB: more than a frame reads for its colours.
        let mut app = app_with(&["a.txt"]);
        app.tabs[0] = named("long.c", &long_comment(150_000));
        app.render();
        let read = app.colour_read();
        key(&mut app, Key::End, CTRL);
        app.render();
        assert!(app.colour_read() - read < 2_200_000);
        let theme = Theme::light();
        let last = app.editor().rows as i32 - 1;
        // The end of the comment and the code after it, all plain.
        assert!(drawn_in(&app, last - 3, 0, theme.fg));
        assert!(drawn_in(&app, last - 2, 10, theme.fg));
        assert!(app.colours_owed() && app.has_work());
        // The ticks after it read on, and the one that gets there has
        // the window drawn again.
        let mut ticks = 0;
        while app.colours_owed() {
            assert!(!app.needs_redraw());
            app.handle(Event::Tick);
            ticks += 1;
        }
        assert!(ticks < 20 && app.needs_redraw(), "{ticks} ticks");
        app.render();
        assert!(drawn_in(&app, last - 3, 0, theme.comment));
        assert!(drawn_in(&app, last - 2, 0, theme.comment));
        assert!(drawn_in(&app, last - 2, 10, theme.type_name));
        assert!(drawn_in(&app, last - 1, 0, theme.type_name));
    }

    /// A C file: a line of code, a block comment of `lines` lines, code.
    fn long_comment(lines: usize) -> String {
        let mut text = String::from("int before;\n/* opens\n");
        for n in 0..lines {
            text.push_str(&format!("line {n}: \"x\" int // y\n"));
        }
        text.push_str("closes */ int after;\nint last;\n");
        text
    }

    #[test]
    fn a_window_that_opens_in_the_middle_of_a_block_comment_draws_it_as_comment() {
        let mut app = app_with(&["a.txt"]);
        app.tabs[0] = named("long.c", &long_comment(3000));
        // As a session does: the place is put back before anything is drawn.
        let place = Place {
            anchor: (1500, 0),
            head: (1500, 0),
            top: 1490,
            left: 0,
        };
        assert_eq!(app.restore_place(0, &place), Fit::Exact);
        app.render();
        let theme = Theme::light();
        let rows = app.editor().rows as i32;
        for line in 0..rows {
            for col in [0, 5, 11, 15, 19] {
                assert!(drawn_in(&app, line, col, theme.comment), "{line}:{col}");
            }
        }
        // The end of the comment, further down.
        key(&mut app, Key::End, CTRL);
        app.render();
        let last = app.editor().rows as i32 - 1;
        assert!(drawn_in(&app, last - 3, 0, theme.comment));
        assert!(drawn_in(&app, last - 2, 0, theme.comment));
        assert!(drawn_in(&app, last - 2, 10, theme.type_name));
        assert!(drawn_in(&app, last - 1, 0, theme.type_name));
        assert!(drawn_in(&app, last - 1, 4, theme.fg));
    }

    #[test]
    fn opening_and_closing_a_comment_recolours_what_follows() {
        let mut app = app_with(&["a.txt"]);
        app.tabs[0] = named("a.c", "int a;\nint b;\nint c;\n");
        app.render();
        let theme = Theme::light();
        let colours = |app: &mut App| {
            app.render();
            [0, 1, 2].map(|line| {
                let col = if line == 0 { 3 } else { 0 };
                let [comment, type_name] =
                    cell_colors(app, line, col, [theme.comment, theme.type_name]);
                (comment > 0, type_name > 0)
            })
        };
        // "int a;" becomes "/* int a;".
        keys(&mut app, "/* ");
        assert_eq!(colours(&mut app), [(true, false); 3]);
        // Closed on the second line: the third is code again.
        key(&mut app, Key::Down, NONE);
        key(&mut app, Key::End, NONE);
        keys(&mut app, " */");
        assert_eq!(
            colours(&mut app),
            [(true, false), (true, false), (false, true)]
        );
        // Undo takes the closing away, and again the opening.
        press_key(&mut app, UNDO);
        assert_eq!(colours(&mut app), [(true, false); 3]);
        press_key(&mut app, UNDO);
        app.render();
        assert!(drawn_in(&app, 0, 0, theme.type_name));
        assert!(drawn_in(&app, 2, 0, theme.type_name));
        press_key(&mut app, REDO);
        assert_eq!(colours(&mut app), [(true, false); 3]);
    }

    #[test]
    fn a_file_saved_under_another_name_takes_the_colours_of_that_name() {
        let dir = TestDir::new("app-colour-save-as");
        let mut app = app("x = 'a'  # why\n");
        app.render();
        let theme = Theme::light();
        assert!(drawn_in(&app, 0, 5, theme.fg));
        assert!(!app.status_line().contains("Python"));
        ask_save_as(&mut app, dir.file("tool.py").to_str().unwrap());
        key(&mut app, Key::Enter, NONE);
        assert_eq!(app.tab_line(), "[tool.py]");
        app.render();
        assert!(drawn_in(&app, 0, 5, theme.string));
        assert!(drawn_in(&app, 0, 9, theme.comment));
        assert!(drawn_in(&app, 0, 11, theme.comment));
        assert!(app.status_line().ends_with("Python"));
        // And loses them with a name that tells nothing.
        ask_save_as(&mut app, dir.file("tool.txt").to_str().unwrap());
        key(&mut app, Key::Enter, NONE);
        app.render();
        assert!(drawn_in(&app, 0, 5, theme.fg));
    }

    /// The pixels of the minimap of the pane that has the keys, row
    /// after row, without the line down its left edge.
    fn map_pixels(app: &App) -> Vec<u32> {
        let map = app.layout().map;
        (map.y..map.bottom())
            .flat_map(|y| (map.x + 1..map.right()).map(move |x| (x, y)))
            .map(|(x, y)| app.canvas.pixel(x, y))
            .collect()
    }

    #[test]
    fn the_rest_of_a_big_file_is_coloured_tick_by_tick_and_only_the_minimap_is_drawn_again() {
        let text = crate::colour::tests::rust_text(8000);
        let mut app = app_with(&["a.txt"]);
        app.tabs[0] = named("big.rs", &text);
        app.add_tab(named("b.txt", "plain"));
        app.render();
        // The first picture read the lines in view and no more: the
        // minimap shows the rest of the text without its colours.
        assert!(app.colour_read() < 4000, "{}", app.colour_read());
        assert!(app.has_work());
        let first = map_pixels(&app);
        let (mut ticks, mut drawn) = (0, Vec::new());
        while app.has_work() {
            app.handle(Event::Tick);
            ticks += 1;
            if app.needs_redraw() {
                drawn.push(ticks as usize);
                app.render();
            }
            assert!(app.colour_read() < (ticks + 1) * (SLICE_BYTES as u64 + 8000));
        }
        // Work in the background draws nothing that is in view. What is
        // drawn again is the minimap, which shows all of the text: when
        // the text has been read to its end, with the colours of what
        // was out of view, which takes this picture two ticks.
        let slices = text.len() / SLICE_BYTES + 1;
        assert_eq!(drawn, [slices, slices + 1]);
        assert_eq!(ticks as usize, slices + 1);
        // The text is black on white, and so is what the minimap shows
        // of it until its colours are known.
        let greys = |map: &[u32]| {
            let grey =
                |&pixel: &u32| pixel >> 16 == (pixel >> 8) & 0xFF && pixel >> 16 == pixel & 0xFF;
            map.iter().skip(80 * 40).all(grey)
        };
        assert!(greys(&first), "no colours yet below the first rows");
        assert!(first.iter().skip(80 * 40).any(|&pixel| pixel != 0xFFFFFF));
        assert!(!greys(&map_pixels(&app)));
        // Now a jump to the end reads only what it shows.
        let was = app.colour_read();
        key(&mut app, Key::End, CTRL);
        app.render();
        assert!(app.colour_read() - was < 4000);
        assert!(!app.has_work());
        // Typing there leaves a little to do, which the next tick does.
        typed(&mut app, "x");
        app.render();
        assert!(app.has_work());
        app.handle(Event::Tick);
        assert!(!app.has_work());
        assert!(app.colour_read() - was < 12_000);
        // A tab that is not in front keeps its work for later.
        app.switch_to(1);
        assert!(!app.has_work());
    }

    #[test]
    fn a_very_long_line_is_coloured_where_it_is_in_view() {
        let line = "[1, \"two\", true], ".repeat(20_000);
        let mut app = app_with(&["a.txt"]);
        app.tabs[0] = named("long.json", &format!("[{line}0]\n"));
        app.render();
        let theme = Theme::light();
        assert!(drawn_in(&app, 0, 2, theme.number));
        assert!(drawn_in(&app, 0, 6, theme.string));
        assert!(drawn_in(&app, 0, 12, theme.number));
        assert!(
            app.painted.row(0).len() < 200,
            "{}",
            app.painted.row(0).len()
        );
        // Far to the right: column 180,001 is the 1 of the 10,001st group.
        key(&mut app, Key::End, NONE);
        app.editor_mut().scroll_to(0, 180_000);
        app.render();
        assert_eq!(app.editor().left, 180_000);
        assert!(drawn_in(&app, 0, 2, theme.number));
        assert!(drawn_in(&app, 0, 6, theme.string));
        assert!(app.painted.row(0).len() < 200);
    }

    // ---- typing help ------------------------------------------------------------

    #[test]
    fn the_bracket_at_the_cursor_and_its_partner_are_picked_out() {
        let text = "fn f() {\n    g(1);\n}\nfn h() { ]\n";
        let mut app = app_with(&["a.txt"]);
        app.tabs[0] = named("a.rs", text);
        let theme = Theme::light();
        let marked = |app: &App, line: i32, col: i32| {
            cell_colors(app, line, col, [theme.bracket, theme.bracket_alone])
        };
        // The cursor at the start is next to no bracket.
        app.render();
        assert_eq!(app.bracket_line(), "no bracket is picked out");
        assert_eq!(count_color(&app, app.layout().text, theme.bracket), 0);
        // After the `{`: that and the `}` two lines down, and no other.
        key(&mut app, Key::End, NONE);
        app.render();
        assert_eq!(app.bracket_line(), "{ at 1:8 pairs with } at 3:1");
        assert!(marked(&app, 0, 7)[0] > 50 && marked(&app, 2, 0)[0] > 50);
        assert_eq!(marked(&app, 0, 5), [0, 0], "the ) before it");
        assert_eq!(marked(&app, 1, 5), [0, 0], "the ( on the next line");
        // The bracket itself is still drawn, in its own colour.
        assert!(cell_colors(&app, 0, 7, [theme.fg])[0] > 0);
        // One with no partner is picked out differently.
        key(&mut app, Key::End, CTRL);
        key(&mut app, Key::Left, NONE);
        app.render();
        assert_eq!(app.bracket_line(), "] at 4:10 has no partner");
        assert!(marked(&app, 3, 9)[1] > 50);
        assert_eq!(marked(&app, 3, 9)[0], 0);
        // With something selected nothing is.
        key(&mut app, Key::Left, SHIFT);
        app.render();
        assert_eq!(app.bracket_line(), "no bracket is picked out");
        assert_eq!(marked(&app, 3, 9), [0, 0]);
    }

    #[test]
    fn typed_keys_get_help_and_each_is_undone_by_one_ctrl_z() {
        let mut app = app_with(&["a.txt"]);
        app.tabs[0] = named("a.py", "");
        for ch in "def f(x):".chars() {
            typed(&mut app, &ch.to_string());
        }
        key(&mut app, Key::Enter, NONE);
        for ch in "return [x]".chars() {
            typed(&mut app, &ch.to_string());
        }
        assert_eq!(text(&app), "def f(x):\n    return [x]");
        // Ctrl+/ with the cursor on the line, and again.
        key(&mut app, Key::Char('/'), CTRL);
        assert_eq!(text(&app), "def f(x):\n    # return [x]");
        key(&mut app, Key::Char('z'), CTRL);
        assert_eq!(text(&app), "def f(x):\n    return [x]");
        key(&mut app, Key::Char('y'), CTRL);
        key(&mut app, Key::Char('/'), CTRL);
        assert_eq!(text(&app), "def f(x):\n    return [x]");
        // The typed line, then the line break with its indentation.
        key(&mut app, Key::Char('z'), CTRL);
        key(&mut app, Key::Char('z'), CTRL);
        key(&mut app, Key::Char('z'), CTRL);
        assert_eq!(text(&app), "def f(x):\n    ");
        key(&mut app, Key::Char('z'), CTRL);
        assert_eq!(text(&app), "def f(x):");
        key(&mut app, Key::Char('z'), CTRL);
        assert_eq!(text(&app), "");

        // Tab and Backspace go by the level, Shift+Tab takes one off the
        // line, and a quote typed over a selection goes around it.
        typed(&mut app, "if x:");
        key(&mut app, Key::Enter, NONE);
        key(&mut app, Key::Tab, NONE);
        assert_eq!(text(&app), "if x:\n        ");
        key(&mut app, Key::Backspace, NONE);
        assert_eq!(text(&app), "if x:\n    ");
        typed(&mut app, "y");
        key(&mut app, Key::Tab, SHIFT);
        assert_eq!(text(&app), "if x:\ny");
        key(&mut app, Key::Left, SHIFT);
        typed(&mut app, "\"");
        assert_eq!(text(&app), "if x:\n\"y\"");
        assert_eq!(selection(&app), "y");
        key(&mut app, Key::Char('z'), CTRL);
        key(&mut app, Key::Char('z'), CTRL);
        assert_eq!(text(&app), "if x:\n    y");
        key(&mut app, Key::Char('a'), CTRL);
        key(&mut app, Key::Delete, NONE);

        // Pasted text is put in as it is.
        app.clipboard.set("f(");
        key(&mut app, Key::Char('v'), CTRL);
        assert_eq!(text(&app), "f(");

        // Plain text has no comments, and says so.
        app.add_tab(named("notes.txt", "some text"));
        app.switch_to(1);
        key(&mut app, Key::Char('/'), CTRL);
        assert_eq!(text(&app), "some text");
        assert!(
            app.status_line().contains("no comments"),
            "{}",
            app.status_line()
        );
    }

    // ---- themes -----------------------------------------------------------------

    /// The colour of a pixel of the text area that has no text on it,
    /// and of one of the status line.
    fn grounds(app: &App) -> (u32, u32) {
        let lay = app.layout();
        let text = app
            .canvas
            .pixel(lay.text.right() - 30, lay.text.bottom() - 30);
        let status = app.canvas.pixel(lay.status.x + 2, lay.status.bottom() - 2);
        (text, status)
    }

    #[test]
    fn ctrl_t_switches_between_the_light_and_the_dark_theme() {
        let mut app = app_with(&["a.txt"]);
        app.tabs[0] = named("a.rs", "fn f() { 12 } // why\n");
        let (light, dark) = (Theme::light(), Theme::dark());
        app.render();
        assert_eq!(grounds(&app), (light.bg, light.status_bg));
        assert!(drawn_in(&app, 0, 1, light.keyword));
        assert_eq!(app.theme_line(), "Light theme, built in");

        key(&mut app, Key::Char('t'), CTRL);
        assert!(app.needs_redraw());
        app.render();
        assert_eq!(grounds(&app), (dark.bg, dark.status_bg));
        let [keyword, old] = cell_colors(&app, 0, 1, [dark.keyword, light.keyword]);
        assert!(keyword > 0 && old == 0);
        assert!(cell_colors(&app, 0, 14, [dark.comment])[0] > 0);
        assert!(
            app.status_line()
                .starts_with("a.rs   Dark theme, built in  |")
        );
        assert!(!app.alarmed());
        // No part of the window is left in a colour of the light theme.
        // (Its white is the dark theme's cursor.)
        let whole = Rect::new(0, 0, 640, 424);
        let of_light = [
            light.gutter_bg,
            light.tab_bar,
            light.current_line,
            light.status_edge,
            light.bar_track,
            light.fg,
        ];
        for colour in of_light {
            assert_eq!(count_color(&app, whole, colour), 0, "#{colour:06X}");
        }
        assert_eq!(count_color(&app, whole, light.bg), 2 * 16, "the cursor");

        key(&mut app, Key::Char('t'), CTRL);
        app.render();
        assert_eq!(grounds(&app), (light.bg, light.status_bg));
        assert_eq!(app.theme_line(), "Light theme, built in");
        // The text and what can be undone are as they were.
        assert_eq!(text(&app), "fn f() { 12 } // why\n");
        assert!(!app.editor().doc.modified);
    }

    #[test]
    fn the_theme_file_is_read_at_the_start_and_again_at_every_switch() {
        let dir = TestDir::new("app-themes");
        let (themes, settings) = (dir.file("themes"), dir.file("state/settings"));
        std::fs::write(&themes, "[dark]\nbackground = #102030\n").unwrap();
        let mut app = app("some text\n");
        let source = app.set_themes(Some(themes.clone()), Which::Light, Some(settings.clone()));
        assert_eq!(*source, Source::File(themes.clone()));
        app.render();
        assert_eq!(grounds(&app).0, Theme::light().bg);
        assert!(!settings.exists(), "nothing was chosen yet");

        key(&mut app, Key::Char('t'), CTRL);
        app.render();
        assert_eq!(grounds(&app), (0x102030, Theme::dark().status_bg));
        assert_eq!(
            app.theme_line(),
            format!("Dark theme, from {}", themes.display())
        );
        // The choice is kept at once, not when the window closes.
        assert_eq!(
            Settings::load(&settings),
            Ok(Settings {
                theme: Which::Dark,
                ..Settings::default()
            })
        );

        // The file is changed while the window is open: the next switch,
        // and the one back, read it again.
        std::fs::write(
            &themes,
            "[dark]\nbackground = #203040\n[light]\nbackground = #FFFFF0\n",
        )
        .unwrap();
        app.render();
        assert_eq!(grounds(&app).0, 0x102030, "not before a switch");
        key(&mut app, Key::Char('t'), CTRL);
        app.render();
        assert_eq!(grounds(&app).0, 0xFFFFF0);
        assert_eq!(Settings::load(&settings), Ok(Settings::default()));
        key(&mut app, Key::Char('t'), CTRL);
        app.render();
        assert_eq!(grounds(&app).0, 0x203040);
    }

    #[test]
    fn a_theme_file_with_a_wrong_line_gives_way_to_the_built_in_themes() {
        let dir = TestDir::new("app-bad-theme");
        let themes = dir.file("themes");
        std::fs::write(&themes, "[dark]\nbackground = #102030\ncomment = gren\n").unwrap();
        let mut app = app("some text\n");
        let source = app.set_themes(Some(themes.clone()), Which::Dark, None);
        let trouble = source.trouble().expect("the file is wrong");
        assert_eq!(
            trouble,
            "Theme file line 3: \"gren\" is not a colour (write it as #RRGGBB)"
        );
        app.render();
        assert_eq!(
            grounds(&app).0,
            Theme::dark().bg,
            "not the file's background"
        );

        // Every switch says so again, as a warning.
        key(&mut app, Key::Char('t'), CTRL);
        app.render();
        assert_eq!(grounds(&app).0, Theme::light().bg);
        assert!(app.alarmed());
        assert_eq!(
            app.status_line().split("  |  ").next().unwrap(),
            "untitled   Light theme, built in. Theme file line 3: \"gren\" is not a colour \
             (write it as #RRGGBB)"
        );
        // Once the line is put right, the next switch takes the file.
        std::fs::write(&themes, "[dark]\nbackground = #102030\ncomment = #88AA88\n").unwrap();
        key(&mut app, Key::Char('t'), CTRL);
        app.render();
        assert_eq!(grounds(&app).0, 0x102030);
        assert!(!app.alarmed());

        // A file that has gone is no trouble: the built-in themes, and
        // the note says where a file would be.
        std::fs::remove_file(&themes).unwrap();
        key(&mut app, Key::Char('t'), CTRL);
        key(&mut app, Key::Char('t'), CTRL);
        app.render();
        assert_eq!(grounds(&app).0, Theme::dark().bg);
        assert!(!app.alarmed());
        assert_eq!(
            app.theme_line(),
            format!("Dark theme, built in (there is no {})", themes.display())
        );
    }

    #[test]
    fn a_choice_of_theme_that_cannot_be_kept_is_reported() {
        let dir = TestDir::new("app-theme-kept");
        // A file where the folder of the settings would have to be.
        std::fs::write(dir.file("state"), "in the way").unwrap();
        let mut app = app("some text\n");
        app.set_themes(None, Which::Light, Some(dir.file("state/settings")));
        key(&mut app, Key::Char('t'), CTRL);
        app.render();
        assert_eq!(grounds(&app).0, Theme::dark().bg, "switched all the same");
        assert!(app.alarmed());
        let status = app.status_line();
        assert!(
            status.contains("Dark theme, built in. It will not be remembered: "),
            "{status}"
        );
    }

    // ---- the find bar -----------------------------------------------------

    const FIND: (Key, Mods) = (Key::Char('f'), CTRL);
    const ALT: Mods = Mods {
        ctrl: false,
        shift: false,
        alt: true,
    };

    const TOTALS: &str = "let total = 0;\nfor n in list {\n    total += n; // Total so far\n}\n\
                          print(total, subtotal);\n";

    /// Where the find bar's hits are, each as line and column from 1.
    fn hits(app: &App) -> Vec<(usize, usize)> {
        let ed = app.editor();
        let place = |&hit: &usize| {
            let (line, col) = ed.line_col(hit);
            (line + 1, col + 1)
        };
        ed.found.hits().iter().map(place).collect()
    }

    /// What the bar says about its hits.
    fn count(app: &mut App) -> String {
        app.find_count().0
    }

    /// Where what is selected starts, as line and column from 1.
    fn selected_at(app: &App) -> (usize, usize) {
        let (line, col) = app.editor().line_col(app.editor().cursor().start());
        (line + 1, col + 1)
    }

    /// How many character cells of the text area hold pixels of `color`.
    fn cells_of(app: &App, color: u32) -> usize {
        let ed = app.editor();
        let cells =
            (0..ed.rows as i32).flat_map(|line| (0..ed.cols as i32).map(move |c| (line, c)));
        cells
            .filter(|&(line, col)| cell_colors(app, line, col, [color])[0] > 0)
            .count()
    }

    fn find_query_of(app: &App) -> String {
        app.find.field.text.clone()
    }

    #[test]
    fn ctrl_f_opens_a_bar_that_marks_every_hit_and_goes_to_the_first_from_the_cursor() {
        let mut app = app(TOTALS);
        click(&mut app, 2, 1);
        assert_eq!((app.layout().find.h, app.editor().rows), (0, 22));
        press_key(&mut app, FIND);
        // The bar takes its height off the bottom of the text.
        let lay = app.layout();
        assert_eq!(lay.find, Rect::new(0, 378, 640, 24));
        assert_eq!((lay.hbar.bottom(), lay.gutter.bottom()), (378, 378));
        assert_eq!(app.editor().rows, 21);
        assert_eq!(
            app.find_line(),
            "Find \"\": nothing asked for  |  match case off, whole word off, regex off  |  \
             0 marked in view  |  keys go to the bar"
        );

        // What is typed goes into the bar, not into the text.
        keys(&mut app, "total");
        assert_eq!(text(&app), TOTALS);
        assert_eq!(hits(&app), [(1, 5), (3, 5), (3, 20), (5, 7), (5, 17)]);
        // The first hit from where the cursor was is selected.
        assert_eq!(
            (selected_at(&app), selection(&app).as_str()),
            ((3, 5), "total")
        );
        assert_eq!(
            app.find_line(),
            "Find \"total\": 2 of 5  |  match case off, whole word off, regex off  |  \
             5 marked in view  |  keys go to the bar"
        );
        assert!(!app.has_work());

        // Every hit is marked, and the one the cursor is at differently.
        app.render();
        let theme = Theme::light();
        assert_eq!(cells_of(&app, theme.find_hit), 4 * 5);
        assert_eq!(cells_of(&app, theme.find_current), 5);
        assert_eq!(cells_of(&app, theme.find_current_edge), 5);
        assert!(cell_colors(&app, 0, 4, [theme.find_hit])[0] > 80);
        assert_eq!(cell_colors(&app, 0, 3, [theme.find_hit])[0], 0);
        assert_eq!(cell_colors(&app, 0, 9, [theme.find_hit])[0], 0);
        assert!(cell_colors(&app, 2, 4, [theme.find_current])[0] > 60);
        assert!(cell_colors(&app, 2, 19, [theme.find_hit])[0] > 80, "Total");
        assert!(
            cell_colors(&app, 4, 16, [theme.find_hit])[0] > 80,
            "subtotal"
        );
        // The text is still in its colour on the marks.
        assert!(cell_colors(&app, 0, 4, [theme.fg])[0] > 0);
        // The only cursor on show is the one in the bar.
        assert_eq!(count_color(&app, lay.text, theme.caret), 0);
        assert_eq!(count_color(&app, lay.find, theme.caret), 2 * 16);
    }

    #[test]
    fn enter_and_shift_enter_step_through_the_hits_and_round_the_ends() {
        let mut app = app(TOTALS);
        press_key(&mut app, FIND);
        keys(&mut app, "total");
        let mut seen = vec![(selected_at(&app), count(&mut app))];
        for (step, mods) in [
            (Key::Enter, NONE),
            (Key::Enter, NONE),
            (Key::Enter, NONE),
            (Key::Enter, NONE),
            (Key::Enter, NONE),
            (Key::Enter, SHIFT),
            (Key::Enter, SHIFT),
            (Key::F(3), NONE),
            (Key::F(3), SHIFT),
        ] {
            key(&mut app, step, mods);
            seen.push((selected_at(&app), count(&mut app)));
            assert_eq!(selection(&app).to_lowercase(), "total");
        }
        let expected = [
            ((1, 5), "1 of 5"),
            ((3, 5), "2 of 5"),
            ((3, 20), "3 of 5"),
            ((5, 7), "4 of 5"),
            ((5, 17), "5 of 5"),
            // Past the last hit, the first again; and back before it.
            ((1, 5), "1 of 5"),
            ((5, 17), "5 of 5"),
            ((5, 7), "4 of 5"),
            ((5, 17), "5 of 5"),
            ((5, 7), "4 of 5"),
        ];
        let seen: Vec<((usize, usize), &str)> = seen
            .iter()
            .map(|(at, count)| (*at, count.as_str()))
            .collect();
        assert_eq!(seen, expected);
        assert_eq!(text(&app), TOTALS);

        // From a cursor that is at no hit: the next one after it, or the
        // last one before it.
        click(&mut app, 3, 12);
        assert_eq!(count(&mut app), "5 results");
        key(&mut app, Key::F(3), NONE);
        assert_eq!(
            (selected_at(&app), count(&mut app).as_str()),
            ((3, 20), "3 of 5")
        );
        click(&mut app, 3, 12);
        key(&mut app, Key::F(3), SHIFT);
        assert_eq!(
            (selected_at(&app), count(&mut app).as_str()),
            ((3, 5), "2 of 5")
        );
    }

    #[test]
    fn a_hit_out_of_view_is_brought_to_the_middle_of_it() {
        let mut lines: Vec<String> = (1..=300).map(|n| format!("line {n}")).collect();
        lines[149] = format!("{}here it is", " ".repeat(200));
        lines[155] = "and here".to_string();
        let mut app = app(&lines.join("\n"));
        press_key(&mut app, FIND);
        keys(&mut app, "here");
        // Line 150 with ten lines above it, and far enough to the right
        // to show the hit with the four columns kept clear beside it.
        let ed = app.editor();
        assert_eq!((selected_at(&app), ed.top + 1), ((150, 201), 140));
        assert_eq!(ed.left, 204 + 4 + 1 - ed.cols);
        // The next one is in view already: nothing moves up or down, and
        // the view goes back to the start of the lines.
        key(&mut app, Key::Enter, NONE);
        let ed = app.editor();
        assert_eq!((selected_at(&app), ed.top + 1, ed.left), ((156, 5), 140, 0));
        // Round to the first again, which is still in view.
        key(&mut app, Key::Enter, NONE);
        assert_eq!((selected_at(&app), app.editor().top + 1), ((150, 201), 140));
        app.render();
        let (x, _) = app.cell_to_pixel(150, 201).expect("the hit is in view");
        assert!(x < app.layout().text.right());
    }

    #[test]
    fn match_case_and_whole_word_are_switched_by_key_and_by_click() {
        let mut app = app(TOTALS);
        press_key(&mut app, FIND);
        keys(&mut app, "total");
        key(&mut app, Key::Enter, NONE);
        key(&mut app, Key::Enter, NONE);
        key(&mut app, Key::Enter, NONE);
        assert_eq!(
            (selected_at(&app), count(&mut app).as_str()),
            ((5, 7), "4 of 5")
        );

        // Alt+C: `Total` is no hit any more. The hit the cursor is at
        // still is one, and stays.
        key(&mut app, Key::Char('c'), ALT);
        assert_eq!(hits(&app), [(1, 5), (3, 5), (5, 7), (5, 17)]);
        assert_eq!(
            (selected_at(&app), count(&mut app).as_str()),
            ((5, 7), "3 of 4")
        );
        // A click on "Whole word": not the one in `subtotal`.
        let (x, y) = app.find_pixel("word").unwrap();
        click_at(&mut app, (x, y), Button::Left);
        assert_eq!(hits(&app), [(1, 5), (3, 5), (5, 7)]);
        assert_eq!(
            (selected_at(&app), count(&mut app).as_str()),
            ((5, 7), "3 of 3")
        );
        assert_eq!(
            app.find_line(),
            "Find \"total\": 3 of 3  |  match case on, whole word on, regex off  |  \
             3 marked in view  |  keys go to the bar"
        );
        // Both are drawn as switched on, and neither when they are off.
        app.render();
        let theme = Theme::light();
        let lay = app.layout();
        let spots = app.find_spots(&lay);
        assert!(count_color(&app, spots.case, theme.find_on) > 500);
        assert!(count_color(&app, spots.word, theme.find_on) > 500);
        let (x, y) = app.find_pixel("case").unwrap();
        click_at(&mut app, (x, y), Button::Left);
        key(&mut app, Key::Char('w'), ALT);
        app.render();
        assert_eq!(count_color(&app, lay.find, theme.find_on), 0);
        assert_eq!(hits(&app).len(), 5);

        // When the hit the cursor is at stops being one, the next one is
        // gone to: here, round to the first.
        key(&mut app, Key::Enter, NONE);
        assert_eq!(
            (selected_at(&app), count(&mut app).as_str()),
            ((5, 17), "5 of 5")
        );
        key(&mut app, Key::Char('w'), ALT);
        assert_eq!(
            (selected_at(&app), count(&mut app).as_str()),
            ((1, 5), "1 of 4")
        );
        assert_eq!(hits(&app), [(1, 5), (3, 5), (3, 20), (5, 7)]);
        // The options are not typed into the bar or the text.
        assert_eq!(
            (find_query_of(&app).as_str(), text(&app).as_str()),
            ("total", TOTALS)
        );
    }

    #[test]
    fn text_that_is_not_there_gives_no_results_and_moves_nothing() {
        let mut app = app(TOTALS);
        click(&mut app, 4, 1);
        press_key(&mut app, FIND);
        keys(&mut app, "tot");
        assert_eq!(
            (selected_at(&app), count(&mut app).as_str()),
            ((5, 7), "4 of 5")
        );
        keys(&mut app, "em");
        assert_eq!(count(&mut app), "No results");
        assert!(app.find_count().1, "said as a warning");
        assert_eq!(
            app.find_line(),
            "Find \"totem\": No results  |  match case off, whole word off, regex off  |  \
             0 marked in view  |  keys go to the bar"
        );
        // What was selected stays selected, and the view where it was.
        assert_eq!(
            (selected_at(&app), selection(&app).as_str()),
            ((5, 7), "tot")
        );
        app.render();
        let theme = Theme::light();
        let lay = app.layout();
        assert_eq!(cells_of(&app, theme.find_hit), 0);
        assert_eq!(cells_of(&app, theme.find_current), 0);
        assert!(count_color(&app, lay.find, theme.status_alarm) > 50);
        // Enter finds nothing to go to either.
        key(&mut app, Key::Enter, NONE);
        key(&mut app, Key::Enter, SHIFT);
        assert_eq!(
            (selected_at(&app), count(&mut app).as_str()),
            ((5, 7), "No results")
        );
        assert_eq!(text(&app), TOTALS);

        // Taken back to text that is there, the hits are there again.
        key(&mut app, Key::Backspace, NONE);
        key(&mut app, Key::Backspace, NONE);
        assert_eq!(count(&mut app), "4 of 5");
        app.render();
        assert_eq!(count_color(&app, lay.find, theme.status_alarm), 0);
        // An empty bar asks for nothing and says nothing.
        key(&mut app, Key::Char('a'), CTRL);
        key(&mut app, Key::Delete, NONE);
        assert_eq!(
            (find_query_of(&app).as_str(), count(&mut app).as_str()),
            ("", "")
        );
        app.render();
        assert_eq!(
            cells_of(&app, theme.find_hit) + cells_of(&app, theme.find_current),
            0
        );
    }

    #[test]
    fn esc_closes_the_bar_which_remembers_what_it_asked_for() {
        let mut app = app(TOTALS);
        press_key(&mut app, FIND);
        keys(&mut app, "total");
        key(&mut app, Key::Char('c'), ALT);
        key(&mut app, Key::Escape, NONE);
        // The bar and the marks are gone; the hit stays selected.
        assert_eq!((app.layout().find.h, app.editor().rows), (0, 22));
        assert_eq!(app.find_line(), "the find bar is closed");
        assert_eq!(
            (selected_at(&app), selection(&app).as_str()),
            ((1, 5), "total")
        );
        app.render();
        let theme = Theme::light();
        assert_eq!(
            cells_of(&app, theme.find_hit) + cells_of(&app, theme.find_current),
            0
        );
        assert!(app.editor().found.hits().is_empty() && !app.has_work());
        // A second Esc is the one that drops the selection.
        key(&mut app, Key::Escape, NONE);
        assert_eq!(selection(&app), "");
        // The keys are the text's again.
        keys(&mut app, "s");
        assert!(text(&app).starts_with("let totals = 0;"));
        press_key(&mut app, UNDO);

        // Opened again, the bar has the same text and options, and the
        // text is picked out: typing takes its place.
        press_key(&mut app, FIND);
        assert_eq!(
            app.find_line(),
            "Find \"total\": 4 results  |  match case on, whole word off, regex off  |  \
             4 marked in view  |  keys go to the bar"
        );
        app.render();
        assert!(count_color(&app, app.layout().find, theme.selection) > 5 * 8 * 10);
        keys(&mut app, "n");
        assert_eq!(find_query_of(&app), "n");
        // F3 opens a closed bar too, and goes on from the cursor, which
        // stays in the text.
        key(&mut app, Key::Escape, NONE);
        key(&mut app, Key::Escape, NONE);
        key(&mut app, Key::F(3), NONE);
        assert_eq!(
            app.find_line(),
            "Find \"n\": 2 of 4  |  match case on, whole word off, regex off  |  \
             4 marked in view  |  keys go to the text"
        );
    }

    #[test]
    fn what_is_selected_is_what_ctrl_f_asks_for() {
        let mut app = app(TOTALS);
        press(&mut app, 3, 6, 2, NONE);
        release(&mut app);
        assert_eq!(selection(&app), "total");
        press_key(&mut app, FIND);
        assert_eq!(
            app.find_line(),
            "Find \"total\": 2 of 5  |  match case off, whole word off, regex off  |  \
             5 marked in view  |  keys go to the bar"
        );
        // More than a line is not asked for: the bar keeps what it had.
        click(&mut app, 1, 1);
        key(&mut app, Key::Down, SHIFT);
        press_key(&mut app, FIND);
        assert_eq!(find_query_of(&app), "total");
        assert_eq!(selection(&app), "let total = 0;\n");
        // Nor is the hit the cursor is at, which is only selected
        // because it was gone to: `Total`, found without regard to case.
        key(&mut app, Key::Enter, NONE);
        key(&mut app, Key::Enter, NONE);
        assert_eq!(selection(&app), "Total");
        let at = app.cell_to_pixel(1, 1).unwrap();
        click_at(&mut app, at, Button::Right);
        press_key(&mut app, FIND);
        assert_eq!(find_query_of(&app), "total");
        assert_eq!(count(&mut app), "3 of 5");
    }

    #[test]
    fn the_text_can_be_edited_while_the_bar_is_open_and_the_hits_follow() {
        let mut app = app(TOTALS);
        press_key(&mut app, FIND);
        keys(&mut app, "total");
        // A click in the text takes the keys there; the bar stays.
        click(&mut app, 4, 2);
        assert_eq!(
            app.find_line(),
            "Find \"total\": 5 results  |  match case off, whole word off, regex off  |  \
             5 marked in view  |  keys go to the text"
        );
        app.render();
        let theme = Theme::light();
        let lay = app.layout();
        assert_eq!(count_color(&app, lay.find, theme.caret), 0);
        assert_eq!(count_color(&app, lay.text, theme.caret), 2 * 16);
        assert_eq!(cells_of(&app, theme.find_hit), 5 * 5);

        keys(&mut app, " // totals");
        assert_eq!(count(&mut app), "6 results");
        assert_eq!(
            hits(&app),
            [(1, 5), (3, 5), (3, 20), (4, 6), (5, 7), (5, 17)]
        );
        app.render();
        assert_eq!(cells_of(&app, theme.find_hit), 6 * 5);
        // A hit that is typed into is one no longer.
        click(&mut app, 1, 7);
        keys(&mut app, "-");
        assert_eq!(hits(&app), [(3, 5), (3, 20), (4, 6), (5, 7), (5, 17)]);
        press_key(&mut app, UNDO);
        press_key(&mut app, UNDO);
        assert_eq!(
            (text(&app).as_str(), count(&mut app).as_str()),
            (TOTALS, "5 results")
        );
        // F3 steps from the text, where Enter is a line break.
        key(&mut app, Key::F(3), NONE);
        assert_eq!(
            (selected_at(&app), count(&mut app).as_str()),
            ((5, 7), "4 of 5")
        );
        // What is typed over a hit takes its place.
        keys(&mut app, "sum");
        assert_eq!(count(&mut app), "4 results");
        assert!(text(&app).ends_with("print(sum, subtotal);\n"));

        // A click in the bar gives it the keys back, with the caret
        // where the click was: between `to` and `tal`.
        let spots = app.find_spots(&lay);
        click_at(
            &mut app,
            (spots.field.x + 4 + 2 * 8 + 3, spots.field.y + 5),
            Button::Left,
        );
        keys(&mut app, "-");
        assert_eq!(find_query_of(&app), "to-tal");
        assert!(text(&app).ends_with("print(sum, subtotal);\n"));
        assert_eq!(
            app.find_line(),
            "Find \"to-tal\": No results  |  match case off, whole word off, regex off  |  \
             0 marked in view  |  keys go to the bar"
        );
    }

    #[test]
    fn the_bar_is_typed_into_like_a_line_and_keeps_other_keys_from_the_text() {
        let mut app = app(TOTALS);
        press_key(&mut app, FIND);
        keys(&mut app, "abc");
        key(&mut app, Key::Left, NONE);
        key(&mut app, Key::Backspace, NONE);
        assert_eq!(find_query_of(&app), "ac");
        key(&mut app, Key::Home, NONE);
        key(&mut app, Key::Delete, NONE);
        key(&mut app, Key::End, NONE);
        keys(&mut app, "d");
        assert_eq!(find_query_of(&app), "cd");
        // Ctrl+A picks out all of it, and typing or a paste replaces it;
        // of a paste, the first line.
        key(&mut app, Key::Char('a'), CTRL);
        keys(&mut app, "x");
        assert_eq!(find_query_of(&app), "x");
        app.clipboard.set("to\ttal\nmore");
        key(&mut app, Key::Char('v'), CTRL);
        assert_eq!(find_query_of(&app), "xtotal");
        // An arrow key leaves all of it for one of its ends.
        key(&mut app, Key::Char('a'), CTRL);
        key(&mut app, Key::Left, NONE);
        key(&mut app, Key::Delete, NONE);
        // (The cursor went to the first `a` when that was typed.)
        assert_eq!(find_query_of(&app), "total");
        assert_eq!(
            (selected_at(&app), count(&mut app).as_str()),
            ((3, 5), "2 of 5")
        );

        // Keys that edit the text or move its cursor do nothing here.
        let before = app.editor().cursor();
        for (k, mods) in [
            (Key::Up, NONE),
            (Key::Down, SHIFT),
            (Key::PageDown, NONE),
            (Key::Tab, NONE),
            (Key::Char('z'), CTRL),
            (Key::Char('x'), CTRL),
            (Key::Char('/'), CTRL),
            (Key::End, CTRL),
        ] {
            key(&mut app, k, mods);
        }
        assert_eq!(
            (text(&app).as_str(), app.editor().cursor()),
            (TOTALS, before)
        );
        assert_eq!(find_query_of(&app), "total");
        // Keys that work on the window still do.
        key(&mut app, Key::Char('t'), CTRL);
        assert!(app.theme_line().starts_with("Dark theme"));
        key(&mut app, Key::Char('n'), CTRL);
        assert_eq!(app.tabs.len(), 2);
    }

    #[test]
    fn the_bar_searches_the_tab_in_front() {
        let mut app = app_with(&["a.txt", "b.txt"]);
        app.tabs[0] = named("a.txt", "one two one\n");
        app.tabs[1] = named("b.txt", "two; two\ntwo\n");
        press_key(&mut app, FIND);
        keys(&mut app, "two");
        assert_eq!(count(&mut app), "1 of 1");
        // The other tab has its own hits, and its cursor is where it was.
        key(&mut app, Key::Tab, CTRL);
        assert_eq!(app.active, 1);
        assert_eq!(
            app.find_line(),
            "Find \"two\": 3 results  |  match case off, whole word off, regex off  |  \
             3 marked in view  |  keys go to the bar"
        );
        assert!(app.tabs[0].found.hits().is_empty());
        key(&mut app, Key::Enter, NONE);
        key(&mut app, Key::Enter, NONE);
        assert_eq!(
            (selected_at(&app), count(&mut app).as_str()),
            ((1, 6), "2 of 3")
        );
        // Back in the first, the hit that was gone to is still selected.
        click_tab(&mut app, 1);
        assert_eq!(
            (selected_at(&app), count(&mut app).as_str()),
            ((1, 5), "1 of 1")
        );
        app.render();
        assert_eq!(cells_of(&app, Theme::light().find_current), 3);
        // A tab that is closed leaves the bar to the one that follows.
        key(&mut app, Key::Char('w'), CTRL);
        assert_eq!((app.tabs.len(), count(&mut app).as_str()), (1, "2 of 3"));
    }

    #[test]
    fn a_long_text_is_searched_a_slice_at_a_time() {
        let mut lines: Vec<String> = (1..=150_000)
            .map(|n| format!("an ordinary line, number {n}"))
            .collect();
        lines[99].push_str(" with a needle in it");
        lines[149_990].push_str(" with a Needle in it");
        let mut app = app(&lines.join("\n"));
        let size = app.editor().doc.text.len();
        assert!(size > 4 * FIND_SLICE_BYTES);
        key(&mut app, Key::End, CTRL);
        press_key(&mut app, FIND);
        typed(&mut app, "needle");
        // The key returns with only the start of the text searched: one
        // hit so far, and the one to go to is not known yet.
        assert!(app.searching() && app.has_work());
        assert_eq!(app.editor().found.upto(), FIND_FIRST_BYTES);
        assert_eq!(count(&mut app), "1+ results");
        assert_eq!(
            (selected_at(&app), selection(&app).as_str()),
            ((150_000, 32), "")
        );
        // The lines in view show their hit all the same.
        app.render();
        let theme = Theme::light();
        assert_eq!(cells_of(&app, theme.find_hit), 6);
        assert!(app.find_line().contains("1+ results  |"));
        assert!(app.find_line().contains("1 marked in view"));

        // Each `Tick` searches another slice.
        let mut slices = 0;
        while app.searching() {
            let before = app.editor().found.upto();
            app.handle(Event::Tick);
            slices += 1;
            assert!(app.editor().found.upto() - before <= FIND_SLICE_BYTES + 64 * 1024);
        }
        assert_eq!(slices, size.div_ceil(FIND_SLICE_BYTES));
        // Now the hit is known: none after the cursor, so the first.
        assert_eq!(hits(&app), [(100, 37), (149_991, 40)]);
        assert_eq!(
            (selected_at(&app), count(&mut app).as_str()),
            ((100, 37), "1 of 2")
        );
        assert_eq!(app.editor().top + 1, 90);
        assert!(!app.has_work());

        // Backwards from the first hit is the last, known at once, since
        // the search is done; an edit does not start it again.
        key(&mut app, Key::Enter, SHIFT);
        assert_eq!(
            (selected_at(&app), count(&mut app).as_str()),
            ((149_991, 40), "2 of 2")
        );
        click(&mut app, 149_995, 1);
        keys(&mut app, "needles ");
        assert_eq!(count(&mut app), "3 results");
        assert!(!app.searching());

        // A click in the text while a hit is still being looked for is
        // not overruled when the hit turns up.
        key(&mut app, Key::Home, CTRL);
        press_key(&mut app, FIND);
        typed(&mut app, "number 149000");
        assert!(app.searching());
        click(&mut app, 3, 4);
        while app.searching() {
            app.handle(Event::Tick);
        }
        assert_eq!(
            (selected_at(&app), count(&mut app).as_str()),
            ((3, 4), "1 result")
        );
    }

    #[test]
    fn a_narrow_bar_keeps_room_for_the_count() {
        let mut app = app(TOTALS);
        press_key(&mut app, FIND);
        keys(&mut app, "total");
        // Wide enough for everything: the options by their full names,
        // and room for a long count whatever the count is.
        let spots = app.find_spots(&app.layout());
        assert_eq!((spots.label, spots.case_label), ("Find", "Match case"));
        assert_eq!(spots.count_end - spots.count_x, 18 * 8);
        assert_eq!(spots.field.w, 17 * 8);
        // Narrower: short names, and the box gives way to the count.
        app.handle(Event::Resize { w: 360, h: 300 });
        let spots = app.find_spots(&app.layout());
        assert_eq!(
            (
                spots.label,
                spots.case_label,
                spots.word_label,
                spots.regex_label
            ),
            ("Find", "Aa", "Word", ".*")
        );
        assert_eq!(spots.count_end - spots.count_x, "1 of 5".len() as i32 * 8);
        assert_eq!(spots.field.w, 11 * 8);
        // Narrower still: nothing before the box, not even the arrow.
        app.handle(Event::Resize { w: 280, h: 300 });
        let lay = app.layout();
        let spots = app.find_spots(&lay);
        assert_eq!((spots.label, spots.field.x, spots.field.w), ("", 8, 7 * 8));
        assert_eq!((spots.more.w, app.find_pixel("more")), (0, None));
        assert_eq!(spots.count_end - spots.count_x, "1 of 5".len() as i32 * 8);
        assert_eq!(spots.close.right(), lay.find.right());
        // Everything is still where a click finds it.
        app.render();
        let (x, y) = app.find_pixel("word").unwrap();
        click_at(&mut app, (x, y), Button::Left);
        assert_eq!(count(&mut app), "1 of 4");
        let (x, y) = app.find_pixel("close").unwrap();
        click_at(&mut app, (x, y), Button::Left);
        assert_eq!(app.find_line(), "the find bar is closed");
    }

    #[test]
    fn hits_in_a_very_long_line_are_marked_where_it_is_in_view() {
        let mut app = app(&"ab, ".repeat(300_000));
        // A width at which the columns come in whole fours.
        app.handle(Event::Resize { w: 656, h: 424 });
        press_key(&mut app, FIND);
        keys(&mut app, "ab");
        while app.searching() {
            app.handle(Event::Tick);
        }
        assert_eq!(count(&mut app), "1 of 300,000");
        app.render();
        let theme = Theme::light();
        let cols = app.editor().cols;
        assert_eq!(cols % 4, 0);
        assert_eq!(cells_of(&app, theme.find_hit), cols / 2 - 2);
        assert_eq!(cells_of(&app, theme.find_current), 2);
        // The last hit, at the far end of the line.
        key(&mut app, Key::Enter, SHIFT);
        assert_eq!(
            (selected_at(&app), count(&mut app).as_str()),
            ((1, 1_199_997), "300,000 of 300,000")
        );
        app.render();
        assert!(app.editor().left > 1_199_900);
        assert_eq!(cells_of(&app, theme.find_current), 2);
        assert!(cells_of(&app, theme.find_hit) >= cols / 2 - 6);
    }

    #[test]
    fn past_the_most_hits_that_are_kept_the_bar_says_there_may_be_more() {
        let mut app = app("a b a c a d a e a f a\n");
        app.editor_mut().found.keep_at_most(3);
        press_key(&mut app, FIND);
        keys(&mut app, "a");
        // Three are kept, counted and stepped through; nothing is left
        // waiting to be searched.
        assert_eq!(hits(&app), [(1, 1), (1, 5), (1, 9)]);
        assert_eq!(count(&mut app), "1 of 3+");
        assert!(!app.searching() && !app.has_work());
        key(&mut app, Key::Enter, NONE);
        key(&mut app, Key::Enter, NONE);
        assert_eq!(
            (selected_at(&app), count(&mut app).as_str()),
            ((1, 9), "3 of 3+")
        );
        key(&mut app, Key::Enter, NONE);
        assert_eq!(
            (selected_at(&app), count(&mut app).as_str()),
            ((1, 1), "1 of 3+")
        );
        click(&mut app, 1, 3);
        assert_eq!(count(&mut app), "3+ results");
        // All six are marked all the same.
        app.render();
        assert_eq!(cells_of(&app, Theme::light().find_hit), 6);
        assert!(app.find_line().contains("3+ results  |"));
        assert!(app.find_line().contains("6 marked in view"));
    }

    // ---- replacing, and patterns --------------------------------------------

    const REPLACE: (Key, Mods) = (Key::Char('h'), CTRL);
    const CTRL_ALT: Mods = Mods {
        ctrl: true,
        shift: false,
        alt: true,
    };

    /// Ctrl+H, what to look for, Tab, what to replace it with.
    fn replacing(app: &mut App, find: &str, with: &str) {
        press_key(app, REPLACE);
        keys(app, find);
        key(app, Key::Tab, NONE);
        keys(app, with);
    }

    #[test]
    fn ctrl_h_adds_a_row_for_replacing_and_tab_goes_between_the_two_boxes() {
        let mut app = app(TOTALS);
        press_key(&mut app, REPLACE);
        // Two rows off the bottom of the text.
        assert_eq!(app.layout().find, Rect::new(0, 356, 640, 46));
        assert_eq!(app.editor().rows, 19);
        assert_eq!(
            app.find_line(),
            "Find \"\": nothing asked for  |  match case off, whole word off, regex off  |  \
             0 marked in view  |  replace with \"\"  |  keys go to the bar"
        );
        // What is typed goes into the first box, and after Tab into the
        // second; nothing of it into the text.
        keys(&mut app, "total");
        key(&mut app, Key::Tab, NONE);
        keys(&mut app, "sum");
        assert_eq!(
            (find_query_of(&app).as_str(), app.find.with.text.as_str()),
            ("total", "sum")
        );
        assert_eq!(text(&app), TOTALS);
        assert_eq!(
            app.find_line(),
            "Find \"total\": 1 of 5  |  match case off, whole word off, regex off  |  \
             5 marked in view  |  replace with \"sum\"  |  keys go to the replace box"
        );
        // The caret is in the box that has the keys, and that box has
        // the accent's colour around it.
        app.render();
        let theme = Theme::light();
        let spots = app.find_spots(&app.layout());
        assert_eq!(spots.with.x, spots.field.x);
        assert_eq!(
            (spots.with.y - spots.field.y, spots.with.w),
            (22, spots.field.w)
        );
        assert_eq!(count_color(&app, spots.with, theme.caret), 2 * 16);
        assert_eq!(count_color(&app, spots.field, theme.caret), 0);
        assert!(count_color(&app, spots.with, theme.tab_accent) > 100);
        assert_eq!(count_color(&app, spots.field, theme.tab_accent), 0);
        // Tab goes back, with all of the text picked out: what is typed
        // takes its place. The keys in a box edit that box.
        key(&mut app, Key::Tab, NONE);
        keys(&mut app, "tot");
        key(&mut app, Key::Tab, SHIFT);
        key(&mut app, Key::End, NONE);
        key(&mut app, Key::Backspace, NONE);
        keys(&mut app, "b");
        assert_eq!(
            (find_query_of(&app).as_str(), app.find.with.text.as_str()),
            ("tot", "sub")
        );
        assert_eq!(hits(&app).len(), 5);
        // A click goes into either box.
        let (x, y) = app.find_pixel("text").unwrap();
        click_at(&mut app, (x, y), Button::Left);
        assert!(app.find_line().ends_with("keys go to the bar"));
        let (x, y) = app.find_pixel("replace").unwrap();
        click_at(&mut app, (x, y), Button::Left);
        assert!(app.find_line().ends_with("keys go to the replace box"));
        app.handle(Event::MouseDown {
            x: spots.with.x + 4,
            y,
            button: Button::Left,
            clicks: 1,
            mods: NONE,
        });
        keys(&mut app, "_");
        assert_eq!(app.find.with.text, "_sub");

        // The arrow takes the row away and brings it back.
        let (x, y) = app.find_pixel("more").unwrap();
        click_at(&mut app, (x, y), Button::Left);
        assert_eq!((app.layout().find.h, app.editor().rows), (24, 21));
        assert_eq!(app.find_pixel("one"), None);
        assert!(
            app.find_line()
                .ends_with("5 marked in view  |  keys go to the bar")
        );
        let (x, y) = app.find_pixel("more").unwrap();
        click_at(&mut app, (x, y), Button::Left);
        assert_eq!(app.layout().find.h, 46);
        // Esc closes all of it; Ctrl+F opens one row, Ctrl+H the second,
        // and what was in the boxes is still there.
        key(&mut app, Key::Escape, NONE);
        assert_eq!((app.layout().find.h, app.editor().rows), (0, 22));
        press_key(&mut app, FIND);
        assert_eq!(app.layout().find.h, 24);
        // Without the row, Tab does nothing and Ctrl+Alt+Enter only
        // brings the row: nothing is replaced with what is not on show.
        key(&mut app, Key::Tab, NONE);
        key(&mut app, Key::Enter, CTRL_ALT);
        assert_eq!((app.layout().find.h, text(&app).as_str()), (46, TOTALS));
        assert_eq!(app.find.with.text, "_sub");
        press_key(&mut app, REPLACE);
        assert_eq!(app.layout().find.h, 46);
        assert!(app.find_line().ends_with("keys go to the bar"));
    }

    #[test]
    fn enter_in_the_replace_box_replaces_the_hit_and_goes_to_the_next() {
        let mut app = app(TOTALS);
        replacing(&mut app, "total", "sum");
        assert_eq!(
            (selected_at(&app), count(&mut app).as_str()),
            ((1, 5), "1 of 5")
        );
        key(&mut app, Key::Enter, NONE);
        assert!(text(&app).starts_with("let sum = 0;\nfor n in list {\n    total += n;"));
        assert_eq!(
            (
                selected_at(&app),
                selection(&app).as_str(),
                count(&mut app).as_str()
            ),
            ((3, 5), "total", "1 of 4")
        );
        key(&mut app, Key::Enter, NONE);
        assert!(text(&app).contains("    sum += n; // Total so far\n"));
        assert_eq!(
            (
                selected_at(&app),
                selection(&app).as_str(),
                count(&mut app).as_str()
            ),
            ((3, 18), "Total", "1 of 3")
        );
        // Each is a step of undo of its own, taken back from the bar.
        press_key(&mut app, UNDO);
        assert!(text(&app).contains("    total += n; // Total so far\n"));
        assert_eq!(
            (selected_at(&app), count(&mut app).as_str()),
            ((3, 5), "1 of 4")
        );
        press_key(&mut app, UNDO);
        assert_eq!(text(&app), TOTALS);
        assert_eq!(
            (selected_at(&app), count(&mut app).as_str()),
            ((1, 5), "1 of 5")
        );
        press_key(&mut app, UNDO);
        assert_eq!(
            app.status_line().split("  |  ").next().unwrap().trim_end(),
            "untitled   Nothing to undo"
        );
        press_key(&mut app, REDO);
        assert!(text(&app).starts_with("let sum = 0;"));

        // With the cursor at no hit, the first Enter only goes to the
        // next one, and the second replaces it. So does the button.
        click(&mut app, 4, 1);
        let (x, y) = app.find_pixel("one").unwrap();
        click_at(&mut app, (x, y), Button::Left);
        assert_eq!(
            (selected_at(&app), selection(&app).as_str()),
            ((5, 7), "total")
        );
        assert!(text(&app).ends_with("print(total, subtotal);\n"));
        click_at(&mut app, (x, y), Button::Left);
        assert!(text(&app).ends_with("print(sum, subtotal);\n"));
        assert_eq!(
            (selected_at(&app), count(&mut app).as_str()),
            ((5, 15), "3 of 3")
        );
        // Past the last hit, round to the first; and with nothing in
        // the box the hit is taken out.
        key(&mut app, Key::Enter, NONE);
        assert!(text(&app).ends_with("print(sum, subsum);\n"));
        assert_eq!(
            (selected_at(&app), count(&mut app).as_str()),
            ((3, 5), "1 of 2")
        );
        key(&mut app, Key::Char('a'), CTRL);
        key(&mut app, Key::Delete, NONE);
        key(&mut app, Key::Enter, NONE);
        assert!(text(&app).contains("\n     += n; // Total so far\n"));
        assert_eq!(
            (selected_at(&app), count(&mut app).as_str()),
            ((3, 15), "1 of 1")
        );
        // Shift+Enter there steps back like anywhere, replacing nothing.
        let before = text(&app);
        key(&mut app, Key::Enter, SHIFT);
        assert_eq!(text(&app), before);
    }

    #[test]
    fn undoing_a_replace_all_puts_the_view_back_sideways() {
        // At zoom 2 few columns fit. The first hit is near the right
        // edge, and what replaces it is longer: the cursor after it is
        // too near the edge, and the view goes two columns to the right.
        let mut app = app("");
        app.set_scale(2);
        let cols = app.editor().cols;
        let text = format!("{}lay = 1;\n}}\nlay\n", "#".repeat(cols - 8));
        let mut app = self::app(&text);
        app.set_scale(2);
        replacing(&mut app, "lay", "frame");
        assert_eq!((selection(&app).as_str(), app.editor().left), ("lay", 0));
        key(&mut app, Key::Enter, CTRL_ALT);
        assert!(text_of_line(&app, 0).ends_with("frame = 1;"));
        assert_eq!(app.editor().left, 2);
        // Taken back, the lines start where they started: the `}` of
        // the second line is in view again.
        press_key(&mut app, UNDO);
        assert_eq!(self::text(&app), text);
        assert_eq!((selection(&app).as_str(), app.editor().left), ("lay", 0));
        press_key(&mut app, REDO);
        assert_eq!(app.editor().left, 2);
    }

    fn text_of_line(app: &App, line: usize) -> String {
        text(app).lines().nth(line).unwrap().to_string()
    }

    #[test]
    fn replace_all_replaces_every_hit_and_is_taken_back_in_one_step() {
        let mut app = app(TOTALS);
        click(&mut app, 3, 1);
        replacing(&mut app, "total", "sum");
        assert_eq!(
            (selected_at(&app), count(&mut app).as_str()),
            ((3, 5), "2 of 5")
        );
        key(&mut app, Key::Enter, CTRL_ALT);
        let replaced = "let sum = 0;\nfor n in list {\n    sum += n; // sum so far\n}\n\
                        print(sum, subsum);\n";
        assert_eq!(text(&app), replaced);
        assert!(!app.replacing() && !app.searching());
        assert!(
            app.status_line().contains("Replaced in 5 places"),
            "{}",
            app.status_line()
        );
        assert!(app.editor().doc.modified);
        assert_eq!(count(&mut app), "No results");
        // The cursor is where it was in the text: after what replaced
        // the hit it was at.
        assert_eq!((selected_at(&app), selection(&app).as_str()), ((3, 8), ""));
        // One Ctrl+Z, with the keys still in the bar, takes all of it
        // back, and the hit is selected again; one Ctrl+Y does it again.
        press_key(&mut app, UNDO);
        assert_eq!(text(&app), TOTALS);
        assert_eq!(
            (
                selected_at(&app),
                selection(&app).as_str(),
                count(&mut app).as_str()
            ),
            ((3, 5), "total", "2 of 5")
        );
        assert!(!app.editor().doc.modified);
        press_key(&mut app, UNDO);
        assert_eq!(text(&app), TOTALS);
        assert!(app.status_line().contains("Nothing to undo"));
        press_key(&mut app, REDO);
        assert_eq!(
            (text(&app).as_str(), count(&mut app).as_str()),
            (replaced, "No results")
        );
        press_key(&mut app, REDO);
        assert!(app.status_line().contains("Nothing to redo"));

        // The options count: only whole words, with their case.
        press_key(&mut app, UNDO);
        key(&mut app, Key::Char('w'), ALT);
        key(&mut app, Key::Char('c'), ALT);
        let (x, y) = app.find_pixel("all").unwrap();
        click_at(&mut app, (x, y), Button::Left);
        assert_eq!(
            text(&app),
            "let sum = 0;\nfor n in list {\n    sum += n; // Total so far\n}\n\
             print(sum, subtotal);\n"
        );
        assert!(app.status_line().contains("Replaced in 3 places"));
        // With nothing left to replace, and with nothing asked for,
        // the text stays as it is and the status line says why.
        let before = text(&app);
        click_at(&mut app, (x, y), Button::Left);
        assert!(app.status_line().contains("Nothing to replace"));
        key(&mut app, Key::Tab, NONE);
        key(&mut app, Key::Delete, NONE);
        key(&mut app, Key::Enter, CTRL_ALT);
        assert!(
            app.status_line()
                .contains("Nothing to replace: the bar asks for nothing")
        );
        key(&mut app, Key::Tab, NONE);
        key(&mut app, Key::Enter, NONE);
        assert_eq!(text(&app), before);
        // What replaces a hit is text as it stands: no `$1` without a
        // pattern.
        key(&mut app, Key::Tab, NONE);
        keys(&mut app, "sum");
        key(&mut app, Key::Tab, NONE);
        keys(&mut app, "$0\\n$1");
        key(&mut app, Key::Enter, CTRL_ALT);
        assert!(text(&app).starts_with("let $0\\n$1 = 0;\n"));
    }

    #[test]
    fn a_pattern_is_looked_for_and_its_groups_are_put_into_what_replaces_it() {
        let mut app = app(TOTALS);
        press_key(&mut app, REPLACE);
        key(&mut app, Key::Char('r'), ALT);
        keys(&mut app, "(\\w+) \\+= (\\w+)");
        assert_eq!(
            (
                selected_at(&app),
                selection(&app).as_str(),
                count(&mut app).as_str()
            ),
            ((3, 5), "total += n", "1 of 1")
        );
        assert!(app.find_line().contains("regex on  |  1 marked in view"));
        // The option is drawn as switched on.
        app.render();
        let theme = Theme::light();
        let spots = app.find_spots(&app.layout());
        assert!(count_color(&app, spots.regex, theme.find_on) > 500);
        key(&mut app, Key::Tab, NONE);
        keys(&mut app, "$1 = $1 + $2");
        key(&mut app, Key::Enter, NONE);
        assert!(text(&app).contains("\n    total = total + n; // Total so far\n"));
        assert_eq!(count(&mut app), "No results");
        press_key(&mut app, UNDO);
        assert_eq!(text(&app), TOTALS);

        // All of them: every word that starts with a capital or a `t`,
        // in brackets, and a line break after it.
        key(&mut app, Key::Tab, NONE);
        key(&mut app, Key::Char('c'), ALT);
        keys(&mut app, "\\b([Tt])(\\w*)");
        assert_eq!(hits(&app), [(1, 5), (3, 5), (3, 20), (5, 7)]);
        key(&mut app, Key::Tab, NONE);
        keys(&mut app, "[$2$1]\\n");
        key(&mut app, Key::Enter, CTRL_ALT);
        assert_eq!(
            text(&app),
            "let [otalt]\n = 0;\nfor n in list {\n    [otalt]\n += n; // [otalT]\n so far\n}\n\
             print([otalt]\n, subtotal);\n"
        );
        assert!(app.status_line().contains("Replaced in 4 places"));
        press_key(&mut app, UNDO);
        assert_eq!(text(&app), TOTALS);
        // What is selected when the bar is asked for is looked for as
        // it stands, though the bar takes patterns.
        key(&mut app, Key::Escape, NONE);
        key(&mut app, Key::End, CTRL);
        key(&mut app, Key::Up, NONE);
        key(&mut app, Key::Home, NONE);
        key(&mut app, Key::Right, CTRL);
        key(&mut app, Key::Right, CTRL_SHIFT);
        key(&mut app, Key::Right, CTRL_SHIFT);
        assert_eq!(selection(&app), "(total");
        press_key(&mut app, REPLACE);
        assert_eq!(find_query_of(&app), "\\(total");
        assert_eq!(count(&mut app), "1 of 1");
        assert_eq!(
            (selected_at(&app), selection(&app).as_str()),
            ((5, 6), "(total")
        );
        keys(&mut app, "\\b([Tt])(\\w*)");
        // A click on the option switches it off: the same as text is
        // not in the file.
        let (x, y) = app.find_pixel("regex").unwrap();
        click_at(&mut app, (x, y), Button::Left);
        assert_eq!(count(&mut app), "No results");
        assert!(app.find_line().contains("regex off"));
    }

    #[test]
    fn a_pattern_that_cannot_be_read_says_why_in_the_bar_and_changes_nothing() {
        let mut app = app(TOTALS);
        press_key(&mut app, REPLACE);
        key(&mut app, Key::Char('r'), ALT);
        keys(&mut app, "(to");
        assert_eq!(app.find_count(), ("( is not closed".to_string(), true));
        assert_eq!(hits(&app), []);
        assert!(!app.searching() && !app.has_work());
        assert_eq!(
            app.find_line(),
            "Find \"(to\": ( is not closed  |  match case off, whole word off, regex on  |  \
             0 marked in view  |  replace with \"\"  |  keys go to the bar"
        );
        // It stands where the count does, in the warning colour, and the
        // status line is left alone.
        app.render();
        let theme = Theme::light();
        let lay = app.layout();
        let spots = app.find_spots(&lay);
        let count_room = Rect::new(
            spots.count_x,
            lay.find.y,
            spots.count_end - spots.count_x,
            24,
        );
        assert!(count_color(&app, count_room, theme.status_alarm) > 100);
        assert_eq!(cells_of(&app, theme.find_hit), 0);
        assert!(!app.alarmed());
        // Nothing is replaced, by either way of asking, and Enter and
        // F3 go nowhere.
        let cursor = app.editor().cursor();
        key(&mut app, Key::Enter, NONE);
        key(&mut app, Key::F(3), NONE);
        key(&mut app, Key::Enter, CTRL_ALT);
        key(&mut app, Key::Tab, NONE);
        keys(&mut app, "x");
        key(&mut app, Key::Enter, NONE);
        let (x, y) = app.find_pixel("all").unwrap();
        click_at(&mut app, (x, y), Button::Left);
        assert_eq!(
            (text(&app).as_str(), app.editor().cursor()),
            (TOTALS, cursor)
        );
        assert!(!app.replacing() && !app.editor().doc.modified);
        // The next character makes it one that can be read.
        key(&mut app, Key::Tab, NONE);
        key(&mut app, Key::End, NONE);
        keys(&mut app, "tal)");
        assert_eq!(count(&mut app), "1 of 5");
        // Every way it can be wrong is said the same way, and none of
        // them brings anything down.
        for (pattern, why) in [
            ("a)", ") without a ("),
            ("[a-", "[ is not closed"),
            ("*", "* repeats nothing"),
            ("a{3,1}", "{ } is backwards"),
            ("(?=a)", "(?= not supported"),
            ("(a)\\1", "\\1 not supported"),
            ("a\\", "Nothing after \\"),
        ] {
            key(&mut app, Key::Char('a'), CTRL);
            keys(&mut app, pattern);
            assert_eq!(app.find_count(), (why.to_string(), true), "{pattern}");
            app.render();
        }
        // As text, the same is looked for like anything else.
        key(&mut app, Key::Char('r'), ALT);
        assert_eq!(app.find_count(), ("No results".to_string(), true));
        key(&mut app, Key::Char('r'), ALT);
        // In a bar too narrow for it, the status line says it in full.
        key(&mut app, Key::Char('a'), CTRL);
        keys(&mut app, "a{3,1}");
        assert!(!app.alarmed());
        app.handle(Event::Resize { w: 400, h: 300 });
        key(&mut app, Key::Right, NONE);
        assert!(app.alarmed());
        assert!(app.status_line().contains("{ } is backwards"));
        app.render();
        key(&mut app, Key::Backspace, NONE);
        key(&mut app, Key::Backspace, NONE);
        keys(&mut app, "}");
        assert!(!app.alarmed());
        assert_eq!(count(&mut app), "No results");
    }

    #[test]
    fn hits_without_text_are_marked_stepped_through_and_replaced() {
        let mut app = app(TOTALS);
        press_key(&mut app, REPLACE);
        key(&mut app, Key::Char('r'), ALT);
        keys(&mut app, "^");
        assert_eq!(hits(&app), [(1, 1), (2, 1), (3, 1), (4, 1), (5, 1), (6, 1)]);
        assert_eq!((selected_at(&app), selection(&app).as_str()), ((1, 1), ""));
        // Each is a line before its character: the one the cursor is at
        // thicker.
        app.render();
        let edge = Theme::light().find_current_edge;
        let marked: Vec<usize> = (0..7)
            .map(|line| cell_colors(&app, line, 0, [edge])[0])
            .collect();
        assert_eq!(marked, [2 * 16, 16, 16, 16, 16, 16, 0]);
        // Enter goes from one to the next, and round.
        let mut seen = Vec::new();
        for _ in 0..7 {
            key(&mut app, Key::Enter, NONE);
            seen.push((selected_at(&app).0, count(&mut app)));
        }
        let counts: Vec<(usize, &str)> = seen
            .iter()
            .map(|(line, count)| (*line, count.as_str()))
            .collect();
        assert_eq!(
            counts,
            [
                (2, "2 of 6"),
                (3, "3 of 6"),
                (4, "4 of 6"),
                (5, "5 of 6"),
                (6, "6 of 6"),
                (1, "1 of 6"),
                (2, "2 of 6")
            ]
        );
        key(&mut app, Key::Enter, SHIFT);
        assert_eq!(
            (selected_at(&app), count(&mut app).as_str()),
            ((1, 1), "1 of 6")
        );
        // Replacing one puts the new text there and goes to the next,
        // not to where it just was.
        key(&mut app, Key::Tab, NONE);
        keys(&mut app, "// ");
        key(&mut app, Key::Enter, NONE);
        assert!(text(&app).starts_with("// let total = 0;\nfor n"));
        assert_eq!(
            (selected_at(&app), count(&mut app).as_str()),
            ((2, 1), "2 of 6")
        );
        key(&mut app, Key::Enter, NONE);
        assert!(text(&app).starts_with("// let total = 0;\n// for n in list {\n    total"));
        press_key(&mut app, UNDO);
        press_key(&mut app, UNDO);
        // All of them: every line, the empty one at the end too.
        key(&mut app, Key::Enter, CTRL_ALT);
        let commented: String = TOTALS
            .split('\n')
            .map(|line| format!("// {line}\n"))
            .collect();
        assert_eq!(text(&app), commented.trim_end_matches('\n'));
        assert!(app.status_line().contains("Replaced in 6 places"));
        press_key(&mut app, UNDO);
        assert_eq!(text(&app), TOTALS);
        // The ends of lines, and a hit that takes in the line break.
        key(&mut app, Key::Tab, NONE);
        keys(&mut app, ";$");
        assert_eq!(hits(&app), [(1, 14), (5, 23)]);
        key(&mut app, Key::Char('a'), CTRL);
        keys(&mut app, "\\{\\n\\s*");
        assert_eq!(
            (selected_at(&app), selection(&app).as_str()),
            ((2, 15), "{\n    ")
        );
        app.render();
        let theme = Theme::light();
        assert!(cell_colors(&app, 1, 14, [theme.find_current])[0] > 60);
        assert!(
            cell_colors(&app, 1, 15, [theme.find_current])[0] > 60,
            "the line break"
        );
        assert!(cell_colors(&app, 2, 3, [theme.find_current])[0] > 60);
        assert_eq!(cell_colors(&app, 2, 4, [theme.find_current])[0], 0);
    }

    #[test]
    fn replacing_every_hit_of_a_long_text_is_done_in_slices_and_stopped_by_a_key() {
        let line = "let total = total + 1;\n";
        let long = line.repeat(60_000);
        let mut app = app(&long);
        replacing(&mut app, "total", "sum");
        while app.searching() {
            app.handle(Event::Tick);
        }
        assert_eq!(count(&mut app), "1 of 120,000");
        // The key that asks for it does a first part and returns.
        key(&mut app, Key::Enter, CTRL_ALT);
        assert!(app.replacing() && app.searching() && app.has_work());
        assert_eq!(app.editor().doc.text.len(), long.len());
        let said = count(&mut app);
        assert!(
            said.starts_with("Replacing ") && said.ends_with('%'),
            "{said}"
        );
        app.handle(Event::Tick);
        app.render();
        assert!(app.replacing());
        // Anything the user does stops it, and nothing has changed.
        key(&mut app, Key::Right, NONE);
        assert!(!app.replacing() && !app.searching());
        assert!(app.status_line().contains("Replace all was stopped"));
        assert_eq!(app.editor().doc.text.len(), long.len());
        assert!(!app.editor().doc.modified);
        press_key(&mut app, UNDO);
        assert!(app.status_line().contains("Nothing to undo"));
        // Left alone it gets there, a slice at each tick.
        key(&mut app, Key::Enter, CTRL_ALT);
        let mut ticks = 0;
        while app.replacing() {
            app.handle(Event::Tick);
            ticks += 1;
        }
        assert!(ticks > 3, "{ticks}");
        assert!(app.status_line().contains("Replaced in 120,000 places"));
        assert_eq!(text(&app), "let sum = sum + 1;\n".repeat(60_000));
        // The search goes on to the new text, where there is nothing.
        assert!(app.searching());
        while app.searching() {
            app.handle(Event::Tick);
        }
        assert_eq!(count(&mut app), "No results");
        // One step back is the whole text as it was, one forward the new.
        press_key(&mut app, UNDO);
        assert_eq!(text(&app), long);
        press_key(&mut app, UNDO);
        assert!(app.status_line().contains("Nothing to undo"));
        press_key(&mut app, REDO);
        assert_eq!(app.editor().doc.text.len(), long.len() - 4 * 60_000);
        // Asked for while the search is still going on, it waits for it.
        press_key(&mut app, UNDO);
        key(&mut app, Key::Tab, NONE);
        keys(&mut app, "1");
        assert!(app.searching());
        key(&mut app, Key::Enter, CTRL_ALT);
        assert!(app.replacing());
        while app.searching() {
            app.handle(Event::Tick);
        }
        assert_eq!(text(&app), "let total = total + sum;\n".repeat(60_000));
        assert!(app.status_line().contains("Replaced in 60,000 places"));
    }

    // ---- two panes ----------------------------------------------------------

    const SPLIT: (Key, Mods) = (Key::Char('\\'), CTRL);
    const NEXT_PANE: (Key, Mods) = (Key::F(6), NONE);

    /// Turns the wheel `notches` towards the end of the text.
    fn wheel(app: &mut App, notches: i32) {
        app.handle(Event::Wheel {
            dx: 0,
            dy: -notches,
            mods: NONE,
        });
    }

    #[test]
    fn ctrl_backslash_splits_the_window_into_two_panes_side_by_side() {
        let mut app = app(&long_text());
        let whole = app.layout();
        assert_eq!(whole.panes, Rect::new(0, 24, 640, 378));
        assert_eq!((whole.beside.w, whole.divider.w), (0, 0));
        assert_eq!(app.panes_line(), "one pane: lines 1 to 22, cursor at 1:1");
        key(&mut app, Key::Down, NONE);

        press_key(&mut app, SPLIT);
        // The keys are in the new pane, on the right; each pane has its
        // line numbers and its scroll bars, and a line is between them.
        let (left, right) = (app.layout_of(0), app.layout());
        assert_eq!(right.panes, whole.panes);
        assert_eq!(right.status, whole.status);
        // Each has its row of tabs too, and the line goes up between them.
        assert_eq!(whole.tabs, Rect::new(0, 0, 640, 24));
        assert_eq!(left.tabs, Rect::new(0, 0, 319, 24));
        assert_eq!(right.tabs, Rect::new(320, 0, 320, 24));
        assert_eq!(
            (right.beside_tabs, left.beside_tabs),
            (left.tabs, right.tabs)
        );
        assert_eq!(right.divider, Rect::new(319, 0, 1, 402));
        assert_eq!(right.beside, Rect::new(0, 24, 319, 378));
        assert_eq!(left.beside, Rect::new(320, 24, 320, 378));
        assert_eq!(left.gutter, Rect::new(0, 24, 40, 378));
        assert_eq!(left.text, Rect::new(40, 24, 212, 364));
        assert_eq!(left.map, Rect::new(252, 24, 53, 378));
        assert_eq!(left.vbar, Rect::new(305, 24, 14, 364));
        assert_eq!(left.hbar, Rect::new(40, 388, 212, 14));
        assert_eq!(right.gutter, Rect::new(320, 24, 40, 378));
        assert_eq!(right.text, Rect::new(360, 24, 213, 364));
        assert_eq!(right.map, Rect::new(573, 24, 53, 378));
        assert_eq!(right.vbar, Rect::new(626, 24, 14, 364));
        assert_eq!(right.hbar, Rect::new(360, 388, 213, 14));
        assert_eq!((app.editor().rows, app.editor().cols), (22, 26));
        assert_eq!(
            app.panes_line(),
            "two panes, keys in the right one; left: lines 1 to 22, cursor at 2:1; \
             right: lines 1 to 22, cursor at 2:1"
        );
        assert_eq!(app.tabs.len(), 1, "both show the text of the one tab");

        // Both show the same text. The line of the cursor is picked out
        // in the pane that has the keys only, and the cursor of the
        // other one is paler.
        app.render();
        let theme = app.theme;
        for y in left.text.y..left.text.bottom() {
            // The second line is the one with the cursors.
            if (40..56).contains(&y) {
                continue;
            }
            for dx in 0..left.text.w {
                assert_eq!(
                    app.canvas.pixel(left.text.x + dx, y),
                    app.canvas.pixel(right.text.x + dx, y),
                    "at {dx}, {y}"
                );
            }
        }
        let bar = 2 * 16;
        assert_eq!(count_color(&app, right.text, theme.caret), bar);
        assert_eq!(count_color(&app, left.text, theme.caret), 0);
        assert_eq!(count_color(&app, left.text, theme.gutter_fg), bar);
        assert!(count_color(&app, right.text, theme.current_line) > 0);
        assert_eq!(count_color(&app, left.text, theme.current_line), 0);
        assert_eq!(count_color(&app, left.gutter, theme.gutter_current), 0);
        assert!(count_color(&app, right.gutter, theme.gutter_current) > 0);
        assert_eq!(count_color(&app, right.divider, theme.tab_edge), 402);
        // The tab of the pane that has the keys has its line in colour,
        // the tab of the other one a pale line.
        // (The tab is 14 cells wide, less the line at its right edge.)
        let line = (14 * 8 - 1) * 2;
        assert_eq!(count_color(&app, right.tabs, theme.tab_accent), line);
        assert_eq!(count_color(&app, left.tabs, theme.tab_accent), 0);
        assert_eq!(count_color(&app, left.tabs, theme.gutter_fg), line);

        // Again, and the window is whole.
        press_key(&mut app, SPLIT);
        let lay = app.layout();
        assert_eq!(
            (lay.gutter, lay.text, lay.map),
            (whole.gutter, whole.text, whole.map)
        );
        assert_eq!((lay.tabs, lay.beside_tabs.w), (whole.tabs, 0));
        assert_eq!((lay.beside.w, lay.divider.w), (0, 0));
        assert_eq!(app.panes_line(), "one pane: lines 1 to 22, cursor at 2:1");
        assert_eq!((app.editor().rows, app.editor().cols), (22, 62));
        app.render();
        assert_eq!(count_color(&app, lay.text, theme.caret), bar);

        // With one pane there is no other to go to.
        press_key(&mut app, NEXT_PANE);
        assert!(message(&app).contains("Ctrl+\\ splits"));
    }

    #[test]
    fn each_pane_has_its_own_cursor_and_scroll_position_in_the_one_text() {
        let mut app = app(&long_text());
        press_key(&mut app, SPLIT);
        wheel(&mut app, 20);
        click(&mut app, 70, 5);
        typed(&mut app, "X");
        assert_eq!((app.editor().top, where_is(&app)), (60, (70, 6)));

        // F6 goes to the other pane, which is where it was left.
        press_key(&mut app, NEXT_PANE);
        assert_eq!(app.focus, 0);
        assert_eq!((app.editor().top, where_is(&app)), (0, (1, 1)));
        assert!(text(&app).contains("lineX 70 "), "it is the same text");
        typed(&mut app, "Y");
        assert!(text(&app).starts_with("Yline 1 "));
        assert_eq!(where_is(&app), (1, 2));

        // What is typed here leaves the other pane where it is in the
        // text: a line more above it, and it shows the same lines.
        key(&mut app, Key::Enter, NONE);
        press_key(&mut app, NEXT_PANE);
        assert_eq!(app.focus, 1);
        assert_eq!((app.editor().top, where_is(&app)), (61, (71, 6)));
        typed(&mut app, "Z");
        assert!(text(&app).contains("lineXZ 70 "));
        press_key(&mut app, NEXT_PANE);
        assert_eq!((app.editor().top, where_is(&app)), (0, (2, 1)));

        // The picture has both: each pane the lines of its own place.
        app.render();
        let (left, right) = (app.layout(), app.layout_of(1));
        let (lh, cw) = (app.line_h(), app.cell_w());
        let row =
            |lay: &Layout, row: i32| Rect::new(lay.text.x, lay.text.y + row * lh, 12 * cw, lh);
        let ink = |app: &App, rect: Rect| count_color(app, rect, app.theme.fg);
        // The first line of the left pane is the `Y` by itself; line 71
        // is the tenth of the right pane, and has its cursor.
        assert!(ink(&app, row(&left, 0)) > 0);
        assert!(ink(&app, row(&left, 0)) < ink(&app, row(&left, 1)));
        assert_eq!(
            count_color(&app, row(&right, 9), app.theme.gutter_fg),
            2 * 16
        );
        assert_eq!(count_color(&app, right.text, app.theme.gutter_fg), 2 * 16);
        assert_eq!(
            app.status_line()
                .split("  |  ")
                .nth(1)
                .unwrap()
                .split("   ")
                .next(),
            Some("Ln 2, Col 1")
        );
    }

    #[test]
    fn a_click_in_the_other_pane_takes_the_keys_there_and_the_wheel_does_not() {
        let mut app = app(&long_text());
        press_key(&mut app, SPLIT);
        let left = app.pane_pixel(1).unwrap();
        assert!(app.layout().beside.contains(left.0, left.1));

        // The wheel moves the pane the mouse is over.
        app.handle(Event::MouseMove {
            x: left.0,
            y: left.1,
        });
        assert_eq!(app.pointer(), Pointer::Text);
        wheel(&mut app, 5);
        assert_eq!((app.focus, app.editor().top), (1, 0));
        assert!(
            app.panes_line()
                .contains("left: lines 16 to 37, cursor at 1:1")
        );
        typed(&mut app, "r");
        assert!(
            text(&app).starts_with("rline 1 "),
            "the keys stayed on the right"
        );

        // A click there is a click in the text of that pane.
        let lay = app.layout_of(0);
        let at = (lay.text_x + 3 * 8 + 1, lay.text.y + 2 * 16 + 4);
        click_at(&mut app, at, Button::Left);
        assert_eq!(app.focus, 0);
        assert_eq!((app.editor().top, where_is(&app)), (15, (18, 4)));
        assert!(
            app.panes_line()
                .contains("right: lines 1 to 22, cursor at 1:2")
        );
        typed(&mut app, "l");
        assert!(text(&app).contains("\nlinle 18 "));

        // A double click takes a word there, a line number the line.
        let right = app.pane_pixel(2).unwrap();
        click_at(&mut app, right, Button::Left);
        assert_eq!(app.focus, 1);
        click(&mut app, 3, 2);
        press(&mut app, 3, 2, 2, NONE);
        release(&mut app);
        assert_eq!(selection(&app), "line");
        let lay = app.layout_of(0);
        click_at(&mut app, (lay.gutter.x + 4, lay.text.y + 4), Button::Left);
        assert_eq!(app.focus, 0);
        assert_eq!(
            selection(&app),
            "line 16 abcdefghij".to_string() + &"abcdefghij".repeat(15) + "\n"
        );
        // What was selected on the right is still selected there.
        press_key(&mut app, NEXT_PANE);
        assert_eq!(selection(&app), "line");

        // A click on a scroll bar of the other pane, below its thumb,
        // takes the keys there too and moves that pane a page.
        let lay = app.layout_of(0);
        let top = app.panes_line();
        assert!(top.contains("left: lines 16 to 37"), "{top}");
        click_at(
            &mut app,
            (lay.vbar.x + 4, lay.vbar.bottom() - 4),
            Button::Left,
        );
        assert_eq!((app.focus, app.editor().top), (0, 15 + 22));
        assert!(app.panes_line().contains("right: lines 1 to 22"));
        press_key(&mut app, NEXT_PANE);

        // A drag begun in one pane does not select in the other.
        press(&mut app, 5, 1, 1, NONE);
        press_key(&mut app, NEXT_PANE);
        let before = app.editor().cursor();
        app.handle(Event::MouseMove { x: 100, y: 200 });
        assert_eq!(app.editor().cursor(), before);
    }

    /// Clicks on tab `number` in the row of tabs over `pane`, both from 1.
    fn click_pane_tab(app: &mut App, pane: usize, number: usize) {
        let at = app
            .pane_tab_pixel(pane, number, false)
            .expect("tab is in view");
        click_at(app, at, Button::Left);
    }

    #[test]
    fn each_pane_shows_a_tab_of_its_own() {
        let mut app = app(&long_text());
        app.add_tab(named("b.txt", &long_text()));
        app.add_tab(named("c.txt", "see\n"));
        press_key(&mut app, SPLIT);
        // Split, both panes show the tab there was.
        assert_eq!(
            app.tab_line(),
            "left: [untitled]  b.txt  c.txt; right: [untitled]  b.txt  c.txt"
        );

        // Ctrl+Tab changes the tab of the pane that has the keys, and
        // what is typed goes into the file there.
        key(&mut app, Key::Tab, CTRL);
        key(&mut app, Key::Tab, CTRL);
        assert_eq!(
            app.tab_line(),
            "left: [untitled]  b.txt  c.txt; right: untitled  b.txt  [c.txt]"
        );
        typed(&mut app, "I ");
        assert_eq!(text(&app), "I see\n");
        assert_eq!(
            app.panes_line(),
            "two panes, keys in the right one; left: lines 1 to 22, cursor at 1:1; \
             right: lines 1 to 2, cursor at 1:3"
        );
        // The picture has the long text on the left and the short one on
        // the right, each under its own numbers.
        app.render();
        let (left, right) = (app.layout_of(0), app.layout_of(1));
        let ink = |app: &App, rect: Rect| count_color(app, rect, app.theme.fg);
        assert!(ink(&app, left.text) > 20 * ink(&app, right.text));
        assert!(ink(&app, right.text) > 0);
        assert!(
            count_color(&app, left.gutter, app.theme.gutter_fg)
                > 5 * count_color(&app, right.gutter, app.theme.gutter_fg)
        );

        // The other pane and its file are where they were, and take
        // what is typed there.
        press_key(&mut app, NEXT_PANE);
        assert_eq!((app.focus, app.active), (0, 0));
        typed(&mut app, "A");
        assert!(text(&app).starts_with("Aline 1 "));
        assert_eq!(
            app.tab_line(),
            "left: [untitled *]  b.txt  c.txt *; right: untitled *  b.txt  [c.txt *]"
        );
        // Each file has its own history: Ctrl+Z here leaves the other.
        press_key(&mut app, UNDO);
        assert!(text(&app).starts_with("line 1 "));
        press_key(&mut app, UNDO);
        press_key(&mut app, NEXT_PANE);
        assert_eq!(text(&app), "I see\n");

        // A click on a tab of the other pane's row gives that pane the
        // keys and that tab.
        click_pane_tab(&mut app, 1, 2);
        assert_eq!((app.focus, app.active), (0, 1));
        assert_eq!(
            app.tab_line(),
            "left: untitled  [b.txt]  c.txt *; right: untitled  b.txt  [c.txt *]"
        );
        // And both panes can come to show one file again: the pane that
        // comes to it starts where the other one is in it.
        move_to(&mut app, 5, 1);
        wheel(&mut app, 10);
        click_pane_tab(&mut app, 2, 2);
        assert_eq!((app.focus, app.active, app.editor().top), (1, 1, 30));
        move_to(&mut app, 35, 1);
        wheel(&mut app, 1);
        assert_eq!(
            app.panes_line(),
            "two panes, keys in the right one; left: lines 31 to 52, cursor at 1:1; \
             right: lines 34 to 55, cursor at 1:1"
        );
    }

    #[test]
    fn a_tab_keeps_its_place_in_each_pane_that_has_shown_it() {
        let mut app = app(&long_text());
        app.add_tab(named("b.txt", &long_text()));
        press_key(&mut app, SPLIT);
        // The first tab is in both panes: ten notches down on the right,
        // at the top on the left.
        wheel(&mut app, 10);
        // The right pane goes to the second tab and three notches down.
        key(&mut app, Key::Tab, CTRL);
        wheel(&mut app, 3);
        assert_eq!((app.active, app.editor().top), (1, 9));
        // Back in the first tab it is where it left it, and the left
        // pane is still at the top of that tab.
        key(&mut app, Key::Tab, CTRL);
        assert_eq!((app.active, app.editor().top), (0, 30));
        assert!(app.panes_line().contains("left: lines 1 to 22"));

        // The second tab was in the right pane only, and has the one
        // place: the left pane finds it where the right one left it.
        press_key(&mut app, NEXT_PANE);
        key(&mut app, Key::Tab, CTRL);
        assert_eq!((app.focus, app.active, app.editor().top), (0, 1, 9));
        assert!(!app.editor().has_other());
        // Until both show it: then each has its own.
        wheel(&mut app, 2);
        press_key(&mut app, NEXT_PANE);
        key(&mut app, Key::Tab, CTRL);
        assert_eq!((app.focus, app.active, app.editor().top), (1, 1, 15));
        wheel(&mut app, 5);
        press_key(&mut app, NEXT_PANE);
        assert_eq!(app.editor().top, 15);
        assert!(app.panes_line().contains("right: lines 31 to 52"));

        // A new tab is in the pane that has the keys only.
        key(&mut app, Key::Char('n'), CTRL);
        typed(&mut app, "new");
        assert_eq!(
            app.tab_line(),
            "left: untitled  b.txt  [untitled *]; right: untitled  [b.txt]  untitled *"
        );
        // A cursor goes with what is typed where it is, from either pane.
        press_key(&mut app, NEXT_PANE);
        click_pane_tab(&mut app, 2, 3);
        typed(&mut app, "er");
        key(&mut app, Key::Home, NONE);
        typed(&mut app, "a ");
        press_key(&mut app, NEXT_PANE);
        typed(&mut app, " tab");
        assert_eq!(text(&app), "a newer tab");
        app.render();
    }

    #[test]
    fn a_tab_that_is_closed_is_closed_in_both_panes() {
        let mut app = app_with(&["a.txt", "b.txt", "c.txt", "d.txt"]);
        press_key(&mut app, SPLIT);
        click_pane_tab(&mut app, 1, 2);
        click_pane_tab(&mut app, 2, 4);
        assert_eq!(
            app.tab_line(),
            "left: a.txt  [b.txt]  c.txt  d.txt; right: a.txt  b.txt  c.txt  [d.txt]"
        );
        // A tab that neither shows: both go on with their files.
        let at = app.pane_tab_pixel(2, 1, true).unwrap();
        click_at(&mut app, at, Button::Left);
        assert_eq!(
            app.tab_line(),
            "left: [b.txt]  c.txt  d.txt; right: b.txt  c.txt  [d.txt]"
        );
        assert_eq!((app.focus, text(&app).as_str()), (1, "d.txt"));
        // The tab of the other pane, by the cross in this pane's row:
        // the other pane shows the tab that takes its place.
        let at = app.pane_tab_pixel(2, 1, true).unwrap();
        click_at(&mut app, at, Button::Left);
        assert_eq!(
            app.tab_line(),
            "left: [c.txt]  d.txt; right: c.txt  [d.txt]"
        );
        // The middle button on a tab of the other pane's row closes it
        // and leaves the keys where they are.
        key(&mut app, Key::Char('n'), CTRL);
        let at = app.pane_tab_pixel(1, 3, false).unwrap();
        click_at(&mut app, at, Button::Middle);
        assert_eq!(
            app.tab_line(),
            "left: [c.txt]  d.txt; right: c.txt  [d.txt]"
        );
        assert_eq!(app.focus, 1);
        // Ctrl+W closes the tab of the pane that has the keys.
        key(&mut app, Key::Char('w'), CTRL);
        assert_eq!(app.tab_line(), "left: [c.txt]; right: [c.txt]");
        key(&mut app, Key::Char('w'), CTRL);
        assert_eq!(app.tab_line(), "left: [untitled]; right: [untitled]");
        app.render();
        // One with unsaved changes asks first, in the pane that has the
        // keys.
        typed(&mut app, "x");
        press_key(&mut app, NEXT_PANE);
        key(&mut app, Key::Char('n'), CTRL);
        let at = app.pane_tab_pixel(2, 1, true).unwrap();
        click_at(&mut app, at, Button::Left);
        assert_eq!((app.focus, app.active), (1, 0));
        assert!(app.alarmed());
        assert_eq!(app.tabs.len(), 2);
    }

    #[test]
    fn each_pane_moves_its_own_row_of_tabs() {
        let names: Vec<String> = (1..=12).map(|n| format!("file-{n}.txt")).collect();
        let names: Vec<&str> = names.iter().map(String::as_str).collect();
        let mut app = app_with(&names);
        press_key(&mut app, SPLIT);
        // The last tab on the right: its row moves to show it.
        for _ in 0..11 {
            key(&mut app, Key::Tab, CTRL);
        }
        let lay = app.layout();
        assert!(app.tab_scroll > 0);
        assert_eq!(app.tab_spots()[11].tab.right(), lay.tabs.right());
        assert_eq!(app.aside.tab_scroll, 0);
        assert!(app.pane_tab_pixel(1, 1, false).is_some());
        assert!(app.pane_tab_pixel(1, 12, false).is_none());
        assert!(app.pane_tab_pixel(2, 12, false).is_some());
        assert!(app.pane_tab_pixel(2, 1, false).is_none());
        // The wheel over the other row moves that one, and leaves the
        // keys and the tab of either pane.
        let scroll = app.tab_scroll;
        app.handle(Event::MouseMove {
            x: lay.beside_tabs.x + 5,
            y: lay.beside_tabs.y + 5,
        });
        wheel(&mut app, 2);
        assert!(app.aside.tab_scroll > 0);
        assert_eq!(
            (app.tab_scroll, app.focus, app.active, app.aside.tab),
            (scroll, 1, 11, 0)
        );
        // In the picture each row is cut at the line between the panes.
        app.render();
        assert_eq!(
            count_color(&app, lay.divider, app.theme.tab_edge),
            lay.divider.h as usize
        );
        // A narrower window keeps both tabs in view.
        app.handle(Event::Resize { w: 400, h: 300 });
        let lay = app.layout();
        assert_eq!(app.tab_spots()[11].tab.right(), lay.tabs.right());
        press_key(&mut app, NEXT_PANE);
        let tab = app.tab_spots()[0].tab;
        assert!(tab.x >= app.layout().tabs.x);
    }

    #[test]
    fn the_find_bar_searches_the_file_of_the_pane_that_has_the_keys() {
        let mut app = app(&long_text());
        app.add_tab(named("b.txt", "line 7 is here\nand line 70\n"));
        press_key(&mut app, SPLIT);
        key(&mut app, Key::Tab, CTRL);
        key(&mut app, Key::Char('f'), CTRL);
        keys(&mut app, "line 7");
        app.render();
        let (left, right) = (app.layout_of(0), app.layout_of(1));
        let marks = |app: &App, rect: Rect| {
            count_color(app, rect, app.theme.find_hit)
                + count_color(app, rect, app.theme.find_current)
        };
        // The hits are marked in the file that is searched, not in the
        // other pane's.
        assert!(marks(&app, right.text) > 0);
        assert_eq!(marks(&app, left.text), 0);
        assert!(app.find_line().contains("1 of 2"));
        // With the keys in the other pane, its file is the one searched.
        key(&mut app, Key::Escape, NONE);
        press_key(&mut app, NEXT_PANE);
        key(&mut app, Key::Char('f'), CTRL);
        app.render();
        assert!(marks(&app, left.text) > 0);
        assert_eq!(marks(&app, right.text), 0);
        assert!(app.find_line().contains("11 results"));
    }

    #[test]
    fn a_window_made_whole_again_keeps_the_pane_that_has_the_keys() {
        let mut app = app(&long_text());
        app.add_tab(named("b.txt", &long_text()));
        // The left pane on the second tab, two notches down; the right
        // one on the first, thirty lines down with the cursor in line
        // 40, and with the keys.
        press_key(&mut app, SPLIT);
        press_key(&mut app, NEXT_PANE);
        key(&mut app, Key::Tab, CTRL);
        wheel(&mut app, 2);
        press_key(&mut app, NEXT_PANE);
        wheel(&mut app, 10);
        click(&mut app, 40, 3);
        assert_eq!((app.active, app.focus), (0, 1));

        press_key(&mut app, SPLIT);
        assert_eq!(app.tab_line(), "[untitled]  b.txt");
        assert_eq!((app.editor().top, where_is(&app)), (30, (40, 3)));
        assert_eq!(app.editor().pane(), 0);
        // The other tab, which only the pane that went had shown, is
        // where that pane left it.
        key(&mut app, Key::Tab, CTRL);
        assert_eq!(app.editor().top, 6);
        key(&mut app, Key::Tab, CTRL);

        // Split again, both panes are the one there was.
        press_key(&mut app, SPLIT);
        assert_eq!(
            app.panes_line(),
            "two panes, keys in the right one; left: lines 31 to 52, cursor at 40:3; \
             right: lines 31 to 52, cursor at 40:3"
        );
        // And made whole from the left, the left one stays.
        press_key(&mut app, NEXT_PANE);
        key(&mut app, Key::Home, CTRL);
        press_key(&mut app, SPLIT);
        assert_eq!((app.editor().top, where_is(&app)), (0, (1, 1)));
        assert!(!app.editor().has_other());
    }

    #[test]
    fn what_was_typed_in_one_pane_is_undone_from_either() {
        let mut app = app("one\ntwo\nthree\n");
        press_key(&mut app, SPLIT);
        keys(&mut app, "ab");
        press_key(&mut app, NEXT_PANE);
        key(&mut app, Key::End, CTRL);
        // No pause, and still a step of its own: it is another place.
        keys(&mut app, "cd");
        assert_eq!(text(&app), "abone\ntwo\nthree\ncd");

        press_key(&mut app, UNDO);
        assert_eq!(text(&app), "abone\ntwo\nthree\n");
        // The step before was typed in the other pane: the cursor here
        // goes to where it happened, and the one there goes back with
        // its text.
        press_key(&mut app, UNDO);
        assert_eq!(text(&app), "one\ntwo\nthree\n");
        assert_eq!(where_is(&app), (1, 1));
        press_key(&mut app, NEXT_PANE);
        assert_eq!(where_is(&app), (1, 1));
        press_key(&mut app, REDO);
        press_key(&mut app, REDO);
        assert_eq!(text(&app), "abone\ntwo\nthree\ncd");
        assert_eq!(where_is(&app), (4, 3));
        // Redo puts the cursor of the pane it is done in where the step
        // left the cursor that made it; the other pane, which the undo
        // had left where it was, is again as it was before the undo.
        press_key(&mut app, NEXT_PANE);
        assert_eq!(where_is(&app), (4, 3));

        // Several cursors in one pane, and the cursor of the other
        // between them.
        click(&mut app, 2, 2);
        press_key(&mut app, NEXT_PANE);
        click(&mut app, 1, 1);
        key(&mut app, Key::Down, Mods { alt: true, ..CTRL });
        key(&mut app, Key::Down, Mods { alt: true, ..CTRL });
        keys(&mut app, "//");
        assert_eq!(text(&app), "//abone\n//two\n//three\ncd");
        press_key(&mut app, NEXT_PANE);
        assert_eq!(where_is(&app), (2, 4));
        typed(&mut app, "!");
        assert_eq!(text(&app), "//abone\n//t!wo\n//three\ncd");
    }

    #[test]
    fn undo_in_one_pane_leaves_the_cursor_of_the_other_on_its_text() {
        // Four lines that are the same: only what was done to the text
        // can tell where it was done.
        let mut app = app("top\n........\n........\n........\n........\nPPPPPPPP\nend\n");
        press_key(&mut app, SPLIT);
        // The left pane has its cursor in the last line of dots.
        press_key(&mut app, NEXT_PANE);
        click(&mut app, 5, 4);
        // In the right pane the first of them is copied and pasted, which
        // puts it in above itself, and that is taken back.
        press_key(&mut app, NEXT_PANE);
        click(&mut app, 2, 1);
        key(&mut app, Key::Char('c'), CTRL);
        key(&mut app, Key::Char('v'), CTRL);
        app.render();
        assert_eq!(text(&app).matches("........\n").count(), 5);
        press_key(&mut app, UNDO);
        app.render();
        assert_eq!(text(&app).matches("........\n").count(), 4);
        press_key(&mut app, NEXT_PANE);
        assert_eq!(where_is(&app), (5, 4));

        // The same with the cursor of the left pane put somewhere else
        // between the two: in the line after the dots.
        press_key(&mut app, NEXT_PANE);
        press_key(&mut app, REDO);
        press_key(&mut app, NEXT_PANE);
        assert_eq!(where_is(&app), (6, 4));
        click(&mut app, 7, 3);
        press_key(&mut app, NEXT_PANE);
        press_key(&mut app, UNDO);
        app.render();
        press_key(&mut app, NEXT_PANE);
        assert_eq!(where_is(&app), (6, 3));
        typed(&mut app, "|");
        assert!(text(&app).contains("PP|PPPPPP"));

        // Every hit replaced, and that taken back: the hits above the
        // cursor are each a letter longer, and one is in its own line.
        click(&mut app, 5, 4);
        press_key(&mut app, NEXT_PANE);
        press_key(&mut app, REPLACE);
        keys(&mut app, "....");
        key(&mut app, Key::Tab, NONE);
        keys(&mut app, "-----");
        key(&mut app, Key::Enter, Mods { alt: true, ..CTRL });
        idle(&mut app, 1);
        assert_eq!(text(&app).matches("----------\n").count(), 4);
        key(&mut app, Key::Escape, NONE);
        press_key(&mut app, NEXT_PANE);
        assert_eq!(where_is(&app), (5, 4));
        press_key(&mut app, NEXT_PANE);
        press_key(&mut app, UNDO);
        press_key(&mut app, NEXT_PANE);
        assert_eq!(where_is(&app), (5, 4));
    }

    #[test]
    fn the_find_bar_marks_the_hits_in_both_panes() {
        let mut app = app(&long_text());
        press_key(&mut app, SPLIT);
        // The left pane shows other lines than the right one.
        press_key(&mut app, NEXT_PANE);
        wheel(&mut app, 20);
        press_key(&mut app, NEXT_PANE);
        key(&mut app, Key::Char('f'), CTRL);
        keys(&mut app, "line 7");
        app.render();
        let (left, right) = (app.layout_of(0), app.layout_of(1));
        assert_eq!(left.find, right.find);
        assert_eq!(left.find.w, 640, "the bar is under both panes");
        let cell = 8 * 16;
        // `line 7` on the right, where it is the hit the cursor is at;
        // `line 70` to `line 79` on the left.
        assert_eq!(count_color(&app, right.text, app.theme.find_hit), 0);
        assert!(count_color(&app, right.text, app.theme.find_current) > 0);
        assert_eq!(count_color(&app, left.text, app.theme.find_current), 0);
        let marked = count_color(&app, left.text, app.theme.find_hit);
        assert!(
            marked > 10 * 5 * cell / 2 && marked <= 10 * 6 * cell,
            "{marked}"
        );
        // Enter goes on in the pane that has the keys.
        key(&mut app, Key::Enter, NONE);
        assert_eq!((app.focus, where_is(&app)), (1, (70, 7)));
        assert!(
            app.panes_line()
                .contains("left: lines 61 to 81, cursor at 1:1")
        );
        // The window is split and made whole from the bar as well.
        press_key(&mut app, SPLIT);
        assert_eq!(app.layout().beside.w, 0);
        assert_eq!(where_is(&app), (70, 7));
    }

    /// A text of `lines` lines for the minimap: every tenth is a
    /// comment, the others are code, moved in.
    fn mapped_text(lines: usize) -> String {
        let line = |n: usize| match n % 10 {
            0 => format!("// part {n}"),
            _ => format!("    let x{n} = {n};"),
        };
        (0..lines).map(line).collect::<Vec<_>>().join("\n")
    }

    /// What the mark of what is on screen is drawn in, behind the text
    /// of the minimap.
    fn map_window(theme: &Theme) -> u32 {
        stained(theme.bg, MAP_WINDOW << 24 | theme.bar_thumb)
    }

    fn press_at(app: &mut App, (x, y): (i32, i32)) {
        app.handle(Event::MouseMove { x, y });
        app.handle(Event::MouseDown {
            x,
            y,
            button: Button::Left,
            clicks: 1,
            mods: NONE,
        });
    }

    #[test]
    fn the_minimap_shows_the_whole_text_and_marks_what_is_on_screen() {
        let mut app = app_with(&["a.txt"]);
        app.tabs[0] = named("a.rs", &mapped_text(100));
        app.render();
        let theme = app.theme;
        let map = app.layout().map;
        assert_eq!(map, Rect::new(545, 24, 81, 378));
        assert_eq!(
            app.map_line(),
            "80 by 378, 2 rows a line, lines 1 to 22 at rows 1 to 44"
        );
        assert!(
            !app.maps_pending(),
            "a short text is all drawn with the frame"
        );
        // A line down the left edge; then, a pixel a character, the
        // lines: a comment in its colour at the left, code moved in.
        let font = Font::builtin();
        let ink = |ch: char, colour: u32, lower: bool| {
            let (up, low) = font.halves(ch);
            (if lower { low } else { up } as u32 * 12).min(255) << 24 | colour
        };
        let window = map_window(&theme);
        for y in map.y..map.bottom() {
            assert_eq!(app.canvas.pixel(map.x, y), theme.gutter_bg);
            // Nothing as far right as this: the mark is on the first
            // 22 lines, two rows each, and the background below them.
            let ground = if y < map.y + 44 { window } else { theme.bg };
            assert_eq!(app.canvas.pixel(map.right() - 1, y), ground, "row {y}");
        }
        let x = map.x + 1;
        assert_eq!(
            app.canvas.pixel(x, map.y),
            stained(window, ink('/', theme.comment, false))
        );
        assert_eq!(
            app.canvas.pixel(x, map.y + 100),
            stained(theme.bg, ink('/', theme.comment, false)),
            "line 51"
        );
        assert_eq!(app.canvas.pixel(x, map.y + 102), theme.bg);
        assert_eq!(
            app.canvas.pixel(x + 4, map.y + 103),
            stained(theme.bg, ink('l', theme.keyword, true)),
            "the lower half of the l of let in line 52"
        );
        // The text ends after 200 rows.
        assert_eq!(
            count_color(&app, Rect::new(x, map.y + 200, 80, 178), theme.bg),
            80 * 178
        );
        assert!(count_color(&app, Rect::new(x, map.y + 190, 80, 10), theme.bg) < 80 * 10);

        // The mark goes with the view, and what was typed is in the
        // picture with the next frame.
        wheel(&mut app, 10);
        app.render();
        assert_eq!(
            app.map_line(),
            "80 by 378, 2 rows a line, lines 31 to 52 at rows 61 to 104"
        );
        assert_eq!(app.canvas.pixel(map.right() - 1, map.y + 59), theme.bg);
        assert_eq!(app.canvas.pixel(map.right() - 1, map.y + 60), window);
        assert_eq!(app.canvas.pixel(map.right() - 1, map.y + 103), window);
        assert_eq!(app.canvas.pixel(map.right() - 1, map.y + 104), theme.bg);
        assert_eq!(
            app.canvas.pixel(x, map.y + 2),
            theme.bg,
            "line 2 is moved in"
        );
        key(&mut app, Key::Down, NONE);
        typed(&mut app, "/");
        app.render();
        assert_eq!(app.editor().top, 1, "the cursor was out of view");
        assert_eq!(
            app.canvas.pixel(x, map.y + 2),
            stained(window, ink('/', theme.fg, false))
        );
        // A line more, and every line below it is two rows further down.
        key(&mut app, Key::Enter, NONE);
        app.render();
        assert_eq!(app.canvas.pixel(x, map.y + 100), theme.bg);
        assert_eq!(
            app.canvas.pixel(x, map.y + 102),
            stained(theme.bg, ink('/', theme.comment, false))
        );
        assert!(!app.maps_pending());

        // In the other theme it is drawn in that one's colours.
        press_key(&mut app, (Key::Char('t'), CTRL));
        app.render();
        let dark = app.theme;
        assert_ne!(dark, theme);
        assert_eq!(
            app.canvas.pixel(map.right() - 1, map.y + 2),
            map_window(&dark)
        );
        assert_eq!(app.canvas.pixel(map.right() - 1, map.y + 300), dark.bg);
        assert_eq!(
            app.canvas.pixel(x, map.y + 22),
            stained(map_window(&dark), ink('/', dark.comment, false)),
            "line 12"
        );

        // Zoomed, the text is larger and the minimap is not.
        press_key(&mut app, (Key::Char('='), CTRL));
        app.render();
        assert_eq!(app.layout().map, Rect::new(541, 40, 81, 346));
        assert_eq!(
            app.map_line(),
            "80 by 346, 2 rows a line, lines 2 to 11 at rows 3 to 22"
        );
    }

    #[test]
    fn a_longer_text_has_a_row_a_line_and_a_long_one_lines_that_share_rows() {
        let mut app = app_with(&["a.txt"]);
        app.tabs[0] = named("a.rs", &mapped_text(378));
        app.add_tab(named("b.rs", &mapped_text(379)));
        app.add_tab(named("c.rs", &mapped_text(189)));
        app.add_tab(named("d.rs", &mapped_text(190)));
        app.add_tab(named("e.rs", &mapped_text(3780)));
        let mut lines = Vec::new();
        for tab in 0..5 {
            app.switch_to(tab);
            key(&mut app, Key::End, CTRL);
            app.render_whole();
            lines.push(app.map_line());
        }
        assert_eq!(
            lines,
            [
                "80 by 378, 1 row a line, lines 357 to 378 at rows 357 to 378",
                "80 by 378, 1.0 lines a row, lines 358 to 379 at rows 358 to 378",
                "80 by 378, 2 rows a line, lines 168 to 189 at rows 335 to 378",
                "80 by 378, 1 row a line, lines 169 to 190 at rows 169 to 190",
                "80 by 378, 10.0 lines a row, lines 3759 to 3780 at rows 375 to 378",
            ]
        );
        // Ten lines a row: one comment and nine lines of code, of which
        // four are looked at.
        let theme = app.theme;
        let map = app.layout().map;
        for y in map.y..map.bottom() {
            let ground = if y < map.bottom() - 4 {
                theme.bg
            } else {
                map_window(&theme)
            };
            assert_eq!(app.canvas.pixel(map.right() - 1, y), ground);
            assert_ne!(app.canvas.pixel(map.x + 1, y), ground, "the comment");
            assert_ne!(app.canvas.pixel(map.x + 5, y), ground, "the code");
        }
        key(&mut app, Key::Home, CTRL);
        assert_eq!(
            app.map_line(),
            "80 by 378, 10.0 lines a row, lines 1 to 22 at rows 1 to 4"
        );
    }

    #[test]
    fn a_click_in_the_minimap_brings_that_part_of_the_text_on_screen() {
        let mut app = app_with(&["a.txt"]);
        app.tabs[0] = named("a.rs", &mapped_text(200));
        app.render();
        let map = app.layout().map;
        assert_eq!(
            app.map_line(),
            "80 by 378, 1 row a line, lines 1 to 22 at rows 1 to 22"
        );
        // A press away from the mark brings the mark there by its
        // middle, and with the button held it goes with the mouse.
        let x = map.x + 40;
        press_at(&mut app, (x, map.y + 100));
        assert_eq!(app.editor().top, 89);
        assert_eq!(where_is(&app), (1, 1), "the cursor is where it was");
        assert_eq!(app.pointer(), Pointer::Arrow);
        app.render();
        assert_eq!(
            app.canvas.pixel(map.right() - 1, map.y + 100),
            stained(app.theme.bg, MAP_WINDOW << 24 | app.theme.bar_thumb_held),
            "held, it is darker"
        );
        app.handle(Event::MouseMove { x, y: map.y + 150 });
        assert_eq!(app.editor().top, 139);
        app.handle(Event::MouseMove {
            x: x - 300,
            y: map.y + 20,
        });
        assert_eq!(app.editor().top, 9, "also from beside the minimap");
        app.handle(Event::MouseMove { x, y: map.y - 500 });
        assert_eq!(app.editor().top, 0);
        app.handle(Event::MouseMove { x, y: map.y + 5000 });
        assert_eq!(app.editor().top, 178, "the last line at the bottom");
        app.handle(Event::MouseUp {
            x,
            y: map.y + 5000,
            button: Button::Left,
        });
        app.handle(Event::MouseMove { x, y: map.y + 30 });
        assert_eq!(app.editor().top, 178, "let go, it stays");

        // A press on the mark takes hold of it where it is.
        press_at(&mut app, (x, map.y + 178 + 3));
        assert_eq!(app.editor().top, 178);
        app.handle(Event::MouseMove {
            x,
            y: map.y + 178 + 3 - 60,
        });
        assert_eq!(app.editor().top, 118);
        app.handle(Event::MouseUp {
            x,
            y: map.y + 121,
            button: Button::Left,
        });
        // Below the last row of the text there is its end.
        click_at(&mut app, (x, map.y + 370), Button::Left);
        assert_eq!(app.editor().top, 178);
        // The first column, with the line down the edge, is part of it.
        click_at(&mut app, (map.x, map.y + 11), Button::Left);
        assert_eq!(app.editor().top, 0);
        // Other buttons do nothing, and the wheel moves the text.
        click_at(&mut app, (x, map.y + 300), Button::Right);
        click_at(&mut app, (x, map.y + 300), Button::Middle);
        assert_eq!(app.editor().top, 0);
        app.handle(Event::MouseMove { x, y: map.y + 300 });
        wheel(&mut app, 2);
        assert_eq!(app.editor().top, 6);
        // Typing goes on at the cursor, which is brought back in view.
        press_at(&mut app, (x, map.y + 150));
        typed(&mut app, "x");
        assert!(text(&app).starts_with("x// part 0\n"));
        assert_eq!(app.editor().top, 0);
        app.handle(Event::MouseMove { x, y: map.y + 100 });
        assert_eq!(app.editor().top, 89, "the mark is still held");

        // Where lines share rows: the top, the end, and between them.
        let mut app = app_with(&["a.txt"]);
        app.tabs[0] = named("a.rs", &mapped_text(37_800));
        app.render();
        let rows = (app.editor().rows, app.editor().max_top());
        assert_eq!(rows, (22, 37_778));
        click_at(&mut app, (x, map.bottom() - 1), Button::Left);
        assert_eq!(app.editor().top, 37_778);
        click_at(&mut app, (x, map.y + 189), Button::Left);
        assert!(
            app.editor().top.abs_diff(18_889) <= 100,
            "{}",
            app.editor().top
        );
        // On the mark, nothing moves before the mouse does.
        let top = app.editor().top;
        press_at(&mut app, (x, map.y + 189));
        assert_eq!(app.editor().top, top);
        app.handle(Event::MouseMove { x, y: map.y + 190 });
        assert!(app.editor().top.abs_diff(top + 101) <= 101);
        app.handle(Event::MouseMove { x, y: map.y });
        assert_eq!(app.editor().top, 0);
    }

    #[test]
    fn each_pane_has_its_minimap_and_a_narrow_pane_has_none() {
        let mut app = app_with(&["a.txt"]);
        app.tabs[0] = named("a.rs", &mapped_text(300));
        app.add_tab(named("b.rs", &mapped_text(40)));
        press_key(&mut app, SPLIT);
        app.switch_to(1);
        app.render();
        let (left, right) = (app.layout_of(0).map, app.layout().map);
        assert_eq!((left.w, right.w), (53, 53));
        assert_eq!(
            app.map_line(),
            "left: 52 by 378, 1 row a line, lines 1 to 22 at rows 1 to 22; \
             right: 52 by 378, 2 rows a line, lines 1 to 22 at rows 1 to 44"
        );
        // Each shows its own text: 300 rows on the left, 80 on the right.
        let theme = app.theme;
        let inked = |app: &App, map: Rect, from: i32, to: i32| {
            let rect = Rect::new(map.x + 1, map.y + from, map.w - 1, to - from);
            let grounds = [theme.bg, map_window(&theme)].map(|c| count_color(app, rect, c));
            (rect.w * rect.h) as usize > grounds[0] + grounds[1]
        };
        assert!(inked(&app, left, 290, 300) && !inked(&app, left, 300, 378));
        assert!(inked(&app, right, 70, 80) && !inked(&app, right, 80, 378));
        // The wheel over a minimap moves its pane, and a click in it
        // takes the keys there like a click in the text.
        app.handle(Event::MouseMove {
            x: left.x + 20,
            y: left.y + 200,
        });
        wheel(&mut app, 1);
        assert_eq!(app.focus, 1);
        click_at(&mut app, (left.x + 20, left.y + 200), Button::Left);
        assert_eq!((app.focus, app.active, app.editor().top), (0, 0, 189));
        assert_eq!(
            app.map_line(),
            "left: 52 by 378, 1 row a line, lines 190 to 211 at rows 190 to 211; \
             right: 52 by 378, 2 rows a line, lines 1 to 22 at rows 1 to 44"
        );
        // What is typed on the left is in the picture on the right when
        // both show the one text.
        app.switch_to(1);
        key(&mut app, Key::End, CTRL);
        for _ in 0..10 {
            key(&mut app, Key::Enter, NONE);
        }
        typed(&mut app, "more");
        app.render();
        assert!(inked(&app, right, 98, 100) && !inked(&app, right, 80, 98));
        assert!(inked(&app, left, 98, 100) && !inked(&app, left, 80, 98));

        // Two long files, each made whole in its own minimap by the
        // ticks after the frame.
        let mut long = app_with(&["a.txt"]);
        long.tabs[0] = named("a.rs", &mapped_text(40_000));
        long.add_tab(named("b.rs", &mapped_text(7000).replace("//", "/*")));
        press_key(&mut long, SPLIT);
        long.switch_to(1);
        long.render();
        assert!(!long.maps_pending(), "new in their panes, both are whole");
        for _ in 0..2 {
            key(&mut long, Key::Enter, NONE);
            press_key(&mut long, NEXT_PANE);
        }
        long.render();
        assert!(long.maps[0].pending() && long.maps[1].pending());
        let mut ticks = 0;
        while long.has_work() {
            long.handle(Event::Tick);
            if long.needs_redraw() {
                long.render();
            }
            ticks += 1;
            assert!(ticks < 20, "the pictures are never whole");
        }
        assert!(ticks > 2 && long.tabs.iter().all(|tab| !tab.colours.pending()));
        let both = |app: &mut App| {
            let here = map_pixels(app);
            press_key(app, NEXT_PANE);
            app.render();
            let there = map_pixels(app);
            press_key(app, NEXT_PANE);
            (here, there)
        };
        let made = both(&mut long);
        long.render_whole();
        assert!(made == both(&mut long));
        assert!(made.0 != made.1);
        // Made narrow while its pictures are being made, it has no
        // more to do.
        typed(&mut long, "\n");
        key(&mut long, Key::Enter, NONE);
        long.render();
        assert!(long.maps_pending());
        long.handle(Event::Resize { w: 300, h: 424 });
        long.render();
        assert!(!long.maps_pending());

        // A pane too narrow for one has none, and the text has the room.
        app.handle(Event::Resize { w: 300, h: 424 });
        app.render();
        let (left, right) = (app.layout_of(0), app.layout_of(1));
        assert_eq!((left.map.w, right.map.w), (0, 0));
        assert_eq!(left.text.right(), left.vbar.x);
        assert_eq!(app.map_line(), "left: none; right: none");
        assert_eq!((app.map_pixel(1), app.pane_map_pixel(2, 1)), (None, None));
        assert!(!app.maps_pending());
        // Wide again, they are back.
        app.handle(Event::Resize { w: 640, h: 424 });
        app.render();
        assert!(inked(&app, app.layout().map, 0, 2));
        press_key(&mut app, SPLIT);
        app.render();
        assert_eq!(app.layout().map.w, 81);
        assert_eq!(app.map_pixel(50), Some((545 + 40, 24 + 98)));
        assert_eq!(app.map_pixel(51), None, "the text has 50 lines");
        assert_eq!(app.pane_map_pixel(2, 1), None);
    }

    #[test]
    fn the_picture_of_a_long_text_is_finished_by_the_ticks_after_the_frame() {
        let mut app = app_with(&["a.txt"]);
        app.tabs[0] = named("a.rs", &mapped_text(8000));
        // The picture of a file that the pane has not shown before is
        // made whole with the first frame.
        app.render();
        let whole = map_pixels(&app);
        assert!(!app.maps_pending());
        assert!(whole[80 * 370..].iter().any(|&pixel| pixel != app.theme.bg));
        app.handle(Event::Tick);
        assert!(!app.needs_redraw());

        // Of a longer file the first frame makes what 8,000 lines take
        // to read, and the ticks after it the rest.
        let mut long = app_with(&["a.txt"]);
        long.tabs[0] = named("a.rs", &mapped_text(11_000));
        long.render();
        assert!(long.maps_pending());
        let first = map_pixels(&long);
        assert!(
            first[80 * 250..80 * 260]
                .iter()
                .any(|&pixel| pixel != long.theme.bg)
        );
        assert!(
            first[80 * 300..]
                .iter()
                .all(|&pixel| pixel == long.theme.bg)
        );
        long.handle(Event::Tick);
        assert!(long.needs_redraw() && !long.maps_pending());
        long.render();
        let mut again = app_with(&["a.txt"]);
        again.tabs[0] = named("a.rs", &mapped_text(11_000));
        again.render_whole();
        assert!(map_pixels(&long) == map_pixels(&again));

        // A line more moves every line below it: the frame shows the
        // rows it has not come to as they were, and the ticks do them.
        key(&mut app, Key::Enter, NONE);
        app.render();
        assert!(app.maps_pending() && app.has_work());
        let after = map_pixels(&app);
        assert_ne!(after[..80 * 20], whole[..80 * 20]);
        assert_eq!(after[80 * 30..], whole[80 * 30..]);
        let mut ticks = 0;
        while app.has_work() {
            app.handle(Event::Tick);
            assert!(app.needs_redraw());
            app.render();
            ticks += 1;
        }
        assert_eq!(ticks, 2);
        app.handle(Event::Tick);
        assert!(!app.needs_redraw());
        let mut again = app_with(&["a.txt"]);
        again.tabs[0] = named("a.rs", &format!("\n{}", mapped_text(8000)));
        again.render_whole();
        assert_eq!(map_pixels(&app), map_pixels(&again));
        // A letter typed changes its row and is done with the frame.
        key(&mut app, Key::Up, NONE);
        typed(&mut app, "y");
        app.render();
        assert!(!app.maps_pending());
        assert_ne!(map_pixels(&app)[..80], map_pixels(&again)[..80]);
        assert_eq!(map_pixels(&app)[80..], map_pixels(&again)[80..]);
        // In the other theme all of it is another picture, and is made
        // with the frame.
        let light = map_pixels(&app);
        press_key(&mut app, (Key::Char('t'), CTRL));
        app.render();
        assert!(!app.maps_pending());
        let dark = map_pixels(&app);
        assert!(dark[80 * 370..].iter().any(|&pixel| pixel != app.theme.bg));
        press_key(&mut app, (Key::Char('t'), CTRL));
        app.render();
        assert!(!app.maps_pending());
        assert!(map_pixels(&app) == light && light != dark);
    }

    #[test]
    fn two_panes_are_drawn_in_a_window_of_any_size() {
        let dir = TestDir::new("split-sizes");
        std::fs::write(dir.file("a.txt"), "text").unwrap();
        let mut app = tree_app(&dir, &["a.txt"]);
        keys(
            &mut app,
            "fn main() {\n    let long = \"a line that is longer than a pane\";\n}\n",
        );
        press_key(&mut app, SPLIT);
        key(&mut app, Key::Char('f'), CTRL);
        for scale in 1..=4 {
            app.set_scale(scale);
            for (w, h) in [
                (900, 500),
                (301, 200),
                (120, 90),
                (40, 40),
                (9, 30),
                (2, 2),
                (1, 1),
                (0, 0),
            ] {
                app.handle(Event::Resize { w, h });
                app.render();
                let lay = app.layout();
                for rect in [
                    lay.beside,
                    lay.divider,
                    lay.gutter,
                    lay.text,
                    lay.map,
                    lay.vbar,
                    lay.hbar,
                ] {
                    assert!(rect.w >= 0 && rect.h >= 0, "{rect:?} at {w}x{h}");
                    assert!(
                        rect.x >= 0 && rect.right() <= w.max(0),
                        "{rect:?} at {w}x{h}"
                    );
                }
                assert_eq!(
                    lay.beside.w
                        + lay.divider.w
                        + lay.gutter.w
                        + lay.text.w
                        + lay.map.w
                        + lay.vbar.w,
                    lay.panes.w
                );
                press_key(&mut app, NEXT_PANE);
                wheel(&mut app, 1);
                typed(&mut app, "x");
                app.render();
            }
        }
        // Wide enough, each pane has half of what the file tree leaves.
        app.set_scale(1);
        app.handle(Event::Resize { w: 1000, h: 500 });
        let lay = app.layout();
        assert_eq!(lay.panes.x, lay.panel.right());
        assert_eq!(lay.divider.x, lay.panes.x + (lay.panes.w - 1) / 2);
    }
}
