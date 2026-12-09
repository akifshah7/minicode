# How minicode is built

minicode is one Rust program with no crates. SDL2 gives it a window, input and
the clipboard; zlib compresses screenshots. Everything else is in `src/`.

## The parts

| File | What it does |
| --- | --- |
| `rope.rs` | Stores the text. |
| `document.rs` | A file: its text, path, encoding and line ends; loading and saving. |
| `editor.rs` | A document plus cursors and scroll position; every editing and moving command, and the undo history. One per tab. |
| `editor/assist.rs` | The typing help, as more commands of the editor: brackets and quotes closed and typed over or put around a selection, the indentation of a new line and of a closing bracket, Tab, Shift+Tab and Backspace by the level, Ctrl+/, the bracket pair at the cursor. |
| `brackets.rs` | What the typing help asks about the text: where a bracket's partner is, whether a place is code, comment or string, how each language writes a comment. |
| `tree.rs` | The file tree: a folder's entries as the rows the side panel lists; reading folders as they are opened. |
| `session.rs` | What is remembered between runs: the session file, written and read, and the files of a session opened again. |
| `syntax.rs`, `syntax/` | Syntax colouring, the reading: which language a file is in, and one scanner per language (`rust.rs`, `c.rs`, `python.rs`, `json.rs`, `markdown.rs`) that says what each part of a line is. |
| `colour.rs` | Syntax colouring, the keeping up: the colours of the lines in view after any edit, without reading the whole text again. One per tab. |
| `theme.rs` | The colours of the window: the built-in light and dark themes, and the theme file that changes them. |
| `settings.rs` | The choices remembered from run to run whatever is opened: which theme is in use. |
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
is built on that, and syntax colouring keeps such a copy to find out what
an edit changed: two ropes of which one is an edited copy of the other can
be compared for the start and the end they still share without reading
them, by passing over every node they have in common
(`Rope::common_ends`). Background search is meant to use snapshots too.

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

**What a key brings with it.** A bracket closed for the user, the
indentation Enter adds and the indentation a closing bracket gives up (see
Typing help) are made by the same edit as the key itself, so they are in
its step and one undo takes back both. The spaces of a level that Tab
puts in or Backspace takes are one edit too, and these two keys stay what
they were to undo: Tab is typing and goes into a run of it, Backspace
into a run of Backspaces. Lines moved a level, and a bracket or quote put
around a selection, are steps of their own like every other command. A step also keeps which closing
brackets could still be typed over before and after it, and undo and redo
put that back with the text: a block that is opened, undone and opened
again is still closed once.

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

## Syntax colouring

Rust, C, Python, JSON and Markdown are coloured, each by a scanner written
for it. The language is told by the end of the file's name: `.rs`; `.c` and
`.h`; `.py`, `.pyi`, `.pyw`; `.json`, `.jsonc`, `.jsonl`, `.ndjson`,
`.geojson`; `.md`, `.markdown`, `.mkd`. A file whose name says nothing is
Python if its first line is a `#!` line that names python. Everything else
is plain text and is not coloured. The status line names the language at
its right end, and a file saved under another name takes the language of
that name.

**Scanners.** A scanner (`syntax/`) reads one line and reports stretches of
it, each with a kind: comment, string, escape, number, keyword, type and
so on (`syntax::Kind`), which the theme turns into a colour. It never looks
beyond its line. What it has to know from the lines before, it is handed
as a `State` of six bytes, and it hands back the state the next line starts
in. So the colours of a line depend on two things only: its own text and
the state before it. What each scanner follows from line to line:

- Rust: block comments, which nest, with how deep; strings; raw strings,
  with the number of `#` that closes them; an attribute not closed on its
  line.
- C: block comments, which do not nest; and what a backslash at the end of
  a line carries over, which is a `//` comment, a string, or a line of
  code, on whose continuation a `#` does not start a preprocessor line.
- Python: strings in triple quotes, of either quote, raw or not; strings in
  single quotes whose line ends with a backslash.
