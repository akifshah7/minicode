# How minicode is built

minicode is one Rust program with no crates. SDL2 gives it a window, input and
the clipboard; zlib compresses screenshots. Everything else is in `src/`.

## The parts

| File | What it does |
| --- | --- |
| `rope.rs` | Stores the text. |
| `document.rs` | A file: its text, path, encoding and line ends; loading and saving. |
| `editor.rs` | A document plus cursors and scroll position; every editing and moving command, and the undo history. One per tab. |
| `tree.rs` | The file tree: a folder's entries as the rows the side panel lists; reading folders as they are opened. |
| `session.rs` | What is remembered between runs: the session file, written and read, and the files of a session opened again. |
| `app.rs` | The window's contents: the tabs, the tree panel, turning input into editor commands, the file name prompt, and drawing everything. |
| `event.rs` | Input as the editor sees it (keys, text, mouse, resize). |
| `canvas.rs` | A block of pixels with fill and glyph drawing. |
| `font.rs`, `glyphs.txt` | The built-in 8x16 font, drawn by hand as text art. |
| `sdl.rs` | The only file that talks to SDL2: window, events, clipboard. |
| `script.rs` | Script mode: parses commands and feeds them in as events. |
| `png.rs` | Writes the canvas as a PNG. |
| `main.rs` | Command line, the interactive loop and the script loop. |

Input flows one way: SDL event (or script command) -> `Event` -> `App::handle`
-> `Editor` command of the active tab -> `Document::replace` -> `Rope`.
Drawing flows the other: `App::render` reads the tabs and paints the
`Canvas`, which is copied to the window, or to a PNG for a screenshot. `App`
never touches SDL, so the tests drive the whole editor, drawing included,
without a screen.

## Text storage

The text lives in a rope: a balanced tree whose leaves hold up to 4 KB of
UTF-8 each and whose branches hold up to 32 children. Next to each child
pointer the branch keeps the number of bytes and line breaks below it. Insert,
delete, "where does line N start" and "which line is byte N on" each walk one
path from the root, so they cost about the same in a 300 MB file as in a small
one. Measured on this machine with 300 MB (4.2 million lines): a few
microseconds per keystroke-sized edit or line lookup, 0.4 s to build.

Nodes are reference counted and copied only when shared. Cloning a rope is
therefore instant and gives a snapshot that later edits do not change. Undo
is built on that; background search and background colouring are meant to
be.

Known limits: a whole file is read into memory; a paste is inserted in 2 KB
pieces (fine for megabytes, slow for gigabytes); and a single line of many
megabytes is slow to draw when scrolled far to the right, because columns are
counted from the start of the line.

## Positions, columns, cursors

A position is a byte offset into the text, always on a character boundary. A
column is a screen cell: a tab runs to the next multiple of 4, any other
character takes one cell. Characters are Unicode scalar values; accents that
combine and double-width characters are not treated specially yet.

Up, Down and the page keys aim for the column the cursor had when the run of
vertical moves began, and land as near to it as each line allows; any
sideways move or edit starts a new column to keep. After every move the view
is brought to the cursor by the smallest scroll that shows it. Sideways it
keeps four columns clear beyond the cursor and moves one column at a time,
with one exception: a cursor that lands out of view to the left on a line
that fits from column 0 takes the view back to column 0.

The editor keeps a sorted list of selections, each an anchor and a head (the
cursor). Every command is written for the list: moves map each selection and
merge those that meet; edits produce one replacement per selection and are
applied last to first. Today the interface only ever makes one selection;
multiple cursors need ways to add more, not a rewrite. All text changes go
through `Document::replace`, and every command that makes one goes through
`Editor::record`, which notes it for undo.

## Undo and redo

Each tab has its own history. Ctrl+Z takes back the last step, Ctrl+Y or
Ctrl+Shift+Z does it again, and editing anything new after an undo throws
away what could have been redone.

