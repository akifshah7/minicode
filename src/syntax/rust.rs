//! The scanner for Rust.
//!
//! Across lines it follows block comments, which nest, strings, raw
//! strings with their `#`s, and attributes that are not closed on their
//! line.

use super::{Kind, Sink, State, char_len, find, hex_run, is_all_caps, is_word_start, word_end};

/// In a block comment; `n` is how many are open inside each other.
const COMMENT: u8 = 1;
/// In a string.
const STRING: u8 = 2;
/// In a raw string; `n` is the number of `#` that close it.
const RAW: u8 = 3;

// `State::extra` counts the open brackets of an attribute, in every mode:
// `#[doc = "...` can leave a line inside a string inside an attribute.

pub fn scan(line: &str, state: State, out: &mut Sink) -> State {
    let b = line.as_bytes();
    let mut attr = state.extra;
    let left_in = |mode: u8, n: u8, attr: u8| State {
        mode,
        n,
        extra: attr,
        ..State::default()
    };
    let mut i = 0;
    match state.mode {
        COMMENT => {
            let mut depth = state.n;
            i = comment(b, 0, &mut depth);
            out.put(0, i, Kind::Comment);
            if depth > 0 {
                return left_in(COMMENT, depth, attr);
            }
        }
        STRING => match string(b, 0, 0, out) {
            Some(end) => i = end,
            None => return state,
        },
        RAW => match raw_end(b, 0, state.n) {
            Some(end) => {
                out.put(0, end, Kind::String);
                i = end;
            }
            None => {
                out.put(0, b.len(), Kind::String);
                return state;
            }
        },
        _ => {}
    }

    // The name after `fn` is a function whatever follows it.
    let mut after_fn = false;
    while i < b.len() {
        let c = b[i];
        let next = b.get(i + 1).copied();
        match c {
            b' ' | b'\t' => i += 1,
            b'/' if next == Some(b'/') => {
                out.put(i, b.len(), Kind::Comment);
                return left_in(0, 0, attr);
            }
            b'/' if next == Some(b'*') => {
                let mut depth = 1;
                let end = comment(b, i + 2, &mut depth);
                out.put(i, end, Kind::Comment);
                if depth > 0 {
                    return left_in(COMMENT, depth, attr);
                }
                i = end;
            }
            b'"' => match string(b, i, i + 1, out) {
                Some(end) => i = end,
                None => return left_in(STRING, 0, attr),
            },
            b'\'' => i = quote(b, i, out),
            b'0'..=b'9' => {
                let end = number(b, i);
                out.put(i, end, Kind::Number);
                i = end;
            }
            b'#' if attr == 0 && (next == Some(b'[') || b[i + 1..].starts_with(b"![")) => {
                let end = if next == Some(b'[') { i + 2 } else { i + 3 };
                out.put(i, end, Kind::Meta);
                attr = 1;
                i = end;
            }
            b'[' | b']' if attr > 0 => {
                // Past 255 brackets deep the count stops, and is wrong.
                attr = if c == b'[' {
                    attr.saturating_add(1)
                } else {
                    attr - 1
                };
                out.put(i, i + 1, Kind::Meta);
                i += 1;
            }
            _ if is_word_start(c) => {
                let end = word_end(b, i);
                let word = &line[i..end];
                let follows = b.get(end).copied();
                // Letters that are the start of a string or character.
                if matches!(word, "r" | "br" | "cr")
                    && let Some((hashes, body)) = raw_start(b, end)
                {
                    match raw_end(b, body, hashes) {
                        Some(close) => {
                            out.put(i, close, Kind::String);
                            i = close;
                        }
                        None => {
                            out.put(i, b.len(), Kind::String);
                            return left_in(RAW, hashes, attr);
                        }
                    }
                    continue;
                }
                if matches!(word, "b" | "c") && follows == Some(b'"') {
                    match string(b, i, end + 1, out) {
                        Some(close) => i = close,
                        None => return left_in(STRING, 0, attr),
                    }
                    continue;
                }
                if word == "b"
                    && follows == Some(b'\'')
                    && let Some(close) = char_end(b, end)
                {
                    out.put(i, close, Kind::String);
                    i = close;
                    continue;
                }
                if word == "r" && follows == Some(b'#') {
                    // A raw name, `r#type`: a name even where it spells
                    // a keyword.
                    i = word_end(b, end + 1);
                    if attr > 0 {
                        out.put(end - 1, i, Kind::Meta);
                    }
                    after_fn = false;
                    continue;
                }
                let mut end = end;
                let kind = if attr > 0 {
                    Kind::Meta
                } else if after_fn {
                    Kind::Function
                } else if !out.wanted() {
                    Kind::Plain
                } else if follows == Some(b'!')
                    && b.get(end + 1) != Some(&b'=')
                    && !is_keyword(word)
                {
                    // A macro call, with its `!`.
                    end += 1;
                    Kind::Meta
                } else {
                    kind_of(word, follows)
                };
                after_fn = word == "fn";
                out.put(i, end, kind);
                i = end;
                continue;
            }
            _ => {
                if attr > 0 {
                    out.put(i, i + 1, Kind::Meta);
                }
                i += 1;
            }
        }
        if c != b' ' && c != b'\t' {
            after_fn = false;
        }
    }
    left_in(0, 0, attr)
}

