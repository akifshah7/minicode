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
  the indentation; see below for more), Tab and Shift+Tab (see below)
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
- [x] Syntax colouring for Rust, C, Python, JSON and Markdown, each by its
  own scanner: comments, strings and their escapes, numbers, keywords,
  types, function names, and per language attributes and macros, lifetimes,
  preprocessor lines, decorators, member names. The language goes by the
  file's name and is shown in the status line
- [x] What runs over lines is followed: block comments (nested ones in
  Rust), strings, Rust's raw strings, Python's triple quotes, what a
  backslash continues in C, Markdown's code blocks and HTML comments
- [x] A code block in Markdown that names Rust, C, Python or JSON is
  coloured as that language
- [x] In JSON, what is not JSON is underlined in red; comments are allowed
- [x] The colours are right wherever the window opens or jumps to, also in
  the middle of a long comment or string
- [x] Colouring keeps up with typing in big files: a key reads a few
  dozen lines, not the file. 15 to 20 µs a key in a 354 MB file; the rest
  of a file is read in the background, without holding up input
- [x] Brackets and quotes are closed as they are typed: `(`, `[`, `{`, `"`
  and `'` get their closing one, with the cursor between. Typing the
  closing one yourself moves over the one that was put in instead of
  adding a second; Backspace takes an empty pair together. Not inside
  strings or comments, not in front of text, and no apostrophes: `'` after
  a letter is left alone, and in Rust always
- [x] Three quotes in Python get three closing ones
- [x] Enter goes one level deeper after an opening bracket, and in Python
  after a colon, also when a comment follows it; between a bracket and its
  closing one, the closing one goes on a line of its own below. A level is
  what the lines around use: a tab, or 2 to 8 spaces
- [x] A closing bracket typed at the start of a line goes back to the
  indentation of the line its partner is on. If the editor put that
  bracket in itself further down, the one typed is that one: a block is
  closed once
- [x] Ctrl+/ makes comments of the selected lines, or of the cursor's line,
  and code again if they all are comments: `//` in Rust, C and JSON, `#` in
  Python, `<!-- -->` in Markdown. The signs go in one column, blank lines
  are passed over, and what was selected stays selected
- [x] The bracket at the cursor is picked out together with its partner,
  across lines; brackets in strings and comments are not taken for code. A
  bracket in code that has no partner is picked out in red
- [x] Tab puts in one level of what the file is indented with: a tab, or
  spaces up to the next stop. Over a selection within one line it takes
  the selection's place
- [x] Backspace takes a whole level while only blanks are before the
  cursor on its line: spaces back to the stop before, or one tab
- [x] Tab with lines selected puts one level in front of each, Shift+Tab
  takes one off, and Shift+Tab with only a cursor does so for its line.
  Lines keep their places to each other, empty lines stay empty, and what
  was selected stays selected
- [x] `(`, `[`, `{`, `"` or `'` typed while something is selected goes
  around it, and the selection stays, so that a second one can go around
  the first
- [x] Each of these is undone by one Ctrl+Z together with the key that
  caused it. A Tab at the cursor counts as typing and a level taken by
  Backspace as part of a run of Backspaces, as those keys always did; lines
  moved a level and what goes around a selection are steps of their own
- [x] The typing help keeps up in big files: 13 to 100 µs a key in 34 MB,
  and 5 to 10 ms, once, for a bracket whose partner is too far off to find
- [x] Two themes, light and dark, switched with Ctrl+T. Every colour of
  the window belongs to the theme: text, tabs, file tree, line numbers,
  scroll bars, status line
- [x] A theme file the user can edit changes any of the 46 colours of
  either theme: `minicode/themes` under `~/.config`, or `--themes FILE`.
  It names only what should differ; `--print-themes` prints the built-in
  themes as a file to start from
- [x] The theme file is read at the start and again at every switch, so
  an edit shows after Ctrl+T twice
- [x] A theme file with a wrong line is not used: the built-in themes
  take its place and the status line names the line and what is wrong with
  it, at the start and at every switch. A file that is not there is no
  error
- [x] The theme in use is remembered for the next start, whatever is
  opened then; it is written down at the switch, not at quitting
  (`--settings FILE` says where)
- [x] Script mode with screenshots (`--script`), for running without a
  keyboard, including held mouse drags

## Found along the way, not fixed yet

Gaps that showed up while building the above. The three under "Do first"
are the ones to do before anything else.

### Do first

- [ ] A tab closed without saving cannot be brought back, and its undo
  history goes with it
- [ ] Undo does not put the scroll position back, only the cursor, which is
  brought into view
- [ ] No Open inside the editor. A file comes in through the tree or the
  command line, so one outside the tree's folder can only be named on the
  command line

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
- [ ] After a change to the whole of a big text has been undone (Ctrl+/ or
  Tab on every line of 34 MB), the next edit or two take about 2 ms each
  instead of microseconds, whichever key it is. Where the time goes was
  not looked into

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

### Syntax colouring

- [ ] No bold or italic: the font has one weight, so headings and strong
  and emphasised text in Markdown differ by colour only
- [ ] Colouring cannot be switched off, and the language cannot be chosen
  by hand for a file whose name does not tell it
