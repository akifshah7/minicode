# How minicode is built

minicode is one Rust program with no crates. SDL2 gives it a window, input and
the clipboard; zlib compresses screenshots. Everything else is in `src/`.

## The parts

| File | What it does |
| --- | --- |
| `rope.rs` | Stores the text. |
| `document.rs` | A file: its text, path, encoding and line ends; loading and saving. |
| `document/load.rs` | Reading a file a part at a time: the bytes of a file made into text, line ends and encoding in parts of any size, and the two threads that read a big file beside the window. |
| `editor.rs` | A document plus cursors and scroll position; every editing and moving command, and the undo history. One per tab. |
| `editor/assist.rs` | The typing help, as more commands of the editor: brackets and quotes closed and typed over or put around a selection, the indentation of a new line and of a closing bracket, Tab, Shift+Tab and Backspace by the level, Ctrl+/, the bracket pair at the cursor. |
| `editor/pane.rs` | The second view of a text, for a window split in two panes: the cursors and the scroll position of the pane that does not have the keys, kept on their text while it is edited from the other one, and what a change of the text says about itself so that they can be. |
| `brackets.rs` | What the typing help asks about the text: where a bracket's partner is, whether a place is code, comment or string, how each language writes a comment. |
| `tree.rs` | The file tree: a folder's entries as the rows the side panel lists; reading folders as they are opened. |
| `session.rs` | What is remembered between runs: the session file, written and read, and the files of a session opened again. |
| `syntax.rs`, `syntax/` | Syntax colouring, the reading: which language a file is in, and one scanner per language (`rust.rs`, `c.rs`, `python.rs`, `json.rs`, `markdown.rs`) that says what each part of a line is. |
| `colour.rs` | Syntax colouring, the keeping up: the colours of the lines in view after any edit, without reading the whole text again. One per tab. |
| `minimap.rs` | The minimap: how the lines of a text of any length fit into a column of pixels, where the part on screen is in it, and the picture of the whole text made small, kept from frame to frame and made again a part at a time. One per pane. |
| `find.rs` | Find and replace in a file: where a piece of text, or what fits a pattern, occurs in a text, searched a slice at a time and kept right through edits; and the text with every such place replaced, made a slice at a time. One per tab. |
| `regex.rs` | Patterns for the find bar: a pattern read into a program, and the machine that runs the program over a text without ever going back in it. |
| `folder.rs` | Find in the whole folder, the searching: a thread that goes through the files below a folder, reads each as a tab would, searches it as the find bar would, and sends back the lines that have a hit. |
| `files.rs` | Going through a folder (`Walk`): every file below it in the order of the tree, without what git ignores, `.git` and caches unless those are asked for, and without what a filter leaves out. The search of the folder walks with it, and so does the quick opener's listing, which is here too: a thread that hands the files over as it finds them. |
| `ignore.rs` | What a `.gitignore` file leaves out: its lines read into rules, and a path asked against them. Also one rule read strictly, for what a person types. |
| `filter.rs` | The files box of find in the whole folder: `*.rs, !tests/` read into rules that say which files are looked in, or what is wrong with it. |
| `fuzzy.rs` | The quick opener, the matching: whether a path has the letters that were typed, in order; how good a match it is; and which of its letters they are. |
| `theme.rs` | The colours of the window: the built-in light and dark themes, and the theme file that changes them. |
| `settings.rs` | The choices remembered from run to run whatever is opened: which theme is in use, and what the files box of find in the whole folder last searched with. |
| `app.rs` | The window's contents: the tabs, the tree panel, the one or two panes of text, turning input into editor commands, the file name prompt, the find bar, and drawing everything. |
| `app/results.rs` | Find in the whole folder, in the window: the results panel with its two boxes and four options, its keys and clicks, and opening a line that was found. |
| `app/opener.rs` | The quick opener and go to line, in the window: the box over the text, the list under it, its keys and clicks, opening a file and going to a line. |
| `event.rs` | Input as the editor sees it (keys, text, mouse, resize). |
| `canvas.rs` | A block of pixels with fill and glyph drawing, and a picture copied in or laid over what is there. |
| `font.rs`, `glyphs.txt` | The built-in 8x16 font, drawn by hand as text art. |
| `sdl.rs` | The only file that talks to SDL2: window, events, clipboard. |
| `script.rs` | Script mode: parses commands and feeds them in as events. |
| `png.rs` | Writes the canvas as a PNG. |
| `main.rs` | Command line, the interactive loop and the script loop. |

Input flows one way: SDL event (or script command) -> `Event` -> `App::handle`
-> `Editor` command of the active tab -> `Document::replace` -> `Rope`.
(Replacing every hit of a search is the one edit that does not change a
stretch of the text but puts a new text in its place: `Document::set_text`.)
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
(`Rope::common_ends`). The find bar's search keeps such a copy for the
same purpose (see Find).

A text can also be put together from stretches of another and new pieces
between them (`Builder`), which is how every hit of a search is replaced
at once. A stretch that covers a whole piece, or a whole branch of the
tree, goes into the new text as that node, shared with the old text and
not looked into, so only the pieces around a change are made new. One
change in 30 MB makes a handful of nodes; 480,000 changes make every piece
new, in one pass. The new tree may have a few branches with a single
child where a shared branch follows a new piece; nothing depends on
branches being full.

Two texts are joined end to end without reading or copying either
(`Rope::append`): the tree of the second is hung on at the right edge of
the first, at the level where it fits, and a branch that gets too full on
the way up is split. A text of a few bytes is put into the last piece
instead, so that many small ones leave no tree of crumbs. A file that is
read a megabyte at a time grows this way (see Files), and since a copy of a
rope shares everything with it, handing over the whole text after every
megabyte costs a handful of nodes.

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
applied last to first. All text changes go through `Document::replace`,
and every command that makes one goes through `Editor::record`, which notes
it for undo.

**Several cursors.** A click with Ctrl held adds a cursor to those that
are there (`Editor::select_beside`; see Mouse and clipboard), Ctrl+D
adds the next place with what is selected, Ctrl+Alt+Down and Up add
a cursor on the next line, Alt+Down and Up move the lines the
cursors are on, and Ctrl+Shift+D copies them (all below). Nothing else had to change for
them: typing, Backspace, Delete, Enter, the moves, the typing
help and undo were written for the list, and the window already drew
every cursor and counted them in the status line.

One of the selections is the one the view follows: the one that was
placed last (`Editor::cursor`, kept as an index into the list). It is
where the status line says the cursor is, where the find bar looks from,
and what the session keeps. Following the first in the text instead would
take the view away from a cursor that was just put somewhere further
down, at the click or at the first key after it. The index stays right
without being looked after as long as a command gives every selection a
new place in order, which is what commands do; where selections are
sorted and merged it is followed through that, and where the edits of two
cursors run into each other and become one, through that. A selection
that became part of another passes it on to what the two have become. An
undo step keeps it with the selections, before and after.

No two selections share a place. Cursors that come to the same place
become one, and so do selections that overlap or that only touch, the
end of one being the start of the next: two side by side would be drawn
as one block and still take what is typed twice. A cursor at either end
of a selection becomes part of it for the same reason. What they become
runs forwards if all of them did, with its cursor at its end, and
otherwise has its cursor at its start. Of two cursors in one place the
one that was there first stays as it is, with the column it is keeping
for Up and Down.

Esc leaves one cursor of several, the one the view follows, with what it
has selected; pressed again it drops that selection, as it always did. A
click without Ctrl leaves one too, as does everything that selects one
place: Ctrl+A, a Shift+click, a hit of the find bar, go to line.

**Ctrl+D** (`Editor::select_next`). With something selected, the next
place where that text is gets a selection too, made the same way round,
and becomes the one the view follows; a place out of view is brought to
the middle of it, as a hit of the find bar is. What is looked for is the
text of the selection that was put last, letter for letter, capitals
included. The search starts one byte after the start of that selection,
goes to the end of the text, and then from the start of the text up to
the selection: so pressing it again and again goes down the text, round
its end, and stops when no place is left, which the status line says.

A place is not taken if it would share a character with a selection that
is there, or only touch one, since the two would become one (above). So
with `aa` selected at the start of `aaaa` nothing is added: `aa` is there
again one character on, across the selection, and two on, right beside
it. In `aaaaa` the `aa` at the end is taken, with one `a` left between.
The same holds for a bare cursor in the way. The status line tells the
two cases apart: "the text is nowhere else", or "elsewhere the text runs
into a selection".

With nothing selected, Ctrl+D selects the word at each cursor: the one
the cursor is in or before, or else the one it is after; a cursor at no
word stays as it is. From then on only places where the text stands as a
word of its own are taken, so that `count` begun this way is not found in
`recount` or `count_all`; text selected any other way, also a whole word
by a double click, is taken wherever it is. The editor does not keep a
mode for this that every other command would have to end. It remembers
the selections the last Ctrl+D left, with the number of the text, and
looks for whole words while those are still the selections there are.

The search is not the find bar's. That one keeps every hit of one
question up to date; this is a new question at every press, answered once
(`find::first_from`, which uses the same comparing of bytes), in one go on
the window's thread. Measured in 30 MB of code (`next_place_timing`, run
three times): 10 to 14 ms to a place 15 MB on, 22 to 28 ms to find that
there is none, 5 to 6 ms for 500 presses with the places a line apart and
5 to 7 ms for 500 in a megabyte of `a`, where every place lies across
its neighbours.

**Ctrl+Alt+Down and Ctrl+Alt+Up** (`Editor::add_cursors`). Every cursor
gets another on the line below it, or above it, in the same column, so
that a cursor pressed down four times is a column of five, and two
cursors that are apart each grow a column of their own. A selection gets
a bare cursor under its own.

The column is a column of the screen, the one Up and Down go by. On a
line that does not reach it the new cursor is at the end of that line,
at the start of an empty one, and keeps the column, as a cursor that Down
took there does; the cursor after it, on a line that is long enough, is
in the column again. That is kept in the cursor itself, in what
`Selection::goal` already was for Up and Down, so nothing else has to
remember where the column began; and as there, typing or a move sideways
makes the place a cursor is in its column.

No two cursors come to be in one place by it. Below the last line and
above the first there is no line, so a cursor there gets none, where the
Down key would go to the end of the text, onto the cursor's own line:
pressed again and again on the last line it adds nothing, and the status
line says so. A new cursor that comes to a place that has a cursor,
because the column was grown that way before or two cursors of a line
meet at the end of a shorter one, is one with it, and the one that was
there keeps its column. Without that last rule the second press of two
would lose the column on a short line and put a cursor too many on the
line after it. The view goes to the lowest of the new cursors, upwards
to the highest.

**Alt+Down and Alt+Up** (`Editor::move_lines`). The lines with a cursor
or any part of a selection on them go one line down, or up, and the line
they pass goes to their other side. The lines are the ones Tab and
Ctrl+/ work on: a selection that ends at the very start of a line does
not reach that line. Every cursor and selection goes with its line and
keeps its column, so what was selected is still selected and what is
typed next goes in where it would have.

A line is moved once, however many cursors are on it. Lines that follow
each other move as one block: cursors on two neighbouring lines do not
make those two change places, which would leave the text as it was at
every second press; both pass the next line together. Blocks with other
lines between them each pass one line and stay as far apart as they
were. Each block has its own line to pass, so no two edits meet.

When a block is at the first line going up, or at the last going down,
nothing moves at all, the other blocks neither, and the status line says
so. Moving the ones that can would bring them up against the one that
cannot, and from then on they would be one block: the lines between
would be gone from between them, and the opposite key would not put them
back. As it is, Alt+Up after Alt+Down gives the text that was there.
(One case is left where it does not: lines selected with the line break
after them, the last of them empty, that are moved to the very end of a
text. There is nothing after that empty line to select, so the selection
ends before it and the way back leaves it behind.)

The line breaks stay between the lines. A last line without a line break
that goes up leaves the text without one at its end, and a line that
goes down past it becomes the last line without one. The empty line
after a last line break is a line like any other and can be passed.

Only the passed line is taken out of the text and put in again on the
other side, whatever the size of the block: two edits of the rope for
each block, in one step of undo for each press. Measured in 30 MB
(`move_lines_timing`, run three times): 10 to 39 µs for one line and
for a block of all 30 MB alike, 6 to 8 ms for 1,000 lines that are
apart; in the window, with the picture drawn, 0.2 to 0.3 ms for either. The brackets
that can still be typed over are moved with their lines, so `(` typed,
the line moved and `)` typed is still one pair.

**Ctrl+Shift+D** (`Editor::duplicate_lines`). The lines with a cursor or
any part of a selection on them are there a second time, below
themselves, and every cursor and selection is in the copy, where it was
in the line: pressed again it makes another, and what is typed goes into
the newest. The lines are found as for Alt+Down, in the same blocks
(`Editor::line_blocks`), so a line is copied once however many cursors
are on it, cursors on two neighbouring lines give both lines under
both, not each under itself, and blocks that are apart each get their
copy under themselves. It is whole lines also when only part of one is
selected. A last line without a line break gets one between it and its
copy, and the text still ends without one.

The new text is put together from the old one with `rope::Builder`, as
replacing every hit is, each block going in twice: what goes in whole
is shared with the old text and not copied, so a block of 30 MB costs
no more time than a line, and the memory only of the few pieces at its
ends. Measured in 30 MB (`duplicate_lines_timing`, run three times): 16
to 42 µs for one line, 21 to 23 µs for a block of all 30 MB, 3 to 4 ms
for 1,000 lines that are apart; in the window, with the picture drawn,
0.2 to 0.3 ms. A first version that took the block out as a string and
put it in again needed 103 to 111 ms for the 30 MB. The brackets that
can still be typed over go with the cursors into the copy.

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

The view goes back with them. A step remembers the first line and the
first column shown before it and after it (`Step::before_scroll`,
`after_scroll`), and undo and redo scroll there (`Editor::return_view`)
before anything else is asked about the cursor. Only when the cursor is
not in view there, because the view had been moved away from it when the
step was made, is the cursor brought into view as after any other move.
(Before, undo only brought the cursor into view, by the smallest move from
wherever the view was. A step that had moved the view sideways left it
there: replace all with a longer word at zoom 2, where 20 columns fit,
moved it one column, and after Ctrl+Z every line was drawn without its
first character, which showed as a `}` gone from a line that had nothing
else.) A cursor that is in view is left where it is, also within four
columns of an edge, where a click may have put it: the view is what it
was, not what the keyboard would make of it.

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

Replacing every hit of a search (see Find) is one step, whatever the
number of hits: the step keeps the text from before, as every step does,
and the new text shares with it whatever no hit was in.

A step also keeps which stretches of the text it replaced, 24 bytes for
each, and in a split window both panes as they were before and after it.
Undo and redo do not need them for the text or for the cursors of the
pane they are pressed in; the other pane of a split window goes by them
(see Two panes).

The history holds 10,000 steps per tab; past that the oldest are forgotten.
Measured with every step in a different part of a 5 MB text, which is the
worst case: 7.9 KB a step, 79 MB for a full history, about 8 µs to make a
step and 3 µs to undo one; 0.1 KB of a step is the note of what it
replaced. Closing a tab drops its history.

## Mouse and clipboard

A click goes to the gap between characters nearest to the pixel, measured in
pixels along the line, so the two halves of a tab lead to its two sides
however wide it is. Past the end of a line it is the line end; below the last
line, the end of the text. Double and triple clicks take the word or line
under the pixel, and a drag begun that way grows by words or lines.

