# minicode

A code editor built from scratch in Rust: its own text buffer, its own font,
SDL2 for the window. See `FEATURES.md` for what works and what is planned,
`DESIGN.md` for how it is put together and `CHANGELOG.md` for what changed.

    cargo build --offline --release
    ./target/release/minicode FILE

Keys: arrows, Home/End, Page Up/Down, Ctrl+arrows by word, Shift to select,
Ctrl+A/C/X/V (Ctrl+C and Ctrl+X take the whole line when nothing is
selected), Ctrl+S to save, Ctrl+Plus/Minus to zoom, Ctrl+Q to quit.
Mouse: click, drag (past an edge to keep going), double-click a word,
triple-click a line, wheel, Shift+wheel sideways. There is no undo yet.

## Without a keyboard

`--script FILE` runs a list of commands and exits; `screenshot` in a script
saves a PNG of the window. The commands are described at the top of
`src/script.rs`. To try it:

    mkdir -p scratch && cp demo/notes.txt scratch/notes.txt
    xvfb-run -a ./target/release/minicode scratch/notes.txt --script demo/edit-and-save.script

This edits and saves `scratch/notes.txt` and writes `scratch/demo.png`.

`demo/cursor-walk.sh` moves the cursor through `demo/sample.rs` with every
movement key, prints the status line at each stop (the `status` script
command) and leaves the pictures in `screenshots/cursor-walk/`.

`demo/mouse-and-clipboard.sh` does the same for the mouse and the clipboard
on a copy of that file: clicks, double and triple clicks, drags past every
edge, Shift+wheel, typing and pasting over selections, whole-line copy and
cut. Pictures go to `screenshots/mouse-and-clipboard/`.

`demo/file-cases.sh` runs the awkward file cases (a path that does not exist,
a folder, a binary file, saves that must fail, the editor killed while saving)
and leaves a picture of each in `screenshots/`.

## Tests

    cargo test --offline
