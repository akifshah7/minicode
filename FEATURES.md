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
- [x] What that question and the one before quitting say fits the status
  line at zoom 2 in the window as it opens, 1000 pixels wide: what to
  press comes first and the file's name last, so a name too long for the
  line loses its end and the keys are still all there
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
- [x] A button held where it went down is a click however long it is
  held, also at the right edge of the text and on the line cut off at the
  bottom: it selects nothing and scrolls nothing until the mouse leaves
  the half character it was pressed on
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
- [x] So does the view: undo shows the lines and columns that were in
  view before the step, and redo those that were in view after it,
  wherever the view has been moved to since. If the cursor was out of
  view then, the view goes to the cursor instead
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
- [x] A file with line ends of both kinds keeps each as it is, and new line
  breaks get the kind most of the file has: a Windows file with a stray
  Unix line is saved as a Windows file. The status line says `CRLF (mixed)`
  or `LF (mixed)`. No CR is a character in the text any more, so End, a
  click past the end of a line and the search treat every line alike
- [x] UTF-16 files with a byte order mark, in either byte order, open as
  text and are saved as UTF-16 in the same order with the mark; the
  status line says `UTF-16 LE` or `UTF-16 BE`. Line ends are kept and
  converted as in other files, and find in the whole folder searches
  them. One that is not valid UTF-16 is refused with the reason instead
  of being opened with something made up
- [x] Accented letters are drawn: the font has every printable character
  of Latin-1 (`é è ü ñ ç ß å ø É Ö`, `¿ ¡ « » £ § ° ± ½` and the rest), where it had
  ASCII only and drew a box for each. A Latin-1 file is shown as it
  reads and saved a byte a character, as it was; so are these letters in
  a UTF-8 file, in file names, the find bar and the results
- [x] A click on `LF` or `CRLF` in the status line converts the whole
  file: one with both kinds gets the kind most of it has, one of a single
  kind gets the other. It is one step of undo, the tab is marked unsaved,
  and the file changes on disk at the next save. In a text without a line
  break it sets what new lines get
- [x] A big file opens right away: one over 8 MB has its tab after 2 ms,
  with its first megabyte, and the rest is read beside the window,
  which scrolls and takes keys meanwhile. The status line says
  `big.rs (reading, 37%)`. 390 MB (14.85 million lines) were all there
  0.6 to 0.8 s after the start, with frames of 13 ms at most while they
  were read and 11 ms at most afterwards, wherever in the text, and
  425 MB of memory where reading at once took twice the file
- [x] Until all of a file is there it cannot be edited or saved, and the
  status line says so; a place asked for meanwhile (by the session, by
  Ctrl+G, by a line of find in the whole folder) is gone to when the
  file has been read that far. A file that turns out to be no text
  loses its tab with the reason
- [x] `minicode -` reads standard input, as a text without a name:
  `git log | minicode -`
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
  the middle of a long comment or string: at once where no more than
  2 MB has to be read for them, and otherwise a moment later, without
  the jump waiting for it
- [x] No frame reads more than 2 MB for colours, whatever was edited
  above the view. In 30 MB with the end in view, the frame after a
  replace all of 480,000 hits takes 6 ms where it took 64 ms, and the
  one after a comment is opened in the other pane, at the start, 11 ms
  where it took 107 ms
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
- [x] A theme file the user can edit changes any of the 50 colours of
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
- [x] Find in the current file: Ctrl+F opens a bar under the text, and
  every place where its text occurs is marked as it is typed. The bar
  says which hit the cursor is at and how many there are ("3 of 17"), or
  "No results"
- [x] Enter and Shift+Enter in the bar, and F3 and Shift+F3 anywhere, go
  to the next hit and the one before, round the ends of the text. The
  hit is selected, and one that is out of view is brought to the middle
  of it
- [x] Match case and whole word, by a click on them or Alt+C and Alt+W.
  Without match case, letters of any alphabet are found in either case
- [x] The text can be edited while the bar is open (a click in the text
  takes the keys there): the marks and the count follow every edit
- [x] Ctrl+F with something selected in one line asks for that. Esc
  closes the bar, which keeps its text and options for the next time
- [x] Find stays quick in big files: in 30 MB a key in the bar takes
  0.3 ms on average and the frame after it 0.5 ms, about 1 ms each at
  most; the file is searched between keys in slices of under 4 ms, 50 to
  140 ms for all of it, and the hits in view are marked without waiting
  for that
- [x] Replace in the find bar: Ctrl+H opens it with a second row, Tab
  goes to the box for what a hit is replaced with. Enter there, or
  "Replace", replaces the hit the cursor is at and goes to the next
- [x] Replace all, by Ctrl+Alt+Enter or its button: every hit, as one
  step of undo however many there are. Ctrl+Z, Ctrl+Y and Ctrl+Shift+Z
  work from the bar
- [x] Patterns, with "Regex" on (Alt+R or a click), by an engine written
  here: sets (`[a-z]`, `[^"]`, `\d`, `\w`, `\s`), groups, `|`, `^`, `$`,
  `\b`, the repeats `*`, `+`, `?`, `{3}`, `{2,}`, `{2,5}` and their lazy
  forms. Hits can be empty (`^`) and can run over line breaks. Match
  case and whole word work with them
