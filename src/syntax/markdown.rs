//! The scanner for Markdown.
//!
//! Across lines it follows fenced code blocks and HTML comments. A block
//! whose fence names one of the other languages is coloured by that
//! language's scanner, whose own state travels inside this one.
//!
//! Emphasis, links and code in backticks are found within one line only,
//! and by simpler rules than the full ones of CommonMark.

use super::{Kind, Lang, Sink, State, find, skip_blanks};

/// In an HTML comment.
const COMMENT: u8 = 1;

pub fn scan(line: &str, state: State, out: &mut Sink) -> State {
    let b = line.as_bytes();
    if state.fence > 0 {
        return fenced(line, state, out);
    }
    if state.mode == COMMENT {
        return match find(b, 0, b"-->") {
            Some(close) => {
                out.put(0, close + 3, Kind::Comment);
                inline(b, close + 3, Kind::Plain, out)
            }
            None => {
                out.put(0, b.len(), Kind::Comment);
                state
            }
        };
    }

    let indent = b.iter().take_while(|&&c| c == b' ').count();
    let mut i = indent;
    let mut base = Kind::Plain;
    // Quote signs, which can stand before anything else.
    while indent <= 3 && b.get(i) == Some(&b'>') {
        out.put(i, i + 1, Kind::Marker);
        base = Kind::Quote;
        i = skip_blanks(b, i + 1);
    }
    let rest = line[i..].trim_end();
    let first = rest.bytes().next().unwrap_or(b' ');

    // The fence that opens a code block. In a quote it is only marked:
    // the lines of such a block each begin with a quote sign.
    if let Some(length) = fence_length(rest.as_bytes()) {
        let info = rest[length..].trim();
        if first == b'~' || !info.contains('`') {
            out.put(i, i + length, Kind::Marker);
            out.put(
                b.len() - line[i + length..].trim_start().len(),
                i + rest.len(),
                Kind::Meta,
            );
            if base == Kind::Quote {
                return State::default();
            }
            let word = info.split([' ', '\t', ',', '{']).next().unwrap_or("");
            let lang = Lang::of_fence(word).filter(|&lang| lang != Lang::Markdown);
            return State {
                fence: length.min(255) as u8,
                fence_char: first,
                fence_lang: Lang::code(lang),
                ..State::default()
            };
        }
    }
    if indent <= 3 {
        // A heading: one to six `#` and a blank.
        let hashes = rest.bytes().take_while(|&c| c == b'#').count();
        if (1..=6).contains(&hashes)
            && matches!(rest.as_bytes().get(hashes), None | Some(b' ' | b'\t'))
        {
            out.put(i, b.len(), Kind::Heading);
            return State::default();
        }
        // A rule, or the line under a heading: `---`, `* * *`, `===`.
        let signs = rest.bytes().filter(|&c| c != b' ' && c != b'\t').count();
        let all = |sign: u8| rest.bytes().all(|c| c == sign || c == b' ' || c == b'\t');
        if (signs >= 3 && matches!(first, b'-' | b'*' | b'_') && all(first))
            || (first == b'=' && all(b'=') && signs == rest.len())
        {
            out.put(i, i + rest.len(), Kind::Marker);
            return State::default();
        }
    }
    // The sign of a list item, with a task box if it has one.
    let after = |at: usize| matches!(b.get(at), None | Some(b' ' | b'\t'));
    let digits = rest.bytes().take_while(|c| c.is_ascii_digit()).count();
    let item = if matches!(first, b'-' | b'+' | b'*') && after(i + 1) {
        Some(i + 1)
    } else if (1..=9).contains(&digits)
        && matches!(b.get(i + digits), Some(b'.' | b')'))
        && after(i + digits + 1)
    {
        Some(i + digits + 1)
    } else {
        None
    };
    if let Some(end) = item {
        out.put(i, end, Kind::Marker);
        i = skip_blanks(b, end);
        if matches!(&b[i..], [b'[', b' ' | b'x' | b'X', b']', ..]) && after(i + 3) {
            out.put(i, i + 3, Kind::Marker);
            i += 3;
        }
    } else if first == b'['
        && indent <= 3
        && let Some(close) = closing(b, i)
        && b.get(close + 1) == Some(&b':')
    {
        // Where a link leads, set down on a line of its own: `[name]: url`.
        out.put(i, close + 2, Kind::Link);
        let url = skip_blanks(b, close + 2);
        out.put(url, i + rest.len(), Kind::Url);
        return State::default();
    }
    inline(b, i, base, out)
}

