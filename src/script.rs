//! Script mode: a text file of commands that drive the editor with nobody at
//! the keyboard. Every command becomes the same events real input produces.
//!
//! One command per line; blank lines and lines starting with `#` are skipped.
//!
//! ```text
//! type TEXT                 type the rest of the line, a key at a time
//! key CHORD [COUNT]         press a key, e.g. `key ctrl+s`, `key shift+down 3`
//! click PLACE [shift]       click the left button
//! doubleclick PLACE         select a word
//! tripleclick PLACE         select a line
//! drag PLACE PLACE          press at the first place, release at the second
//! press PLACE [shift]       press the left button and keep it down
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
//!                           one in brackets, a star on unsaved ones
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
//! must be in view.

use crate::app::App;
use crate::event::{Button, Event, Key, Mods};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Place {
    Pixel(i32, i32),
    Cell(usize, usize),
    Tab(usize),
    TabClose(usize),
    Tree(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Command {
    Type(String),
    Key { key: Key, mods: Mods, count: usize },
    Click { at: Place, clicks: u8, mods: Mods },
    Drag { from: Place, to: Place },
    Press { at: Place, mods: Mods },
    Move(Place),
    Hold(u64),
    Release,
    Wheel { dx: i32, dy: i32, mods: Mods },
    Resize(i32, i32),
    Screenshot(String),
    Status(String),
    Tabs(String),
    Tree(String),
    Text(String),
    Colours(String),
    Bracket(String),
    Theme(String),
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
            let mut mods = Mods::NONE;
            if words.first() == Some(&"shift") {
                words.remove(0);
                mods.shift = true;
            }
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
            let mut mods = Mods::NONE;
            if words.first() == Some(&"shift") {
                words.remove(0);
                mods.shift = true;
            }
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
    if let Some(name) = first.strip_prefix("tree:") {
        if name.is_empty() {
            return Err("tree: needs the name of a file or folder".to_string());
        }
        return Ok(Place::Tree(name.to_string()));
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
            commands("press 4:7\npress 10 20 shift\nmove 300 -15\nmove 2:3\nhold 250\nrelease"),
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
}
