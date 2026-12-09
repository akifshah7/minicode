//! Syntax colouring, the part that reads the text: which language a file
//! is in, and for each language a scanner that reads one line and says
//! what each stretch of it is.
//!
//! A scanner never looks beyond its line. What it has to know about the
//! lines before, such as a block comment still open, it is handed as a
//! `State`, and it hands back the state the next line starts in. That makes
//! a line's colours depend on two things only, its own text and the state
//! before it, which is what `colour.rs` builds on to recolour a text
//! without reading all of it again.

mod c;
mod json;
mod markdown;
mod python;
mod rust;

use crate::rope::Rope;
use std::path::Path;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lang {
    Rust,
    C,
    Python,
    Json,
    Markdown,
}

impl Lang {
    /// The language of a file, told by the end of its name. A file whose
    /// name tells nothing but whose first line asks for Python (`#!...python`)
    /// is Python. `None` is plain text, which is not coloured.
    pub fn of(path: Option<&Path>, text: &Rope) -> Option<Lang> {
        let by_name = path
            .and_then(|path| path.extension())
            .and_then(|ext| ext.to_str())
            .and_then(Lang::of_extension);
        if by_name.is_some() {
            return by_name;
        }
        // The first line, or as much of it as the first few pieces of
        // the text hold: enough for any `#!` line.
        let mut pieces = text.chunks(0..text.len());
        let start = pieces.next().filter(|piece| piece.starts_with("#!"))?;
        let mut first = String::new();
        for piece in std::iter::once(start).chain(pieces).take(4) {
            let line = piece.split('\n').next().unwrap_or(piece);
            first.push_str(line);
            if line.len() < piece.len() {
                break;
            }
        }
        first.contains("python").then_some(Lang::Python)
    }

    fn of_extension(ext: &str) -> Option<Lang> {
        const KNOWN: [(&str, Lang); 14] = [
            ("rs", Lang::Rust),
            ("c", Lang::C),
            ("h", Lang::C),
            ("py", Lang::Python),
            ("pyi", Lang::Python),
            ("pyw", Lang::Python),
            ("json", Lang::Json),
            ("jsonc", Lang::Json),
            ("jsonl", Lang::Json),
            ("ndjson", Lang::Json),
            ("geojson", Lang::Json),
            ("md", Lang::Markdown),
            ("markdown", Lang::Markdown),
            ("mkd", Lang::Markdown),
        ];
        KNOWN
            .iter()
            .find(|(known, _)| ext.eq_ignore_ascii_case(known))
            .map(|&(_, lang)| lang)
    }

    /// The language a Markdown code block names after its opening fence.
    fn of_fence(word: &str) -> Option<Lang> {
        const KNOWN: [(&str, Lang); 9] = [
            ("rust", Lang::Rust),
            ("rs", Lang::Rust),
            ("c", Lang::C),
            ("h", Lang::C),
            ("python", Lang::Python),
            ("python3", Lang::Python),
            ("py", Lang::Python),
            ("json", Lang::Json),
            ("jsonc", Lang::Json),
        ];
        KNOWN
            .iter()
            .find(|(known, _)| word.eq_ignore_ascii_case(known))
            .map(|&(_, lang)| lang)
    }

    pub fn name(self) -> &'static str {
        match self {
            Lang::Rust => "Rust",
            Lang::C => "C",
            Lang::Python => "Python",
            Lang::Json => "JSON",
            Lang::Markdown => "Markdown",
        }
    }

    /// A number for the language, to keep in a `State`; 0 is no language.
    fn code(lang: Option<Lang>) -> u8 {
        match lang {
            None => 0,
            Some(Lang::Rust) => 1,
            Some(Lang::C) => 2,
            Some(Lang::Python) => 3,
            Some(Lang::Json) => 4,
            Some(Lang::Markdown) => 5,
        }
    }

    fn from_code(code: u8) -> Option<Lang> {
        [
            Lang::Rust,
            Lang::C,
            Lang::Python,
            Lang::Json,
            Lang::Markdown,
        ]
        .into_iter()
        .find(|&lang| Lang::code(Some(lang)) == code)
    }
}