- JSON: nothing, by its own rules. Comments are not JSON, but files that
  are JSON in all else have them, so `//` and `/* */` are read as comments
  and the second is followed across lines. What JSON does not allow and a
  scanner can tell is drawn as an error, in red and underlined: bare words,
  numbers such as `01` and `.5`, strings in single quotes, unknown escapes,
  a string not closed on its line.
- Markdown: fenced code blocks, with the character and the length of the
  fence that opened them, and HTML comments. A block whose fence names
  Rust, C, Python or JSON is coloured by that language's scanner, whose
  state travels inside Markdown's; the closing fence ends the block
  whatever that scanner was in the middle of.

These are scanners, not parsers, and names are coloured by simple signs. A
name followed by `(` is a function, one that starts with a capital is a
type, one all in capitals is a constant; in Rust a name followed by `!` is
a macro and `'a` is a lifetime unless a quote closes it; in C a name ending
in `_t` is a type; in JSON a string is a member's name if a colon follows
it on the same line. Python's `match`, `case` and `type` are keywords only
at the start of a line that reads like such a statement. Markdown's
emphasis, links and inline code are found within one line, by simpler rules
than CommonMark's. Every scanner takes any line in any state without
failing: a test feeds them thousands of lines of random fragments.

**Keeping up (`colour.rs`).** To colour a line, its state is needed, and
finding that from nothing means reading the text from its first line. So
the state is noted at a *mark* every 32 lines, or sooner where lines are
long (after 4 KB, so a very long line has a mark on either side). The view
is coloured by reading from the last mark before it, which is never far,
and nothing is kept of that but the picture: the colours of the lines in
view are worked out again for every frame, from text that is at hand
anyway.

An edit makes the mark before it *stale*: its state still holds, but what
follows has to be read again, up to the next mark. If the state arrives
there as it was noted, nothing further down has changed and the work is
over. That is the case for nearly every key, and it is why typing reads a
few dozen lines however long the file is. If the state arrives changed, as
when a comment has just been opened, it is noted and that mark is the stale
one: the change moves down the text mark by mark until a mark agrees or
the text ends. When the comment is closed again before that has got far,
the marks beyond still hold the old states, the first of them agrees, and
the rest of the text is never read.

Only the part of this that lies above the view has to be done before a
frame can be drawn, and it is done then, so what is on screen is always
right: also in a window that opens scrolled into the middle of a long
comment, where the first frame reads everything above it. The rest is done
when nothing else is going on, 256 KB per `Tick`, with a look for input
between two slices. This also reads a newly opened file to its end, so
that a later jump finds the marks there. It changes nothing that is in
view and causes no redraw.

Nobody reports edits to the colouring. Before each frame it compares the
text with the copy it kept from the frame before (see Text storage), and
from the start and the end the two share it knows which lines changed:
marks before them stay, marks among them go, marks after them move with
their lines. Typing, pasting, undo, redo and several cursors at once are
all the same to it, and whatever changes the text in future is covered
without knowing about colours.

**What it costs**, measured in a release build on this machine. Scanners
read about 300 MB of Rust a second. In a 30 MB file (1.2 million lines) in
a 1000x700 window that opens in the middle, the first frame takes about
45 ms, of which nearly all is reading the 15 MB above the view; after that
each key typed reads at most 4.1 KB and its frame takes 0.3 to 0.5 ms on
average and 1.3 ms at most (`demo/colours.sh`, run seven times on two
days; it was 2.4 KB before frames also looked for the partner of the
bracket at the cursor, with the same times). In 354 MB (16.6 million lines) the first view
in the middle takes 0.6 s, a key and the view after it 15 to 20 µs, and
Enter 0.15 ms, because the marks below it are renumbered; the rest of the
file is read in the background in 0.7 s, in slices of under 2 ms; the marks
take 8 MB. The most a single key can cost is a comment opened far up
followed at once by a jump to the end, before any background work: then
everything between is read again. That took about 60 ms for the 15 MB
below a comment opened in the middle of the 30 MB file, and 1.4 s for all
of the 354 MB, and as much again when the comment is closed with the view at the
end. Left alone for that long after the edit, the jump costs nothing.