- [x] `$1` to `$99` in what replaces a hit of a pattern are what its
  groups took, `$0` the whole hit, `\n` a line break
- [x] A pattern that cannot be read says what is wrong in the bar, where
  the count stands (`( is not closed`), and nothing is found or replaced
- [x] No pattern takes more than one pass over the text for a hit:
  `(a+)+b` over one line of 5 MB of `a` is answered in 0.3 to 0.6 s
- [x] Replace all stays quick in big files: in 30 MB, 480,000 hits of a
  word are replaced 0.1 s after the key and 120,000 hits of a pattern
  with groups 0.2 s after it, in slices of 4 to 6 ms at most between
  which the window answers; any key stops it with nothing changed
- [x] Find in the whole folder: Ctrl+Shift+F opens a panel above the
  status line, and Enter in its box searches the files under the folder
  of the file tree, with match case, whole word and patterns as in the
  find bar (the same keys and clicks). A pattern that cannot be read
  says why beside the box
- [x] It looks in the files the quick opener offers: not in `.git`, not
  in what `.gitignore` files and the repository's `info/exclude` name,
  not in folders marked as caches, as cargo's `target` is. One walk
  through the folder serves both. "Ignored files" (Alt+I, or a click)
  takes all of that in and searches again; it is off at every start.
  The line that sums up says what was left out
- [x] A files box under the search box names the files to look in:
  `*.rs, !tests/`. The rules are written as in a `.gitignore`, with
  commas between them; `!` leaves out, and what is left out stays out.
  A folder left out is not gone into and a file not named is not read
- [x] A filter that cannot be read says what is wrong beside its box as
  it is typed (`"src/[a-m": [ is not closed`), and Enter searches
  nothing and says so in the status line. One that names no file says
  how many files were outside it
- [x] The files box is remembered between runs: what the folder was last
  searched with is in the box at the next start (kept in the settings
  file, beside the theme)
- [x] It answers quickly where `target` and `.git` are big: in a folder
  of 20,038 files with 55,000 more in those two, a word is found in
  0.13 to 0.27 s, against 0.46 to 0.63 s with "Ignored files" on, and
  in 0.10 to 0.16 s with `*.rs, !tests/`; in this repository in 11 to
  17 ms, against 66 to 97 ms
- [x] What is found is listed by file: the file's path and how many hits
  it has, then every line with a hit, with its number and its text, the
  hits marked. A line under the box sums up: how many hits in how many
  files, how many files were searched
- [x] Enter or a click on a line opens the file in a tab (the one that
  has it, or a new one) with the hit selected and in view. F4 and
  Shift+F4 go to the next line and the one before from anywhere
- [x] Binary files (a zero byte), files and folders that may
  not be read, and files over 256 MB are left out and counted in that
  line ("left out: 2 binary, 1 unreadable"). A link back up the tree is
  not followed round and round; pipes and devices are not opened
- [x] The window keeps working while a folder is searched: a thread of
  its own does it. In a folder with a file of 30 MB, a word is found in
  0.1 to 0.15 s and a pattern that has to read every character in 1.1
  to 1.45 s, and the frames drawn meanwhile take about 1 ms at most;
  typing, tabs and the
  list work the whole time. A new search, Esc or the cross stops it
- [x] A file that is open in a tab is searched as it is there, with what
  was typed and not saved. A file that was edited after the search is
  opened at the line, and the status line says that it has changed
- [x] The list can be long: a file's lines fold away with a click on its
  row, the wheel and a scroll bar move the list, and the keys go
  through it (Down from a box, or Tab, which goes round the box, the
  files box and the list; arrows, Page Up and Down, Home, End). Of a
  file with more than 1,000 lines with hits the first 1,000 are listed
  and all the hits counted
- [x] Quick opener: Ctrl+P hangs a box below the tab bar, and a few
  letters of a file's path typed into it (`apprs` for
  `src/app/results.rs`) list the files below the folder of the file tree
  that have those letters in that order, the best match first, with the
  letters picked out. A space separates words that may be anywhere in
  the path
- [x] Up, Down, Page Up, Page Down, Ctrl+Home and Ctrl+End pick a file,
  Enter or a click opens it: in a new tab, or in the tab that has it
  already, as it is there. Esc or a click beside the opener closes it
- [x] Go to line: Ctrl+G, or `:120` typed into the opener, goes to that
  line of the text in front, and `apprs:120` opens the file at it. A
  number that is past the end or 0, and what is no number, is said
  under the box (`There is no line 640: sample.rs has 108 lines`,
  `"12th" is not a line number`), and Enter leaves everything as it is
- [x] The opener does not offer what git ignores: `.git` itself, what
  the `.gitignore` files in the folder, below it and above it name,
  what the repository's `info/exclude` names, and folders marked as
  caches the way cargo marks `target`. It says how much it left out
- [x] It answers at once in a big folder: with 20,038 files to open
  beside 55,000 in `target` and `.git`, the list is complete 24 to 59 ms
  after Ctrl+P and a key takes 1 to 3 ms on average, 14 ms at the most.
  A thread lists the folder, again at every opening; the list from the
  time before is offered meanwhile
- [x] A second cursor, and more: a click with Ctrl held adds a cursor
  to those that are there. What is typed goes in at every cursor, and
  Backspace, Delete, Enter, the arrow keys and the rest of the keys work
  at all of them. The status line says how many there are
