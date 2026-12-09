mod app;
mod brackets;
mod canvas;
mod colour;
mod document;
mod editor;
mod event;
mod files;
mod filter;
mod find;
mod folder;
mod font;
mod fuzzy;
mod ignore;
mod minimap;
mod png;
mod regex;
mod rope;
mod script;
mod sdl;
mod session;
mod settings;
mod syntax;
mod theme;
mod tree;

use app::{App, Clipboard};
use document::Document;
use editor::{Editor, Fit, Place};
use event::Event;
use script::{Command, Request, Step};
use sdl::{SystemClipboard, Window};
use session::Session;
use settings::Settings;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::{Duration, Instant};
use theme::Source;
use tree::Tree;

const USAGE: &str = "\
usage: minicode [FILE...] [options]

  FILE...          the files to edit, each in its own tab; one that is
                   missing is created on first save. `-` is what comes in
                   on standard input, as a text without a name. The file
                   tree shows the folder of the first. Without a FILE the last
                   session comes back: its tabs, with the cursor and the
                   view of each, and its file tree. Without a session
                   either, one empty tab and the current folder
  --script FILE    run the commands in FILE instead of waiting for input,
                   then exit (see src/script.rs for the commands)
  --size WxH       window size in pixels (default 1000x700)
  --zoom N         text size, 1 to 4 (default 1)
  --no-tree        start with the file tree hidden; Ctrl+B shows it
  --session FILE   keep the session in FILE. Otherwise it is kept in
                   minicode/session under $XDG_STATE_HOME or ~/.local/state,
                   and a run with --script keeps none
  --no-session     do not bring the last session back, and do not
                   remember this one
  --themes FILE    read the colours of the light and the dark theme from
                   FILE. Otherwise from minicode/themes under
                   $XDG_CONFIG_HOME or ~/.config, if it is there, and a
                   run with --script reads none. Ctrl+T switches theme
  --print-themes   print the built-in themes as a theme file to start
                   from, and exit
  --settings FILE  remember in FILE which theme is in use and what the
                   files box of find in the whole folder says. Otherwise
                   in minicode/settings under $XDG_STATE_HOME or
                   ~/.local/state, and a run with --script remembers
                   nothing
  --timing         print how long loading and drawing took, and how much
                   text the frames read, for syntax colouring and to
                   find the partner of the bracket at the cursor; after
                   a search with the find bar, also how long the keys
                   and the slices of the search took; after a search of
                   the folder, how long that took, and the frames drawn
                   meanwhile; after the quick opener, how long it took
                   to list the files of the folder and to look through
                   them for what was typed
  --help           show this text
";

#[derive(Debug)]
struct Options {
    files: Vec<PathBuf>,
    script: Option<PathBuf>,
    size: (i32, i32),
    zoom: i32,
    tree: bool,
    session: Option<PathBuf>,
    no_session: bool,
    themes: Option<PathBuf>,
    print_themes: bool,
    settings: Option<PathBuf>,
    timing: bool,
}

fn parse_args(args: &[String]) -> Result<Options, String> {
    let mut options = Options {
        files: Vec::new(),
        script: None,
        size: (1000, 700),
        zoom: 1,
        tree: true,
        session: None,
        no_session: false,
        themes: None,
        print_themes: false,
        settings: None,
        timing: false,
    };
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        let mut value = |what: &str| args.next().ok_or(format!("{arg} needs {what}"));
        match arg.as_str() {
            "--script" => options.script = Some(PathBuf::from(value("a file name")?)),
            "--size" => {
                let text = value("a size such as 1000x700")?;
                let size = text
                    .split_once('x')
                    .and_then(|(w, h)| Some((w.parse().ok()?, h.parse().ok()?)));
                options.size = size
                    .filter(|&(w, h)| w > 0 && h > 0)
                    .ok_or(format!("{text:?} is not a size such as 1000x700"))?;
            }
            "--zoom" => {
                let text = value("a number from 1 to 4")?;
                options.zoom = text
                    .parse()
                    .ok()
                    .filter(|z| (1..=4).contains(z))
                    .ok_or(format!("{text:?} is not a zoom from 1 to 4"))?;
            }
            "--no-tree" => options.tree = false,
            "--session" => options.session = Some(PathBuf::from(value("a file name")?)),
            "--no-session" => options.no_session = true,
            "--themes" => options.themes = Some(PathBuf::from(value("a file name")?)),
            "--print-themes" => options.print_themes = true,
            "--settings" => options.settings = Some(PathBuf::from(value("a file name")?)),
            "--timing" => options.timing = true,
            flag if flag.starts_with("--") => return Err(format!("unknown option {flag}")),
            file => options.files.push(PathBuf::from(file)),
        }
    }
    Ok(options)
}

/// Frame times, for `--timing`. The first frame is counted apart: it may
/// have to read a text from its start to colour a view far down in it,
/// and would hide what the frames after it cost.
#[derive(Default)]
struct Timing {
    /// All frames drawn, the first among them.
    frames: u32,
    /// Of the frames after the first.
    total: Duration,
    slowest: Duration,
    first: Duration,
    /// Bytes of text read by the first frame, for its colours and for
    /// the bracket at the cursor, and the most read by any frame after it.
    first_read: u64,
    most_read: u64,
    /// The script commands that type, press a key or click.
    inputs: u32,
    inputs_total: Duration,
    slowest_input: Duration,
    /// The line of the script that the slowest of them is on.
    slowest_input_line: usize,
    /// The slices of the find bar's search, done between inputs.
    slices: u32,
    slices_total: Duration,
    slowest_slice: Duration,
    /// Bytes of text those slices searched.
    slice_bytes: u64,
    /// When the search that is going on was asked for, and the longest
    /// that any took from then until it had been through the text.
    search_start: Option<Instant>,
    longest_search: Duration,
    /// The same for replacing every hit, from the key that asked for it
    /// until the new text was in place.
    replace_start: Option<Instant>,
    longest_replace: Duration,
    /// When the search of the folder that is going on was asked for,
    /// and for every one that came to its end: what it looked for, how
    /// long it took from the key that asked for it until the last of
    /// what it found was taken, and how many files and bytes of text it
    /// read.
    folder_start: Option<Instant>,
    folder_searches: Vec<(String, Duration, usize, u64)>,
    /// The frames drawn while the folder was being searched, and the
    /// keys and clicks of the script that came in meanwhile.
    folder_frames: u32,
    folder_slowest_frame: Duration,
    folder_inputs: u32,
    folder_slowest_input: Duration,
    /// When the first frame was on screen, counted from `begun`.
    begun: Option<Instant>,
    first_shown: Duration,
    /// When the last of the files that were read while the window was
    /// open had been read to its end, counted likewise; and whether
    /// one is being read still.
    reading: bool,
    read_by: Option<Duration>,
    /// The frames drawn while a file was being read, the keys and
    /// clicks of the script that came in meanwhile, and the looks for
    /// more of the file.
    reading_frames: u32,
    reading_slowest_frame: Duration,
    reading_inputs: u32,
    reading_slowest_input: Duration,
    reading_ticks: u32,
    reading_slowest_tick: Duration,
}

