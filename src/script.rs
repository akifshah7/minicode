//! Script mode: a text file of commands that drive the editor with nobody at
//! the keyboard. Every command becomes the same events real input produces.
//!
//! One command per line; blank lines and lines starting with `#` are skipped.
//!
//! ```text
//! type TEXT                 type the rest of the line, a key at a time
//! key CHORD [COUNT]         press a key, e.g. `key ctrl+s`, `key shift+down 3`
//! click PLACE [shift|ctrl]  click the left button; with `ctrl` the click
//!                           adds a cursor
//! doubleclick PLACE [ctrl]  select a word
//! tripleclick PLACE [ctrl]  select a line
//! drag PLACE PLACE          press at the first place, release at the second
//! press PLACE [shift|ctrl]  press the left button and keep it down
//! move PLACE                move the mouse, dragging if the button is down
//! hold MILLISECONDS         let that much time pass for the editor, at once,
//!                           as when the mouse is held still during a drag
//!                           or the typing stops for a while
//! release                   let the button go where the mouse is
//! wheel up|down|left|right [COUNT] [shift|ctrl]
//! resize WIDTH HEIGHT       resize the window
//! screenshot FILE.png       save a picture of the window
//! status [LABEL]            print the status line, after LABEL if given
//! tabs [LABEL]              print the tab bar: the names in order, the active
//!                           one in brackets, a star on unsaved ones; in a
//!                           window that is split, the row of the left pane
//!                           and that of the right one
//! tree [LABEL]              print the file tree as it is in view: `>` before
//!                           a closed folder, `v` before an open one
//! text [LABEL]              print the lines of text in view, with `|` at the
//!                           cursor and `[` `]` around what is selected
//! colours [LABEL]           print the lines of text in view, each with a line
//!                           under it that has a letter below every coloured
//!                           character: c comment, s string, e escape,
//!                           n number, v named value, k keyword, t type,
//!                           f function, m attribute or macro, l lifetime,
//!                           y JSON name, x error; in Markdown h heading,
//!                           b strong, i emphasis, d code, a link, u address,
//!                           r list or quote sign, q quoted text
//! bracket [LABEL]           print which bracket at the cursor is picked out,
//!                           and where its partner is
//! theme [LABEL]             print which theme is in use and where it comes
//!                           from
//! find [LABEL]              print the find bar: what it asks for, which hit
//!                           the cursor is at and how many there are (or
//!                           what is wrong with the pattern), its options,
//!                           how many hits are marked in the lines in view,
//!                           what it replaces with, and where the keys go
//! results [LABEL]           print the results panel of find in the whole
//!                           folder: what its box asks for, what stands
//!                           beside the box, its options and where the keys
//!                           go; the line that sums up what was found; and
//!                           the rows in view, `v` before a file whose lines
//!                           are listed and `>` before one whose lines are
//!                           folded away, every line with its number and
//!                           `[` `]` around its hits, and `->` before the
//!                           row that is picked out
//! opener [LABEL]            print the quick opener: what its box asks for and
//!                           what stands under the box; then the files in
//!                           view, each by its path below the folder, with
//!                           `[` `]` around the letters that were typed and
//!                           `->` before the one that is picked out
//! panes [LABEL]             print the panes of the window: one, or two with
//!                           which of them has the keys; of each, the lines
//!                           it shows and where its cursor is
//! minimap [LABEL]           print the minimap, of each pane in a window
//!                           that is split: how many pixels wide and high
//!                           its picture is, how many rows of it a line of
//!                           the text has or how many lines share a row,
//!                           and which rows are marked for the lines on
//!                           screen
//! folder go-on|wait         `folder go-on`: the commands that follow do not
//!                           wait for a search of the folder to finish, so
//!                           that they run while it is going on; `folder
//!                           wait` waits for it, and the commands after it
//!                           wait again
//! reading go-on|wait       a big file is read while the window is open (see
//!                           `document/load.rs`), and every command waits
//!                           until all of it is there, so that a script
//!                           finds the same every time. After `reading
//!                           go-on` the commands do not wait: they run
//!                           while the file is being read, and `wait` lets
//!                           it be read meanwhile, with the work that the
//!                           window does on it when it is left alone.
//!                           `reading wait` waits for the end, and the
//!                           commands after it wait again
//! wait MILLISECONDS         pause for real; the editor's own clock, which
//!                           only `hold` moves, stands still
//! quit                      stop here
//! ```
//!
//! A PLACE is either `X Y` in pixels or `LINE:COL` in the text (both from 1),
//! which must be in view. Pixels may lie outside the window, as they do when
//! a drag leaves it. `tab:N` is the Nth tab from the left and `close:N` the
//! cross that closes it. `tree:NAME` is a row of the file tree, named by its
//! path below the tree's folder (`tree:src/main.rs`; no spaces). These too
//! must be in view. `find:case`, `find:word` and `find:regex` are the three
//! options of the find bar, `find:close` its cross, `find:text` the box its
//! text is typed into and `find:more` the arrow that opens its second row;
//! in that row `find:replace` is the box for what a hit is replaced with,
//! and `find:one` and `find:all` are the two buttons. The bar must be open.
//! `results:text` is the box of the results panel, `results:case`,
//! `results:word` and `results:regex` its options, `results:files` its
//! files box, `results:ignored` the option beside that, `results:close`
//! its cross, and `results:N` the Nth of its rows in view, from 1. The
//! panel must be open. `opener:text` is the box of the quick opener and
//! `opener:N` the Nth of its files in view, from 1; it must be open too.
//! `status:ends` is where the status line says what line ends the file
//! has, to click on; a message too long to stand beside that hides it.
//! `pane:1` is the middle of the left pane's text and `pane:2` of the
//! right one's, in a window that Ctrl+\ has split: a click there gives
//! that pane the keys. A `LINE:COL` is a place in the pane that has them,
//! and `tab:N` and `close:N` are in the row of tabs over it;
//! `pane:1:tab:N` and `pane:2:close:N` name a tab, or its cross, in the
//! row of either pane. `map:LINE` is the row of the minimap that line
//! LINE of the text is in, in the pane that has the keys, and
//! `pane:1:map:LINE` and `pane:2:map:LINE` are that row in the minimap
//! of either pane; the line need not be in view, but the pane must be
//! wide enough to have a minimap.
//!
//! After every command the find bar's search is left to finish, and so is
//! a replacing of every hit, and a search of the folder, so that what a
//! script prints and pictures does not depend on how fast it ran. Only
//! after `folder go-on` is a search of the folder not waited for: what is
//! printed and pictured until the next `folder wait` depends on how far the
//! search has got. The listing of the folder that the quick opener asks
//! for is always waited for.