A step is kept as the whole text from before it, as a copy of the rope,
together with the selections from before it. Undo puts both back, so the
text is exactly what it was and the cursor, or what was selected, is where it
was; redo puts back the text and the cursors from after the step. Nothing is
replayed backwards, so there is no way for undo to arrive at a text that
never existed. The copy shares all of the rope the step did not touch, so
a step costs a few kilobytes (measured below), and no text is copied aside
to remember it, however much the step removed.

**Where one step ends and the next begins.** Every editing command is a step
of its own, except that it is added to the step before it when all of these
hold:

1. It is one of three kinds, and the step before it is of the same kind:
   typing a character; a Backspace that removes one character; a Delete that
   removes one character. Everything else is always its own step: a paste, a
   cut, Enter, Ctrl+Backspace and Ctrl+Delete, anything that removes a
   selection, and a Backspace or Delete that removes a line break.
2. Nothing came in between that moves a cursor or selects something: no
   arrow key, Home or End, no click, no Ctrl+A, no Escape, even if the
   cursor ended up exactly where it was. Nor an undo, a redo, or a change
   of tab. Other things, such as scrolling, zooming and copying, do not
   count.
3. The text has not been saved since the step before. A step never runs
   across a save, so undo can always stop at exactly what is in the file.
4. Less than a second (`UNDO_PAUSE_MS`) passed since the edit before it.
   The pause is counted from one key to the next, not from the start of the
   run, so slow typing stays together as long as no single gap is that
   long.

So a run of typing comes back in one go, blanks and all, and it ends at a
pause, a cursor move, Enter, a save, or a change from typing to deleting. A
run of Backspaces or of Deletes ends in the same ways. Each line break is
its own step, so a step of typing is never more than one line. Typing over
a selection starts a typing step, which the letters after it join, so one
undo brings the selection back.

A new word does not end a step. Ending one there takes about eight undos
for a line typed in one go, and leaves a lone blank as a step of its own
when a word is typed after a paste.

The editor does not read the clock itself: `App` hands it the time with each
input, the real time in a window and its own clock in a script, where only
`hold` moves it. A script therefore always groups the same way, however
slowly it runs.

**Unsaved changes.** Every change gives the text a number that was never
used before, and undo and redo put a text back together with its number. The
document remembers the number of the text that was opened or last saved, and
has unsaved changes exactly when the two numbers differ. Undoing or redoing
to the saved text therefore clears the dot on the tab, and going past it in
either direction sets it again. Typing the same text back by hand does not
clear it: that text has a new number.

The history holds 10,000 steps per tab; past that the oldest are forgotten.
Measured with every step in a different part of a 5 MB text, which is the
worst case: 7.7 KB a step, 77 MB for a full history, about 9 µs to make a
step and 3 µs to undo one. Closing a tab drops its history.

## Mouse and clipboard

A click goes to the gap between characters nearest to the pixel, measured in
pixels along the line, so the two halves of a tab lead to its two sides
however wide it is. Past the end of a line it is the line end; below the last
line, the end of the text. Double and triple clicks take the word or line
under the pixel, and a drag begun that way grows by words or lines.

The keyboard keeps four columns clear beside the cursor; the mouse does not,
because what was clicked is already on screen and a click that shifted the
view would move the text from under the pointer. The view moves for the mouse
only when the cursor ends up outside it.

While a selection is dragged with the mouse outside the whole lines and
columns in view, a tick every 50 ms puts the cursor where the mouse points
beyond the edge and brings it into view. The further out the mouse, the more
lines or columns each tick covers; held still it carries on to the end of the
text or line. Leftwards it goes column by column, without the return to
column 0 that Home makes.

Copy and cut with nothing selected take the cursor's whole line with its line
break (the last line of the file gets one). The editor remembers that its
last copy was such a line; while the clipboard still holds that same text,
paste puts it in as a line above the cursor's line and leaves the cursor
where it was in its own line. Text that reached the
clipboard any other way, and any paste over a selection, goes in at the
cursor, which ends after it. An empty line is not copied, so it cannot wipe
the clipboard; cutting it still removes it.

## Tabs

