# minicode

A code editor built from scratch in Rust: its own text buffer, its own font,
SDL2 for the window. See `FEATURES.md` for what works and what is planned,
`DESIGN.md` for how it is put together and `CHANGELOG.md` for what changed.

    cargo build --offline --release
    ./target/release/minicode FILE...

Each file opens in its own tab. The panel on the left lists the folder of
the first file, or the folder you started in: click a folder to open or
close it, a file to open it in a tab. Ctrl+B hides and shows the panel;
`--no-tree` starts without it.

Rust, C, Python, JSON and Markdown files are shown in colour; the language
goes by the end of the file's name and is named in the status line.

A big file opens right away: the window is there with its start, and the
rest is read while you scroll. The status line says how far that is
(`big.log (reading, 37%)`); until it is done the file cannot be edited or
saved. `-` in the place of a file reads standard input:

    git log | ./target/release/minicode -

There is a light and a dark theme; Ctrl+T switches, and the next start
uses the one you left. To change colours, put a theme file in
`~/.config/minicode/themes` (`--themes FILE` reads another):

    mkdir -p ~/.config/minicode
    minicode --print-themes > ~/.config/minicode/themes

prints the built-in themes as a file to edit; one that names only the
colours you want different works too. Press Ctrl+T twice to see an edit.
If a line of the file is wrong, the built-in themes are used and the
status line says which line.

Typing code gets help: brackets and quotes are closed as you type them
(and typed over when you type the closing one yourself), Enter indents
after `{`, `(`, `[` and after a colon in Python, a closing bracket at the
start of a line goes back to where its block began, Ctrl+/ makes comments
of the selected lines and code again, and the bracket at the cursor is
picked out with its partner. Tab puts in one level of what the file is
indented with, a tab or so many spaces, and Backspace in the indentation
takes one back. With lines selected, Tab and Shift+Tab move them all a
level in or out. A bracket or a quote typed while something is selected
goes around it.

A click with Ctrl held puts a second cursor where you click, and a third
and so on; what you type then goes in at every one of them, and so do
Backspace, Delete, Enter and the arrow keys. Ctrl with a double click or
a drag adds a selection. Ctrl+D selects the next place where the
selected text is, as well; with nothing selected it takes the word at the
cursor first, and then the next places where that word stands alone.
Ctrl+Alt+Down adds a cursor on the line below, in the same column, and
Ctrl+Alt+Up on the line above. Esc, or a click without Ctrl, goes back
to one cursor.

Alt+Down moves the line the cursor is on one line down, and Alt+Up one
line up; with several lines selected, all of them move. Ctrl+Shift+D
copies the line, or the selected lines, below itself and puts the
cursor in the copy. A line with two cursors on it moves once and is
copied once.

Ctrl+\ splits the window into two panes side by side, each with its own
row of tabs. Both start on the file that was in front, each with its
own cursor and its own place in the text, so that one part of a file
stays in view while another is worked on; what is typed in one pane is
there in the other, and the other pane's cursor stays on its text
through that and through undo. A tab clicked in a pane's row, Ctrl+Tab,
or a file opened from the tree or by name changes the file of that
pane and leaves the other pane alone, so the two can show two files
side by side. A click in a pane, or F6, gives it the keys, and the
wheel moves the pane the mouse is over. Ctrl+\ again makes the window
whole, with the pane that had the keys and its file. The open files
are one set for both panes: closing a tab closes it in both.

A minimap runs down the right edge of the text, before the scroll bar:
the whole file drawn small, a pixel a character, in the colours of the
text, with the part that is on screen marked. It always shows all of
the file: a short one has two rows of pixels for a line, a long one
many lines to a row. A click in it brings that part of the file on
screen, and the mark can be dragged; the cursor stays where it is. Each
pane has its own, and a pane too narrow for one has none.

Ctrl+F finds text in the file in front. A bar opens under the text; as
you type, every place where the text occurs is marked and the bar says
which one the cursor is at and how many there are ("3 of 17"). Enter goes
to the next one and Shift+Enter to the one before; F3 and Shift+F3 do the
same when the keys are in the text. "Match case" and "Whole word" are
switched by a click or with Alt+C and Alt+W. A click in the text lets you
edit with the bar still open, and Esc closes it.

Ctrl+H opens the same bar with a second row for replacing. Tab goes to
the box for what a hit is replaced with; Enter there, or "Replace",
replaces the hit the cursor is at and goes to the next, and
Ctrl+Alt+Enter, or "Replace all", replaces every hit. One Ctrl+Z takes a
replace all back, however many hits there were, and works while the keys
are still in the bar.

"Regex" (Alt+R) makes what is looked for a pattern: `.`, `[a-z]`,
`[^"]`, `\d`, `\w`, `\s`, groups in `( )`, `this|that`, the repeats `*`,
`+`, `?` and `{2,5}` (lazy with a `?` after them), `^` and `$` for the
ends of a line, `\b` for the ends of a word, `\n` for a line break. In
what replaces a hit, `$1` is what the first group took and `$0` the
whole hit. A pattern that cannot be read says why in the bar, such as
"( is not closed". A pattern like `(a+)+b`, which brings engines that
try one way after the other to a halt, is answered in half a second
over five megabytes of `a`.

