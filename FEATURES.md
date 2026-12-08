# Features

`[x]` works today and is covered by a unit test or a demo script.
`[ ]` is not there yet.

## Done

- [x] Open one file from the command line; a missing file is created on
  first save
- [x] Fixed-width built-in font, line numbers, status line (file, position,
  selection size, line count, encoding, line ends, messages)
- [x] Cursor movement: arrows, Home (first non-blank, then column 1), End,
  Ctrl+Left/Right by word, Page Up/Down, Ctrl+Home/End, Ctrl+Up/Down to
  scroll
- [x] Up and Down keep the column they started from through shorter lines
  and tab-indented ones; Page Up/Down keep the cursor on the same row of the
  view
- [x] The view follows the cursor by the smallest move that shows it, with
  four columns of margin sideways
- [x] Mouse: a click goes to the nearest gap between characters (the nearer
  side of a tab, the line end when past it, the end of the text when below
  it) and never moves the view when what was clicked is in view; drag,
  Shift+click, double-click a word, triple-click a line, click a line number
- [x] Dragging past the top, bottom or either side keeps scrolling and
  extending while the button is held, faster the further out the mouse is
- [x] Typing, Backspace, Delete, Ctrl+Backspace/Delete by word, Enter (keeps
  the indentation), Tab at the cursor or over a selection within one line
- [x] Selection with Shift plus any movement, Ctrl+A; typing or pasting
  replaces what is selected
- [x] Copy, cut, paste through the system clipboard (Ctrl+C/X/V, also
  Ctrl+Insert, Shift+Delete, Shift+Insert), up to 4 MB at a time; after a
  paste the cursor is at the end of what was pasted
- [x] Copy or cut with nothing selected takes the whole line; pasting it
  puts it back as a whole line above the cursor's line
- [x] Save with Ctrl+S, all or nothing: the file on disk is never
  half-written, even if the program is killed while saving
- [x] A save that fails (read-only file, missing folder, folder that allows
  no new files) keeps the edits and says why in the status line. A full disk
  takes the same path but was only imitated in a test, never met for real
- [x] A folder, a binary file or an unreadable file is refused with the
  reason instead of being opened
- [x] Scrolling both ways: wheel, Shift+wheel, sideways wheel, draggable
  scroll bars, and the view follows the cursor
- [x] Window resize
- [x] Zoom 1x to 4x: Ctrl+Plus, Ctrl+Minus, Ctrl+0, Ctrl+wheel, `--zoom`
- [x] Text buffer that stays quick on large files (rope): about 5 µs per
  edit in a 300 MB text
- [x] UTF-8, UTF-8 with BOM and Latin-1 files; LF and CRLF line ends kept as
  found
- [x] Ctrl+Q or closing the window asks twice when there are unsaved changes
- [x] Script mode with screenshots (`--script`), for running without a
  keyboard, including held mouse drags

## Found along the way, not fixed yet

Gaps that showed up while building the above. The first four are the ones to
do before anything else.

- [ ] Undo and redo. Nothing can be taken back: a wrong key stays, and a cut
  line returns only by pasting it
- [ ] Save As, with New and Open. A text without a file name cannot be saved
  at all (Ctrl+S answers "Nothing saved: this text has no file name"). That
  is the case when minicode starts without a file, and when the file named
  was refused
- [ ] Tab over several selected lines does nothing and says so. It should
  indent them, and Shift+Tab unindent; tabs-or-spaces and tab width settings
  belong with it
- [ ] Clipboard above 4 MB. A larger copy stays inside minicode: it can be
  pasted here, other programs get nothing, and the status line says so. SDL
  hands the text to the X server in one request, and a request that is too
  big ends the program, so lifting the limit means sending it in pieces
- [ ] Sideways scrolling reaches only as far as the widest line shown so
  far, so Shift+wheel does nothing until a long line has been on screen
- [ ] A writable file in a folder that allows no new files cannot be saved,
  the price of never writing a file in place
- [ ] The font has printable ASCII only; every other character is drawn as a
  hollow box (the text itself is kept intact)
- [ ] Never run on a real desktop: every check was under Xvfb, with no
  window manager and no other program to exchange clipboard text with
- [ ] A single line of many megabytes is slow to draw far to the right, and
  a file is read into memory whole

## Planned

The five named for the project:

- [ ] Tabs: several files open, switch, close, reorder, unsaved marker
- [ ] File tree: a side panel showing a folder, open files from it
- [ ] Syntax colouring
- [ ] Search across a folder, with results to jump to
- [ ] Multiple cursors: add with Ctrl+click and Ctrl+Alt+Up/Down, select
  next match, column selection (the editing core already handles several
  cursors)

Needed before it can replace an everyday editor, besides the gaps above (my
suggestions, in the order I would do them):

- [ ] Find and replace in the current file, find next/previous, go to line
- [ ] Notice when a file changed on disk; offer to reload
- [ ] Keep unsaved work across a crash or power loss
- [ ] Remember open files, cursor positions and window size between runs

Smaller things:

- [ ] More characters in the font (accented Latin letters first), bold for
  colouring
- [ ] Dark theme, colour settings
- [ ] Bracket matching, comment/uncomment, duplicate and move lines
- [ ] Show spaces, tabs and line ends; convert line ends and encoding; read
  UTF-16 files
- [ ] Word wrap
- [ ] Insert/overwrite mode, middle-click paste, dragging selected text to
  move it
- [ ] Right-click menu, menu bar or command palette
- [ ] Faster very long single lines; files larger than memory
