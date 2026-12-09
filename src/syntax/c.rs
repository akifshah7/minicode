//! The scanner for C.
//!
//! Across lines it follows block comments, and what a backslash at the
//! end of a line carries over: a `//` comment, a string, or a line of
//! code, on which a `#` is then not the start of a preprocessor line.

use super::{Kind, Sink, State, find, hex_run, is_all_caps, is_word_start, skip_blanks, word_end};

/// In a block comment.
const COMMENT: u8 = 1;
/// In a `//` comment whose line ended with a backslash.
const LINE_COMMENT: u8 = 2;
/// In a string or character whose line ended with a backslash; `n` is
/// the quote that closes it.
const STRING: u8 = 3;
/// In code whose line ended with a backslash.
const CONTINUED: u8 = 4;

fn left_in(mode: u8, n: u8) -> State {
    State {
        mode,
        n,
        ..State::default()
    }
}

/// How a string or character ended on its line.
enum Quoted {
    Closed(usize),
    /// The line ended with a backslash: it goes on.
    Continued,
    /// The line ended without one: so does the string.
    Cut,
}

pub fn scan(line: &str, state: State, out: &mut Sink) -> State {
    let b = line.as_bytes();
    let ends_with_backslash = b.last() == Some(&b'\\');
    let mut i = 0;
    // Nothing but blanks and comments so far on a line that is not the
    // rest of another: a `#` here begins a preprocessor line.
    let mut fresh = true;
    match state.mode {
        COMMENT => match find(b, 0, b"*/") {
            Some(close) => {
                out.put(0, close + 2, Kind::Comment);
                i = close + 2;
            }
            None => {
                out.put(0, b.len(), Kind::Comment);
                return state;
            }
        },
        LINE_COMMENT => {
            out.put(0, b.len(), Kind::Comment);
            return if ends_with_backslash {
                state
            } else {
                State::default()
            };
        }
        STRING => {
            fresh = false;
            match quoted(b, 0, 0, state.n, out) {
                Quoted::Closed(end) => i = end,
                Quoted::Continued => return state,
                Quoted::Cut => return State::default(),
            }
        }
        CONTINUED => fresh = false,
        _ => {}
    }

    while i < b.len() {
        let c = b[i];
        let next = b.get(i + 1).copied();
        match c {
            b' ' | b'\t' => {
                i += 1;
                continue;
            }
            b'/' if next == Some(b'/') => {
                out.put(i, b.len(), Kind::Comment);
                return left_in(if ends_with_backslash { LINE_COMMENT } else { 0 }, 0);
            }
            b'/' if next == Some(b'*') => match find(b, i + 2, b"*/") {
                Some(close) => {
                    out.put(i, close + 2, Kind::Comment);
                    i = close + 2;
                    continue;
                }
                None => {
                    out.put(i, b.len(), Kind::Comment);
                    return left_in(COMMENT, 0);
                }
            },
            b'#' if fresh => {
                let name = skip_blanks(b, i + 1);
                let end = word_end(b, name);
                out.put(i, end, Kind::Meta);
                i = end;
                // The file named by an #include in angle brackets.
                let open = skip_blanks(b, i);
                if matches!(
                    &line[name..end],
                    "include" | "include_next" | "import" | "embed"
                ) && b.get(open) == Some(&b'<')
                    && let Some(close) = find(b, open, b">")
                {
                    out.put(open, close + 1, Kind::String);
                    i = close + 1;
                }
            }
            b'"' | b'\'' => match quoted(b, i, i + 1, c, out) {
                Quoted::Closed(end) => i = end,
                Quoted::Continued => return left_in(STRING, c),
                Quoted::Cut => return State::default(),
            },
            b'0'..=b'9' => {
                let end = number(b, i);
                out.put(i, end, Kind::Number);
                i = end;
            }
            b'.' if next.is_some_and(|d| d.is_ascii_digit()) => {
                let end = number(b, i);
                out.put(i, end, Kind::Number);
                i = end;
            }
            _ if is_word_start(c) => {
                let end = word_end(b, i);
                let word = &line[i..end];
                let follows = b.get(end).copied();
                // The letters before a wide or UTF string or character.
                if matches!(word, "L" | "u8" | "u" | "U") && matches!(follows, Some(b'"' | b'\'')) {
                    let quote = b[end];
                    match quoted(b, i, end + 1, quote, out) {
                        Quoted::Closed(close) => i = close,
                        Quoted::Continued => return left_in(STRING, quote),
                        Quoted::Cut => return State::default(),
                    }
                } else {
                    if out.wanted() {
                        let called = b.get(skip_blanks(b, end)) == Some(&b'(');
                        out.put(i, end, kind_of(word, called));
                    }
                    i = end;
                }
            }
            _ => i += 1,
        }
        fresh = false;
    }
    left_in(if ends_with_backslash { CONTINUED } else { 0 }, 0)
}