use crate::app::App;
use crate::event::{Button, Event, Key, Mods};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Place {
    Pixel(i32, i32),
    Cell(usize, usize),
    Tab(usize),
    TabClose(usize),
    Tree(String),
    Find(String),
    Results(String),
    Opener(String),
    /// Where the status line says what line ends the file has.
    LineEnds,
    Pane(usize),
    /// A tab in the row of tabs over a pane, or its close cross: the
    /// pane, the tab, and whether it is the cross.
    PaneTab(usize, usize, bool),
    /// The row of a line in the minimap of the pane that has the keys.
    Map(usize),
    /// The same in the minimap of a pane: the pane and the line.
    PaneMap(usize, usize),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Command {
    Type(String),
    Key {
        key: Key,
        mods: Mods,
        count: usize,
    },
    Click {
        at: Place,
        clicks: u8,
        mods: Mods,
    },
    Drag {
        from: Place,
        to: Place,
    },
    Press {
        at: Place,
        mods: Mods,
    },
    Move(Place),
    Hold(u64),
    Release,
    Wheel {
        dx: i32,
        dy: i32,
        mods: Mods,
    },
    Resize(i32, i32),
    Screenshot(String),
    Status(String),
    Tabs(String),
    Tree(String),
    Text(String),
    Colours(String),
    Bracket(String),
    Theme(String),
    Find(String),
    Results(String),
    Opener(String),
    Panes(String),
    Minimap(String),
    /// Whether the commands that follow wait for a search of the folder.
    FolderWait(bool),
    /// Whether they wait for a big file to have been read to its end.
    ReadingWait(bool),
    Wait(u64),
    Quit,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Step {
    /// Line of the script file, for error messages.
    pub line: usize,
    pub command: Command,
}

/// What the caller, who owns the window, has to do after a command.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Request {
    Nothing,
    Resize(i32, i32),
    Screenshot(String),
    /// Print this line on standard output.
    Print(String),
    /// Wait for a search of the folder after every command, or do not.
    FolderWait(bool),
    /// Wait before every command until the files that are being read
    /// have been read to their ends, or do not.
    ReadingWait(bool),
    Wait(u64),
    Quit,
}

pub fn parse(source: &str) -> Result<Vec<Step>, String> {
    let mut steps = Vec::new();
    for (n, line) in source.lines().enumerate() {
        let line = line.trim_start();
        if line.trim_end().is_empty() || line.starts_with('#') {
            continue;
        }
        let command = parse_line(line).map_err(|e| format!("line {}: {e}", n + 1))?;
        steps.push(Step {
            line: n + 1,
            command,
        });
    }
    Ok(steps)
}

fn parse_line(line: &str) -> Result<Command, String> {
    let (name, rest) = line
        .split_once(char::is_whitespace)
        .unwrap_or((line.trim_end(), ""));
    if name == "type" {
        // Everything after the one separating space is typed as it stands.
        return if rest.is_empty() {
            Err("type needs some text".to_string())
        } else {
            Ok(Command::Type(rest.to_string()))
        };
    }
    let mut words: Vec<&str> = rest.split_whitespace().collect();
    let command = match name {
        "key" => {
            let chord = take(&mut words, "a key")?;
            let (key, mods) = parse_chord(chord)?;
            let count = if words.is_empty() {
                1
            } else {
                number(take(&mut words, "a count")?)?
            };
            Command::Key { key, mods, count }
        }
        "click" | "doubleclick" | "tripleclick" => {
            let at = place(&mut words)?;
            let mods = held(&mut words);
            let clicks = match name {
                "click" => 1,
                "doubleclick" => 2,
                _ => 3,
            };
            Command::Click { at, clicks, mods }
        }
        "drag" => Command::Drag {
            from: place(&mut words)?,
            to: place(&mut words)?,
        },
        "press" => {
            let at = place(&mut words)?;
            let mods = held(&mut words);
            Command::Press { at, mods }
        }
        "move" => Command::Move(place(&mut words)?),
        "hold" => Command::Hold(number(take(&mut words, "a time in milliseconds")?)?),
        "release" => Command::Release,
        "wheel" => {
            let (dx, dy) = match take(&mut words, "a direction")? {
                "up" => (0, 1),
                "down" => (0, -1),
                "left" => (-1, 0),
                "right" => (1, 0),
                other => return Err(format!("unknown wheel direction {other:?}")),
            };
            let mut count = 1i32;
            let mut mods = Mods::NONE;
            while !words.is_empty() {
                match take(&mut words, "")? {
                    "shift" => mods.shift = true,
                    "ctrl" => mods.ctrl = true,
                    n => count = number(n)?,
                }
            }
            Command::Wheel {
                dx: dx * count,
                dy: dy * count,
                mods,
            }
        }
        "resize" => Command::Resize(
            number(take(&mut words, "a width")?)?,
            number(take(&mut words, "a height")?)?,
        ),
        "screenshot" => {
            let path = rest.trim();
            if path.is_empty() {
                return Err("screenshot needs a file name".to_string());
            }
            words.clear();
            Command::Screenshot(path.to_string())
        }
        "status" => {
            words.clear();
            Command::Status(rest.trim().to_string())
        }
        "tabs" => {
            words.clear();
            Command::Tabs(rest.trim().to_string())
        }
        "tree" => {
            words.clear();
            Command::Tree(rest.trim().to_string())
        }
        "text" => {
            words.clear();
            Command::Text(rest.trim().to_string())
        }
        "colours" => {
            words.clear();
            Command::Colours(rest.trim().to_string())
        }
        "bracket" => {
            words.clear();
            Command::Bracket(rest.trim().to_string())
        }
        "theme" => {
            words.clear();
            Command::Theme(rest.trim().to_string())
        }
        "find" => {
            words.clear();
            Command::Find(rest.trim().to_string())
        }
        "results" => {
            words.clear();
            Command::Results(rest.trim().to_string())
        }
        "opener" => {
            words.clear();
            Command::Opener(rest.trim().to_string())
        }
        "panes" => {
            words.clear();
            Command::Panes(rest.trim().to_string())
        }
        "minimap" => {
            words.clear();
            Command::Minimap(rest.trim().to_string())
        }
        "folder" => match take(&mut words, "go-on or wait")? {
            "go-on" => Command::FolderWait(false),
            "wait" => Command::FolderWait(true),
            other => {
                return Err(format!(
                    "folder is followed by go-on or wait, not {other:?}"
                ));
            }
        },
        "reading" => match take(&mut words, "go-on or wait")? {
            "go-on" => Command::ReadingWait(false),
            "wait" => Command::ReadingWait(true),
            other => {
                return Err(format!(
                    "reading is followed by go-on or wait, not {other:?}"
                ));
            }
        },
        "wait" => Command::Wait(number(take(&mut words, "a time in milliseconds")?)?),
        "quit" => Command::Quit,
        other => return Err(format!("unknown command {other:?}")),
    };
    match words.first() {
        Some(extra) => Err(format!("unexpected {extra:?}")),
        None => Ok(command),
    }
}

fn take<'a>(words: &mut Vec<&'a str>, what: &str) -> Result<&'a str, String> {
    if words.is_empty() {
        Err(format!("expected {what}"))
    } else {
        Ok(words.remove(0))
    }
}

/// The key held down with a click, if the next word names one.
fn held(words: &mut Vec<&str>) -> Mods {
    let mut mods = Mods::NONE;
    match words.first() {
        Some(&"shift") => mods.shift = true,
        Some(&"ctrl") => mods.ctrl = true,
        _ => return mods,
    }
    words.remove(0);
    mods
}

fn number<T: std::str::FromStr>(word: &str) -> Result<T, String> {
    word.parse()
        .map_err(|_| format!("{word:?} is not a number"))
}

fn place(words: &mut Vec<&str>) -> Result<Place, String> {
    let first = take(words, "a place (X Y or LINE:COL)")?;
    if let Some((what @ ("tab" | "close"), n)) = first.split_once(':') {
        let n: usize = number(n)?;
        if n == 0 {
            return Err("tabs count from 1".to_string());
        }
        return Ok(if what == "tab" {
            Place::Tab(n)
        } else {
            Place::TabClose(n)
        });
    }
    if let Some(line) = first.strip_prefix("map:") {
        return match number(line)? {
            0 => Err("lines count from 1".to_string()),
            line => Ok(Place::Map(line)),
        };
    }
    if let Some(name) = first.strip_prefix("tree:") {
        if name.is_empty() {
            return Err("tree: needs the name of a file or folder".to_string());
        }
        return Ok(Place::Tree(name.to_string()));
    }
    if let Some(part) = first.strip_prefix("find:") {
        let parts = [
            "case", "word", "regex", "close", "text", "more", "replace", "one", "all",
        ];
        if !parts.contains(&part) {
            return Err(format!(
                "the find bar has case, word, regex, close, text, more, replace, one and all, \
                 not {part:?}"
            ));
        }
        return Ok(Place::Find(part.to_string()));
    }
    if let Some(part) = first.strip_prefix("results:") {
        let parts = ["text", "files", "case", "word", "regex", "ignored", "close"];
        let row = part.parse::<usize>().is_ok_and(|row| row > 0);
        if !parts.contains(&part) && !row {
            return Err(format!(
                "the results panel has text, files, case, word, regex, ignored, close and its rows \
                 from 1, not {part:?}"
            ));
        }
        return Ok(Place::Results(part.to_string()));
    }
    if let Some(part) = first.strip_prefix("opener:") {
        let row = part.parse::<usize>().is_ok_and(|row| row > 0);
        if part != "text" && !row {
            return Err(format!(
                "the quick opener has text and its files from 1, not {part:?}"
            ));
        }
        return Ok(Place::Opener(part.to_string()));
    }
    if let Some(part) = first.strip_prefix("status:") {
        return match part {
            "ends" => Ok(Place::LineEnds),
            _ => Err(format!("the status line has ends, not {part:?}")),
        };
    }
    if let Some(rest) = first.strip_prefix("pane:") {
        let (pane, tab) = match rest.split_once(':') {
            Some((pane, tab)) => (pane, Some(tab)),
            None => (rest, None),
        };
        let pane = match number(pane)? {
            n @ (1 | 2) => n,
            _ => return Err("the panes are pane:1, on the left, and pane:2".to_string()),
        };
        let Some(tab) = tab else {
            return Ok(Place::Pane(pane));
        };
        return match tab.split_once(':') {
            Some((what @ ("tab" | "close"), n)) => match number(n)? {
                0 => Err("tabs count from 1".to_string()),
                n => Ok(Place::PaneTab(pane, n, what == "close")),
            },
            Some(("map", line)) => match number(line)? {
                0 => Err("lines count from 1".to_string()),
                line => Ok(Place::PaneMap(pane, line)),
            },
            _ => Err(format!(
                "after pane:{pane} comes :tab:N, :close:N or :map:LINE, not {tab:?}"
            )),
        };
    }
    if let Some((line, col)) = first.split_once(':') {
        let (line, col): (usize, usize) = (number(line)?, number(col)?);
        if line == 0 || col == 0 {
            return Err("lines and columns count from 1".to_string());
        }
        return Ok(Place::Cell(line, col));
    }
    Ok(Place::Pixel(
        number(first)?,
        number(take(words, "a Y position")?)?,
    ))
}