/// The number of backticks or tildes at the start of `rest` when they
/// make a fence, which takes three.
fn fence_length(rest: &[u8]) -> Option<usize> {
    let sign = *rest.first()?;
    let length = rest.iter().take_while(|&&c| c == sign).count();
    (matches!(sign, b'`' | b'~') && length >= 3).then_some(length)
}

/// A line inside a fenced code block: the fence that closes it, or code.
fn fenced(line: &str, state: State, out: &mut Sink) -> State {
    let b = line.as_bytes();
    let start = skip_blanks(b, 0);
    let rest = line[start..].trim_end().as_bytes();
    if rest.len() >= state.fence as usize && rest.iter().all(|&c| c == state.fence_char) {
        out.put(start, start + rest.len(), Kind::Marker);
        return State::default();
    }
    let Some(lang) = Lang::from_code(state.fence_lang) else {
        out.put(0, b.len(), Kind::Code);
        return state;
    };
    let inner = State {
        fence: 0,
        fence_char: 0,
        fence_lang: 0,
        ..state
    };
    let inner = super::scan(lang, inner, line, out);
    State {
        mode: inner.mode,
        n: inner.n,
        extra: inner.extra,
        ..state
    }
}

/// Reads running text from `i` to the end of the line. Text that is
/// nothing else is of kind `base`.
fn inline(b: &[u8], mut i: usize, base: Kind, out: &mut Sink) -> State {
    // Where the text not yet put begins.
    let mut run = i;
    while i < b.len() {
        let c = b[i];
        // What begins here: where it ends, and the kinds of its two
        // parts, the second of which starts at `split`.
        let mut found: Option<(usize, usize, Kind, Kind)> = None;
        match c {
            b'\\' if b.get(i + 1).is_some_and(|c| c.is_ascii_punctuation()) => {
                i += 2;
                continue;
            }
            b'`' => {
                let ticks = run_length(b, i);
                match code_end(b, i, ticks) {
                    Some(end) => found = Some((end, end, Kind::Code, Kind::Code)),
                    None => {
                        i += ticks;
                        continue;
                    }
                }
            }
            b'<' if b[i..].starts_with(b"<!--") => match find(b, i + 4, b"-->") {
                Some(close) => found = Some((close + 3, close + 3, Kind::Comment, Kind::Comment)),
                None => {
                    out.put(run, i, base);
                    out.put(i, b.len(), Kind::Comment);
                    return State {
                        mode: COMMENT,
                        ..State::default()
                    };
                }
            },
            b'<' => {
                if let Some(end) = autolink_end(b, i) {
                    found = Some((end, end, Kind::Url, Kind::Url));
                }
            }
            b'[' => {
                if let Some((text, end)) = link_end(b, i) {
                    found = Some((end, text, Kind::Link, Kind::Url));
                }
            }
            b'!' if b.get(i + 1) == Some(&b'[') => {
                if let Some((text, end)) = link_end(b, i + 1) {
                    found = Some((end, text, Kind::Link, Kind::Url));
                }
            }
            b'*' | b'_' => {
                let signs = run_length(b, i);
                match emphasis_end(b, i, signs) {
                    Some(end) => {
                        let kind = if signs >= 2 {
                            Kind::Strong
                        } else {
                            Kind::Emphasis
                        };
                        found = Some((end, end, kind, kind));
                    }
                    None => {
                        i += signs;
                        continue;
                    }
                }
            }
            b'h' if (b[i..].starts_with(b"http://") || b[i..].starts_with(b"https://"))
                && (i == 0 || !b[i - 1].is_ascii_alphanumeric()) =>
            {
                let end = url_end(b, i);
                found = Some((end, end, Kind::Url, Kind::Url));
            }
            _ => {}
        }
        match found {
            Some((end, split, kind, second)) => {
                out.put(run, i, base);
                out.put(i, split, kind);
                out.put(split, end, second);
                i = end;
                run = end;
            }
            None => i += 1,
        }
    }
    out.put(run, b.len(), base);
    State::default()
}

/// How many times the byte at `i` is repeated from there on.
fn run_length(b: &[u8], i: usize) -> usize {
    b[i..].iter().take_while(|&&c| c == b[i]).count()
}

