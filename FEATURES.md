# Features

`[x]` works today and is covered by a unit test or a demo script.
`[ ]` is not there yet.

## Done

- [x] Open files from the command line, each in its own tab; a missing file
  is created on first save
- [x] Tabs: click a tab, or Ctrl+Tab and Ctrl+Shift+Tab, to switch. Each tab
  keeps its own cursor, selection and scroll position
- [x] A dot on every tab with unsaved changes
- [x] New (Ctrl+N) opens an empty tab. Save As (Ctrl+Shift+S, or Ctrl+S on a
  text that has no file name) asks for the name in the status line; a file
  that already exists is replaced only on a second Enter, and a file open in
  another tab is never saved over
- [x] Close a tab with Ctrl+W, its cross or the middle mouse button. A tab
  with unsaved changes is brought to the front and asks first; neither a
  held key nor a double click counts as the answer
- [x] More tabs than fit: the row follows the active tab, and the wheel over
  the tab bar moves it
- [x] File tree: a panel on the left listing the folder of the first file
  named, or the folder minicode was started in. Ctrl+B hides and shows it;
  `--no-tree` starts with it hidden
- [x] Folders in the tree open and close with a click, and are read only
  when opened
- [x] A click on a file in the tree opens it in a tab, or goes to its tab if
  it is already open; the file in the active tab is picked out in the tree
- [x] Big folders: the first 10,000 entries are listed, with a count of the
  rest; a folder of 100,000 files opens in 55 ms. The tree scrolls with the
  wheel and a scroll bar
- [x] A folder that may not be read opens onto the reason. A file or folder
  that has gone since it was listed is reported and taken off the tree, and
  a click on it never makes a new file
- [x] A file saved for the first time appears in the tree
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
- [x] Undo and redo, per tab: Ctrl+Z, and Ctrl+Y or Ctrl+Shift+Z. The text,
  the cursor and the selection all go back to what they were
- [x] A run of typing is undone in one go, and so is a run of Backspaces or
  of Deletes; every paste, cut and line break is a step of its own. A pause
  of a second, moving the cursor, saving or changing tab ends a run
- [x] Undoing or redoing to the text that was last saved clears the dot for
  unsaved changes
- [x] Up to 10,000 steps of undo per tab, about 8 KB each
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
  in any tab, and names the tabs
- [x] The session is remembered: a start with no file named brings back the
  tabs of the last run in their order, the tab that was in front, the
  cursor, selection and scroll position of each, and the file tree's
  folder, its open folders and whether it was hidden. Files named on the
  command line win: then nothing is brought back
- [x] A session that no longer fits is used as far as it goes, with a note
  in the status line: a file that has gone is left out, a cursor past the
  end of a shorter file goes to the nearest place, and a session file that
  cannot be read is ignored
- [x] `--session FILE` keeps the session somewhere else, `--no-session`
  keeps none
- [x] Script mode with screenshots (`--script`), for running without a
  keyboard, including held mouse drags

## Found along the way, not fixed yet

Gaps that showed up while building the above. The four under "Do first" are
the ones to do before anything else.

### Do first

- [ ] A tab closed without saving cannot be brought back, and its undo
  history goes with it
- [ ] Undo does not put the scroll position back, only the cursor, which is
  brought into view
- [ ] No Open inside the editor. A file comes in through the tree or the
  command line, so one outside the tree's folder can only be named on the
  command line
- [ ] Tab over several selected lines does nothing and says so. It should
  indent them, and Shift+Tab unindent; tabs-or-spaces and tab width settings
  belong with it

### Tabs and files

- [ ] Tabs cannot be reordered, and nothing shows that more tabs lie beyond
  the edge of the bar except a tab cut off there
- [ ] Tabs show the file name only: two files of the same name in different
  folders look alike, and so do several unnamed texts (all "untitled")
- [ ] No Save All. With unsaved changes in several tabs, each is saved in
  turn; quitting discards all of them or none
- [ ] The file name prompt is a bare line: no completion of names, no list
  of files, no selecting within it, no undo
- [ ] A writable file in a folder that allows no new files cannot be saved,
  the price of never writing a file in place

### File tree

- [ ] The tree does not watch the disk. Changes made by other programs show
  only when a folder is opened again or the tree is hidden and shown
  (Ctrl+B twice)
- [ ] The tree's folder cannot be chosen: `minicode some-folder` is still
  refused as "a folder, not a file" instead of becoming the tree
- [ ] The tree is mouse only: no keyboard focus, no arrow keys. It only
  opens files; it cannot make, rename or delete them
- [ ] The tree's panel has a fixed width, names too long for it are cut,
  and it does not open folders by itself to show the active file
- [ ] In a folder of more than 10,000 entries the rest cannot be reached
  from the tree

### Undo

- [ ] The undo history is not kept between runs: after a restart nothing
  can be undone, though the tabs and cursors are back
- [ ] The pause that ends a step of undo is fixed at one second

### Session

- [ ] The session is written only when minicode quits in the ordinary way.
  A run that is killed, or that crashes, leaves the session of the run
  before
- [ ] There is one session, not one per folder, and the last run to quit
  writes it: a quick `minicode notes.txt` replaces the session of a longer
  piece of work, and of two windows open at once only one is remembered
- [ ] The session does not hold texts without a file, unsaved changes,
  the undo history, the zoom or the window's size
- [ ] A note too long for the status line is cut off. When several files
  of a session have gone, the note that names them does not fit (two names
  fit in a window 860 pixels wide) and the rest are named nowhere

### Everything else

- [ ] Clipboard above 4 MB. A larger copy stays inside minicode: it can be
  pasted here, other programs get nothing, and the status line says so. SDL
  hands the text to the X server in one request, and a request that is too
  big ends the program, so lifting the limit means sending it in pieces
- [ ] Sideways scrolling reaches only as far as the widest line shown so
  far, so Shift+wheel does nothing until a long line has been on screen
- [ ] The font has printable ASCII only; every other character is drawn as a
  hollow box (the text itself is kept intact)
- [ ] Never run on a real desktop: every check was under Xvfb, with no
  window manager and no other program to exchange clipboard text with
- [ ] A single line of many megabytes is slow to draw far to the right, and
  a file is read into memory whole

## Planned

The five named for the project:

- [x] Tabs: several files open, switch, close, unsaved marker
- [ ] Tabs: reorder by dragging
- [x] File tree: a side panel showing a folder, open files from it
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
- [x] Remember open files and cursor positions between runs
- [ ] Remember the window's size and the zoom between runs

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