/// The kind of a name; `called` says an opening bracket follows it.
fn kind_of(word: &str, called: bool) -> Kind {
    match word {
        "auto" | "break" | "case" | "const" | "continue" | "default" | "do" | "else" | "enum"
        | "extern" | "for" | "goto" | "if" | "inline" | "register" | "restrict" | "return"
        | "sizeof" | "static" | "struct" | "switch" | "typedef" | "union" | "volatile"
        | "while" | "_Alignas" | "_Alignof" | "_Atomic" | "_Generic" | "_Noreturn"
        | "_Static_assert" | "_Thread_local" | "alignas" | "alignof" | "constexpr"
        | "static_assert" | "thread_local" | "typeof" | "typeof_unqual" => Kind::Keyword,
        "void" | "char" | "short" | "int" | "long" | "float" | "double" | "signed" | "unsigned"
        | "bool" | "_Bool" | "_Complex" | "_Imaginary" | "_BitInt" | "_Decimal32"
        | "_Decimal64" | "_Decimal128" | "FILE" | "va_list" => Kind::Type,
        "true" | "false" | "NULL" | "nullptr" => Kind::Constant,
        _ if word.len() > 2 && word.ends_with("_t") => Kind::Type,
        _ if called => Kind::Function,
        _ if is_all_caps(word) => Kind::Constant,
        _ => Kind::Plain,
    }
}

/// Reads a string or character closed by `quote` whose text goes on at
/// `from`; `start` is where the part of it on this line begins.
fn quoted(b: &[u8], start: usize, from: usize, quote: u8, out: &mut Sink) -> Quoted {
    let mut run = start;
    let mut i = from;
    while i < b.len() {
        if b[i] == quote {
            out.put(run, i + 1, Kind::String);
            return Quoted::Closed(i + 1);
        }
        if b[i] != b'\\' {
            i += 1;
            continue;
        }
        if i + 1 == b.len() {
            out.put(run, b.len(), Kind::String);
            return Quoted::Continued;
        }
        let end = escape_end(b, i);
        out.put(run, i, Kind::String);
        out.put(i, end, Kind::Escape);
        run = end;
        i = end;
    }
    out.put(run, b.len(), Kind::String);
    Quoted::Cut
}

/// Where the escape that the backslash at `i` begins ends. There is a
/// byte after the backslash.
fn escape_end(b: &[u8], i: usize) -> usize {
    match b[i + 1] {
        b'x' => i + 2 + hex_run(b, i + 2, usize::MAX),
        b'u' => i + 2 + hex_run(b, i + 2, 4),
        b'U' => i + 2 + hex_run(b, i + 2, 8),
        b'0'..=b'7' => {
            let digits = b[i + 1..]
                .iter()
                .take(3)
                .take_while(|c| (b'0'..=b'7').contains(c))
                .count();
            i + 1 + digits
        }
        c => i + 1 + super::char_len(c),
    }
}

/// Where the number that starts at `i` ends. Like the preprocessor, this
/// takes digits, letters and dots as they come, and a sign only right
/// after the letter of an exponent.
fn number(b: &[u8], i: usize) -> usize {
    let hex = b[i] == b'0' && matches!(b.get(i + 1), Some(b'x' | b'X'));
    let mut j = i + 1;
    while j < b.len() {
        let c = b[j];
        let exponent = if hex {
            matches!(b[j - 1], b'p' | b'P')
        } else {
            matches!(b[j - 1], b'e' | b'E')
        };
        let goes_on = c.is_ascii_alphanumeric()
            || c == b'_'
            || c == b'.'
            || (matches!(c, b'+' | b'-') && exponent)
            // The digit separator of C23: 1'000'000.
            || (c == b'\'' && b.get(j + 1).is_some_and(|d| d.is_ascii_alphanumeric()));
        if !goes_on {
            break;
        }
        j += 1;
    }
    j
}

