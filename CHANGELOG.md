# Changelog

## Unreleased

Tabs: several files in one window. A file tree to open them from. Undo and
redo. The session comes back on the next start. Syntax colouring for Rust,
C, Python, JSON and Markdown. Help with typing code: brackets and quotes
closed, new lines indented, Tab and Backspace by the level, selected
lines indented and outdented, Ctrl+/ for comments, the matching bracket
shown. A light and a dark theme, with colours the user can change. Find
and replace in the current file, with patterns. Find in the whole folder,
without what git ignores and with a box that says which files. A quick
opener for files, and go to line. A second cursor by Ctrl+click, with
what is typed going in at both, Ctrl+D for the next place with what
is selected, and Ctrl+Alt+Down and Up for a cursor on the next line.
Alt+Down and Up to move lines, Ctrl+Shift+D to copy them. Ctrl+\ to
split the window into two panes side by side, each with its own file.
A minimap down the right edge of the text. Line ends kept as each line
has them, also in a file with both kinds, and converted by a click on
the status line. Accented letters drawn, and UTF-16 files opened and
saved as UTF-16. Big files open right away and are read while the
window is in use. Then a round with nothing new in it, only what went
wrong while minicode was used on real files: a click at the right edge
of the text that took a character out, a question before closing a tab
that was cut off at zoom 2, and an undo that left the view a column to
the side.

### Added

- **Tabs.** Every file named on the command line opens in its own tab
  (`minicode a.rs b.rs notes.txt`). A click on a tab, Ctrl+Tab or
  Ctrl+Shift+Tab switches. Each tab keeps its own cursor, selection and
  scroll position. When the tabs do not fit, the row follows the active tab
  and the wheel over the tab bar moves it.
- **Unsaved mark.** A tab with unsaved changes has a dot before its name.
- **New.** Ctrl+N opens an empty tab without a file name.
- **Save As.** Ctrl+Shift+S, or Ctrl+S on a text without a file name, asks
  for the name in the status line: Enter saves, Esc cancels. A file that
  already exists is replaced only on a second Enter. A file that is open in
  another tab is not saved over.
- **Closing tabs.** Ctrl+W, the cross on the tab or the middle mouse button.
  A tab with unsaved changes is brought to the front and the status line
  asks first; the same request again closes it without saving. Closing the
  last tab leaves an empty one.
- **File tree.** A panel on the left lists the folder of the first file
  named on the command line, or the folder minicode was started in. A click
  opens or closes a folder; folders are read only when opened. Ctrl+B hides
  the panel and shows it again, and `--no-tree` starts with it hidden.
- **Opening from the tree.** A click on a file opens it in a new tab, or
  goes to the tab that already has it. The file in the active tab is picked
  out in the tree, and a file saved for the first time appears in it.
- **Big folders.** A folder lists its first 10,000 entries and says how
  many more there are; the tree scrolls with the wheel and its own scroll
  bar. A folder of 100,000 files opens in 55 ms.
- **When the disk disagrees with the tree.** A folder that may not be read
  opens onto "(no permission to read)". A file or folder deleted after it
  was listed is reported in the status line and taken off the tree; the
  click does not create it again.
- **Undo and redo.** Ctrl+Z, and Ctrl+Y or Ctrl+Shift+Z, in each tab on its
  own. The text, the cursor and the selection go back to what they were.
  A run of typing comes back in one go, as does a run of Backspaces or of
  Deletes; a pause of a second, a cursor move, Enter or a save ends the run.
  Each paste, cut and line break is its own step. Up to 10,000 steps per
  tab.
- **Undo and unsaved changes.** Undoing or redoing to the text that was last
  saved clears the dot on the tab; going past it sets it again.
- **Session.** Quitting remembers what was open, and `minicode` with no
  file named brings it back: the tabs in their order, the tab in front,
  the cursor, selection and scroll position of each, and the file tree's
  folder, open folders and whether it was hidden. Files named on the
  command line win, and then nothing is brought back. The session is kept
  in `minicode/session` under `$XDG_STATE_HOME` or `~/.local/state`;
  `--session FILE` keeps it elsewhere and `--no-session` keeps none.
- **When the session no longer fits.** A file that has gone is left out and
  named in the status line, a cursor past the end of a file that got
  shorter goes to the nearest place and the status line says so, and a
  session file that cannot be read is ignored with a note.
- **Syntax colouring.** Rust (`.rs`), C (`.c`, `.h`), Python (`.py`, or a
  first line `#!...python`), JSON (`.json`) and Markdown (`.md`) are
  coloured, each by a scanner of its own: comments, strings and the escapes
  in them, numbers, keywords, types, function names, and what each language
  has besides, such as Rust's attributes, macros and lifetimes, C's
  preprocessor lines and Python's decorators. The status line names the
  language.
- **Over several lines.** Block comments, also Rust's nested ones, strings
  that run over lines, Rust's raw strings, Python's triple quotes, a `//`
  comment or a string that a backslash continues in C, and Markdown's
  fenced code blocks and HTML comments are followed from line to line. The
  colours are right wherever the window opens or jumps to, also in the
  middle of a comment thousands of lines long.
- **Markdown.** Headings, lists, quotes, emphasis, links and code. A code
  block whose fence names Rust, C, Python or JSON is coloured as that
  language.
- **JSON.** A member's name has its own colour. What is not JSON (a bare
  word, `01`, a string in single quotes or not closed on its line) is red
  and underlined. Comments are taken as comments.
- **Big files.** Typing reads a few dozen lines again, not the file: 15 to
  20 µs a key in a 354 MB file, and frames of 0.3 to 0.5 ms while typing
  in a 30 MB one. A file is read through in the background after it is opened,
  and again from an edit that changes what follows it, such as an opened
  comment, without holding up typing.
- **Brackets and quotes closed.** `(`, `[`, `{`, `"` and `'` typed in code
  get their closing one, and the cursor stays between the two. Typing the
  closing one yourself goes over the one that was put in, so a line typed
  without looking comes out as typed. Backspace over the opening one takes
  an empty pair together. Nothing is closed inside a string or a comment,
  in front of text, or where a quote is an apostrophe or a Rust lifetime.
  Three quotes in Python get three.
- **New lines indented.** Enter goes one level deeper after an opening
  bracket, and after a colon in Python, and puts the closing bracket of a
  pair it is pressed in on a line of its own below. A level is a tab or as
  many spaces as the lines around use.
- **Closing brackets go back out.** A `}`, `)` or `]` typed at the start of
  a line takes the indentation of the line that opened it. If the editor
  put that bracket in itself a line or two down, the cursor goes to that
  one instead of typing a second.
- **Ctrl+/.** Makes comments of the selected lines, or of the cursor's
  line, and code again when pressed on comments: `//` in Rust, C and JSON,
  `#` in Python, `<!-- -->` in Markdown.
- **Matching bracket.** The bracket next to the cursor is picked out
  together with its partner, however many lines apart (up to 1 MB), and
  brackets in strings and comments are not mistaken for code. A bracket in
  code without a partner is picked out in red.
- **Tab and Backspace by the level.** Tab puts in one level of what the
  file is indented with: a tab, or spaces up to the next stop. Backspace
  takes a level back while only blanks are before the cursor on its line.
