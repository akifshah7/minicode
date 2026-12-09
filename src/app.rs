//! The editor window: turns input events into editor commands and draws
//! the file tree, the tab bar, the line numbers, the text, the scroll bars
//! and the status line. Each tab is an `Editor`, so it has its own text, cursor and scroll
//! position; one of them is the active tab, which gets the input.
//!
//! Nothing here knows about the real window. Events come in through
//! `handle`, the picture goes out through `canvas`, so the whole editor can
//! run and be tested without a screen.

use crate::canvas::{Canvas, Rect};
use crate::colour::{Painted, SLICE_BYTES};
use crate::document::Document;
use crate::editor::{Editor, Fit, Motion, Pair, Place};
use crate::event::{Button, Event, Key, Mods};
use crate::font::{CELL_H, CELL_W, Font};
use crate::session::{Session, Tab};
use crate::settings::Settings;
use crate::syntax::{self, Lang};
use crate::theme::{self, Source, Theme, Which};
use crate::tree::{Kind, Tree};
use std::ops::Range;
use std::path::{Path, PathBuf};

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
    /// The tab bar along the top.
    pub tabs: Rect,
    pub gutter: Rect,
    /// The text area, including a small margin on its left.
    pub text: Rect,
    /// Where the first shown column starts.
    pub text_x: i32,
    pub vbar: Rect,
    pub hbar: Rect,
    pub corner: Rect,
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
    Text {
        origin: Range<usize>,
        unit: Unit,
    },
    /// Dragging a scroll bar thumb, held `grab` pixels from its start.
    VBar {
        grab: i32,
    },
    HBar {
        grab: i32,
    },
    /// The same for the scroll bar of the file tree.
    TreeBar {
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

/// A file name being typed into the status line for Save As.
struct Prompt {
    text: String,
    /// Byte offset of the caret in `text`.
    caret: usize,
    /// Enter was pressed on the name of a file that exists; pressing it
    /// again replaces that file.
    replace_armed: bool,
}

impl Prompt {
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
}

/// What the last input left waiting for a second, confirming request.
#[derive(Clone, Copy)]
struct Armed {
    quit: bool,
    close: bool,
}

const PROMPT_LABEL: &str = "Save as: ";
const PROMPT_HINT: &str = "Enter saves, Esc cancels";
/// Longer file names are cut to this many characters on their tab.
const TAB_NAME_MAX: usize = 28;
/// Width of the file tree in character cells, window permitting.
const TREE_CELLS: i32 = 28;
/// Cells a row of the tree moves right for each folder it is inside.
const TREE_INDENT: i32 = 2;
const BLINK_MS: u64 = 530;
const AUTOSCROLL_MS: u64 = 50;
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
    scale: i32,
    width: i32,
    height: i32,
    /// What this program last copied, in case the system clipboard is unavailable.
    copied: String,
    /// That copy was whole lines taken with nothing selected, which paste
    /// puts back as whole lines.
    copied_lines: bool,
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
    /// The file tree, if a folder was given to show.
    tree: Option<Tree>,
    tree_shown: bool,
    /// The row of the tree that was clicked last, to tell a double click.
    tree_clicked: Option<usize>,
    /// The syntax colours of the lines last drawn; kept for its storage.
    painted: Painted,
    dirty: bool,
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
            scale: 1,
            width,
            height,
            copied: String::new(),
            copied_lines: false,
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
            tree: None,
            tree_shown: false,
            tree_clicked: None,
            painted: Painted::default(),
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
                    place: ed.place(),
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
        // The room for the text depends on the tab: the line numbers of a
        // longer text are wider.
        let active = std::mem::replace(&mut self.active, index);
        self.sync_view();
        let fit = self.editor_mut().restore_place(place);
        self.active = active;
        self.sync_view();
        self.dirty = true;
        fit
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
        self.reveal_tab();
        self.dirty = true;
    }

    pub fn layout(&self) -> Layout {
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
        let tabs = Rect::new(x, 0, w, (lh + 8).min(status.y));
        let body_y = tabs.bottom();
        let body_h = status.y - body_y;

        let digits = self.editor().doc.text.line_count().to_string().len().max(3) as i32;
        let gutter_w = ((digits + 2) * cw).min(w);
        let vbar_w = bar.min(w - gutter_w);
        let hbar_h = bar.min(body_h);
        let text = Rect::new(x + gutter_w, body_y, w - gutter_w - vbar_w, body_h - hbar_h);
        Layout {
            panel,
            tree_head: Rect::new(0, 0, panel_w, tabs.h),
            // The last column of the panel is the line that divides it
            // from the rest.
            tree_list: Rect::new(0, body_y, (panel_w - 1).max(0), body_h),
            tabs,
            gutter: Rect::new(x, body_y, gutter_w, body_h),
            text,
            text_x: text.x + cw / 2,
            vbar: Rect::new(text.right(), body_y, vbar_w, text.h),
            hbar: Rect::new(text.x, text.bottom(), text.w, hbar_h),
            corner: Rect::new(text.right(), text.bottom(), vbar_w, hbar_h),
            status,
        }
    }

    /// Tells the active tab how many whole lines and columns the text area holds.
    fn sync_view(&mut self) {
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
        self.sync_view();
        self.editor_mut().scroll_by(0, 0);
        self.reveal_tab();
        self.clamp_tree();
        self.dirty = true;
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
        let lay = self.layout();
        let (cw, lh) = (self.cell_w(), self.line_h());
        let mut x = lay.tabs.x - self.tab_scroll;
        self.tabs
            .iter()
            .map(|ed| {
                let cells = App::tab_name(&ed.doc).chars().count() as i32 + 6;
                let tab = Rect::new(x, lay.tabs.y, cells * cw, lay.tabs.h);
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
        let spots = self.tab_spots();
        let spot = spots.get(number.checked_sub(1)?)?;
        let x = if close {
            spot.close.x + spot.close.w / 2
        } else {
            spot.tab.x + self.cell_w()
        };
        let y = spot.tab.y + spot.tab.h / 2;
        self.layout().tabs.contains(x, y).then_some((x, y))
    }

    /// The tab bar as text, for scripts: the names in order, the active one
    /// in brackets, a star on those with unsaved changes.
    pub fn tab_line(&self) -> String {
        let names: Vec<String> = self
            .tabs
            .iter()
            .enumerate()
            .map(|(i, ed)| {
                let star = if ed.doc.modified { " *" } else { "" };
                let name = format!("{}{star}", ed.doc.name());
                if i == self.active {
                    format!("[{name}]")
                } else {
                    name
                }
            })
            .collect();
        names.join("  ")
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
        if self.layout().text.contains(self.mouse.0, self.mouse.1) {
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
        if self.autoscrolling() {
            Some(AUTOSCROLL_MS)
        } else if self.blink {
            Some(BLINK_MS - self.now_ms.saturating_sub(self.last_input_ms) % BLINK_MS)
        } else {
            None
        }
    }

    pub fn needs_redraw(&self) -> bool {
        self.dirty
    }

    /// How many bytes of text have been read for colouring and for the
    /// typing help so far, in all tabs; for timing reports.
    pub fn colour_read(&self) -> u64 {
        self.tabs.iter().map(|tab| tab.colours.read).sum()
    }

    /// There is colouring left to do in the tab in front, which each
    /// `Tick` does a slice of: the window should not sleep but come back
    /// for the next slice as soon as it has looked for input.
    pub fn has_work(&self) -> bool {
        self.editor().colours.pending()
    }

    fn caret_on(&self) -> bool {
        !self.blink || (self.now_ms.saturating_sub(self.last_input_ms) / BLINK_MS).is_multiple_of(2)
    }

    /// A text selection is being dragged with the mouse outside the whole
    /// lines and columns in view. A line cut off by the bottom edge counts
    /// as outside, so that dragging onto it brings it in.
    fn autoscrolling(&self) -> bool {
        let lay = self.layout();
        let ed = self.editor();
        let whole = Rect::new(
            lay.text_x,
            lay.text.y,
            ed.cols as i32 * self.cell_w(),
            ed.rows as i32 * self.line_h(),
        );
        matches!(self.drag, Drag::Text { .. }) && !whole.contains(self.mouse.0, self.mouse.1)
    }

    // ---- input ------------------------------------------------------------

    pub fn handle(&mut self, event: Event) {
        self.sync_view();
        match event {
            Event::Key { key, mods } => {
                let armed = self.begin_input();
                if self.prompt.is_some() {
                    self.prompt_key(key, mods);
                } else {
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
                        prompt.insert(&text);
                    }
                    None => self.editor_mut().type_text(&text),
                }
            }
            Event::MouseDown {
                x,
                y,
                button,
                clicks,
                mods,
            } => {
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
                match button {
                    Button::Left => self.mouse_down(x, y, clicks, mods, armed),
                    Button::Middle => {
                        if let Some((index, _)) = self.tab_at(x, y) {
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
                self.mouse_drag(true);
            }
            Event::Wheel { dx, dy, mods } => {
                if mods.ctrl {
                    self.set_scale(self.scale + dy.signum());
                } else if self.layout().panel.contains(self.mouse.0, self.mouse.1) {
                    // Over the file tree the wheel moves its rows.
                    if let Some(tree) = &mut self.tree {
                        let top = tree.top as i64 - (dy * WHEEL_LINES) as i64;
                        tree.top = top.max(0) as usize;
                    }
                    self.clamp_tree();
                } else if self.layout().tabs.contains(self.mouse.0, self.mouse.1) {
                    // Over the tab bar the wheel moves the row of tabs.
                    let by = (dx - dy) * WHEEL_COLS * self.cell_w();
                    self.tab_scroll = (self.tab_scroll + by).clamp(0, self.max_tab_scroll());
                } else if mods.shift {
                    self.editor_mut().scroll_by(0, (-dy * WHEEL_COLS) as isize);
                } else {
                    self.editor_mut()
                        .scroll_by((-dy * WHEEL_LINES) as isize, (dx * WHEEL_COLS) as isize);
                }
            }
            Event::Resize { w, h } => {
                self.width = w;
                self.height = h;
                self.sync_view();
                self.editor_mut().scroll_by(0, 0);
                self.reveal_tab();
                self.clamp_tree();
            }
            Event::Redraw => {}
            Event::Tick => {
                // What a line starts inside of is worked out ahead for
                // the whole text, so that a jump to any part of it finds
                // its colours ready. Nothing in view changes by it.
                let ed = &mut self.tabs[self.active];
                ed.colours.catch_up(&ed.doc, SLICE_BYTES);
                if self.autoscrolling()
                    && self.now_ms.saturating_sub(self.last_autoscroll_ms) >= AUTOSCROLL_MS
                {
                    self.last_autoscroll_ms = self.now_ms;
                    self.mouse_drag(false);
                } else if self.caret_on() == self.caret_drawn {
                    return;
                }
            }
            Event::CloseRequest => {
                self.prompt = None;
                let armed = self.quit_armed;
                self.ask_to_quit(armed);
            }
        }
        self.dirty = true;
    }

    /// Common start of anything the user does on purpose. Returns what was
    /// waiting to be confirmed; anything but the confirmation cancels it.
    fn begin_input(&mut self) -> Armed {
        self.last_input_ms = self.now_ms;
        self.message.clear();
        Armed {
            quit: std::mem::take(&mut self.quit_armed),
            close: std::mem::take(&mut self.close_armed),
        }
    }

    fn key(&mut self, key: Key, mods: Mods, armed: Armed) {
        if mods.alt {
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
            Key::Escape => ed.collapse(),
            Key::Char('=' | '+') if ctrl => self.set_scale(self.scale + 1),
            Key::Char('-') if ctrl => self.set_scale(self.scale - 1),
            Key::Char('0') if ctrl => self.set_scale(1),
            Key::Char('s') if ctrl && shift => self.ask_save_as(),
            Key::Char('z') if ctrl && shift => self.redo(),
            Key::Char('/') if ctrl => {
                if !ed.toggle_comment() {
                    self.note("Plain text has no comments to make of these lines");
                }
            }
            Key::Char(c) if ctrl && !shift => match c {
                'a' => ed.select_all(),
                'c' => self.copy(),
                'x' => self.cut(),
                'v' => self.paste(),
                's' => self.save(),
                'z' => self.undo(),
                'y' => self.redo(),
                'n' => self.new_tab(),
                'b' => self.toggle_tree(),
                't' => self.switch_theme(),
                'w' => self.close_tab(self.active, armed.close),
                'q' => self.ask_to_quit(armed.quit),
                _ => {}
            },
            _ => {}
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

    /// Ctrl+T: the other theme. The theme file is read again for it, so
    /// that this is also how a change made to the file comes into the
    /// window, and the choice is kept for the next start at once.
    fn switch_theme(&mut self) {
        self.which_theme = self.which_theme.other();
        self.read_themes();
        let kept = match &self.settings_file {
            Some(file) => Settings {
                theme: self.which_theme,
            }
            .save(file),
            None => Ok(()),
        };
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

    /// Makes tab `index` the active one. The tab left behind keeps its
    /// cursor and scroll position, since those live in its `Editor`.
    pub fn switch_to(&mut self, index: usize) {
        if index != self.active {
            // What is typed after coming back is a new step of undo.
            self.editor_mut().seal_undo();
            self.active = index;
            self.drag = Drag::None;
            self.sync_view();
            // The window may have changed size since this tab was in front.
            self.editor_mut().scroll_by(0, 0);
        }
        self.reveal_tab();
        self.dirty = true;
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
            self.warn(format!(
                "Unsaved changes in {}: Ctrl+S saves, Ctrl+W again closes it without saving",
                self.tabs[index].doc.name()
            ));
            return;
        }
        self.tabs.remove(index);
        if self.tabs.is_empty() {
            self.tabs.push(Editor::new(Document::empty()));
        }
        // Closing the active tab moves to the one that takes its place.
        let next = if index < self.active {
            self.active - 1
        } else {
            self.active.min(self.tabs.len() - 1)
        };
        self.active = next;
        self.drag = Drag::None;
        self.sync_view();
        self.reveal_tab();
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
                if front.path.is_none() && !front.modified && front.text.len() == 0 {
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

    // ---- the file name prompt ---------------------------------------------

    /// Asks in the status line for a file name to save the active tab
    /// under, starting from the one it has.
    fn ask_save_as(&mut self) {
        let text = match &self.editor().doc.path {
            Some(path) => path.to_string_lossy().into_owned(),
            None => String::new(),
        };
        self.prompt = Some(Prompt {
            caret: text.len(),
            text,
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
            Key::Left => prompt.caret = prompt.step(false),
            Key::Right => prompt.caret = prompt.step(true),
            Key::Home => prompt.caret = 0,
            Key::End => prompt.caret = prompt.text.len(),
            Key::Backspace => {
                let from = prompt.step(false);
                prompt.text.replace_range(from..prompt.caret, "");
                prompt.caret = from;
            }
            Key::Delete => {
                let to = prompt.step(true);
                prompt.text.replace_range(prompt.caret..to, "");
            }
            _ if paste => {
                let text = self.clipboard.get().unwrap_or_else(|| self.copied.clone());
                // A file name is one line.
                let line = text.lines().next().unwrap_or("");
                let clean: String = line.chars().filter(|c| !c.is_control()).collect();
                prompt.insert(&clean);
            }
            _ => {}
        }
    }

    /// Enter in the prompt: saves the active tab under the name typed,
    /// which becomes its file. The prompt stays open when that fails, so
    /// the name can be corrected.
    fn save_as(&mut self, replace_armed: bool) {
        let Some(prompt) = &self.prompt else {
            return;
        };
        let typed = prompt.text.trim().to_string();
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
                self.reveal_tab();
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
            Some(lines) => self.take_lines(&lines, "Copied"),
            None => {
                let text = self.editor().selected_text().unwrap_or_default();
                self.put_on_clipboard(text, false);
            }
        }
    }

    fn cut(&mut self) {
        match self.editor().caret_lines() {
            Some(lines) => {
                self.take_lines(&lines, "Cut");
                self.editor_mut().delete_lines(lines);
            }
            None => {
                self.copy();
                self.editor_mut().delete_selected();
            }
        }
    }

    /// Puts whole lines on the clipboard and says which, since nothing on
    /// screen shows what was taken.
    fn take_lines(&mut self, lines: &[Range<usize>], verb: &str) {
        let text = self.editor().lines_text(lines);
        if text == "\n" {
            // An empty line is not worth losing the clipboard for.
            return;
        }
        match lines {
            [one] => {
                let line = self.editor().doc.text.byte_to_line(one.start);
                self.note(format!("{verb} line {}", grouped(line as u64 + 1)));
            }
            _ => self.note(format!("{verb} {} lines", lines.len())),
        }
        self.put_on_clipboard(text, true);
    }

    fn put_on_clipboard(&mut self, text: String, whole_lines: bool) {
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
        if self.copied_lines && text == self.copied {
            self.editor_mut().insert_lines(&text);
        } else {
            self.editor_mut().insert(&text);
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
            self.warn("Unsaved changes: Ctrl+S saves, Ctrl+Q again quits without saving");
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
            "Unsaved changes in {}: Ctrl+Q again quits without saving",
            names.join(", ")
        ));
    }

    fn mouse_down(&mut self, x: i32, y: i32, clicks: u8, mods: Mods, armed: Armed) {
        let lay = self.layout();
        if let Some((index, on_close)) = self.tab_at(x, y) {
            if on_close {
                self.close_tab(index, armed.close);
            } else {
                self.switch_to(index);
            }
        } else if lay.tabs.contains(x, y) {
            // The empty part of the tab bar.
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
            self.drag = Drag::Text { origin, unit };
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
            Drag::Text { unit, .. } => {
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
            Drag::TreeBar { grab } => {
                let fit = self.tree_fit();
                if let (Some(bar), Some(tree)) = (self.tree_bar(), &mut self.tree) {
                    tree.top = thumb_to_pos(bar.h, fit, tree.rows.len(), y - bar.y - grab);
                }
            }
        }
    }

    /// Selects from where the drag started to the unit under `at`.
    fn select_towards(&mut self, at: usize) {
        let Drag::Text { origin, unit } = &self.drag else {
            return;
        };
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
        self.editor_mut().select(anchor, head);
    }

    // ---- drawing ----------------------------------------------------------

    /// The two ends of the status line: the file name (starred when there
    /// are unsaved changes), and the cursor position with the facts about
    /// the file.
    fn status_words(&self) -> (String, String) {
        let ed = self.editor();
        let doc = &ed.doc;
        let name = format!("{}{}", doc.name(), if doc.modified { " *" } else { "" });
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
            "   {} line{}   {}   {}",
            grouped(lines as u64),
            if lines == 1 { "" } else { "s" },
            doc.encoding.label(),
            doc.line_end_label()
        ));
        if let Some(lang) = Lang::of(doc.path.as_deref(), &doc.text) {
            right.push_str(&format!("   {}", lang.name()));
        }
        (name, right)
    }

    /// The status line as text: what is on its left, a bar, what is on its right.
    pub fn status_line(&self) -> String {
        let (name, right) = self.status_words();
        if let Some(prompt) = &self.prompt {
            let words = if self.message.is_empty() {
                PROMPT_HINT
            } else {
                &self.message
            };
            format!("{PROMPT_LABEL}{}  |  {words}", prompt.text)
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

    /// Draws the whole window into `canvas`.
    pub fn render(&mut self) {
        self.sync_view();
        self.editor_mut().scroll_by(0, 0);
        let lay = self.layout();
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
        let (name, right) = self.status_words();
        let spots = self.tab_spots();
        self.clamp_tree();
        let tree_bar = self.tree_bar();
        let tree_hover = self.tree_row_at(self.mouse.0, self.mouse.1);
        let tree_fit = self.tree_fit();
        let held_tree = matches!(self.drag, Drag::TreeBar { .. });
        let shown_tree = self.tree_shown;
        let App {
            canvas,
            tabs,
            active,
            font,
            theme,
            message,
            alarm,
            prompt,
            mouse,
            tree,
            painted,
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
                        // Pointing down when open, right when closed.
                        let rows = if open { 4 } else { 7i32 };
                        for r in 0..rows {
                            let (dx, dy, len) = if open {
                                (r, 7 + r, 7 - 2 * r)
                            } else {
                                (2, 5 + r, 4 - (3 - r).abs())
                            };
                            canvas.fill(
                                Rect::new(x + dx * scale, y + dy * scale, len * scale, scale),
                                theme.tab_fg,
                            );
                        }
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

        // Tabs: the active one is joined to the text below it, the others
        // sit on the bar. A dot before the name marks unsaved changes.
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
                canvas.fill(Rect::new(tab.x, tab.y, tab.w, 2 * scale), theme.tab_accent);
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
            let color = if line == cursor_line {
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

        let mut widest = editor.widest;
        for row in 0..shown_rows {
            let line = top + row;
            if line >= line_count {
                break;
            }
            let y = lay.text.y + row as i32 * lh;
            if line == cursor_line {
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
                        if let Some(pair) = pair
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
            }
        }
        editor.widest = widest;

        // Cursors: a bar in the gap before the character. While a file name
        // is being typed the only cursor shown is the one in the prompt.
        if caret_on && prompt.is_none() {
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
                        theme.caret,
                    );
                }
            }
        }

        // Scroll bars.
        canvas.reset_clip();
        canvas.fill(lay.vbar, theme.bar_track);
        canvas.fill(lay.hbar, theme.bar_track);
        canvas.fill(lay.corner, theme.bar_track);
        if line_count > editor.rows {
            let (off, len) = thumb(lay.vbar.h, editor.rows, line_count, top);
            let color = if held_v {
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
            let color = if held_h {
                theme.bar_thumb_held
            } else {
                theme.bar_thumb
            };
            canvas.fill(
                Rect::new(lay.hbar.x + off, lay.hbar.y + 2, len, lay.hbar.h - 4),
                color,
            );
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
            let asked = format!("{PROMPT_LABEL}{}", prompt.text);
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
            let caret_cell = PROMPT_LABEL.len() + prompt.text[..prompt.caret].chars().count();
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
        let message_wins = !message.is_empty() && left_cells as i32 * cw > right_x;
        let mut shown = message.clone();
        let mut show_name = true;
        if message_wins {
            // Still too long for the whole line: the file name goes next, and
            // as a last resort the end of the message, visibly cut.
            show_name = left_cells - 3 <= room;
            shown = cut_to(&shown, room);
        } else {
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
    use crate::document::tests::TestDir;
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
        assert_eq!(lay.text, Rect::new(40, 24, 586, 364));
        assert_eq!(lay.vbar, Rect::new(626, 24, 14, 364));
        assert_eq!(lay.hbar, Rect::new(40, 388, 586, 14));
        assert_eq!(lay.status, Rect::new(0, 402, 640, 22));
        assert_eq!((app.editor().rows, app.editor().cols), (22, 72));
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
        assert!(app.message.starts_with("Unsaved changes"));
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
            203 - 72,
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
        assert_eq!(app.editor().left, app.editor().max_left() - 72);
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
        assert_eq!((app.editor().rows, app.editor().cols), (10, 33));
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
            "Unsaved changes in a.txt: Ctrl+S saves, Ctrl+W again closes it without saving"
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
        assert!(app.message.starts_with("Unsaved changes in c.txt"));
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
        assert!(app.message.starts_with("Unsaved changes in a.txt"));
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
    fn quitting_asks_about_unsaved_changes_in_any_tab() {
        let mut app = app_with(&["a.txt", "b.txt", "c.txt", "d.txt", "e.txt"]);
        key(&mut app, Key::Tab, CTRL);
        typed(&mut app, "x");
        key(&mut app, Key::Tab, CTRL);
        key(&mut app, Key::Char('q'), CTRL);
        assert!(!app.quit, "the unsaved tab is not the one in front");
        assert_eq!(
            app.message,
            "Unsaved changes in b.txt: Ctrl+Q again quits without saving"
        );
        for _ in 0..3 {
            typed(&mut app, "x");
            key(&mut app, Key::Tab, CTRL);
        }
        key(&mut app, Key::Char('q'), CTRL);
        assert_eq!(
            app.message,
            "Unsaved changes in b.txt, c.txt, d.txt, 1 more: Ctrl+Q again quits without saving"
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
        while app.prompt.as_ref().is_some_and(|p| !p.text.is_empty()) {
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
        let name = |app: &App| app.prompt.as_ref().unwrap().text.clone();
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
        assert!(app.message.starts_with("Unsaved changes"));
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
        assert_eq!(lay.text, Rect::new(264, 24, 362, 364));
        assert_eq!(lay.status, before.status, "the status line keeps its width");
        assert_eq!((app.editor().rows, app.editor().cols), (22, 44));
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
        assert_eq!(app.editor().cols, 72);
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
        assert_eq!(app.prompt.as_ref().unwrap().text, "name");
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

    #[test]
    fn the_rest_of_a_big_file_is_coloured_tick_by_tick_without_redrawing() {
        let text = crate::colour::tests::rust_text(8000);
        let mut app = app_with(&["a.txt"]);
        app.tabs[0] = named("big.rs", &text);
        app.add_tab(named("b.txt", "plain"));
        app.render();
        // The first picture read the lines in view and no more.
        assert!(app.colour_read() < 4000, "{}", app.colour_read());
        assert!(app.has_work());
        let mut ticks = 0;
        while app.has_work() {
            app.handle(Event::Tick);
            ticks += 1;
            assert!(!app.needs_redraw(), "work in the background draws nothing");
            assert!(app.colour_read() < (ticks + 1) * (SLICE_BYTES as u64 + 8000));
        }
        assert_eq!(ticks as usize, text.len() / SLICE_BYTES + 1);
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
            Ok(Settings { theme: Which::Dark })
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
}