fn parse_chord(chord: &str) -> Result<(Key, Mods), String> {
    let mut mods = Mods::NONE;
    let mut rest = chord;
    loop {
        let lower = rest.to_ascii_lowercase();
        let cut = if lower.starts_with("ctrl+") {
            mods.ctrl = true;
            5
        } else if lower.starts_with("shift+") {
            mods.shift = true;
            6
        } else if lower.starts_with("alt+") {
            mods.alt = true;
            4
        } else {
            break;
        };
        rest = &rest[cut..];
    }
    let lower = rest.to_ascii_lowercase();
    let key = match lower.as_str() {
        "enter" | "return" => Key::Enter,
        "backspace" => Key::Backspace,
        "delete" | "del" => Key::Delete,
        "tab" => Key::Tab,
        "escape" | "esc" => Key::Escape,
        "left" => Key::Left,
        "right" => Key::Right,
        "up" => Key::Up,
        "down" => Key::Down,
        "home" => Key::Home,
        "end" => Key::End,
        "pageup" => Key::PageUp,
        "pagedown" => Key::PageDown,
        "insert" => Key::Insert,
        "space" => Key::Char(' '),
        "plus" => Key::Char('+'),
        "minus" => Key::Char('-'),
        name => {
            let mut chars = name.chars();
            match (chars.next(), chars.as_str()) {
                (Some(c), "") if (' '..='~').contains(&c) => Key::Char(c),
                (Some('f'), n) if n.parse().is_ok_and(|n: u8| (1..=12).contains(&n)) => {
                    Key::F(n.parse().unwrap())
                }
                _ => return Err(format!("unknown key {chord:?}")),
            }
        }
    };
    Ok((key, mods))
}

fn pixel(app: &App, place: &Place) -> Result<(i32, i32), String> {
    match *place {
        Place::Pixel(x, y) => Ok((x, y)),
        Place::Cell(line, col) => app
            .cell_to_pixel(line, col)
            .ok_or(format!("line {line}, column {col} is not in view")),
        Place::Tab(n) => app
            .tab_pixel(n, false)
            .ok_or(format!("tab {n} is not in view")),
        Place::TabClose(n) => app
            .tab_pixel(n, true)
            .ok_or(format!("the close cross of tab {n} is not in view")),
        Place::Tree(ref name) => app
            .tree_pixel(name)
            .ok_or(format!("{name} is not in view in the file tree")),
        Place::Find(ref part) => app.find_pixel(part).ok_or(match app.find_pixel("close") {
            Some(_) => format!("the find bar does not show {part} as it is"),
            None => "the find bar is not open".to_string(),
        }),
        Place::Results(ref part) => {
            app.results_pixel(part)
                .ok_or(match app.results_pixel("close") {
                    Some(_) => format!("the results panel has no row {part} in view"),
                    None => "the results panel is not open".to_string(),
                })
        }
        Place::Opener(ref part) => app
            .opener_pixel(part)
            .ok_or(match app.opener_pixel("text") {
                Some(_) => format!("the quick opener has no file {part} in view"),
                None => "the quick opener is not open".to_string(),
            }),
        Place::LineEnds => app.line_ends_pixel().ok_or(
            "the status line does not show the line ends: a message or a file name is there"
                .to_string(),
        ),
        Place::Pane(n) => app.pane_pixel(n).ok_or(match n {
            1 => "the left pane has no room for text".to_string(),
            _ => "the window is not split: there is no second pane".to_string(),
        }),
        Place::PaneTab(pane, n, close) => {
            app.pane_tab_pixel(pane, n, close)
                .ok_or(match (app.pane_pixel(2), close) {
                    (None, _) => "the window is not split: each pane has its tabs then".to_string(),
                    (_, false) => format!("tab {n} of pane {pane} is not in view"),
                    (_, true) => {
                        format!("the close cross of tab {n} of pane {pane} is not in view")
                    }
                })
        }
        Place::Map(line) => app.map_pixel(line).ok_or(no_map_row(app, 1, line)),
        Place::PaneMap(pane, line) => {
            app.pane_map_pixel(pane, line)
                .ok_or(match app.pane_pixel(pane) {
                    None => "the window is not split: there is no second pane".to_string(),
                    Some(_) => no_map_row(app, pane, line),
                })
        }
    }
}

/// Why a minimap has no row to click for `line`: `pane` is one that has
/// a line 1 there if it has a minimap at all.
fn no_map_row(app: &App, pane: usize, line: usize) -> String {
    match app.pane_map_pixel(pane, 1) {
        Some(_) => format!("the text has no line {line}"),
        None => "the pane is too narrow to have a minimap".to_string(),
    }
}