- **Lines indented and outdented.** Tab with lines selected puts one level
  in front of each, and Shift+Tab takes one off; Shift+Tab with only a
  cursor does so for its line. Lines keep their places to each other, and
  what was selected stays selected.
- **Brackets and quotes around a selection.** `(`, `[`, `{`, `"` or `'`
  typed while something is selected goes around it instead of replacing
  it, and the selection stays.
- **One undo each.** A closed bracket, an indented line break, a closing
  bracket with its indentation, a level put in or taken, the levels of any
  number of lines, what went around a selection and the comment signs on
  any number of lines are each taken back by one Ctrl+Z, with the key that
  caused them. A Tab at the cursor counts as typing, and a level taken by
  Backspace belongs to a run of Backspaces.
- **Themes.** A light and a dark theme, switched with Ctrl+T. All of the
  window changes: text, tabs, file tree, line numbers, scroll bars and
  status line.
- **Theme file.** Any of the 50 colours of either theme can be changed in
  `minicode/themes` under `$XDG_CONFIG_HOME` or `~/.config`, or in the file
  `--themes FILE` names: a line `[light]` or `[dark]`, and under it lines
  such as `comment = #7F9F7F`. Colours that are left out stay as built in.
  `minicode --print-themes` prints the built-in themes as such a file. The
  file is read at the start and again at every switch.
- **A theme file that is wrong.** If a line cannot be understood, the file
  is not used and both themes are the built-in ones; the status line names
  the line and what is wrong with it, at the start and at every switch. A
  theme file that is not there is not an error.
- **The theme is remembered.** The next start uses the theme that was last
  switched to, whether or not files are named. It is kept in
  `minicode/settings` beside the session (`--settings FILE` keeps it
  elsewhere) and written at the switch.
- **Find.** Ctrl+F opens a find bar under the text. As its text is typed,
  every place where it occurs in the file is marked and the first one
  from the cursor is selected; the bar says which hit that is and how many
  there are, as in "3 of 17", or "No results". Enter goes to the next hit
  and Shift+Enter to the one before, round the ends of the file; a hit
  that is out of view is brought to the middle of it. F3 and Shift+F3 do
  the same from anywhere, also after the bar was closed. Esc closes the
  bar; it keeps its text for the next time.
- **Match case and whole word.** Two options in the bar, switched by a
  click or by Alt+C and Alt+W. Without match case, capitals and small
  letters of any alphabet are the same. Whole word leaves out hits that a
  letter, a digit or `_` goes on beside.
- **Editing with the bar open.** A click in the text takes the keys there
  and leaves the bar open: the marks and the count follow every edit, and
  F3 still steps. A click in the bar or Ctrl+F gives it the keys back.
  Ctrl+F with something selected within one line looks for that.
- **Find in big files.** The file is searched between keys, a slice at a
  time, and the lines in view are marked without waiting for it. In a
  30 MB file a key in the bar takes 0.3 ms on average and at most about
  1 ms, the search of the whole file 50 to 140 ms in slices of under
  4 ms, and an edit with the bar open a few microseconds.
- **Replace.** Ctrl+H opens the find bar with a second row: a box for
  what a hit is replaced with, "Replace" and "Replace all". Tab goes
  from one box to the other. Enter in the second box, or "Replace",
  replaces the hit the cursor is at and goes to the next one; with the
  cursor at no hit it goes to the next first. An arrow at the left of
  the bar opens and closes the row.
- **Replace all.** Ctrl+Alt+Enter, or the button, replaces every hit.
  It is one step of undo, however many hits there were, and Ctrl+Z,
  Ctrl+Y and Ctrl+Shift+Z work with the keys still in the bar. The
  status line says in how many places.
- **Patterns.** "Regex" in the bar, switched by a click or by Alt+R,
  takes what is looked for as a pattern: `.`, sets like `[a-z_]` and
  `[^"]`, `\d`, `\w`, `\s` and their opposites, groups with `( )` and
  `(?: )`, `this|that`, `*`, `+`, `?`, `{3}`, `{2,}`, `{2,5}` and the
  lazy forms of them all, `^` and `$` for the ends of a line, `\b` and
  `\B`, `\n`, `\t`, `\xHH` and `\u{H}`. A hit can be empty, like `^`,
  which is marked as a thin line, and it can run over line breaks. Match
  case and whole word apply to patterns too. The engine is written here
  (`regex.rs`).
- **Groups in what replaces a hit.** With "Regex" on, `$1` to `$99` are
  what the groups took, `$0` and `$&` the whole hit, `$$` a `$`, `\n` a
  line break and `\t` a tab.
- **Patterns that cannot be read.** The bar says what is wrong where the
  count stands, in the warning colour: `( is not closed`,
  `* repeats nothing`, `{ } is backwards`, `\1 not supported`. Nothing is
  marked and nothing can be replaced until the pattern can be read.
- **Patterns that take for ever elsewhere.** The engine goes through the
  text once for a hit, with every way the pattern could still fit kept
  side by side, so `(a+)+b` over one line of 5 MB of `a` is answered in
  0.3 to 0.6 s. A pattern is searched in slices like text, and a pattern
  whose hits all start alike about as fast as text.
- **Replacing in big files.** Replace all waits for the search, puts the
  new text together in slices of 4 to 6 ms at most, and swaps it in
  whole; a key or a click before that stops it with nothing changed. In
  a 30 MB file, 480,000 hits of a word are replaced 0.1 s after the key,
  120,000 hits of a pattern with two groups 0.2 s after it and 7.3
  million blanks 0.5 s after it. What no hit was in is shared with the
  text from before, which undo keeps.
- **Find in the whole folder.** Ctrl+Shift+F opens a panel above the
  status line with a box and the find bar's three options. Enter
  searches the files under the folder of the file tree, as text, as a
  whole word, with or without regard to case, or as a pattern. What is
  found is listed by file, each line that has a hit with its number and
  the hits marked, under a line that says how many hits there are in how
  many files and how many files were searched.
- **Which files are searched.** Those the quick opener offers, found by
  the same walk through the folder: not `.git`, not what `.gitignore`
  files and the repository's `info/exclude` name, not folders marked as
  caches, as cargo's `target` is. The line that sums up says what was
  left out. "Ignored files" in the panel's second row (Alt+I, or a
  click) takes all of it in and searches again; it is off at every
  start. In a folder of 20,038 files with 55,000 more in `target` and
  `.git`, a word is found in 0.13 to 0.27 s, and in 0.46 to 0.63 s with
  "Ignored files" on; in this repository in 11 to 17 ms, and in 66 to
  97 ms.
- **Files box.** A second box, under the first, names the files to look
  in: `*.rs, !tests/`. Rules are written as in a `.gitignore`, with
  commas between them: a name at any depth, a path from the folder
  (`src/app`, `/src`), `tests/` for folders only, `*`, `?`, `[a-z]` and
  `**`. A rule that starts with `!` leaves out, and what is left out
  stays out whatever else names it. A folder that is left out is not
  gone into and a file that is not named is not read. Enter in either
  box searches; the line that sums up says how much was outside the
  filter.
