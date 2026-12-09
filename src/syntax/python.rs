//! The scanner for Python.
//!
//! Across lines it follows strings in triple quotes, and strings in single
//! quotes whose line ends with a backslash.

use super::{Kind, Sink, State, find, hex_run, is_all_caps, is_word_start, skip_blanks, word_end};

/// In a string; `n` is its quote character and `extra` holds the two
/// flags below.
const STRING: u8 = 1;
/// The string is in triple quotes.
const TRIPLE: u8 = 1;
/// The string is raw: a backslash in it is not an escape.
const RAW: u8 = 2;

pub fn scan(line: &str, state: State, out: &mut Sink) -> State {
    let b = line.as_bytes();
    let mut i = 0;
    // Nothing but blanks so far on a line that begins a statement.
    let mut first = true;
    if state.mode == STRING {
        first = false;
        match string(b, 0, 0, state.n, state.extra, out) {
            Ok(end) => i = end,
            Err(open) => return open,
        }
    }
    // The name after `def` is a function and the one after `class` a type.
    let mut naming = Kind::Plain;
    while i < b.len() {
        let c = b[i];
        match c {
            b' ' | b'\t' => {
                i += 1;
                continue;
            }
            b'#' => {
                out.put(i, b.len(), Kind::Comment);
                return State::default();
            }
            b'"' | b'\'' => match quoted(b, i, i, 0, out) {
                Ok(end) => i = end,
                Err(open) => return open,
            },
            b'0'..=b'9' => {
                let end = number(b, i);
                out.put(i, end, Kind::Number);
                i = end;
            }
            b'.' if b.get(i + 1).is_some_and(|d| d.is_ascii_digit()) => {
                let end = number(b, i);
                out.put(i, end, Kind::Number);
                i = end;
            }
            b'@' if first => {
                // A decorator: the sign and the dotted name after it.
                let mut end = word_end(b, i + 1);
                while b.get(end) == Some(&b'.') && b.get(end + 1).is_some_and(|&c| is_word_start(c))
                {
                    end = word_end(b, end + 1);
                }
                out.put(i, end, Kind::Meta);
                i = end;
            }
            _ if is_word_start(c) => {
                let end = word_end(b, i);
                let word = &line[i..end];
                let follows = b.get(end).copied();
                if matches!(follows, Some(b'"' | b'\''))
                    && let Some(flags) = prefix(word)
                {
                    match quoted(b, i, end, flags, out) {
                        Ok(close) => i = close,
                        Err(open) => return open,
                    }
                } else {
                    let kind = if naming != Kind::Plain {
                        naming
                    } else if !out.wanted() {
                        Kind::Plain
                    } else if first && is_soft_keyword(b, word, end) {
                        Kind::Keyword
                    } else {
                        kind_of(word, follows)
                    };
                    naming = match word {
                        "def" => Kind::Function,
                        "class" => Kind::Type,
                        _ => Kind::Plain,
                    };
                    out.put(i, end, kind);
                    i = end;
                    first = false;
                    continue;
                }
            }
            _ => i += 1,
        }
        first = false;
        naming = Kind::Plain;
    }
    State::default()
}

/// `match`, `case` and `type` are keywords only where they begin a
/// statement of their kind; anywhere else they are names. `end` is where
/// the word ends, and it is the first on its line.
fn is_soft_keyword(b: &[u8], word: &str, end: usize) -> bool {
    let then = skip_blanks(b, end);
    match word {
        // `match x:` and `case 1:`, but not `match = 1` or `match(x)`.
        "match" | "case" => {
            let last = b.iter().rposition(|&c| c != b' ' && c != b'\t');
            then > end && last.is_some_and(|last| b[last] == b':' && last >= then)
        }
        // `type Name = ...`
        "type" => then > end && b.get(then).is_some_and(|&c| is_word_start(c)),
        _ => false,
    }
}

/// The kind of a name; `follows` is the byte right after it.
fn kind_of(word: &str, follows: Option<u8>) -> Kind {
    match word {
        "and" | "as" | "assert" | "async" | "await" | "break" | "class" | "continue" | "def"
        | "del" | "elif" | "else" | "except" | "finally" | "for" | "from" | "global" | "if"
        | "import" | "in" | "is" | "lambda" | "nonlocal" | "not" | "or" | "pass" | "raise"
        | "return" | "try" | "while" | "with" | "yield" => Kind::Keyword,
        "True" | "False" | "None" | "NotImplemented" | "Ellipsis" | "__debug__" => Kind::Constant,
        "int" | "float" | "complex" | "str" | "bytes" | "bytearray" | "bool" | "list" | "dict"
        | "set" | "frozenset" | "tuple" | "object" => Kind::Type,
        _ if is_all_caps(word) => Kind::Constant,
        _ if word.as_bytes()[0].is_ascii_uppercase() => Kind::Type,
        _ if follows == Some(b'(') => Kind::Function,
        _ => Kind::Plain,
    }
}