- [x] Ctrl with a double click adds a word, with a triple click or on a
  line number a line, and dragged a selection; typing takes the place of
  everything selected
- [x] Cursors that come to the same place become one, as when one is at
  the end of a line, one at the start of the next, and Backspace is
  pressed. Selections that grow until they overlap, or only touch,
  become one selection. What is typed then goes in once
- [x] Ctrl+Alt+Down adds a cursor on the line below every cursor, in
  the same column, and Ctrl+Alt+Up on the line above: pressed four
  times, a column of five to type into
- [x] On a line that does not reach the column the new cursor is at the
  end of the line, and the one after it, on a longer line, is in the
  column again. Past the last line and the first nothing is added, and
  no two cursors are ever in one place, however often the key is pressed
- [x] Ctrl+D adds the next place with what is selected: a selection
  there too, brought into view, and round the end of the text to the
  start. The status line says when there is no place left
- [x] Ctrl+D with nothing selected takes the word at the cursor, and from
  then on only places where it is a word of its own: `count`, not
  `recount`. Text selected by hand is taken wherever it is
- [x] Ctrl+D never takes a place that runs into a selection or touches
  one: with `aa` selected in `aaaa` nothing is added, in `aaaaa` the `aa`
  at the end
- [x] Ctrl+D stays quick in big files: in 30 MB, 10 to 14 ms to a place
  15 MB on and 22 to 28 ms to find that there is none
- [x] Copy and cut with nothing selected take the line of every cursor,
  each line once: two cursors in one line cut that line and no other,
  and it is pasted back once
- [x] Lines cut at several cursors and pasted straight back go where
  they were, each cursor getting its own; lines copied at several
  cursors and pasted at as many go one to each
- [x] Alt+Down moves the line of the cursor one line down, Alt+Up one
  line up; with lines selected, all of them. The cursor and what is
  selected go with the line. At the first or the last line it stays
  where it is, and the status line says so
- [x] A line with several cursors on it moves once. Cursors on lines
  that follow each other move those lines together; cursors that are
  apart each move their own line, and none moves when one of them is
  at the edge, so Alt+Up after Alt+Down gives the text that was there
- [x] Moving lines stays quick in big files: in 30 MB, under 0.1 ms for
  one line or for a block of any size, 6 to 8 ms for 1,000 lines apart
- [x] Ctrl+Shift+D copies the line of the cursor below itself, and with
  lines selected all of them; the cursor and what is selected are in
  the copy. Pressed again it makes another, and each press is one step
  of undo
- [x] A line with several cursors on it is copied once. Cursors on
  lines that follow each other give those lines once more under the
  last of them; cursors that are apart each get their line under itself
- [x] Copying lines stays quick in big files: in 30 MB, under 0.1 ms
  for one line or for a block of any size, which shares its memory with
  the lines it was copied from; 3 to 4 ms for 1,000 lines apart
- [x] One Ctrl+Z takes a step back at every cursor, and puts the cursors
  back
- [x] The view stays with the cursor that was put last, so a second
  cursor can be far from the first: neither the click nor the typing
  moves the view away from it
- [x] Esc, or a click without Ctrl, goes back to one cursor; Esc keeps
  the one that was put last
- [x] Two panes: Ctrl+\ splits the window into two panes side by side,
  and Ctrl+\ again makes it whole, with the pane that had the keys and
  the file it shows. Each pane has its own row of tabs, its own
  cursors, selections and scroll position, its own line numbers and
  scroll bars; the new pane starts as the one it was split from, on
  the same file
- [x] A file for each pane: a click on a tab in a pane's row, Ctrl+Tab,
  Ctrl+N, and a file opened from the tree, the quick opener or the
  results panel change the file of the pane that has the keys and leave
  the other pane as it is. The row of the other pane takes a click too,
  which gives that pane the keys; each row scrolls by itself
- [x] One pane has the keys: its cursor line is picked out, and the
  cursors of the other pane are paler and do not blink. F6 or a click
  in the other pane gives it the keys; the wheel moves the pane the
  mouse is over without that
- [x] What is typed in one pane shows in the other at once, and the
  other pane stays where it is in the text: lines put in above it move
  its line numbers, not what it shows, and its cursor stays with its
  character, also when several cursors type around it
- [x] The other pane stays on its text whatever changes it, also among
  lines that are the same: typing and deleting at several cursors,
  every hit replaced, lines copied, moved, indented and made comments,
  and undo and redo of any of that. Text that undo brings back has the
  other pane's cursors, selections and scroll position where they were
  in it
- [x] A file that both panes have shown has a place in each, and a pane
  that comes back to it finds its own; a file that only one pane has
  shown has the one place, wherever it is shown next
- [x] Undo and redo work from either pane, on the one history of the
  file; the find bar searches the file of the pane that has the keys,
  and marks its hits in the other pane too when that shows the same
  file
- [x] Two panes keep up in big files: in 30 MB with one pane at the
  start and one at the end, a frame with both takes 0.5 to 0.9 ms on
  average while typing in either, 1.7 ms at most, and reads under 4 KB
- [x] Minimap: down the right edge of the text of every pane, before
  the scroll bar, the whole file drawn small, a pixel a character, the
  first 80 columns of every line in the colours the text has, with the
  part that is on screen marked; the mark goes with the view