- [ ] Only the five languages. C++ files are not coloured (not as C
  either, which would get its raw strings wrong); nor are shell scripts,
  TOML, YAML, HTML and the rest
- [ ] Names are coloured by simple signs, not by what they mean: a name
  before `(` is a function, a capitalised one a type. Nothing is known
  about what a name refers to
- [ ] Inside Python's f-strings the `{}` parts are coloured as string
- [ ] Markdown: a heading written with `===` or `---` under it is not
  coloured, emphasis and links are found within one line only, and code
  blocks made by indenting are not seen as code
- [ ] JSON: a member name whose colon is on the next line is coloured as a
  value; mismatched brackets and missing commas are not marked
- [ ] The most a key can cost: a comment opened far up and a jump to the
  end straight after, before the background work has got there, reads
  everything between (about 60 ms for 15 MB, 1.4 s for 354 MB)
- [ ] A line of several megabytes is read whole for every frame it is in
  view, about 3 ms a megabyte

### Themes

- [ ] The theme file is not watched: a change shows at the next switch or
  start. Nothing checks that a theme of the user's can be read (text in
  the colour of its background is accepted)
- [ ] Two themes with fixed names. No third, and no following the
  desktop's own light or dark setting
- [ ] A colour is `#RRGGBB` or `#RGB` only: no names such as `red`
- [ ] A warning about the theme file that is longer than the window is
  wide is cut off, like every note; the line number and the reason come
  first
- [ ] With two windows open, the one switched last decides the theme of
  the next start

### Typing help

- [ ] Nothing goes back a level by itself after `return`, `break` or
  `pass`; that is one Backspace
- [ ] What a level is, is read off the 200 lines either side of the
  cursor. Where two sizes of step are equally common there (lines of four
  spaces, and as many lines continued two further in), the smaller one is
  taken
- [ ] Delete does not take a level, only Backspace does. Tab behind text
  goes to the next stop rather than lining up with anything above
- [ ] Tabs or spaces, and how many, are read off the file and cannot be
  set; a tab is always shown four columns wide
- [ ] Nothing on screen tells a tab from spaces, so what an indentation is
  made of shows only when the cursor moves through it
- [ ] With lines selected, what a level is is asked once, around the first
  of them, and used for all (a line that starts with a tab gets a tab
  regardless); with several cursors it is asked at the first
- [ ] Tab, Shift+Tab and Ctrl+/ rewrite their lines as one edit, during
  which the window does not answer: 0.1 ms for 1,000 lines, but 0.17 to
  0.29 s for all 1.7 million lines of a 34 MB file
- [ ] A bracket's partner is looked for within 1 MB of it, and not at all
  in a line longer than that; further off, nothing is picked out, and a
  closing bracket typed there gives up one level instead of lining up
- [ ] A bracket or quote goes around a selection in every file, also in
  plain text and inside strings and comments, where nothing is closed
  otherwise; to replace the selection with one, delete it first. A closing
  bracket, a backtick and `<` replace it as any character does
- [ ] `'` is never closed in Rust, and a quote typed before text is not
  closed, so `'tis` and `"quoted` are typed in full
- [ ] A closing bracket takes the indentation of the line its partner is
  on, which is not where the statement starts when a condition runs over
  several lines
- [ ] In a file of a language not known here, brackets are closed and
  paired inside its strings and comments too. Ctrl+/ does nothing there:
  no comment sign is known, and none can be set
- [ ] Ctrl+/ comments by line only: no `/* */` around a selection, and
  lines in a Markdown code block get Markdown's `<!-- -->`
- [ ] Ctrl+/ is the key that types `/` without Shift, as on a US keyboard.
  On layouts where `/` needs Shift it is not reachable; the keypad's `/`
  with Ctrl works everywhere
- [ ] None of it can be switched off, and text that an input method types
  several characters at a time gets no help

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
- [ ] A demo script whose output is cut short (`demo/indent.sh | head`)
  stops half way and leaves its Xvfb running and its folder in `scratch/`
- [ ] A single line of many megabytes is slow to draw far to the right, and
  a file is read into memory whole

## Planned

The five named for the project:

- [x] Tabs: several files open, switch, close, unsaved marker
- [ ] Tabs: reorder by dragging
- [x] File tree: a side panel showing a folder, open files from it
- [x] Syntax colouring: Rust, C, Python, JSON, Markdown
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
- [ ] Remember the window's size and the zoom between runs (the settings
  file that remembers the theme is the place for them)

Smaller things:

- [ ] More characters in the font (accented Latin letters first), bold for
  colouring
- [x] Dark theme, colour settings
- [x] Bracket matching, comment/uncomment
- [x] Brackets and quotes closed or put around a selection, new lines
  indented, Tab and Backspace by the level, indent and outdent lines
- [ ] Settings for what is now fixed or read off the file: tabs or spaces
  and how many, the width a tab is shown at, the typing help and the
  colouring on or off
- [ ] Duplicate and move lines
- [ ] Show spaces, tabs and line ends; convert line ends and encoding; read
  UTF-16 files
- [ ] Word wrap
- [ ] Insert/overwrite mode, middle-click paste, dragging selected text to
  move it
- [ ] Right-click menu, menu bar or command palette
- [ ] Faster very long single lines; files larger than memory