/// Where code that opens with `ticks` backticks at `i` ends: after the
/// next run of exactly as many.
fn code_end(b: &[u8], i: usize, ticks: usize) -> Option<usize> {
    let mut at = i + ticks;
    while at < b.len() {
        if b[at] != b'`' {
            at += 1;
            continue;
        }
        let length = run_length(b, at);
        if length == ticks {
            return Some(at + length);
        }
        at += length;
    }
    None
}

/// Where the bracket opened at `i` is closed, counting brackets of the
/// same kind inside it and passing over escaped characters.
fn closing(b: &[u8], i: usize) -> Option<usize> {
    let (open, close) = (b[i], if b[i] == b'[' { b']' } else { b')' });
    let mut depth = 0usize;
    let mut at = i;
    while at < b.len() {
        let c = b[at];
        if c == b'\\' {
            at += 2;
            continue;
        }
        if c == open {
            depth += 1;
        } else if c == close {
            depth -= 1;
            if depth == 0 {
                return Some(at);
            }
        }
        at += 1;
    }
    None
}

/// For the `[` at `i`: if it begins a link, `[text](url)` or
/// `[text][name]`, where the text ends, after its `]`, and where the
/// whole link ends.
fn link_end(b: &[u8], i: usize) -> Option<(usize, usize)> {
    let text = closing(b, i)? + 1;
    match b.get(text) {
        Some(b'(' | b'[') => Some((text, closing(b, text)? + 1)),
        _ => None,
    }
}

/// Where the address in angle brackets that starts at `i` ends, if it is
/// one: `<https://example.org>`, `<me@example.org>`.
fn autolink_end(b: &[u8], i: usize) -> Option<usize> {
    let close = find(b, i, b">")?;
    let inside = &b[i + 1..close];
    let is_address = inside.first().is_some_and(|c| c.is_ascii_alphabetic())
        && !inside.iter().any(|&c| c == b' ' || c == b'\t' || c == b'<')
        && (inside.contains(&b'@') || inside.windows(3).any(|w| w == b"://"));
    is_address.then_some(close + 1)
}

/// Where the bare address that starts at `i` ends: at a blank or a
/// bracket, and before any punctuation that ends the sentence around it.
fn url_end(b: &[u8], i: usize) -> usize {
    let mut end = i;
    while end < b.len()
        && !matches!(
            b[end],
            b' ' | b'\t' | b'<' | b'>' | b')' | b']' | b'"' | b'`'
        )
    {
        end += 1;
    }
    while end > i
        && matches!(
            b[end - 1],
            b'.' | b',' | b';' | b':' | b'!' | b'?' | b'\'' | b'*'
        )
    {
        end -= 1;
    }
    end
}