- **A filter that cannot be read** says what is wrong with it beside the
  box as it is typed, and Enter searches nothing and says so in the
  status line: a set of letters that is not closed or runs backwards, a
  backslash with nothing after it, a `!` with no name, `..`, and the
  braces of other programs (`*.{rs,md}`), with how to write it instead.
- **The files box is remembered.** What the folder was last searched
  with is in the box at the next start. It is kept in the settings file
  (`find-files *.rs, !tests/`), beside the theme.
- **Opening what was found.** Enter or a click on a line opens the file
  in a tab, with the hit selected and in view; F4 and Shift+F4 go to the
  next line and the one before from anywhere. Down goes from a box into
  the list, Tab goes round the box, the files box and the list, a click on a file's row folds its lines away, and
  Esc closes the panel, which keeps what it found.
- **What is left out.** Binary files, files and folders that may not be
  read and files over 256 MB are not searched, and the panel says how
  many of each there were. Links are followed, but no folder is gone
  through twice.
- **Searching without holding up the window.** A thread of its own goes
  through the folder, so typing, tabs and the list itself work while it
  does, and a new search, Esc or the cross stops it. In a folder with a
  file of 30 MB a word is found 480,000 times in 0.1 to 0.15 s and a
  pattern that reads every character takes 1.1 to 1.45 s; the frames
  drawn meanwhile take about 1 ms at most. Of a file with more than 1,000 lines with hits,
  the first 1,000 are listed and every hit is counted.
- **Open files are searched as they are open.** A tab's text, saved or
  not, stands for its file. A file that was edited after the search is
  opened at the line with that number, and the status line says so.
- **Script mode.** `click tab:N` and `click close:N` click a tab and its
  cross; `click tree:NAME` clicks a row of the file tree. `tabs` prints the
  tab bar, `tree` the file tree and `text` the lines in view with the cursor
  and the selection marked. `colours` prints the lines in view with a
  letter under every coloured character, `bracket` which bracket at the
  cursor is picked out and where its partner is, `theme` which theme
  is in use and where it comes from, and `find` the find bar: what it
  asks for, which hit the cursor is at, how many there are and how many
  are marked in view, what is wrong with its pattern and what it
  replaces with. `click find:case`, `find:word`, `find:regex`,
  `find:close`, `find:text`, `find:more`, `find:replace`, `find:one` and
  `find:all` click the parts of the bar. A script waits for a replace
  all to finish, as it does for a search. `results` prints the results
  panel of find in the whole folder, and `click results:text`,
  `results:case`, `results:word`, `results:regex`, `results:files`,
  `results:ignored`, `results:close` and `results:N` (a row) click its
  parts. A script waits for a search of
  the folder too, except between `folder go-on` and `folder wait`.
  `--timing` reports every search of the folder, and the frames drawn
  while one was going on.
- **Demos.** `demo/tabs.sh`, 15 stops with pictures in `screenshots/tabs/`;
  `demo/file-tree.sh`, 13 pictures in `screenshots/file-tree/`;
  `demo/undo.sh`, 21 stops, four of them with pictures in
  `screenshots/undo/`; `demo/session.sh`, six runs of the editor with three
  pictures in `screenshots/session/`; `demo/colours.sh`, a file of each
  language, edits that change what follows them, a window opened inside a
  long comment and typing in a 30 MB file, with 16 pictures in
  `screenshots/colours/`; `demo/typing-help.sh`, a function typed into a
  Rust file and one into a Python file a key at a time, the matching
  bracket and Ctrl+/, each followed by one Ctrl+Z, with 15 pictures in
  `screenshots/typing-help/`; `demo/themes.sh`, a Rust and a Python file
  in both themes, the theme remembered, a theme file of the user's and one
  with wrong lines, with 10 pictures in `screenshots/themes/`;
  `demo/indent.sh`, a Python file of four spaces and a C file of tabs with
  Tab, Backspace, Shift+Tab and brackets around selections, each followed
  by one Ctrl+Z, with 12 pictures in `screenshots/indent/`;
  `demo/find.sh`, the find bar in a file of 108 lines and in one of
  30 MB, with how long the keys and the search took, and 16 pictures in
  `screenshots/find/`; `demo/replace.sh`, replacing and patterns in a
  file of 108 lines, a file saved and compared with what `sed` makes of
  it, replace all and its undo in the file of 30 MB, and `(a+)+b` over
  5 MB of `a`, with 18 pictures in `screenshots/replace/`;
  `demo/find-in-folder.sh`, a small project with files that are left
  out and a link that leads round in a circle, then the same project
  with a file of 30 MB in it, typed into while it is searched, with 10
  pictures in `screenshots/find-in-folder/`; `demo/find-files.sh`, which
  files are searched: what git ignores left out and taken in, the files
  box, filters that cannot be read and the box remembered at the next
  start, in a small project, then in this repository and in the folder
  of 20,038 files with how long each search took, with 10 pictures in
  `screenshots/find-files/`.

- **Quick opener.** Ctrl+P hangs a box below the tab bar, over the text.
  A few letters of a file's path list the files below the folder of the
  file tree that have those letters in that order (`apprs` finds
  `src/app/results.rs`), the best match first: letters that start the
  file's name, a folder's name or a word count for more than letters
  inside one, letters next to each other for more than letters apart,
  and of two that are as good the shorter path comes first. The letters
  are picked out in the list, which shows each file's name and then its
  folder. A space separates words that may be anywhere in the path.
  Up, Down, Page Up, Page Down, Ctrl+Home and Ctrl+End pick a file;
  Enter or a click opens it, in the tab that has it or in a new one;
  Esc or a click beside the opener closes it.
- **Go to line.** Ctrl+G, or a colon and a number in the opener (`:120`),
  goes to that line of the text in front; after the letters of a file
  (`apprs:120`) it opens the file at that line. The line under the box
  says where Enter will go, and for a number past the end, 0, or
  anything that is not a number it says so there, in the colour of
  warnings, and Enter changes nothing.
- **What the opener leaves out.** `.git`; what the `.gitignore` files
  name (in the folder, in the folders below it, and in those above it
  up to the top of the repository) and the repository's `info/exclude`;
  folders marked as caches by a `CACHEDIR.TAG`, as cargo marks
  `target`. The line under the box says how much that was. The folder
  is listed by a thread every time the opener is opened, and the list
  from the last time is offered until the new one is complete.
- **Script mode** has `opener` to print the opener, and `opener:text`
  and `opener:N` to click into its box and on its files. `--timing`
  says how long each listing of the folder took and how long looking
  through the files for what was typed.
- **Demo.** `demo/quick-open.sh`: a small project, then a folder of
  20,038 files with 55,000 more in `target` and `.git`, with how long
  listing and matching took, and 13 pictures in
  `screenshots/quick-open/`. That folder is made by
  `demo/quick-open/big-folder.sh` from files of its own: nothing in it
  is copied from this repository's sources or its README, so its
  pictures stay the same when those change.