- [x] The minimap shows all of the file at all times: two rows of
  pixels a line while the lines fit like that, one row while they fit
  like that, and in a longer file as many lines to a row as it takes,
  of which up to four are shown
- [x] A click in the minimap brings that part of the file to the middle
  of the screen; the mark can be dragged, from where it is without a
  jump, and goes on with the mouse outside the minimap; the cursor
  stays where it is. In the other pane the click gives that pane the
  keys, and the wheel over a minimap moves its text
- [x] What is typed is in the minimap with the next frame; lines that
  all moved, as after Enter in a long file, follow within a few
  milliseconds. Each pane has the minimap of the file it shows, and
  both follow an edit of a file they both show
- [x] The minimap keeps up in big files: a frame while typing takes
  0.27 to 0.38 ms on average from 2,000 lines to 30 MB (0.22 to 0.30 ms
  without it), a frame after Enter 0.31 to 0.46 ms (0.17 to 0.23 ms),
  and the first frame of a file 1.6 to 3.3 ms (0.8 to 1.1 ms)
- [x] A pane with under 100 pixels for its text has no minimap, and one
  with under 405 a narrower one, a fifth of that room
- [x] Script mode with screenshots (`--script`), for running without a
  keyboard, including held mouse drags

## Found along the way, not fixed yet

Gaps that showed up while building the above. The two under "Do first"
are the ones to do before anything else; the two under "Found while
find was built" are the ones that were put off in that round.

### Do first

- [ ] A tab closed without saving cannot be brought back, and its undo
  history goes with it
- [ ] No Open inside the editor. A file comes in through the tree or the
  command line, so one outside the tree's folder can only be named on the
  command line

### Found while find was built

Two that came up while find, replace, find in the whole folder and the
quick opener were built, and were put off. The gaps of each of those are
further down, under its name. A third, the slow frame after a replace
all with the end of a long file in view, went when frames stopped
reading more than 2 MB for colours.

- [ ] The count of a pattern such as `a+b|a` never finishes over
  megabytes of `a` in one line. The time a pattern takes is bounded for
  each hit, not for all of them: this one finds a short hit, reads far
  ahead for a longer one that is not there, and reads that far again
  after every hit. The window keeps answering, but the count does not
  get to its end; on lines of ordinary length it is nothing. In find in
  the whole folder such a pattern holds up every file after it, until
  the search is stopped
- [ ] A file that git ignores cannot be opened from the quick opener: it
  is not in the list, and the opener has no option to take ignored
  files in, as find in the whole folder has with "Ignored files". The
  file tree opens it, and so does a line found with that option on

### Tabs and files

- [ ] Tabs cannot be reordered, and nothing shows that more tabs lie beyond
  the edge of the bar except a tab cut off there
- [ ] Tabs show the file name only: two files of the same name in different
  folders look alike, and so do several unnamed texts (all "untitled")
- [ ] No Save All. With unsaved changes in several tabs, each is saved in
  turn; quitting discards all of them or none
- [ ] The question before a tab with unsaved changes is closed takes only
  Ctrl+W, the cross or Ctrl+S for an answer. Esc and a click on the
  question withdraw it without a word, and `n` or Enter withdraw it and
  are typed into the text
- [ ] Clicks on the cross of an unsaved tab that follow each other fast
  never close it, however many: each one after the first is part of a
  double click and only asks again. A click after a pause closes it
- [ ] That question is still cut off before its end at zoom 3 and 4, and
  at zoom 2 in a window under some 800 pixels wide
- [ ] A save does not look at the file on disk first, and nothing
  notices that a file changed there. Lines another program added to a
  file since it was opened, as to a log that is still being written,
  are gone after Ctrl+S: the file is replaced by the text in the tab
  (`Saved app.log (15 bytes)` over a file that had grown to 49), without
  a question or a word. There is no reload either: the lines that were
  added are seen only when the tab is closed and the file opened again
- [ ] The file name prompt is a bare line: no completion of names, no list
  of files, no selecting within it, no undo
- [ ] A writable file in a folder that allows no new files cannot be saved,
  the price of never writing a file in place
- [ ] A CR without an LF is not a line end but a character of its line,
  so a file from an old Mac, with CRs only, is one long line
- [ ] Line ends are converted with the mouse only: there is no key for
  it, and no palette or menu to pick the kind from, so a mixed file
  that is to get the kind fewer of its lines have takes two clicks
  (in the same place). A click converts at once, without a question; a
  double click converts twice, which leaves a file of one kind as it
  was. While a long message of something else has their place in the
  status line, the words cannot be clicked

### Big files

- [ ] The big case was only ever a pipe: nothing over 40 MB may be
  written on this machine, so no file of several hundred megabytes was
  read from a disk, warm or cold. A 35 MB file on disk and 390 MB
  through a pipe go the same way from the thread that reads on; how
  long a cold disk takes was not measured
- [ ] Saving is still done on the window's thread: 50 ms for 35 MB, and
  several hundred megabytes for as long as the disk takes, not measured
- [ ] A file cannot be edited before all of it has been read, however
  much of it is on screen
- [ ] The text is in memory whole, 425 MB for a file of 390 MB: a file
  larger than memory cannot be opened
- [ ] Which files count as big is fixed at 8 MB, and a megabyte is read
  at once whatever the disk