impl Timing {
    /// Notes whether a search or a replacing of every hit is going on,
    /// after the input that came in at `since` and the slice that
    /// followed it.
    fn search(&mut self, since: Instant, app: &App) {
        let replacing = app.replacing();
        let searching = app.searching() && !replacing;
        match (self.replace_start, replacing) {
            (None, true) => self.replace_start = Some(since),
            (Some(start), false) => {
                self.longest_replace = self.longest_replace.max(start.elapsed());
                self.replace_start = None;
                // The search of the new text starts here.
                self.search_start = searching.then(Instant::now);
            }
            _ => {}
        }
        match (self.search_start, searching) {
            (None, true) => self.search_start = Some(since),
            (Some(start), false) => {
                self.longest_search = self.longest_search.max(start.elapsed());
                self.search_start = None;
            }
            _ => {}
        }
        match (self.folder_start, app.folder_searching()) {
            (None, true) => self.folder_start = Some(since),
            (Some(start), false) => {
                let (files, bytes) = app.folder_read();
                self.folder_searches
                    .push((app.folder_asked(), start.elapsed(), files, bytes));
                self.folder_start = None;
            }
            _ => {}
        }
        self.read_on(app);
    }

    /// Notes whether a file is still being read.
    fn read_on(&mut self, app: &App) {
        let reading = app.loading();
        if self.reading && !reading {
            self.read_by = self.begun.map(|begun| begun.elapsed());
        }
        self.reading = reading;
    }
}

/// A `Tick`, which does a slice of whatever work is waiting. A slice of
/// the find bar's search is timed.
fn tick(app: &mut App, timing: &mut Timing) {
    if timing.reading {
        // Also what was read of the file since the tick before is
        // taken by this one.
        let start = Instant::now();
        app.handle(Event::Tick);
        timing.reading_ticks += 1;
        timing.reading_slowest_tick = timing.reading_slowest_tick.max(start.elapsed());
        timing.read_on(app);
        return;
    }
    if !app.searching() {
        app.handle(Event::Tick);
        return;
    }
    let (start, read_before) = (Instant::now(), app.find_read());
    app.handle(Event::Tick);
    let took = start.elapsed();
    timing.slice_bytes += app.find_read() - read_before;
    timing.slices += 1;
    timing.slices_total += took;
    timing.slowest_slice = timing.slowest_slice.max(took);
}

/// Draws the window if anything changed and shows it.
fn frame(app: &mut App, window: &mut Window, timing: &mut Timing) {
    if app.needs_redraw() {
        let (start, read_before) = (Instant::now(), app.colour_read());
        app.render();
        let (took, read) = (start.elapsed(), app.colour_read() - read_before);
        timing.frames += 1;
        if timing.frames == 1 {
            (timing.first, timing.first_read) = (took, read);
        } else {
            timing.total += took;
            timing.slowest = timing.slowest.max(took);
            timing.most_read = timing.most_read.max(read);
        }
        if timing.folder_start.is_some() {
            timing.folder_frames += 1;
            timing.folder_slowest_frame = timing.folder_slowest_frame.max(took);
        }
        if timing.reading {
            timing.reading_frames += 1;
            timing.reading_slowest_frame = timing.reading_slowest_frame.max(took);
        }
        window.present(&app.canvas);
        if timing.frames == 1 {
            timing.first_shown = timing.begun.map_or(took, |begun| begun.elapsed());
        }
    }
    window.set_title(&app.title());
    window.set_pointer(app.pointer());
}

fn run_interactive(app: &mut App, window: &mut Window, timing: &mut Timing) {
    let start = Instant::now();
    while !app.quit {
        app.set_time(start.elapsed().as_millis() as u64);
        frame(app, window, timing);
        // With work left to do there is no sleeping: a look for input,
        // then the next slice of it.
        let wait = if app.has_work() {
            Some(0)
        } else {
            app.wait_ms()
        };
        let events = window.wait_events(wait);
        let since = Instant::now();
        app.set_time(start.elapsed().as_millis() as u64);
        for event in events {
            app.handle(event);
        }
        tick(app, timing);
        timing.search(since, app);
    }
}

/// While a script runs, real input is ignored: only what the window itself
/// reports (its size, a request to redraw or to close) gets through.
fn pump(app: &mut App, window: &mut Window) {
    for event in window.poll_events() {
        if matches!(
            event,
            Event::Resize { .. } | Event::Redraw | Event::CloseRequest
        ) {
            app.handle(event);
        }
    }
}

/// Waits until every file that is being read has been read to its end.
fn read_on(app: &mut App, timing: &mut Timing) {
    while app.loading() {
        app.loads_take(Duration::from_millis(10));
    }
    timing.read_on(app);
}

/// A view far from where the reading for its colours had got to is
/// drawn without them, and again when they are there. A script finds it
/// as it is then.
fn settle_colours(app: &mut App, window: &mut Window, timing: &mut Timing) {
    if !app.colours_owed() {
        return;
    }
    while app.colours_owed() {
        tick(app, timing);
    }
    frame(app, window, timing);
}