`App` holds a list of `Editor`s and the index of the active one. An `Editor`
already was a document with its cursors, its scroll position and the widest
line seen, so a tab is exactly that and switching is changing the index:
nothing is saved or restored, which is why each tab comes back as it was
left. What belongs to the window stays in `App` and is shared: zoom, the
clipboard (a line copied in one tab pastes as a line in another) and the
status message. The size of the view is handed to the active tab before
every event and every redraw; a tab that sat in the background while the
window changed is brought back into range when it is next drawn.

The tab bar is a row of cells like everything else: a tab is its file name
with three cells either side, the left ones for the dot that marks unsaved
changes and the right ones for the close cross. The space for the dot is
always there, so a tab does not change width, and the tabs after it do not
jump, when its text is edited or saved. Names longer than 28 characters are
cut. When the tabs do not fit, the row moves by the least that shows the
whole active tab, and the wheel over the bar moves it freely.

New tabs go to the right end. Closing the active tab moves to the one that
takes its place. Closing the last tab leaves an empty unnamed text, so there
is always something to type into; the window goes only with Ctrl+Q or its
own close button.

Nothing unsaved is thrown away on one request. Closing a tab with unsaved
changes first brings that tab to the front, so that what would be lost can
be seen, and the status line asks; the same request again closes it, and
anything else in between withdraws the question, as it does for Ctrl+Q.
Two things that look like a second request are not one: the repeats of a
held Ctrl+W or Ctrl+Q are dropped in `sdl.rs`, and the second click of a
double click on a cross only asks again. Quitting asks about unsaved changes
in any tab and names the tabs.

A file is open in at most one tab. Two tabs on one file would each hold a
copy and the later save would wipe out the earlier one, so a file named
twice on the command line opens once and Save As refuses the name of a file
that is open in another tab. Paths are compared after resolving symlinks and
`..`, also for files that do not exist yet.

## File tree

A panel down the left side lists a folder: the one the first file named on
the command line is in, or without a file (or when that folder does not
exist yet) the one minicode was started in. Ctrl+B hides the panel and shows
it again; `--no-tree` starts with it hidden. Hidden, the window is laid out
exactly as if there were no tree.

`tree.rs` keeps the tree as the flat list of rows the panel shows: the
entries of the folder, and right below every open folder its own entries,
one level deeper. Opening a folder reads it then and puts its rows in;
closing it takes them out and forgets them. Nothing is read that was not
asked for, so the size of what lies below a closed folder does not matter,
and a folder that links back to itself only goes as deep as it is opened.
A flat list also makes the rest simple: drawing is a slice of it, and a
click is an index into it.

Folders come first, then files, each in alphabetical order without regard
to case. Nothing is left out: files whose names start with a dot are listed
too. A link is what it leads to, and a link that leads nowhere is a file.

A folder shows its first 10,000 entries in that order, followed by a line
saying how many more there are. All the names are read to pick those; only
past a million does the reading itself stop, and the line then says so
instead of giving a count. Measured here: opening a folder of 100,000 files
takes 55 ms.

A click on a folder opens or closes it. A click on a file goes to the tab
that has the file, whatever spelling of its path that tab was given, and
otherwise opens it in a new tab at the right end. One exception: an unnamed
text that is empty and was never typed into, such as the one minicode
starts with, gives its tab to the file. The second click of a double click
on the same row is ignored, so a folder does not open and shut again. The
row of the file in the active tab is picked out, and the row under the
mouse more quietly.

The list is what was on the disk when each folder was read; nothing
watches the disk. It is read again, with the open folders kept open, when
the panel is shown with Ctrl+B, after a save that made a new file, and
after a click that found the list out of date. So the disk can differ from
the list, and every click allows for it:

- A file that has gone is not opened. Opening from the tree uses
  `Document::open_existing`, which unlike the command line never treats a
  missing file as a new one, so a click cannot bring a deleted file back as
  an empty tab. The status line says "it is no longer there" and the row
  goes.
- A folder that has gone is reported the same way and dropped.
- A folder that may not be read opens onto one line, "(no permission to
  read)", in the warning colour, and the status line names it. It stays in
  the list, since it is there.
- A file that turned into something that cannot be edited (a folder, a
  binary file, an unreadable one) is refused with the same words as on the
  command line and gets no tab.