With Ctrl held, the click adds to what is selected instead of taking its
place: a cursor, or with a double click a word, with a triple click or on
a line number a line, and dragged a selection. The drag remembers the
selections that were there at the press and at every move puts them back
with the new one beside them, so the new one can grow up to a neighbour
or into it, be one with it meanwhile, and let go of it again when the
mouse comes back. A Ctrl+click on a place that has a cursor already, or inside
something selected, changes nothing but which one the view follows. With
Shift held as well it is a Shift+click.

A drag remembers places in the text: where it began, and with Ctrl the
other selections. If the text is edited while the button is down, by a
key, those are no longer places in it, so the first move of the mouse
after that ends the drag and selects nothing. (Before, it selected from
where the drag began in the old text, which could be past the end of the
new one, and the next key typed there ended the program.)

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

A press is no drag until the mouse has moved. The drag keeps which half
of which cell the button went down on (`Drag::Text::still`,
`App::half_cell`), and until the mouse is somewhere else neither a move
nor a tick does anything: within one half of a cell the mouse points at
the same gap and the same character, so nothing is lost by it. It
matters where the press itself moves the view or is outside the whole
lines and columns: on the right half of the last whole column, on the
part of a column between that and the minimap, and on the line cut off
at the bottom. (Before, a button held there for one tick, or let go a
pixel from where it went down, selected the next character, and one
more for every 50 ms it was held; on the cut-off line, a line each
tick. The next key typed took the place of what was selected. A click
in a script has no tick in it, so no script showed it.)

Copy and cut with nothing selected take the cursor's whole line with its line
break (the last line of the file gets one). The editor remembers that its
last copy was such a line; while the clipboard still holds that same text,
paste puts it in as a line above the cursor's line and leaves the cursor
where it was in its own line. Text that reached the
clipboard any other way, and any paste over a selection, goes in at the
cursor, which ends after it. An empty line is not copied, so it cannot wipe
the clipboard; cutting it still removes it.

With several cursors and nothing selected, the lines of all of them are
taken, each once however many cursors it has: two cursors in one line cut
that line and no other. The editor also remembers which of the lines
belonged to which cursor, as the lengths of the pieces of what it put on
the clipboard. Copied, every line is a piece. Cut, lines that follow one
another are one piece, because what is left of them is one cursor, where
they were. A paste of such lines at as many lines with a cursor as there
are pieces gives each its own piece, above it; so lines cut at several
cursors and pasted straight back are where they were, and lines copied at
several cursors are each there twice. At any other number of cursors all
the lines go in above each of them, as one line does.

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

Both questions say what to press first and name the file last: `Ctrl+W
again closes without saving, Ctrl+S saves app.ini`, `Ctrl+Q again quits
without saving b.txt, c.txt`. The status line cuts a note that is too long
at its end, and at zoom 2 the window as it opens has 60 cells for one. (The
question used to start with `Unsaved changes in app.ini:` and was 80
characters long: at zoom 2 it ended in `Ctrl+W again cl...`, which left the
user to guess, and the `n` that was guessed went into the file.) Now 49
characters come before the name, and a name that is too long loses its end.

A file is open in at most one tab. Two tabs on one file would each hold a
copy and the later save would wipe out the earlier one, so a file named
twice on the command line opens once and Save As refuses the name of a file
that is open in another tab. Paths are compared after resolving symlinks and
`..`, also for files that do not exist yet.

## Two panes

Ctrl+\ splits the window into two panes side by side, and Ctrl+\ again
makes it whole. Each pane shows the text of a tab: at first both the
one that was in front, one file seen twice, and from then on each the
one that was last picked in it. Each pane has its own row of tabs, its
own cursors and selections, its own scroll position both ways, its own
line numbers and scroll bars. The find bar, the results panel and the
status line below them belong to the window and run across both; the
quick opener hangs in the middle of both. Each pane has half the width
that the file tree leaves, with a line of one pixel between them, from
the top of the tabs down.

One pane has the keys. Its cursor line is picked out, in the text and
among the line numbers, and its cursors are the cursor's colour and
blink. The other pane's cursors are in the colour of the line numbers
and stand still, and its cursor line is not picked out, so a look
tells which pane a key will go to. F6 gives the other pane the keys.
So does a click in it, which is then a click like any other, on the
text, a line number or a scroll bar of that pane. The wheel moves the
pane the mouse is over and leaves the keys where they are.

**One editor, two views.** An `Editor` is a document with its cursors
and its scroll position, and every command, 4,000 lines of them, is
written for those. That stays as it is. The editor's own `sels`, `top`
and `left` are those of the pane that has the keys; those of the other
pane wait beside them in a `View` (`editor/pane.rs`), and
`Editor::flip` makes the two change places. No command knows of panes,
and the text, the undo history, the colouring and the find bar's hits,
which belong to the text and not to a view of it, are there once. Two
editors on one shared document would have had to share all of those,
and every command would have had to say which of two views it meant.

The window does the same. `App::layout` gives the parts of the pane
that has the keys where the one text area used to be, so that clicks,
drags, dragging past an edge and the places a script names go on as
they were written; the other pane is one more rectangle
(`Layout::beside`). To draw the other pane, or to turn the wheel over
it, the app lets the two change places, does what it does for the pane
that has the keys, and changes them back (`App::in_other_pane`): the
text of a pane is drawn by one piece of code (`draw_pane`), twice.

Which pane an editor's own cursors are those of is kept in the editor,
and `App::sync_view`, which runs before every event and every drawing
anyway, flips a tab that comes to the front with the other pane's view
in its hands. So every tab has its two views, each on its side,
whatever was done in other tabs meanwhile. A tab that was never in two
panes gets its second view when it is first needed, as a copy of the
first.

**A tab for each pane.** The tabs are one list, the open files, and
both rows show all of it; what a pane has of its own is which of them
it shows and how far its row is moved. `App::active` and
`App::tab_scroll` are those of the pane that has the keys, as they
were the window's, and those of the other pane wait in `App::aside`.
When the keys change panes, or the other pane is drawn, the two sets
change places (`swap_panes`), and everything written for "the active
tab" is then about that pane's: switching tabs, opening a file,
closing, saving, the tree's mark, the status line. So a tab switch
changes one pane because it never knew of two. A click in the other
pane's row gives that pane the keys first and is then a click on a
tab like any other.

Separate lists of tabs, one for each pane, would have let a file be
closed in one pane and stay open in the other. They would also have
needed a second list wherever tabs are counted, saved in the session
or named by a script, for something that was not asked for: with one
list, Ctrl+W closes the file, in both panes, and a pane that showed it
goes to the tab that takes its place.

A tab that both panes have shown has its two views, each on its side,
whatever was shown since: a pane that comes back to it finds its own
place. A tab that only one pane has shown has one view and no second
(`Editor::show_in`): it is where it was left, in whichever pane it is
shown next, and the second view is made, as a copy, when both panes
show it at once. Without that rule a file opened in the right pane
would have had a view for the left one that nobody ever saw, at its
first line, and making the window whole from the left would have gone
back to it.

**Split and whole.** The new pane is the right one, starts as the pane
it was split from, on the same tab, and gets the keys. Making the
window whole keeps the pane that has the keys and the tab it shows, in
every tab with two views the view of that side, and forgets the
others; split again, both panes start from what is there.

**The waiting view stays on its text.** Its cursors are places in the
text, and the text changes under them. Nothing changes the text without
saying what exactly it did, as a `Change` (`editor/pane.rs`): the
stretches that were replaced, each with where it was, how much went
and how much came (`Put`), or lines that changed places (`Swap`). The
waiting view goes by that. A place before a stretch stays, a place
after it moves by as much as the text grew. A cursor goes with the
character after it, so that a line break typed at the start of its
line takes it down with the line; what is selected does not grow by
what is typed at either end of it. A place inside a stretch that was
replaced has lost its text, and keeps its line and its column as far
as what took the stretch's place has them. The first line shown is
kept as the place where that line starts and moved in the same way, so
that lines put in above a pane change its line numbers and not what it
shows. Cursors that a change brings to one place become one at once.

The commands say what they do in their own terms. Typing, pasting and
deleting at several cursors is one change of as many stretches
(`Editor::change_all`). Tab, Shift+Tab and Ctrl+/ write their lines
anew in one piece and give the few bytes that came or went in each
(`change_by`), so a cursor in such a line stays with its character.
Replacing every hit puts a whole new text in place and gives every hit
as a stretch (`change_whole`); the search makes that list as it makes
the text. Ctrl+Shift+D gives each copy as put in above the line after
its block, so that the block stays the one it was, and under a last
line without a line break as put in after every place at the end of
that line (`Change::Under`). Alt+Up and Alt+Down give two stretches of
lines that changed places (`Editor::swap`): a place in either goes
with its line, and a selection that ends at the start of a line goes
with the line break before it.

An earlier version compared the text before and after wherever a whole
text was put in place (undo, redo, every hit replaced, copied lines)
and took what the two did not share as one stretch. Among lines that
are the same that is a guess: a line pasted above four equal lines and
taken back was, for the comparison, the last of them going, and a
cursor in that last one came to stand in the line after it. Nothing is
compared any more.

**Undo and redo** put a whole text back. Every step of undo keeps its
changes, in order (`Step::log`), and the waiting view is taken back
over them, last first and each the other way round (`Change::undone`),
or forth over them for redo. A run of typing is one change in the log,
not one for every letter (`pane::join`). The log costs 24 bytes for
every place a step changed, which for a step that replaced 480,000
hits in 30 MB is 11.5 MB beside the text the step keeps anyway.

That is exact for whatever a step left in the text. What it took away,
it took to one spot: the cursors that were in deleted lines all stand
where the lines were, and when undo brings the lines back, no change
says which of them was where. So a step also keeps both panes as it
found them and as it left them (`before_panes`, `after_panes`), and
undo asks of the waiting pane whether it is still as the step left it.
If it is, it is again as the step found it, with its cursors, its
selections and its scroll position, which is right whatever the step
did. If it was moved since, it goes by the changes. The cursors and
the scroll position are asked about apart, so that a pane that was
only scrolled since has its cursors back. Undo then notes how it found
the panes and how it leaves them, and redo does all of this the other
way round.

The history is the tab's, one for both panes. Ctrl+Z in either pane
takes back the last step, whichever pane made it; the cursors of the
pane it is pressed in go to where the step was, as they always did.
Going to the other pane ends a run of typing.

**What belongs to the text shows in both.** The colours and the marks
of the find bar are drawn in both panes when both show the file;
Enter and F3 step in the pane that has the keys, and the status line
gives the place of its cursor. The bracket at the cursor is picked out
there only. The find bar searches one file, that of the pane with the
keys: going to a pane that shows another file is a tab switch to the
search, which forgets the hits of the file it leaves and starts on the
other from its top. The colours of both files are read ahead at every
tick.

**Measured**, release build, `demo/split.sh` run five times: in a
30 MB Rust file in a window of 1000x700, one pane at line 10 and the
other at the last of 1.2 million lines, a line typed a key at a time
into each. A frame with both panes took 0.5 to 0.85 ms on average
and 0.8 to 1.7 ms at most, and read at most 3.8 KB of text; with one
pane a frame takes 0.3 to 0.5 ms (see Syntax colouring). The three
undos of that run are among its frames. In one more run on that file,
not part of the demo, every `total` was replaced with the other pane
at the end (480,000 hits, 74 ms from the key until the new text was in
place), that was undone and redone, and all of the text was deleted
and brought back: no key took longer than 2.6 ms to act on, and the
other pane was at its line after each.