fn is_keyword(word: &str) -> bool {
    matches!(
        word,
        "as" | "async"
            | "await"
            | "break"
            | "const"
            | "continue"
            | "crate"
            | "dyn"
            | "else"
            | "enum"
            | "extern"
            | "fn"
            | "for"
            | "if"
            | "impl"
            | "in"
            | "let"
            | "loop"
            | "match"
            | "mod"
            | "move"
            | "mut"
            | "pub"
            | "ref"
            | "return"
            | "self"
            | "Self"
            | "static"
            | "struct"
            | "super"
            | "trait"
            | "type"
            | "unsafe"
            | "use"
            | "where"
            | "while"
            | "abstract"
            | "become"
            | "box"
            | "do"
            | "final"
            | "gen"
            | "macro"
            | "override"
            | "priv"
            | "try"
            | "typeof"
            | "unsized"
            | "virtual"
            | "yield"
    )
}

/// The kind of a name that is neither in an attribute nor a macro call.
/// `follows` is the byte right after it.
fn kind_of(word: &str, follows: Option<u8>) -> Kind {
    if is_keyword(word) {
        return Kind::Keyword;
    }
    match word {
        "true" | "false" => Kind::Constant,
        "bool" | "char" | "str" | "u8" | "u16" | "u32" | "u64" | "u128" | "usize" | "i8"
        | "i16" | "i32" | "i64" | "i128" | "isize" | "f32" | "f64" => Kind::Type,
        _ if is_all_caps(word) => Kind::Constant,
        _ if word.as_bytes()[0].is_ascii_uppercase() => Kind::Type,
        _ if follows == Some(b'(') => Kind::Function,
        _ => Kind::Plain,
    }
}

/// Reads on in a block comment from `i` with `depth` comments open inside
/// each other. Returns where the outermost closes, or the end of the line
/// with `depth` saying how many are still open. Past 255 deep the count
/// stops, and is wrong.
fn comment(b: &[u8], mut i: usize, depth: &mut u8) -> usize {
    while i < b.len() {
        if b[i] == b'*' && b.get(i + 1) == Some(&b'/') {
            i += 2;
            *depth -= 1;
            if *depth == 0 {
                return i;
            }
        } else if b[i] == b'/' && b.get(i + 1) == Some(&b'*') {
            i += 2;
            *depth = depth.saturating_add(1);
        } else {
            i += 1;
        }
    }
    b.len()
}

/// Reads a string whose text goes on at `from`; `start` is where the part
/// of it on this line begins. Returns where it ends, after the closing
/// quote, or `None` when the line ends inside it.
fn string(b: &[u8], start: usize, from: usize, out: &mut Sink) -> Option<usize> {
    let mut run = start;
    let mut i = from;
    while i < b.len() {
        match b[i] {
            b'"' => {
                out.put(run, i + 1, Kind::String);
                return Some(i + 1);
            }
            b'\\' => {
                let end = escape_end(b, i);
                if is_escape(b, i) {
                    out.put(run, i, Kind::String);
                    out.put(i, end, Kind::Escape);
                    run = end;
                }
                i = end;
            }
            _ => i += 1,
        }
    }
    out.put(run, b.len(), Kind::String);
    None
}

/// Whether the backslash at `i` begins an escape Rust knows.
fn is_escape(b: &[u8], i: usize) -> bool {
    matches!(
        b.get(i + 1),
        Some(b'n' | b'r' | b't' | b'\\' | b'0' | b'\'' | b'"' | b'x' | b'u')
    )
}

