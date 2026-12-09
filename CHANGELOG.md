# Changelog

## Unreleased

Tabs: several files in one window. A file tree to open them from. Undo and
redo. The session comes back on the next start. Syntax colouring for Rust,
C, Python, JSON and Markdown. Help with typing code: brackets and quotes
closed, new lines indented, Tab and Backspace by the level, selected
lines indented and outdented, Ctrl+/ for comments, the matching bracket
shown. A light and a dark theme, with colours the user can change.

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
- **Syntax colouring.** Rust (`.rs`), C (`.c`, `.h`), Python (`.py`, or a
  first line `#!...python`), JSON (`.json`) and Markdown (`.md`) are
  coloured, each by a scanner of its own: comments, strings and the escapes
  in them, numbers, keywords, types, function names, and what each language
  has besides, such as Rust's attributes, macros and lifetimes, C's
  preprocessor lines and Python's decorators. The status line names the
  language.
- **Over several lines.** Block comments, also Rust's nested ones, strings
  that run over lines, Rust's raw strings, Python's triple quotes, a `//`
  comment or a string that a backslash continues in C, and Markdown's
  fenced code blocks and HTML comments are followed from line to line. The
  colours are right wherever the window opens or jumps to, also in the
  middle of a comment thousands of lines long.
- **Markdown.** Headings, lists, quotes, emphasis, links and code. A code
  block whose fence names Rust, C, Python or JSON is coloured as that
  language.
- **JSON.** A member's name has its own colour. What is not JSON (a bare
  word, `01`, a string in single quotes or not closed on its line) is red
  and underlined. Comments are taken as comments.
- **Big files.** Typing reads a few dozen lines again, not the file: 15 to
  20 µs a key in a 354 MB file, and frames of 0.3 to 0.5 ms while typing
  in a 30 MB one. A file is read through in the background after it is opened,
  and again from an edit that changes what follows it, such as an opened
  comment, without holding up typing.
- **Brackets and quotes closed.** `(`, `[`, `{`, `"` and `'` typed in code
  get their closing one, and the cursor stays between the two. Typing the
  closing one yourself goes over the one that was put in, so a line typed
  without looking comes out as typed. Backspace over the opening one takes
  an empty pair together. Nothing is closed inside a string or a comment,
  in front of text, or where a quote is an apostrophe or a Rust lifetime.
  Three quotes in Python get three.
- **New lines indented.** Enter goes one level deeper after an opening
  bracket, and after a colon in Python, and puts the closing bracket of a
  pair it is pressed in on a line of its own below. A level is a tab or as
  many spaces as the lines around use.
- **Closing brackets go back out.** A `}`, `)` or `]` typed at the start of
  a line takes the indentation of the line that opened it. If the editor
  put that bracket in itself a line or two down, the cursor goes to that
  one instead of typing a second.
- **Ctrl+/.** Makes comments of the selected lines, or of the cursor's
  line, and code again when pressed on comments: `//` in Rust, C and JSON,
  `#` in Python, `<!-- -->` in Markdown.
- **Matching bracket.** The bracket next to the cursor is picked out
  together with its partner, however many lines apart (up to 1 MB), and
  brackets in strings and comments are not mistaken for code. A bracket in
  code without a partner is picked out in red.
- **Tab and Backspace by the level.** Tab puts in one level of what the
  file is indented with: a tab, or spaces up to the next stop. Backspace
  takes a level back while only blanks are before the cursor on its line.
- **Lines indented and outdented.** Tab with lines selected puts one level
  in front of each, and Shift+Tab takes one off; Shift+Tab with only a
  cursor does so for its line. Lines keep their places to each other, and
  what was selected stays selected.
- **Brackets and quotes around a selection.** `(`, `[`, `{`, `"` or `'`
  typed while something is selected goes around it instead of replacing
  it, and the selection stays.
- **One undo each.** A closed bracket, an indented line break, a closing
  bracket with its indentation, a level put in or taken, the levels of any
  number of lines, what went around a selection and the comment signs on
  any number of lines are each taken back by one Ctrl+Z, with the key that
  caused them. A Tab at the cursor counts as typing, and a level taken by
  Backspace belongs to a run of Backspaces.
- **Themes.** A light and a dark theme, switched with Ctrl+T. All of the
  window changes: text, tabs, file tree, line numbers, scroll bars and
  status line.