/// The flags of a string that starts with the letters `word`, if they
/// are letters a string can start with: `r`, `b`, `f`, `u`, `t` and their
/// pairs with `r`, in either case.
fn prefix(word: &str) -> Option<u8> {
    let w = word.as_bytes();
    let letter = |c: u8| matches!(c.to_ascii_lowercase(), b'b' | b'f' | b'u' | b't');
    let raw = |c: u8| c.eq_ignore_ascii_case(&b'r');
    match *w {
        [a] if letter(a) => Some(0),
        [a] if raw(a) => Some(RAW),
        [a, c] if (raw(a) && letter(c)) || (letter(a) && raw(c)) => Some(RAW),
        _ => None,
    }
}

/// Reads a string from its opening quote at `open`; `start` is where its
/// letters begin, if it has any. Returns where it ends, or the state of
/// a line that ends inside it.
fn quoted(b: &[u8], start: usize, open: usize, flags: u8, out: &mut Sink) -> Result<usize, State> {
    let quote = b[open];
    if b[open + 1..].starts_with(&[quote, quote]) {
        string(b, start, open + 3, quote, flags | TRIPLE, out)
    } else {
        string(b, start, open + 1, quote, flags, out)
    }
}

/// Reads a string closed by `quote` whose text goes on at `from`; `start`
/// is where the part of it on this line begins.
fn string(
    b: &[u8],
    start: usize,
    from: usize,
    quote: u8,
    flags: u8,
    out: &mut Sink,
) -> Result<usize, State> {
    let goes_on = State {
        mode: STRING,
        n: quote,
        extra: flags,
        ..State::default()
    };
    let triple = flags & TRIPLE != 0;
    let mut run = start;
    let mut i = from;
    while i < b.len() {
        let c = b[i];
        if c == b'\\' {
            if i + 1 == b.len() {
                // The line break is escaped: the string goes on.
                out.put(run, b.len(), Kind::String);
                return Err(goes_on);
            }
            let end = escape_end(b, i);
            // In a raw string a backslash still keeps a quote from
            // closing it, but is no escape.
            if flags & RAW == 0 && end > i + 1 {
                out.put(run, i, Kind::String);
                out.put(i, end, Kind::Escape);
                run = end;
                i = end;
            } else {
                i += 1 + super::char_len(b[i + 1]);
            }
        } else if c == quote && (!triple || b[i + 1..].starts_with(&[quote, quote])) {
            let end = if triple { i + 3 } else { i + 1 };
            out.put(run, end, Kind::String);
            return Ok(end);
        } else {
            i += 1;
        }
    }
    out.put(run, b.len(), Kind::String);
    // A string in single quotes ends with its line, closed or not.
    if triple { Err(goes_on) } else { Ok(b.len()) }
}

/// Where the escape that the backslash at `i` begins ends; `i + 1` when
/// it is not one Python knows. There is a byte after the backslash.
fn escape_end(b: &[u8], i: usize) -> usize {
    match b[i + 1] {
        b'\\' | b'\'' | b'"' | b'a' | b'b' | b'f' | b'n' | b'r' | b't' | b'v' => i + 2,
        b'x' => i + 2 + hex_run(b, i + 2, 2),
        b'u' => i + 2 + hex_run(b, i + 2, 4),
        b'U' => i + 2 + hex_run(b, i + 2, 8),
        b'N' if b.get(i + 2) == Some(&b'{') => {
            find(b, i + 3, b"}").map_or(i + 2, |close| close + 1)
        }
        b'0'..=b'7' => {
            let digits = b[i + 1..]
                .iter()
                .take(3)
                .take_while(|c| (b'0'..=b'7').contains(c))
                .count();
            i + 1 + digits
        }
        _ => i + 1,
    }
}

