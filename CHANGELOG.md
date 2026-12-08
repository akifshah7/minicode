# Changelog

## Unreleased

Tabs: several files in one window. A file tree to open them from. Undo and
redo. The session comes back on the next start.

### Added

- **Tabs.** Every file named on the command line opens in its own tab
  (`minicode a.rs b.rs notes.txt`). A click on a tab, Ctrl+Tab or
  Ctrl+Shift+Tab switches. Each tab keeps its own cursor, selection and
  scroll position. When the tabs do not fit, the row follows the active tab
  and the wheel over the tab bar moves it.
- **Unsaved mark.** A tab with unsaved changes has a dot before its name.
- **New.** Ctrl+N opens an empty tab without a file name.
- **Save As.** Ctrl+Shift+S, or Ctrl+S on a text without a file name, asks
  for the name in the status line: Enter saves, Esc cancels. A file that
  already exists is replaced only on a second Enter. A file that is open in
  another tab is not saved over.
- **Closing tabs.** Ctrl+W, the cross on the tab or the middle mouse button.
  A tab with unsaved changes is brought to the front and the status line
  asks first; the same request again closes it without saving. Closing the
  last tab leaves an empty one.
- **File tree.** A panel on the left lists the folder of the first file
  named on the command line, or the folder minicode was started in. A click
  opens or closes a folder; folders are read only when opened. Ctrl+B hides
  the panel and shows it again, and `--no-tree` starts with it hidden.
- **Opening from the tree.** A click on a file opens it in a new tab, or
  goes to the tab that already has it. The file in the active tab is picked
  out in the tree, and a file saved for the first time appears in it.
- **Big folders.** A folder lists its first 10,000 entries and says how
  many more there are; the tree scrolls with the wheel and its own scroll
  bar. A folder of 100,000 files opens in 55 ms.
- **When the disk disagrees with the tree.** A folder that may not be read
  opens onto "(no permission to read)". A file or folder deleted after it
  was listed is reported in the status line and taken off the tree; the
  click does not create it again.
- **Undo and redo.** Ctrl+Z, and Ctrl+Y or Ctrl+Shift+Z, in each tab on its
  own. The text, the cursor and the selection go back to what they were.
  A run of typing comes back in one go, as does a run of Backspaces or of
  Deletes; a pause of a second, a cursor move, Enter or a save ends the run.
  Each paste, cut and line break is its own step. Up to 10,000 steps per
  tab.
- **Undo and unsaved changes.** Undoing or redoing to the text that was last
  saved clears the dot on the tab; going past it sets it again.
- **Session.** Quitting remembers what was open, and `minicode` with no
  file named brings it back: the tabs in their order, the tab in front,
  the cursor, selection and scroll position of each, and the file tree's
  folder, open folders and whether it was hidden. Files named on the
  command line win, and then nothing is brought back. The session is kept
  in `minicode/session` under `$XDG_STATE_HOME` or `~/.local/state`;
  `--session FILE` keeps it elsewhere and `--no-session` keeps none.
- **When the session no longer fits.** A file that has gone is left out and
  named in the status line, a cursor past the end of a file that got
  shorter goes to the nearest place and the status line says so, and a
  session file that cannot be read is ignored with a note.
- **Script mode.** `click tab:N` and `click close:N` click a tab and its
  cross; `click tree:NAME` clicks a row of the file tree. `tabs` prints the
  tab bar, `tree` the file tree and `text` the lines in view with the cursor
  and the selection marked.
- **Demos.** `demo/tabs.sh`, 15 stops with pictures in `screenshots/tabs/`;
  `demo/file-tree.sh`, 13 pictures in `screenshots/file-tree/`;
  `demo/undo.sh`, 21 stops, four of them with pictures in
  `screenshots/undo/`; `demo/session.sh`, six runs of the editor with three
  pictures in `screenshots/session/`.

### Changed

- The window has a tab bar along the top, 24 pixels high at zoom 1, also
  with a single file. The demo scripts run in windows that much taller and
  all their pictures were taken again.
- The window starts with the file tree on its left, 224 pixels wide at
  zoom 1. The older demo scripts run with `--no-tree`; their pictures did
  not change.
- `minicode` with no file named used to start with one empty tab and the
  current folder in the tree. It still does when there is no session; a
  run with `--script` keeps no session unless given `--session`.
- A tab that was behind while the window was made taller no longer shows
  empty lines past the end of its text when it comes to the front.
- Ctrl+S on a text without a file name used to answer "Nothing saved"; it
  now asks for a name.
- Ctrl+Q and closing the window ask about unsaved changes in any tab, and
  name the tabs when it is not just the one in front.
- A held Ctrl+Q no longer confirms its own question, and neither does a
  held Ctrl+W: the repeats of those two keys are ignored.
- In scripts, `type` sends one character at a time, as a keyboard does,
  where it used to send the whole text at once. `hold` lets time pass
  between keys, which ends a step of undo; `wait` does not.
  The pictures of the older demos did not change.
- With several files named, one that cannot be opened is left out and
  reported, instead of standing in as an empty unnamed text. A file named
  twice opens once.

### Known gaps

`FEATURES.md` has the full list. The ones that matter most:

- **Files.** No Open inside the editor: a file outside the tree's folder
  can only be named on the command line. No Save All, and no way to bring
  back a tab closed without saving.
- **Tabs.** They cannot be reordered. Two files of the same name, or
  several unnamed texts, cannot be told apart by their tabs.
- **File tree.** It does not watch the disk (Ctrl+B twice reads it again),
  has no keyboard control, and cannot be widened or pointed at another
  folder: `minicode some-folder` is still refused.
- **Undo.** It brings the cursor back into view but does not put the scroll
  position back. The history goes when a tab is closed and is not kept
  between runs.
- **Session.** It is written only on an ordinary quit, there is one for the
  user and not one per folder, and it does not hold unsaved changes, texts
  without a file, the zoom or the window's size. When several of its files
  have gone, the note that names them is cut off at the window's edge.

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