- **Several cursors.** A click with Ctrl held adds a cursor to those
  that are there. What is typed goes in at every one, and Backspace,
  Delete, Enter, the keys that move and those that select work at all of
  them; one Ctrl+Z takes a step back at every cursor. Ctrl with a double
  click adds a word, with a triple click or on a line number a line, and
  dragged a selection. The status line says how many cursors there are.
  Esc, or a click without Ctrl, goes back to one.
- **Cursors and selections that meet become one.** Two cursors that
  come to the same place are one from then on, and so are two
  selections that overlap or only touch, so that what looks like one
  block is one and what is typed goes in once.
- **Ctrl+D.** With something selected, the next place where that text
  is gets a selection too and is brought into view; pressed again it
  goes on down the text and round its end, until the status line says
  that no place is left. The case must match. With nothing selected it
  takes the word at the cursor, and then only places where that is a
  word of its own. A place that runs into a selection, or lies right
  beside one, is passed over: with `aa` selected in `aaaa` nothing is
  added. In 30 MB the next place 15 MB on is found in 10 to 14 ms.
- **Ctrl+Alt+Down and Ctrl+Alt+Up.** Every cursor gets another on the
  line below, or above, in the same column. On a line that is shorter
  the new one is at its end, on an empty line at its start, and the
  one after it, on a longer line, is in the column again. Below the
  last line and above the first nothing is added, and the status line
  says so; two cursors never come to be in one place.
- **Lines cut and copied at several cursors.** With nothing selected,
  Ctrl+X and Ctrl+C take the line of every cursor, each line once: two
  cursors in one line are that one line. Pasted straight back, lines
  cut at several cursors go where they were, each cursor getting its
  own, and lines copied at several cursors go one to each.
- **Alt+Down and Alt+Up.** The line of the cursor, or every line with
  part of a selection on it, moves one line down or up, and the cursors
  and what is selected go with it. A line with several cursors moves
  once; lines that follow each other move together; cursors that are
  apart each move their own line. When any of them is at the first
  line, or the last, nothing moves and the status line says so, so
  that the opposite key always finds the lines as far apart as they
  were. Each press is one step of undo. A block of 30 MB moves as
  fast as one line, in under 0.1 ms.
- **Ctrl+Shift+D.** The line of the cursor, or every line with part of
  a selection on it, is there a second time below itself, with the
  cursors and what is selected in the copy. A line with several cursors
  is copied once; lines that follow each other are copied together,
  under the last of them; cursors that are apart each get their line
  under itself. Each press is one step of undo. A block of 30 MB is
  copied as fast as one line, in under 0.1 ms, and shares its memory
  with the lines it came from.
- **The view stays with the cursor put last.** The status line gives its
  place, and neither the Ctrl+click nor what is typed afterwards moves
  the view to another cursor, however far apart they are. Undo and redo
  come back to it. Esc keeps that one.
- **Script mode** takes `ctrl` after the place of a `click`,
  `doubleclick`, `tripleclick` or `press`.
- **Demo.** `demo/cursors.sh`: two fields of a struct edited together,
  three words selected with Ctrl and a quote put around each, a second
  cursor 55 lines below the first, Esc, Ctrl+D from a cursor in a
  word and from a word selected by hand, Ctrl+Alt+Down and Up
  through long, short and empty lines, lines cut at two cursors
  and pasted back, lines moved with Alt+Down and Up and copied with
  Ctrl+Shift+D, with 7 pictures in `screenshots/cursors/`.

- **Two panes.** Ctrl+\ splits the window into two panes side by side,
  with a line between them. Each has its own row of tabs, its own
  cursors, selections and scroll position, its own line numbers and
  scroll bars; the find bar, the results panel and the status line are
  one for both. The new pane, on the right, starts as the one it was
  split from, on the same file, and gets the keys. Ctrl+\ again makes
  the window whole, with the pane that had the keys and its file.
- **A file for each pane.** A click on a tab in a pane's row, Ctrl+Tab,
  Ctrl+N, and a file opened from the tree, the quick opener or the
  results panel change the file of the pane that has the keys; the
  other pane goes on showing what it shows. A click in the other
  pane's row gives that pane the keys and the tab, and the wheel over
  a row moves that row. The tab of the pane with the keys has its line
  in colour, the tab of the other pane a pale one.
- **The pane that has the keys.** Its cursor line is picked out; the
  cursors of the other pane are paler and do not blink. F6 goes to the
  other pane, and so does a click in it, which is then a click like any
  other: it puts the cursor, selects a word or a line, drags a scroll
  bar. The wheel moves the pane the mouse is over and leaves the keys
  where they are.
- **One text in both.** What is typed in one pane is there in the other
  at once. The other pane stays where it is in the text: when lines are
  put in or taken out above it, it shows the same lines under new
  numbers, and its cursors and what it has selected stay with their
  characters, also when several cursors type around them. Undo and redo
  work from either pane, on the one history of the tab, and the find
  bar marks its hits in both.
- **The other pane stays on its text.** Whatever one pane does, the
  cursors, the selections and the first line of the other stay on the
  characters they were on: after undo and redo, after every hit is
  replaced, and when lines are copied, moved, indented or made
  comments, also among lines that are the same. Lines that are deleted
  and brought back by Ctrl+Z have the other pane back in them as it
  was. Every edit now says which stretches of the text it replaced,
  every step of undo keeps that, and the other pane goes by it;
  before, undo and three more commands compared the old text with the
  new one, and a line pasted above four equal lines and taken back
  left a cursor in the last of them a line too low.
- **Tabs and panes.** The open files are one set, listed in both rows.
  A file that both panes have shown has a place in each, and a pane
  that comes back to it finds its own; a file that only one pane has
  shown has one place, which the other pane starts from. Closing a tab
  closes the file in both panes.
- **Big files.** In a 30 MB file with one pane at its start and the
  other at its end, a frame with both takes 0.5 to 0.9 ms on average
  while a line is typed into either, 0.8 to 1.7 ms at most, and reads
  under 4 KB of text.
- **Script mode** has `panes` to print the panes (how many, which has
  the keys, the lines each shows and where its cursor is), and
  `pane:1` and `pane:2` as places: the middle of the left pane's text
  and of the right one's. `pane:1:tab:N` and `pane:2:close:N` are a tab
  and its cross in the row of either pane, and `tabs` prints both rows
  of a window that is split.
- **Demo.** `demo/split.sh`: the split, a place for each pane, a line
  typed in each, the wheel over the pane without the keys, the find
  bar, undo and redo from the other pane, a file for each pane and the
  window made whole, in copies of `demo/sample.rs` and
  `demo/notes.txt`; then
  a copy of `demo/board.rs`, where four lines are the same, with what
  the right pane does among them and takes back and where the left
  pane's cursor is after each; then the 30 MB file with a pane at
  either end, typed into and with a comment opened at its start. 31
  stops, the panes printed at 29 of them, and 9 pictures in
  `screenshots/split/`.
- **Minimap.** Down the right edge of the text, before the scroll bar,
  the whole file is drawn small: a pixel a character, the first 80
  columns of every line, in the colours the text has. The part that is
  on screen is marked in it, and the mark goes with the view. Each pane
  has its own, of the file it shows; a pane with under 100 pixels for
  its text has none.