**Limits.** The font has one weight, so nothing is bold or italic and
Markdown's strong and emphasised text differ from plain text by colour
only. A Markdown heading written with a line of `===` under it is not
coloured, because its scanner cannot look at the next line, and for the
same reason a JSON member whose colon is on the next line is coloured as a
value. Inside Python's f-strings the `{}` parts are string like the rest.
C++ is not C: its files are not coloured. Of a line longer than 4 KB only
the part in view gets colours kept for it, but the whole line is read for
every frame it is in, about 3 ms a megabyte. There is no way to switch
colouring off and no way to pick the language by hand.

## Themes

Every colour in the window, of the text and of what is around it, comes
from a `Theme`: 46 colours, each with a name. There are two themes, a
light one and a dark one, both built in (`theme.rs`), and Ctrl+T switches
between them. A first start is light.

**The theme file.** The user can change any colour of either theme in a
text file: `minicode/themes` under `$XDG_CONFIG_HOME`, or under `~/.config`
when that is not set; `--themes FILE` reads FILE instead. A theme starts
with its name in brackets, and under it stands one colour per line:

    # paper by day, navy by night
    [light]
    background = #FDF6E3
    keyword    = #8B1A8B

    [dark]
    background = #0B1622
    comment    = #8FA8C0

A colour is `#RRGGBB`, or `#RGB` for short. Lines that start with `#` and
empty lines are skipped. Names may be written with capitals and with `_`
for `-`. What the file leaves out stays as it is built in, so a file holds
only what its owner wanted different, and a later version that knows more
colours does not make it wrong. `minicode --print-themes` prints the
built-in themes as a file that names every colour, to start from; read
back, it gives exactly the built-in themes.

**When the file is read.** At the start, and again at every switch of
theme. Nothing watches it. So a change made to the file while minicode is
open comes into the window with Ctrl+T pressed twice.

**When the file cannot be used.** No file where one would be is the
ordinary case and nothing is said about it; the themes are the built-in
ones. A file with a line that cannot be understood is not used at all:
both themes are the built-in ones, also the theme and the lines that were
right. That way a theme is never half what was meant, and there is one
thing to say: the status line names the first wrong line by its number,
says what is wrong with it, and how many more lines are. It says so in
the warning colour at the start and again at every switch, until the line
is put right. What can be wrong with a line: a colour that is not one
(`gren`, `#12345`), a name that is no colour's, a theme that is neither
`[light]` nor `[dark]`, a colour above the first theme, a line that is
neither. A file that cannot be read, or is not text, is reported the same
way. A theme file named with `--themes` that is not there is reported
too, since it was asked for.

Nothing checks that a theme can be read. Text in the colour of its
background is taken as it is written. The built-in themes are checked:
a test measures every kind of text against the background, the line of
the cursor and the selection in both.

**Remembering the theme.** Which theme is in use is kept in
`minicode/settings`, in the folder the session is in, or in the file
`--settings FILE` names:

    minicode settings 1
    theme dark

It is not part of the session, which is read only when no file is named
and written only when minicode quits. The settings are read at every
start, whatever is opened, and written at the moment of the switch, so a
theme chosen in a run that is later killed is still the theme of the next
start. `--no-session` does not stop it. If the file cannot be written,
the theme is switched all the same and the status line says that it will
not be remembered. A settings file that is not one is not used, with a
note; lines in it that are not known are passed over, since a later
version may have written them.

A run with `--script` reads no theme file and keeps no settings unless it
is given `--themes` or `--settings`, for the reason it keeps no session:
it looks the same every time, on anyone's machine, and leaves the user's
own files alone.