/// What a stretch of text is, which decides its colour.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Plain,
    Comment,
    String,
    /// An escape such as `\n` inside a string.
    Escape,
    Number,
    /// A value with a name: `true`, `null`, `None`, `MAX_SIZE`.
    Constant,
    Keyword,
    Type,
    /// A name that is being called or defined as a function.
    Function,
    /// What speaks to the compiler rather than being the program: Rust
    /// attributes and macro calls, C preprocessor lines, Python decorators.
    Meta,
    /// A Rust lifetime or loop label.
    Lifetime,
    /// The name of a member in JSON.
    Key,
    /// Something the language does not allow, where that is cheap to tell.
    Error,
    Heading,
    Strong,
    Emphasis,
    /// Code within Markdown, inline or in a block of no known language.
    Code,
    /// The text of a Markdown link.
    Link,
    Url,
    /// Markdown's own signs: list bullets, `>`, code fences, rules.
    Marker,
    /// Quoted text in Markdown.
    Quote,
}

impl Kind {
    /// One letter per kind, for showing colours as text in scripts and
    /// tests; a blank for plain text.
    pub fn letter(self) -> char {
        match self {
            Kind::Plain => ' ',
            Kind::Comment => 'c',
            Kind::String => 's',
            Kind::Escape => 'e',
            Kind::Number => 'n',
            Kind::Constant => 'v',
            Kind::Keyword => 'k',
            Kind::Type => 't',
            Kind::Function => 'f',
            Kind::Meta => 'm',
            Kind::Lifetime => 'l',
            Kind::Key => 'y',
            Kind::Error => 'x',
            Kind::Heading => 'h',
            Kind::Strong => 'b',
            Kind::Emphasis => 'i',
            Kind::Code => 'd',
            Kind::Link => 'a',
            Kind::Url => 'u',
            Kind::Marker => 'r',
            Kind::Quote => 'q',
        }
    }
}

/// A stretch of one line, in bytes from the start of the line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Span {
    pub start: usize,
    pub end: usize,
    pub kind: Kind,
}

/// What a line starts inside of. Small and comparable on purpose: one is
/// kept for every so many lines of a text, and recolouring after an edit
/// stops at the first line whose state comes out as it was.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct State {
    /// 0 is ordinary code or text. Each scanner has its own other values.
    mode: u8,
    /// A number that goes with the mode: how deep, how many, which quote.
    n: u8,
    /// More of the same, where one number is not enough.
    extra: u8,
    /// Markdown only. The line is in a fenced code block: the length of
    /// the fence that opened it (0 in no block), the character it is made
    /// of and the language of the block, as `Lang::code` numbers it. The
    /// three fields above then belong to the scanner of that language.
    fence: u8,
    fence_char: u8,
    fence_lang: u8,
}

/// Where a scanner puts what it finds.
pub struct Sink<'a> {
    spans: Option<&'a mut Vec<Span>>,
    /// Spans before this index belong to other lines.
    first: usize,
    /// Only what lies within these bytes of the line is wanted.
    from: usize,
    to: usize,
}