- **The whole file, always.** The minimap does not scroll. A line has
  two rows of pixels while all lines fit like that, one row while they
  fit like that, and in a longer file lines share rows, up to four of
  them shown in each: a file of 30 MB is in it from its first line to
  its last.
- **Click and drag.** A click in the minimap brings that part of the
  file to the middle of the screen. The mark can be dragged, also from
  where it is without a jump, and goes on with the mouse outside the
  minimap. The cursor stays where it is. In the other pane the click
  gives that pane the keys; the wheel over a minimap moves its text.
- **It keeps up.** What is typed is in the picture with the next frame.
  The picture is kept and only mended where a key changed it; when
  every line moved, as after Enter in a long file, the frame makes the
  rows near the top and the ticks after it the rest, within a few
  milliseconds.
- **Big files.** With the minimap, a frame while typing takes 0.27 to
  0.38 ms on average in files from 2,000 lines to 30 MB, where it took
  0.22 to 0.30 ms, and a frame after Enter 0.31 to 0.46 ms, where it
  took 0.17 to 0.23 ms; the slowest frame in `demo/minimap.sh` was
  1.3 ms. The first frame of a file takes 1.6 to 3.3 ms, where it took
  0.8 to 1.1 ms.
- **Script mode** has `minimap` to print the minimap of each pane (the
  size of its picture, how the lines fit into it, which rows are
  marked), and `map:LINE` and `pane:N:map:LINE` as places: the row of
  a line in the minimap, to click on or to drag the mark to. A
  `screenshot` is taken with the pictures in the minimaps whole.
- **Demo.** `demo/minimap.sh`: in a file of 719 lines, the mark going
  with the view, a click in the minimap, the mark dragged, a line
  typed; a short file; two panes with a minimap each; the dark theme;
  a window too narrow to have one; then files of 10,000 lines and of
  30 MB, typed into, with lines added and jumps through them, and how
  long the frames took. 10 pictures in `screenshots/minimap/`.
- **UTF-16.** A file that starts with the byte order mark of UTF-16, in
  either byte order, opens as text and is saved as UTF-16 in the same
  order, with the mark; the status line says `UTF-16 LE` or `UTF-16 BE`.
  It used to be refused. Line ends are kept and converted as in other
  files, and find in the whole folder searches such files, where it
  counted them as binary. A file with the mark that is not valid UTF-16
  is refused with the reason, and UTF-32 is refused by name.
- **Accented letters.** The font has every printable character of
  Latin-1, 94 more drawings: the accented letters of French, German,
  Spanish, Portuguese, Italian and the Nordic languages, and signs such
  as `¿ ¡ « » £ ¥ § © ° ± µ ¼ ½ ¾ × ÷`. Before, each was a hollow box, so
  a Latin-1 file opened and saved correctly but could not be read on
  screen. Wherever text is drawn they are letters now: in Latin-1 and
  UTF-8 files, tabs, the file tree, the find bar and the results. The
  pictures of `demo/find-in-folder.sh` and `demo/minimap.sh` that show
  such letters were taken again (4 and 7 of them; 86 and 11 pixels
  differ in those compared).
- **Line ends converted.** A click on `LF` or `CRLF` in the status line
  gives the whole file one kind of line end: a file with both kinds gets
  the kind most of it has, and a file of one kind gets the other. The
  status line says what they are now, the tab is marked as unsaved, the
  file changes on disk at the next save, and Ctrl+Z takes it back. In a
  text without a line break the click sets what new lines get. Script
  mode has `status:ends` as the place to click on.
- **Big files open right away.** A file over 8 MB has its tab as soon as
  its first megabyte is read, after 2 ms, and the rest is read beside
  the window, which scrolls and takes keys meanwhile; a file of 30 MB
  used to hold the window up for 77 ms and bigger ones for as much
  longer. The status line says `big.rs (reading, 37%)`. Until all of the
  file is there it cannot be edited or saved, and says so. A place asked
  for before the text has got there (the cursor of the last session, a
  line by Ctrl+G or `name:line`, a line of find in the whole folder) is
  gone to when it has. A file that turns out to be no text far into it
  loses its tab, with the reason in the status line. 390 MB and 14.85
  million lines were all there 0.6 to 0.8 s after the start, with frames
  of 13 ms at most meanwhile and 11 ms at most afterwards wherever in the
  text, in 425 MB of memory.
- **Standard input.** `minicode -` reads what is piped in, as a text
  without a name: `git log | minicode -`. It is shown as it comes and
  counts as unsaved when it has all come.
- **Demo.** `demo/big-file.sh`: a file of 35 MB on the disk and 390 MB
  through a pipe, with keys while they are read and all through them
  afterwards; a pipe that stops half-way; CR LF, both kinds of line end,
  UTF-16 and late Latin-1 at that size; a file that is no text after
  20 MB. 3 pictures in `screenshots/big-file/`. Script mode has
  `reading go-on` and `reading wait` for it: by default a script waits
  for a big file before anything of it is drawn, so what it prints does
  not depend on how fast the file was read. `--timing` says when the
  first frame was on screen, when the file had been read, and how long
  the frames, the keys and the looks for more of it took meanwhile.

### Changed

- The window has a tab bar along the top, 24 pixels high at zoom 1, also
  with a single file. The demo scripts run in windows that much taller and
  all their pictures were taken again.
- The window starts with the file tree on its left, 224 pixels wide at
  zoom 1. The older demo scripts run with `--no-tree`; their pictures did
  not change.
- `minicode` with no file named used to start with one empty tab and the
  current folder in the tree. It still does when there is no session; a
  run with `--script` keeps no session unless given `--session`.
- A tab that was behind while the window was made taller no longer shows
  empty lines past the end of its text when it comes to the front.
- Ctrl+S on a text without a file name used to answer "Nothing saved"; it
  now asks for a name.
- Ctrl+Q and closing the window ask about unsaved changes in any tab, and
  name the tabs when it is not just the one in front.
- A held Ctrl+Q no longer confirms its own question, and neither does a
  held Ctrl+W: the repeats of those two keys are ignored.
- In scripts, `type` sends one character at a time, as a keyboard does,
  where it used to send the whole text at once. `hold` lets time pass
  between keys, which ends a step of undo; `wait` does not.
  The pictures of the older demos did not change.
- With several files named, one that cannot be opened is left out and
  reported, instead of standing in as an empty unnamed text. A file named
  twice opens once.
- The status line of a file in one of the five languages ends with the
  language's name. The 94 pictures of the older demos that show a Rust or
  Markdown file were taken again, now in colour; what the demos print is
  otherwise the same.
- `--timing` reports the first frame apart from the later ones, and for
  both how many bytes of text they read, for their colours and for the
  bracket at the cursor.
- Enter used to keep the indentation of the line and nothing more. It now
  adds a level after an opening bracket or, in Python, a colon.
- A bracket or quote typed in code now brings its closing one. Pasted text
  is put in as it is, as before.
- The Tab key used to type a tab in every file, and did nothing over
  several selected lines. Backspace used to take one space of an
  indentation at a time. An opening bracket or a quote typed over a
  selection used to replace it.