**Limits.** Two themes, with fixed names; minicode does not follow the
desktop's own light or dark setting. One wrong line puts the whole file
out of use. The file is not watched. With two windows open, each has its
own theme until its next start, and the last one switched decides what
the next start is. A colour cannot be given by a name such as `red`.
There is still one font weight, so no theme can make anything bold.

## Typing help

Five things, all in `editor/assist.rs`: brackets and quotes are closed as
they are typed or put around what is selected, a new line is indented,
Tab, Shift+Tab and Backspace work by the level, Ctrl+/ turns lines into
comments and back, and the bracket at the cursor is shown with its
partner. Where brackets are concerned, none of them looks at them as mere
characters. What is code, what is comment
and what is string is asked of the scanners that colour the text
(`brackets.rs`): the state of a line is a short read from the nearest mark
the colouring keeps, and the line is then scanned as for drawing. A text
without a language has neither comments nor strings, and everything in it
counts as code.

**Whether a typed character is in a string.** The colours of what is
already there do not say: the end of a `//` comment is still comment, and
the place after a closing quote is code again. So the line is read up to
the cursor with one more character put after it, a digit, and the answer
is what the digit came out as. A digit is what no language makes anything
special of.

**Closing.** `(`, `[`, `{`, `"` and `'` typed in code get their closing
one, with the cursor left between the two. Only where it is likely to be
wanted: when what follows the cursor is the end of the line, a blank, a
closing bracket or one of `, ; : .`. A quote is not closed after a letter
or digit (the apostrophe of `don't`), unless that is a string prefix such
as Python's `f` or Rust's `br`, nor after another quote or a backslash.
`'` is not closed in Rust, where it starts a lifetime more often than a
character, and a bracket typed right after a `'` in Rust is left alone
for the same reason. In Python a third quote after two gets three closing
ones. Pasted text is never touched.

**Typing over.** The editor remembers each closing character it put in,
with its opening one, as two places in the text that move with every edit
(`Editor::pairs`), for as long as a cursor is between the two. Typing that
character when it is next moves the cursor over it. A closing bracket that
was there before is not typed over: `)` before such a `)` is one more `)`.
Backspace after the opening one takes the closing one too while nothing is
between them.

A block's closing bracket ends up lines below the cursor, so the same
holds across blanks: when nothing but blanks and line breaks lies between
the cursor and a closing bracket of the editor's own, typing that bracket
means that one. From a blank line the cursor goes to it and the blank
lines go. From the end of a line of text the bracket comes up to the
cursor. With blanks only, on one line, the cursor steps over them. So
`{`, Enter, a body, Enter, `}` gives one `}`, where it belongs.

**New lines.** Enter keeps the indentation of the line, as before, and
adds one level when the last thing before the cursor is an opening
bracket in code, or in Python a colon; blanks and a comment after it do
not hide it. Between a bracket and its closing one, the closing one is put
on a line of its own below, at the old indentation.

A level is what the lines around the cursor use (`indent_unit`): a tab if
the line is itself indented with one, or if more of the 200 lines either
side start with a tab than with spaces; otherwise the step by which those
lines are most often indented further than the line before them, from 2 to
8 spaces. A step of one space is how the lines of a block comment sit
under its first line, and is never a level. A text that shows nothing gets
four spaces in Rust, Python, JSON and Markdown and a tab in C and plain
text.

**Around a selection.** `(`, `[`, `{`, `"` or `'` typed while something
is selected is put before it and its closing one after it, as two small
edits, so that a selection of any size costs the same. What was selected
stays selected, in the direction it was made, which lets a second
character go around the first. This is done in every language and also
in a string or a comment: there the rules for closing do not apply,
because the choice is not between one character and two but between
keeping what is selected and losing it. The closing one is not
remembered as the editor's own, since no cursor stands before it. With
several selections each gets its own, and a bare cursor among them is
typed at as ever. Any other character replaces the selection.