- [ ] While a file is read, its last line may be half a line, Ctrl+End
  goes to the end so far, and the room for the line numbers is a guess
  from the lines so far, which can be a digit out. A pipe has no size
  to guess from: there the text moves a cell to the right with every
  digit more
- [ ] A file that turns out not to be UTF-8 far into it becomes Latin-1
  under the cursor: line and column stay, a selection and further
  cursors do not
- [ ] Text from a pipe is "untitled" and unsaved, so quitting asks first;
  of two `-` the second is left out; and what a pipe still has to say
  when its tab is closed is read until its next part and dropped
- [ ] Five pictures of earlier demos are not what they were: in
  `colours/14` to `17` and `quick-open/13` the minimap of a 30 MB file
  is drawn from what the colouring had read at that moment, which is
  now more, since a jump is followed by ticks where it used to be one
  long frame. Both runs made after the change gave the same pictures
- [ ] `demo/colours.sh` says a key in the 30 MB file reads at most
  5.9 KB; DESIGN.md says 4.1 KB in two places. The build before this
  round says 5.9 KB as well, so the number in the text was out of date
  already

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
- [ ] A view more than 2 MB ahead of where the reading for colours has
  got to is drawn plain at first (in a file just opened), or with the
  colours of before an edit far up (a comment opened and a jump to the
  end straight after, or opened in one pane while the other shows the
  end), and again in colour when the reading is there: after about
  60 ms for 15 MB and 1.1 to 1.5 s for 354 MB. The frame no longer
  waits that long. Until then the typing help there treats the line as
  plain text and no bracket is picked out
- [ ] A line of several megabytes is read whole for every frame it is in
  view, about 3 ms a megabyte

### Find

- [ ] A pattern has no `\1`, no lookahead and lookbehind, no named
  groups and no `(?i)`; `\d` is the ten digits of ASCII only
- [ ] A pattern that has to go over every character takes 0.2 to 1.3 s
  for 30 MB (`\d+`, `\w+`, `.*total.*`), against 0.05 to 0.1 s for text
  and for patterns whose hits all start alike
- [ ] A hit of a pattern takes 16 bytes of memory, twice what a hit of
  text takes
- [ ] A slice of the search for text takes up to 4.5 ms where it was
  measured at 3.5: for a word that is no longer in the file while its
  rarest letter is everywhere, as `total` is after every `total` was
  replaced
- [ ] Replace keeps no case (`Total` becomes `sum`), does not work
  within a selection or across files, and shows nothing of what a hit
  would become before it is replaced
- [ ] The row for replacing goes when the bar is closed; Ctrl+H brings
  it back, with what was in its box
- [ ] In a bar under 36 cells wide the count is squeezed, and under 44
  the arrow for the second row is left out
- [ ] Nothing in the scroll bar shows where the hits are, and going
  round the end of the text is not announced
- [ ] The bar's text cannot be selected in part (only all of it, with
  Ctrl+A), has no undo of its own, and earlier searches are not
  remembered. The bar is not part of the session
- [ ] While the bar has the keys, the keys that move the text's cursor
  do nothing; a click in the text or Esc comes first
- [ ] With the bar open, the first Esc closes it and only the second
  drops a selection
- [ ] No search within what is selected, and Ctrl+F always takes a
  selection of one line as what to look for
- [ ] Only the tab in front is searched. Coming back to a tab searches
  it again from the top (0.05 to 0.14 s for 30 MB)
- [ ] A hit takes 8 bytes of memory, so a single blank looked for in
  30 MB (8 million hits) takes 64 MB and 0.25 s, and each edit made
  then about 2 ms. Past 10 million hits the search stops: the count ends
  in `+` and Enter goes round among those found
- [ ] Without match case, a letter is found in its other case only if
  both are equally long in UTF-8, which leaves out a few (the Kelvin
  sign for `k`, `ẞ` for `ß`); accents always matter
- [ ] Alt+C, Alt+W, Alt+R and Ctrl+Alt+Enter were only tried under
  Xvfb; a desktop that keeps them for itself would leave the clicks

### Find in the whole folder

- [ ] What is ignored comes from git's files only: no setting for it,
  `core.excludesFile` is not read, `[[:alpha:]]` in a rule is not
  understood. "Ignored files" takes in all of it at once, `.git` too;
  it cannot take in `target` and leave `.git` out, other than with the
  files box (`!.git/`)
- [ ] The files box is one for all folders, not one for each, and the
  option beside it is not remembered. It is kept when a search is made
  with it, not as it is typed
- [ ] In the files box, the braces of other programs (`*.{rs,md}`) are
  refused with a note on how to write it, not understood; capitals are
  not small letters; and the order of the rules means nothing, where in
  a `.gitignore` the last one wins
- [ ] A filter does not make the walk through the folder shorter, only
  the reading: `/packages/billing` in the folder of 20,000 files still
  takes 42 to 47 ms, most of it going through the other packages
- [ ] A file that is open in a tab is not searched if it is ignored or
  outside the filter
- [ ] No replacing across files
- [ ] The search starts at Enter, not as the box is typed into, and the
  list is not kept up to date afterwards: a file edited or saved since
  is opened at the line with that number, with a note, not at the hit
- [ ] At most 1,000 lines of one file are listed, and at 20,000 lines in
  all the search stops and says that there may be more
