//! What the typing help has to know about a text: where a bracket's
//! partner is, whether a place lies in code, in a comment or in a string,
//! and how each language writes a comment.
//!
//! Nothing here keeps anything. What is code and what is not is asked of
//! the scanners of `syntax.rs`, a line at a time, starting from the
//! nearest of the line states that `colour.rs` keeps for colouring. So a
//! question about one place reads a few dozen lines, and a search for a
//! partner reads the lines between the two brackets and little more.

use crate::colour::Colouring;
use crate::document::Document;
use crate::syntax::{Kind, Lang, Sink, Span, State, scan};

/// How far a bracket's partner is looked for, in bytes of text read. A
/// partner further off is not found, and neither is one in a line longer
/// than this.
pub const REACH: usize = 1 << 20;

/// Lines to a block when a text without a language is read backwards.
const BLOCK_LINES: usize = 32;

/// What a place in the text is part of.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Class {
    Code,
    Comment,
    /// A string, or what a language has in place of one: a character
    /// constant, a member's name in JSON.
    Text,
}

impl Class {
    fn of(kind: Kind) -> Class {
        match kind {
            Kind::Comment => Class::Comment,
            // JSON draws a string that is not closed, or is in single
            // quotes, as an error.
            Kind::String | Kind::Escape | Kind::Key | Kind::Error => Class::Text,
            _ => Class::Code,
        }
    }

    /// The class of byte `off` of a line with these spans. `span` is
    /// where to start looking and is moved on, for asking about one byte
    /// after another.
    fn at(spans: &[Span], span: &mut usize, off: usize) -> Class {
        while *span < spans.len() && spans[*span].end <= off {
            *span += 1;
        }
        match spans.get(*span) {
            Some(found) if found.start <= off => Class::of(found.kind),
            _ => Class::Code,
        }
    }
}

/// The bracket that closes `open`.
pub fn closer(open: char) -> Option<char> {
    match open {
        '(' => Some(')'),
        '[' => Some(']'),
        '{' => Some('}'),
        _ => None,
    }
}

/// The bracket that `close` closes.
pub fn opener(close: char) -> Option<char> {
    match close {
        ')' => Some('('),
        ']' => Some('['),
        '}' => Some('{'),
        _ => None,
    }
}

/// What a language puts before and after a line to make it a comment. C
/// gets `//`, which every compiler since C99 takes; JSON gets it too,
/// since that is what the scanner here reads as a comment in JSON. `None`
/// for plain text, which has no comments.
pub fn comment_signs(lang: Option<Lang>) -> Option<(&'static str, &'static str)> {
    Some(match lang? {
        Lang::Rust | Lang::C | Lang::Json => ("//", ""),
        Lang::Python => ("#", ""),
        Lang::Markdown => ("<!--", "-->"),
    })
}

/// Whether `word`, right before a quote, belongs to the string that the
/// quote opens: the `r` of `r"..."`, the `f` of `f'...'`.
pub fn is_string_prefix(lang: Option<Lang>, word: &str) -> bool {
    let known: &[&str] = match lang {
        Some(Lang::Rust) => &["b", "r", "br", "c", "cr"],
        Some(Lang::C) => &["L", "u", "U", "u8"],
        Some(Lang::Python) => {
            return (1..=2).contains(&word.len()) && word.chars().all(|c| "rbufRBUF".contains(c));
        }
        _ => &[],
    };
    known.contains(&word)
}

/// One line of a text and what each part of it is.
pub struct Line {
    /// Without its line break.
    pub text: String,
    /// Where the line starts in the whole text.
    pub start: usize,
    spans: Vec<Span>,
}

impl Line {
    /// The class of the byte `off` bytes into the line.
    pub fn class_at(&self, off: usize) -> Class {
        let mut span = self.spans.partition_point(|span| span.end <= off);
        Class::at(&self.spans, &mut span, off)
    }
}

/// The language of the text and the state line `line` starts in, or
/// `None` for a text without a language.
fn state_of(colours: &mut Colouring, doc: &Document, line: usize) -> Option<(Lang, State)> {
    let (lang, mut at, mut state) = colours.mark_before(doc, line)?;
    if at < line {
        let mut read = 0;
        doc.text.each_line(at, |text| {
            state = scan(lang, state, text, &mut Sink::none());
            read += text.len() + 1;
            at += 1;
            at < line
        });
        colours.count_read(read);
    }
    Some((lang, state))
}