/// Where the number that starts at `i` ends.
fn number(b: &[u8], i: usize) -> usize {
    let digits = |mut j: usize| {
        while j < b.len() && (b[j].is_ascii_digit() || b[j] == b'_') {
            j += 1;
        }
        j
    };
    if b[i] == b'0' && matches!(b.get(i + 1), Some(b'x' | b'X' | b'o' | b'O' | b'b' | b'B')) {
        let mut j = i + 2;
        while j < b.len() && (b[j].is_ascii_hexdigit() || b[j] == b'_') {
            j += 1;
        }
        return j;
    }
    let mut j = digits(i);
    if b.get(j) == Some(&b'.') {
        j = digits(j + 1);
    }
    if matches!(b.get(j), Some(b'e' | b'E')) {
        let sign = usize::from(matches!(b.get(j + 1), Some(b'+' | b'-')));
        if b.get(j + 1 + sign).is_some_and(|c| c.is_ascii_digit()) {
            j = digits(j + 1 + sign);
        }
    }
    if matches!(b.get(j), Some(b'j' | b'J')) {
        j += 1;
    }
    j
}

#[cfg(test)]
mod tests {
    use crate::syntax::Lang;
    use crate::syntax::tests::check;

    #[test]
    fn keywords_names_and_numbers() {
        check(
            Lang::Python,
            &[
                "def area(self, w: int = 0x1F, h=1_000.5e-3) -> float:",
                "kkk ffff          ttt   nnnn    nnnnnnnnnn     ttttt",
                "class Shape(Base):  # a comment 'not a string'",
                "kkkkk ttttt tttt    cccccccccccccccccccccccccc",
                "    if x is None and not ok: return MAX_SIZE + len(items) + 2j + .5",
                "    kk   kk vvvv kkk kkk     kkkkkk vvvvvvvv   fff          nn   nn",
                "for i in range(10): total += values[i].real",
                "kkk   kk fffff nn",
                "from os import path as p; x = True",
                "kkkk    kkkkkk      kk        vvvv",
            ],
        );
    }

    #[test]
    fn decorators_and_soft_keywords() {
        check(
            Lang::Python,
            &[
                "@functools.wraps(fn)",
                "mmmmmmmmmmmmmmmm",
                "    @property",
                "    mmmmmmmmm",
                "x = a @ b",
                "",
                "match command:",
                "kkkkk",
                "    case [x, y]:",
                "    kkkk",
                "match = re.match(pattern, s)",
                "           fffff",
                "type Point = tuple[int, int]",
                "kkkk ttttt   ttttt ttt  ttt",
                "type(x)",
                "ffff",
            ],
        );
    }

    #[test]
    fn strings_with_their_letters_and_escapes() {
        check(
            Lang::Python,
            &[
                r#"a = 'it\'s' + "q\n\x41\u00e9\N{DASH}\101\d" + b'\0' + f"{x}" + u''"#,
                r#"    ssseess   sseeeeeeeeeeeeeeeeeeeeeeeesss   ssees   ssssss   sss"#,
                r#"p = r'\d+\'' + Rb"\n" + rb'x' + bR'y' + x'no'"#,
                r#"    ssssssss   ssssss   sssss   sssss    ssss"#,
                r#"s = 'not closed"#,
                r#"    sssssssssss"#,
                r#"t = 1"#,
                r#"    n"#,
            ],
        );
    }

    #[test]
    fn a_string_in_triple_quotes_goes_on_over_lines() {
        check(
            Lang::Python,
            &[
                r#"def f():"#,
                r#"kkk f"#,
                r#"    """Docs with a " and '' in them"#,
                r#"    sssssssssssssssssssssssssssssss"#,
                r#"    # not a comment, and \n is an escape"#,
                r#"ssssssssssssssssssssssssseesssssssssssss"#,
                r#"    "" still \""" going"#,
                r#"ssssssssssssseessssssss"#,
                r#"    """ + x  # done"#,
                r#"sssssss      cccccc"#,
                r#"    y = '''a''' + r'''raw \n"#,
                r#"        sssssss   ssssssssss"#,
                r#"    \''' still raw"#,
                r#"ssssssssssssssssss"#,
                r#"    ''' + 1"#,
                r#"sssssss   n"#,
            ],
        );
    }

    #[test]
    fn a_backslash_carries_a_string_to_the_next_line() {
        check(
            Lang::Python,
            &[
                r#"s = 'one \"#,
                r#"    ssssss"#,
                r#"two' + 1"#,
                r#"ssss   n"#,
            ],
        );
    }
}