fn run_script(
    app: &mut App,
    window: &mut Window,
    steps: &[Step],
    timing: &mut Timing,
) -> Result<(), String> {
    app.blink = false;
    pump(app, window);
    // Whether every command waits for a file that is being read while
    // the window is open, so that it finds the whole file. The file is
    // then waited for before anything is drawn of it, and nothing else
    // is done meanwhile: what a script prints and the pictures it takes
    // do not depend on how fast the file was read. A script that starts
    // with `reading go-on` finds the window as it opens.
    let first = steps.first().map(|step| &step.command);
    let mut reading_wait = first != Some(&Command::ReadingWait(false));
    if reading_wait {
        read_on(app, timing);
    }
    frame(app, window, timing);
    settle_colours(app, window, timing);
    // Whether every command waits for a search of the folder to finish.
    let mut folder_wait = true;
    for step in steps {
        let start = Instant::now();
        let request = script::run(app, &step.command)
            .map_err(|e| format!("script line {}: {e}", step.line))?;
        if matches!(
            step.command,
            Command::Type(_) | Command::Key { .. } | Command::Click { .. }
        ) {
            let took = start.elapsed();
            timing.inputs += 1;
            timing.inputs_total += took;
            if took > timing.slowest_input {
                timing.slowest_input = took;
                timing.slowest_input_line = step.line;
            }
            if timing.folder_start.is_some() {
                timing.folder_inputs += 1;
                timing.folder_slowest_input = timing.folder_slowest_input.max(took);
            }
            if timing.reading {
                timing.reading_inputs += 1;
                timing.reading_slowest_input = timing.reading_slowest_input.max(took);
            }
        }
        // In a window the find bar's search goes on between inputs. Here
        // it is left to finish, so that a script finds the same every time.
        timing.search(start, app);
        while app.searching() {
            tick(app, timing);
            timing.search(start, app);
        }
        if let Request::FolderWait(wait) = request {
            folder_wait = wait;
        }
        if let Request::ReadingWait(wait) = request {
            reading_wait = wait;
        }
        if reading_wait {
            read_on(app, timing);
        } else if app.loading() {
            // Not waited for: what has been read so far is taken, as a
            // window does between inputs.
            tick(app, timing);
        }
        // So is a search of the folder, which its own thread does: the
        // window is drawn as it would be meanwhile, whenever more has
        // been found.
        while folder_wait && app.folder_searching() {
            app.results_take(Duration::from_millis(10));
            tick(app, timing);
            pump(app, window);
            frame(app, window, timing);
            timing.search(start, app);
        }
        if app.folder_searching() {
            // Not waited for: what it has found so far is taken, as a
            // window does between inputs.
            tick(app, timing);
        }
        // The files of the folder are listed by a thread too, for the
        // quick opener, which a script always waits for.
        while app.opener_listing() {
            app.opener_take(Duration::from_millis(10));
            pump(app, window);
            frame(app, window, timing);
        }
        match request {
            Request::Nothing | Request::FolderWait(_) | Request::ReadingWait(_) => {}
            Request::Resize(w, h) => {
                window.set_size(w, h);
                // Give the display a moment to carry out the resize.
                let deadline = Instant::now() + Duration::from_millis(500);
                while window.size() != (w, h) && Instant::now() < deadline {
                    pump(app, window);
                    std::thread::sleep(Duration::from_millis(5));
                }
                let (w, h) = window.size();
                app.handle(Event::Resize { w, h });
            }
            Request::Screenshot(path) => {
                app.render_whole();
                let canvas = &app.canvas;
                png::write(
                    Path::new(&path),
                    canvas.w as usize,
                    canvas.h as usize,
                    &canvas.px,
                )
                .map_err(|e| format!("script line {}: cannot write {path}: {e}", step.line))?;
            }
            Request::Print(line) => println!("{line}"),
            Request::Wait(ms) => {
                frame(app, window, timing);
                let deadline = Instant::now() + Duration::from_millis(ms);
                while Instant::now() < deadline && !app.quit {
                    // A file goes on being read meanwhile, and what
                    // there is of it is worked through, as in a window
                    // that is left alone.
                    let reading = app.loading();
                    if reading {
                        tick(app, timing);
                    }
                    pump(app, window);
                    frame(app, window, timing);
                    if !(reading && app.has_work()) {
                        std::thread::sleep(Duration::from_millis(5));
                    }
                }
            }
            Request::Quit => break,
        }
        pump(app, window);
        if app.quit {
            break;
        }
        frame(app, window, timing);
        settle_colours(app, window, timing);
    }
    if app.any_unsaved() {
        eprintln!("minicode: the script ended with unsaved changes");
    }
    Ok(())
}

/// Opens the files named on the command line, one document each, in that
/// order. A file named twice is opened once. A file that cannot be edited
/// is left out and the reason returned to be shown; if that leaves nothing,
/// the editor starts with an empty unnamed text, so that nothing typed
/// afterwards can be saved over the file by accident.
fn open_files(paths: &[PathBuf]) -> (Vec<Document>, Option<String>) {
    let mut docs: Vec<Document> = Vec::new();
    let mut notices = Vec::new();
    let mut piped = false;
    for path in paths {
        if docs.iter().any(|doc| doc.is_at(path)) {
            continue;
        }
        let from_pipe = path.as_os_str() == "-";
        if from_pipe && std::mem::replace(&mut piped, true) {
            continue;
        }
        let opened = if from_pipe {
            // Nothing of it is waited for: a pipe has its text when
            // the program at its other end gets round to it.
            Document::from_source(Box::new(std::io::stdin()), None, 0, document::PART)
        } else {
            Document::open(path)
        };
        match opened {
            Ok(doc) => {
                // Better to hear now than after an hour's typing.
                if let Some(why) = doc.unsavable() {
                    notices.push(format!("New file, but {why}"));
                }
                docs.push(doc);
            }
            Err(why) => {
                let name = path
                    .file_name()
                    .unwrap_or(path.as_os_str())
                    .to_string_lossy();
                notices.push(format!("Cannot open {name}: {why}"));
            }
        }
    }
    if docs.is_empty() {
        docs.push(Document::empty());
    }
    let notice = (!notices.is_empty()).then(|| notices.join("; "));
    (docs, notice)
}

/// The folder the file tree shows: the one the first file named is in, and
/// without a file, or when that folder is not there, the one minicode was
/// started in.
fn tree_root(files: &[PathBuf]) -> PathBuf {
    let here = PathBuf::from(".");
    let folder = match files.first().and_then(|file| file.parent()) {
        Some(folder) if !folder.as_os_str().is_empty() => folder.to_path_buf(),
        _ => here.clone(),
    };
    std::fs::canonicalize(&folder)
        .or_else(|_| std::fs::canonicalize(&here))
        .unwrap_or(folder)
}

/// The file the session is kept in, if this run keeps one. A script run
/// keeps one only where it is told to, so that it starts the same way each
/// time and leaves the user's own session alone.
fn session_file(options: &Options) -> Option<PathBuf> {
    if options.no_session {
        None
    } else if options.session.is_some() {
        options.session.clone()
    } else if options.script.is_some() {
        None
    } else {
        session::default_path(std::env::var_os("XDG_STATE_HOME"), std::env::var_os("HOME"))
    }
}

/// The files a run takes its colours from.
#[derive(Clone, Debug, Default)]
struct ThemeFiles {
    /// The theme file, if this run reads one.
    themes: Option<PathBuf>,
    /// The theme file was named on the command line, so it should be
    /// there.
    named: bool,
    /// Where the choice of theme is remembered, if this run remembers it.
    settings: Option<PathBuf>,
}