/// Line `line` of the document. Of a line longer than `REACH` nothing is
/// found out: all of it counts as code.
pub fn line(colours: &mut Colouring, doc: &Document, line: usize) -> Line {
    let range = doc.text.line_range(line);
    let start = range.start;
    let text = doc.text.slice(range);
    let mut spans = Vec::new();
    if text.len() <= REACH
        && let Some((lang, state)) = state_of(colours, doc, line)
    {
        scan(
            lang,
            state,
            &text,
            &mut Sink::new(&mut spans, 0, usize::MAX),
        );
        colours.count_read(text.len() + 1);
    }
    Line { text, start, spans }
}

/// What a character typed at `at` would be part of. The end of a `//`
/// comment is still comment and the place after a closing quote is code
/// again, which the colours of what is there already do not tell. So the
/// line is read up to `at` with one more character put after it, and the
/// answer is what that character came out as. The character is a digit:
/// no language makes anything but a number or a name of a digit that
/// follows code, and none lets it end a string or a comment.
pub fn class_typed_at(colours: &mut Colouring, doc: &Document, at: usize) -> Class {
    let text = &doc.text;
    let line = text.byte_to_line(at);
    let start = text.line_to_byte(line);
    if at - start > REACH {
        return Class::Code;
    }
    let Some((lang, state)) = state_of(colours, doc, line) else {
        return Class::Code;
    };
    let mut probe = text.slice(start..at);
    probe.push('0');
    let last = probe.len() - 1;
    let mut spans = Vec::new();
    scan(
        lang,
        state,
        &probe,
        &mut Sink::new(&mut spans, last, last + 1),
    );
    colours.count_read(probe.len());
    Class::at(&spans, &mut 0, last)
}

/// The outcome of looking for a bracket.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Found {
    At(usize),
    /// The text was read to its end, or to its start, and it is not there.
    Nowhere,
    /// It is not within `REACH`. It may be further off.
    TooFar,
}

/// The brackets `open` and `close` of class `class` in one line, as byte
/// offsets into it and whether each is an opening one, in order. Moves
/// `state` on to the next line.
fn brackets_in(
    line: &str,
    lang_state: &mut Option<(Lang, State)>,
    (open, close): (u8, u8),
    class: Class,
    spans: &mut Vec<Span>,
    mut each: impl FnMut(usize, bool),
) {
    let any = line.bytes().any(|b| b == open || b == close);
    spans.clear();
    if let Some((lang, state)) = lang_state {
        // The colours of a line without such a bracket are not needed,
        // only the state after it.
        let mut sink = if any {
            Sink::new(spans, 0, usize::MAX)
        } else {
            Sink::none()
        };
        *state = scan(*lang, *state, line, &mut sink);
    }
    if !any {
        return;
    }
    let mut span = 0;
    for (off, &b) in line.as_bytes().iter().enumerate() {
        if (b == open || b == close) && Class::at(spans, &mut span, off) == class {
            each(off, b == open);
        }
    }
}

/// The bracket that closes one that was opened before `from`: the first
/// `close` at or after `from` that is not used up by an `open` on the
/// way. Only brackets of class `class` count.
pub fn closing(
    colours: &mut Colouring,
    doc: &Document,
    from: usize,
    (open, close): (char, char),
    class: Class,
) -> Found {
    let text = &doc.text;
    let first = text.byte_to_line(from);
    let mut lang_state = state_of(colours, doc, first);
    let mut start = text.line_to_byte(first);
    let (mut depth, mut read) = (0usize, 0usize);
    let mut found = Found::Nowhere;
    let mut spans = Vec::new();
    text.each_line(first, |line| {
        if line.len() > REACH {
            found = Found::TooFar;
            return false;
        }
        let pair = (open as u8, close as u8);
        brackets_in(
            line,
            &mut lang_state,
            pair,
            class,
            &mut spans,
            |off, opens| {
                if start + off < from || found != Found::Nowhere {
                    return;
                }
                if opens {
                    depth += 1;
                } else if depth == 0 {
                    found = Found::At(start + off);
                } else {
                    depth -= 1;
                }
            },
        );
        start += line.len() + 1;
        read += line.len() + 1;
        if found == Found::Nowhere && read > REACH {
            found = Found::TooFar;
        }
        found == Found::Nowhere
    });
    colours.count_read(read);
    found
}