/// Where the emphasis that opens with `signs` stars or underscores at
/// `i` ends: after the next run of as many that follows a character
/// which is not a blank. `None` when the signs here cannot open one or
/// nothing on the line closes it.
fn emphasis_end(b: &[u8], i: usize, signs: usize) -> Option<usize> {
    let sign = b[i];
    let word = |at: usize| {
        b.get(at)
            .is_some_and(|c| c.is_ascii_alphanumeric() || *c >= 0x80)
    };
    let blank = |at: usize| matches!(b.get(at), None | Some(b' ' | b'\t'));
    // An underscore inside a word is part of the word.
    let inside = |from: usize, to: usize| sign == b'_' && from > 0 && word(from - 1) && word(to);
    if signs > 3 || blank(i + signs) || inside(i, i + signs) {
        return None;
    }
    let mut at = i + signs;
    while at < b.len() {
        match b[at] {
            b'\\' => at += 2,
            b'`' => {
                // Signs inside code do not close anything.
                let ticks = run_length(b, at);
                at = code_end(b, at, ticks).unwrap_or(at + ticks);
            }
            c if c == sign => {
                let length = run_length(b, at);
                if length == signs && !blank(at - 1) && !inside(at, at + length) {
                    return Some(at + length);
                }
                at += length;
            }
            _ => at += 1,
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use crate::syntax::Lang;
    use crate::syntax::tests::check;

    #[test]
    fn headings_lists_quotes_and_rules() {
        check(
            Lang::Markdown,
            &[
                "# Title with `code` and *stars*",
                "hhhhhhhhhhhhhhhhhhhhhhhhhhhhhhh",
                "   ###### Six",
                "   hhhhhhhhhh",
                "####### seven is too many, #hashtag",
                "",
                "#not a heading",
                "",
                "- item",
                "r",
                "  * [x] done, + [ ] open, 12. twelfth",
                "  r rrr",
                "3) third",
                "rr",
                "-not an item, 1.5 neither",
                "",
                "> quoted **text**",
                "r qqqqqqqbbbbbbbb",
                "> > - twice",
                "r r r qqqqq",
                "---",
                "rrr",
                " * * *",
                " rrrrr",
                "Title",
                "",
                "=====",
                "rrrrr",
                "-- two are not a rule",
                "",
            ],
        );
    }

    #[test]
    fn emphasis_code_and_links_within_a_line() {
        check(
            Lang::Markdown,
            &[
                "some *emphasis*, **strong**, __also__ and _this_, ***both***",
                "     iiiiiiiiii  bbbbbbbbbb  bbbbbbbb     iiiiii  bbbbbbbbbb",
                "2 * 3 * 4, snake_case_name, a*b, **open, \\*escaped\\*",
                "",
                "`code *here*` and ``a ` b`` but ` not closed",
                "ddddddddddddd     ddddddddd",
                "*emphasis `with * code` inside*",
                "iiiiiiiiiiiiiiiiiiiiiiiiiiiiiii",
                "a [link](http://x.y/z_(a)) and ![image](pic.png) and [named][ref] and [plain]",
                "  aaaaaauuuuuuuuuuuuuuuuuu     aaaaaaaauuuuuuuuu     aaaaaaauuuuu",
                "see https://example.org/a_b. Or <http://example.org>, <me@example.org>, <b>.",
                "    uuuuuuuuuuuuuuuuuuuuuuu     uuuuuuuuuuuuuuuuuuuu  uuuuuuuuuuuuuuuu",
                "[ref]: https://example.org  \"Title\"",
                "aaaaaa uuuuuuuuuuuuuuuuuuuuuuuuuuuu",
            ],
        );
    }

    #[test]
    fn an_html_comment_goes_on_over_lines() {
        check(
            Lang::Markdown,
            &[
                "text <!-- one --> text <!-- two",
                "     cccccccccccc      cccccccc",
                "# not a heading",
                "ccccccccccccccc",
                "three --> *back*",
                "ccccccccc iiiiii",
            ],
        );
    }

    #[test]
    fn a_fenced_block_goes_on_to_a_fence_at_least_as_long() {
        check(
            Lang::Markdown,
            &[
                "```",
                "rrr",
                "# not a heading, *not emphasis*",
                "ddddddddddddddddddddddddddddddd",
                "~~~",
                "ddd",
                "``",
                "dd",
                "``` not a closing fence",
                "ddddddddddddddddddddddd",
                "  ````",
                "  rrrr",
                "*out* again",
                "iiiii",
                "~~~~ text",
                "rrrr mmmm",
                "```",
                "ddd",
                "~~~~",
                "rrrr",
                "`` ` `` and ```inline``` are not fences",
                "ddddddd     dddddddddddd",
            ],
        );
    }

    #[test]
    fn a_block_in_a_known_language_is_coloured_as_that_language() {
        check(
            Lang::Markdown,
            &[
                "Some *Rust*:",
                "     iiiiii",
                "```rust",
                "rrrmmmm",
                "let s = \"a string /* that",
                "kkk     sssssssssssssssss",
                "goes on\"; /* and a comment",
                "ssssssss  cccccccccccccccc",
                "``` in it */ fn f() {}",
                "cccccccccccc kk f",
                "```",
                "rrr",
                "let *x* = 1;",
                "    iii",
                "``` python title=\"x\"",
                "rrr mmmmmmmmmmmmmmmm",
                "def f(): return '''",
                "kkk f    kkkkkk sss",
                "a ``` inside",
                "ssssssssssss",
                "''' # end",
                "sss ccccc",
                "```",
                "rrr",
                "~~~json",
                "rrrmmmm",
                "{\"a\": [1, true]}",
                " yyy   n  vvvv",
                "~~~",
                "rrr",
                "```c",
                "rrrm",
                "int x; /* open",
                "ttt    ccccccc",
                "```",
                "rrr",
                "*text*, not a comment",
                "iiiiii",
            ],
        );
    }
}