- 14 pictures of the older demos were taken again: those in which the
  cursor is next to a bracket, which is now picked out with its partner.
  What the demos print is the same.

- With the find bar open, Esc closes the bar; a selection is dropped by
  the Esc after that.
- The themes have 50 colours where they had 46: the marks of the find
  bar, the hit the cursor is at with the line around it, and an option
  that is on (`find-hit`, `current-find-hit`, `current-find-hit-edge`,
  `find-option-on`). A theme file written before still works.
- `--timing` also reports, after a search with the find bar, how long
  the keys and the slices of the search took.
- When find was added, none of the pictures of the older demos changed.
- The find bar has an arrow at its left and a third option, "Regex".
  What stands before its box moved a cell to the right, and the options
  have their short names in a bar under 80 cells wide where it was 76.
  The 16 pictures of `demo/find.sh` were taken again; no other picture
  changed.
- Ctrl+Z, Ctrl+Y and Ctrl+Shift+Z used to do nothing while the find bar
  had the keys. They now undo and redo in the text.
- What `find` prints in a script names the third option (`regex off`)
  and, with the second row, what the bar replaces with.
- `--timing` also reports how long replacing every hit took, and which
  line of the script the slowest command is on.
- While a hit of a pattern was being looked for by one byte of its
  start, a hit that began in the last few bytes of a stretch of text
  copied out of the rope was lost: 20 of 120,000 in the 30 MB file, after
  an undo. Found by the demo before it was by a test; there is a test
  for it now.
- A search for a pattern with no place to start in the text went through
  all of it in one slice, 42 ms for 30 MB. It now stops at its budget.

- Find in the whole folder used to read every file under the folder. It
  now leaves out what the quick opener leaves out, unless "Ignored
  files" is on: in a folder of 20,038 files beside 55,000 in `target`
  and `.git`, a word takes 0.13 to 0.27 s where it took 0.46 to 0.63 s,
  and in this repository 11 to 17 ms where it took 66 to 97 ms.
- The quick opener's list and the search of the folder go through the
  folder with the same code (`files::Walk`), where each had its own.
  The opener lists what it listed before: the comparison with
  `git ls-files` on 300 random folders was run again.
- The results panel has a second row, and is 22 pixels higher at zoom 1.
  Tab in its box used to go into the list; it now goes to the files box
  and from there into the list, and Shift+Tab goes back. Down goes into
  the list as before. What `results` prints in a script has a line more,
  for the files box and its option. The 10 pictures of
  `demo/find-in-folder.sh` were taken again, and that script presses
  Down where it pressed Tab.
- The settings file has a line for the files box when there is one to
  remember. A file written before is read as it was.
- `--timing` says of each search of the folder which files box and
  option it was made with.
- `demo/quick-open.sh` used to copy this repository's `README.md` and
  `src/` into its big folder. Two of its pictures, which show that
  README behind the opener, changed when the README grew by 18 lines:
  the status line counts the lines and the scroll bar is drawn by them.
  With a README of the 180 lines it had before, the program as it is now
  draws both old pictures again, byte for byte. The folder is now made
  from files that do not change, and the three pictures that show one
  of them (10 to 12) were taken again; the lists in them are the same.
- No picture of any other demo changed, and five runs of the three demos
  of this round drew the same pictures every time.

- Esc with several cursors used to drop what they had selected and leave
  them all. It now leaves one, and the next Esc drops its selection.
  Nothing in the window could make a second cursor before, so this was
  not to be seen.
- A key that changed the text while the mouse button was held down in a
  drag, and a move of the mouse after it, selected from where the drag
  began in the text as it had been. When that was past the end of the
  text as it now was, the next key typed ended the program (press at the
  end of the text, Backspace a few times, move, type). The drag is now
  over at the first move after such a key.
- When several cursors were added, no picture of an older demo changed:
  all 16 were run.

- Every edit of the text now goes through `editor/pane.rs`
  (`change_all`, `change_by`, `change_whole`, `swap`), where it is
  noted for its step of undo and the view of the other pane is moved
  with it. Alt+Up and Alt+Down take out and put in again the shorter of
  the two sides, where it was always the line that is passed. Nothing
  else about editing changed.
- Redo from one pane puts the other pane back where it was before the
  undo, as undo puts it back where it was before the step. Before, the
  other pane only moved with its text.
- In a window that is split, the quick opener hangs in the middle of
  both panes; in a whole one it is where it was.
- A window that is split has a row of tabs over each pane where it
  had one over both, and the line between the panes goes up through
  them. A window that is not split looks as it did: the 17 older demos
  were run and none of their pictures changed.
- When the two panes were added, no picture of an older demo changed:
  all 17 were run.
- When the other pane was made to go by what each edit changed, no
  picture changed either: the 17 older demos were run, and the six
  pictures `demo/split.sh` made before are byte for byte the same.

- The text of every pane that has a minimap is 81 pixels narrower: ten
  columns fewer at zoom 1. All 253 pictures of the 17 older demos and
  the 9 of `demo/split.sh` were taken again and have the minimap in
  them. What those demos print is what they printed before, with two
  exceptions that were there before too: `demo/find-files.sh` counts
  the files of this repository, which has more now, and
  `demo/file-cases.sh` counts saves before a kill, which depends on
  the moment.
- `demo/mouse-and-clipboard.sh` opens its window 81 pixels wider, at
  801x424, so that its text has the room it had: it clicks on column
  73. Its drag past the right edge of the text now ends on the minimap
  where it ended on the scroll bar, and the label of that stop says so.
- Work in the background used to draw nothing. It now draws the minimap
  of a big file again, in colour, when the file has been read to its
  end, and whatever a frame left of a picture to make.
- The file in the other pane is read for its colours as fast as the one
  with the keys: the window now asks for ticks while either is being
  read. Before, the other pane's file got a slice only when a tick came
  for another reason, such as the blink of the cursor.
- The line numbers of the other pane are taken to be as wide as its own
  file needs, where the mouse pointer and `pane:1` and `pane:2` of a
  script are concerned; they were taken from the file of the pane with
  the keys, which could be one cell off for a file ten times as long.
- A file with line ends of both kinds used to be taken for a Unix file
  with CRs in its text: the status line said `LF`, Enter and paste added
  LF lines, and End put the cursor behind the CR, where typing took the
  line end apart. A Windows file with one stray Unix line was turned
  into a Unix file that way, a line at a time. Now no file has CRs in
  its text, each line end is saved as the kind it was read as, a new
  line break is the kind most of the file has, and the status line says
  `CRLF (mixed)` or `LF (mixed)`. A file of one kind is read, edited and
  saved as it was before. Find in the whole folder lists the lines of a
  mixed file without a CR at their end.

- A frame reads at most 2 MB of text to find out what the lines in view
  start inside of, where it read as much as there was: 45 ms for a
  window that opened in the middle of 30 MB, 1.4 s for a jump to the end
  of 354 MB straight after a comment was opened far up. A view further
  than that from what has been read is drawn plain, or with the colours
  of before the edit, and again in colour when the ticks after it have
  read that far. In a file of a few megabytes nothing changes. Two
  slow frames that were listed as gaps went with it, both with the end
  of a 30 MB file in view: the one after a replace all of 480,000 hits
  (6 ms where it took 64 ms) and the one after a comment is opened at
  the start in the other pane (11 ms where it took 107 ms). Five
  pictures of `demo/colours.sh` and `demo/quick-open.sh` (`colours/14`
  to `17`, `quick-open/13`) were taken again: the minimap of their
  30 MB file is in colour further down than it was.
