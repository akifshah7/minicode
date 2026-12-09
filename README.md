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

Started with no file, minicode brings back the session it last quit with:
the same tabs, each with its cursor and scroll position, and the same file
tree. `--no-session` starts empty and keeps no session (the theme is
remembered all the same); `--session FILE` keeps the session in FILE
instead of `~/.local/state/minicode/session`.

Keys: arrows, Home/End, Page Up/Down, Ctrl+arrows by word, Shift to select,
Ctrl+A/C/X/V (Ctrl+C and Ctrl+X take the whole line when nothing is
selected), Ctrl+S to save, Ctrl+Shift+S to save under another name,
Ctrl+Z to undo, Ctrl+Y or Ctrl+Shift+Z to redo, Ctrl+/ to comment or
uncomment lines, Tab and Shift+Tab to indent and outdent, Ctrl+T to switch
theme, Ctrl+Plus/Minus to zoom, Ctrl+Q to quit.
Tabs: Ctrl+Tab and Ctrl+Shift+Tab to switch, Ctrl+N for a new one, Ctrl+W to
close. A dot marks a tab with unsaved changes; closing it asks first.
Mouse: click, drag (past an edge to keep going), double-click a word,
triple-click a line, wheel, Shift+wheel sideways; click a tab to switch to
it, its cross (or the middle button) to close it.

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

`demo/themes.sh` shows a Rust and a Python file in the light and the dark
theme, the theme coming back on the next start, a theme file that changes
some colours, and one with wrong lines. Pictures go to
`screenshots/themes/`.

`demo/file-cases.sh` runs the awkward file cases (a path that does not exist,
a folder, a binary file, saves that must fail, the editor killed while saving)
and leaves a picture of each in `screenshots/`.

## Tests

    cargo test --offline
