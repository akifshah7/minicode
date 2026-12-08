//! The editor window: turns input events into editor commands and draws
//! the line numbers, the text, the scroll bars and the status line.
//!
//! Nothing here knows about the real window. Events come in through
//! `handle`, the picture goes out through `canvas`, so the whole editor can
//! run and be tested without a screen.

use crate::canvas::{Canvas, Rect};
use crate::editor::{Editor, Motion};
use crate::event::{Button, Event, Key, Mods};
use crate::font::{CELL_H, CELL_W, Font};
use std::ops::Range;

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

pub struct Theme {
    pub bg: u32,
    pub fg: u32,
    pub current_line: u32,
    pub selection: u32,
    pub caret: u32,
    pub gutter_bg: u32,
    pub gutter_fg: u32,
    pub gutter_current: u32,
    pub bar_track: u32,
    pub bar_thumb: u32,
    pub bar_thumb_held: u32,
    pub status_bg: u32,
    pub status_fg: u32,
    pub status_note: u32,
    pub status_alarm: u32,
    pub status_edge: u32,
}

impl Theme {
    pub fn light() -> Theme {
        Theme {
            bg: 0xFFFFFF,
            fg: 0x1A1A1A,
            current_line: 0xEEF2FB,
            selection: 0xA9CDF5,
            caret: 0x000000,
            gutter_bg: 0xE8E8E8,
            gutter_fg: 0x7A7A7A,
            gutter_current: 0x1A1A1A,
            bar_track: 0xF1F1F1,
            bar_thumb: 0xC2C2C2,
            bar_thumb_held: 0x8F8F8F,
            status_bg: 0xE8E8E8,
            status_fg: 0x1A1A1A,
            status_note: 0x1F5A99,
            status_alarm: 0xB3261E,
            status_edge: 0xC8C8C8,
        }
    }
}

/// Where each part of the window is, in pixels.
#[derive(Clone, Copy, Debug)]
pub struct Layout {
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
}

const BLINK_MS: u64 = 530;
const AUTOSCROLL_MS: u64 = 50;
const WHEEL_LINES: i32 = 3;
const WHEEL_COLS: i32 = 6;
const MAX_SCALE: i32 = 4;
/// Above this many selected bytes the status line shows the size in bytes
/// instead of counting characters on every frame.
const COUNT_LIMIT: usize = 64 * 1024;