Ctrl+Shift+F finds in the whole folder: the files under the folder of
the file tree. A panel opens above the status line; type what to look
for, switch the same three options, and press Enter. What is found is
listed by file, each line that has a hit with its number. Down goes
into the list, and Enter or a click on a line opens the file in a tab
at the hit; F4 and Shift+F4 go to the next line and the one before
from anywhere. Binary files and files that may not be read are left
out, and the panel says how many. The search runs beside the window, so
you can go on working; Esc closes the panel and stops it.

What git ignores is not searched: `.git`, what `.gitignore` names,
cargo's `target`, the same as Ctrl+P leaves out. "Ignored files"
(Alt+I) searches those too. The "Files" box under the search box (Tab
goes there) says which files to look in, as in `*.rs, !tests/`: names
with commas between them, written as in a `.gitignore`, with `!` before
what to leave out. A filter that cannot be read says why beside the
box. The box is remembered: it says the same at the next start.

Ctrl+P opens a file by a few letters of its name: type `apprs` and
`src/app/results.rs` is in the list, the best match first, with the
letters you typed picked out. Up and Down pick another, Enter opens it,
or goes to its tab if it is open already. The files are those under the
folder of the file tree, without what git ignores (`.git`, what
`.gitignore` names, cargo's `target`). Ctrl+G goes to a line: type the
number and press Enter. It is the same box with a colon in it, so
`apprs:120` opens the file at line 120. A number the text does not
have, or something that is no number, is said under the box.

Started with no file, minicode brings back the session it last quit with:
the same tabs, each with its cursor and scroll position, and the same file
tree. `--no-session` starts empty and keeps no session (the theme and
the files box of find in the whole folder are remembered all the same); `--session FILE` keeps the session in FILE
instead of `~/.local/state/minicode/session`.

Keys: arrows, Home/End, Page Up/Down, Ctrl+arrows by word, Shift to select,
Ctrl+A/C/X/V (Ctrl+C and Ctrl+X take the whole line when nothing is
selected), Ctrl+S to save, Ctrl+Shift+S to save under another name,
Ctrl+Z to undo, Ctrl+Y or Ctrl+Shift+Z to redo, Ctrl+/ to comment or
uncomment lines, Tab and Shift+Tab to indent and outdent, Alt+Up and
Alt+Down to move lines, Ctrl+Shift+D to copy them, Ctrl+F to find,
F3 and Shift+F3 for the next and the previous hit, Ctrl+H to replace,
Ctrl+Shift+F to find in the whole folder, F4 and Shift+F4 for the next
and the previous line found there, Ctrl+P to open a file by its name,
Ctrl+G to go to a line, Ctrl+\ to split the window into two panes and
to make it whole again, F6 for the other pane, Ctrl+T to switch
theme, Ctrl+Plus/Minus to zoom, Ctrl+Q to quit.
Tabs: Ctrl+Tab and Ctrl+Shift+Tab to switch, Ctrl+N for a new one, Ctrl+W to
close. A dot marks a tab with unsaved changes; closing it asks first.
Mouse: click, drag (past an edge to keep going), double-click a word,
triple-click a line, wheel, Shift+wheel sideways; click a tab to switch to
it, its cross (or the middle button) to close it; click in the minimap
to go to that part of the file, or drag the mark in it; click `LF` or
`CRLF` in the status line to give the whole file the other kind of line
end (a file with both kinds first gets the kind most of it has). The
file is changed on disk when you save, and Ctrl+Z takes it back.

## Without a keyboard

`--script FILE` runs a list of commands and exits; `screenshot` in a script
saves a PNG of the window. The commands are described at the top of
`src/script.rs`. To try it:

    mkdir -p scratch && cp demo/notes.txt scratch/notes.txt
    xvfb-run -a ./target/release/minicode scratch/notes.txt --no-tree --script demo/edit-and-save.script

This edits and saves `scratch/notes.txt` and writes `scratch/demo.png`.

`demo/cursor-walk.sh` moves the cursor through `demo/sample.rs` with every
movement key, prints the status line at each stop (the `status` script
command) and leaves the pictures in `screenshots/cursor-walk/`.

`demo/mouse-and-clipboard.sh` does the same for the mouse and the clipboard
on a copy of that file: clicks, double and triple clicks, drags past every
edge, Shift+wheel, typing and pasting over selections, whole-line copy and
cut. Pictures go to `screenshots/mouse-and-clipboard/`.

`demo/tabs.sh` opens two files in tabs, adds a third with New and Save As,
switches between them and closes them, with and without unsaved changes.
Pictures go to `screenshots/tabs/`.

`demo/file-tree.sh` makes a small project and works on it with the file
tree: folders, files opened by clicking, an unreadable folder, a file that
has gone, a folder of 12,000 files. Pictures go to `screenshots/file-tree/`.

`demo/undo.sh` types, pastes and deletes in a small file, then undoes it
all a step at a time and redoes it, printing the text and the status line
at each stop.

`demo/session.sh` quits with three tabs open and starts again: with nothing
changed, with a file deleted and another cut short, with a file named.
Pictures go to `screenshots/session/`.

`demo/colours.sh` shows syntax colouring: a file of each language from
`demo/colours/`, a comment opened and closed again, a C file opened in the
middle of a comment of 4,000 lines, and a Rust file of 30 MB that is typed
into, with the time each frame took. Pictures go to `screenshots/colours/`.

`demo/typing-help.sh` types a function into a Rust file and one into a
Python file a key at a time, shows the matching bracket and Ctrl+/, and
undoes each with one Ctrl+Z; then it compiles and runs what was typed.
Pictures go to `screenshots/typing-help/`.

`demo/indent.sh` works on a Python file indented with four spaces and a C
file indented with tabs: Tab and Backspace by the level, Tab and Shift+Tab
on selected lines, quotes and brackets around selections, and one Ctrl+Z
after each; then it runs both files. Pictures go to `screenshots/indent/`.

`demo/cursors.sh` works with several cursors: a second one by Ctrl+click
and typing at both, selections added with Ctrl, a cursor far out of view,
Esc, Ctrl+D for the next places with what is selected, Ctrl+Alt+Down
and Up for a column of cursors, Alt+Down and Up to move lines and
Ctrl+Shift+D to copy them. Pictures go to `screenshots/cursors/`.

`demo/split.sh` splits the window: two panes on one file, a place in
the text for each, typing in either, the wheel over the pane that does
not have the keys, the find bar, undo from the other pane, a file of
its own for each pane, and the window made whole again; then edits
among four equal lines taken back in one pane, and the cursor of the
other; then a file of 30 MB with one pane at its start and the other
at its end, with how long the frames took. Pictures go to
`screenshots/split/`.

`demo/minimap.sh` shows the minimap: a file of 719 lines with the mark
going with the view, a click in the minimap, the mark dragged, a line
typed, a short file, two panes with a minimap each, the dark theme and
a window too narrow to have one; then a file of 10,000 lines and one of
30 MB, typed into, with lines added and with jumps through the file,
with how long the frames took. Pictures go to `screenshots/minimap/`.

`demo/themes.sh` shows a Rust and a Python file in the light and the dark
theme, the theme coming back on the next start, a theme file that changes
some colours, and one with wrong lines. Pictures go to
`screenshots/themes/`.

`demo/find.sh` works with the find bar: in a small file, typing, stepping
through the hits, the two options, text that is not there and editing
with the bar open; then in a file of 30 MB, with the time each key and
the search took. Pictures go to `screenshots/find/`.

`demo/replace.sh` replaces with the find bar: in a small file, one hit
at a time and all at once, with undo, whole words, a pattern with groups
and patterns that cannot be read; the same file saved and compared with
what `sed` makes of the pattern; then every hit of a word and of a
pattern in a file of 30 MB, each taken back with one Ctrl+Z; and
`(a+)+b` over one line of 5 MB of `a`. Pictures go to
`screenshots/replace/`.

`demo/find-in-folder.sh` finds in the whole folder: in a small project
with binary files, a file and a folder that may not be read and a link
that leads round in a circle, lines opened by Enter, by a click and by
F4, the options, a pattern, an unsaved edit that is found; then the same
project with a file of 30 MB in it, with how long each search took and
the text typed into while one was going on. Pictures go to
`screenshots/find-in-folder/`.

`demo/quick-open.sh` opens files by a few letters and goes to lines: in
a small project, with the list at each letter, files opened and gone
back to, lines that are there and that are not; then in a folder of
20,000 files with a `target` and a `.git` of 55,000 more beside them,
with how long listing the folder and matching each letter took.
Pictures go to `screenshots/quick-open/`.

`demo/find-files.sh` shows which files find in the whole folder looks
in: in a small project, what git ignores left out and taken in, the
files box with filters that work, one that names no file and several
that cannot be read, and the next start with the box remembered; then
in this repository and in the folder of 20,000 files, with how long
each search took with and without `target` and `.git`. Pictures go to
`screenshots/find-files/`.

`demo/big-file.sh` opens big files: one of 35 MB on the disk and one of
390 MB through a pipe, which is on no disk, with keys while they are
read and all through them afterwards, a pipe that stops half-way, CR LF,
UTF-16 and Latin-1 at that size, and a file that is no text after 20 MB;
with how long the frames and the keys took. It needs 35 MB in `scratch/`
and about 430 MB of memory. Pictures go to `screenshots/big-file/`.

`demo/file-cases.sh` runs the awkward file cases (a path that does not exist,
a folder, a binary file, saves that must fail, the editor killed while saving)
and leaves a picture of each in `screenshots/`.

## Tests

    cargo test --offline