**Levels.** Tab at a cursor puts in one level: a tab where a level is a
tab, and otherwise spaces up to the next stop, a stop being a column that
a whole number of levels reaches. At the start of a line that is properly
indented this is one level exactly, and on a line that is two columns off
it puts the line right instead of keeping it off. Backspace is the same
backwards, while nothing but blanks stands before the cursor on its line:
spaces go back to the stop before, across no tab; a tab goes by itself,
as it always did. Behind text Backspace takes one space. For both keys
the level is asked for without the cursor's own line (`unit_for_cursor`):
that line is the one being changed, and when it stands three columns
further in than the line above, that is no reason to think levels are
three wide.

Tab with a selection that goes over a line break, and Shift+Tab always,
work on whole lines: the same lines as Ctrl+/, those with a cursor or part
of a selection on them. Here levels are counted from the start of the
line and not to a stop. Each line gets one level in front, or loses one,
whatever it had, so that lines which are lined up with one another, as
the second line of a call is under its first argument, stay lined up, and
Shift+Tab after Tab gives back exactly what was there. A line that starts
with a tab gets a tab, in a text of spaces too, and loses a tab; any other
line gets what a level is around the first of the lines, and loses blanks
from its start until a level's width of them is gone or they end. A line
with less than a level loses what it has. Lines with nothing on them are
not given blanks. What was selected stays selected; a selection that
starts at the start of a line takes the new level in, so that the next Tab
or Shift+Tab finds the same lines. The lines are rewritten as one edit,
and if no line changes there is no edit and nothing to undo.

**Closing brackets.** `)`, `]` or `}` typed as the first thing on a line,
where none of the editor's own lies ahead, takes the indentation of the
line that holds its partner, found as below. When the partner is too far
off to look for, it gives up one level. With no partner at all, or in a
comment or string, it is typed where it is.

**Comments.** Ctrl+/ works on the lines that have a cursor or part of a
selection on them; a selection that ends at the very start of a line does
not reach that line. Blank lines are passed over. If every other line
already starts with the comment sign, the sign and one blank after it are
taken off each; if not, each gets the sign and a blank, all in one column,
after the indentation the lines share. Doing it twice gives back the text
exactly. What was selected stays selected, and a bare cursor moves with
its text. The sign is `//` in Rust, in C (C99 and later take it) and in
JSON (where it is what the scanner here reads as a comment), `#` in
Python, and `<!--` with `-->` at the end of the line in Markdown. Plain
text has none, and the status line says so. The lines are rewritten as one
edit, whatever their number.

**The bracket at the cursor.** When there is one cursor and nothing is
selected, the bracket before it, or else the one after it, is drawn on a
coloured ground, and so is its partner. The one before goes first because
it is the one just typed. The partner of an opening bracket is the first
closing one of its kind after it that is not used up by another opening
one on the way, and the other way round; only brackets of the same class
count, so that a bracket in a string or a comment is neither taken for
code nor left without its own partner in the same string. A bracket in
code with no partner in the whole text is drawn on red. One in a comment
or a string is not: there it is no mistake.

Forwards the search reads line after line from the bracket. Backwards it
cannot: a scanner reads forwards only. So it goes back a block at a time,
from one of the colouring's marks to the next, notes the brackets of the
block and goes through those last first. Either way it gives up after
1 MB (`brackets::REACH`), and in a line longer than that it does not
start; then nothing is shown. The answer is kept until the text, the
cursor or the language changes. It is not looked for while the cursor's
line is out of view, since the search has to know the state of that line,
which a view elsewhere in a big file has no other reason to work out.