/// The bracket that is still open at `before`: the last `open` before it
/// that no `close` on the way closes. Only brackets of class `class`
/// count.
///
/// A scanner reads forwards only. So the text is taken a block at a time,
/// going backwards: from one of the colouring's marks, where the state is
/// known, to the next, noting the brackets in between and then going
/// through those last first.
pub fn opening(
    colours: &mut Colouring,
    doc: &Document,
    before: usize,
    (open, close): (char, char),
    class: Class,
) -> Found {
    let text = &doc.text;
    // The lines of a block are those from `first` up to `end_line`.
    let mut end_line = text.byte_to_line(before) + 1;
    let (mut depth, mut read) = (0usize, 0usize);
    let mut spans = Vec::new();
    let mut hits: Vec<(usize, bool)> = Vec::new();
    loop {
        let (first, mut lang_state) = match colours.mark_before(doc, end_line - 1) {
            Some((lang, line, state)) => (line, Some((lang, state))),
            None => ((end_line - 1) / BLOCK_LINES * BLOCK_LINES, None),
        };
        let mut start = text.line_to_byte(first);
        let mut line_no = first;
        let mut too_long = false;
        hits.clear();
        text.each_line(first, |line| {
            if line.len() > REACH {
                too_long = true;
                return false;
            }
            let pair = (open as u8, close as u8);
            brackets_in(
                line,
                &mut lang_state,
                pair,
                class,
                &mut spans,
                |off, opens| {
                    if start + off < before {
                        hits.push((start + off, opens));
                    }
                },
            );
            start += line.len() + 1;
            read += line.len() + 1;
            line_no += 1;
            line_no < end_line
        });
        colours.count_read(start - text.line_to_byte(first));
        if too_long {
            return Found::TooFar;
        }
        for &(at, opens) in hits.iter().rev() {
            if !opens {
                depth += 1;
            } else if depth == 0 {
                return Found::At(at);
            } else {
                depth -= 1;
            }
        }
        if first == 0 {
            return Found::Nowhere;
        }
        if read > REACH {
            return Found::TooFar;
        }
        end_line = first;
    }
}

