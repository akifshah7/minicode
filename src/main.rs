mod app;
mod canvas;
mod document;
mod editor;
mod event;
mod font;
mod png;
mod rope;
mod script;
mod sdl;

use app::App;
use document::Document;
use editor::Editor;
use event::Event;
use script::{Request, Step};
use sdl::{SystemClipboard, Window};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::{Duration, Instant};

const USAGE: &str = "\
usage: minicode [FILE] [options]

  FILE             the file to edit; it is created on first save if missing
  --script FILE    run the commands in FILE instead of waiting for input,
                   then exit (see src/script.rs for the commands)
  --size WxH       window size in pixels (default 1000x700)
  --zoom N         text size, 1 to 4 (default 1)
  --timing         print how long loading and drawing took
  --help           show this text
";

#[derive(Debug)]
struct Options {
    file: Option<PathBuf>,
    script: Option<PathBuf>,
    size: (i32, i32),
    zoom: i32,
    timing: bool,
}

fn parse_args(args: &[String]) -> Result<Options, String> {
    let mut options = Options {
        file: None,
        script: None,
        size: (1000, 700),
        zoom: 1,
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
            "--timing" => options.timing = true,
            flag if flag.starts_with("--") => return Err(format!("unknown option {flag}")),
            file if options.file.is_none() => options.file = Some(PathBuf::from(file)),
            _ => return Err("only one file can be opened for now".to_string()),
        }
    }
    Ok(options)
}

/// Frame times, for `--timing`.
#[derive(Default)]
struct Timing {
    frames: u32,
    total: Duration,
    slowest: Duration,
}

/// Draws the window if anything changed and shows it.
fn frame(app: &mut App, window: &mut Window, timing: &mut Timing) {
    if app.needs_redraw() {
        let start = Instant::now();
        app.render();
        let took = start.elapsed();
        timing.frames += 1;
        timing.total += took;
        timing.slowest = timing.slowest.max(took);
        window.present(&app.canvas);
    }
    window.set_title(&app.title());
    window.set_pointer(app.pointer());
}

fn run_interactive(app: &mut App, window: &mut Window, timing: &mut Timing) {
    let start = Instant::now();
    while !app.quit {
        app.set_time(start.elapsed().as_millis() as u64);
        frame(app, window, timing);
        let events = window.wait_events(app.wait_ms());
        app.set_time(start.elapsed().as_millis() as u64);
        for event in events {
            app.handle(event);
        }
        app.handle(Event::Tick);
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

fn run_script(
    app: &mut App,
    window: &mut Window,
    steps: &[Step],
    timing: &mut Timing,
) -> Result<(), String> {
    app.blink = false;
    pump(app, window);
    frame(app, window, timing);
    for step in steps {
        let request = script::run(app, &step.command)
            .map_err(|e| format!("script line {}: {e}", step.line))?;
        match request {
            Request::Nothing => {}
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
                app.render();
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
                    pump(app, window);
                    frame(app, window, timing);
                    std::thread::sleep(Duration::from_millis(5));
                }
            }
            Request::Quit => break,
        }
        pump(app, window);
        if app.quit {
            break;
        }
        frame(app, window, timing);
    }
    if app.editor.doc.modified {
        eprintln!("minicode: the script ended with unsaved changes");
    }
    Ok(())
}

/// Opens the file named on the command line. When it cannot be edited the
/// editor still starts, with an empty unnamed text and the reason to show, so
/// that nothing typed afterwards can be saved over the file by accident.
fn open_or_explain(path: &Path) -> (Document, Option<String>) {
    match Document::open(path) {
        Ok(doc) => {
            // Better to hear now than after an hour's typing.
            let notice = doc.unsavable().map(|why| format!("New file, but {why}"));
            (doc, notice)
        }
        Err(why) => {
            let name = path
                .file_name()
                .unwrap_or(path.as_os_str())
                .to_string_lossy();
            (
                Document::empty(),
                Some(format!("Cannot open {name}: {why}")),
            )
        }
    }
}

fn run(options: Options) -> Result<(), String> {
    let load_start = Instant::now();
    let (doc, notice) = match &options.file {
        Some(path) => open_or_explain(path),
        None => (Document::empty(), None),
    };
    let load_time = load_start.elapsed();
    let steps = match &options.script {
        Some(path) => {
            let source = std::fs::read_to_string(path)
                .map_err(|e| format!("cannot read script {}: {e}", path.display()))?;
            Some(script::parse(&source).map_err(|e| format!("script {}, {e}", path.display()))?)
        }
        None => None,
    };

    let (bytes, lines) = (doc.text.len(), doc.text.line_count());
    let mut app = App::new(
        Editor::new(doc),
        Box::new(SystemClipboard),
        options.size.0,
        options.size.1,
    );
    app.set_scale(options.zoom);
    if let Some(notice) = notice {
        app.warn(notice);
    }
    let mut window = Window::open(&app.title(), options.size.0, options.size.1)?;
    // The display may not have given the size asked for.
    let (w, h) = window.size();
    app.handle(Event::Resize { w, h });

    let mut timing = Timing::default();
    let result = match &steps {
        Some(steps) => run_script(&mut app, &mut window, steps, &mut timing),
        None => {
            run_interactive(&mut app, &mut window, &mut timing);
            Ok(())
        }
    };
    if options.timing {
        eprintln!("loaded {bytes} bytes, {lines} lines in {load_time:.1?}");
        eprintln!(
            "drew {} frames at {}x{}: average {:.2?}, slowest {:.2?}",
            timing.frames,
            app.canvas.w,
            app.canvas.h,
            timing.total / timing.frames.max(1),
            timing.slowest
        );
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
        let (doc, notice) = open_or_explain(&src);
        assert!(doc.path.is_none() && doc.text.is_empty());
        assert_eq!(
            notice.as_deref(),
            Some("Cannot open src: it is a folder, not a file")
        );

        let (doc, notice) = open_or_explain(&src.join("no-such-file.rs"));
        assert!(doc.path.is_some() && doc.is_new);
        assert_eq!(notice, None);

        let (doc, notice) = open_or_explain(Path::new("src/no-such-folder/file.rs"));
        assert!(doc.path.is_some() && doc.is_new);
        assert_eq!(
            notice.as_deref(),
            Some("New file, but the folder src/no-such-folder does not exist")
        );
    }

    #[test]
    fn command_line_is_parsed() {
        let o = args("notes.txt --script s.txt --size 800x600 --zoom 2 --timing").unwrap();
        assert_eq!(o.file.as_deref(), Some(Path::new("notes.txt")));
        assert_eq!(o.script.as_deref(), Some(Path::new("s.txt")));
        assert_eq!((o.size, o.zoom, o.timing), ((800, 600), 2, true));

        let o = args("").unwrap();
        assert!(o.file.is_none() && o.script.is_none());
        assert_eq!((o.size, o.zoom, o.timing), ((1000, 700), 1, false));

        assert!(args("--size 800").unwrap_err().contains("not a size"));
        assert!(args("--size 0x10").unwrap_err().contains("not a size"));
        assert!(args("--zoom 9").unwrap_err().contains("not a zoom"));
        assert!(args("--script").unwrap_err().contains("needs a file name"));
        assert!(args("--frobnicate").unwrap_err().contains("unknown option"));
        assert!(args("a.txt b.txt").unwrap_err().contains("only one file"));
    }
}