The panel is 28 cells wide and never more than half the window; its top
strip, level with the tab bar, holds the folder's name. Each level of depth
moves a row two cells to the right. Names too long for the panel are cut at
its edge; there is no sideways scrolling and the panel cannot be made
wider. When the rows do not all fit, the wheel over the panel moves them
and a scroll bar appears along its right edge.

## Session

When minicode quits it writes down what was open, and a start with no file
named puts it back: the same tabs in the same order, the same tab in front,
in each tab the cursor (with what was selected) and the scroll position both
ways, and for the file tree its folder, which folders were open, how far it
was scrolled and whether it was hidden.

**Files named on the command line win.** With a file named, the session is
not read at all: the tabs are the files named, the tree shows the folder of
the first, and it is on show unless `--no-tree` says otherwise. `--no-tree`
also hides the tree of a session that had it on show.

**Where it is kept.** In one file, `minicode/session` under
`$XDG_STATE_HOME`, or under `~/.local/state` when that is not set.
`--session FILE` keeps it in FILE instead and `--no-session` keeps none. A
run with `--script` keeps none either unless it is given `--session`, so a
script starts the same way every time and cannot disturb the user's own
session. There is one session, not one per folder: it is whatever the last
run to quit left, including a run that was started with files named.

**When it is written.** Once, when the run ends in the ordinary way: after
Ctrl+Q, the window's close button, or the last command of a script. The
file is replaced in one step by the code that saves documents, so a run
that dies while writing leaves the earlier session whole. A run that is
killed, or a script that stops on an error, writes nothing.

**What goes into it.** Only tabs that show a file on disk. A text without a
file and a new file that was never saved are left out; if one of them was in
front, the tab after it is. Paths are written in full, as they were named
and not with symlinks resolved, so a tab keeps the name it had. The file is
plain text, one thing per line, counting from 1 as the status line does (the
format is described at the top of `session.rs`):

    minicode session 1
    tree shown 1 /home/me/project
    open /home/me/project/src
    tab 64:17 64:10 61 1 /home/me/project/log.txt
    active 1

A cursor is kept as line and column, not as a place in the text, so it
still means something when the file has changed.

**Nothing in it is trusted.** The file may be old, edited by hand or not a
session at all, and the files it names may have changed or gone:

- A session file that is not understood, down to a single line of it, is
  not used. The editor starts as if there were none and the status line
  says "The last session could not be read" and why.
- A file that has gone, or is now a folder, binary or unreadable, is left
  out: "Cannot reopen log.txt: it is no longer there". It is not created
  again. If it was the tab in front, the one after it goes in front.
- A cursor whose line is past the end goes to the last line, and one whose
  column is past the end of its line goes to the end of that line: "todo.md
  has changed: the cursor was moved". When only the first line shown has
  gone the note says the view was moved.
- The view is kept inside the text as it is now, in a window of the size it
  is now. A view that moves only because the window holds more lines than
  it did is not mentioned.
- A tree folder that has gone gives way to the current folder, with a note.
  An open folder that has gone is simply not open.
- If nothing is left to open there is one empty tab, as on a first start.

A note about something that could not be brought back is in the warning
colour; one that only reports a moved cursor is not. Like every note it
stays until the next key press or click.

How far a view may go sideways is normally learnt from the lines drawn so
far. A view that comes back already moved sideways has had nothing drawn
yet, so for such a tab the widest line of the file is measured, in one pass:
11 ms for a 5 MB file.

## Files

Opening never stops the program. A path that does not exist opens as an empty
text that is created on the first save. A folder, a device or pipe, a file
that cannot be read, a UTF-16 file and a binary file (one holding a zero byte)
are refused and the status line says why. A refused file gets no tab; if no
file is left, the editor starts with an empty unnamed text. Nothing typed
afterwards can land on the file that was refused, because a text without a
name can only be saved by typing one.

A file that is valid UTF-8 is edited as such (a byte order mark is remembered
and written back). Other text is read as Latin-1, one character per byte,
which cannot lose data. If every line end is CR LF the file is held with plain
`\n` and the CRs return on save; a file with mixed line ends keeps them exactly
as they are. A file opened and saved without edits is byte-for-byte unchanged.

