//! The scanner for JSON.
//!
//! JSON has nothing that runs over lines. Comments are not JSON, but
//! files that are JSON in all else have them, so `//` and `/* */` are
//! read as comments, and the second of these is followed across lines.
//! A string is the name of a member when a colon follows it on its line.

use super::{Kind, Sink, State, char_len, find, hex_run, is_word, skip_blanks, word_end};

/// In a block comment.
const COMMENT: u8 = 1;

pub fn scan(line: &str, state: State, out: &mut Sink) -> State {
    let b = line.as_bytes();
    let in_comment = State {
        mode: COMMENT,
        ..State::default()
    };
    let mut i = 0;
    if state.mode == COMMENT {
        match find(b, 0, b"*/") {
            Some(close) => {
                out.put(0, close + 2, Kind::Comment);
                i = close + 2;
            }
            None => {
                out.put(0, b.len(), Kind::Comment);
                return state;
            }
        }
    }
    while i < b.len() {
        let c = b[i];
        match c {
            b' ' | b'\t' | b'{' | b'}' | b'[' | b']' | b',' | b':' => i += 1,
            b'"' => i = string(b, i, out),
            b'/' if b.get(i + 1) == Some(&b'/') => {
                out.put(i, b.len(), Kind::Comment);
                return State::default();
            }
            b'/' if b.get(i + 1) == Some(&b'*') => match find(b, i + 2, b"*/") {
                Some(close) => {
                    out.put(i, close + 2, Kind::Comment);
                    i = close + 2;
                }
                None => {
                    out.put(i, b.len(), Kind::Comment);
                    return in_comment;
                }
            },
            b'-' | b'+' | b'.' | b'0'..=b'9' => {
                let mut end = i + 1;
                while end < b.len() && (is_word(b[end]) || matches!(b[end], b'-' | b'+' | b'.')) {
                    end += 1;
                }
                let kind = if is_number(&b[i..end]) {
                    Kind::Number
                } else {
                    Kind::Error
                };
                out.put(i, end, kind);
                i = end;
            }
            _ if is_word(c) => {
                let end = word_end(b, i);
                let kind = match &line[i..end] {
                    "true" | "false" | "null" => Kind::Constant,
                    _ => Kind::Error,
                };
                out.put(i, end, kind);
                i = end;
            }
            _ => {
                out.put(i, i + char_len(c), Kind::Error);
                i += char_len(c);
            }
        }
    }
    State::default()
}

/// Reads the string whose opening quote is at `i` and returns where it
/// ends. A string cannot run past its line: one that is not closed there
/// is an error.
fn string(b: &[u8], i: usize, out: &mut Sink) -> usize {
    // First to the end, to learn what the string is; then its parts.
    let mut end = i + 1;
    let mut closed = false;
    while end < b.len() {
        match b[end] {
            b'"' => {
                end += 1;
                closed = true;
                break;
            }
            b'\\' if end + 1 < b.len() => end += 1 + char_len(b[end + 1]),
            _ => end += 1,
        }
    }
    if !out.wanted() {
        return end;
    }
    let kind = if !closed {
        Kind::Error
    } else if b.get(skip_blanks(b, end)) == Some(&b':') {
        Kind::Key
    } else {
        Kind::String
    };
    let mut run = i;
    let mut at = i + 1;
    while at < end {
        if b[at] != b'\\' || at + 1 >= end {
            at += 1;
            continue;
        }
        let (escape_end, known) = match b[at + 1] {
            b'"' | b'\\' | b'/' | b'b' | b'f' | b'n' | b'r' | b't' => (at + 2, true),
            b'u' => {
                let digits = hex_run(b, at + 2, 4);
                (at + 2 + digits, digits == 4)
            }
            c => (at + 1 + char_len(c), false),
        };
        out.put(run, at, kind);
        out.put(
            at,
            escape_end,
            if known { Kind::Escape } else { Kind::Error },
        );
        run = escape_end;
        at = escape_end;
    }
    out.put(run, end, kind);
    end
}

/// Whether these bytes are a number as JSON writes it: `-12`, `0.5`,
/// `1e9`; not `012`, `.5`, `1.` or `+1`.
fn is_number(b: &[u8]) -> bool {
    let digits = |from: usize| {
        b[from.min(b.len())..]
            .iter()
            .take_while(|c| c.is_ascii_digit())
            .count()
    };
    let mut i = usize::from(b.first() == Some(&b'-'));
    let whole = digits(i);
    if whole == 0 || (whole > 1 && b[i] == b'0') {
        return false;
    }
    i += whole;
    if b.get(i) == Some(&b'.') {
        let fraction = digits(i + 1);
        if fraction == 0 {
            return false;
        }
        i += 1 + fraction;
    }
    if matches!(b.get(i), Some(b'e' | b'E')) {
        i += 1 + usize::from(matches!(b.get(i + 1), Some(b'+' | b'-')));
        let exponent = digits(i);
        if exponent == 0 {
            return false;
        }
        i += exponent;
    }
    i == b.len()
}

#[cfg(test)]
mod tests {
    use crate::syntax::Lang;
    use crate::syntax::tests::check;

    #[test]
    fn names_values_and_numbers() {
        check(
            Lang::Json,
            &[
                r#"{"name": "minicode", "tabs" : [1, -2.5e+3, 0], "ok": true, "none": null}"#,
                r#" yyyyyy  ssssssssss  yyyyyy    n  nnnnnnn  n   yyyy  vvvv  yyyyyy  vvvv"#,
                r#"  "a\tb\u00e9\"c": "x\\", "k""#,
                r#"  yyeeyeeeeeeeeyy  ssees  sss"#,
                r#"  : 1"#,
                r#"    n"#,
            ],
        );
    }

    #[test]
    fn what_is_not_json_is_marked() {
        check(
            Lang::Json,
            &[
                r#"[01, 1., .5, +1, 1e, 0.5, -0, 1E-2, yes, True, 'a', "\q\u12"]"#,
                r#" xx  xx  xx  xx  xx  nnn  nn  nnnn  xxx  xxxx  xxx  sxxxxxxs"#,
                r#"{"k": "not closed"#,
                r#" yyy  xxxxxxxxxxx"#,
                r#""next": 1}"#,
                r#"yyyyyy  n"#,
            ],
        );
    }

    #[test]
    fn comments_are_allowed_and_block_comments_go_on_over_lines() {
        check(
            Lang::Json,
            &[
                r#"{ // settings"#,
                r#"  ccccccccccc"#,
                r#"  "a": 1, /* one "x": 2,"#,
                r#"  yyy  n  cccccccccccccc"#,
                r#"  "b": 3,"#,
                r#"ccccccccc"#,
                r#"  */ "c": "/* text */""#,
                r#"cccc yyy  ssssssssssss"#,
            ],
        );
    }
}