impl<'a> Sink<'a> {
    /// For reading a line only to learn the state after it.
    pub fn none() -> Sink<'static> {
        Sink {
            spans: None,
            first: 0,
            from: 0,
            to: 0,
        }
    }

    /// Adds the spans of a line to `spans`, leaving out those that lie
    /// wholly outside bytes `from..to` of the line.
    pub fn new(spans: &'a mut Vec<Span>, from: usize, to: usize) -> Sink<'a> {
        Sink {
            first: spans.len(),
            spans: Some(spans),
            from,
            to,
        }
    }

    /// Whether anything put here is kept. A scanner may skip work that
    /// only decides a colour when it is not.
    fn wanted(&self) -> bool {
        self.spans.is_some()
    }

    /// Scanners put spans in the order they come in the line. Plain text
    /// is not put at all.
    fn put(&mut self, start: usize, end: usize, kind: Kind) {
        let Some(spans) = &mut self.spans else {
            return;
        };
        if kind == Kind::Plain || start >= end || end <= self.from || start >= self.to {
            return;
        }
        if spans.len() > self.first
            && let Some(last) = spans.last_mut()
            && last.kind == kind
            && last.end == start
        {
            last.end = end;
            return;
        }
        spans.push(Span { start, end, kind });
    }
}

/// The colours of a line as text: one letter under every character, the
/// letter of its kind (see `Kind::letter`). Blanks at the end are left
/// off.
pub fn letters(line: &str, spans: &[Span]) -> String {
    let mut span = 0;
    let all: String = line
        .char_indices()
        .map(|(at, _)| {
            while span < spans.len() && spans[span].end <= at {
                span += 1;
            }
            match spans.get(span) {
                Some(found) if found.start <= at => found.kind.letter(),
                _ => ' ',
            }
        })
        .collect();
    all.trim_end().to_string()
}

/// Reads one line, without its line break, that starts in `state`. Puts
/// what it finds into `out` and returns the state the next line starts in.
pub fn scan(lang: Lang, state: State, line: &str, out: &mut Sink) -> State {
    // A CR that is in the text is not part of a line end, but at the end
    // of a line it is not part of what the line says either.
    let line = line.strip_suffix('\r').unwrap_or(line);
    match lang {
        Lang::Rust => rust::scan(line, state, out),
        Lang::C => c::scan(line, state, out),
        Lang::Python => python::scan(line, state, out),
        Lang::Json => json::scan(line, state, out),
        Lang::Markdown => markdown::scan(line, state, out),
    }
}

// ---- what the scanners share ------------------------------------------------

/// A byte that can start a name. Every byte of a character outside ASCII
/// counts, so names in any script hold together and a scanner never stops
/// in the middle of a character.
fn is_word_start(b: u8) -> bool {
    b.is_ascii_alphabetic() || b == b'_' || b >= 0x80
}

fn is_word(b: u8) -> bool {
    is_word_start(b) || b.is_ascii_digit()
}

/// Where the name that starts at `i` ends.
fn word_end(b: &[u8], i: usize) -> usize {
    let mut end = i;
    while end < b.len() && is_word(b[end]) {
        end += 1;
    }
    end
}

/// The first byte at or after `i` that is not a blank.
fn skip_blanks(b: &[u8], i: usize) -> usize {
    let mut at = i;
    while at < b.len() && (b[at] == b' ' || b[at] == b'\t') {
        at += 1;
    }
    at
}

/// Where `what` first occurs at or after `from`.
fn find(b: &[u8], from: usize, what: &[u8]) -> Option<usize> {
    if from > b.len() {
        return None;
    }
    b[from..]
        .windows(what.len())
        .position(|w| w == what)
        .map(|at| from + at)
}

/// Bytes in the character whose first byte is `first`.
fn char_len(first: u8) -> usize {
    match first {
        0..=0xBF => 1,
        0xC0..=0xDF => 2,
        0xE0..=0xEF => 3,
        _ => 4,
    }
}

/// How many of the bytes from `i` on are hex digits, up to `most`.
fn hex_run(b: &[u8], i: usize, most: usize) -> usize {
    b[i.min(b.len())..]
        .iter()
        .take(most)
        .take_while(|c| c.is_ascii_hexdigit())
        .count()
}