- A file is turned into text by the same code whether it is read at
  once or a part at a time (`document/load.rs`); `Document::read` gives
  what it gave. Of a file with two things wrong with it, the first one
  met is the one named: a UTF-16 file with a character of zero that
  also ends in half a character is now "a binary file", not one that
  "ends in half a character".

### Fixed

Three faults met while minicode was used on real files: a log, a
configuration file and its own source, all at zoom 2. Each was made to
happen again before anything was changed, and each has tests. What else that round turned up and is
not fixed is under "Known gaps" and, in full, in `FEATURES.md`.

- A click at the right edge of the text no longer takes characters out.
  A button that went down on the right half of the last whole column, or
  on the part of a column between it and the minimap, selected the next
  character when it was held for 50 ms or let go a pixel from where it
  went down, and one more for every 50 ms after that; on the line cut
  off at the bottom it selected a line every 50 ms. What was typed next
  took the place of what was selected. It was found in a log with
  Chinese text at zoom 2, where a character went missing beside the
  letter typed. A press is now a click until the mouse leaves the half
  character it went down on. Drags are as they were: what the demos
  print and their pictures did not change.
- The question before a tab with unsaved changes is closed, and the one
  before quitting, are shorter and say what to press first: `Ctrl+W again
  closes without saving, Ctrl+S saves app.ini` where it was `Unsaved
  changes in app.ini: Ctrl+S saves, Ctrl+W again closes it without
  saving`, and `Ctrl+Q again quits without saving, Ctrl+S saves`. At zoom
  2, in the window as it opens, the old one was cut off at `Ctrl+W again
  cl...`. The keys are the same. Two pictures of `demo/tabs.sh` were taken
  again (`tabs/11` and `13`); the status lines it prints at those two
  stops have the new words.
- Undo and redo put the view back: Ctrl+Z shows the lines and columns
  that were in view before the step, Ctrl+Y those that were in view
  after it. Before, they only brought the cursor into view by the
  smallest move, so a step that had moved the view sideways left it
  there. It was found after a replace all in a Rust file at zoom 2: the
  longer word took the view one column to the right, and after Ctrl+Z a
  `}` at the start of a line was not drawn, though the text was whole.
  A step made while the view was away from the cursor is still shown at
  the cursor. What four demos print at stops after an undo names other
  lines in view (`replace.sh`, `split.sh`, `minimap.sh` and
  `typing-help.sh`), and seven pictures were taken again (`replace/04`
  to `07`, `11` and `12`, `split/12`).

### Known gaps

`FEATURES.md` has the full list. The ones that matter most:

- **Big files.** The big case was tried through a pipe only, since no
  file over 40 MB may be written on this machine: no file of several
  hundred megabytes was read from a disk. Saving is still done on the
  window's thread (50 ms for 35 MB). A file cannot be edited before all
  of it is there, and one larger than memory cannot be opened.
- **Line ends.** They are converted with the mouse only: no key, and no
  palette or menu to pick the kind from, so a mixed file that is to get
  the kind fewer of its lines have takes two clicks. A CR without an LF
  is not a line end, so a file from an old Mac is one long line. In a
  mixed file, lines moved by Alt+Down and Up or copied by Ctrl+Shift+D
  get the kind most of the file has, not the one they had.
- **Encodings.** UTF-16 needs its byte order mark: without one it is
  refused as a binary file, UTF-32 is refused by name, and a UTF-16
  file with one broken character is refused whole. A file that is not
  UTF-8 is always read as Latin-1, so one written as Windows-1252 keeps
  every byte but shows boxes for its euro sign, curly quotes and
  dashes. A character put into a Latin-1 file that Latin-1 has no byte
  for becomes `?` without a word in the status line. The encoding of a
  file cannot be changed. The font has ASCII and Latin-1 and nothing
  else.
- **Minimap.** It cannot be switched off, and takes its 81 pixels from
  every pane wide enough. It does not show the cursor, what is selected
  or the find bar's hits. Zoom does not enlarge it. In a file with 32
  or more lines to a row of pixels (some 21,000 lines in a window 700
  high), a row shows lines the colouring has marks on, and nothing of
  the lines between.

- **Files.** No Open inside the editor: a file outside the tree's folder
  can only be named on the command line. No Save All, and no way to bring
  back a tab closed without saving. Nothing notices that a file changed
  on disk, and a save does not look first: lines another program added
  to an open log since it was opened are gone after Ctrl+S, without a
  word. A UTF-8 file caught with half a character at its end, as a log
  can be while it is written, is read as Latin-1 and stays so until it
  is opened again.
- **Tabs.** They cannot be reordered. Two files of the same name, or
  several unnamed texts, cannot be told apart by their tabs. The
  question before an unsaved tab is closed takes Ctrl+W, the cross or
  Ctrl+S: Esc only withdraws it, `n` and Enter are typed into the text,
  and fast clicks on the cross never close the tab. At zoom 3 and 4,
  and at zoom 2 in a window under some 800 pixels wide, it is still cut
  off before its end.
- **Mouse.** A click on the right half of the last whole column moves
  the view one column to the left, and a click on the line cut off at
  the bottom puts the cursor on the line above.
- **File tree.** It does not watch the disk (Ctrl+B twice reads it again),
  has no keyboard control, and cannot be widened or pointed at another
  folder: `minicode some-folder` is still refused.
- **Undo.** The history goes when a tab is closed and is not kept
  between runs.
- **Session.** It is written only on an ordinary quit, there is one for the
  user and not one per folder, and it does not hold unsaved changes, texts
  without a file, the zoom or the window's size. When several of its files
  have gone, the note that names them is cut off at the window's edge.
- **Syntax colouring.** Five languages and no others; C++ is not coloured.
  Nothing is bold or italic, and colouring can neither be switched off
  nor the language chosen by hand. Names are
  coloured by simple signs (a name before `(` is a function), Python's
  f-strings are all string, and a Markdown heading underlined with `===` is
  not coloured. A view more than 2 MB from where the reading for
  colours has got to (a jump in a file just opened, or to the end
  straight after a comment was opened far up) is drawn plain or with
  the colours of before, and in colour when the reading is there:
  after about 60 ms for 15 MB, 1.1 to 1.5 s for 354 MB.
- **Find and replace.** Patterns have no `\1`, no lookahead and no
  named groups. A pattern that has to go over every character takes 0.2
  to 1.3 s for 30 MB. One that finds short hits while reading far ahead
  for longer ones that are not there (`a+b|a` over megabytes of `a` in
  one line) reads that far again after every hit and does not get to its
  end, though the window keeps answering. Replace does not keep case, does not
  work within a selection or across files, and shows no preview. Nothing
  in the scroll bar shows where the hits are. Only the tab in front is
  searched. The bar's text cannot be selected in part and earlier
  searches are not remembered. A hit takes 8 bytes of memory, of a
  pattern 16, so one blank looked for in 30 MB takes 64 MB, and past 10
  million hits the search stops and the count ends in `+`.