/// Where what the backslash at `i` begins ends: the character it escapes,
/// or all of `\x41` and `\u{1F600}`.
fn escape_end(b: &[u8], i: usize) -> usize {
    match b.get(i + 1) {
        None => i + 1,
        Some(b'x') => i + 2 + hex_run(b, i + 2, 2),
        Some(b'u') if b.get(i + 2) == Some(&b'{') => {
            let digits = hex_run(b, i + 3, 6);
            let close = i + 3 + digits;
            if b.get(close) == Some(&b'}') {
                close + 1
            } else {
                close
            }
        }
        Some(&c) => i + 1 + char_len(c),
    }
}

/// Where the character in quotes that starts with the `'` at `i` ends, if
/// it is one: `'a'`, `'\n'`, `'\u{e9}'`. A lifetime is not.
fn char_end(b: &[u8], i: usize) -> Option<usize> {
    let c = *b.get(i + 1)?;
    let close = match c {
        b'\'' => return None,
        b'\\' => escape_end(b, i + 1),
        _ => i + 1 + char_len(c),
    };
    (b.get(close) == Some(&b'\'')).then_some(close + 1)
}

/// At a `'`: a character in quotes, a lifetime or label, or a lone quote.
/// Returns where it ends.
fn quote(b: &[u8], i: usize, out: &mut Sink) -> usize {
    if let Some(end) = char_end(b, i) {
        if b[i + 1] == b'\\' {
            out.put(i, i + 1, Kind::String);
            out.put(i + 1, end - 1, Kind::Escape);
            out.put(end - 1, end, Kind::String);
        } else {
            out.put(i, end, Kind::String);
        }
        return end;
    }
    if b.get(i + 1).is_some_and(|&c| is_word_start(c)) {
        let end = word_end(b, i + 1);
        out.put(i, end, Kind::Lifetime);
        return end;
    }
    i + 1
}

/// After the `r` of a raw string: the number of `#` and where the text
/// begins, after the quote. `None` when no quote follows the `#`s.
fn raw_start(b: &[u8], i: usize) -> Option<(u8, usize)> {
    let hashes = b[i..].iter().take_while(|&&c| c == b'#').count();
    let hashes = u8::try_from(hashes).ok()?;
    (b.get(i + hashes as usize) == Some(&b'"')).then_some((hashes, i + hashes as usize + 1))
}

/// Where a raw string closed by a quote and `hashes` `#` ends, looking
/// from `from`.
fn raw_end(b: &[u8], from: usize, hashes: u8) -> Option<usize> {
    let mut i = from;
    while let Some(quote) = find(b, i, b"\"") {
        let after = quote + 1;
        let closing = b[after..].iter().take_while(|&&c| c == b'#').count();
        if closing >= hashes as usize {
            return Some(after + hashes as usize);
        }
        i = after;
    }
    None
}

/// Where the number that starts at `i` ends, with its suffix.
fn number(b: &[u8], i: usize) -> usize {
    let digits = |mut j: usize| {
        while j < b.len() && (b[j].is_ascii_digit() || b[j] == b'_') {
            j += 1;
        }
        j
    };
    if b[i] == b'0' && matches!(b.get(i + 1), Some(b'x' | b'o' | b'b')) {
        return word_end(b, i + 2);
    }
    let mut j = digits(i);
    if b.get(j) == Some(&b'.') {
        match b.get(j + 1) {
            Some(c) if c.is_ascii_digit() => j = digits(j + 1),
            // `1..2` is a range and `1.max(2)` a call.
            Some(&c) if c == b'.' || is_word_start(c) => {}
            _ => j += 1,
        }
    }
    if matches!(b.get(j), Some(b'e' | b'E')) {
        let sign = usize::from(matches!(b.get(j + 1), Some(b'+' | b'-')));
        if b.get(j + 1 + sign).is_some_and(|c| c.is_ascii_digit()) {
            j = digits(j + 1 + sign);
        }
    }
    word_end(b, j)
}

#[cfg(test)]
mod tests {
    use crate::syntax::Lang;
    use crate::syntax::tests::{check, paint};

