# Changelog

## 0.1.0 - 2026-12-08

The first working editor: one file in a real window, edited with keyboard and
mouse and saved safely. Not tagged or released. `FEATURES.md` has the full
list of what works and what does not.

### Added

- **Window and editing.** A file named on the command line opens in an SDL2
  window with a built-in 8x16 font, line numbers and a status line. Typing,
  Backspace, Delete (with Ctrl by word), Enter that keeps the indentation,
  Tab, selection with Shift, Ctrl+A, scrolling both ways with wheel and
  scroll bars, resize, zoom 1x to 4x, Ctrl+Q that asks twice when there are
  unsaved changes.
- **Text buffer.** A rope that stays quick on large texts: about 5 µs per
  edit in a 300 MB text. It already serves several cursors at once, though
  nothing in the window makes more than one yet.
- **Files.** A path that does not exist opens empty and is created on the
  first save. A folder, a binary file, a UTF-16 file or an unreadable file is
  refused with the reason in the status line. UTF-8, UTF-8 with BOM and
  Latin-1 are read, and LF or CRLF line ends are kept as found.
- **Safe saving.** Ctrl+S writes a temporary file beside the target and
  renames it into place, so the file on disk is always whole, also when the
  program is killed part-way. A save that fails (read-only file, missing
  folder, folder that allows no new files) keeps the edits and says why.
- **Cursor movement.** Home to the first non-blank and then column 1, End,
  Ctrl+Left/Right by word, Page Up/Down, Ctrl+Home/End. Up and Down keep
  their column through short lines and tabs. Shift extends every move. The
  view follows by the smallest scroll that shows the cursor.
- **Mouse.** Clicks go to the nearest gap between characters, also inside
  tabs, past line ends and below the text. Double-click selects a word,
  triple-click a line, Shift+click extends, a click on a line number selects
  the line. Dragging past any edge keeps scrolling and extending while the
  button is held. Shift+wheel scrolls sideways.
- **Clipboard.** Copy, cut and paste through the system clipboard. Typing or
  pasting replaces the selection, and the cursor ends after pasted text. Copy
  or cut with nothing selected takes the whole line, which is pasted back as
  a whole line above the cursor's line.
- **Script mode.** `--script FILE` drives the editor from a list of commands
  (keys, typing, clicks, held drags, wheel, resize), prints the status line
  and saves screenshots as PNG, for use under `xvfb-run`.
- **Demo scripts** in `demo/`, each leaving pictures in `screenshots/`:
  `edit-and-save.script`, `file-cases.sh` (the awkward file cases and the
  editor killed while saving), `cursor-walk.sh` (34 stops with every movement
  key), `mouse-and-clipboard.sh` (46 stops with the mouse and the clipboard).
- **Documents.** `DESIGN.md`, `FEATURES.md`, this file.

### Fixed while it was being built

- A click 12 to 15 pixels into a tab landed on its far side; the nearer side
  is now measured in pixels.
- A click near the left or right edge of the view shifted the view by up to
  four columns; a click on something visible no longer moves it.
- A click below the last line went to the last line at that column; it now
  goes to the end of the text.
- Dragging past the left edge jumped to column 1 at once, and dragging onto a
  line cut off by the bottom edge did not scroll; both now scroll steadily.
- Copying 18 MB ended the program with an X error. Copies above 4 MB now
  stay inside minicode and the status line says so.
- With hardware drawing left on, SDL started nine extra threads and kept the
  processor busy while idle; the window is now drawn directly, on one thread.

### Known gaps

- No undo or redo.
- No Save As, New or Open: a text without a file name cannot be saved.
- Tab over several selected lines does nothing (and says so) instead of
  indenting them.
- The system clipboard takes at most 4 MB at a time.
- The font has printable ASCII only.
- Checked only under Xvfb, never on a real desktop. A real full disk and a
  power cut during a save were not tried.