- **Theme file.** Any of the 46 colours of either theme can be changed in
  `minicode/themes` under `$XDG_CONFIG_HOME` or `~/.config`, or in the file
  `--themes FILE` names: a line `[light]` or `[dark]`, and under it lines
  such as `comment = #7F9F7F`. Colours that are left out stay as built in.
  `minicode --print-themes` prints the built-in themes as such a file. The
  file is read at the start and again at every switch.
- **A theme file that is wrong.** If a line cannot be understood, the file
  is not used and both themes are the built-in ones; the status line names
  the line and what is wrong with it, at the start and at every switch. A
  theme file that is not there is not an error.
- **The theme is remembered.** The next start uses the theme that was last
  switched to, whether or not files are named. It is kept in
  `minicode/settings` beside the session (`--settings FILE` keeps it
  elsewhere) and written at the switch.
- **Script mode.** `click tab:N` and `click close:N` click a tab and its
  cross; `click tree:NAME` clicks a row of the file tree. `tabs` prints the
  tab bar, `tree` the file tree and `text` the lines in view with the cursor
  and the selection marked. `colours` prints the lines in view with a
  letter under every coloured character, `bracket` which bracket at the
  cursor is picked out and where its partner is, and `theme` which theme
  is in use and where it comes from.
- **Demos.** `demo/tabs.sh`, 15 stops with pictures in `screenshots/tabs/`;
  `demo/file-tree.sh`, 13 pictures in `screenshots/file-tree/`;
  `demo/undo.sh`, 21 stops, four of them with pictures in
  `screenshots/undo/`; `demo/session.sh`, six runs of the editor with three
  pictures in `screenshots/session/`; `demo/colours.sh`, a file of each
  language, edits that change what follows them, a window opened inside a
  long comment and typing in a 30 MB file, with 16 pictures in
  `screenshots/colours/`; `demo/typing-help.sh`, a function typed into a
  Rust file and one into a Python file a key at a time, the matching
  bracket and Ctrl+/, each followed by one Ctrl+Z, with 15 pictures in
  `screenshots/typing-help/`; `demo/themes.sh`, a Rust and a Python file
  in both themes, the theme remembered, a theme file of the user's and one
  with wrong lines, with 10 pictures in `screenshots/themes/`;
  `demo/indent.sh`, a Python file of four spaces and a C file of tabs with
  Tab, Backspace, Shift+Tab and brackets around selections, each followed
  by one Ctrl+Z, with 12 pictures in `screenshots/indent/`.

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
- The status line of a file in one of the five languages ends with the
  language's name. The 94 pictures of the older demos that show a Rust or
  Markdown file were taken again, now in colour; what the demos print is
  otherwise the same.
- `--timing` reports the first frame apart from the later ones, and for
  both how many bytes of text they read, for their colours and for the
  bracket at the cursor.
- Enter used to keep the indentation of the line and nothing more. It now
  adds a level after an opening bracket or, in Python, a colon.
- A bracket or quote typed in code now brings its closing one. Pasted text
  is put in as it is, as before.
- The Tab key used to type a tab in every file, and did nothing over
  several selected lines. Backspace used to take one space of an
  indentation at a time. An opening bracket or a quote typed over a
  selection used to replace it.
- 14 pictures of the older demos were taken again: those in which the
  cursor is next to a bracket, which is now picked out with its partner.
  What the demos print is the same.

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
- **Syntax colouring.** Five languages and no others; C++ is not coloured.
  Nothing is bold or italic, and colouring can neither be switched off
  nor the language chosen by hand. Names are
  coloured by simple signs (a name before `(` is a function), Python's
  f-strings are all string, and a Markdown heading underlined with `===` is
  not coloured. A comment opened far up in a very big file, followed at
  once by a jump to its end, reads everything between before the next
  frame: about 60 ms for 15 MB, 1.4 s for 354 MB.
- **Themes.** The theme file is not watched: a change shows at the next
  switch or start. There are two themes and no more, and minicode does not
  follow the desktop's light or dark setting.
- **Typing help.** Tabs or spaces, and how many, are read off the lines
  around the cursor and cannot be set, and nothing on screen tells a tab
  from spaces. Tab, Shift+Tab or Ctrl+/ on every line of a 34 MB file
  takes 0.17 to 0.29 s, during which the window does not answer. A
  bracket's partner is looked for within 1 MB. Ctrl+/ is the `/` key
  without Shift, as on a US keyboard, and comments by line only. None of
  it can be switched off.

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