- [ ] A file is read whole: one of 250 MB takes about twice that in
  memory while it is searched, and one over 256 MB is left out
- [ ] A file open in a tab is searched only if it is below the folder,
  and a text without a file not at all. A file reached through two
  links is listed twice
- [ ] A file open in a tab that is also in the folder under a link with
  another name (`current.log` for `real.log`) is searched under that
  name as it is on disk, not as it is in the tab: only a name that some
  tab has is followed to its file. With unsaved changes the two lists
  of its hits differ, and the lines under the link's name are the old
  ones. A link with the file's own name is searched as the tab has it
- [ ] The panel cannot be made higher or lower, a line too long for it
  is cut at its edge, and its results, like its search box and its
  options, are forgotten when minicode quits
- [ ] A hit that runs over a line break is marked to the end of its
  first line only
- [ ] The summing-up line is cut at the panel's edge when much was left
  out, which with a filter and a `.gitignore` is the usual case in a
  window 1,000 pixels wide; what the filter left out comes first. What
  is wrong with a filter is cut too, beside its box, and is in full in
  the status line only after Enter
- [ ] Ctrl+Shift+F, F4 and Alt+I were only tried under Xvfb

### Quick opener and go to line

- [ ] Every key looks through all the files again, in one go, on the
  window's thread: 1 to 14 ms with 20,000 files, 17 to 57 ms with
  200,000. At most 500,000 files are listed
- [ ] What to leave out comes from git's files only. There is no setting
  for it, git's own list for the user (`core.excludesFile`) is not
  read, and `[[:alpha:]]` in a rule is not understood
- [ ] A file that is open in a tab but not below the folder is not in
  the opener's list; its tab is the way to it
- [ ] Nothing shows which of the files listed are open in a tab, and
  with nothing typed the files come in the order of the tree, not the
  last used first
- [ ] A line number takes no column (`:120:8`), and a file with a colon
  in its name cannot be asked for with the colon
- [ ] Letters that are far apart still count as found, so a word of a
  few common letters lists hundreds of files after the good ones
- [ ] The line under the box is cut at the edge of the box when much was
  left out, a path too long for its row ends in three dots, and what
  was typed is forgotten when the opener closes
- [ ] Ctrl+P and Ctrl+G with real keys were only tried under Xvfb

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

### Several cursors

- [ ] No selection by columns: Ctrl+Alt+Down and Up add bare cursors,
  also under a cursor that has something selected
- [ ] Two cursors of one line that come to the end of the same shorter
  line are one from there on, in the column of the first
- [ ] A cursor that was added cannot be taken back by a key: Ctrl+Z
  undoes edits, not cursors
- [ ] Ctrl+D: the case must match, and whether only whole words are
  taken goes by how it began, with no option for either. A place cannot
  be passed over to get the one after it, the last one cannot be given
  back, and there is no key for all places at once
- [ ] Ctrl+D looks for the text of the selection put last; the others
  may hold other text
- [ ] Of text that repeats without a gap (`aa` in `aaaa`, `--` in a
  line of `-`), Ctrl+D cannot take every place: it leaves a character
  between those it takes, since a place right beside a selection would
  become one with it
- [ ] Ctrl+D searches in one go, on the window's thread, as far as the
  next place: 22 to 28 ms for all of 30 MB; a longer text was not
  measured. With the keys in the find bar it does nothing
- [ ] One cursor of several cannot be taken away again. A Ctrl+click on
  it does nothing; Esc or a click without Ctrl leaves one, and the
  others have to be put again
- [ ] A Ctrl+click inside something selected adds nothing: the selection
  stays as it is
- [ ] Only the cursor put last is kept in view. Nothing shows that
  others are outside it but the count in the status line, which also
  gives the place of that one only
- [ ] Paste puts the whole clipboard in at every cursor, but for whole
  lines taken at as many cursors. What was copied from several
  selections is one text, a line for each, and is not shared out among
  the cursors again; nor is text from another program
- [ ] A last line without a line break that was cut at its own cursor
  goes back in above the line before it, as it does with one cursor
- [ ] A Shift+click, a hit of the find bar and go to line leave one
  cursor. The bracket at the cursor is picked out only while there is
  one
- [ ] The session keeps one cursor of several, the one put last
- [ ] Alt+Up and Down move nothing when one of several cursors is on
  the first or the last line: the others cannot be moved without it
- [ ] A line moved down past the empty line that ends a text becomes a
  last line without a line break, with the empty line above it; Alt+Up
  puts that right again
- [ ] Whole lines selected with their line breaks, the last of them
  empty, lose that empty line from the selection when they are moved to
  the very end of a text, and Alt+Up then leaves it behind
- [ ] Ctrl+Shift+D copies whole lines, also when only part of a line is
  selected: no key copies just what is selected. The copy goes below,
  with the cursors in it; none goes above, and Alt+Shift+Down and Up do
  nothing
- [ ] With the keys in the find bar Alt+Down and Up and Ctrl+Shift+D do
  nothing
- [ ] In a file with line ends of both kinds, lines that change places
  by Alt+Down and Up do not take their line ends along: of the two
  stretches the shorter one, and the line break between them, get the
  kind most of the file has. A copy made by Ctrl+Shift+D gets that kind
  too, whatever the line it copies has