    #[test]
    fn keywords_types_names_and_numbers() {
        check(
            Lang::Rust,
            &[
                "pub fn area(w: u32, h: f64) -> Option<usize> {",
                "kkk kk ffff    ttt     ttt     tttttt ttttt",
                "    let mut total = MAX_LEN + 0x1F_u8 + 1_000 + 2.5e-3f32;",
                "    kkk kkk         vvvvvvv   nnnnnnn   nnnnn   nnnnnnnnn",
                "    for i in 0..10 { total += width.max(1) as usize; }",
                "    kkk   kk n  nn                  fff n  kk ttttt",
                "    if x != y && true { return Vec::new(); }",
                "    kk           vvvv   kkkkkk ttt  fff",
                "    let t = (1.0, 2.).0; let r#type = self.r#fn;",
                "    kkk      nnn  nn  n  kkk          kkkk",
                "    struct Point<T> { x: T }  impl<T> Point<T> {}",
                "    kkkkkk ttttt t       t    kkkk t  ttttt t",
            ],
        );
    }

    #[test]
    fn macros_and_attributes() {
        check(
            Lang::Rust,
            &[
                "#[derive(Debug, Clone)] struct A;",
                "mmmmmmmmmmmmmmm mmmmmmm kkkkkk t",
                "#![allow(dead_code)]",
                "mmmmmmmmmmmmmmmmmmmm",
                "println!(\"{}\", vec![1, 2]); assert_eq!(a, b); if a!=b {}",
                "mmmmmmmm ssss  mmmm n  n    mmmmmmmmmm        kk",
                "#[cfg(any(",
                "mmmmmmmmmm",
                "    feature = \"a\", // why",
                "    mmmmmmm m sssm cccccc",
                "))] fn f() {}",
                "mmm kk f",
            ],
        );
    }

    #[test]
    fn strings_characters_and_lifetimes() {
        check(
            Lang::Rust,
            &[
                r#"let s = "a \"b\" \n \u{1F600} \x41 \q"; let c = b"x\0";"#,
                r#"kkk     ssseeseeseeseeeeeeeeeseeeessss  kkk     sssees"#,
                r"let c = ['a', '\n', '\'', '\u{e9}', b'a', 'é'];",
                r"kkk      sss  sees  sees  seeeeees  ssss  sss",
                "fn f<'a>(x: &'a str) -> &'static str { 'outer: loop { break 'outer; } }",
                "kk f ll      ll ttt      lllllll ttt   llllll  kkkk   kkkkk llllll",
                "let x = 'a;",
                "kkk     ll",
            ],
        );
    }

    #[test]
    fn a_string_goes_on_over_lines_until_its_quote() {
        check(
            Lang::Rust,
            &[
                "let s = \"one",
                "kkk     ssss",
                "  two // not a comment \\",
                "ssssssssssssssssssssssss",
                "  three\\n\"; let n = 1;",
                "sssssssees  kkk     n",
            ],
        );
    }

    #[test]
    fn a_raw_string_ends_only_at_its_own_number_of_hashes() {
        check(
            Lang::Rust,
            &[
                r###"let a = r"\n"; let b = r#"say "hi""#; let c = br##"x"#"##;"###,
                r###"kkk     sssss  kkk     sssssssssssss  kkk     sssssssssss"###,
                r###"let d = r##"first"###,
                r###"kkk     sssssssss"###,
                r###"" not yet "# nor here"###,
                r###"sssssssssssssssssssss"###,
                r###"end"## + 1"###,
                r###"ssssss   n"###,
            ],
        );
    }

    #[test]
    fn block_comments_nest_and_go_on_over_lines() {
        check(
            Lang::Rust,
            &[
                "a /* one /* two */ still */ b /* open",
                "  ccccccccccccccccccccccccc   ccccccc",
                "let x = 1; /* deeper",
                "cccccccccccccccccccc",
                "*/ fn */ fn f() {} // done /*",
                "cccccccc kk f      cccccccccc",
                "let y = 2;",
                "kkk     n",
            ],
        );
    }

    #[test]
    fn comment_signs_inside_strings_and_strings_inside_comments_are_ignored() {
        check(
            Lang::Rust,
            &[
                "let a = \"/* not a comment\"; // \"not a string",
                "kkk     ssssssssssssssssss  cccccccccccccccc",
                "let b = 1;",
                "kkk     n",
                "let c = '\"'; let d = \"'\"; /* ' \" */ let e = 2;",
                "kkk     sss  kkk     sss  ccccccccc kkk     n",
            ],
        );
    }

    #[test]
    fn doc_comments_are_comments() {
        assert_eq!(
            paint(Lang::Rust, "/// Adds `a`.\n//! About.\n/** block */ x"),
            ["ccccccccccccc", "cccccccccc", "cccccccccccc"]
        );
    }
}
