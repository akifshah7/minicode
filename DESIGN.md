# How minicode is built

minicode is one Rust program with no crates. SDL2 gives it a window, input and
the clipboard; zlib compresses screenshots. Everything else is in `src/`.

## The parts

| File | What it does |
| --- | --- |
| `rope.rs` | Stores the text. |
| `document.rs` | A file: its text, path, encoding and line ends; loading and saving. |
| `editor.rs` | A document plus cursors and scroll position; every editing and moving command. |
| `app.rs` | The window's contents: turns input into editor commands and draws everything. |
| `event.rs` | Input as the editor sees it (keys, text, mouse, resize). |
| `canvas.rs` | A block of pixels with fill and glyph drawing. |
| `font.rs`, `glyphs.txt` | The built-in 8x16 font, drawn by hand as text art. |
| `sdl.rs` | The only file that talks to SDL2: window, events, clipboard. |
| `script.rs` | Script mode: parses commands and feeds them in as events. |
| `png.rs` | Writes the canvas as a PNG. |
| `main.rs` | Command line, the interactive loop and the script loop. |

Input flows one way: SDL event (or script command) -> `Event` -> `App::handle`
-> `Editor` command -> `Document::replace` -> `Rope`. Drawing flows the other:
`App::render` reads the editor and paints the `Canvas`, which is copied to the
window, or to a PNG for a screenshot. `App` never touches SDL, so the tests
drive the whole editor, drawing included, without a screen.

## Text storage

The text lives in a rope: a balanced tree whose leaves hold up to 4 KB of
UTF-8 each and whose branches hold up to 32 children. Next to each child
pointer the branch keeps the number of bytes and line breaks below it. Insert,
delete, "where does line N start" and "which line is byte N on" each walk one
path from the root, so they cost about the same in a 300 MB file as in a small
one. Measured on this machine with 300 MB (4.2 million lines): a few
microseconds per keystroke-sized edit or line lookup, 0.4 s to build.

Nodes are reference counted and copied only when shared. Cloning a rope is
therefore instant and gives a snapshot that later edits do not change. Undo,
background search and background colouring are meant to build on that.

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
through `Document::replace`, which is where undo will record them.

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

## Files

Opening never stops the program. A path that does not exist opens as an empty
text that is created on the first save. A folder, a device or pipe, a file
that cannot be read, a UTF-16 file and a binary file (one holding a zero byte)
are refused: the editor starts with an empty unnamed text and the status line
says why. The text is unnamed on purpose, so that nothing typed afterwards can
be saved over the file that was refused.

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
`LINE:COL`, which is turned into a pixel and clicked. The real window is
opened and drawn after every command, the cursor does not blink, real
keyboard and mouse input is ignored, and `screenshot` saves the canvas. The
window on screen was checked to be pixel-identical to the saved picture.

A drag that has to be held is written as `press`, `move`, `hold` and
`release`. `hold 250` lets 250 ms pass on the editor's own clock at once, in
the steps the real loop would wake at, so a held drag scrolls by the same
amount on every run and no script has to sleep.

## Tests

`cargo test --offline` runs unit tests in each file: the rope against a plain
string under random edits, file round trips, every editor command, and the
app driven by events with the drawn pixels checked. Tests that need files use
`scratch/` and remove them. A timing run on 300 MB is kept out of the normal
run: `cargo test --offline --release -- --ignored --nocapture big`.

Not covered by the tests: `sdl.rs` against the real SDL. That was checked by
hand under `xvfb-run` with `xdotool` (typing, shortcuts, clicks, double and
triple clicks, drags held outside the window on each side, the wheel with and
without Shift, resizing, the clipboard).

`demo/cursor-walk.sh` walks the cursor through `demo/sample.rs` with every
movement key, printing the status line at each of 34 stops and saving a
picture of each in `screenshots/cursor-walk/`.

`demo/mouse-and-clipboard.sh` works on a copy of `demo/sample.rs` with the
mouse and the clipboard, 46 stops with the status line and a picture each in
`screenshots/mouse-and-clipboard/`, then prints what changed in the file and
compiles the result.

`demo/file-cases.sh` runs the real program through each awkward file case
with a script, saves a picture of every step in `screenshots/`, and then kills
the editor repeatedly while it saves an 8 MB file, checking each time that the
file on disk is whole.