- [ ] Ctrl+click with a real mouse, Ctrl+D, Ctrl+Shift+D, Alt+Down and
  Up and Ctrl+Alt+Down and Up
  were only tried under Xvfb. A desktop that keeps Ctrl+Alt+Up and Down
  for itself, as some do for changing workspaces, would leave the
  Ctrl+click

### Two panes

- [ ] The open files are one set for both panes, listed in both rows of
  tabs: closing a tab closes the file in both, and a pane that showed
  it goes to the tab that takes its place. A tab cannot be dragged
  from one row to the other
- [ ] Two panes and no more, side by side and never one above the other,
  each half the width: the line between them cannot be dragged
- [ ] The split is not part of the session: the next start has one pane,
  with the file and the place of the pane that had the keys
- [ ] The find bar searches one file, that of the pane with the keys;
  going to a pane with another file starts its search from the top
- [ ] The status line gives the place of the cursor of the pane that has
  the keys only, and so does the count of cursors
- [ ] Undo takes back the last step of the tab wherever it was made, and
  brings the pane it is pressed in to that place; there is no undo of
  what was done in one pane only
- [ ] A cursor of the other pane inside text that is replaced by other
  text (a selection typed over, a hit replaced) keeps its line and
  column in what came instead: its own text is gone
- [ ] Text that was deleted and that undo brings back has the other
  pane back in it only if that pane is still as the step left it. A
  cursor put on that spot since stays outside what comes back
- [ ] Ctrl+Z in a pane brings that pane's own cursor and view to the
  step it takes back, also when the other pane made the step
- [ ] A step of undo keeps 24 bytes for every place it changed: 11.5 MB
  for 480,000 hits replaced at once
- [ ] The bracket at the cursor is picked out in the pane that has the
  keys only
- [ ] While the find bar or the results panel has the keys, F6 does
  nothing; a click in a pane works