Saving writes the new contents to a temporary file beside the target, flushes
it to disk, and renames it over the target, which the system does in one step.
The target is never written in place, so at every moment it holds either the
whole old text or the whole new one, whatever happens to the program or the
disk part-way. The price: a file in a folder that allows no new files cannot
be saved, even if the file itself is writable. Permissions are copied (the
temporary file is private until then), symlinks are followed, and a read-only
file is refused. Hard links to the old file are not kept.

Save As (Ctrl+Shift+S, and Ctrl+S on a text without a name) asks for the
name in the status line, starting from the one the tab has. While it is open
the keyboard belongs to it: typing, the arrow keys, Home, End, Backspace,
Delete and paste edit the name, Enter saves, Esc or a click anywhere drops
it. A relative name is taken from the folder minicode was started in, and
`~/` is the home folder. The save is the same all-or-nothing save, to the
new name, which then becomes the tab's file; the file it had before stays as
it was last saved. The name of a file that already exists needs Enter twice,
and changing the name in between withdraws the first. When the save fails
the prompt stays open with the reason, the tab keeps the file it had, and the
name can be corrected. There is no file dialog: without a toolkit it would
have to be built first, and the prompt needed only the status line.

A save that fails changes nothing on disk, leaves the text marked as modified
and puts the reason in the status line; quitting still asks first. A save
killed part-way leaves its temporary file (`.NAME.minicode-PID.tmp`) behind;
the next successful save of that file removes it, unless the process that
owns it is still running.

## Drawing

The whole window is redrawn into the canvas whenever something changed, and
only then; while idle the program sleeps until the next event or cursor blink.
A full redraw takes about 1 ms at 1600x1000 in a release build.

The font is one 8x16 bitmap per printable ASCII character, written in
`glyphs.txt` as rows of `#` and `.` and compiled in. Glyphs are 7 pixels wide
with 1-pixel strokes; capitals sit on rows 2-11, lower case on 5-11. Zoom
draws each font pixel as an NxN block (1 to 4). Other characters show as a
hollow box.

## The window

SDL2 is called through hand-written declarations in `sdl.rs`; events are read
from SDL's event record by field offset. Pixels are copied straight to the
window surface (SDL's OpenGL detour is switched off: here it added nine
threads and made every redraw several times dearer). Clipboard text above 4 MB stays inside minicode,
because SDL sends it to the X server in one request and an oversized request
terminates the program.

## Script mode

`--script FILE` runs commands (listed at the top of `script.rs`) instead of
waiting for input, then exits. Commands become the same `Event`s real input
produces and go through the same code; places in the text can be given as
`LINE:COL`, tabs and their close crosses as `tab:N` and `close:N`, and rows
of the file tree by name as `tree:src/main.rs`, which are turned into a
pixel and clicked. `type` sends one character at a time, as a keyboard does.
`status` prints the status line, `tabs` the tab bar, `tree` the file tree
and `text` the lines in view with the cursor and the selection marked. The
real window is
opened and drawn after every command, the cursor does not blink, real
keyboard and mouse input is ignored, and `screenshot` saves the canvas. The
window on screen was checked to be pixel-identical to the saved picture.

A drag that has to be held is written as `press`, `move`, `hold` and
`release`. `hold 250` lets 250 ms pass on the editor's own clock at once, in
the steps the real loop would wake at, so a held drag scrolls by the same
amount on every run and no script has to sleep.

## Tests

`cargo test --offline` runs unit tests in each file: the rope against a plain
string under random edits, file round trips, every editor command, the file
tree against real folders, and the app driven by events with the drawn
pixels checked. For the session, a project is worked on, quit and started
again through the same code `main` uses, and the two windows must be drawn
the same to the pixel. Tests that need files use `scratch/` and remove them.
Four timing runs are kept out of the normal run: 300 MB of text with
`cargo test --offline --release -- --ignored --nocapture big`, a folder of
100,000 files with `... --nocapture huge_folder`, a full undo history with
`... --nocapture undo_history`, and a view put back in a 5 MB file with
`... --nocapture place_timing`.