#[cfg(test)]
mod tests {
    use crate::syntax::Lang;
    use crate::syntax::tests::check;

    #[test]
    fn keywords_types_names_and_numbers() {
        check(
            Lang::C,
            &[
                "static const unsigned long limit = 0xFFul + 1.5e-3f + .5 + 1'000;",
                "kkkkkk kkkkk tttttttt tttt         nnnnnn   nnnnnnn   nn   nnnnn",
                "size_t n = strlen (s); if (n > MAX_LEN) return NULL;",
                "tttttt     ffffff      kk      vvvvvvv  kkkkkk vvvv",
                "struct point *p = malloc(sizeof(struct point)); x = 0x1p-3 - 0xE+1;",
                "kkkkkk            ffffff kkkkkk kkkkkk              nnnnnn   nnn n",
                "for (int i = 0; i < 10; i++) { total += a[i].x; }",
                "kkk  ttt     n      nn",
            ],
        );
    }

    #[test]
    fn preprocessor_lines() {
        check(
            Lang::C,
            &[
                "#include <stdio.h>",
                "mmmmmmmm sssssssss",
                "  # include \"local.h\" // ours",
                "  mmmmmmmmm sssssssss ccccccc",
                "#define SQUARE(x) ((x) * (x))",
                "mmmmmmm ffffff",
                "#ifdef DEBUG /* only then */",
                "mmmmmm vvvvv ccccccccccccccc",
                "/* a comment first */ #endif",
                "ccccccccccccccccccccc mmmmmm",
                "x = a # b;",
                "",
                "#error don't do this",
                "mmmmmm    ssssssssss",
                "int ok = 1;",
                "ttt      n",
            ],
        );
    }

    #[test]
    fn a_hash_on_the_rest_of_a_continued_line_is_not_a_directive() {
        check(
            Lang::C,
            &[
                "#define STR(x) \\",
                "mmmmmmm fff",
                "    #x",
                "",
                "#define NEXT 1",
                "mmmmmmm vvvv n",
            ],
        );
    }

    #[test]
    fn strings_and_characters() {
        check(
            Lang::C,
            &[
                r#"char *s = "a \"b\" \n \x41 \101 \u00e9"; char c = '\'', d = 'x', w = L'a';"#,
                r#"tttt      ssseeseeseeseeeeseeeeseeeeees  tttt     sees      sss      ssss"#,
                r#"wchar_t *w = L"wide"; char8_t *u = u8"utf"; int n = sizeof "/* no */";"#,
                r#"ttttttt      sssssss  ttttttt      sssssss  ttt     kkkkkk ssssssssss"#,
            ],
        );
    }

    #[test]
    fn a_block_comment_goes_on_over_lines_and_does_not_nest() {
        check(
            Lang::C,
            &[
                "int a; /* one",
                "ttt    cccccc",
                " * two /* still one \" '",
                "ccccccccccccccccccccccc",
                " */ int b; /* three */ int c; // four /*",
                "ccc ttt    ccccccccccc ttt    cccccccccc",
                "int d;",
                "ttt",
            ],
        );
    }

    #[test]
    fn a_backslash_carries_a_line_comment_or_a_string_to_the_next_line() {
        check(
            Lang::C,
            &[
                "int a; // goes on \\",
                "ttt    cccccccccccc",
                "int still_comment; \\",
                "cccccccccccccccccccc",
                "and this",
                "cccccccc",
                "int b = 1;",
                "ttt     n",
                "char *s = \"one \\",
                "tttt      ssssss",
                "two\" + 1;",
                "ssss   n",
                "char *t = \"not closed",
                "tttt      sssssssssss",
                "int c = 2;",
                "ttt     n",
            ],
        );
    }
}