/// As with the session, a script run uses only the files it is told to,
/// so that it looks the same each time and leaves the user's own alone.
fn theme_files(options: &Options) -> ThemeFiles {
    let scripted = options.script.is_some();
    let env = std::env::var_os;
    ThemeFiles {
        themes: match &options.themes {
            Some(file) => Some(file.clone()),
            None if scripted => None,
            None => theme::default_path(env("XDG_CONFIG_HOME"), env("HOME")),
        },
        named: options.themes.is_some(),
        settings: match &options.settings {
            Some(file) => Some(file.clone()),
            None if scripted => None,
            None => settings::default_path(env("XDG_STATE_HOME"), env("HOME")),
        },
    }
}

/// Gives the editor its themes: the theme file, if there is one, and
/// the theme that was in use last time. Returns what the status line has
/// to say about files that could not be used.
fn set_themes(app: &mut App, files: &ThemeFiles) -> Vec<String> {
    let mut notices = Vec::new();
    let settings = match files.settings.as_deref().map(Settings::load) {
        Some(Err(why)) => {
            notices.push(format!("The settings could not be read: {why}"));
            Settings::default()
        }
        Some(Ok(settings)) => settings,
        None => Settings::default(),
    };
    app.set_find_files(settings.find_files);
    let wrong = match app.set_themes(files.themes.clone(), settings.theme, files.settings.clone()) {
        Source::Broken(..) => true,
        // A theme file that was asked for by name should be there.
        Source::NoFile(_) => files.named,
        _ => false,
    };
    if wrong {
        notices.push(app.theme_line());
    }
    notices
}

/// What the window starts with.
struct Start {
    docs: Vec<Document>,
    /// Where each of `docs` was left in the last session. Empty when they
    /// do not come from one.
    places: Vec<Place>,
    /// Which of `docs` goes in front.
    active: usize,
    tree: Tree,
    tree_shown: bool,
    /// What the status line has to say about all this.
    notices: Vec<String>,
}

/// Decides what to open. Files named on the command line win: the session
/// of the run before, kept in `session_file`, is used only when there are
/// none. Then its tabs and its file tree come back, as far as they are
/// still there.
fn start(options: &Options, session_file: Option<&Path>) -> Start {
    let last = match session_file {
        Some(file) if options.files.is_empty() => Session::load(file),
        _ => Ok(None),
    };
    let mut notices = Vec::new();
    let session = match last {
        Ok(session) => session,
        Err(why) => {
            notices.push(format!("The last session could not be read: {why}"));
            None
        }
    };
    let Some(session) = session else {
        let (docs, notice) = open_files(&options.files);
        notices.extend(notice);
        return Start {
            docs,
            places: Vec::new(),
            active: 0,
            tree: Tree::new(tree_root(&options.files)),
            tree_shown: options.tree,
            notices,
        };
    };
    let mut back = session.reopen();
    notices.append(&mut back.notices);
    if back.docs.is_empty() {
        back.docs.push(Document::empty());
    }
    let root = match session.tree_root {
        Some(root) if root.is_dir() => root,
        Some(root) => {
            let name = root.file_name().unwrap_or(root.as_os_str());
            notices.push(format!(
                "The folder {} is no longer there",
                name.to_string_lossy()
            ));
            tree_root(&[])
        }
        None => tree_root(&[]),
    };
    let mut tree = Tree::new(root);
    if !session.tree_open.is_empty() {
        tree.reopen(&session.tree_open);
    }
    tree.top = session.tree_top;
    Start {
        docs: back.docs,
        places: back.places,
        active: back.active,
        tree,
        tree_shown: session.tree_shown && options.tree,
        notices,
    }
}

/// Makes the editor that `start` describes, for a window of `size`.
fn build(
    start: Start,
    clipboard: Box<dyn Clipboard>,
    size: (i32, i32),
    zoom: i32,
    themes: &ThemeFiles,
) -> App {
    let mut notices = start.notices;
    let mut docs = start.docs.into_iter();
    let first = docs.next().expect("there is always a document");
    let mut app = App::new(Editor::new(first), clipboard, size.0, size.1);
    notices.extend(set_themes(&mut app, themes));
    // Until here every notice is about something that could not be done.
    let alarm = !notices.is_empty();
    for doc in docs {
        app.add_tab(Editor::new(doc));
    }
    app.set_tree(start.tree, start.tree_shown);
    app.set_scale(zoom);
    for (index, place) in start.places.iter().enumerate() {
        let what = match app.restore_place(index, place) {
            Fit::Exact => continue,
            Fit::CursorMoved => "cursor",
            Fit::ViewMoved => "view",
        };
        let name = app.tabs[index].doc.name();
        notices.push(format!("{name} has changed: the {what} was moved"));
    }
    app.switch_to(start.active);
    if alarm {
        app.warn(notices.join("; "));
    } else if !notices.is_empty() {
        app.note(notices.join("; "));
    }
    app
}