Not covered by the tests: `sdl.rs` against the real SDL. That was checked by
hand under `xvfb-run` with `xdotool` (typing, shortcuts, clicks, double and
triple clicks, drags held outside the window on each side, the wheel with and
without Shift, resizing, the clipboard; for tabs: Ctrl+Tab and
Ctrl+Shift+Tab, clicks on tabs and crosses, the middle button, Ctrl+N,
Ctrl+S and Ctrl+Shift+S with a name typed, and Ctrl+W held down for 1.5 s,
which closed one saved tab and left the unsaved one behind it alone; for
the file tree: clicks on folders and files, a double click on a folder, a
click on a file that was already open, and Ctrl+B both ways; for undo:
a line typed in one go, a pause of 1.6 s, more typing and Backspaces, then
Ctrl+Z, Ctrl+Y and Ctrl+Shift+Z with a save after each to read the result
from the file, and Ctrl+Z held down for 1.2 s, which took eleven steps
back; for the session: three files named, cursors moved, Ctrl+Q, then two
starts with no file named, typing in the second to see where the cursors
were, with the session in its usual place under an `XDG_STATE_HOME` set to
a folder in `scratch/`).

A window started by hand without `--script` keeps its session in the home
folder unless it is told otherwise. For a check, start it with
`--no-session`, with `--session` and a file in `scratch/`, or with
`XDG_STATE_HOME` set to a folder there.

The demo scripts below run in windows 24 pixels taller than before tabs
existed, which is the height of the tab bar, so the text area and with it
every stop is as it was. Run against the version without tabs, the status
lines of `cursor-walk.sh` and `mouse-and-clipboard.sh` came out the same,
but for the one stop that drags above the window, which is now further from
the text and scrolls faster. The same scripts are run with `--no-tree`;
when the file tree was added, all 106 of their pictures came out byte for
byte as before.

`demo/cursor-walk.sh` walks the cursor through `demo/sample.rs` with every
movement key, printing the status line at each of 34 stops and saving a
picture of each in `screenshots/cursor-walk/`.

`demo/mouse-and-clipboard.sh` works on a copy of `demo/sample.rs` with the
mouse and the clipboard, 46 stops with the status line and a picture each in
`screenshots/mouse-and-clipboard/`, then prints what changed in the file and
compiles the result.

`demo/tabs.sh` works with tabs on copies of `demo/notes.txt` and
`demo/sample.rs`: two files from the command line, a third made with New and
named with Save As, switching by key and by click, closing with and without
unsaved changes. 15 stops with the tab bar, the status line and a picture
each in `screenshots/tabs/`, then what the session left on disk.

`demo/file-tree.sh` builds a small project in `scratch/` and works on it
with the file tree: folders opened and closed, files opened by clicking
them, a click on a file that is already open, a folder that may not be read,
a file deleted while the tree still lists it, a folder of 12,000 files
scrolled to its end, the tree hidden and shown, and a new file that appears
in the tree when saved. It prints the tree as text at each stop and saves 13
pictures in `screenshots/file-tree/`.

`demo/undo.sh` types, pastes, deletes and saves in a three-line file, takes
all of it back one Ctrl+Z at a time and brings it back with Ctrl+Y and
Ctrl+Shift+Z, and ends with typing broken by a pause: 21 stops, each with
the text (cursor and selection marked) and the status line, and four
pictures in `screenshots/undo/`.

`demo/session.sh` starts minicode six times on a small project in
`scratch/`: with three files named, which are worked on and quit; with no
file named, where the picture of the window must be the same byte for byte
as the one before the quit; after one of the files was deleted and another
cut to one line; with a file named; with no file named again; and with a
session file that is not one. It prints the tab bar, the status line, the
text and the tree at each of 10 stops and the session file after each run,
and saves three pictures in `screenshots/session/`.

`demo/file-cases.sh` runs the real program through each awkward file case
with a script, saves a picture of every step in `screenshots/`, and then kills
the editor repeatedly while it saves an 8 MB file, checking each time that the
file on disk is whole.