/// Feeds one command to the editor. Anything that needs the window is
/// handed back to the caller.
pub fn run(app: &mut App, command: &Command) -> Result<Request, String> {
    match command {
        Command::Type(text) => {
            // A keyboard sends one character at a time, and how typing is
            // taken back by undo depends on it.
            for ch in text.chars() {
                app.handle(Event::Text(ch.to_string()));
            }
        }
        Command::Key { key, mods, count } => {
            for _ in 0..*count {
                app.handle(Event::Key {
                    key: *key,
                    mods: *mods,
                });
            }
        }
        Command::Click { at, clicks, mods } => {
            let (x, y) = pixel(app, at)?;
            app.handle(Event::MouseMove { x, y });
            // A real double click arrives as a single click followed by a double one.
            for n in 1..=*clicks {
                app.handle(Event::MouseDown {
                    x,
                    y,
                    button: Button::Left,
                    clicks: n,
                    mods: *mods,
                });
                app.handle(Event::MouseUp {
                    x,
                    y,
                    button: Button::Left,
                });
            }
        }
        Command::Drag { from, to } => {
            let (x0, y0) = pixel(app, from)?;
            let (x1, y1) = pixel(app, to)?;
            app.handle(Event::MouseMove { x: x0, y: y0 });
            app.handle(Event::MouseDown {
                x: x0,
                y: y0,
                button: Button::Left,
                clicks: 1,
                mods: Mods::NONE,
            });
            const STEPS: i32 = 8;
            for i in 1..=STEPS {
                app.handle(Event::MouseMove {
                    x: x0 + (x1 - x0) * i / STEPS,
                    y: y0 + (y1 - y0) * i / STEPS,
                });
            }
            app.handle(Event::MouseUp {
                x: x1,
                y: y1,
                button: Button::Left,
            });
        }
        Command::Press { at, mods } => {
            let (x, y) = pixel(app, at)?;
            app.handle(Event::MouseMove { x, y });
            app.handle(Event::MouseDown {
                x,
                y,
                button: Button::Left,
                clicks: 1,
                mods: *mods,
            });
        }
        Command::Move(to) => {
            let (x, y) = pixel(app, to)?;
            app.handle(Event::MouseMove { x, y });
        }
        Command::Hold(ms) => {
            // Time moves as it does in a real window: forward to whenever
            // the editor next wants to be woken, then a tick.
            let mut left = *ms;
            while left > 0 {
                let step = app.wait_ms().unwrap_or(left).clamp(1, left);
                app.set_time(app.time() + step);
                app.handle(Event::Tick);
                left -= step;
            }
        }
        Command::Release => {
            let (x, y) = app.mouse();
            app.handle(Event::MouseUp {
                x,
                y,
                button: Button::Left,
            });
        }
        Command::Wheel { dx, dy, mods } => app.handle(Event::Wheel {
            dx: *dx,
            dy: *dy,
            mods: *mods,
        }),
        Command::Resize(w, h) => return Ok(Request::Resize(*w, *h)),
        Command::Screenshot(path) => return Ok(Request::Screenshot(path.clone())),
        Command::Status(label) => {
            let status = app.status_line();
            let line = if label.is_empty() {
                status
            } else {
                format!("{label}: {status}")
            };
            return Ok(Request::Print(line));
        }
        Command::Tabs(label) => {
            let tabs = app.tab_line();
            let line = if label.is_empty() {
                tabs
            } else {
                format!("{label}: {tabs}")
            };
            return Ok(Request::Print(line));
        }
        Command::Tree(label) => {
            let mut lines = app.tree_lines();
            if !label.is_empty() {
                lines.insert(0, format!("{label}:"));
            }
            return Ok(Request::Print(lines.join("\n")));
        }
        Command::Text(label) => {
            let mut lines: Vec<String> = app
                .text_lines()
                .iter()
                .map(|line| format!("    {line}"))
                .collect();
            if !label.is_empty() {
                lines.insert(0, format!("{label}:"));
            }
            return Ok(Request::Print(lines.join("\n")));
        }
        Command::Colours(label) => {
            let mut lines: Vec<String> = app
                .colour_lines()
                .iter()
                .map(|line| format!("    {line}").trim_end().to_string())
                .collect();
            if !label.is_empty() {
                lines.insert(0, format!("{label}:"));
            }
            return Ok(Request::Print(lines.join("\n")));
        }
        Command::Bracket(label) => {
            let found = app.bracket_line();
            let line = if label.is_empty() {
                found
            } else {
                format!("{label}: {found}")
            };
            return Ok(Request::Print(line));
        }
        Command::Theme(label) => {
            let theme = app.theme_line();
            let line = if label.is_empty() {
                theme
            } else {
                format!("{label}: {theme}")
            };
            return Ok(Request::Print(line));
        }
        Command::Find(label) => {
            let find = app.find_line();
            let line = if label.is_empty() {
                find
            } else {
                format!("{label}: {find}")
            };
            return Ok(Request::Print(line));
        }
        Command::Results(label) => {
            let mut lines = app.results_lines();
            if !label.is_empty() {
                lines[0] = format!("{label}: {}", lines[0]);
            }
            return Ok(Request::Print(lines.join("\n")));
        }
        Command::Opener(label) => {
            let mut lines = app.opener_lines();
            if !label.is_empty() {
                lines[0] = format!("{label}: {}", lines[0]);
            }
            return Ok(Request::Print(lines.join("\n")));
        }
        Command::Panes(label) => {
            let panes = app.panes_line();
            let line = if label.is_empty() {
                panes
            } else {
                format!("{label}: {panes}")
            };
            return Ok(Request::Print(line));
        }
        Command::Minimap(label) => {
            let map = app.map_line();
            return Ok(Request::Print(match label.is_empty() {
                true => format!("minimap: {map}"),
                false => format!("{label}: minimap: {map}"),
            }));
        }
        Command::FolderWait(wait) => return Ok(Request::FolderWait(*wait)),
        Command::ReadingWait(wait) => return Ok(Request::ReadingWait(*wait)),
        Command::Wait(ms) => return Ok(Request::Wait(*ms)),
        Command::Quit => return Ok(Request::Quit),
    }
    Ok(Request::Nothing)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::MemoryClipboard;
    use crate::document::Document;
    use crate::document::tests::TestDir;
    use crate::editor::Editor;

    fn commands(source: &str) -> Vec<Command> {
        parse(source)
            .unwrap()
            .into_iter()
            .map(|s| s.command)
            .collect()
    }

    #[test]
    fn commands_are_parsed() {
        let ctrl_shift = Mods {
            ctrl: true,
            shift: true,
            alt: false,
        };
        assert_eq!(
            commands(
                "# a comment\n\n  type  two spaces, kept #not a comment \nkey ctrl+s\nkey Shift+Down 3\nkey ctrl+shift+left\n\
                 key a\nkey ctrl+plus\nkey f5\nkey ;\nclick 10 20\nclick 3:5 shift\ndoubleclick 1:1\ntripleclick 7 8\n\
                 drag 1:2 3:4\ndrag 5 6 2:9\nwheel down 4\nwheel left shift\nwheel up 2 ctrl\nresize 800 600\n\
                 screenshot scratch/my shot.png\nstatus\nstatus after the first Home \nwait 50\nquit\n"
            ),
            [
                Command::Type(" two spaces, kept #not a comment ".to_string()),
                Command::Key {
                    key: Key::Char('s'),
                    mods: Mods::CTRL,
                    count: 1
                },
                Command::Key {
                    key: Key::Down,
                    mods: Mods::SHIFT,
                    count: 3
                },
                Command::Key {
                    key: Key::Left,
                    mods: ctrl_shift,
                    count: 1
                },
                Command::Key {
                    key: Key::Char('a'),
                    mods: Mods::NONE,
                    count: 1
                },
                Command::Key {
                    key: Key::Char('+'),
                    mods: Mods::CTRL,
                    count: 1
                },
                Command::Key {
                    key: Key::F(5),
                    mods: Mods::NONE,
                    count: 1
                },
                Command::Key {
                    key: Key::Char(';'),
                    mods: Mods::NONE,
                    count: 1
                },
                Command::Click {
                    at: Place::Pixel(10, 20),
                    clicks: 1,
                    mods: Mods::NONE
                },
                Command::Click {
                    at: Place::Cell(3, 5),
                    clicks: 1,
                    mods: Mods::SHIFT
                },
                Command::Click {
                    at: Place::Cell(1, 1),
                    clicks: 2,
                    mods: Mods::NONE
                },
                Command::Click {
                    at: Place::Pixel(7, 8),
                    clicks: 3,
                    mods: Mods::NONE
                },
                Command::Drag {
                    from: Place::Cell(1, 2),
                    to: Place::Cell(3, 4)
                },
                Command::Drag {
                    from: Place::Pixel(5, 6),
                    to: Place::Cell(2, 9)
                },
                Command::Wheel {
                    dx: 0,
                    dy: -4,
                    mods: Mods::NONE
                },
                Command::Wheel {
                    dx: -1,
                    dy: 0,
                    mods: Mods::SHIFT
                },
                Command::Wheel {
                    dx: 0,
                    dy: 2,
                    mods: Mods::CTRL
                },
                Command::Resize(800, 600),
                Command::Screenshot("scratch/my shot.png".to_string()),
                Command::Status(String::new()),
                Command::Status("after the first Home".to_string()),
                Command::Wait(50),
                Command::Quit,
            ]
        );
    }

    #[test]
    fn mouse_holding_commands_are_parsed() {
        assert_eq!(
            commands(
                "press 4:7\npress 10 20 shift\nmove 300 -15\nmove 2:3\nhold 250\nrelease\n\
                 click 3:5 ctrl\ndoubleclick 1:1 ctrl\npress 2:2 ctrl"
            ),
            [
                Command::Press {
                    at: Place::Cell(4, 7),
                    mods: Mods::NONE
                },
                Command::Press {
                    at: Place::Pixel(10, 20),
                    mods: Mods::SHIFT
                },
                Command::Move(Place::Pixel(300, -15)),
                Command::Move(Place::Cell(2, 3)),
                Command::Hold(250),
                Command::Release,
                Command::Click {
                    at: Place::Cell(3, 5),
                    clicks: 1,
                    mods: Mods::CTRL
                },
                Command::Click {
                    at: Place::Cell(1, 1),
                    clicks: 2,
                    mods: Mods::CTRL
                },
                Command::Press {
                    at: Place::Cell(2, 2),
                    mods: Mods::CTRL
                },
            ]
        );
    }

    #[test]
    fn a_held_drag_outside_the_text_scrolls_as_time_passes() {
        let text: String = (1..=100).map(|i| format!("line {i}\n")).collect();
        let editor = Editor::new(Document::from_bytes(text.into_bytes()));
        let mut app = App::new(editor, Box::new(MemoryClipboard::default()), 640, 400);
        let script = "press 2:1\nmove 200 395\nhold 500\nrelease\nhold 500";
        for step in parse(script).unwrap() {
            run(&mut app, &step.command).unwrap();
        }
        // Half a second is ten steps; how far each goes is the editor's business.
        assert!(app.editor().top >= 10, "top is {}", app.editor().top);
        let selected = app.editor().selected_text().unwrap();
        assert!(selected.starts_with("line 2\nline 3\n"));
        assert_eq!(app.editor().cursor().anchor, 7);
        let top = app.editor().top;
        run(&mut app, &Command::Hold(500)).unwrap();
        assert_eq!(app.editor().top, top, "nothing is held any more");
    }

    #[test]
    fn mistakes_are_reported_with_their_line() {
        for (source, problem) in [
            (
                "key ctrl+s\nfrobnicate",
                "line 2: unknown command \"frobnicate\"",
            ),
            ("key", "line 1: expected a key"),
            ("key ctrl+banana", "line 1: unknown key \"ctrl+banana\""),
            ("key f13", "line 1: unknown key \"f13\""),
            ("key down many", "line 1: \"many\" is not a number"),
            ("click 10", "line 1: expected a Y position"),
            ("click 0:4", "line 1: lines and columns count from 1"),
            ("click 1 2 3", "line 1: unexpected \"3\""),
            (
                "\n\nwheel sideways",
                "line 3: unknown wheel direction \"sideways\"",
            ),
            ("type", "line 1: type needs some text"),
            ("screenshot", "line 1: screenshot needs a file name"),
            ("quit now", "line 1: unexpected \"now\""),
            ("resize 800", "line 1: expected a height"),
            ("click tab:0", "line 1: tabs count from 1"),
            (
                "click tree:",
                "line 1: tree: needs the name of a file or folder",
            ),
            ("click close:x", "line 1: \"x\" is not a number"),
        ] {
            assert_eq!(parse(source).unwrap_err(), problem);
        }
    }

    #[test]
    fn a_script_edits_and_saves_a_file() {
        let dir = TestDir::new("script");
        let path = dir.file("todo.txt");
        std::fs::write(&path, "buy milk\nwalk the dog\ncall mum\n").unwrap();
        let editor = Editor::new(Document::open(&path).unwrap());
        let mut app = App::new(editor, Box::new(MemoryClipboard::default()), 640, 400);

        let script = "\
            # replace a word, move a line to the top, add a line at the end\n\
            doubleclick 1:6\n\
            type bread\n\
            tripleclick 3:2\n\
            key ctrl+x\n\
            key ctrl+home\n\
            key ctrl+v\n\
            drag 3:1 3:5\n\
            key delete\n\
            type run with\n\
            key ctrl+end\n\
            type done\n\
            key enter\n\
            key ctrl+s\n\
            screenshot unused.png\n\
            quit\n\
            type never reached\n";
        let mut requests = Vec::new();
        for step in parse(script).unwrap() {
            let request = run(&mut app, &step.command).unwrap();
            app.render();
            if request == Request::Quit {
                break;
            }
            requests.push(request);
        }
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            "call mum\nbuy bread\nrun with the dog\ndone\n"
        );
        assert!(!app.editor().doc.modified);
        assert_eq!(
            requests.last(),
            Some(&Request::Screenshot("unused.png".to_string()))
        );
        assert!(
            requests[..requests.len() - 1]
                .iter()
                .all(|r| *r == Request::Nothing)
        );
    }

    #[test]
    fn places_outside_the_view_are_errors() {
        let editor = Editor::new(Document::from_bytes(b"short".to_vec()));
        let mut app = App::new(editor, Box::new(MemoryClipboard::default()), 640, 400);
        let click = Command::Click {
            at: Place::Cell(500, 1),
            clicks: 1,
            mods: Mods::NONE,
        };
        assert_eq!(
            run(&mut app, &click).unwrap_err(),
            "line 500, column 1 is not in view"
        );
        app.handle(Event::Text("hi".to_string()));
        let status = run(&mut app, &Command::Status("typed".to_string())).unwrap();
        assert_eq!(
            status,
            Request::Print("typed: untitled *  |  Ln 1, Col 3   1 line   UTF-8   LF".to_string())
        );
        let resize = run(&mut app, &Command::Resize(300, 200)).unwrap();
        assert_eq!(resize, Request::Resize(300, 200));
    }

    #[test]
    fn a_script_works_with_tabs() {
        assert_eq!(
            commands("click tab:2\nclick close:3\ntabs\ntabs after closing "),
            [
                Command::Click {
                    at: Place::Tab(2),
                    clicks: 1,
                    mods: Mods::NONE
                },
                Command::Click {
                    at: Place::TabClose(3),
                    clicks: 1,
                    mods: Mods::NONE
                },
                Command::Tabs(String::new()),
                Command::Tabs("after closing".to_string()),
            ]
        );

        let editor = Editor::new(Document::from_bytes(b"first".to_vec()));
        let mut app = App::new(editor, Box::new(MemoryClipboard::default()), 640, 400);
        let mut printed = Vec::new();
        let source = "key ctrl+n\ntype second\nkey ctrl+n\ntabs\nclick tab:1\ntabs one\n\
                      key ctrl+tab\ntabs\nclick close:3\ntabs\nclick close:2\nclick close:2\ntabs";
        for step in parse(source).unwrap() {
            if let Request::Print(line) = run(&mut app, &step.command).unwrap() {
                printed.push(line);
            }
        }
        assert_eq!(
            printed,
            [
                "untitled  untitled *  [untitled]",
                "one: [untitled]  untitled *  untitled",
                "untitled  [untitled *]  untitled",
                "untitled  [untitled *]",
                "[untitled]",
            ]
        );
        let click = |at| Command::Click {
            at,
            clicks: 1,
            mods: Mods::NONE,
        };
        assert_eq!(
            run(&mut app, &click(Place::Tab(2))).unwrap_err(),
            "tab 2 is not in view"
        );
        assert_eq!(
            run(&mut app, &click(Place::TabClose(9))).unwrap_err(),
            "the close cross of tab 9 is not in view"
        );
    }

    #[test]
    fn a_script_works_with_the_file_tree() {
        assert_eq!(
            commands("click tree:src/main.rs\nmove tree:a:b\ntree\ntree two open "),
            [
                Command::Click {
                    at: Place::Tree("src/main.rs".to_string()),
                    clicks: 1,
                    mods: Mods::NONE
                },
                Command::Move(Place::Tree("a:b".to_string())),
                Command::Tree(String::new()),
                Command::Tree("two open".to_string()),
            ]
        );

        let dir = TestDir::new("script-tree");
        crate::tree::tests::make(&dir, &["src/main.rs", "notes.txt"]);
        let editor = Editor::new(Document::empty());
        let mut app = App::new(editor, Box::new(MemoryClipboard::default()), 640, 400);
        let mut printed = Vec::new();
        let mut play = |app: &mut App, source: &str| {
            for step in parse(source).unwrap() {
                if let Request::Print(text) = run(app, &step.command).unwrap() {
                    printed.push(text);
                }
            }
        };
        play(&mut app, "tree");
        app.set_tree(crate::tree::Tree::new(dir.0.clone()), true);
        play(
            &mut app,
            "click tree:src\nclick tree:src/main.rs\ntree open\ntabs\nkey ctrl+b\ntree",
        );
        assert_eq!(
            printed,
            [
                "(the file tree is hidden)",
                "open:\ntest-script-tree\n  v src\n      main.rs   <- the tab in front\n    notes.txt",
                "[main.rs]",
                "(the file tree is hidden)",
            ]
        );
        let click = Command::Click {
            at: Place::Tree("notes.txt".to_string()),
            clicks: 1,
            mods: Mods::NONE,
        };
        assert_eq!(
            run(&mut app, &click).unwrap_err(),
            "notes.txt is not in view in the file tree"
        );
    }

    #[test]
    fn a_script_types_a_key_at_a_time_and_prints_the_text() {
        assert_eq!(
            commands("text\ntext after undo "),
            [
                Command::Text(String::new()),
                Command::Text("after undo".to_string())
            ]
        );
        let editor = Editor::new(Document::from_bytes(b"first\nsecond".to_vec()));
        let mut app = App::new(editor, Box::new(MemoryClipboard::default()), 640, 400);
        let mut printed = Vec::new();
        let source = "type one two\nhold 1000\ntype  three\ntext typed\nkey ctrl+z\ntext\n\
                      key ctrl+z 2\nkey ctrl+y\nkey shift+down\ntext";
        for step in parse(source).unwrap() {
            if let Request::Print(text) = run(&mut app, &step.command).unwrap() {
                printed.push(text);
            }
        }
        assert_eq!(
            printed,
            [
                "typed:\n    one two three|first\n    second",
                "    one two|first\n    second",
                "    one two[first\n    second]",
            ],
            "typed as single keys; only the time that `hold` lets pass ends a step of undo"
        );
    }

    #[test]
    fn a_script_prints_the_colours_of_the_lines_in_view() {
        assert_eq!(
            commands("colours\ncolours after the edit "),
            [
                Command::Colours(String::new()),
                Command::Colours("after the edit".to_string())
            ]
        );
        let mut doc = Document::from_bytes(b"int a; /* one\ntwo */ return 2;\n".to_vec());
        doc.path = Some(std::path::PathBuf::from("a.c"));
        let mut app = App::new(
            Editor::new(doc),
            Box::new(MemoryClipboard::default()),
            640,
            400,
        );
        let mut printed = Vec::new();
        let source = "colours\nkey ctrl+end\ntype // \"x\"\ncolours typed\nkey ctrl+z\ncolours";
        for step in parse(source).unwrap() {
            if let Request::Print(text) = run(&mut app, &step.command).unwrap() {
                printed.push(text);
            }
        }
        let before =
            "    int a; /* one\n    ttt    cccccc\n    two */ return 2;\n    cccccc kkkkkk n\n\n";
        assert_eq!(
            printed,
            [
                before,
                "typed:\n    int a; /* one\n    ttt    cccccc\n    two */ return 2;\n    \
                 cccccc kkkkkk n\n    // \"x\"\n    cccccc",
                before,
            ]
        );
    }

    #[test]
    fn a_script_types_with_help_and_prints_the_bracket_at_the_cursor() {
        assert_eq!(
            commands("theme\ntheme now \nbracket\nbracket at the end \nkey ctrl+/"),
            [
                Command::Theme(String::new()),
                Command::Theme("now".to_string()),
                Command::Bracket(String::new()),
                Command::Bracket("at the end".to_string()),
                Command::Key {
                    key: Key::Char('/'),
                    mods: Mods::CTRL,
                    count: 1
                },
            ]
        );
        let mut doc = Document::from_bytes(Vec::new());
        doc.path = Some(std::path::PathBuf::from("a.rs"));
        let mut app = App::new(
            Editor::new(doc),
            Box::new(MemoryClipboard::default()),
            640,
            400,
        );
        let mut printed = Vec::new();
        let source = "bracket\ntype fn f() {\nkey enter\ntype g(1);\ntext typed\n\
                      bracket\nkey ctrl+/\ntext comment\nkey ctrl+z\nkey down\nbracket below\n\
                      theme\nkey ctrl+t\ntheme switched";
        for step in parse(source).unwrap() {
            if let Request::Print(text) = run(&mut app, &step.command).unwrap() {
                printed.push(text);
            }
        }
        assert_eq!(
            printed,
            [
                "no bracket is picked out",
                "typed:\n    fn f() {\n        g(1);|\n    }",
                "no bracket is picked out",
                "comment:\n    fn f() {\n        // g(1);|\n    }",
                "below: } at 3:1 pairs with { at 1:8",
                "Light theme, built in",
                "switched: Dark theme, built in",
            ]
        );
    }

    #[test]
    fn a_script_clicks_on_the_line_ends_in_the_status_line() {
        assert_eq!(
            commands("click status:ends"),
            [Command::Click {
                at: Place::LineEnds,
                clicks: 1,
                mods: Mods::NONE
            }]
        );
        assert_eq!(
            parse("click status:name").unwrap_err(),
            "line 1: the status line has ends, not \"name\""
        );
        let doc = Document::from_bytes(b"one\r\ntwo\nthree\r\n".to_vec());
        let mut app = App::new(
            Editor::new(doc),
            Box::new(MemoryClipboard::default()),
            640,
            400,
        );
        let mut printed = Vec::new();
        let source = "status\nclick status:ends\nstatus\nclick status:ends\nstatus\n\
                      key ctrl+z 2\nstatus\nkey ctrl+shift+s\nclick status:ends";
        for step in parse(source).unwrap() {
            match run(&mut app, &step.command) {
                Ok(Request::Print(text)) => printed.push(text),
                Ok(_) => {}
                Err(why) => printed.push(why),
            }
        }
        assert_eq!(
            printed,
            [
                "untitled  |  Ln 1, Col 1   4 lines   UTF-8   CRLF (mixed)",
                "untitled *   All line ends are now CRLF  |  Ln 1, Col 1   4 lines   UTF-8   CRLF",
                "untitled *   All line ends are now LF  |  Ln 1, Col 1   4 lines   UTF-8   LF",
                "untitled  |  Ln 1, Col 1   4 lines   UTF-8   CRLF (mixed)",
                "the status line does not show the line ends: a message or a file name is there",
            ]
        );
    }

    #[test]
    fn a_script_works_with_the_find_bar() {
        assert_eq!(
            commands(
                "find\nfind after Enter \nclick find:case\nclick find:word\nclick find:close\nkey shift+f3"
            ),
            [
                Command::Find(String::new()),
                Command::Find("after Enter".to_string()),
                Command::Click {
                    at: Place::Find("case".to_string()),
                    clicks: 1,
                    mods: Mods::NONE
                },
                Command::Click {
                    at: Place::Find("word".to_string()),
                    clicks: 1,
                    mods: Mods::NONE
                },
                Command::Click {
                    at: Place::Find("close".to_string()),
                    clicks: 1,
                    mods: Mods::NONE
                },
                Command::Key {
                    key: Key::F(3),
                    mods: Mods::SHIFT,
                    count: 1
                },
            ]
        );
        assert_eq!(
            parse("click find:next").unwrap_err(),
            "line 1: the find bar has case, word, regex, close, text, more, replace, one and \
             all, not \"next\""
        );
        let doc = Document::from_bytes(b"One two, one Two.\nNone; one\n".to_vec());
        let mut app = App::new(
            Editor::new(doc),
            Box::new(MemoryClipboard::default()),
            640,
            400,
        );
        // Its parts cannot be clicked while it is closed.
        let closed = parse("click find:case").unwrap();
        assert_eq!(
            run(&mut app, &closed[0].command).unwrap_err(),
            "the find bar is not open"
        );
        let mut printed = Vec::new();
        let source = "find\nkey ctrl+f\ntype one\nfind typed\nkey enter 2\nfind Enter twice\n\
                      click find:word\nfind whole word\nclick find:case\nfind match case\n\
                      text\nclick find:text\ntype s\nfind\nclick find:close\nfind";
        for step in parse(source).unwrap() {
            if let Request::Print(text) = run(&mut app, &step.command).unwrap() {
                printed.push(text);
            }
        }
        let options = |case: &str, word: &str, view: usize| {
            format!(
                "  |  match case {case}, whole word {word}, regex off  |  {view} marked in view  |  \
                 keys go to the bar"
            )
        };
        assert_eq!(
            printed,
            [
                "the find bar is closed".to_string(),
                format!("typed: Find \"one\": 1 of 4{}", options("off", "off", 4)),
                format!(
                    "Enter twice: Find \"one\": 3 of 4{}",
                    options("off", "off", 4)
                ),
                format!(
                    "whole word: Find \"one\": 3 of 3{}",
                    options("off", "on", 3)
                ),
                format!("match case: Find \"one\": 2 of 2{}", options("on", "on", 2)),
                "    One two, one Two.\n    None; [one]\n    ".to_string(),
                format!("Find \"ones\": No results{}", options("on", "on", 0)),
                "the find bar is closed".to_string(),
            ]
        );
    }

    #[test]
    fn a_script_searches_the_folder_and_opens_what_it_finds() {
        assert_eq!(
            parse("results\nresults after Enter \nclick results:regex\nclick results:3\nfolder go-on\nfolder wait")
                .unwrap()
                .into_iter()
                .map(|step| step.command)
                .collect::<Vec<_>>(),
            [
                Command::Results(String::new()),
                Command::Results("after Enter".to_string()),
                Command::Click {
                    at: Place::Results("regex".to_string()),
                    clicks: 1,
                    mods: Mods::NONE
                },
                Command::Click {
                    at: Place::Results("3".to_string()),
                    clicks: 1,
                    mods: Mods::NONE
                },
                Command::FolderWait(false),
                Command::FolderWait(true),
            ]
        );
        assert_eq!(
            parse("click results:more").unwrap_err(),
            "line 1: the results panel has text, files, case, word, regex, ignored, close and its rows \
             from 1, not \"more\""
        );
        assert_eq!(
            parse("click results:0").unwrap_err(),
            "line 1: the results panel has text, files, case, word, regex, ignored, close and its rows \
             from 1, not \"0\""
        );
        assert_eq!(
            parse("folder stop").unwrap_err(),
            "line 1: folder is followed by go-on or wait, not \"stop\""
        );
        assert_eq!(
            parse("folder").unwrap_err(),
            "line 1: expected go-on or wait"
        );
        assert_eq!(
            commands("reading go-on\nreading wait"),
            [Command::ReadingWait(false), Command::ReadingWait(true)]
        );
        assert_eq!(
            parse("reading on").unwrap_err(),
            "line 1: reading is followed by go-on or wait, not \"on\""
        );

        let dir = TestDir::new("script-results");
        crate::tree::tests::make(&dir, &["notes.txt", "src/main.rs"]);
        std::fs::write(dir.file("notes.txt"), "one word\nand a Word more\n").unwrap();
        std::fs::write(dir.file("src/main.rs"), "// no words\n").unwrap();
        let mut app = App::new(
            Editor::new(Document::empty()),
            Box::new(MemoryClipboard::default()),
            640,
            400,
        );
        app.set_tree(crate::tree::Tree::new(dir.0.clone()), true);
        // Its parts cannot be clicked while it is closed.
        let closed = parse("click results:case").unwrap();
        assert_eq!(
            run(&mut app, &closed[0].command).unwrap_err(),
            "the results panel is not open"
        );
        let mut printed = Vec::new();
        let source = "results\nkey ctrl+shift+f\ntype word\nkey enter\nresults Enter\n\
                      click results:case\nresults match case\nclick results:4\ntabs\ntext\n\
                      click results:close\nresults";
        for step in parse(source).unwrap() {
            let request = run(&mut app, &step.command).unwrap();
            // As the loop that runs a script does: the search is left
            // to finish.
            while app.folder_searching() {
                app.results_take(std::time::Duration::from_millis(50));
            }
            if let Request::Print(text) = request {
                printed.push(text);
            }
        }
        let options = |case: &str| {
            format!(
                "  |  match case {case}, whole word off, regex off  |  keys go to the box\n  \
                 Files \"\": every file; or such as *.rs, !tests/  |  ignored files off"
            )
        };
        assert_eq!(
            printed,
            [
                "the results panel is closed".to_string(),
                format!(
                    "Enter: Find in folder \"word\": 3 results{}\n  \
                     3 results in 2 of 2 files\n  \
                     v src/main.rs (1)\n    1: // no [word]s\n  \
                     v notes.txt (2)\n    1: one [word]\n    2: and a [Word] more",
                    options("off")
                ),
                format!(
                    "match case: Find in folder \"word\": 2 results{}\n  \
                     2 results in 2 of 2 files\n  \
                     v src/main.rs (1)\n    1: // no [word]s\n  \
                     v notes.txt (1)\n    1: one [word]",
                    options("on")
                ),
                "[notes.txt]".to_string(),
                "    one [word]\n    and a Word more\n    ".to_string(),
                "the results panel is closed".to_string(),
            ]
        );
        // A row that is not there cannot be clicked.
        let steps = parse("key ctrl+shift+f\nclick results:9").unwrap();
        run(&mut app, &steps[0].command).unwrap();
        assert_eq!(
            run(&mut app, &steps[1].command).unwrap_err(),
            "the results panel has no row 9 in view"
        );
    }

    #[test]
    fn a_script_opens_files_and_goes_to_lines_with_the_quick_opener() {
        assert_eq!(
            parse("opener\nopener after Ctrl+P \nclick opener:text\nclick opener:2")
                .unwrap()
                .into_iter()
                .map(|step| step.command)
                .collect::<Vec<_>>(),
            [
                Command::Opener(String::new()),
                Command::Opener("after Ctrl+P".to_string()),
                Command::Click {
                    at: Place::Opener("text".to_string()),
                    clicks: 1,
                    mods: Mods::NONE
                },
                Command::Click {
                    at: Place::Opener("2".to_string()),
                    clicks: 1,
                    mods: Mods::NONE
                },
            ]
        );
        for part in ["close", "0", ""] {
            assert_eq!(
                parse(&format!("click opener:{part}")).unwrap_err(),
                format!("line 1: the quick opener has text and its files from 1, not {part:?}")
            );
        }

        let dir = TestDir::new("script-opener");
        crate::tree::tests::make(&dir, &["notes.txt", "src/main.rs", "src/more.rs"]);
        std::fs::write(dir.file("notes.txt"), "one\ntwo\nthree\n").unwrap();
        let mut app = App::new(
            Editor::new(Document::empty()),
            Box::new(MemoryClipboard::default()),
            640,
            400,
        );
        app.set_tree(crate::tree::Tree::new(dir.0.clone()), true);
        // Its parts cannot be clicked while it is closed.
        let closed = parse("click opener:1").unwrap();
        assert_eq!(
            run(&mut app, &closed[0].command).unwrap_err(),
            "the quick opener is not open"
        );
        let mut printed = Vec::new();
        let source = "opener\nkey ctrl+p\nopener Ctrl+P\ntype m\nopener m\nclick opener:2\ntabs\n\
                      key ctrl+p\ntype notes:3\nkey enter\ntabs\ntext\nkey ctrl+g\ntype 9\n\
                      opener\nclick opener:text\nkey backspace\ntype 2\nkey enter\ntext\nopener";
        for step in parse(source).unwrap() {
            let request = run(&mut app, &step.command).unwrap();
            // As the loop that runs a script does: the listing of the
            // folder is left to finish.
            while app.opener_listing() {
                app.opener_take(std::time::Duration::from_millis(50));
            }
            if let Request::Print(text) = request {
                printed.push(text);
            }
        }
        assert_eq!(
            printed,
            [
                "the quick opener is closed",
                "Ctrl+P: Quick open \"\": 3 files\n->src/main.rs\n  src/more.rs\n  notes.txt",
                "m: Quick open \"m\": 2 of 3 files\n->src/[m]ain.rs\n  src/[m]ore.rs",
                "[more.rs]",
                "more.rs  [notes.txt]",
                "    one\n    two\n    |three\n    ",
                "Quick open \":9\": There is no line 9: notes.txt has 4 lines",
                "    one\n    |two\n    three\n    ",
                "the quick opener is closed",
            ]
        );
        // A file that is not there cannot be clicked.
        let steps = parse("key ctrl+p\nclick opener:9").unwrap();
        run(&mut app, &steps[0].command).unwrap();
        assert_eq!(
            run(&mut app, &steps[1].command).unwrap_err(),
            "the quick opener has no file 9 in view"
        );
    }

    #[test]
    fn a_script_replaces_with_the_find_bar() {
        let doc = Document::from_bytes(b"One two, one Two.\nNone; one\n".to_vec());
        let mut app = App::new(
            Editor::new(doc),
            Box::new(MemoryClipboard::default()),
            640,
            400,
        );
        let mut printed = Vec::new();
        let source = "key ctrl+h\ntype one\nclick find:replace\ntype 1\nfind typed\n\
                      click find:one\nfind one\nclick find:regex\nclick find:all\nfind all\n\
                      text\nclick find:more\nfind";
        for step in parse(source).unwrap() {
            if let Request::Print(text) = run(&mut app, &step.command).unwrap() {
                printed.push(text);
            }
        }
        let rest = |regex: &str, view: usize, keys: &str| {
            format!(
                "  |  match case off, whole word off, regex {regex}  |  {view} marked in view  |  \
                 {keys}"
            )
        };
        let boxed = "replace with \"1\"  |  keys go to the replace box";
        assert_eq!(
            printed,
            [
                format!("typed: Find \"one\": 1 of 4{}", rest("off", 4, boxed)),
                format!("one: Find \"one\": 1 of 3{}", rest("off", 3, boxed)),
                format!("all: Find \"one\": No results{}", rest("on", 0, boxed)),
                "    1 two, 1| Two.\n    N1; 1\n    ".to_string(),
                format!(
                    "Find \"one\": No results{}",
                    rest("on", 0, "keys go to the bar")
                ),
            ]
        );
        // The second row's parts cannot be clicked while it is away.
        let away = parse("click find:all").unwrap();
        assert_eq!(
            run(&mut app, &away[0].command).unwrap_err(),
            "the find bar does not show all as it is"
        );
    }

    #[test]
    fn a_script_splits_the_window_and_works_in_both_panes() {
        assert_eq!(
            commands("panes\npanes after the split \nclick pane:1\nmove pane:2"),
            [
                Command::Panes(String::new()),
                Command::Panes("after the split".to_string()),
                Command::Click {
                    at: Place::Pane(1),
                    clicks: 1,
                    mods: Mods::NONE
                },
                Command::Move(Place::Pane(2)),
            ]
        );
        for part in ["0", "3"] {
            assert_eq!(
                parse(&format!("click pane:{part}")).unwrap_err(),
                "line 1: the panes are pane:1, on the left, and pane:2"
            );
        }

        let text: String = (1..=60).map(|n| format!("line {n}\n")).collect();
        let mut app = App::new(
            Editor::new(Document::from_bytes(text.into_bytes())),
            Box::new(MemoryClipboard::default()),
            640,
            400,
        );
        // There is no second pane to click before the window is split.
        let whole = parse("click pane:2").unwrap();
        assert_eq!(
            run(&mut app, &whole[0].command).unwrap_err(),
            "the window is not split: there is no second pane"
        );
        let mut printed = Vec::new();
        let source = "panes\nkey ctrl+\\\npanes split\nkey ctrl+end\ntype right\npanes typed\n\
                      move pane:1\nwheel down 2\npanes wheel\nclick pane:1\nclick 9:3\ntype left\n\
                      panes clicked\nkey f6\nclick 61:1\nkey ctrl+\\\npanes whole";
        for step in parse(source).unwrap() {
            if let Request::Print(line) = run(&mut app, &step.command).unwrap() {
                printed.push(line);
            }
        }
        assert_eq!(
            printed,
            [
                "one pane: lines 1 to 21, cursor at 1:1",
                "split: two panes, keys in the right one; left: lines 1 to 21, cursor at 1:1; \
                 right: lines 1 to 21, cursor at 1:1",
                "typed: two panes, keys in the right one; left: lines 1 to 21, cursor at 1:1; \
                 right: lines 41 to 61, cursor at 61:6",
                "wheel: two panes, keys in the right one; left: lines 7 to 27, cursor at 1:1; \
                 right: lines 41 to 61, cursor at 61:6",
                "clicked: two panes, keys in the left one; left: lines 7 to 27, cursor at 9:7; \
                 right: lines 41 to 61, cursor at 61:6",
                "whole: one pane: lines 41 to 61, cursor at 61:1",
            ]
        );
        assert!(app.editor().doc.text.to_string().contains("\nlileftne 9\n"));
    }

    #[test]
    fn a_script_clicks_in_the_minimap_and_prints_it() {
        assert_eq!(
            commands("click map:120\npress pane:2:map:7\nminimap\nminimap after the click "),
            [
                Command::Click {
                    at: Place::Map(120),
                    clicks: 1,
                    mods: Mods::NONE
                },
                Command::Press {
                    at: Place::PaneMap(2, 7),
                    mods: Mods::NONE
                },
                Command::Minimap(String::new()),
                Command::Minimap("after the click".to_string()),
            ]
        );
        for (place, why) in [
            ("map:0", "lines count from 1"),
            ("map:x", "\"x\" is not a number"),
            ("pane:1:map:0", "lines count from 1"),
            (
                "pane:3:map:1",
                "the panes are pane:1, on the left, and pane:2",
            ),
        ] {
            assert_eq!(
                parse(&format!("click {place}")).unwrap_err(),
                format!("line 1: {why}")
            );
        }

        let text: String = (1..=300).map(|n| format!("line {n}\n")).collect();
        let mut app = App::new(
            Editor::new(Document::from_bytes(text.into_bytes())),
            Box::new(MemoryClipboard::default()),
            640,
            400,
        );
        for (place, why) in [
            ("map:302", "the text has no line 302"),
            (
                "pane:2:map:1",
                "the window is not split: there is no second pane",
            ),
        ] {
            let step = parse(&format!("click {place}")).unwrap();
            assert_eq!(run(&mut app, &step[0].command).unwrap_err(), why);
        }
        let mut printed = Vec::new();
        let source = "minimap\nclick map:150\nminimap clicked\npress map:150\nmove map:250\n\
                      minimap dragged\nrelease\nkey ctrl+\\\nclick pane:1:map:301\n\
                      minimap split\npanes\nresize 300 400";
        for step in parse(source).unwrap() {
            match run(&mut app, &step.command).unwrap() {
                Request::Print(line) => printed.push(line),
                Request::Resize(w, h) => app.handle(Event::Resize { w, h }),
                _ => {}
            }
        }
        assert_eq!(
            printed,
            [
                "minimap: 80 by 354, 1 row a line, lines 1 to 21 at rows 1 to 21",
                "clicked: minimap: 80 by 354, 1 row a line, lines 140 to 160 at rows 140 to 160",
                "dragged: minimap: 80 by 354, 1 row a line, lines 240 to 260 at rows 240 to 260",
                "split: minimap: left: 52 by 354, 1 row a line, lines 281 to 301 at rows 281 to \
                 301; right: 52 by 354, 1 row a line, lines 240 to 260 at rows 240 to 260",
                "two panes, keys in the left one; left: lines 281 to 301, cursor at 1:1; \
                 right: lines 240 to 260, cursor at 1:1",
            ]
        );
        // Panes as narrow as these have no minimap to click in.
        for place in ["map:1", "pane:2:map:1"] {
            let step = parse(&format!("click {place}")).unwrap();
            assert_eq!(
                run(&mut app, &step[0].command).unwrap_err(),
                "the pane is too narrow to have a minimap"
            );
        }
        let step = parse("minimap").unwrap();
        assert_eq!(
            run(&mut app, &step[0].command).unwrap(),
            Request::Print("minimap: left: none; right: none".to_string())
        );
    }

    #[test]
    fn a_script_clicks_the_tabs_of_either_pane() {
        assert_eq!(
            commands("click pane:1:tab:2\nclick pane:2:close:3"),
            [
                Command::Click {
                    at: Place::PaneTab(1, 2, false),
                    clicks: 1,
                    mods: Mods::NONE
                },
                Command::Click {
                    at: Place::PaneTab(2, 3, true),
                    clicks: 1,
                    mods: Mods::NONE
                },
            ]
        );
        for (place, why) in [
            (
                "pane:3:tab:1",
                "the panes are pane:1, on the left, and pane:2",
            ),
            ("pane:1:tab:0", "tabs count from 1"),
            ("pane:1:tab:x", "\"x\" is not a number"),
            (
                "pane:2:top",
                "after pane:2 comes :tab:N, :close:N or :map:LINE, not \"top\"",
            ),
        ] {
            assert_eq!(
                parse(&format!("click {place}")).unwrap_err(),
                format!("line 1: {why}")
            );
        }

        let named = |name: &str| {
            let mut doc = Document::from_bytes(name.as_bytes().to_vec());
            doc.path = Some(name.into());
            Editor::new(doc)
        };
        let mut app = App::new(
            named("a.txt"),
            Box::new(MemoryClipboard::default()),
            640,
            400,
        );
        app.add_tab(named("b.txt"));
        app.add_tab(named("c.txt"));
        // A window that is not split has the one row of tabs.
        let whole = parse("click pane:1:tab:2").unwrap();
        assert_eq!(
            run(&mut app, &whole[0].command).unwrap_err(),
            "the window is not split: each pane has its tabs then"
        );
        let mut printed = Vec::new();
        let source = "tabs\nkey ctrl+\\\ntabs split\nclick pane:1:tab:3\ntabs left\n\
                      type !\nclick pane:2:tab:2\ntabs right\nclick pane:1:close:1\ntabs closed\n\
                      click tab:1\ntabs here\nkey ctrl+\\\ntabs whole";
        for step in parse(source).unwrap() {
            if let Request::Print(line) = run(&mut app, &step.command).unwrap() {
                printed.push(line);
            }
        }
        assert_eq!(
            printed,
            [
                "[a.txt]  b.txt  c.txt",
                "split: left: [a.txt]  b.txt  c.txt; right: [a.txt]  b.txt  c.txt",
                "left: left: a.txt  b.txt  [c.txt]; right: [a.txt]  b.txt  c.txt",
                "right: left: a.txt  b.txt  [c.txt *]; right: a.txt  [b.txt]  c.txt *",
                "closed: left: b.txt  [c.txt *]; right: [b.txt]  c.txt *",
                // `tab:N` is a tab of the pane that has the keys.
                "here: left: [b.txt]  c.txt *; right: [b.txt]  c.txt *",
                "whole: [b.txt]  c.txt *",
            ]
        );
        let gone = parse("click pane:2:tab:5").unwrap();
        assert_eq!(
            run(&mut app, &gone[0].command).unwrap_err(),
            "the window is not split: each pane has its tabs then"
        );
    }
}