fn run(options: Options) -> Result<(), String> {
    let session_file = session_file(&options);
    let load_start = Instant::now();
    let start = start(&options, session_file.as_deref());
    let load_time = load_start.elapsed();
    let steps = match &options.script {
        Some(path) => {
            let source = std::fs::read_to_string(path)
                .map_err(|e| format!("cannot read script {}: {e}", path.display()))?;
            Some(script::parse(&source).map_err(|e| format!("script {}, {e}", path.display()))?)
        }
        None => None,
    };

    let bytes: usize = start.docs.iter().map(|doc| doc.text.len()).sum();
    let lines: usize = start.docs.iter().map(|doc| doc.text.line_count()).sum();
    let mut app = build(
        start,
        Box::new(SystemClipboard),
        options.size,
        options.zoom,
        &theme_files(&options),
    );
    let mut window = Window::open(&app.title(), options.size.0, options.size.1)?;
    // The display may not have given the size asked for.
    let (w, h) = window.size();
    app.handle(Event::Resize { w, h });

    let mut timing = Timing {
        begun: Some(load_start),
        reading: app.loading(),
        ..Timing::default()
    };
    let result = match &steps {
        Some(steps) => run_script(&mut app, &mut window, steps, &mut timing),
        None => {
            run_interactive(&mut app, &mut window, &mut timing);
            Ok(())
        }
    };
    if let (Ok(()), Some(file)) = (&result, &session_file)
        && let Err(why) = app.session().save(file)
    {
        eprintln!(
            "minicode: the session was not kept in {}: {why}",
            file.display()
        );
    }
    if options.timing {
        eprintln!("loaded {bytes} bytes, {lines} lines in {load_time:.1?}");
        eprintln!(
            "drew the first frame at {}x{} in {:.2?}, reading {} bytes of text for it",
            app.canvas.w, app.canvas.h, timing.first, timing.first_read
        );
        if timing.reading || timing.read_by.is_some() {
            let (bytes, lines) = app.sizes();
            let by = match timing.read_by {
                Some(by) => format!("{by:.2?} after the start"),
                None => "not before the end of the run".to_string(),
            };
            // A script waits for the file before its first frame,
            // unless it says otherwise.
            let waited = match timing.read_by {
                Some(by) if by <= timing.first_shown => ", which the script waited with",
                _ => "",
            };
            eprintln!(
                "that was the start of a big file, and the rest was read beside the window: \
                 it was over {by}, with {bytes} bytes and {lines} lines of text in the tabs. \
                 The first frame was on screen {:.2?} after the start{waited}",
                timing.first_shown
            );
            if timing.reading_ticks > 0 {
                eprintln!(
                    "while it was being read {} frames were drawn, slowest {:.2?}; {} commands \
                     that type, press a key or click were run, slowest {:.2?}; and what had been \
                     read was taken {} times, slowest {:.2?}",
                    timing.reading_frames,
                    timing.reading_slowest_frame,
                    timing.reading_inputs,
                    timing.reading_slowest_input,
                    timing.reading_ticks,
                    timing.reading_slowest_tick
                );
            }
        }
        let later = timing.frames.saturating_sub(1);
        eprintln!(
            "drew {later} more: average {:.2?}, slowest {:.2?}, at most {} bytes of text read for one",
            timing.total / later.max(1),
            timing.slowest,
            timing.most_read
        );
        let searched_folder = !timing.folder_searches.is_empty();
        let opener = app.opener_times().clone();
        let background = timing.slices > 0 || searched_folder || opener.rankings > 0;
        if (background || timing.reading_ticks > 0) && timing.inputs > 0 {
            eprintln!(
                "ran {} commands that type, press a key or click: average {:.2?}, slowest {:.2?} \
                 (line {} of the script)",
                timing.inputs,
                timing.inputs_total / timing.inputs,
                timing.slowest_input,
                timing.slowest_input_line
            );
        }
        if timing.slices > 0 {
            eprintln!(
                "searched {} bytes for the find bar, {} of them in {} slices between inputs: \
                 {:.2?} in all, slowest {:.2?}; the longest search took {:.2?} from the key \
                 that asked for it",
                app.find_read(),
                timing.slice_bytes,
                timing.slices,
                timing.slices_total,
                timing.slowest_slice,
                timing.longest_search
            );
        }
        if timing.longest_replace > Duration::ZERO {
            eprintln!(
                "replacing every hit took {:.2?} at the longest, from the key that asked for \
                 it until the new text was in place",
                timing.longest_replace
            );
        }
        if searched_folder {
            eprintln!(
                "searched the folder {} times, each timed from the key that asked for it until \
                 the last of what it found was in the list:",
                timing.folder_searches.len()
            );
            for (asked, took, files, bytes) in &timing.folder_searches {
                eprintln!("  {asked}: {took:.2?} for {files} files with {bytes} bytes of text");
            }
            eprintln!(
                "while the folder was being searched {} frames were drawn, slowest {:.2?}, and \
                 {} commands that type, press a key or click were run, slowest {:.2?}",
                timing.folder_frames,
                timing.folder_slowest_frame,
                timing.folder_inputs,
                timing.folder_slowest_input
            );
        }
        if !opener.listings.is_empty() {
            eprintln!(
                "listed the files of the folder for the quick opener {} times, each timed from \
                 the key that opened it until the last file was in the list:",
                opener.listings.len()
            );
            for (took, files) in &opener.listings {
                eprintln!("  {took:.2?} for {files} files");
            }
        }
        if opener.rankings > 0 {
            eprintln!(
                "looked through the files {} times for what was typed into the quick opener, \
                 and put those that answered in order: average {:.2?}, slowest {:.2?} (for \
                 {:?} among {} files)",
                opener.rankings,
                opener.ranking_total / opener.rankings,
                opener.slowest_ranking,
                opener.slowest_asked,
                opener.slowest_files
            );
        }
    }
    result
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == "--help" || a == "-h") {
        print!("{USAGE}");
        return ExitCode::SUCCESS;
    }
    let options = match parse_args(&args) {
        Ok(options) => options,
        Err(e) => {
            eprintln!("minicode: {e}\n\n{USAGE}");
            return ExitCode::from(2);
        }
    };
    if options.print_themes {
        print!("{}", theme::Themes::built_in().to_text());
        return ExitCode::SUCCESS;
    }
    match run(options) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("minicode: {e}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(text: &str) -> Result<Options, String> {
        parse_args(
            &text
                .split_whitespace()
                .map(String::from)
                .collect::<Vec<_>>(),
        )
    }

    #[test]
    fn a_file_that_cannot_be_opened_gives_an_unnamed_text_and_a_reason() {
        let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let (docs, notice) = open_files(std::slice::from_ref(&src));
        assert_eq!(docs.len(), 1);
        assert!(docs[0].path.is_none() && docs[0].text.is_empty());
        assert_eq!(
            notice.as_deref(),
            Some("Cannot open src: it is a folder, not a file")
        );

        let (docs, notice) = open_files(&[src.join("no-such-file.rs")]);
        assert!(docs[0].path.is_some() && docs[0].is_new);
        assert_eq!(notice, None);

        let (docs, notice) = open_files(&[PathBuf::from("src/no-such-folder/file.rs")]);
        assert!(docs[0].path.is_some() && docs[0].is_new);
        assert_eq!(
            notice.as_deref(),
            Some("New file, but the folder src/no-such-folder does not exist")
        );

        let (docs, notice) = open_files(&[]);
        assert!(docs.len() == 1 && docs[0].path.is_none());
        assert_eq!(notice, None);
    }

    #[test]
    fn several_files_open_as_one_document_each() {
        let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let (docs, notice) = open_files(&[
            src.join("main.rs"),
            src.clone(),
            src.join("app.rs"),
            // The same file again, written another way.
            src.join("../src/main.rs"),
            src.join("no-such-file.rs"),
        ]);
        let names: Vec<String> = docs.iter().map(Document::name).collect();
        assert_eq!(names, ["main.rs", "app.rs", "no-such-file.rs"]);
        assert_eq!(
            notice.as_deref(),
            Some("Cannot open src: it is a folder, not a file"),
            "what was refused is left out and named"
        );
    }

    #[test]
    fn the_file_tree_shows_the_folder_of_the_first_file() {
        let here = std::fs::canonicalize(".").unwrap();
        assert_eq!(tree_root(&[]), here);
        assert_eq!(tree_root(&[PathBuf::from("notes.txt")]), here);
        assert_eq!(
            tree_root(&[
                PathBuf::from("src/main.rs"),
                PathBuf::from("demo/notes.txt")
            ]),
            here.join("src")
        );
        assert_eq!(
            tree_root(&[here.join("src/../demo/./sample.rs")]),
            here.join("demo")
        );
        assert_eq!(
            tree_root(&[PathBuf::from("src/no-such-folder/new.rs")]),
            here,
            "a folder that is not there yet cannot be shown"
        );
    }

    // ---- the session -------------------------------------------------------

    use app::MemoryClipboard;
    use document::tests::TestDir;
    use event::{Button, Key, Mods};

    fn options(files: &[PathBuf]) -> Options {
        Options {
            files: files.to_vec(),
            ..args("").unwrap()
        }
    }

    /// The editor as a run with `files` named and the session in `state`
    /// starts it, in a window of the tests' usual size.
    fn started(options: &Options, state: &Path) -> App {
        let start = start(options, Some(state));
        started_with(start, &ThemeFiles::default())
    }

    fn started_with(start: Start, themes: &ThemeFiles) -> App {
        let clipboard = Box::new(MemoryClipboard::default());
        let mut app = build(start, clipboard, (640, 424), 1, themes);
        app.blink = false;
        app
    }

    fn key(app: &mut App, key: Key, mods: Mods, times: usize) {
        for _ in 0..times {
            app.handle(Event::Key { key, mods });
        }
    }

    fn click_tree(app: &mut App, name: &str) {
        let (x, y) = app.tree_pixel(name).expect("the row is in view");
        let button = Button::Left;
        app.handle(Event::MouseMove { x, y });
        app.handle(Event::MouseDown {
            x,
            y,
            button,
            clicks: 1,
            mods: Mods::NONE,
        });
        app.handle(Event::MouseUp { x, y, button });
    }

    /// Everything about the window that can be told apart: what is drawn,
    /// and the cursor and view of every tab.
    fn looks(app: &mut App) -> (Vec<u32>, Vec<Place>, String, Vec<String>) {
        app.render();
        (
            app.canvas.px.clone(),
            app.tabs.iter().map(Editor::place).collect(),
            app.tab_line(),
            app.tree_lines(),
        )
    }

    /// A project of three files and two folders, worked on: each tab with
    /// its own cursor and view, the last but one in front, a folder open.
    fn worked_on(dir: &TestDir, state: &Path) -> App {
        // The session is kept in the project too; its folder is there
        // from the start, since the tree does not watch the disk.
        tree::tests::make(dir, &["sub/inner.txt", "other/x.txt", "state/"]);
        let wide: String = (1..=90)
            .map(|n| format!("line {n} {}\n", "wide ".repeat(n % 9 * 12)))
            .collect();
        std::fs::write(dir.file("a.txt"), "alpha\nbeta\ngamma\n").unwrap();
        std::fs::write(dir.file("b.txt"), wide).unwrap();
        std::fs::write(dir.file("c.txt"), "one two three\n").unwrap();
        let files = ["a.txt", "b.txt", "c.txt"].map(|name| dir.file(name));
        let mut app = started(&options(&files), state);
        key(&mut app, Key::Down, Mods::NONE, 2);
        key(&mut app, Key::Right, Mods::NONE, 3);
        key(&mut app, Key::Tab, Mods::CTRL, 2);
        key(&mut app, Key::End, Mods::NONE, 1);
        key(&mut app, Key::Tab, Mods::CTRL, 2);
        // b.txt: a selection made backwards, far down and to the right,
        // then the view moved off it with the wheel.
        key(&mut app, Key::PageDown, Mods::NONE, 3);
        key(&mut app, Key::End, Mods::NONE, 1);
        key(&mut app, Key::Left, Mods::SHIFT, 5);
        let (x, y) = app
            .cell_to_pixel(app.editor().top + 2, app.editor().left + 2)
            .unwrap();
        app.handle(Event::MouseMove { x, y });
        app.render();
        for (dx, dy) in [(0, -4), (2, 0)] {
            app.handle(Event::Wheel {
                dx,
                dy,
                mods: Mods::NONE,
            });
        }
        click_tree(&mut app, "sub");
        app.handle(Event::MouseMove { x, y });
        app
    }

    #[test]
    fn the_last_session_comes_back_when_no_file_is_named() {
        let dir = TestDir::new("main-session");
        let state = dir.file("state/session");
        let mut app = worked_on(&dir, &state);
        assert_eq!(app.tab_line(), "a.txt  [b.txt]  c.txt");
        let b = app.editor().place();
        assert!(b.anchor != b.head && b.top > 0 && b.left > 0, "{b:?}");
        assert!(
            !(b.top..b.top + app.editor().rows).contains(&b.head.0),
            "the cursor is out of view"
        );
        // Two tabs that cannot come back: a text without a file, and a
        // file that was named but never saved.
        app.add_tab(Editor::new(Document::empty()));
        app.add_tab(Editor::new(Document::open(&dir.file("never.txt")).unwrap()));
        let session = app.session();
        assert_eq!(session.tabs.len(), 3);
        assert_eq!(session.active, 1);
        assert_eq!(session.tree_root.as_deref(), Some(dir.0.as_path()));
        assert_eq!(session.tree_open, [dir.file("sub")]);
        session.save(&state).unwrap();
        app.tabs.truncate(3);
        let before = looks(&mut app);

        let mut again = started(&options(&[]), &state);
        assert_eq!(again.tab_line(), "a.txt  [b.txt]  c.txt");
        let line = b.head.0 + 1;
        assert!(
            again
                .status_line()
                .starts_with(&format!("b.txt  |  Ln {line}, Col "))
        );
        let after = looks(&mut again);
        assert_eq!(after.1, before.1, "the cursor and the view of every tab");
        assert_eq!(after.3, before.3, "the tree");
        assert!(after.0 == before.0, "the window is drawn the same");
        // The real window may turn out another size than was asked for.
        for app in [&mut app, &mut again] {
            app.handle(Event::Resize { w: 500, h: 300 });
            key(app, Key::Tab, Mods::CTRL, 1);
        }
        assert!(looks(&mut again) == looks(&mut app));

        // The tree hidden: it comes back hidden, and Ctrl+B shows it as
        // it was. `--no-tree` hides it whatever the session says.
        key(&mut app, Key::Char('b'), Mods::CTRL, 1);
        app.session().save(&state).unwrap();
        let mut again = started(&options(&[]), &state);
        assert_eq!(again.tree_lines(), ["(the file tree is hidden)"]);
        key(&mut again, Key::Char('b'), Mods::CTRL, 1);
        key(&mut app, Key::Char('b'), Mods::CTRL, 1);
        assert_eq!(again.tree_lines(), app.tree_lines());
        assert_eq!(again.tree_lines()[3], "  v sub");
        app.session().save(&state).unwrap();
        let mut hidden = options(&[]);
        hidden.tree = false;
        let again = started(&hidden, &state);
        assert_eq!(again.tree_lines(), ["(the file tree is hidden)"]);
        assert_eq!(again.tab_line(), "a.txt  b.txt  [c.txt]");
    }

    #[test]
    fn files_named_on_the_command_line_win_over_the_session() {
        let dir = TestDir::new("main-session-files");
        let state = dir.file("state/session");
        let mut app = worked_on(&dir, &state);
        key(&mut app, Key::Char('b'), Mods::CTRL, 1);
        app.session().save(&state).unwrap();
        let kept = std::fs::read(&state).unwrap();

        let named = started(&options(&[dir.file("other/x.txt")]), &state);
        assert_eq!(named.tab_line(), "[x.txt]");
        assert_eq!(
            named.tree_lines(),
            ["other", "    x.txt   <- the tab in front"],
            "the folder of the file named, and on show"
        );
        assert_eq!(named.editor().place(), Place::default());
        assert_eq!(
            std::fs::read(&state).unwrap(),
            kept,
            "starting changes nothing"
        );
        // A file named that is also in the session starts at its top.
        let named = started(&options(&[dir.file("b.txt")]), &state);
        assert_eq!(named.editor().place(), Place::default());

        // Where the session is kept, and when there is none.
        let file = |text: &str| session_file(&args(text).unwrap());
        assert_eq!(file("--session s/state"), Some(PathBuf::from("s/state")));
        assert_eq!(
            file("a.txt --script x --session s/state"),
            Some(PathBuf::from("s/state"))
        );
        assert_eq!(file("--session s/state --no-session"), None);
        assert_eq!(file("--script x"), None, "a script leaves the user's alone");
    }

    #[test]
    fn a_session_that_no_longer_fits_is_used_as_far_as_it_goes() {
        let dir = TestDir::new("main-session-changed");
        let state = dir.file("state/session");
        let app = worked_on(&dir, &state);
        app.session().save(&state).unwrap();
        let none = started(&options(&[]), &dir.file("no-such-state"));
        assert_eq!(none.tab_line(), "[untitled]");
        assert!(
            none.status_line().starts_with("untitled  |"),
            "no session yet"
        );

        // The file in front has gone, the one after it is shorter.
        std::fs::remove_file(dir.file("b.txt")).unwrap();
        std::fs::write(dir.file("c.txt"), "one\n").unwrap();
        let again = started(&options(&[]), &state);
        assert_eq!(again.tab_line(), "a.txt  [c.txt]");
        assert_eq!(
            again.status_line(),
            "c.txt   Cannot reopen b.txt: it is no longer there; \
             c.txt has changed: the cursor was moved  |  Ln 1, Col 4   2 lines   UTF-8   LF"
        );
        assert!(again.alarmed());
        assert_eq!(
            again.tabs[0].place().head,
            (2, 3),
            "a.txt is as it was left"
        );
        assert!(!dir.file("b.txt").exists());

        // Only a cursor moved: said, but nothing went wrong.
        again.session().save(&state).unwrap();
        std::fs::write(dir.file("a.txt"), "alpha\n").unwrap();
        let again = started(&options(&[]), &state);
        assert!(
            again
                .status_line()
                .starts_with("c.txt   a.txt has changed: the cursor was moved  |")
        );
        assert!(!again.alarmed());

        // Every file gone, and the tree's folder with them.
        again.session().save(&state).unwrap();
        let moved = dir.file("moved");
        std::fs::create_dir(&moved).unwrap();
        for name in ["a.txt", "c.txt", "sub", "other"] {
            std::fs::rename(dir.file(name), moved.join(name)).unwrap();
        }
        let text = String::from_utf8(std::fs::read(&state).unwrap()).unwrap();
        let root = dir.0.to_str().unwrap();
        std::fs::write(&state, text.replacen(root, &format!("{root}/sub"), 1)).unwrap();
        let again = started(&options(&[]), &state);
        assert_eq!(again.tab_line(), "[untitled]");
        assert_eq!(
            again.status_line(),
            "untitled   Cannot reopen a.txt: it is no longer there; Cannot reopen c.txt: \
             it is no longer there; The folder sub is no longer there  |  \
             Ln 1, Col 1   1 line   UTF-8   LF"
        );
        let here = std::env::current_dir().unwrap();
        assert_eq!(
            again.tree_lines()[0],
            here.file_name().unwrap().to_string_lossy(),
            "the current folder"
        );

        // A session file that holds something else, or cannot be read.
        for (bytes, why) in [
            (
                &b"minicode session 1\ntab 1:1 1:1 1 1 /a\nand then some\n"[..],
                "line 3 of it is not understood",
            ),
            (
                b"\x00\x01\x02",
                "it is not a session of this version of minicode",
            ),
        ] {
            std::fs::write(&state, bytes).unwrap();
            let again = started(&options(&[]), &state);
            assert_eq!(again.tab_line(), "[untitled]");
            assert_eq!(
                again.status_line(),
                format!(
                    "untitled   The last session could not be read: {why}  |  \
                     Ln 1, Col 1   1 line   UTF-8   LF"
                )
            );
            assert!(again.alarmed());
        }
        let again = started(&options(&[]), &moved);
        assert!(
            again
                .status_line()
                .contains("The last session could not be read: ")
        );
    }

    #[test]
    fn command_line_is_parsed() {
        let o = args("notes.txt --script s.txt --size 800x600 --zoom 2 --timing").unwrap();
        assert_eq!(o.files, [PathBuf::from("notes.txt")]);
        assert_eq!(o.script.as_deref(), Some(Path::new("s.txt")));
        assert_eq!((o.size, o.zoom, o.timing), ((800, 600), 2, true));
        assert!(o.tree && !args("--no-tree a.txt").unwrap().tree);
        assert!(o.session.is_none() && !o.no_session);
        let o = args("--session here/state --no-session").unwrap();
        assert_eq!(o.session.as_deref(), Some(Path::new("here/state")));
        assert!(o.no_session && o.files.is_empty());
        assert_eq!(
            args("a.txt --session").unwrap_err(),
            "--session needs a file name"
        );

        let o = args("").unwrap();
        assert!(o.files.is_empty() && o.script.is_none());
        assert_eq!((o.size, o.zoom, o.timing), ((1000, 700), 1, false));

        assert!(args("--size 800").unwrap_err().contains("not a size"));
        assert!(args("--size 0x10").unwrap_err().contains("not a size"));
        assert!(args("--zoom 9").unwrap_err().contains("not a zoom"));
        assert!(args("--script").unwrap_err().contains("needs a file name"));
        assert!(args("--frobnicate").unwrap_err().contains("unknown option"));
        let o = args("a.txt --zoom 2 b.txt c.txt").unwrap();
        assert_eq!(o.files, ["a.txt", "b.txt", "c.txt"].map(PathBuf::from));
    }

    // ---- themes --------------------------------------------------------------

    #[test]
    fn the_theme_in_use_is_remembered_for_the_next_start_whatever_is_opened() {
        let dir = TestDir::new("main-theme-kept");
        // The settings are kept outside the folder the file tree shows.
        std::fs::create_dir(dir.file("project")).unwrap();
        let file = dir.file("project/notes.txt");
        std::fs::write(&file, "notes\n").unwrap();
        let files = ThemeFiles {
            settings: Some(dir.file("state/minicode/settings")),
            ..ThemeFiles::default()
        };
        let named = options(std::slice::from_ref(&file));
        let run = |options: &Options| started_with(start(options, None), &files);

        // A first start: the light theme, and nothing to report.
        let mut app = run(&named);
        assert_eq!(app.theme_line(), "Light theme, built in");
        assert_eq!(app.status_line().split("  |  ").next(), Some("notes.txt"));
        key(&mut app, Key::Char('t'), Mods::CTRL, 1);
        assert_eq!(app.theme_line(), "Dark theme, built in");
        let dark = looks(&mut app).0;
        drop(app);

        // The next start is dark, with a file named and without, and
        // looks as the window did when it was switched.
        let mut app = run(&named);
        assert_eq!(app.theme_line(), "Dark theme, built in");
        assert!(!app.alarmed());
        assert_eq!(app.status_line().split("  |  ").next(), Some("notes.txt"));
        // The note of the switch was in the first picture; its text is
        // all that differs.
        let again = looks(&mut app).0;
        let differing = dark.iter().zip(&again).filter(|(a, b)| a != b).count();
        assert!(differing > 0 && differing < 2000, "{differing} pixels");
        let mut app = run(&options(&[]));
        assert_eq!(app.theme_line(), "Dark theme, built in");

        // Switched back, and that is remembered too.
        key(&mut app, Key::Char('t'), Mods::CTRL, 1);
        assert_eq!(run(&named).theme_line(), "Light theme, built in");

        // So is the files box of find in the whole folder, from the
        // search it was last used in.
        let ctrl_shift = Mods {
            shift: true,
            ..Mods::CTRL
        };
        let mut app = run(&named);
        key(&mut app, Key::Char('f'), ctrl_shift, 1);
        app.handle(Event::Text("notes".to_string()));
        key(&mut app, Key::Tab, Mods::NONE, 1);
        app.handle(Event::Text("*.txt, !old/".to_string()));
        assert!(app.results_lines()[1].starts_with("  Files \"*.txt, !old/\"  |  "));
        key(&mut app, Key::Enter, Mods::NONE, 1);
        drop(app);
        let mut app = run(&options(&[]));
        assert_eq!(app.theme_line(), "Light theme, built in");
        key(&mut app, Key::Char('f'), ctrl_shift, 1);
        assert!(app.results_lines()[1].starts_with("  Files \"*.txt, !old/\"  |  "));
        assert_eq!(
            std::fs::read_to_string(dir.file("state/minicode/settings")).unwrap(),
            "minicode settings 1\ntheme light\nfind-files *.txt, !old/\n"
        );
    }

    #[test]
    fn a_theme_file_or_settings_that_cannot_be_used_are_reported_at_the_start() {
        let dir = TestDir::new("main-theme-bad");
        let themes = dir.file("themes");
        let settings = dir.file("settings");
        let run = |named: bool| {
            let files = ThemeFiles {
                themes: Some(themes.clone()),
                named,
                settings: Some(settings.clone()),
            };
            started_with(start(&options(&[]), None), &files)
        };
        let message = |app: &App| {
            let status = app.status_line();
            status.split("  |  ").next().unwrap().to_string()
        };

        // No theme file where one would be: nothing to say. But one that
        // was asked for by name is missed.
        let app = run(false);
        assert_eq!(message(&app), "untitled");
        assert!(!app.alarmed());
        let app = run(true);
        assert!(app.alarmed());
        assert_eq!(
            message(&app),
            format!(
                "untitled   Light theme, built in (there is no {})",
                themes.display()
            )
        );

        // A wrong line: the built-in themes, and which line.
        std::fs::write(&themes, "[light]\nbackground = #FFFFF0\nstring = 12\n").unwrap();
        let mut app = run(false);
        assert!(app.alarmed());
        assert_eq!(
            message(&app),
            "untitled   Light theme, built in. Theme file line 3: \"12\" is not a colour \
             (write it as #RRGGBB)"
        );
        app.render();
        let lay = app.layout();
        let ground = app
            .canvas
            .pixel(lay.text.right() - 30, lay.text.bottom() - 30);
        assert_eq!(ground, 0xFFFFFF, "not the file's background");

        // The line put right: the file's colours, and nothing to say.
        std::fs::write(&themes, "[light]\nbackground = #FFFFF0\nstring = #121212\n").unwrap();
        let mut app = run(true);
        assert_eq!(message(&app), "untitled");
        app.render();
        let ground = app
            .canvas
            .pixel(lay.text.right() - 30, lay.text.bottom() - 30);
        assert_eq!(ground, 0xFFFFF0);

        // Settings that are not settings: the light theme, with a word.
        std::fs::write(&settings, "theme dark\n").unwrap();
        let app = run(false);
        assert!(app.alarmed());
        assert_eq!(
            message(&app),
            "untitled   The settings could not be read: it is not a settings file"
        );
        assert!(app.theme_line().starts_with("Light theme, from "));
    }

    #[test]
    fn a_script_run_uses_only_the_theme_files_it_is_given() {
        let files = theme_files(&args("a.txt --script walk.script").unwrap());
        assert_eq!(
            (files.themes, files.named, files.settings),
            (None, false, None)
        );
        let given = "a.txt --script walk.script --themes my.themes --settings kept";
        let files = theme_files(&args(given).unwrap());
        assert_eq!(files.themes, Some(PathBuf::from("my.themes")));
        assert!(files.named);
        assert_eq!(files.settings, Some(PathBuf::from("kept")));
        assert!(args("--themes").unwrap_err().contains("needs a file name"));
        assert!(
            args("--settings")
                .unwrap_err()
                .contains("needs a file name")
        );
        assert!(args("--print-themes").unwrap().print_themes);
        assert!(!args("a.txt").unwrap().print_themes);
    }
}