**What it costs**, measured in a release build on this machine in 34 MB of
Rust (1.7 million lines, `typing_help_timing`, run three times): a
bracket typed and closed 13 to 100 µs, Enter with its indentation 12 to
40 µs, a closing bracket lined up with its partner 45 µs, the partner of
a nearby bracket 12 to 21 µs, each reading under 1.5 KB. A partner out of
reach costs 5 ms forwards and 8 to 10 ms backwards, once, until the
cursor or the text changes. Ctrl+/ takes 7 to 10 µs for one line, 0.13 ms
for 1,000 and 0.26 to 0.29 s for all 1.7 million. Tab and Backspace by
the level take 20 to 30 µs, Tab or Shift+Tab on 1,000 lines 0.1 ms and on
all 1.7 million lines 0.16 to 0.18 s, and a bracket around the whole text
2 to 3 ms. (The first edit or two after a change to the whole text has
been undone take 2 ms more, whichever key it is.) These are the keys
themselves; the frame drawn after each is counted by `demo/colours.sh`,
where lines with brackets and quotes are typed into a 30 MB file: it now
reads at most 4.1 KB where it read 2.4 KB, and takes as long as before.

**Limits.** Text typed by an input method several characters at a time
gets no help. Tabs or spaces, and how wide a level is, are read off the
lines around the cursor and cannot be set; where two widths of step are
equally common there, the smaller is taken. Delete does not take a level,
and Tab behind text goes to the next stop rather than lining up with
anything above. Nothing goes back a level by itself after `return` or
`break`. A closing
bracket takes the indentation of the line its partner is on, which is not
the start of the statement when that runs over several lines. In
Markdown, lines in a code block are commented as Markdown. A bracket
closed for the user in a file of a language that is not known here is
closed inside its strings and comments too, since those cannot be told.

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
`status` prints the status line, `tabs` the tab bar, `tree` the file tree,
`text` the lines in view with the cursor and the selection marked, and
`colours` the lines in view with a letter under every coloured character
(`c` for comment, `s` for string and so on), `bracket` which bracket at
the cursor is picked out and where its partner is, and `theme` which
theme is in use and where it comes from. The real window is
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
pixels checked. For colouring, each scanner is checked against lines with
the expected colours written under them, and the colours after 500 random
edits in each language (typing, pastes, deletions, undo, work in the
background in between) must be those of reading the whole text afresh,
with every mark checked against the true state of its line. For the
typing help, every bracket of 40 random texts in the five languages and in
plain text must find the partner that reading the whole text finds, and
after each of 18,000 random keys (brackets, quotes, Enter, Backspace,
Tab, Shift+Tab, moves with and without a selection, Ctrl+/, undo and
redo) every closing bracket the editor believes to
be its own must be one, and undoing everything must give back the text
that was there. For the themes, the built-in ones must come back
unchanged from their own printed file, every kind of wrong line must be
named with its number, and both built-in themes are measured for
contrast: each kind of text against the background, the line of the cursor
and the selection. For the session, a project is worked on, quit and started
again through the same code `main` uses, and the two windows must be drawn
the same to the pixel. Tests that need files use `scratch/` and remove them.
Six timing runs are kept out of the normal run: 300 MB of text with
`cargo test --offline --release -- --ignored --nocapture big_text`, a
folder of 100,000 files with `... --nocapture huge_folder`, a full undo
history with `... --nocapture undo_history`, a view put back in a 5 MB file
with `... --nocapture place_timing`, colouring in 354 MB of Rust with
`... --nocapture big_file_colouring`, and the typing help in 34 MB of Rust
with `... --nocapture typing_help_timing`.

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
a folder in `scratch/`; for colouring: a 30 MB Rust file opened without a
script, which was read to its end in the background within the first
second and a half and then used 1/100 s of processor time in 2 s of
idling; a line
typed at its end; `/* ` typed on its first line, half a second's wait and
Ctrl+End, where the last lines were comment and the frame had read 1.6 KB;
Ctrl+Z and Ctrl+End again, where they were code; for the typing help: an
empty Python file into which `def f(x):`, Enter and `rows = {"a": [x, (1`
were typed and saved, which gave the three closing brackets and the
indentation; then `)]}` typed over them, Enter, `return rows`, and
Ctrl+/ twice with a save after each; and Ctrl with the keypad's `/` and
Ctrl+Shift+/, which both made a comment of the cursor's line; for the
themes: a window started without `--script`, with `XDG_CONFIG_HOME` and
`XDG_STATE_HOME` set to folders in `scratch/` and a theme file there that
changes the dark background, where a pixel of the text area was white at
the first start, the file's colour after Ctrl+T, the file's colour again
at the next start, and the built-in dark after the file was given a wrong
line and Ctrl+T was pressed twice).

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