pub struct App {
    pub editor: Editor,
    pub canvas: Canvas,
    pub clipboard: Box<dyn Clipboard>,
    /// Whether the cursor blinks. Off for scripts, so pictures do not depend on timing.
    pub blink: bool,
    pub quit: bool,
    font: Font,
    theme: Theme,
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
    dirty: bool,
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
            editor,
            canvas: Canvas::new(width, height),
            clipboard,
            blink: true,
            quit: false,
            font: Font::builtin(),
            theme: Theme::light(),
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
            dirty: true,
        };
        app.sync_view();
        app
    }

    /// Shows `text` in the status line until the next key press or click.
    fn note(&mut self, text: impl Into<String>) {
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

    #[cfg(test)]
    pub fn scale(&self) -> i32 {
        self.scale
    }

    pub fn set_scale(&mut self, scale: i32) {
        self.scale = scale.clamp(1, MAX_SCALE);
        self.sync_view();
        self.editor.reveal_cursor();
        self.dirty = true;
    }

    pub fn layout(&self) -> Layout {
        let (cw, lh) = (self.cell_w(), self.line_h());
        let (w, h) = (self.width.max(0), self.height.max(0));
        let bar = 10 + 4 * self.scale;
        let status_h = (lh + 6).min(h);
        let status = Rect::new(0, h - status_h, w, status_h);
        let body_h = status.y;

        let digits = self.editor.doc.text.line_count().to_string().len().max(3) as i32;
        let gutter_w = ((digits + 2) * cw).min(w);
        let vbar_w = bar.min(w - gutter_w);
        let hbar_h = bar.min(body_h);
        let text = Rect::new(gutter_w, 0, w - gutter_w - vbar_w, body_h - hbar_h);
        Layout {
            gutter: Rect::new(0, 0, gutter_w, body_h),
            text,
            text_x: text.x + cw / 2,
            vbar: Rect::new(text.right(), 0, vbar_w, text.h),
            hbar: Rect::new(text.x, text.bottom(), text.w, hbar_h),
            corner: Rect::new(text.right(), text.bottom(), vbar_w, hbar_h),
            status,
        }
    }

    /// Tells the editor how many whole lines and columns the text area holds.
    fn sync_view(&mut self) {
        let lay = self.layout();
        self.editor.rows = (lay.text.h / self.line_h()) as usize;
        self.editor.cols = ((lay.text.right() - lay.text_x).max(0) / self.cell_w()) as usize;
    }

    /// The text position at a pixel: the nearest gap between characters,
    /// or with `under` the character the pixel is on. With `within_view` a
    /// pixel outside the text area counts as the nearest one inside it.
    fn offset_at_pixel(&self, x: i32, y: i32, under: bool, within_view: bool) -> usize {
        let lay = self.layout();
        let (cw, lh) = (self.cell_w(), self.line_h());
        let ed = &self.editor;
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
        let ed = &self.editor;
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
            self.editor.rows,
            self.editor.doc.text.line_count(),
            self.editor.top,
        )
    }

    fn hthumb(&self, lay: &Layout) -> (i32, i32) {
        thumb(
            lay.hbar.w,
            self.editor.cols,
            self.editor.content_cols(),
            self.editor.left,
        )
    }

    // ---- what the window around us needs to know ---------------------------

    pub fn title(&self) -> String {
        let doc = &self.editor.doc;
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

    fn caret_on(&self) -> bool {
        !self.blink || (self.now_ms.saturating_sub(self.last_input_ms) / BLINK_MS).is_multiple_of(2)
    }

    /// A text selection is being dragged with the mouse outside the whole
    /// lines and columns in view. A line cut off by the bottom edge counts
    /// as outside, so that dragging onto it brings it in.
    fn autoscrolling(&self) -> bool {
        let lay = self.layout();
        let ed = &self.editor;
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
                self.key(key, mods, armed);
            }
            Event::Text(text) => {
                self.begin_input();
                let text: String = text.chars().filter(|c| !c.is_control()).collect();
                if !text.is_empty() {
                    self.editor.insert(&text);
                }
            }
            Event::MouseDown {
                x,
                y,
                button,
                clicks,
                mods,
            } => {
                self.begin_input();
                self.mouse = (x, y);
                if button == Button::Left {
                    self.mouse_down(x, y, clicks, mods);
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
                } else if mods.shift {
                    self.editor.scroll_by(0, (-dy * WHEEL_COLS) as isize);
                } else {
                    self.editor
                        .scroll_by((-dy * WHEEL_LINES) as isize, (dx * WHEEL_COLS) as isize);
                }
            }
            Event::Resize { w, h } => {
                self.width = w;
                self.height = h;
                self.sync_view();
                self.editor.scroll_by(0, 0);
            }
            Event::Redraw => {}
            Event::Tick => {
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
                let armed = self.quit_armed;
                self.ask_to_quit(armed);
            }
        }
        self.dirty = true;
    }

    /// Common start of anything the user does on purpose. Returns whether a
    /// quit was waiting to be confirmed.
    fn begin_input(&mut self) -> bool {
        self.last_input_ms = self.now_ms;
        self.message.clear();
        std::mem::take(&mut self.quit_armed)
    }

    fn key(&mut self, key: Key, mods: Mods, quit_armed: bool) {
        if mods.alt {
            return;
        }
        let (ctrl, shift) = (mods.ctrl, mods.shift);
        let ed = &mut self.editor;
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
            Key::Tab if !ctrl && !shift => {
                // Indenting whole lines is not there yet. Until it is, Tab must
                // not replace several selected lines with a single tab.
                if ed.selected_text().is_some_and(|text| text.contains('\n')) {
                    self.note(
                        "Tab over several selected lines does nothing yet (indenting is planned)",
                    );
                } else {
                    ed.insert("\t");
                }
            }
            Key::Insert if ctrl => self.copy(),
            Key::Insert if shift => self.paste(),
            Key::Escape => ed.collapse(),
            Key::Char('=' | '+') if ctrl => self.set_scale(self.scale + 1),
            Key::Char('-') if ctrl => self.set_scale(self.scale - 1),
            Key::Char('0') if ctrl => self.set_scale(1),
            Key::Char(c) if ctrl && !shift => match c {
                'a' => ed.select_all(),
                'c' => self.copy(),
                'x' => self.cut(),
                'v' => self.paste(),
                's' => self.save(),
                'q' => self.ask_to_quit(quit_armed),
                _ => {}
            },
            _ => {}
        }
    }

    /// Copies the selection, or with nothing selected the whole line the
    /// cursor is on.
    fn copy(&mut self) {
        match self.editor.caret_lines() {
            Some(lines) => self.take_lines(&lines, "Copied"),
            None => {
                let text = self.editor.selected_text().unwrap_or_default();
                self.put_on_clipboard(text, false);
            }
        }
    }

    fn cut(&mut self) {
        match self.editor.caret_lines() {
            Some(lines) => {
                self.take_lines(&lines, "Cut");
                self.editor.delete_lines(lines);
            }
            None => {
                self.copy();
                self.editor.delete_selected();
            }
        }
    }

    /// Puts whole lines on the clipboard and says which, since nothing on
    /// screen shows what was taken.
    fn take_lines(&mut self, lines: &[Range<usize>], verb: &str) {
        let text = self.editor.lines_text(lines);
        if text == "\n" {
            // An empty line is not worth losing the clipboard for.
            return;
        }
        match lines {
            [one] => {
                let line = self.editor.doc.text.byte_to_line(one.start);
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
            self.editor.insert_lines(&text);
        } else {
            self.editor.insert(&text);
        }
    }

    fn save(&mut self) {
        if self.editor.doc.path.is_none() {
            self.warn(
                "Nothing saved: this text has no file name. Start minicode with a file name.",
            );
            return;
        }
        match self.editor.doc.save() {
            Ok(bytes) => {
                let name = self.editor.doc.name();
                self.note(format!("Saved {name} ({} bytes)", grouped(bytes)));
            }
            Err(why) => self.warn(format!("NOT SAVED: {why}")),
        }
    }

    fn ask_to_quit(&mut self, armed: bool) {
        if !self.editor.doc.modified || armed {
            self.quit = true;
        } else {
            self.quit_armed = true;
            self.warn("Unsaved changes: Ctrl+S saves, Ctrl+Q again quits without saving");
        }
    }

    fn mouse_down(&mut self, x: i32, y: i32, clicks: u8, mods: Mods) {
        let lay = self.layout();
        if lay.vbar.contains(x, y) {
            let (off, len) = self.vthumb(&lay);
            let at = y - lay.vbar.y;
            let page = self.editor.rows.max(1) as isize;
            if at < off {
                self.editor.scroll_by(-page, 0);
            } else if at >= off + len {
                self.editor.scroll_by(page, 0);
            } else {
                self.drag = Drag::VBar { grab: at - off };
            }
        } else if lay.hbar.contains(x, y) {
            let (off, len) = self.hthumb(&lay);
            let at = x - lay.hbar.x;
            let page = self.editor.cols.max(1) as isize;
            if at < off {
                self.editor.scroll_by(0, -page);
            } else if at >= off + len {
                self.editor.scroll_by(0, page);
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
                        self.editor.cursor().anchor
                    } else {
                        at
                    };
                    anchor..anchor
                }
                Unit::Word => self.editor.word_range(at),
                Unit::Line => self.editor.line_span(at),
            };
            self.drag = Drag::Text { origin, unit };
            self.select_towards(at);
            self.editor.reveal_cursor_at_mouse(false);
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
                self.editor.reveal_cursor_at_mouse(!within_view);
            }
            Drag::VBar { grab } => {
                let ed = &mut self.editor;
                let top = thumb_to_pos(
                    lay.vbar.h,
                    ed.rows,
                    ed.doc.text.line_count(),
                    y - lay.vbar.y - grab,
                );
                ed.scroll_to(top, ed.left);
            }
            Drag::HBar { grab } => {
                let ed = &mut self.editor;
                let left = thumb_to_pos(
                    lay.hbar.w,
                    ed.cols,
                    ed.content_cols(),
                    x - lay.hbar.x - grab,
                );
                ed.scroll_to(ed.top, left);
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
            Unit::Word => self.editor.word_range(at),
            Unit::Line => self.editor.line_span(at),
        };
        let (anchor, head) = if target.start < origin.start {
            (origin.end, target.start)
        } else {
            (origin.start, target.end.max(origin.end))
        };
        self.editor.select(anchor, head);
    }

    // ---- drawing ----------------------------------------------------------

    /// The two ends of the status line: the file name (starred when there
    /// are unsaved changes), and the cursor position with the facts about
    /// the file.
    fn status_words(&self) -> (String, String) {
        let ed = &self.editor;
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
        (name, right)
    }

    /// The status line as text: what is on its left, a bar, what is on its right.
    pub fn status_line(&self) -> String {
        let (name, right) = self.status_words();
        if self.message.is_empty() {
            format!("{name}  |  {right}")
        } else {
            format!("{name}   {}  |  {right}", self.message)
        }
    }

    /// Draws the whole window into `canvas`.
    pub fn render(&mut self) {
        self.sync_view();
        self.editor.scroll_by(0, 0);
        let lay = self.layout();
        let (cw, lh, scale) = (self.cell_w(), self.line_h(), self.scale);
        let caret_on = self.caret_on();
        self.caret_drawn = caret_on;
        self.dirty = false;
        if (self.canvas.w, self.canvas.h) != (self.width.max(1), self.height.max(1)) {
            self.canvas.resize(self.width, self.height);
        }
        let held_v = matches!(self.drag, Drag::VBar { .. });
        let held_h = matches!(self.drag, Drag::HBar { .. });
        let (name, right) = self.status_words();
        let App {
            canvas,
            editor,
            font,
            theme,
            message,
            alarm,
            ..
        } = self;

        canvas.reset_clip();
        canvas.fill(Rect::new(0, 0, canvas.w, canvas.h), theme.bg);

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
                        if ch != ' ' && ch != '\t' {
                            canvas.glyph(font.glyph(ch), x_of(col), y, scale, theme.fg);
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

        // Cursors: a bar in the gap before the character.
        if caret_on {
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
            let room = ((lay.status.w / cw) as usize).saturating_sub(2);
            show_name = left_cells - 3 <= room;
            if shown.chars().count() > room {
                shown = shown
                    .chars()
                    .take(room.saturating_sub(3))
                    .collect::<String>()
                    + "...";
            }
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
        let color = if *alarm {
            theme.status_alarm
        } else {
            theme.status_note
        };
        draw_text(canvas, font, scale, x, text_y, &shown, color);
        canvas.reset_clip();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::Document;
    use crate::document::tests::TestDir;

    const CTRL: Mods = Mods::CTRL;
    const SHIFT: Mods = Mods::SHIFT;
    const NONE: Mods = Mods::NONE;

    fn app(text: &str) -> App {
        let editor = Editor::new(Document::from_bytes(text.as_bytes().to_vec()));
        let mut app = App::new(editor, Box::new(MemoryClipboard::default()), 640, 400);
        app.blink = false;
        app
    }

    fn text(app: &App) -> String {
        app.editor.doc.text.to_string()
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
        app.editor.selected_text().unwrap_or_default()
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
        assert_eq!(lay.gutter, Rect::new(0, 0, 40, 378));
        assert_eq!(lay.text, Rect::new(40, 0, 586, 364));
        assert_eq!(lay.vbar, Rect::new(626, 0, 14, 364));
        assert_eq!(lay.hbar, Rect::new(40, 364, 586, 14));
        assert_eq!(lay.status, Rect::new(0, 378, 640, 22));
        assert_eq!((app.editor.rows, app.editor.cols), (22, 72));
    }

    #[test]
    fn keys_and_text_edit_the_document() {
        let mut app = app("");
        typed(&mut app, "fn main() {");
        key(&mut app, Key::Enter, NONE);
        key(&mut app, Key::Tab, NONE);
        typed(&mut app, "body");
        key(&mut app, Key::Enter, NONE);
        key(&mut app, Key::Backspace, NONE);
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
    fn tab_replaces_a_selection_within_a_line_but_not_several_lines() {
        let mut app = app("one two\nthree\n");
        app.editor.select(4, 7);
        key(&mut app, Key::Tab, NONE);
        assert_eq!(text(&app), "one \t\nthree\n");
        app.editor.select(0, 8);
        key(&mut app, Key::Tab, NONE);
        assert_eq!(text(&app), "one \t\nthree\n");
        assert!(app.message.starts_with("Tab over several selected lines"));
        assert_eq!(selection(&app), "one \t\nth");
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
        assert_eq!(app.editor.cursor().head, app.editor.cursor().start());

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
        key(&mut app, Key::Char('z'), CTRL);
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

        let mut untitled = self::app("text");
        key(&mut untitled, Key::Char('s'), CTRL);
        assert!(untitled.message.starts_with("Nothing saved"));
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
        assert_eq!(app.editor.cursor().head, 6);

        // Left half of a cell goes before the character, right half after.
        let (x, y) = app.cell_to_pixel(1, 3).unwrap();
        app.handle(Event::MouseDown {
            x: x + 3,
            y,
            button: Button::Left,
            clicks: 1,
            mods: NONE,
        });
        assert_eq!(app.editor.cursor().head, 2);
        app.handle(Event::MouseDown {
            x: x + 4,
            y,
            button: Button::Left,
            clicks: 1,
            mods: NONE,
        });
        assert_eq!(app.editor.cursor().head, 3);
        release(&mut app);

        // Past the end of a line.
        click(&mut app, 1, 40);
        assert_eq!(app.editor.cursor().head, 11);
        // In a tab: the nearer side.
        click(&mut app, 2, 2);
        assert_eq!(app.editor.col_of(app.editor.cursor().head), 0);
        click(&mut app, 2, 4);
        assert_eq!(app.editor.col_of(app.editor.cursor().head), 4);
    }

    #[test]
    fn dragging_and_shift_click_select() {
        let mut app = app("hello world\nsecond line\nthird");
        press(&mut app, 1, 7, 1, NONE);
        move_to(&mut app, 2, 4);
        assert_eq!(selection(&app), "world\nsec");
        move_to(&mut app, 1, 3);
        assert_eq!(selection(&app), "llo ");
        assert_eq!(app.editor.cursor().head, 2, "the cursor follows the mouse");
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
        let (line, col) = app.editor.line_col(app.editor.cursor().head);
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
        assert_eq!((app.editor.top, app.editor.left), (12, 30));
        assert_eq!(click_in(&mut app, 19, 40, 0), (19, 40));
        assert_eq!(click_in(&mut app, 19, 40, 5), (19, 41));
        assert_eq!((app.editor.top, app.editor.left), (12, 30));
        // The end of a short line is out of view on the left; the view goes to it.
        assert_eq!(click_in(&mut app, 20, 50, 0), (20, 9));
        assert_eq!((app.editor.top, app.editor.left), (12, 0));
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
        assert_eq!(app.editor.doc.text.line_count(), 52);
        assert_eq!(
            app.editor.top + app.editor.rows,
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
        assert_eq!(app.editor.cursor().head, 0);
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
        assert_eq!(app.editor.top, 6);
        assert_eq!(
            app.editor.cursor().head,
            0,
            "scrolling leaves the cursor alone"
        );
        app.handle(Event::Wheel {
            dx: 0,
            dy: 5,
            mods: NONE,
        });
        assert_eq!(app.editor.top, 0);
        app.handle(Event::Wheel {
            dx: 0,
            dy: -1000,
            mods: NONE,
        });
        assert_eq!(app.editor.top, 201 - 22);

        // Sideways: as far as the widest line seen so far.
        app.handle(Event::Wheel {
            dx: 0,
            dy: 1000,
            mods: NONE,
        });
        app.render();
        assert_eq!(app.editor.widest, 198, "line 19 is the widest in view");
        app.handle(Event::Wheel {
            dx: 0,
            dy: -1,
            mods: SHIFT,
        });
        assert_eq!((app.editor.top, app.editor.left), (0, 6));
        app.handle(Event::Wheel {
            dx: 1000,
            dy: 0,
            mods: NONE,
        });
        assert_eq!(
            app.editor.left,
            203 - 72,
            "the widest line, the cursor cell, the margin"
        );
        app.handle(Event::Wheel {
            dx: 0,
            dy: 1000,
            mods: SHIFT,
        });
        assert_eq!(app.editor.left, 0);
        key(&mut app, Key::Down, CTRL);
        assert_eq!(app.editor.top, 1);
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
            y: 5,
            button: Button::Left,
            clicks: 1,
            mods: NONE,
        });
        app.handle(Event::MouseMove {
            x,
            y: 5 + lay.vbar.h / 2,
        });
        let middle = app.editor.top;
        assert!((95..=105).contains(&middle), "top is {middle}");
        app.handle(Event::MouseMove {
            x: x - 300,
            y: 5000,
        });
        assert_eq!(app.editor.top, 201 - 22);
        app.handle(Event::MouseUp {
            x,
            y: 5000,
            button: Button::Left,
        });
        app.handle(Event::MouseMove { x, y: 5 });
        assert_eq!(
            app.editor.top,
            201 - 22,
            "released: the bar no longer follows"
        );
        // A click on the track above the thumb goes back one page.
        app.handle(Event::MouseDown {
            x,
            y: 5,
            button: Button::Left,
            clicks: 1,
            mods: NONE,
        });
        assert_eq!(app.editor.top, 201 - 22 - 22);
        app.handle(Event::MouseUp {
            x,
            y: 5,
            button: Button::Left,
        });
        assert_eq!(app.editor.cursor().head, 0);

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
        assert_eq!(app.editor.left, app.editor.max_left());
        assert!(app.editor.left > 100);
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
        assert_eq!(app.editor.left, app.editor.max_left() - 72);
    }

    #[test]
    fn dragging_outside_the_text_scrolls_while_time_passes() {
        let mut app = app(&long_text());
        press(&mut app, 3, 2, 1, NONE);
        let below = app.layout().text.bottom() + 40;
        app.handle(Event::MouseMove { x: 100, y: below });
        assert_eq!(app.editor.top, 0, "moving the mouse alone does not scroll");
        assert_eq!(app.wait_ms(), Some(AUTOSCROLL_MS));
        for step in 1..=5 {
            app.set_time(step * AUTOSCROLL_MS);
            app.handle(Event::Tick);
        }
        assert!(app.editor.top >= 5, "top is {}", app.editor.top);
        let top = app.editor.top;
        app.handle(Event::Tick);
        assert_eq!(app.editor.top, top, "no time passed, no scrolling");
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
        let from = app.editor.cursor().head;
        let rows = app.editor.rows;

        // Just below the text: one line a step, the cursor on the bottom row.
        app.handle(Event::MouseMove {
            x: 200,
            y: lay.text.y + rows as i32 * 16 + 2,
        });
        for step in 1..=10 {
            hold(&mut app, 1);
            assert_eq!(app.editor.top, step);
            assert_eq!(where_is(&app).0, step + rows);
            assert_eq!(app.editor.cursor().anchor, from);
        }
        // Further out it goes faster.
        app.handle(Event::MouseMove {
            x: 200,
            y: lay.text.y + rows as i32 * 16 + 2 + 3 * 16,
        });
        hold(&mut app, 5);
        assert_eq!(app.editor.top, 30);
        // Held long enough it reaches the end of the text and stays there.
        hold(&mut app, 100);
        assert_eq!(app.editor.top, app.editor.max_top());
        assert_eq!(app.editor.cursor().head, text(&app).len());
        assert_eq!(app.editor.cursor().anchor, from);

        // Above the text: back up, a line a step, the cursor on the top row.
        let top = app.editor.top;
        app.handle(Event::MouseMove {
            x: 200,
            y: lay.text.y - 5,
        });
        hold(&mut app, 3);
        assert_eq!(app.editor.top, top - 3);
        assert_eq!(where_is(&app).0, top - 3 + 1);
        // All the way: past where the drag began, so the selection turns round.
        hold(&mut app, 300);
        assert_eq!(app.editor.top, 0);
        assert_eq!(where_is(&app).0, 1);
        assert_eq!(app.editor.cursor().anchor, from);
        assert!(app.editor.cursor().head < from);
        release(&mut app);
        let (top, sel) = (app.editor.top, selection(&app));
        hold(&mut app, 5);
        assert_eq!((app.editor.top, selection(&app)), (top, sel));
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
        let mut seen = (app.editor.left, where_is(&app).1);
        for _ in 0..5 {
            hold(&mut app, 1);
            let now = (app.editor.left, where_is(&app).1);
            assert!(now.0 > seen.0 && now.0 <= seen.0 + 8, "{seen:?} to {now:?}");
            assert!(now.1 > seen.1, "{seen:?} to {now:?}");
            seen = now;
        }
        hold(&mut app, 100);
        assert_eq!(where_is(&app), (19, 199), "the end of the line");
        assert_eq!(
            app.editor.left + app.editor.cols,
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
        let mut left = app.editor.left;
        for _ in 0..5 {
            hold(&mut app, 1);
            assert!(app.editor.left < left && app.editor.left + 8 >= left);
            assert!(where_is(&app).1 > app.editor.left, "the cursor is in view");
            left = app.editor.left;
        }
        hold(&mut app, 100);
        assert_eq!(app.editor.left, 0);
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
        assert_eq!(app.editor.top, 201 - 22);
        app.handle(Event::Resize { w: 900, h: 700 });
        app.render();
        assert_eq!((app.canvas.w, app.canvas.h), (900, 700));
        assert_eq!(app.editor.rows, 41);
        assert_eq!(
            app.editor.top,
            201 - 41,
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
        assert_eq!(app.canvas.pixel(lay.text_x - 1, 8), theme.caret);
        assert_eq!(app.canvas.pixel(lay.text_x, 8), theme.caret);
        assert_eq!(app.canvas.pixel(lay.text_x + 9, 1), theme.current_line);
        assert_eq!(app.canvas.pixel(lay.text_x + 9, 17), theme.bg);
        assert_eq!(
            count_color(&app, cell(1, 6), theme.fg),
            0,
            "nothing after the end of a line"
        );

        // Line numbers: the current one dark, the others grey.
        assert!(
            count_color(
                &app,
                Rect::new(0, 0, lay.gutter.w, 16),
                theme.gutter_current
            ) > 5
        );
        assert!(count_color(&app, Rect::new(0, 16, lay.gutter.w, 16), theme.gutter_fg) > 5);
        assert_eq!(
            count_color(&app, Rect::new(0, 32, lay.gutter.w, 300), theme.gutter_fg),
            0
        );

        // Select "i\nsec": the cells and the line break are highlighted.
        key(&mut app, Key::Right, NONE);
        for _ in 0..5 {
            key(&mut app, Key::Right, SHIFT);
        }
        app.render();
        assert_eq!(
            app.canvas.pixel(lay.text_x + 2, 1),
            theme.bg,
            "H is not selected"
        );
        assert_eq!(app.canvas.pixel(lay.text_x + 8 + 7, 1), theme.selection);
        assert_eq!(
            app.canvas.pixel(lay.text_x + 16 + 4, 1),
            theme.selection,
            "the line break"
        );
        assert_eq!(app.canvas.pixel(lay.text_x + 24 + 4, 1), theme.bg);
        assert_eq!(app.canvas.pixel(lay.text_x + 16 + 5, 17), theme.selection);
        assert_eq!(
            app.canvas.pixel(lay.text_x + 24 + 4, 17),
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
        assert_eq!(app.canvas.pixel(lay.text_x - 1, 8), caret);
        assert_eq!(app.wait_ms(), Some(BLINK_MS));
        app.set_time(BLINK_MS - 1);
        app.handle(Event::Tick);
        assert!(!app.needs_redraw());
        app.set_time(BLINK_MS + 1);
        app.handle(Event::Tick);
        assert!(app.needs_redraw());
        app.render();
        assert_ne!(app.canvas.pixel(lay.text_x - 1, 8), caret);
        // Any key shows the cursor again at once.
        key(&mut app, Key::Right, NONE);
        app.render();
        assert_eq!(app.canvas.pixel(lay.text_x + 7, 8), caret);
    }

    #[test]
    fn zoom_scales_the_text() {
        let mut app = app("Hi");
        key(&mut app, Key::Char('='), CTRL);
        assert_eq!(app.scale(), 2);
        assert_eq!((app.editor.rows, app.editor.cols), (10, 33));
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
}