- [ ] Ctrl+\ is the key that types `\` by itself, as on a US keyboard.
  On layouts where `\` needs AltGr it is not reachable, and there is no
  other way to split
- [ ] Ctrl+\ and F6 with real keys, a click and the wheel in either pane
  were only tried under Xvfb

### Minimap

- [ ] There is no key and no setting to hide the minimap: every pane
  wide enough has it, and its text is 81 pixels narrower for it
- [ ] The minimap shows the text and the part on screen, not the
  cursor, what is selected, or the find bar's hits
- [ ] Of a line only the first 80 columns are in it, and it does not
  move sideways with the text
- [ ] Where lines share rows, a row shows at most four of its lines. In
  a file with 32 or more lines to a row (some 21,000 lines in a window
  700 high) those are lines the colouring has a mark on, one in 32, so
  a line that stands out among its neighbours may not be in the
  picture
- [ ] In such a file, the colours of the minimap follow an edit that
  changes what lines start inside of (a comment opened) only when the
  file has been read to its end again: at once in a window, in a script
  only after `hold`. And a file that was just opened is in it in the
  colour of plain text until it has been read
- [ ] Of a line longer than 4 KB the start is coloured as if it were
  the whole line
- [ ] Zoom does not make the minimap larger
- [ ] While the window is made taller or shorter, the minimap of a file
  of more than 512 lines is empty below what one frame makes, until the
  resizing pauses
- [ ] The mark has the colour of the scroll bar's thumb, thinned: the
  theme file has no name of its own for it
- [ ] The first frame of a file, and of a tab a pane comes to, reads up
  to 8,192 lines for the minimap: 1.6 to 3.3 ms where it took 0.8 to
  1.1 ms
- [ ] A click in the minimap and a drag of the mark were only tried by
  script and by test under Xvfb, never with a real mouse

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
- [ ] The font has ASCII and Latin-1 only; every other character is drawn
  as a hollow box (the text itself is kept intact). That goes for the
  euro sign, curly quotes and dashes, Greek and Cyrillic, and for an
  accent that is a character of its own after its letter
- [ ] A file that is not UTF-8 is always read as Latin-1. One written on
  Windows (Windows-1252) keeps every byte, but its euro sign, curly
  quotes and dashes, the bytes 80 to 9F, are boxes on screen
- [ ] That goes for a UTF-8 file that ends in half a character too, as
  a log does when it is opened while a character is being written to
  it: one byte missing at the very end and the whole file is Latin-1,
  with two wrong characters for every accented letter (`Ã¼` for `ü`)
  and `Latin-1` in the status line. It stays so until the tab is closed
  and the file opened again. A save writes the same bytes back, but a
  character typed meanwhile that Latin-1 has no byte for is saved as `?`
- [ ] UTF-16 without a byte order mark is refused as a binary file, and
  so is UTF-32, by name. A UTF-16 file with one broken character (half
  of a pair of two, or half a character at the end) is refused whole:
  it cannot be opened to be repaired
- [ ] A character typed or pasted into a Latin-1 file that Latin-1 has no
  byte for becomes `?` at once, without a word in the status line; and
  the encoding of a file cannot be changed
- [ ] Never run on a real desktop: every check was under Xvfb, with no
  window manager and no other program to exchange clipboard text with
- [ ] A demo script whose output is cut short (`demo/indent.sh | head`)
  stops half way and leaves its Xvfb running and its folder in `scratch/`
- [ ] What two demo scripts print cannot be compared whole with a run
  before: `demo/find-files.sh` counts the files of this repository, which
  grows, and `demo/file-cases.sh` counts saves before a kill, which
  depends on the moment. Their pictures are the same every run
- [ ] The test `leftovers_of_dead_saves_are_cleared_by_the_next_save`
  in `document.rs` failed once while the two panes were built and never
  again: not in seven runs of all the tests in a row afterwards. Why was
  not found. It counts on process number 1 being listed under `/proc`
- [ ] A click on the right half of the last whole column, or on the part
  of a column between it and the minimap, moves the view one column to the
  left of where it was: the cursor is put after that column, which counts
  as out of view. A second click on the same pixel is one character on
- [ ] A click on the line cut off at the bottom of the text puts the
  cursor on the line above it, the last whole one
- [ ] `cargo clippy` has two remarks on style, both in code older than
  the panes: an `if` in a `match` arm of `app.rs` and a `let ... else`
  in `tree.rs`
- [ ] A single line of many megabytes is slow to draw far to the right, and
  a file is kept in memory whole

## Planned

The five named for the project:

- [x] Tabs: several files open, switch, close, unsaved marker
- [ ] Tabs: reorder by dragging
- [x] File tree: a side panel showing a folder, open files from it
- [x] Syntax colouring: Rust, C, Python, JSON, Markdown
- [x] Search across a folder, with results to jump to
- [x] That search without what git ignores, as the quick opener, with an
  option to take it in and a box to say which files to look in
- [x] Multiple cursors: add with Ctrl+click; what is typed goes into all
  of them
- [x] Multiple cursors: select next match, with Ctrl+D
- [x] Multiple cursors: add with Ctrl+Alt+Up/Down
- [ ] Multiple cursors: column selection

Asked for since:

- [x] Split views: a key splits the window into two panes side by side
  that show the current file
- [x] Split views: after undo in one pane the cursor of the other is
  on the text it was on, whatever changed
- [x] Split views: each pane has its own file; a tab switch in one
  leaves the other alone
- [ ] Split views: panes one above the other, a line between them to
  drag
- [ ] Split views: a list of tabs of its own for each pane (the one
  list for both is fine for now)
- [x] Minimap: down the right edge of the editor, the whole file
  shrunk, with the part that is on screen marked
- [ ] Minimap: a way to hide it; the cursor, what is selected and the
  find bar's hits in it (fine as it is for now)
- [x] Line ends: a file with Windows line ends still has them after a
  save, also one with a few Unix lines among them
- [x] Line ends: convert a file to all LF or all CRLF, by a click on
  the status line
- [ ] Line ends: convert from a palette or by a key (the click is fine
  for now)
- [x] Latin-1: accented letters are shown, and the file is saved as
  Latin-1
- [ ] Latin-1: say so when a character it has no byte for becomes `?`
  (silent is fine for now)
- [x] UTF-16: a file with a byte order mark, in either order, opens
  readable and is saved as UTF-16 in the same order
- [x] Big files: a few hundred megabytes open right away and scroll
  smoothly
- [ ] Big files: the same shown with a file of that size on a disk,
  not only through a pipe

Went wrong in use, a round of bugs only:

- [x] A click at the right edge of the text, or on the line cut off at
  the bottom, selects nothing, so the next letter typed takes no
  character out
- [ ] That click still moves the view a column to the left, and on the
  line cut off at the bottom puts the cursor a line too high (left for
  now)
- [x] The question before a tab with unsaved changes is closed can be
  read to its end at zoom 2
- [ ] Esc, `n` and Enter as answers to it, and fast clicks on the cross
  (left for now)
- [x] Undo and redo put the view back, sideways too
- [ ] A save that looks whether the file grew on disk, a file caught
  with half a character at its end, and a file searched under a link's
  name (found on the way, not asked for; no reload this round)

Needed before it can replace an everyday editor, besides the gaps above (my
suggestions, in the order I would do them):

- [x] Find in the current file, find next/previous
- [x] Replace in the current file, with patterns
- [x] Go to line
- [x] Open a file by typing part of its name
- [ ] Notice when a file changed on disk; offer to reload
- [ ] Keep unsaved work across a crash or power loss
- [x] Remember open files and cursor positions between runs
- [ ] Remember the window's size and the zoom between runs (the settings
  file that remembers the theme is the place for them)

Smaller things:

- [x] Accented Latin letters in the font: all of Latin-1
- [ ] More characters in the font (the euro sign, curly quotes and dashes
  first), bold for colouring
- [x] Dark theme, colour settings
- [x] Bracket matching, comment/uncomment
- [x] Brackets and quotes closed or put around a selection, new lines
  indented, Tab and Backspace by the level, indent and outdent lines
- [ ] Settings for what is now fixed or read off the file: tabs or spaces
  and how many, the width a tab is shown at, the typing help and the
  colouring on or off
- [x] Move lines up and down, with Alt+Up and Alt+Down
- [x] Duplicate lines, with Ctrl+Shift+D
- [ ] Save big files without holding up the window; edit a file while it
  is still being read
- [ ] Show spaces, tabs and line ends; convert the encoding
- [ ] Word wrap
- [ ] Insert/overwrite mode, middle-click paste, dragging selected text to
  move it
- [ ] Right-click menu, menu bar or command palette
- [ ] Faster very long single lines; files larger than memory