When colouring was added, every older demo script printed what it printed
before, but for the language now named at the end of the status line of a
Rust or Markdown file, and 94 of their pictures were taken again, since
they show such files.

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

`demo/colours.sh` shows syntax colouring in five runs: the six files of
`demo/colours/`, one or two of each language, with a picture of each; a
comment opened and closed and a string left open in the Rust file, then
undone; a C file made for the purpose that a session opens in the middle
of a comment of 4,000 lines, with the colours of the lines in view printed
as text; a Rust file of 30 MB opened in its middle, in which five lines are
typed a key at a time; and the same file with a comment opened in its
middle and a jump to its end. The last three run with `--timing`, which
prints how long the first frame and the later ones took and how many bytes
of text each read, for its colours and for the bracket at the cursor. 16 pictures in `screenshots/colours/`.

When the typing help was added, every older demo script printed what it
printed before, and 14 of their pictures were taken again: those in which
the cursor is next to a bracket, which is now picked out with its partner.

`demo/typing-help.sh` types into a Rust file and a Python file from
`demo/typing-help/`, a key at a time: a `}` that goes back to where its
block began, a function with brackets and quotes closed and typed over and
none closed inside a string or comment, Python's three quotes and a call
written over several lines; then the bracket at the cursor at four places,
and Ctrl+/ on selected lines and on one. After each kind of help comes one
Ctrl+Z and the text it leaves. It prints the text with the cursor at 21
stops in Rust and 18 in Python, then what was typed into each file, and
compiles and runs the Rust file and runs the Python one. 15 pictures in
`screenshots/typing-help/`.

`demo/indent.sh` works on the two files of `demo/indent/`: a Python file
indented with four spaces and a C file indented with tabs, each with
something left to put right. In each it presses Tab on an empty line,
types two lines, takes a level back with Backspace, puts lines under a
new `if` or `for` one level in with Tab and brings them out with
Shift+Tab (in C the second of them is lined up with spaces after its tab,
and stays so), outdents one line with only a cursor on it, and puts quotes
around words and brackets around a longer selection. After each of them
comes one Ctrl+Z and the text it leaves. It prints the text with the
cursor and the selection at 17 stops in Python and 15 in C, with every
tab of the C file shown as `--->` because a picture cannot tell a tab
from spaces; then what was changed in each file, how many tabs the Python
file has and how many lines of the C file start with a space (none), and
runs the Python file and compiles and runs the C one. 12 pictures in
`screenshots/indent/`. When this was added, every older demo script
exited as before and all of their pictures came out byte for byte the
same.

When themes were added, every older demo script printed what it printed
before and all of their pictures came out byte for byte the same: a script
run reads no theme file and starts in the light theme.

`demo/themes.sh` shows the Rust and the Python file of `demo/colours/` in
the built-in light theme and, after Ctrl+T, in the dark one, with the file
tree on show; starts again with another file named, where the theme is
still dark; runs with a theme file of 16 lines that changes five colours
of the light theme and six of the dark; with the same file after two of
its lines were made wrong, where the status line names line 15 and the
window is in the built-in colours; with the lines put right; and with a
theme file that is not there. It prints which theme is in use and the
status line at 12 stops, and the settings and theme files involved. 10
pictures in `screenshots/themes/`.

`demo/file-cases.sh` runs the real program through each awkward file case
with a script, saves a picture of every step in `screenshots/`, and then kills
the editor repeatedly while it saves an 8 MB file, checking each time that the
file on disk is whole.