- **Find in the whole folder.** What is ignored comes from git's files
  only and cannot be set; "Ignored files" takes in all of it at once.
  The files box is one for all folders, refuses the braces of other
  programs, and does not make the walk through the folder shorter, only
  the reading. The option beside it is not remembered. No replacing
  across files. The
  search starts at Enter and the list is not kept up to date after it.
  At most 1,000 lines of a file are listed, and the search stops at
  20,000 lines in all. A file is read whole, and one over 256 MB is left
  out. A pattern that does not come to an end on one line of megabytes
  (see above) holds up the files after it. A file with unsaved changes
  that is also in the folder under a link with another name is searched
  under that name as it is on disk. The panel cannot be resized and is
  not part of the session.
- **Quick opener.** Every key looks through all the files again on the
  window's thread: 1 to 14 ms with 20,000 files, 17 to 57 ms with
  200,000. What it leaves out comes from git's files only and cannot be
  set, and a file that git ignores cannot be opened from it: the opener
  has no option to take those in, as find in the whole folder has, and
  the file tree is the way to them. Nothing shows which files are open in a tab, and the files used
  last do not come first. A line number takes no column.
- **Themes.** The theme file is not watched: a change shows at the next
  switch or start. There are two themes and no more, and minicode does not
  follow the desktop's light or dark setting.
- **Several cursors.** No selection by columns. Ctrl+Alt+Up and Down
  may be keys the desktop keeps for itself. Ctrl+D has no options: the
  case must match, a place cannot be passed over, and of text that
  repeats without a gap it leaves a character between the places it
  takes. One cursor of several cannot be taken away again. Only the
  cursor put last is kept in view and named in the status line. Paste
  puts the whole clipboard in at every cursor, unless it is whole lines
  taken at as many cursors. The session keeps one. Alt+Up and Down
  move nothing while one of several cursors is on the first or the
  last line. Ctrl+Shift+D copies whole lines only, and only downwards.
- **Two panes.** The open files are one set for both panes: closing a
  tab closes it in both, and a tab cannot be dragged from one row to
  the other. There are two panes and no more, side by side, each half
  as wide, and the line between them cannot be dragged. The split is
  not part of the session. The find bar searches the file of the pane
  that has the keys only. The status line gives the place
  of the cursor that has the keys only. Undo takes back the last step
  of the tab, whichever pane it was made in, and brings the cursor of
  the pane it is pressed in to that step. A cursor of the other pane
  inside text that is replaced by other text keeps its line and
  column, its own text being gone; and text that undo brings back has
  the other pane back in it only if that pane was not moved since. A
  step of undo keeps 24 bytes for every place it changed. Ctrl+\ is the key
  that types `\` by itself, as on a US keyboard.
- **Typing help.** Tabs or spaces, and how many, are read off the lines
  around the cursor and cannot be set, and nothing on screen tells a tab
  from spaces. Tab, Shift+Tab or Ctrl+/ on every line of a 34 MB file
  takes 0.17 to 0.29 s, during which the window does not answer. A
  bracket's partner is looked for within 1 MB. Ctrl+/ is the `/` key
  without Shift, as on a US keyboard, and comments by line only. None of
  it can be switched off.

## 0.1.0 - 2026-12-08

The first working editor: one file in a real window, edited with keyboard and
mouse and saved safely. Not tagged or released. `FEATURES.md` has the full
list of what works and what does not.

### Added

- **Window and editing.** A file named on the command line opens in an SDL2
  window with a built-in 8x16 font, line numbers and a status line. Typing,
  Backspace, Delete (with Ctrl by word), Enter that keeps the indentation,
  Tab, selection with Shift, Ctrl+A, scrolling both ways with wheel and
  scroll bars, resize, zoom 1x to 4x, Ctrl+Q that asks twice when there are
  unsaved changes.
- **Text buffer.** A rope that stays quick on large texts: about 5 µs per
  edit in a 300 MB text. It already serves several cursors at once, though
  nothing in the window makes more than one yet.
- **Files.** A path that does not exist opens empty and is created on the
  first save. A folder, a binary file, a UTF-16 file or an unreadable file is
  refused with the reason in the status line. UTF-8, UTF-8 with BOM and
  Latin-1 are read, and LF or CRLF line ends are kept as found.
- **Safe saving.** Ctrl+S writes a temporary file beside the target and
  renames it into place, so the file on disk is always whole, also when the
  program is killed part-way. A save that fails (read-only file, missing
  folder, folder that allows no new files) keeps the edits and says why.
- **Cursor movement.** Home to the first non-blank and then column 1, End,
  Ctrl+Left/Right by word, Page Up/Down, Ctrl+Home/End. Up and Down keep
  their column through short lines and tabs. Shift extends every move. The
  view follows by the smallest scroll that shows the cursor.
- **Mouse.** Clicks go to the nearest gap between characters, also inside
  tabs, past line ends and below the text. Double-click selects a word,
  triple-click a line, Shift+click extends, a click on a line number selects
  the line. Dragging past any edge keeps scrolling and extending while the
  button is held. Shift+wheel scrolls sideways.
- **Clipboard.** Copy, cut and paste through the system clipboard. Typing or
  pasting replaces the selection, and the cursor ends after pasted text. Copy
  or cut with nothing selected takes the whole line, which is pasted back as
  a whole line above the cursor's line.
- **Script mode.** `--script FILE` drives the editor from a list of commands
  (keys, typing, clicks, held drags, wheel, resize), prints the status line
  and saves screenshots as PNG, for use under `xvfb-run`.
- **Demo scripts** in `demo/`, each leaving pictures in `screenshots/`:
  `edit-and-save.script`, `file-cases.sh` (the awkward file cases and the
  editor killed while saving), `cursor-walk.sh` (34 stops with every movement
  key), `mouse-and-clipboard.sh` (46 stops with the mouse and the clipboard).
- **Documents.** `DESIGN.md`, `FEATURES.md`, this file.

### Fixed while it was being built

- A click 12 to 15 pixels into a tab landed on its far side; the nearer side
  is now measured in pixels.
- A click near the left or right edge of the view shifted the view by up to
  four columns; a click on something visible no longer moves it.
- A click below the last line went to the last line at that column; it now
  goes to the end of the text.
- Dragging past the left edge jumped to column 1 at once, and dragging onto a
  line cut off by the bottom edge did not scroll; both now scroll steadily.
- Copying 18 MB ended the program with an X error. Copies above 4 MB now
  stay inside minicode and the status line says so.
- With hardware drawing left on, SDL started nine extra threads and kept the
  processor busy while idle; the window is now drawn directly, on one thread.

### Known gaps

- No undo or redo.
- No Save As, New or Open: a text without a file name cannot be saved.
- Tab over several selected lines does nothing (and says so) instead of
  indenting them.
- The system clipboard takes at most 4 MB at a time.
- The font has printable ASCII only.
- Checked only under Xvfb, never on a real desktop. A real full disk and a
  power cut during a save were not tried.