**Limits.** One list of open files for both panes: a tab closed is
closed in both, and a tab cannot be dragged to the other row. Two
panes, side by side, each half as wide: no third, none above the
other, and the line between cannot be dragged. The split is not in the
session, which keeps the file and the place of the pane that had the
keys. The find bar searches the file of the pane with the keys only. A place of the waiting view inside text that
is replaced by other text (a selection typed over, a hit replaced) has
nothing left to stay on, and keeps its line and column in what came
instead. Text that was taken away and that undo brings back has the
waiting pane back in it only if the pane is still as the step left
it: a cursor that was put on that spot since stays outside what comes
back, before it if it is the end of a selection and after it if not.
A selection of the waiting pane that held the line break of a line
which Alt+Down then made the last line loses it, there being none.
Ctrl+Z still brings the cursor of the pane it is pressed in to the
step. The colours of the lower pane
need everything above it to be read: after a comment is opened in one
pane while the other shows the end of the 30 MB file, the next frame
reads 2 MB of that (11 ms; it read all of it, 100 to 131 ms) and draws
the lower pane with the colours of before, and the ticks read the rest,
as after a jump to the end with one pane (see Syntax colouring); and
again when it is closed or undone. While the find bar or the results panel has the keys, F6
is dropped like any key that is not theirs. Ctrl+\ is the key that
types `\` without Shift or AltGr; where the layout has no such key
there is no other way to split.

## Minimap

Down the right edge of every pane, between the text and its scroll bar,
the whole file is drawn small, with the part that is on screen marked
(`minimap.rs`). It shows all of the file at all times and never scrolls:
a file of any length is fitted into the height the pane has.

**How the lines fit (`Rows`).** A character is one pixel wide, and the
minimap shows the first 80 columns of every line, so it is 80 pixels
wide and one more for the line down its left edge; where that is more
than a fifth of the room a pane has for its text, it is that fifth, and
a pane with under 100 pixels of room has none. A line has two rows of
pixels for as long as all the lines fit that way, which is the text as
it is on screen made eight times smaller each way; one row while they
fit like that; and in a longer text lines share rows, as many to a row
as it takes for the last line to be at the bottom. Zoom makes the text
larger and leaves the minimap as it is.

**The picture (`Picture`).** How dark a pixel is says how much of the
character is in that part of its cell: the font keeps for every glyph
how many of its pixels are in its upper and in its lower eight rows
(`Font::halves`), and a pixel of the minimap is that count times a
factor, of the one half or of both. Glyphs are thin, so the factor is
more than their share, or the picture would be too pale to read. The
colour of a pixel is the colour the character has in the text. A row
that stands for several lines is made from at most four of them, evenly
apart, and each of its pixels is their mean, in darkness and, each by
its darkness, in colour: a row of pixels in a file of 30 MB stands for
some 1,800 lines, and reading them all for it would cost what reading
the file costs. Tabs go to the next tab stop, and a character the font
does not have is as dark as its box.

**The mark.** The rows of the lines on screen have a ground of their
own: the colour of a scroll bar's thumb, thinned to under half on the
background, and the colour of a held thumb while the mouse holds the
mark. There are no new names in the theme file for it. Where lines have
rows of their own, the mark is those rows. Where they share rows it is
as high as its share of the file but at least four pixels, and it is
placed like the thumb of a scroll bar: at the bottom when the view is at
the end of the file, whatever was added to its height.

**The mouse.** A press in the minimap away from the mark brings the
mark there by its middle, so a click on a part of the picture puts that
part in the middle of the screen. A press on the mark takes hold of it
where it is, and nothing moves before the mouse does. Either way the
mark then goes with the mouse while the button is held (`Drag::Map`),
also when the mouse leaves the minimap. The cursor stays where it is,
as with a scroll bar. In the other pane, the press gives that pane the
keys first, like any click there. The wheel over a minimap moves its
pane's text.

**What a line starts inside of.** The colours of a line depend on what
is open when it starts (see Syntax colouring), and the colouring knows
that for the lines in view and, a while after a file was opened or
edited, at a mark every 32 lines. The minimap wants it for lines
anywhere, at once. It does two things, by how many lines a row stands
for.

- Fewer than 32, which is every file of up to 32 lines for each row of
  pixels, some 21,000 lines in a window 700 high: every line is read,
  one after the other, and each hands on to the next what it leaves
  open, as the scanners are made to do. The marks are used only to
  start somewhere, and only those that are sure to be right
  (`Colouring::sure`: the ones no stale mark comes before). So such a
  picture is exact whatever the colouring has got to, and it owes the
  colouring nothing.
- 32 or more: the lines taken for a row are the lines at the first
  marks in it, whose states are noted, and nothing at all is read
  between a mark and a line. The states are taken as they are noted
  (`Colouring::noted`), without bringing them up to date. Where the
  colouring has not read yet there are no marks: one line of the row is
  taken as plain text. And a mark below an edit may still say what was
  true before it. Both are put right when the colouring has read to the
  end, which it does in the ticks after: it counts whenever a mark is
  set or changed (`Colouring::shifts`), and a picture that was made
  from marks with an older count is made again once nothing is left to
  read. So is one with a row made without knowing what its lines start
  inside of, as after a line too long to read.

That second kind is the one thing here that work in the background
draws: when a big file has been read to its end, its minimap is drawn
again, in colour. `App::has_work` also counts the colouring of the other
pane's file now, which the minimap there waits for.

**Made a part at a time.** A picture is kept for each pane and drawn by
copying it; moving through the file only moves the mark. When the text,
the colours, the theme or the size of the pane are no longer those it
was made from, it is made again, and that can mean reading every line
of a file of 20,000 lines, which is too much for the frame of a key. So
`Picture::work` takes a budget, counted in lines read. A frame reads
512 lines for the picture and shows the rows it has not come to as they
were; every `Tick` after it reads 4,096 more and has the window drawn
again; and `App::has_work` says so until the picture is whole, so that
the ticks come at once. The rows that are left show the file as it was
a moment ago, a line higher or lower. A picture that has nothing to
show meanwhile, of a tab the pane did not show before or in a theme
that was not in use, gets 8,192 lines with its frame: a file of up to
8,000 lines is there at once, a longer one a tick or two later.

Most keys leave the number of lines as it was, and for those the
picture is not made again but mended (`Picture::aim`): the rope tells
which lines differ from the text the picture was made from
(`Rope::common_ends`), the making starts at the row of the first of
them, and it stops at the first row past them, and past where the
colouring may set new marks, that starts inside of what it did when it
was last made. The picture keeps that for every row. From such a row
on, the lines are the same and start the same, so the rows are the
same. A letter typed is a row or two; a comment opened runs on to where
the comment ends. A change that is not done when the next one comes is
taken up into it: the making goes on from the higher of the two rows
and may stop only past both.

`App::render_whole` draws a frame with the pictures made to their end.
`screenshot` uses it, so that a picture taken by a script does not
depend on how many ticks there were.

**Measured**, in a release build on this machine, in a window of
1000x700 where the minimap is 654 rows high, on Rust files of 2,000,
10,000 and 30,000 lines and of 30 MB, each with the build from before
the minimap and with this one. The two differ by less than two runs of
one build do, so these are ranges over the four files. Typing a line a
key at a time, a frame takes 0.27 to 0.38 ms on average where it took
0.22 to 0.30 ms; copying the picture and laying the mark over it is 20
to 60 µs of that, and mending the picture after the letter about 10 µs.
Paging down takes 0.34 to 0.46 ms where it took 0.34 to 0.52 ms. Enter
thirty times, each of which moves every line below it, takes 0.31 to
0.46 ms a frame where it took 0.17 to 0.23 ms: each of those frames
reads its 512 lines for the picture, 13 KB, where a frame read under
3 KB before. In `demo/minimap.sh`, which does all of this and jumps
through the file, the frames after the first take 0.29 to 0.41 ms on
average and 1.3 ms at most, in the 10,000 lines and in the 30 MB alike
(five runs). The first frame of a file takes 1.6 to 3.3 ms where it
took 0.8 to 1.1 ms: for 700 lines it reads all 17 KB of them, for
10,000 lines the first 8,192, and of a file that is longer still a
line for each row, in the colour of plain text, since nothing of it
has been read.

**Limits.** There is no key and no setting to hide the minimap: every
pane with room for it has it, and the text has that much less. It does
not show the cursor, what is selected or the find bar's hits, and of a
line only the first 80 columns. Where lines share rows, a row shows at
most four of its lines and nothing of the others, and in a file with
32 or more lines to a row those are lines at marks, so a line that
stands out among its neighbours may not be in the picture at all. In
such a file the colours follow an edit that changes what lines start
inside of only when the colouring has read on to its end: at once in a
window, but in a script only after `hold` has let ticks pass. Of a line
longer than 4 KB only the start is read, and it is coloured as if it
were the whole line. While a window is being made taller or shorter, a
picture of more than 512 lines is whole only when the resizing pauses,
and is empty below what a frame has made. Zoom does not make the
minimap larger. The colours of the mark follow those of the scroll bar.
Only tried under Xvfb, by script and by test, never with a real mouse.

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
still means something when the file has changed. Of several cursors only
the one the view follows is kept.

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
text that is created on the first save. A folder, a device or pipe (but see
`-` under Big files), a file
that cannot be read and a binary file (one holding a zero byte, or in UTF-16
a character of zero) are refused and the status line says why. A refused file gets no tab; if no
file is left, the editor starts with an empty unnamed text. Nothing typed
afterwards can land on the file that was refused, because a text without a
name can only be saved by typing one.

A file that is valid UTF-8 is edited as such (a byte order mark is remembered
and written back). Other text is read as Latin-1, one character per byte,
which cannot lose data. A file opened and saved without edits is
byte-for-byte unchanged.

A file that starts with the byte order mark of UTF-16, FF FE or FE FF, is
read as UTF-16 in that byte order and saved the same way: the mark first,
then two bytes for a character, or four, in the order the file had. The
status line says `UTF-16 LE` or `UTF-16 BE`. In memory it is text like any
other (the rope holds UTF-8 whatever the file holds), so its line ends are
found, kept and converted as in any file, and nothing typed or pasted is
beyond it. Reading makes nothing up. A file with the mark that ends in half
a character, or has half of a pair of two without the other, is refused
with the reason: shown with something put in for what could not be read, a
save would change it. A character of zero makes it a binary file, as a
zero byte does elsewhere. UTF-16 without the mark is not told from a
program and is refused as one, and UTF-32, whose mark starts as that of
UTF-16 does, is refused by name. All of that is `Document::read`, which
the tab and the search of the folder both go through.

**Big files.** A file of up to 8 MB is read at once, before its tab is
there. Of a bigger one only the first megabyte is: enough for the tab to
open with text in it, and for what is plainly no text to be refused as
before, without a tab. The rest is read beside the window, which is drawn
and takes keys meanwhile (`document/load.rs`). Before this a file of 30 MB
held the window up for 77 ms, and one of 390 MB would have for ten times
as long, with twice its size in memory on the way (82 MB for a file of
37 MB); now the tab is there after 2 ms whatever the size, and the text
is in memory once.

Two threads share the work. One reads, a megabyte at a time or as much as
there is, and blocks where a pipe has nothing. The other makes text of
what the first has read so far, all of it at once: a source that is
quicker than the making of text is taken in big parts, and what a slow one
has is shown as soon as it is there. After every part it hands the window
the whole document so far: the text, its line ends, its encoding. That is
cheap because the text is a rope: the megabyte that came is hung on at the
end (`Rope::append`) and a copy shares everything. The window looks every
15 ms (`App::loads_take`, with a `Tick`), takes the last of what was
handed over and puts it in the place of what it had. To the colouring, the
find bar and the minimap that is an edit at the end of the text like any
other, and they follow it by themselves, as they follow typing.

Bytes become a document in one place, `Intake`, for small files too, which
go through it in one part. The first four bytes say whether it is UTF-16
(or UTF-32, refused) or starts with the mark of UTF-8. UTF-8 is checked a
part at a time, and a character that a part ends in the middle of waits
for the next; so does a CR at the end of a part, which is a line end if an
LF comes next and a character if not, and in UTF-16 half a character and
the first half of a pair. Line ends are counted as they come, and the
letters that say which kind each is (see below) are started, from the
count, at the first line end of the other kind. A file that turns out not
to be UTF-8, however far into it, is Latin-1 from its first byte. If all
before was plain ASCII, which is the same in both, nothing changes; if not,
what was taken for UTF-8 is read again as Latin-1 from the rope, and the
tab has another text from its start (`Grown::Changed`): the cursor and the
view stay on their line and column. A test puts 3,000 files made at random
(of every encoding, with line ends of one kind and of both, some cut off,
some with a zero byte or a wrong byte anywhere) through `Intake` in parts
of random sizes, down to a byte at a time: each must come out as the text,
the encoding and the line ends that a plain reading of all its bytes
gives, and be written back as the bytes it was, or be refused for the same
reason.

While a file is being read:

- The status line says so beside the name, `big.rs (reading, 37%)`, or
  for a pipe how many megabytes there are so far, and the count of lines
  grows. The line numbers get their room once, by how many lines the file
  will have if the rest is like the start (`Document::lines_expected`),
  not again with every digit more.
- The text can be scrolled, moved in, selected, copied and searched. It
  cannot be edited: every editing command goes through `Editor::record`,
  which does nothing then, and the status line says that the file is
  still being read. It cannot be saved either (`Document::save`): the
  start of a file written over the whole of it would be the end of the
  rest.
- A place that is asked for before the text has got there is kept
  (`Later`, with the editor): the cursor and the view of a session, a
  line by its number from the opener, a line with a hit from the search
  of the folder. The cursor goes there when the file has been read a
  view's worth past it, or to its end; a line that the file turns out
  not to have is said then. Any key, click or turn of the wheel in
  between drops it: the cursor is where the user puts it.
- A file that is no text after all (a zero byte far into it, UTF-16 that
  breaks off) or that cannot be read to its end loses its tab, and the
  status line says why, as it does for a file that is refused at once.
  Nothing is lost by that, since nothing could be typed into it.
- Closing the tab, or quitting, ends the two threads after the part they
  are at. The search of the folder reads such a file from the disk, not
  from the tab that has only its start.

`minicode -` reads what comes in on standard input in the same way, as a
text without a name (`git log | minicode -`). Nothing of it is waited
for, a pipe that pauses holds nothing up, and when it is all there the
text counts as unsaved, since it is in no file.

Measured in a release build on this machine. A Python file of 35 MB on
the disk (1.35 million lines, in the page cache): the tab is there after
2 ms, the first frame is on screen 20 to 40 ms after the program
started, nearly all of which is opening the window, and the file has
been read 55 to 82 ms after the start. The same file eleven times over
through a pipe, 390 MB and 14.85 million lines, which is on no disk: the
first frame after 20 to 35 ms, all of it read after 0.56 to 0.82 s; in
between, with keys pressed, frames took 7 to 13 ms at most, a key 0.4 ms
and a look for more of the file 5 to 8 ms. With all of it read, going to
the end, back by pages, to the start, by the wheel, by clicks in the
minimap and to line 9,999,999: frames 0.8 to 1.5 ms on average and 6 to
11 ms at most, keys 6.4 ms at most. The program had 425 MB of memory at its peak (465 MB
where every third line end was CR LF, which costs a byte a line). With
the pipe stopped after 100 MB for seven seconds, frames took 1.9 ms at
most. 390 MB with CR LF, with both kinds, in UTF-16, and in Latin-1 that
shows as such only after 300 MB were read the same way and have their
end where it belongs (`demo/big-file.sh`, twice, with the same three
pictures both times). Inside the tests, 300 MB from a source that makes
up lines: the first megabyte is text after 3.5 ms, all of it after
0.54 s, and a look for more takes under 1 ms
(`... --nocapture big_file_is_read`).

What that does not show: a file of several hundred megabytes on a real
disk. Nothing over 40 MB may be written here, so the big case was always
a pipe. For the window that makes no difference, since it only ever takes
what a thread hands it; the thread that reads does for a file what it does
for a pipe, and a disk that is slow or cold only makes it later, as the
pipe that stops does. How long a cold disk takes was not measured.

Limits. The text is still in memory whole, so a file larger than memory
cannot be opened. Saving is still done on the window's thread: 50 ms for
35 MB, and for several hundred megabytes as long as the disk takes, which
was not measured. A file cannot be edited until all of it is there. The
8 MB are fixed. While a file is read its last line may be half a line,
and Ctrl+End goes to the end so far. A file that turns out to be Latin-1
keeps the cursor's line and column but not a selection or further
cursors. A file that another program changes while it is read is read as
it is found. Text from a pipe is "untitled" like any text without a file,
and of two `-` only the first is read.

A line end is CR LF or LF, and in memory every one is a plain `\n`: the CRs
are taken off as the file is read and return on save. The cursor, the search
and every command therefore work on the same text whichever the file has, and
no CR is ever a character that the cursor can get behind. A CR that no LF
follows is no line end; it stays in the text as a character of its line. The
file's kind is the one that more than half of its line ends are, LF when
there are as many of each, and a line break that is typed or pasted is of
that kind.

A file with line ends of both kinds keeps each of them as it is, and the
status line says `CRLF (mixed)` or `LF (mixed)`. Which kind each line break
is stands beside the text (`LineEnds` in `document.rs`): a letter for every
line break, in a rope of their own, so that a line break added or taken out
among millions costs what the edit of the text costs, and the copy that undo
keeps with every text costs nothing. `Document::replace` keeps the letters in
step with the text. The line breaks in the stretch that goes are taken out
and those in what comes are put in as the file's kind; but a stretch that
has as many line breaks after the edit as before it (lines indented, made
comments, typed over) keeps the kind of each. A whole text put in place, as
when every hit is replaced or lines are copied, says which stretches of the
old text it replaced (`Document::set_text`), and each is treated the same
way. Undo and redo put the letters back with the text. So a line end that no
edit touched is written as it was read, and once the last odd one is gone
the file is of one kind again and says so. Lines that change places are
taken out and put in again, so their line ends become the file's kind. A
file of one kind has no letters and pays nothing; a mixed one pays a byte a
line, and for every edit that changes the number of lines the line it is in
has to be looked up. Measured with every other line end LF in 400,000 lines
(18 MB): replace all that joins all the lines, a save, undo and a save
again took 1.35 s from start to exit, against 0.53 s with CR LF throughout.

A click on the words `LF` or `CRLF` in the status line converts the file.
One with both kinds gets the kind most of it has throughout, and one of a
single kind gets the other, so either is at most two clicks away; the
status line says what the line ends are now, and the words have a grey
ground while the mouse is over them. Since the text in memory has no CRs,
converting touches none of it, whatever the size of the file: the document
forgets its letters and is told the new kind (`Document::set_line_ends`).
It still counts as an edit. The text gets a new number, so the tab is
marked as unsaved until the file is written, and it is a step of undo of
its own, which is why a step keeps the line ends beside the text. In a
text without a line break the click decides what the lines to come get.
There is no menu to pick from because there are no menus, and no question
is asked because nothing is written before the save and Ctrl+Z takes it
back. The words are where a click finds them only while they are drawn: a
click on a message that has their place, or with a file name being asked
for, is decided by the status line as it was before the click cleared it.
One exception makes a second click work without moving the mouse. The
first leaves the words shorter and further right (`CRLF (mixed)` becomes
`CRLF`), and in a narrow window what it says has their place; so where the
first click found them stays good for another click until the mouse leaves
that place, a key is pressed, or the window is scrolled or resized
(`App::ends_held`).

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
frame can be drawn, and it is done then, up to 2 MB of it
(`FRAME_BYTES`, about 7 ms): so what is on screen is right at once in
any file of a few megabytes, also in a window that opens scrolled into
the middle of a long comment. The rest is done when nothing else is going
on, 256 KB per `Tick`, with a look for input between two slices. This
also reads a newly opened file to its end, so that a later jump finds the
marks there. It changes nothing that is in view and causes no redraw, with
two exceptions. One is the minimap of a big file, which is drawn again in
colour when the file has been read to its end (see Minimap). The other is
a view that is further than 2 MB from where the reading has got to, as
after a jump to the end of a big file that was only just opened
(`Colouring::reach`). A frame does not wait for that, which took 1.4 s in
354 MB. Where the reading has never been, nothing is known: the lines are
drawn plain. Below an edit that changed what follows it, the marks still
say what was true before, and the lines are drawn by those, which is
nearly always right. Either way the view is owed its colours, the ticks
read on, and the one that gets there has the window drawn again
(`Colouring::take_reached`). The typing help and the bracket at the
cursor ask in the same way and get no answer for a line that is not
known, which they treat as text without a language until it is. A script
waits for the colours after every command, and `colours` and `screenshot`
show them as they are then.

Nobody reports edits to the colouring. Before each frame it compares the
text with the copy it kept from the frame before (see Text storage), and
from the start and the end the two share it knows which lines changed:
marks before them stay, marks among them go, marks after them move with
their lines. Typing, pasting, undo, redo and several cursors at once are
all the same to it, and whatever changes the text in future is covered
without knowing about colours.

**What it costs**, measured in a release build on this machine. Scanners
read about 300 MB of Rust a second. In a 30 MB file (1.2 million lines) in
a 1000x700 window that opens in the middle, the first frame takes 10 to
13 ms, of which nearly all is reading 2 MB of the 15 MB above the view;
the ticks after it read the other 13 MB in some fifty slices, with a
look for input between two, and then the view is drawn in colour (the
frame used to read all 15 MB itself, in 45 ms); after that
each key typed reads at most 4.1 KB and its frame takes 0.3 to 0.5 ms on
average and 1.3 ms at most (`demo/colours.sh`, run seven times on two
days; it was 2.4 KB before frames also looked for the partner of the
bracket at the cursor, with the same times). In 354 MB (16.6 million lines) the first view
in the middle takes 6 ms and is drawn plain, with its colours there
0.5 to 0.6 s later; a key and the view after it take 15 to 20 µs, and
Enter 0.15 ms, because the marks below it are renumbered; the rest of the
file is read in the background in 0.7 s, in slices of under 2 ms; the marks
take 8 MB. The most a single key can cost is a comment opened far up
followed at once by a jump to the end, before any background work: then
everything between is read again. The frame of the jump reads 2 MB of it
and is drawn with the colours of before the comment; the ticks read the
rest, which takes about 60 ms for the 15 MB below a comment opened in the
middle of the 30 MB file and 1.1 to 1.5 s for all of the 354 MB, and then it is
drawn again. Left alone for that long after the edit, the jump costs
nothing.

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
from a `Theme`: 50 colours, each with a name. There are two themes, a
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

The same file keeps the files box of find in the whole folder, on a
line of its own (`find-files *.rs, !tests/`), written when the folder is
searched with it (see Find in the whole folder). Either is written with
the other, so neither is lost when one changes.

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

## Find

Ctrl+F opens a bar between the text and the status line. What is typed
into it is looked for in the tab in front, without regard to case unless
"Match case" is on, only as a whole word if "Whole word" is on, and as a
pattern if "Regex" is on. Every place where it occurs is marked in the
text; the bar says which hit the cursor is at and how many there are
("3 of 17"), or "No results" in the warning colour. Ctrl+H opens the bar
with a second row: a box for what a hit is replaced with, and the
buttons "Replace" and "Replace all".

**What a hit is.** The text as typed, in one line (the bar holds one
line, so no hit runs over a line break). Hits do not lie across each
other: the first one in the text counts, then the first that starts
where that one ended or later, so `aa` is in `aaaa` twice. This is one
answer for the whole text, the same wherever a search starts and
whatever was edited since. Without "Match case", two letters are the
same if they have the same small letter and that is as long in UTF-8 as
the letter itself; a hit is therefore always as long as what was asked
for, and a list of hits is a list of starts. (It leaves out a handful of
letters: the Kelvin sign is not found as `k`.) "Whole word" asks at each
end of the hit: if what was asked for starts with a letter, a digit or
`_`, none of those may stand before the hit, and the same at its end.
So `.len` is found in `a.len` but not in `a.lens`, and `(` anywhere.

A hit of a pattern is what the pattern fits, of whatever length: it can
run over line breaks (`\{\n\s+`), and it can be empty (`^`, `$`, `\b`,
`x*`), which is a place in the text and nothing more. The same rule
holds: the first place where the pattern fits, then the first from where
that hit ended, and after an empty hit from one character on, so that it
is not found again. So the list of a pattern's hits has where each one
ends as well as where it starts. An empty hit is drawn as a thin line
before its character, thicker for the one the cursor is at, and a line
break inside a hit as one more marked cell at the end of its line.

**Going to a hit.** The hit the cursor is at is the hit that is selected:
there is no other record of it, so it cannot disagree with what the
user sees or does next. Typing into the bar selects the first hit from
where the selection starts, so the hit that is selected stays while it
still fits what is being typed. Enter and F3 select the first hit that
starts at or after the end of the selection, Shift+Enter and Shift+F3
the last that starts before its start, and both go round at the ends of
the text. With the cursor somewhere else, the bar says "17 results" and
the next Enter takes the hit after the cursor. (From an empty hit Enter
goes to the next one, not to the one the cursor is at.) A hit whose line
is in view leaves the view alone; any other is put in the middle of it
(`Editor::show`), and sideways the view moves as for any cursor and then
back as far as it takes to show where the hit starts.

**The bar and the keys.** The bar belongs to the window: it is the same
in every tab and keeps its text and its options when it is closed. While
it has the keys, typing, the arrow keys, Home, End, Backspace, Delete
and paste edit its text; Ctrl+A picks all of it out, as Ctrl+F does, and
what is typed then takes its place. Keys that work on the window (save,
tabs, theme, zoom, quit) do what they always do, and so do Ctrl+Z, Ctrl+Y
and Ctrl+Shift+Z, so that what was replaced from the bar is taken back
from the bar; every other key is dropped rather than passed to a text
the user is not looking at. A click
in the text gives the keys to the text and leaves the bar open: the hits
stay marked and counted while the text is edited, and F3 steps through
them from there. A click in the bar, or Ctrl+F, gives the keys back.
Ctrl+F with something selected within one line asks for that, unless it
is the hit that was just gone to; with "Regex" on it is written as the
pattern that finds just that text, a `\` before every sign that would
stand for something else. Alt+C, Alt+W and Alt+R switch the three
options wherever the keys are, and so does a click on them. Esc closes
the bar from either place, so with the bar open the first Esc no longer
drops a selection; the second does.

With the second row, Tab and Shift+Tab go from one box to the other,
with all of its text picked out, and a click goes into either. The row
comes with Ctrl+H or a click on the arrow at the left of the bar, and
goes with another click on the arrow or with Esc, which closes all of
the bar; the next Ctrl+F opens one row, and what was in the box for
replacing is kept. In a bar too narrow for them the options and buttons
have short names (`Aa`, `Word`, `.*`, `One`, `All`), and in one narrower
still the names of the boxes and the arrow are left out.

**Searching (`find.rs`).** Each tab has a `Search`, as it has its
colouring: the hits of one question in one text, as a sorted list of
where each starts. The search reads the text in stretches of 64 KB,
copied out of the rope with the few bytes either side that a hit across
the join and a whole-word check need. In a stretch it looks for one byte
of what was asked for, the one that is rarest in ordinary text (or that
byte and its capital), 32 bytes at a time in a loop the compiler turns
into wide comparisons, and compares the rest only where that byte is.

A key never waits for a long text. The key that changes the question
searches the first 256 KB before it returns, which is all of a file of
ordinary size, so there the hits are complete in the frame that follows.
The rest is searched in slices at each `Tick`, like the colouring: a
megabyte at a time, less where hits are dense (a hit costs about what 16
bytes cost to pass over), with a look for input between two slices. The
jump to a hit waits until the search has got far enough to know which
one it is, and is dropped if the user moves the cursor first. The lines
in view do not wait: where the search has not arrived yet, they are
searched on the spot for every frame, so the marks are right at once
however long the text above them is. While it is going on the count is
shown with a `+`, redrawn ten times a second.

Only the tab in front is searched. Changing tab drops the hits of the
tab that is left and starts on the other one from its top; closing the
bar drops them all.

**Patterns (`regex.rs`).** What can be written is listed at the top of
the file: characters and signs as themselves (`\.`), `.`, sets (`[a-z_]`,
`[^"]`, `\d`, `\w`, `\s` and their opposites), groups with and without a
number, `|`, the repeats `*`, `+`, `?`, `{3}`, `{2,}` and `{2,5}`, each of
them lazy with a `?` after it, `^` and `$` for the start and the end of a
line, and `\b` and `\B`. A `{` that does not start a count is a `{`.
Which hit is found is what Perl and JavaScript find: the first place the
pattern fits, and there the first way it fits, alternatives from the
left and repeats greedy unless lazy. "Match case" off makes letters the
same as it does for text, in sets as well; "Whole word" asks that no
word goes on across either end of the hit.

The pattern is read into a tree, by hand, and the tree is turned into a
short program: take this character, take one of this set, go on here and
if that leads nowhere there, note where a group starts, and so on;
`a{2,5}` is `a` written out twice and three more times that may be left
out. A machine runs the program over the text. It does not try one way
of matching after the other, going back in the text after each that
fails, which is what takes for ever on `(a+)+b` over a long line of `a`
with no `b`: there are more ways to cut the line into runs of `a` than
can ever be tried. It goes through the text once, a character at a time,
and at each place holds the instructions that any way of matching has
reached there, each of them once, in the order in which the one-by-one
engine would have tried them. Two ways that reach the same instruction
at the same place can only go on alike, so the second is dropped. That
list can never be longer than the program, whatever the text, so the
work is at most the length of the text times the length of the pattern:
`(a+)+b`, `(a|aa)+b` and `(a*)*b` over one line of 5 MB of `a` take a
third to half a second each. A way that
starts at a later place joins the end of the list, a hit is the first in
the list to reach the end of the program, and everything behind it in
the list is dropped. What would need going back in the text cannot be
written: `\1` and lookahead are refused. A repeat that has gone round
once without taking any text does not go round again, which is the one
place where the hits can differ from Perl's (`(|a)*` takes `aa`).

Places where no hit can start are not gone through by the machine. From
the program it is worked out which bytes a hit can start with; if every
hit starts with the same characters (`fn \w+`), the rarest byte among
those is looked for as it is for text; and a pattern that can only fit
at the start of a line (`^\s*//`) is tried only there. The machine can
stop after any character and go on later, and what it has done is
counted in the bytes a plain search would do in the same time (a
character gone over, an instruction held there, a hit), so a slice of it
takes as long as a slice of a plain search. Only the search needs no
groups, and carries none: a way of matching is an instruction and the
place where it started. What the groups of a hit took is found when the
hit is replaced, by running the program over that hit alone with every
way carrying its groups.

A pattern that cannot be read finds nothing and changes nothing. What is
wrong with it stands where the count would, in the warning colour, in at
most 18 characters, which is the room the count has: `( is not closed`,
`* repeats nothing`, `{ } is backwards`, `\1 not supported`. In a bar so
narrow that the count has less room, the status line says it too. A
program of more than 10,000 instructions is refused (`Pattern too long`),
as are groups more than 100 deep, so that no pattern makes the machine,
or the reading of it, run away.

**Replacing.** Enter in the box for replacing, or a click on "Replace",
replaces the hit the cursor is at with what is in the box and goes to
the next one; with the cursor at no hit it only goes to the next, so
that nothing is replaced unseen. It is an edit like any other and a step
of undo of its own. With "Regex" on, `$1` to `$99` in the box stand for
what the groups took, `$0` and `$&` for the whole hit, `$$` for a `$`,
`\n` for a line break and `\t` for a tab; without it the box is text as
it stands.

Ctrl+Alt+Enter, or a click on "Replace all", replaces every hit. It
waits for the search to be through the text, then puts the new text
together from the stretches between the hits and what replaces each
(`Builder`, see Text storage), a slice at each `Tick` like the search,
and when the new text is whole it takes the place of the old one in one
edit: one step of undo, with the cursor where it was in the text, or at
the end of what replaced the hit it was in. Until then nothing has
changed, and any key or click stops it ("Replace all was stopped");
while it goes on the bar says how far it is. For a file of ordinary size
all of this happens before the key returns. The search then follows the
new text as it follows any edit.

**Following edits.** Nobody reports edits to the search. Like the
colouring it compares the text with the copy it searched and learns
what changed from the ends the two share. An edit can change a hit only
within reach of it: the length of what was asked for, and one character
more for whole words. For a pattern there is no such length, so the
machine notes the furthest it ever had to read on from where a hit
starts, or from where one did not, to know; for `\w+\(` that is the
longest word in the text, for `a.*b` the longest line with an `a`. Hits
before that are kept; hits after it are kept
and moved by as much as the text grew; the stretch between is searched
again. Because a hit starts no earlier than the one before it ended, a
new hit can push the one after it out of its place, and that one the
next, as when a `-` is typed into a line of dashes that is searched for
`--`. So the search goes on from the edit until a hit of before turns
up again, from which on all of them stand; where nothing lies across
anything, that is the first hit after the edit. A change of more than
64 KB, such as a big paste or an undo of one, and any edit made while
the search is still going on, is not searched on the spot: the hits
from the edit on are given up and found again in slices. So are a
pattern's hits when its reach is more than that, or when searching the
stretch again takes more than a few times what a plain search of 64 KB
does.

**What it costs**, measured in a release build on this machine.
`demo/find.sh`, run four times, in a 30 MB file of 1.2 million lines,
every key its own command: a key in the bar took 0.3 ms on average and
1.0 ms at most, the frame after it 0.5 ms and 1.1 ms; a search of the
whole file took about 50 ms on average, in slices of at most 3.5 ms, and
the longest of the 30 searches 85 to 101 ms from its key (`t` and `to`,
with 2.2 million places to compare). In a real window, with keys sent
by `xdotool`, in two runs, the longest search took 91 and 93 ms
and the longest slice 2.6 and 2.7 ms, the count was final before the
next key 300 ms later, and left idle with the bar open the program
used at most 1/100 s of processor time in 2 s. The search alone
(`find_timing`, 29 MB, 1 MB slices, run five times): 13 to 75 ms for
the whole text, which is 400 to 2,300 MB a second, slowest for a word
that is there 560,000 times and a letter as a whole word; 0.23 to
0.27 s for a single blank, which is there 8 million times. An edit
with the bar open costs 3 to 6 µs when there are few hits, 30 to 120 µs
with 280,000 to 560,000 (the ones after the edit are moved), and 2 to
2.6 ms with 8 million. In 352 MB, run once, a search took 0.23 to
0.85 s, in slices of at most 3.5 ms.

Patterns and replacing, in the same build. `demo/replace.sh`, run three
times, in the same 30 MB file: a frame took 0.35 ms on average and 0.6
to 0.9 ms at most, and a key in the bar 0.2 to 0.3 ms (a pattern of 30
characters typed by one command of the script, 5 to 7 ms). Replacing
every hit, from the key to the new text in place, each run twice: 104
to 125 ms for a word that is there 480,000 times, 176 to 201 ms for a
pattern with two groups that is there 120,000 times and has them put
into what replaces it, 166 to 206 ms for `^` (1.2 million empty hits),
0.45 to 0.6 s for a single blank (7.3 million), 3 ms for 119 hits, and
for a single hit it is done before the key returns, which then takes
under 2 ms. The slowest slice of a run took 3.8 to 6.1 ms. Ctrl+Z after
any of them
is one step and takes as long as any other. In memory, with the 30 MB
file at 46 MB: 92 MB after every `total` was replaced with `sum`, since
every piece of the text is new and the old ones are kept for undo, and
no more than before after a replace all of one hit. A search for a
pattern, all of the file
(`find_timing` again, 29 MB): 55 to 90 ms where every hit starts alike
or few places can start one (`sum_\d+`, `fn (\w+)\(`, `[A-Z]\w+`), as
for `^` with its 1.4 million hits; 0.2 s for `\d+` (1.1 million hits),
0.5 s for `\s+$`, 0.8 s for `\w+` (4.3 million) and 1.3 s for
`.*total.*`, which is 22 to 38 MB a second where the machine has to go
over every character. In the app the longest search took 1.2 to 1.4 s.
An edit with a pattern's
hits on show costs 40 to 60 µs with 140,000 hits and 4.5 ms with 4.3
million. Over one line of 5 MB of `a`, the longest of the searches for
`(a+)+b`, `(a|aa)+b`, `(a*)*b`, `(x+x+)+y|a+b` and `^(a+)+$` took 0.33
to 0.56 s in eight runs, in slices of 5 to 9.5 ms at most; `(a+)+b`
over 20 MB of `a` took 0.94 s. In a real window, with keys from
`xdotool`: 480,000 hits replaced 70 and 76 ms after the key in two
runs, the slowest slice 3.6 to 5.2 ms in four, and 0 to 1 hundredths of
a second of processor time in 2 s of idling with the bar open.

**Limits.** A hit takes 8 bytes, and a hit of a pattern 16, so the 8
million blanks take 64 MB while they are asked for. At most 10 million
hits are kept (`MOST_HITS`): past that the search stops, the count ends
in `+`, and Enter goes round among those it has; the marks in view are
still all there, and replace all replaces those it has and says that
there may be more. A pattern has no `\1`, no lookahead, no names for
groups, no `(?i)`; `\d` is the ten digits of ASCII. The time a pattern
takes is bounded for one pass over the text, not for the hits: after
each hit the search starts again where it ended, so a pattern that
finds a short hit and on its way reads far ahead for a longer one that
is not there (`a+b|a` over megabytes of `a`) reads that far again for
every hit. On lines of ordinary length that is nothing; on one line of
megabytes it does not come to an end in any useful time, though in
slices that leave the window answering, until the question is changed.
While a pattern's search has not got to
the lines in view, the hits marked there are those that start in view
and end within what a plain search of 16 KB costs for each line; a
longer one shows when the search arrives. What the groups of one hit
took is found in one go however long the hit is, which for a hit of
megabytes is a pause. After every hit was replaced in a long file, the
colours of the lines in view have to be found again from the first hit
on, as after any edit far above them (see Syntax colouring), which the
frame leaves to the ticks beyond its 2 MB: with the end of the 30 MB
file in view, the frame after a replace all, and the one after its
undo, takes 6 ms (it took 64 to 92 ms). Replace works on the whole text of the
tab in front:
not within a selection, and not across tabs or files. The case of what
is replaced is not kept (`Total` becomes `sum`). There is no replace
with a hit shown beforehand as it would become. The bar's text cannot
be selected in part, has no undo of its own and no memory of earlier
questions. Nothing shows in the scroll
bar where the hits are, and going round the end of the text is not
announced. The hits of a tab are not kept while another tab is in
front, and the bar is not part of the session. A file that is one line
of many megabytes is searched as fast as any other, but while the
search is still going on, the part of that line in view is searched
again for every frame.

## Find in the whole folder

Ctrl+Shift+F opens a panel above the status line, below the find bar if
that is open too. Its top row is the find bar's: a box for what is looked
for, the same three options with the same keys (Alt+C, Alt+W, Alt+R), and
a cross. Its second row says which files: a box for a filter ("Files",
as in `*.rs, !tests/`) and the option "Ignored files" (Alt+I). Enter in
either box searches the files under the folder of the file tree, whether
the tree is on show or not. Below the boxes, one line sums up
(`42 results in 7 of 12 files; left out: 2 binary, 1 unreadable,
1 folder and 30 files outside the filter, .git, 1 cache folder`), and
under it is the list: a row for
each file that has hits, with its path below the folder and how many,
and under that a row for each of its lines that has one, with the line's
number and its text, the hits marked. Enter or a click on a line opens
the file, in the tab that has it or in a new one, with the hit selected
and in view.

**Not as it is typed.** The find bar searches at every key, because the
text is in memory and the lines in view can be searched on the spot. A
folder is read from the disk, and what is typed half way would start
reading all of it for nothing; so the panel waits for Enter. Until then
it says "Enter searches" beside the box, and the list stays what it was,
with what it is the result of written before the sums once the box says
something else (`For "count": 42 results ...`, and with a filter
`For "count" in *.rs: ...`). The files box is part of what is asked:
typing in it makes the list out of date in the same way. A click on an
option, or its key, makes the list again at once if the list was up to
date; "Ignored files" is such an option. A pattern that cannot be read
says why beside the box as it is typed, like in the find bar; Enter then
searches nothing.

**A thread does the searching** (`folder.rs`, `Hunt`). Everything else
in minicode that takes long is done in slices on the one thread there
is. That is not enough here: reading a folder or opening a file can
take as long as the disk likes, and cannot be cut into slices. So the
search runs on a thread of its own, which owns nothing of the window's
and shares nothing with it: it is given the folder, the question and
the texts of the open tabs, and sends back messages, a file with its
lines at a time, through a channel. The window looks into the channel
at every `Tick`, and while a search is going on it wakes for a `Tick`
at least every 25 ms; it never waits for the thread. Stopping (a new
search, Esc, the cross) is dropping the `Hunt`: a flag tells the thread
to stop, which it looks at between files, between megabytes read of a
file and between megabyte slices of a search, and nobody waits for it
to end. The channel holds at most 1,024 messages; when the window does
not take them the thread waits, so what is found never piles up
unbounded. A thread that dies without saying it was done is reported
("the search broke off") instead of leaving the panel searching for
ever.

**Which files.** Those that the quick opener offers (see Quick open and
go to line): the folder is gone through by the same walk
(`files::Walk`), in the order of the file tree, in each folder its
folders first, each with all that is in it, then its files, each group
by name without regard to case. So `.git` is not gone into, nor what a
`.gitignore` or the repository's `info/exclude` names, nor a folder that
says it is a cache, as cargo's `target` does; the line that sums up says
so (`left out: .git, 1 cache folder, 1 ignored folder, 3 ignored
files`). That there is one walk and not two that agree is the point: the
test that lists a folder for the opener and searches it, and compares
the two, cannot fail by one of them learning a rule the other has not.
Names that start with a dot are not left out for that. With "Ignored
files" on, nothing is asked of git's files at all and everything below
the folder is gone through, as the file tree shows it; that is what the
search did before it knew about `.gitignore`. The option is off at
every start. A link is what it leads to, as in the tree. So that a link
back up the tree does not lead round and round, every folder is known by
the numbers the system has for it (device and inode), and one that has
been gone through is not gone through again. A file reached by two names
is listed under both.

**The files box** (`filter.rs`) names, of the files that are gone
through, the ones that are read. It holds rules with commas between
them, each written as a line of a `.gitignore` and read by the same
code (`ignore.rs`): `*.rs` is a name at any depth, `src/app` or `/src` a
path from the folder that is searched, `tests/` folders only, and `*`,
`?`, `[a-z]` and `**` stand for what they stand for there. A rule that
starts with `!` names what is left out; the others name what is looked
in, and with none of those every file is. A folder that is named stands
for all that is in it. What is left out stays out, whatever else names
it and wherever in the box it stands: unlike a `.gitignore`, where the
last line wins, the order of the box means nothing, since a box that
reads differently backwards is one more thing to get wrong. Capitals
are not small letters, as in git. A folder that is left out is not gone
into, and a file that is not named is not opened, so a filter makes the
search shorter by what it leaves out; the walk itself still goes
through every folder that might hold a file that is named, because
`*.rs` may be anywhere. The line that sums up says how much the filter
kept out (`10 folders and 2,004 files outside the filter`), before what
git ignores, since there is not always room for all of it. Where the
filter names no file at all, that line is the answer: `no results in
0 files; left out: 8 files outside the filter`.

**A filter that cannot be read.** A `.gitignore` is read however it is
written; a bracket that is never closed is a bracket there. What a
person has just typed is read strictly instead (`Rule::strict`), and a
box with one rule that cannot mean what was meant is not used at all:
the reason stands beside the box in the warning colour as it is typed
(`"src/[a-m": [ is not closed`), and Enter searches nothing and says so
in the status line, where there is room for all of it ("The files box
cannot be used: ..."). What is refused: a set of letters that is not
closed or runs backwards (`[9-0]`), a backslash with nothing after it, a
`!` or a `/` with no name, `.` and `..` as names (the filter is laid on
paths below the folder), and the braces of other programs,
`*.{rs,md}`, which the comma would have cut in two: the message says
how to write it (`name each, as in "*.rs, *.md"`). A comma or a brace
that belongs to a name has a backslash before it.

**Remembered.** The files box is kept in the settings (see Themes), as
`find-files *.rs, !tests/`, at the moment a search is started with it,
and is in the box again at the next start. What was typed but never
searched with is not kept, so a filter that cannot be read is never
written; one that is found there anyway (the file was edited) is shown
as it is, with what is wrong with it. An empty box takes the line out of
the file. If the settings cannot be written, the search is made and the
status line says that the box will not be remembered.

**What is left out**, and counted in the line that sums up: a file
that is not text, which is the test a tab makes (a zero byte anywhere,
or the mark of UTF-16 before what is not), "binary"; a file that cannot
be read, or a link that leads
nowhere, "unreadable"; a file of more than 256 MB, "too big"; and a
folder that cannot be read, with whatever is in it. Pipes, sockets and
devices are passed over without a word: opening one can block for
ever. A file is read a megabyte at a time and let go of at the first
zero byte, so a program or a picture costs one read. Only a file that
starts with the mark of UTF-16, where every other byte may be zero, is
read to its end.

**The same hits, in the same places, as in a tab.** A file is turned
into text by the code that opens a tab (`Document::read`: UTF-8, UTF-16
or Latin-1, a byte order mark taken off, CR LF folded), and searched by
the find bar's `Search`, so the hits are the find bar's hits and a line
number or a place in the text means the same here as in the tab that
later shows the file. The thread uses one `Search` for all the files:
`Search::begin` gives it the next text without reading the pattern
again, and after every megabyte slice the hits of that slice are noted
and dropped (`Search::forget_hits`), so a file with millions of hits
takes no more memory than one with a few. A file that is open in a tab
is searched as it is in that tab, not as it is on the disk: what was
typed and not saved is found, and what was deleted is not. The tab's
text is handed to the thread as it is (a rope is a tree of shared
nodes, so the copy costs nothing and later edits do not change it).

**What is kept of a line.** Its number, where it starts, its first hit,
and up to 240 bytes of its text to show, with every hit that starts in
those. The blanks a line starts with are not shown. Of a line whose
first hit starts more than 40 bytes in, what is shown starts 20 bytes
before the hit, with `...` in front; so one line of megabytes is a row
like any other. Of one file at most 1,000 lines are listed, and a row
after them says so; its hits are still counted to the end, so the
file's row says 480,000 where there are that many. At 20,000 lines in
all the search stops, and the line that sums up says that there may be
more.

**Opening a line.** The file is opened as a click in the file tree
opens it. Then the line is looked at: if it starts where it did, what
was shown of it is still there, and the hit still ends between two
characters, the hit is selected and brought into view like a hit of the
find bar. If not, the text has changed since it was searched (it was
edited in its tab, or on the disk): the line with that number is gone
to, as near as there is one, and the status line says "notes.txt has
changed since it was searched". A file that has gone gets no tab; the
status line says why.

**Keys.** The keyboard belongs to the panel after Ctrl+Shift+F or a
click in it, and to one of its three parts: the box, the files box, or
the list. In either box, typing edits it as in the find bar, Enter
searches, and Down goes into the list. Tab goes round the three, the
box, the files box, the list, and Shift+Tab the other way; a list
without rows is passed over. In the list, Up, Down, Page Up, Page Down,
Home and End move the row that is picked out, Enter opens it, Left
folds a file's lines away and Right brings them back (Enter or a click
on the file's row does either), and Up from the first row, or typing,
goes back to the box. Enter and a click on a line give the keys to the
text, where the hit is selected: the file was asked for. F4 and Shift+F4
open the next line with a hit and the one before, round the ends of the
list, wherever the keys are, and leave them there. The wheel over the
panel moves the list, and a scroll bar is there when the rows do not
fit. Esc closes the panel when it has the keys; when the text has them,
Esc closes the find bar first, if that is open, and then the panel.
Closing stops a search that is going on. What was found is kept and
shown again by Ctrl+Shift+F. The find bar and the panel are separate:
each has its own text and options, and one of them has the keys.

**The panel** takes two fifths of the lines the text would have, at most
twelve rows of results, under its two rows of boxes, and has no size of
its own to drag. It uses the
colours of the file tree and the find bar, so a theme file needs nothing
new.

**Measured**, release build. The folder of `demo/find-in-folder.sh`: 13
files with 29.7 MB of text, of which one file has 29.7 MB, two binary
files, one unreadable file and one unreadable folder. From Enter until
the last line was in the list, in five runs: a word that is there
480,002 times, 105 to 150 ms; a pattern with two groups, 120,000 hits,
137 to 208 ms; `^`, 1.2 million hits, 120 to 165 ms; patterns that have
to go over every
character, `(\w+)\s*=\s*zebra\b` and `.*total.*`, 1.1 to 1.45 s. With
the big file open in a tab, so that it is not read from the disk, the
word took 67 to 77 ms. While those searches ran, the frames drawn took
0.7 to 1.1 ms at most, and six keys and clicks sent in during the
longest took
at most 53 µs each. A folder of 8,001 small files: 44 to 69 ms.

Which files, in six runs of `demo/find-files.sh`. The folder of 20,038
files that the quick opener is measured in, where `target` and `.git`
hold 55,000 more; a thousand of the files in the packages and a
thousand in `target` have a few lines in them, the others are empty,
and there are 6.2 MB of text in all, most of it in one file. A word
that a hundred sources have: 127 to 267 ms as the panel starts, with
20,038 files read; 460 to 629 ms with "Ignored files" on, which is all
75,046 and what every search of this folder took before; 101 to 162 ms
with `*.rs, !tests/` (12,034 files read); 42 to 47 ms with
`/packages/billing` or `*.md` (2,000 files read), which is about what
going through the folder takes without reading anything; a pattern in
the sources of two packages (2,400 files), 44 to 75 ms. This
repository, some 2,550 files of which 582 are in `target` (258 MB), 232
in `.git` and 1,346 in working copies that `info/exclude` names: 11 to
17 ms for the 114 files of text that git does not
ignore (the pictures in `screenshots/` are 243 binary files more),
against 66 to 97 ms with "Ignored files" on, when 700 files of text are
read and 1,843 binary ones are opened and let go of; 7 to 11 ms with
`*.rs`. The frames drawn while these searches ran took 0.7 to 1.6 ms at
the most.

In a real window, with keys from
`xdotool`, a folder of 20,002 files and 30.8 MB of text was searched for
the slow pattern in 1.3 s; 85 characters typed into the text meanwhile
all arrived, the window's own thread used 0.07 s of processor time, and
Esc during a second search ended its thread within 4 ms. At rest with
the panel open the program used a hundredth of a second in two. Memory:
15 MB before, 73 MB at the most while the 30 MB file was being searched
(the file as bytes and as text), and 10 to 16 MB afterwards; the memory
a thread has freed is given back to the system by hand (`malloc_trim`),
since the system's allocator would otherwise keep it for the next
thread. The second row of the panel was tried in a real window too:
Ctrl+Shift+F, a word and Return; Alt+I, where the picture showed
`.git/COMMIT_EDITMSG` and `build/report.txt` at the top of the list and
the option lit; Alt+I again, Tab, `*.rs, !tests/` typed a key every
20 ms and Return, after which the settings file had the line
`find-files *.rs, !tests/`; Ctrl+A and `*.{rs,md}`, which showed the
reason in red beside the box, and Return, which put it in the status
line and left the list and the settings file as they were; Shift+Tab, a
letter, Tab twice, Down and Return, which opened the line; and a second
start with the same settings file, where Ctrl+Shift+F showed the box
with `*.rs, !tests/` in it and the option off.

**Limits.** No replacing across files. What is ignored comes from git's
own files only, as for the quick opener: `core.excludesFile` is not
read, and there is no setting for more. The files box is one for all
folders, not one for each, and the option beside it is not remembered.
A filter of paths (`/packages/billing`) is not a short cut: the walk
goes through the whole folder and reads only what is named, which takes
42 to 47 ms where the folder has 20,000 files. The braces of other programs are
refused, not understood, and letters are told from capitals. A file
that is open in a tab and ignored is not searched. The list
is not kept up to date: it is what was found when Enter was pressed,
and a file that has changed since is opened at the line, not at the
hit. Only the first 1,000 lines of a file and 20,000 lines in all are
listed. A file is read whole, so one of 250 MB takes twice that while
it is searched, and one above 256 MB is not searched at all. A file
that is open in a tab is searched only if it is also below the folder,
and a tab without a file is not searched. A pattern that never comes to
an end on one long line (see Find) holds up the files after it until
the search is stopped. The panel cannot be resized, a line too long for
it is cut at its edge, as are the line that sums up and what stands
beside the files box, and of the panel only the files box is remembered
between runs. A hit is
marked only as far as its line goes. A line of a big file is opened
as any big file is, beside the window (see Files), and the hit is
gone to when the file has been read that far.

## Quick open and go to line

Ctrl+P hangs a box below the tab bar, over the text. A few letters of a
file's path typed into it list the files below the folder of the file
tree that have those letters, in that order, with anything between
them: `apprs` finds `src/app/results.rs`. The best match is first and
picked out; Up, Down, Page Up, Page Down, Ctrl+Home and Ctrl+End pick
another; Enter opens the one that is picked, in the tab that has it or
in a new one, and closes the opener. Each file is listed with its name
first and the folder it is in after it, and the letters that were typed
are picked out in both. With nothing typed, all the files are listed, in
the order of the tree.

After a colon comes the number of a line. `apprs:120` opens the file at
line 120; `:120` alone goes to that line of the text in front; and
Ctrl+G is the opener with the colon typed already, so "go to line" is
Ctrl+G, the number and Enter. Under the box one line says what Enter
will do or how many files there are (`2,743 of 20,038 files; left out:
.git, 1 cache folder, 1 ignored folder, 3 ignored files`), and that
line is where a number that will not do is answered, in the colour of
warnings: `There is no line 640: sample.rs has 108 lines` for one that
is past the end or 0, `"12th" is not a line number` for anything that
is not digits. Enter then does nothing and the opener stays open, so
the number can be put right. For a file and a line (`tally:400`), the
file is opened first, since only then is it known how long it is; if
it has no such line the opener stays open over it and says so.

**The files** (`files.rs`, `Listing`) are listed by a thread, for the
same reason that the folder is searched by one: reading a folder takes
as long as the disk likes. The thread goes through the folder as the
search does (folders first, then files, by name without regard to
capitals; a link is what it leads to; no folder twice) and hands the
files over a thousand at a time, or what it has after 30 ms. The window
looks into the channel at every `Tick`, and wakes for one every 5 ms
while a listing is going on. The folder is listed again every time the
opener is opened, so that the list is never older than that; meanwhile
the list from the last time is what is offered, and it is replaced in
one piece when the new one is complete, the row that was picked staying
picked if the user had moved it. The very first time there is no older
list, and the files are offered as they come in. A listing goes on to
its end when the opener is closed, for the next time. At most 500,000
files are listed; past that the line under the box says that there are
more.

**What is left out.** The opener does not offer every file: a build
folder has more files than the sources it was built from, with the same
names, and nobody opens them. The search of the folder leaves out the
same, by the same walk (`files::Walk`), unless it is told to take it in.
Left out are

- `.git`, with all that is in it;
- what git is told to ignore (`ignore.rs`). The rules are git's own: a
  line without a slash is a name at any depth, one with a slash a path
  below the folder its file is in, a slash at the end means folders
  only, `*`, `?` and `[a-z]` stand for letters but never for a slash,
  `**` for any number of folders, `!` takes back, and of all the lines
  that name a path the last counts. They are read from the `.gitignore`
  of every folder on the way down, a deeper one before one further up;
  and when the folder, or a folder above it, has a `.git`, also from the
  `.gitignore` files between that top of the repository and the folder,
  and last from the repository's `info/exclude`. A folder that is left
  out is not gone into, so nothing in it can be taken back, as in git;
- a folder that says it is a cache: one with a `CACHEDIR.TAG` that
  starts with the agreed line, which cargo writes into `target`. That
  keeps `target` out where no `.gitignore` names it;
- what is neither file nor folder, and folders that cannot be read.

The folder that was asked for is listed whatever it is: its own
`CACHEDIR.TAG` is not looked at, and a rule that names the folder
itself says nothing about what is in it. How much was left out is
counted (folders and files that were named, not what was in the
folders) and said under the box.

**Which files answer, and in which order** (`fuzzy.rs`). A path answers
if it has the letters, in order; capitals and small letters are the
same. A space separates words, each of which has to be in the path
somewhere, in any order (`billing invoice parser`). Among the paths
that answer, the one where the letters lie best comes first. Every way
of laying the letters on the path has a score: 16 for each letter;
more if the letter starts something (10 for the first letter of the
file's name, 8 for that of a folder's, 7 after `_`, `-`, `.` and the
like, 6 for a capital after a small letter or a digit after a letter),
which counts double for the first letter typed; at least 5 for a
letter right after the one before it; and for letters of the path that
are passed over between two that are found, 3 off for the first and 1
for each one after. A capital that was typed and found as a capital is
worth 1 more. The score of a path is that of the best way, which is
found by filling a table with a row for each letter typed and a column
for each letter of the path, each cell from the two cells up and to the
left that it can follow; the same table, read backwards, says where the
letters are, and those are the ones picked out in the list. Of two
paths with the same score the shorter comes first, and then the one the
tree has first. So `find` lists `src/find.rs` before
`demo/find/tale.txt` before `docs/a-fine-day.txt` before
`notes/unfinished.md`.

**Every key looks through all the files.** Nothing is kept from one key
to the next: the files are scored again and sorted. What makes that
quick enough is that most paths are let go of early. Each file has a
mask of the letters that are in its path, 42 bits worked out when it is
listed, and a path that lacks a letter that was typed costs one
comparison. Next, whether the letters are there in order is looked for
in the bytes of the path, without working anything else out. Only for
the paths that pass both is the table filled, and of each row only the
part between the first and the last place its letter can have.

**The line** is everything after the first colon, so a file with a
colon in its name cannot be asked for with it. What is typed after the
colon leaves the list as it is, and the file that is picked in it
picked. Lines count from 1, as
in the status line, and the last line is the one after the last line
end. Going to a line puts the cursor at its start with nothing selected
and shows it as a hit of the find bar is shown: where it is if it is in
view, in the middle of the view if it is not.

**Keys and the mouse.** While the opener is open, every key is its own:
the box is typed into like the other boxes (Left, Right, Home, End,
Backspace, Delete, Ctrl+A for all of it, Ctrl+V), and nothing reaches
the text or the window, not even Ctrl+W or Ctrl+Q. Ctrl+P in an open
opener picks out all of its text, and Ctrl+G puts a colon after what is
there. Esc closes it and gives the keys back to whatever had them: the
text, the find bar or the results panel, from all of which it can be
opened. Opening a file or going to a line gives the keys to the text.
A click on a file opens it, the wheel and a scroll bar move the list, a
click into the box puts the caret there. A click beside the opener
closes it and is then a click on what is there. The second click of a
double click on a file is swallowed, so that it does not select a word
in the text that has just appeared under the mouse.

**The box** is 76 cells wide at most, and narrower in a narrow window;
it is in the middle of the text and its line numbers, and does not move
anything: it is drawn last, over the text. It has as many rows as there
are files that answer, up to 12, and fewer where the window is low. A
row that is too long for it ends in three dots.

**Measured**, release build. The folder of `demo/quick-open.sh`: 20,038
files to open (34 files under the names of an editor's sources and
20,000 empty files in ten packages; the folder is made by
`demo/quick-open/big-folder.sh` from files of its own, so that neither
it nor the pictures taken in it change when this repository does),
40,001 files in `target`, 15,002 in `.git` and a second
`target` that no `.gitignore` names; 75,046 files in all, of which the
opener lists the 20,038. The thread alone lists 20,000 files beside
40,000 that are left out in 25 to 50 ms, the first thousand after 2 ms
(`listing_timing`). From Ctrl+P until the last file was in the list,
the runs of the script took 31 to 59 ms, with the window drawn after
every batch. Looking through the files and putting those that answer in
order took 0.8 to 1.2 ms a key on average over the 84 keys of the
script, and 4.4 to 8.7 ms at the most, for a first letter that nearly
every file has. The frames with the opener in them took about 1 ms. In
a real window, with keys from `xdotool` and a folder of 20,035 files:
the list was complete 24 to 30 ms after Ctrl+P (74 ms once, while 40
letters were being typed into it a millisecond apart); a key took
2.9 ms on average and 14 ms at the most, for `package`, seven letters
that all 20,000 paths begin with; Ctrl+P and `apprs` sent a millisecond
apart, before the first listing was over, then Down and Enter, opened
`src/app/results.rs`. At rest with the opener open the program used no
processor time that could be measured in two seconds, on one thread,
with 21 MB of memory.

**Limits.** The matching is redone from nothing at every key, on the
window's thread, in one go: fine for tens of thousands of files, slow
for hundreds of thousands (200,000 paths: 17 to 57 ms a key,
`opener_timing`). Rules for what to
leave out come from git's files only: there is no setting for it, the
user's own git excludes file (`core.excludesFile`) is not read, and the
named sets of letters (`[[:alpha:]]`) are not understood. A file that
is left out cannot be opened from the opener at all, nor can a file
that is open in a tab but is not below the folder. Nothing says which
of the files listed is open in a tab, and with nothing typed the files
come in the order of the tree, not the ones used last first. The line
number takes no column (`:120:8`). The line under the box is cut at
the edge of the box when much was left out. What was typed is forgotten
when the opener closes. A folder reached through two links is listed
under the first of them only; a file that a link leads to is listed
under both names. Ctrl+P and Ctrl+G with real keys were only tried
under Xvfb.

## Drawing

The whole window is redrawn into the canvas whenever something changed, and
only then; while idle the program sleeps until the next event or cursor blink.
A full redraw takes about 1 ms at 1600x1000 in a release build.

The font is one 8x16 bitmap per printable character of ASCII and of Latin-1
(U+00A1 to U+00FF: the accented letters of western European languages and
the signs among them), written in `glyphs.txt` as rows of `#` and `.` and
compiled in. Glyphs are 7 pixels wide with 1-pixel strokes; capitals sit on
rows 2-11, lower case on 5-11. Zoom draws each font pixel as an NxN block (1
to 4). Other characters show as a hollow box.

An accented small letter is the letter as it is, with the mark in rows 2 and
3 and row 4 free; a ring takes row 1 as well, a cedilla rows 12 to 14. A
capital has no room above it, so an accented capital is drawn a row
shorter, in rows 3 to 11, with the mark in rows 0 and 1 (the ring of Å in
rows 0 to 2, where the top of the letter was): every letter still stands on
the same line, and a line of capitals with accents does not touch the line
above it. The no-break space is drawn as a space and the soft
hyphen as a hyphen. These are the characters a Latin-1 file can hold, a byte
each, so such a file is shown as it reads; they are the same characters in
a UTF-8 file, in a file name and in the find bar. The bytes 80 to 9F are no
characters in Latin-1 and stay boxes.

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
pixel and clicked. `ctrl` after the place of a `click`, `doubleclick`,
`tripleclick` or `press` holds Ctrl for it, as `shift` holds Shift.
`type` sends one character at a time, as a keyboard does.
`status` prints the status line, `tabs` the tab bar, `tree` the file tree,
`text` the lines in view with the cursor and the selection marked, and
`colours` the lines in view with a letter under every coloured character
(`c` for comment, `s` for string and so on), `bracket` which bracket at
the cursor is picked out and where its partner is, `theme` which
theme is in use and where it comes from, and `find` the find bar: what
it asks for, which hit the cursor is at and how many there are (or what
is wrong with the pattern), its options, how many hits are marked in the
lines in view, what it replaces with, and where the keys go.
`find:case`, `find:word`, `find:regex`, `find:close`, `find:text` and
`find:more` (the arrow) are the parts of the bar, to click on, and in
its second row `find:replace`, `find:one` and `find:all`. `results`
prints the results panel of find in the whole folder: its box, what
stands beside it, its options and where the keys go, the files box with
what stands beside that and its option, the line that sums up, and the
rows in view, with `[` `]` around the hits and `->` before
the row that is picked out; `results:text`, `results:case`,
`results:word`, `results:regex` and `results:close` are its parts,
`results:files` and `results:ignored` those of its second row, and
`results:3` the third of its rows in view. `opener` prints the quick
opener: what its box asks for, the line under the box, and the files in
view, each by its path with `[` `]` around the letters that were typed
and `->` before the one that is picked out; `opener:text` is its box and
`opener:3` the third of its files in view. `status:ends` is where the
status line says what line ends the file has. `panes` prints the panes of the
window: one, or two with which of them has the keys, and of each the
lines it shows and where its cursor is; `pane:1` and `pane:2` are the
middle of the left pane's text and of the right one's, to click on or
to put the mouse over. A `LINE:COL` is always a place in the pane that
has the keys, and `tab:2` a tab in its row; `pane:1:tab:2` and
`pane:2:close:1` are a tab and a close cross in the row of either
pane, and `tabs` prints both rows of a window that is split. `minimap`
prints the minimap, of each pane in a window that is split: how many
pixels wide and high its picture is, how many rows of it a line has or
how many lines share a row, and which rows are marked for the lines on
screen. `map:120` is the row of line 120 in the minimap of the pane
that has the keys, to click on or to drag the mark to, and
`pane:1:map:120` that row in the minimap of either pane; the line need
not be in view. A `screenshot` is taken with the pictures in the
minimaps made to their end, which a frame leaves to the ticks after it
(see Minimap). After every
command the bar's search is left to finish, and so is a replacing of
every hit and a search of the folder, so that what a script prints does
not depend on how fast it ran. After `folder go-on` a search of the
folder is not waited for, so that a script can type while one is going
on, until `folder wait`. The listing of the folder for the quick opener
is always waited for. A big file, which is read beside the window, is
waited for too, before anything of it is drawn and with nothing else
done meanwhile, so that a script and its pictures find the whole file
however fast it was read; after `reading go-on` the commands run while
it is being read, `wait` lets it be read on with the work a window does
when it is left alone, and `reading wait` waits for its end. So are the
colours of a view that a frame had to draw without (see Syntax
colouring). The file name `-` is standard input, in a script as
anywhere. The real window is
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
pixels checked. For several cursors, the app is driven by clicks with
Ctrl held: a second and a third cursor with typing, Backspace, Delete,
Enter and undo at all of them and both bars counted in the picture; a
word, a line and a dragged selection added, the last grown into its
neighbours and back; the mouse moved a pixel between press and release;
a button held, and moved a pixel, on the part of a column at the right
edge, on the last whole column and on the line cut off at the bottom,
after which nothing may be selected or scrolled and a letter typed must
go in without taking the place of another, and a drag begun in that
part of a column, which must scroll as soon as the mouse has moved;
a cursor put over 100 lines from the first, in either order, where the view
must stay through typing, undo and redo; two cursors either side of a
line break brought together by Backspace, by Delete and by Home, after
which there is one and what is typed goes in once, and undo gives back
both; two selections grown with Shift+Right, Shift+Left and Shift+End
until one reaches the other, two lines taken one after the other by
triple clicks, and a selection dragged up to another, each of which
must be one selection from the moment the two touch; Esc; and a drag in a text that was edited under it, which must
select nothing. In the editor, which
selection the view follows is checked through moves, typing, selections
that become one, edits that run into each other, undo and redo; and
that undo and redo put the view back: sideways after typing near the
right edge, up after a paste of 30 lines, from wherever the view was
moved to since, with a cursor that is near an edge left there, and to
the cursor when the view was away from it before the step. For
Ctrl+D: text that lies across itself, selected at the start, in the
middle and at the end of runs of `a` of several lengths, where the places
that run into a selection or touch one must be passed over; a cursor in
the way; letters of more than one byte and text over a line break; a
selection made backwards; the word at a cursor, before it and after it,
and whole words only for as long as nothing else selects; the view going
to a place 60 lines on and round the end of the text; and for 400 random
texts and selections, pressed until nothing is added, every place must be
the one found by trying every byte of the text in turn, and the reason
given at the end must be the true one. The app is driven through it by
the key, with the words of the status line checked. For Ctrl+Alt+Down
and Up: a text with a shorter line, an empty line and a short last line,
gone down and up a line at a time, where every cursor must be at the end
of its line or in the column and none may be added past the ends,
however often the key is pressed; a column grown down, up and down
again, which must add nothing where it has a cursor; two cursors apart,
two of one line on a shorter line, tabs, a selection, a column kept from
the Down key and one made new by typing; a column of 41 lines with the
view going down and up with it; and in the app the keys, the picture
with its four bars, and the words of the status line. For cutting and
copying lines at several cursors: two cursors in one line, cut and
copied, pasted back and undone; lines that are apart, that follow one
another and both, each cut and pasted back, where the text must be what
it was; a second paste; lines copied at two cursors and pasted at two,
at one and at three; text put on the clipboard from elsewhere; and
pieces that do not fit the text or the cursors, which must not be used.
For Alt+Down and Up: a line taken to the end of the text and to its
start, a step of undo for each press and none where nothing moved; a
text of one line; a last line without a line break, and the empty line
after one; a line with three cursors, and one with a selection and a
cursor, which must move once; cursors on neighbouring lines and
selections over lines, also of whole lines with their line breaks,
which must move as one block and stay selected; blocks that are apart,
with one line between them and with more, and with one of them at the
edge, where none may move; the view going with the line; a bracket
closed for the user, which must still be typed over after its line has
moved; and for 600 random texts with random cursors and selections,
six presses each, the lines and every end of every selection must be
where moving the lines in a list puts them, and the opposite key must
give back the text. In the app the keys, the words of the status line
and Ctrl+Z are checked. For Ctrl+Shift+D: a line copied twice, typed
into and undone a step at a time; a last line without a line break, a
text of one line, an empty line in the text and at its end, and no text
at all; a line with three cursors, and one with a selection and a
cursor, which must be copied once; cursors on neighbouring lines,
selections over lines and of whole lines with their line breaks, and
all of the text, each copied as one block with the selection in the
copy; blocks that are apart; the view going to the copy; a bracket
closed for the user, typed over in the copy and only there; and for
600 random texts with random cursors and selections, three presses
each, the lines and every end of every selection must be what copying
the lines in a list gives, and undo must give back the text. In the app
the key, two cursors on one line, lines picked out by a drag, Ctrl+Z,
and Ctrl+D without Shift, which must still be the other command.
For two panes: in the editor, a view that waits while lines are typed,
broken and deleted above it, below it and in its own line; three
cursors typing around a cursor of the other pane; undo, redo, copied
lines and every hit replaced; a line put in above four equal lines and
taken back, with the other pane's cursor in the last of them, left
alone and moved in between; a line copied with cursors of the other
pane at its end, after it and at the end of a text without a line
break; lines moved down and up under a cursor, a selected line and
the end of the text; lines indented, made comments and outdented
under a cursor and a selection; thirty lines deleted from under the
other pane and brought back, from either pane; a run of typing at
three cursors taken back with the other pane's cursor right behind
it; two cursors of the waiting view brought to one place; for 300
random texts and 60 random edits in each (typing in runs, pasting,
line breaks, Backspace, Delete, copied, moved and pasted lines, Tab,
Shift+Tab, every hit of something replaced, undo and redo), the cursor
of the other pane must still stand before the character it stood
before and its first line must still be the same line, after every
edit; for 300 more, the other pane is put on its character and its
line only after up to 25 such edits, and must be on them after every
undo back to the start and every redo back to the end; for 200 more,
with several cursors and selections in both panes and edits that take
anything away, every undo and every redo must leave the other pane
exactly as it was at that step; and for 60 more, with every command
that changes text, the waiting cursors must be places between
characters in the right order. The search's own test checks that the
stretches it gives for every hit replaced are all that differs. The
app is driven by the keys and the mouse: the layout of both panes and
of their rows of tabs, the picture of each (the same text, the cursor
line, the two colours of cursor and of the line on the active tab,
the line between), typing in either with the other one kept in place,
F6, a click, a double click and a line number in the other pane, the
wheel over it, a drag that the other pane does not carry on; a file
of its own in each pane, by Ctrl+Tab and by a click in either row,
with what is typed and undone in one left out of the other, and the
picture of two texts side by side; a tab with a place in each pane
that has shown it, and one that only one pane has shown; tabs closed
by the cross in either row, the middle button and Ctrl+W, with the
pane that showed one moved on, and one with unsaved changes asked
about; twelve tabs with each row moved by itself; the find bar in
two files; the window made whole from either pane, undo and redo from
the other pane, a line pasted among equal lines and
every hit replaced in one pane and taken back, with the cursor of the
other left alone and clicked elsewhere in between, several cursors
around a cursor of the other pane, the find bar's marks in both panes,
and windows down
to nothing at every zoom with the file tree and the find bar open.
For the minimap: how lines fit into rows for texts from one line to
1.2 million and columns of no pixels to 654, where the rows must
stand for all the lines, in order, and every line must be found in its
row; the mark of the view in each of the three ways lines fit, from the
first line to the last, which must come down evenly, end at the bottom
and give back its line when it is taken hold of; the picture of a short
text pixel by pixel, with a tab, a character the font does not have, a
comment, a line longer than the picture and a picture of no width; a
comment and a string open over several lines; rows of four lines of
which one has a letter, and two colours on one row; a text of 40,000
lines before the colouring has read it, half read and read, with how
little is read for the picture; the lines taken for a row, with and
without marks among them; a picture made 50 lines at a time, which must
be the picture made in one go, with and without the colouring having
read the text; for 8 random texts in four languages and in plain text,
in pictures with two rows a line, one row, three lines a row and 25
lines a row, 70 rounds each of one to three random edits (within a
line, at both ends of a stretch of lines, a line more or fewer) with
the colouring left anywhere between not having looked and having read
to the end, and the picture sometimes left half made, after which the
picture must be the one made from nothing with the text read through;
60 such edits in a text of 20,000 lines, where it must be the one made
from nothing with the marks as they are; a letter typed in the middle
of 10,000 lines in five sizes of picture, which must be done in one go
and read under 6 KB, and a comment opened and closed there; a comment
opened near the top and a letter typed far below it before the
colouring has read on, where the picture must not go by the mark that
is still as it was; an edit that makes the colouring set a mark one
line higher, in the row after the edit; and lines of 600,000 bytes.
Every one of 33 deliberate breakages of this was caught by a test but
one, which changed nothing. The app is driven through it by the mouse
and the keys: the layout with the minimap in it, the picture pixel by
pixel in both themes, the mark going with the wheel, a letter and a
line typed, zoom; texts of 189 to 3,780 lines; a press beside the mark
and on it, drags inside and outside the minimap, past both ends, the
other buttons, the wheel, typing while the mark is held, and a text of
37,800 lines; a minimap for each pane with two files, a click in the
one of the other pane, two long files made whole by the ticks, a
window made narrow while they are being made; and what a frame and the
ticks after it make of a picture, after a file is opened, after Enter,
after a letter and after the theme is switched.
For
colouring, each scanner is checked against lines with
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
that was there. For find, the hits of 300 random texts and questions
(letters of three alphabets, texts that lie across themselves, both
options) must be those found a character at a time by code that shares
nothing with the search but its rules, at every stage: after any
number of slices, after edits made while the search was going on and
after it was done, with the limits set low enough for every path to be
taken; and the app is driven through the bar by keys and clicks, with
the marks checked in the drawn pixels. For patterns, tables of patterns
with the hits and the groups they must have, and of patterns that cannot
be read with what must be said of each; then 4,000 random patterns over
random texts, of which the machine must find the hits and the groups
that are found the slow way: by trying, from every place in the text,
one way through the program after the other and going back after each
that fails, in code that shares only the program with the machine. That
comparison was also run once with 400,000 patterns. 3,000 more patterns
start with the same few characters, in texts copied out a few bytes at a
time, which is where a hit was once lost (see the changelog). Ten
patterns of the kind that never ends elsewhere are run over 20,000 and
40,000 `a`, and must have about twice the work with twice the text. For
the search with patterns, 500 random patterns and texts go through the
same stages as text does (slices, edits while searching and after,
limits set low), with the slow way as the judge after every step; then
every hit is replaced, a few at a time, with text or with groups, and
the new text, the place of the cursor in it and the hits found in it
must be what replacing one by one in a plain string gives. That was run
once with 20,000. The text builder is checked against a plain string
with changes few and many, in trees up to three nodes high, for what it
shares with the old text and for the shape of its tree. The app is
driven through replacing by keys and clicks: one hit and all of them,
undo and redo from the bar, groups, empty hits, a pattern that cannot be
read, a first hit near the right edge at zoom 2 replaced by a longer
word, where undo must leave the lines starting at their first column,
and a text of 1.4 MB in which replacing is stopped by a key and
then left to finish. For find in the whole folder, the thread is run on
real folders and left to finish: the order of the files, the options, a
program, a picture, a UTF-16 file, which is searched, and one cut off
in the middle of a character, which is not, a file and a folder that
may not be read, a socket, a link that leads nowhere and links that lead
round in a circle, files in Latin-1, in UTF-16 and with CR LF, of which
every line found
must be at that place in the document a tab would open; the limits on
lines; a text handed over in place of the file on the disk; long lines;
and for 60 random patterns over random files, what the thread finds in
slices of a few bytes must be the hits and the lines of a search that
starts afresh on each file (run once with 4,000). A search that nobody
takes from must wait with no more than 1,024 messages sent, and one that
is stopped or dropped must end. The app is driven through the panel by
keys and clicks: searching, opening by Enter, by a click and by F4,
folding, scrolling, the options, a pattern that cannot be read, a file
edited or deleted since the search, the panel together with the find
bar, windows down to one pixel; and with a search that is made to last,
by taking its results a hundred at a time, the text is typed into and a
tab made while it is going on. For which files are searched: a folder
with a `.git`, two `.gitignore` files, a cache and a log must be
searched in exactly the files the quick opener's listing gives for it,
with the same count of what was left out, and in all of them when what
is ignored is taken in; with a filter, a file that is not named and a
folder that is left out are given no permissions, and must not show up
as unreadable; the filter's rules are checked in tables of filters and
paths, and each kind of filter that cannot be read against the words it
must be refused with. In the panel: the option by key and by click,
which must search again; the files box typed into, picked out, clicked
into and searched with; a filter that cannot be read, which must leave
the list alone and colour its reason as a warning; and the settings
file after each step of using, changing and emptying the box, in a run
and in the run after it, and with a settings file that cannot be
written. For the quick opener, the score that the
table gives 20,000 random words in random paths, and the places it
names, must be those of the best of all the ways of laying the word on
the path, each tried one by one and scored by the rules as they are
written down; tables of words and paths say which path comes first.
The rules of `.gitignore` are checked line by line against what git's
manual says of them, and the listing thread on real folders: the order,
`.git`, rules in the folder, below it and above it, `info/exclude`, a
cache, links, a folder that may not be read, names that are not text,
the limit. The app is driven through the opener by keys and clicks:
letters, Up and Down, Enter into a new tab and into the tab that has
the file, Ctrl+G and a colon with numbers that are there, that are not
and that are no numbers, a file and a line, the box as a line of text,
a click on a file and its second click, a click beside the opener, the
wheel and the scroll bar, the keys given back to the find bar and the
results panel, the folder listed again at every opening with a file
added and one removed since, and windows down to nothing. For the themes, the built-in ones must come back
unchanged from their own printed file, every kind of wrong line must be
named with its number, and both built-in themes are measured for
contrast: each kind of text against the background, the line of the cursor
and the selection. For the session, a project is worked on, quit and started
again through the same code `main` uses, and the two windows must be drawn
the same to the pixel. For line ends: files with CR LF, with LF, with both
in every proportion, with none at the end, with a CR before a CR LF and
with CRs alone must be written back byte for byte; in a Windows file with
one Unix line and the other way round, typing in a line and at its end,
line breaks put in before, in and after the odd line, lines changed without
their number changing, two lines made one, the odd line end taken away and
brought back by undo; every hit replaced by text with a line break in it;
and for 400 random files, 40 random steps each (a stretch replaced, up to
three replaced at once in a text put in place whole, a text kept and an
earlier one put back), what a save would write must be what the same steps
give in a plain list of line ends, and the status line must say `mixed`
exactly while both kinds are there. In the editor the keys of a session
(End, typing, Enter, paste, a line copied, joined and moved) and undo and
redo to both ends are checked against the bytes, and in the app a file on
disk through End, Enter, paste, Ctrl+S, the words of the status line and
what Ctrl+C hands out. For converting: the random steps above include all
line ends made one kind or the other, which must be an edit exactly when
it changes something; in the editor it is undone and redone among other
steps; and in the app the words in the status line are clicked on in a
mixed file on disk, once and twice with a save after each, undone back to
the file as it was and saved again, clicked with the other buttons and a
pixel beside them, drawn with and without the mouse over them, clicked
where a long message and where a file name has their place, and clicked in
a text without a line break; a second click on the pixel of the first,
where the words no longer are and where the message of the first click
has their place, which must convert again, and must not once the mouse
has been elsewhere or a key was pressed. A script clicks on them as
`status:ends`. For the font: every printable character of ASCII and of
Latin-1 must have a drawing that is not blank, not the box and not the
drawing of any other; an accented small letter must be its letter row for
row with something above or below, and an accented capital must have its
mark in rows 0 and 1, row 2 free and the letter from row 3 to row 11; none
but the underscore may touch the next cell; and a drawing for a character
outside the two sets is refused. In the app a Latin-1 file with CR LF is
opened from disk and every character of two lines must be on screen as
the font has it, pixel for pixel, with a box for the bytes 93 and 94; then
letters are typed, with one Latin-1 cannot hold, and the file saved under
its name and under another must be the bytes it was with a byte for each
letter typed. For UTF-16: files in both byte orders, empty, with LF, with
CR LF, with both, with a CR alone, with letters of two units and with a
second mark, must be read as their text and written back byte for byte;
what is put in must be written in the same order with the file's line
ends; a file on disk is opened, edited, saved and saved under another
name; for 300 random texts in each order the bytes must come back as
they went in, and cut off anywhere the file must be refused or be what
was cut; and a file that ends in half a character, one with half a pair,
one with a character of zero, one without the mark and UTF-32 in both
orders must each be refused with its reason. In the app a file with the
high byte first is opened from disk, drawn, typed and pasted into with
characters of one unit and of two, saved, and its line ends converted
by a click.
For big files: two texts joined end to end, of a few bytes, a few pieces
and a few branches in any order, must be the two texts, leave a copy of
the first as it was and take edits afterwards; 2,000 parts joined must
not stand a level higher for every part. The 3,000 random files in
parts of random sizes are described under Files. A document that is fed
by the test, a few bytes at a time, must grow with what it is sent, keep
a CR at the end of a part back, refuse to be saved meanwhile and write
nothing, and be saved whole when the sending end is let go of; a zero
byte, UTF-16 that stops in half a character and UTF-8 that turns out to
be Latin-1 must each be said when they are come to; a file on disk of
more than the size that is read at once (made small for the test) must
open with its first part and no more, say how far it is, and end as the
same text the file read at once gives; one that starts as no text must
be refused before it has a tab; and a document that is dropped must end
its threads. In the app, a text that is still being read is shown, moved
in, selected, copied and searched, while typing, nine editing keys (a
paste among them), a click on the line ends, the find bar's replacing of
one hit and of all, and a save change nothing and say why; the cursor
stays put as more comes in, and when all is there the file is typed
into, saved and undone. A place of a session, a line asked for, a hit of
the search of the folder and a line that the file does not have are
each gone to, or said, when the text has got there and not before; a key
in between drops the request. A file that turns out to be no text loses
its tab, as the only tab and beside others; one that turns out to be
Latin-1 keeps the cursor on its line and is saved as Latin-1; a
selection is dragged on while more comes in; and text from a pipe counts
as unsaved when it is all there. For the colours: a view at the end of a
comment of 3.5 MB must read no more than a frame may, be plain, and have
its colours after the ticks that follow, once; after an edit far up it
must be drawn by what was noted, and then by what is true; and in the
app the jump is drawn plain, the ticks ask for no frame until the one
that gets there, and then it is drawn in colour.
Tests that need files use `scratch/` and remove them.
Sixteen runs are kept out of the normal run. One needs git: 300 folders
with files, `.gitignore` files and an `info/exclude` made at random, of
each of which, and of two folders inside it, the thread must list
exactly the files that `git ls-files --others --exclude-standard` does
(`... --nocapture same_files_as_git`; 4,091 files listed by both and
2,419 files and folders left out; four rules broken on purpose, one
after the other, were each caught by it). Three are
timing runs for the opener: `... --nocapture fuzzy_timing`,
`opener_timing` and `listing_timing`. The other twelve are timing runs:
300 MB of text with
`cargo test --offline --release -- --ignored --nocapture big_text`,
300 MB read beside the window from a source that is no file with
`... --nocapture big_file_is_read`, a
folder of 100,000 files with `... --nocapture huge_folder`, a full undo
history with `... --nocapture undo_history`, a view put back in a 5 MB file
with `... --nocapture place_timing`, colouring in 354 MB of Rust with
`... --nocapture big_file_colouring`, the typing help in 34 MB of Rust
with `... --nocapture typing_help_timing`, find in 29 MB of Rust, as
text and as patterns, with `... --nocapture find_timing`, the
pattern machine alone, also over 20 MB of `a`, with
`... --nocapture regex_timing`, Ctrl+D in 30 MB with
`... --nocapture next_place_timing`, and lines moved and copied in
30 MB with `... --nocapture move_lines_timing` and
`... --nocapture duplicate_lines_timing`.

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
line and Ctrl+T was pressed twice; for find: a 30 MB Rust file and a small
one in two tabs, Ctrl+F, a name typed a key every 300 ms, where the
picture taken 150 ms after the last key showed the hit 1.2 million lines
down and "1 of 1"; Enter; Ctrl+A and another word; Enter twice and
Shift+Enter; Alt+C and Alt+W, each of which changed the count; F3 and
Shift+F3; Ctrl+Tab and a word typed for the other tab; Esc, and four
letters typed, which took the place of the hit that was selected, as
the saved file showed; for replacing: the 30 MB file, Ctrl+H, a word,
Tab and another, Ctrl+Alt+Return, where the picture a second later
showed "Replaced in 480,000 places" and the new word in every line;
Ctrl+Z, where the old one was back; Alt+R and a pattern typed a key
every 40 ms, which said "( is not closed" in the bar until its last
bracket was typed; what replaces it with `$1` and `$2`, Ctrl+Alt+Return
and Ctrl+Z; and Ctrl+Alt+Return with the Right key straight after it,
which left "Replace all was stopped" in the status line and the text as
it was; for find in the whole folder: a folder of 20,002 files with a
30 MB file among them, Ctrl+Shift+F, Alt+R, a pattern that takes over a
second and Return; then a click in the text and 85 characters typed,
which were all there in the picture taken while the panel still said
that it was searching, 17,621 files in; the number of
threads, two during the search and one 1.3 s after Return; Return again
and Esc 0.2 s later, after which the second thread was gone within
4 ms; for several cursors: a click before a word, a click with the Ctrl
key held down before the word on the line below, four characters typed
and Ctrl+S, where the saved file had them in both lines; then Esc, one
more character and Ctrl+S, where only the second line had it; and a
click in a word, Ctrl+D three times, four characters typed and Ctrl+S,
where the saved file had them in place of that word and of the two after
it that stand alone, and not in the two longer words between; and a
click in line 12, Ctrl+Alt+Down four times, a character typed and
Ctrl+S, where lines 12 to 14 had it in one column, the `}` of line 15
after it and the empty line 16 by itself; then Esc, Ctrl+Alt+Up, another
character and Ctrl+S, where lines 15 and 16 had that one; and in a
file of four lines, Down, Ctrl+D twice for the two words of line 2,
Alt+Down three times, Alt+Up, a character typed and Ctrl+S, then Esc,
Ctrl+Home, Alt+Up, Alt+Down and Ctrl+S, where the saved file had line 2
as its fourth line with the character in place of both words, and
lines 1 and 3 the other way round; and in a file of three lines without
a line break at its end, Down, Ctrl+D twice, Ctrl+Shift+D twice, a
character typed, Esc, Ctrl+End, Ctrl+Shift+D, another character and
Ctrl+S, where the saved file had line 2 three times, the third with
the character in place of both words, and the last line twice with the
second character at its end and no line break after it; for two panes:
Ctrl+\, a line typed and Return, F6, Ctrl+End and a line typed, a
click in the right pane, Home and a few characters, the wheel turned
twice over the left pane, and Ctrl+S, where the picture taken before
the save showed two panes, the first line typed at the top of the
right one, the characters at the start of the line that was clicked
with the cursor line picked out there, and the left pane six lines up
from the end of the text, and the saved file had the three pieces in
their places; the Ctrl+\ after that was sent but its picture was not
looked at).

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

`demo/find.sh` works with the find bar in two runs. In a copy of
`demo/sample.rs`: `str` typed a key at a time, Enter and Shift+Enter
through its 17 hits and round both ends, a hit further down brought to
the middle of the view, match case by a click and whole word by Alt+W,
text that is not there, a line typed into the text with the bar open
and undone, F3 from the text, Esc, Ctrl+F on a selected word, and the
dark theme. Then in a Rust file of 30 MB made for the purpose, every
key a command of its own: the name of the last function typed, a word
that is there 480,000 times stepped through and round, whole word,
text that is not there, and a line typed into the text and undone. It
prints the find bar at 34 stops, with the status line at most of them,
and for the big file how long the keys, the frames and the slices of
the search took.
16 pictures in `screenshots/find/`. When find was added, every older
demo script exited as before and all of their pictures came out byte
for byte the same.

`demo/replace.sh` works with replacing and with patterns in four runs.
In a copy of `demo/sample.rs`: Ctrl+H, a word and what replaces it,
Enter three times, Ctrl+Z, Ctrl+Alt+Enter for the rest and Ctrl+Z until
the file is as it was; whole words with their case, by "Replace all";
"Regex", a pattern with a group and `$1` in what replaces it, one hit
and then all; eight patterns that cannot be read and what the bar says
of each; five that can; `^`, with Enter from one line to the next and
every line made a comment; a hit over a line break; the arrow, Esc and
the dark theme. The file is compared with the one it was copied from.
In a second copy every hit of a pattern is replaced and the file saved,
and compared with what `sed` makes of the same pattern. Then the 30 MB
file: a word that is there 480,000 times replaced with one that is
there 240,000 times, which is then there 720,000 times, Ctrl+Z and
Ctrl+Y; a pattern with two groups replaced in 120,000 places and looked
for under its new name; every one of 1.2 million lines made a comment;
each taken back with one Ctrl+Z; and three patterns that have to go
over every character. Last, one line of 5 MB of `a`: `(a+)+b` typed a
key at a time, three more of its kind, and one that fits the whole
line. It prints the find bar at 64 stops, with the status line at many
of them, and for the two big files how long the keys, the frames, the
searches and the replacing took. 18 pictures in `screenshots/replace/`.
When replacing was added, the find bar got its arrow and its third
option, so the 16 pictures of `demo/find.sh` were taken again; what
that demo prints changed only in the words `regex off`. Every older
demo script exited as before and all of their pictures came out byte
for byte the same.

`demo/cursors.sh` works with several cursors in a copy of
`demo/sample.rs`: a cursor before each of two fields by a click and a
Ctrl+click, `pub ` typed at both, two Backspaces and Enter, and three
times Ctrl+Z; a word by a double click, a second by a Ctrl+double-click
and a third by a Ctrl+drag, a quote typed around all three, Ctrl+Z, and
a character typed after each; a cursor in line 12 and, 54 lines further
down, a second in line 67, where what is typed goes into both lines and
the view stays where it is; Esc; then Ctrl+D from a cursor in `count`,
which takes the word, the next one that stands alone, and two more that
are brought into view, with a letter typed at all four and undone; and
from `words` selected by a double click, which is taken wherever it is,
round the end of the text, eleven times and not a twelfth; and
Ctrl+Alt+Down six times from column 30 of line 3, through a long
line, a short one, an empty one, two of code and another empty one, a
character typed at all seven and undone, Ctrl+Alt+Up twice to line 1 and once more, where
there is no line; and Ctrl+X with nothing selected, at two cursors in
one line and at cursors in two lines, each followed by Ctrl+V, which
puts back what was there; and Alt+Down twice with two cursors in line
7, which goes down a line each time, Alt+Up twice, then cursors in
lines 3 and 7 and Alt+Up twice, a third time where line 1 cannot go up
and nothing moves, and Alt+Down twice, which leaves every line where it
was; and Ctrl+Shift+D with two cursors in line 7, which is then there
twice, and with cursors in lines 7 and 8, which gives both lines under
both, each taken back by Ctrl+Z. It prints the lines in view and the
status
line at 33 stops, then what was changed in the file. 7 pictures in
`screenshots/cursors/`. When this was added, every older demo script
exited as before and all of their pictures came out byte for byte the
same.

`demo/split.sh` works with two panes in four runs. In copies of
`demo/sample.rs` and `demo/notes.txt`, with the file tree on show:
Ctrl+\; the right pane moved down to `report` with the wheel and
clicked into; a click in the left pane and a field typed into `Entry`,
after which the right pane shows the same lines, numbered one higher;
F6 and a comment typed on the right; the wheel over the left pane; the
find bar, with its hits marked in both panes; F6 and Ctrl+Z twice in
the left pane, which takes back what was typed on the right, and
Ctrl+Y twice; Ctrl+Tab in the left pane, which then shows the other
file beside the first; a click on that file's tab in the right pane's
row, and on the first file's tab in each row, where each pane is back
at its place; and Ctrl+\ with the keys on the left. Then a copy of `demo/board.rs`, in which four
lines are the same, without the file tree (`demo/split-undo.script`):
the left pane's cursor in the last of the four, and in the right pane
the first of them copied and pasted above itself and that taken back
with Ctrl+Z; six lines around the left pane's cursor deleted and
brought back; a line copied with Ctrl+Shift+D, a click elsewhere in
the left pane, and the undo; the line of the left pane's cursor moved
up twice and back; and every `....` replaced and that taken back. Then
the 30 MB Rust file of `demo/colours.sh`,
left alone until it has been read through, with one pane at line 10
and the other at the end: a line typed a key at a time into each and
undone, with `--timing`; and the same with `/* ` typed at line 10 and
undone. It makes 31 stops and prints the panes at 29 of them, the
status line or the text at some, and what was changed in the files. 9
pictures in
`screenshots/split/`; five runs drew the same nine every time. When
this was added, every older demo script exited as before and all of
their pictures came out byte for byte the same.

`demo/minimap.sh` works with the minimap in three runs. In copies of
`demo/long.rs`, which is `src/fuzzy.rs` as it was when the minimap was
made, 719 lines, and of `demo/sample.rs`, with the file tree on show in
a window of 1100x780, where a line of the long file has a row of
pixels: the file as it opens; Page Down five times and the wheel, with
the mark going along; a click on the row of line 600, which brings it
to the middle of the screen and leaves the cursor on line 221; the mark
pressed and dragged up to the row of line 150, pictured while it is
held; a comment of 79 columns typed on a new line 140 and taken back;
the short file, two rows a line; Ctrl+\ with the long file on the left
and the short one on the right, and a click in the left minimap; the
dark theme; zoom; and the window made 520 wide, where neither pane has
room for a minimap. Then, without the file tree, a Rust file of 10,000
lines, 15 lines to a row, left alone until it has been read: a line
typed a key at a time, Enter 20 times, Ctrl+End, a click on the row of
line 5,000, the wheel, and Ctrl+Z 30 times, with `--timing`. Then the
same in the 30 MB Rust file of `demo/colours.sh`, 1,835 lines to a row,
with a click on the row of line 600,000 and a picture. It prints the
minimap at 24 stops and the status line or the panes at some. 10
pictures in `screenshots/minimap/`; five runs printed the same and drew
the same ten every time. When this was added, the 17 older demo scripts
and `demo/split.sh` exited as before and printed what they printed
before, but for `demo/mouse-and-clipboard.sh`, which stopped at a click
on column 73 that was no longer in view and now opens its window 81
pixels wider; all their pictures were taken again, since every one has
the minimap in it.

`demo/file-cases.sh` runs the real program through each awkward file case
with a script, saves a picture of every step in `screenshots/`, and then kills
the editor repeatedly while it saves an 8 MB file, checking each time that the
file on disk is whole.