/// Where the partner of the bracket at `at` is: the one that closes it,
/// or the one it closes. A bracket in a comment pairs with one in a
/// comment and a bracket in a string with one in a string, so that
/// neither is taken for part of the code around it. Also says which of
/// the three the bracket is: one without a partner is a mistake in code,
/// and nothing of note in a comment or a string.
pub fn partner(colours: &mut Colouring, doc: &Document, at: usize) -> (Class, Found) {
    let text = &doc.text;
    let Some(ch) = text.char_at(at) else {
        return (Class::Code, Found::Nowhere);
    };
    let line_no = text.byte_to_line(at);
    if text.line_range(line_no).len() > REACH {
        return (Class::Code, Found::TooFar);
    }
    let here = line(colours, doc, line_no);
    let class = here.class_at(at - here.start);
    let found = if let Some(close) = closer(ch) {
        closing(colours, doc, at + 1, (ch, close), class)
    } else if let Some(open) = opener(ch) {
        opening(colours, doc, at, (open, ch), class)
    } else {
        Found::Nowhere
    };
    (class, found)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::colour::tests::doc;
    use crate::rope::tests::Rng;
    use crate::syntax::tests::{LANGS, random_line};

    fn name(lang: Option<Lang>) -> &'static str {
        match lang {
            Some(Lang::Rust) => "a.rs",
            Some(Lang::C) => "a.c",
            Some(Lang::Python) => "a.py",
            Some(Lang::Json) => "a.json",
            Some(Lang::Markdown) => "a.md",
            None => "a.txt",
        }
    }

    /// The class of every byte of `text`, found by reading all of it from
    /// its first line.
    fn classes(lang: Option<Lang>, text: &str) -> Vec<Class> {
        let mut out = Vec::with_capacity(text.len());
        let mut state = State::default();
        for line in text.split('\n') {
            let mut spans = Vec::new();
            if let Some(lang) = lang {
                state = scan(lang, state, line, &mut Sink::new(&mut spans, 0, usize::MAX));
            }
            let mut span = 0;
            out.extend((0..line.len()).map(|off| Class::at(&spans, &mut span, off)));
            out.push(Class::Code);
        }
        out
    }

    /// The partner of the bracket at `at`, found the slow and sure way.
    fn slow_partner(text: &str, classes: &[Class], at: usize) -> Option<usize> {
        let bytes = text.as_bytes();
        let ch = bytes[at] as char;
        let (open, close, forward) = match (closer(ch), opener(ch)) {
            (Some(close), _) => (ch, close, true),
            (_, Some(open)) => (open, ch, false),
            _ => return None,
        };
        let mut depth = 0;
        let places: Vec<usize> = if forward {
            (at + 1..bytes.len()).collect()
        } else {
            (0..at).rev().collect()
        };
        for i in places {
            if classes[i] != classes[at] {
                continue;
            }
            let c = bytes[i] as char;
            let (deeper, ends) = if forward {
                (open, close)
            } else {
                (close, open)
            };
            if c == deeper {
                depth += 1;
            } else if c == ends {
                if depth == 0 {
                    return Some(i);
                }
                depth -= 1;
            }
        }
        None
    }

    #[test]
    fn every_bracket_of_random_texts_finds_the_partner_a_full_read_finds() {
        let mut rng = Rng(0x5EED_0B0B);
        let mut pairs = 0;
        for round in 0..40 {
            let lang = [None]
                .into_iter()
                .chain(LANGS.map(Some))
                .nth(round % 6)
                .unwrap();
            // Mostly lines of brackets and names, so that pairs reach
            // over many lines, and now and then a line of anything.
            let lines: Vec<String> = (0..rng.below(200))
                .map(|_| {
                    if rng.below(5) == 0 {
                        random_line(&mut rng)
                    } else {
                        const PIECES: [&str; 12] = [
                            "(", ")", "{", "}", "[", "]", "x", " ", "f", "// ", "\"", "é",
                        ];
                        (0..rng.below(6))
                            .map(|_| PIECES[rng.below(PIECES.len())])
                            .collect()
                    }
                })
                .collect();
            let text = lines.join("\n");
            let doc = doc(name(lang), &text);
            let mut colours = Colouring::new();
            let classes = classes(lang, &text);
            for (at, b) in text.bytes().enumerate() {
                if !b"()[]{}".contains(&b) {
                    continue;
                }
                let expected = slow_partner(&text, &classes, at);
                let found = match partner(&mut colours, &doc, at).1 {
                    Found::At(partner) => Some(partner),
                    Found::Nowhere => None,
                    Found::TooFar => panic!("too far in a small text"),
                };
                assert_eq!(found, expected, "bracket at {at} of {lang:?}:\n{text}");
                pairs += usize::from(found.is_some());
            }
        }
        assert!(pairs > 1000, "only {pairs} pairs were tried");
    }

    #[test]
    fn brackets_in_strings_and_comments_are_not_part_of_the_code() {
        let text = "fn f() { // not this }\n    let s = \"}\"; /* nor } this */\n    g(')');\n}\n";
        let doc = doc("a.rs", text);
        let mut colours = Colouring::new();
        let open = text.find('{').unwrap();
        let close = text.rfind('}').unwrap();
        assert_eq!(partner(&mut colours, &doc, open).1, Found::At(close));
        assert_eq!(partner(&mut colours, &doc, close).1, Found::At(open));
        let call = text.find("g(").unwrap() + 1;
        assert_eq!(partner(&mut colours, &doc, call).1, Found::At(call + 4));
        // The one in the comment has no partner among the comments.
        let in_comment = text.find("this }").unwrap() + 5;
        assert_eq!(
            partner(&mut colours, &doc, in_comment),
            (Class::Comment, Found::Nowhere)
        );
        // In a text without a language everything counts.
        let plain = crate::colour::tests::doc("a.txt", text);
        assert_eq!(
            partner(&mut colours, &plain, open).1,
            Found::At(in_comment),
            "the first }} of all"
        );
    }

    #[test]
    fn a_bracket_in_a_comment_pairs_with_one_in_a_comment() {
        let text = "/* (see\n   below) */ call(1)\n";
        let doc = doc("a.c", text);
        let mut colours = Colouring::new();
        let open = text.find('(').unwrap();
        let close = text.find(')').unwrap();
        assert_eq!(partner(&mut colours, &doc, open).1, Found::At(close));
        assert_eq!(partner(&mut colours, &doc, close).1, Found::At(open));
    }

    #[test]
    fn what_is_typed_at_a_place_is_code_comment_or_string() {
        let text = "let a = \"one\"; // two\n/* three\nfour */ five\n";
        let doc = doc("a.rs", text);
        let mut colours = Colouring::new();
        let mut class = |at: &str, plus: usize| {
            class_typed_at(&mut colours, &doc, text.find(at).unwrap() + plus)
        };
        assert_eq!(class("let", 0), Class::Code);
        assert_eq!(class("\"one", 0), Class::Code, "before the opening quote");
        assert_eq!(class("\"one", 1), Class::Text, "after the opening quote");
        assert_eq!(class("one\"", 3), Class::Text, "before the closing quote");
        assert_eq!(class("one\"", 4), Class::Code, "after the closing quote");
        assert_eq!(class("//", 0), Class::Code);
        assert_eq!(class(" two", 4), Class::Comment, "the end of a // comment");
        assert_eq!(
            class("four", 0),
            Class::Comment,
            "a line that starts in one"
        );
        assert_eq!(class(" five", 0), Class::Code, "right after the */");

        // In JSON a name is a string, and a bare digit after code is not
        // taken for the error it would be as a word.
        let json = crate::colour::tests::doc("a.json", "{\"name\": [1, \"two\"]}");
        let mut class = |at: usize| class_typed_at(&mut colours, &json, at);
        assert_eq!(class(1), Class::Code);
        assert_eq!(class(3), Class::Text);
        assert_eq!(class(10), Class::Code);
        assert_eq!(class(16), Class::Text);
    }

    #[test]
    fn a_partner_out_of_reach_is_not_looked_for_to_the_end() {
        let line = "let filler = call(1, [2, 3]);\n";
        // Backwards the search goes a block at a time and may find what
        // is a block further off than `REACH`.
        let body = line.repeat((REACH + 64 * 1024) / line.len());
        let text = format!("fn far() {{\n{body}}}\nfn near() {{ }}\n");
        let doc = doc("a.rs", &text);
        let mut colours = Colouring::new();
        let open = text.find('{').unwrap();
        let close = text.find("}\nfn near").unwrap();
        let before = colours.read;
        assert_eq!(partner(&mut colours, &doc, open).1, Found::TooFar);
        let read = (colours.read - before) as usize;
        assert!(read < REACH + 2 * line.len() + 16, "read {read} bytes");
        // Backwards the text up to the bracket has to be read once, for
        // the states of its lines; the search itself gives up in time.
        colours.mark_before(&doc, usize::MAX);
        let before = colours.read;
        assert_eq!(partner(&mut colours, &doc, close).1, Found::TooFar);
        let read = (colours.read - before) as usize;
        assert!(read < REACH + 16 * 1024, "read {read} bytes");
        // What is near is found, also that far down.
        let near = text.rfind('{').unwrap();
        assert_eq!(partner(&mut colours, &doc, near).1, Found::At(near + 2));
    }

    #[test]
    fn comment_signs_and_string_prefixes_by_language() {
        assert_eq!(comment_signs(Some(Lang::Rust)), Some(("//", "")));
        assert_eq!(comment_signs(Some(Lang::Python)), Some(("#", "")));
        assert_eq!(comment_signs(Some(Lang::Markdown)), Some(("<!--", "-->")));
        assert_eq!(comment_signs(None), None);
        assert!(is_string_prefix(Some(Lang::Python), "f"));
        assert!(is_string_prefix(Some(Lang::Python), "Rb"));
        assert!(!is_string_prefix(Some(Lang::Python), "x"));
        assert!(is_string_prefix(Some(Lang::Rust), "br"));
        assert!(!is_string_prefix(Some(Lang::Rust), "f"));
        assert!(is_string_prefix(Some(Lang::C), "u8"));
        assert!(!is_string_prefix(None, "r"));
    }
}