/// A name written in capitals, as constants are: `MAX_LEN`, `EOF`.
fn is_all_caps(word: &str) -> bool {
    word.len() > 1
        && word.bytes().any(|c| c.is_ascii_uppercase())
        && word
            .bytes()
            .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == b'_')
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// Scans `text` line by line and draws the colours as text: under
    /// every character the letter of its kind (see `Kind::letter`).
    pub fn paint(lang: Lang, text: &str) -> Vec<String> {
        let mut state = State::default();
        let mut out = Vec::new();
        for line in text.split('\n') {
            let mut spans = Vec::new();
            let after = scan(lang, state, line, &mut Sink::new(&mut spans, 0, usize::MAX));
            // Reading for the state alone must come to the same state.
            assert_eq!(scan(lang, state, line, &mut Sink::none()), after);
            state = after;
            out.push(letters(line, &spans));
        }
        out
    }

    /// One letter per character of `line`. Checks on the way that the
    /// spans are in order, do not overlap and lie on whole characters.
    pub fn letters(line: &str, spans: &[Span]) -> String {
        let mut at = 0;
        for span in spans {
            assert!(span.start >= at && span.end > span.start, "{spans:?}");
            assert!(span.end <= line.len(), "{span:?} in {line:?}");
            assert!(line.is_char_boundary(span.start) && line.is_char_boundary(span.end));
            at = span.end;
        }
        super::letters(line, spans)
    }

    /// Checks a text against the colours expected for it, written as
    /// pairs of lines: the text, and under it the letters.
    pub fn check(lang: Lang, pairs: &[&str]) {
        assert!(pairs.len().is_multiple_of(2));
        let lines: Vec<&str> = pairs.iter().step_by(2).copied().collect();
        let painted = paint(lang, &lines.join("\n"));
        let mut wrong = String::new();
        for (i, line) in lines.iter().enumerate() {
            let expected = pairs[2 * i + 1].trim_end();
            if painted[i] != expected {
                wrong.push_str(&format!(
                    "line {}:\n    {line}\n    {}   <- is\n    {expected}   <- expected\n",
                    i + 1,
                    painted[i]
                ));
            }
        }
        assert!(wrong.is_empty(), "\n{wrong}");
    }

    #[test]
    fn the_language_is_told_by_the_file_name() {
        let none = Rope::new();
        let of = |name: &str| Lang::of(Some(Path::new(name)), &none);
        assert_eq!(of("src/main.rs"), Some(Lang::Rust));
        assert_eq!(of("a.c"), Some(Lang::C));
        assert_eq!(of("a.h"), Some(Lang::C));
        assert_eq!(of("tool.py"), Some(Lang::Python));
        assert_eq!(of("data.JSON"), Some(Lang::Json));
        assert_eq!(of("README.md"), Some(Lang::Markdown));
        assert_eq!(of("notes.txt"), None);
        assert_eq!(of("Makefile"), None);
        assert_eq!(of(".rs"), None);
        assert_eq!(Lang::of(None, &none), None);
    }

    #[test]
    fn a_first_line_that_asks_for_python_makes_a_file_python() {
        let script = Rope::from_text("#!/usr/bin/env python3\nprint(1)\n");
        assert_eq!(
            Lang::of(Some(Path::new("tool")), &script),
            Some(Lang::Python)
        );
        assert_eq!(Lang::of(None, &script), Some(Lang::Python));
        // The name wins when it says something.
        assert_eq!(Lang::of(Some(Path::new("tool.c")), &script), Some(Lang::C));
        let shell = Rope::from_text("#!/bin/sh\necho python\n");
        assert_eq!(Lang::of(Some(Path::new("tool")), &shell), None);
        // Also when the text is in small pieces, and when its first line
        // is long and not in ASCII.
        let mut typed = Rope::new();
        for (at, ch) in "#!/usr/bin/env python3".char_indices() {
            typed.insert(at, &ch.to_string());
        }
        typed.insert(0, "");
        assert_eq!(Lang::of(None, &typed), Some(Lang::Python));
        let long = Rope::from_text(&format!("#!a{}\npython", "é".repeat(9000)));
        assert_eq!(Lang::of(None, &long), None);
        let other = Rope::from_text(&format!("a{}", "é".repeat(9000)));
        assert_eq!(Lang::of(None, &other), None);
        assert_eq!(Lang::of(None, &Rope::from_text("#")), None);
    }

    #[test]
    fn languages_keep_their_numbers() {
        for lang in LANGS {
            assert_eq!(Lang::from_code(Lang::code(Some(lang))), Some(lang));
        }
        assert_eq!(Lang::from_code(0), None);
    }

    /// Any line in any state must scan without a panic, give spans that
    /// are in order and on whole characters, and come to the same state
    /// whether the spans are kept or not.
    #[test]
    fn scanners_take_anything() {
        use crate::rope::tests::Rng;
        let mut rng = Rng(0x5EED_1234_ABCD_0001);
        for lang in LANGS {
            let mut state = State::default();
            for _ in 0..6000 {
                let line = random_line(&mut rng);
                let mut spans = Vec::new();
                let after = scan(
                    lang,
                    state,
                    &line,
                    &mut Sink::new(&mut spans, 0, usize::MAX),
                );
                letters(&line, &spans);
                assert_eq!(
                    scan(lang, state, &line, &mut Sink::none()),
                    after,
                    "{lang:?} {state:?} {line:?}"
                );
                // Now and then start afresh, so every state is left again.
                state = if rng.below(40) == 0 {
                    State::default()
                } else {
                    after
                };
            }
        }
    }

    pub const LANGS: [Lang; 5] = [
        Lang::Rust,
        Lang::C,
        Lang::Python,
        Lang::Json,
        Lang::Markdown,
    ];

    /// A line made of whatever opens, closes or upsets something in one
    /// of the languages.
    pub fn random_line(rng: &mut crate::rope::tests::Rng) -> String {
        const PIECES: [&str; 60] = [
            "/*",
            "*/",
            "//",
            "\"",
            "'",
            "\\",
            "#",
            "r#\"",
            "\"#",
            "\"\"\"",
            "'''",
            "```",
            "~~~",
            "`",
            "*",
            "**",
            "_",
            "[",
            "]",
            "(",
            ")",
            "<",
            ">",
            "<!--",
            "-->",
            "!",
            "{",
            "}",
            ":",
            ",",
            ".",
            "-",
            "+",
            "=",
            " ",
            " ",
            "\t",
            "0x1F",
            "1.5e-3",
            "12",
            "fn",
            "let",
            "def",
            "class",
            "true",
            "null",
            "int",
            "include",
            "rust",
            "x",
            "Abc",
            "MAX",
            "é",
            "→",
            "𝄞",
            "\\n",
            "\\u{1F600}",
            "\\x4",
            "b'",
            "http://a.b/c",
        ];
        (0..rng.below(14))
            .map(|_| PIECES[rng.below(PIECES.len())])
            .collect()
    }

    #[test]
    fn a_sink_keeps_only_what_is_asked_for_and_joins_what_touches() {
        let mut spans = vec![Span {
            start: 0,
            end: 4,
            kind: Kind::Comment,
        }];
        let mut sink = Sink::new(&mut spans, 10, 20);
        // Touches the span of an earlier line: not joined to it.
        sink.put(4, 12, Kind::Comment);
        sink.put(12, 14, Kind::Comment);
        sink.put(14, 15, Kind::Plain);
        sink.put(0, 10, Kind::String);
        sink.put(20, 30, Kind::String);
        sink.put(19, 30, Kind::Number);
        sink.put(5, 5, Kind::Number);
        let kept: Vec<(usize, usize, Kind)> =
            spans.iter().map(|s| (s.start, s.end, s.kind)).collect();
        assert_eq!(
            kept,
            [
                (0, 4, Kind::Comment),
                (4, 14, Kind::Comment),
                (19, 30, Kind::Number)
            ]
        );
    }
}
