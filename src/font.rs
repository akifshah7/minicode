//! The built-in fixed-width font: every printable character of ASCII and of
//! Latin-1 drawn by hand as an 8x16 bitmap in `glyphs.txt`, which is compiled
//! into the program.

pub const CELL_W: i32 = 8;
pub const CELL_H: i32 = 16;

/// One glyph: sixteen rows, the leftmost pixel in the top bit of each byte.
pub type Glyph = [u8; CELL_H as usize];

pub struct Font {
    /// The glyphs by the number of their character, which for these is
    /// its byte in Latin-1.
    latin: [Glyph; 256],
    missing: Glyph,
    /// How many pixels each glyph has in its upper and in its lower half,
    /// for drawing text much smaller than this (see `minimap.rs`); the
    /// last pair is that of `missing`.
    halves: [(u8, u8); 257],
}

/// A space that lines are not broken at, drawn as a space, and a hyphen for
/// where a word may be broken, drawn as a hyphen: the two characters of
/// Latin-1 that have no drawing of their own.
const NO_BREAK_SPACE: usize = 0xA0;
const SOFT_HYPHEN: usize = 0xAD;

/// Whether the font has a drawing for the character with this number.
fn drawn(code: usize) -> bool {
    (33..127).contains(&code) || (code > NO_BREAK_SPACE && code <= 0xFF && code != SOFT_HYPHEN)
}

/// Row where a glyph's drawing starts when its header gives no row:
/// the top of capitals and digits.
const DEFAULT_TOP: usize = 2;

impl Font {
    pub fn builtin() -> Font {
        Font::parse(include_str!("glyphs.txt")).expect("built-in font is well formed")
    }

    /// Reads the drawing format: `=X` (optionally `=X row`) starts the glyph
    /// for character X, and each following line of eight `#`/`.` is one pixel
    /// row. Rows not drawn are blank.
    pub fn parse(art: &str) -> Result<Font, String> {
        let mut latin = [[0u8; CELL_H as usize]; 256];
        let mut defined = [false; 256];
        let mut current: Option<(usize, usize)> = None;
        for (n, line) in art.lines().enumerate() {
            let n = n + 1;
            if line.is_empty() {
                continue;
            }
            if let Some(rest) = line.strip_prefix('=') {
                let mut chars = rest.chars();
                let ch = chars
                    .next()
                    .ok_or(format!("line {n}: no character after '='"))?;
                let code = ch as usize;
                if !drawn(code) {
                    return Err(format!(
                        "line {n}: {ch:?} is not a printable character of ASCII or Latin-1"
                    ));
                }
                if defined[code] {
                    return Err(format!("line {n}: {ch:?} is drawn twice"));
                }
                let top = match chars.as_str().trim() {
                    "" => DEFAULT_TOP,
                    t => t
                        .parse()
                        .map_err(|_| format!("line {n}: bad start row {t:?}"))?,
                };
                defined[code] = true;
                current = Some((code, top));
                continue;
            }
            let (code, row) = current
                .as_mut()
                .ok_or(format!("line {n}: pixels before any '=' header"))?;
            if line.len() != CELL_W as usize {
                return Err(format!("line {n}: a row must be {CELL_W} characters wide"));
            }
            if *row >= CELL_H as usize {
                return Err(format!("line {n}: glyph is taller than {CELL_H} rows"));
            }
            let mut bits = 0u8;
            for (i, c) in line.bytes().enumerate() {
                match c {
                    b'#' => bits |= 0x80 >> i,
                    b'.' => {}
                    _ => return Err(format!("line {n}: rows use only '#' and '.'")),
                }
            }
            latin[*code][*row] = bits;
            *row += 1;
        }
        if let Some(code) = (0..256).find(|&c| drawn(c) && !defined[c]) {
            return Err(format!("no drawing for {:?}", code as u8 as char));
        }
        latin[SOFT_HYPHEN] = latin[b'-' as usize];

        // Characters the font cannot draw show as a hollow box.
        let mut missing = [0u8; CELL_H as usize];
        for (row, bits) in missing.iter_mut().enumerate().take(12).skip(3) {
            *bits = if row == 3 || row == 11 {
                0b0111_1100
            } else {
                0b0100_0100
            };
        }
        let mut halves = [(0, 0); 257];
        for (pair, glyph) in halves.iter_mut().zip(latin.iter().chain([&missing])) {
            let count = |rows: &[u8]| rows.iter().map(|row| row.count_ones() as u8).sum();
            let (upper, lower) = glyph.split_at(CELL_H as usize / 2);
            *pair = (count(upper), count(lower));
        }
        Ok(Font {
            latin,
            missing,
            halves,
        })
    }

    pub fn glyph(&self, ch: char) -> &Glyph {
        match ch as u32 {
            32..=126 | 0xA0..=0xFF => &self.latin[ch as usize],
            _ => &self.missing,
        }
    }

    /// The number of pixels in the upper and in the lower eight rows of
    /// the glyph of `ch`: each between 0 and 64.
    pub fn halves(&self, ch: char) -> (u8, u8) {
        match ch as u32 {
            32..=126 | 0xA0..=0xFF => self.halves[ch as usize],
            _ => self.halves[256],
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The characters that have a drawing: ASCII from `!` and Latin-1
    /// from the inverted exclamation mark.
    fn printable() -> impl Iterator<Item = char> {
        (33u8..127).chain(0xA1..=0xFF).map(char::from)
    }

    #[test]
    fn builtin_font_draws_every_printable_character_of_ascii_and_latin1() {
        let font = Font::parse(include_str!("glyphs.txt")).unwrap();
        for ch in printable() {
            let glyph = font.glyph(ch);
            assert!(glyph.iter().any(|&row| row != 0), "{ch:?} is blank");
            assert_ne!(glyph, &font.missing, "{ch:?} is the box");
        }
        assert!(font.glyph(' ').iter().all(|&row| row == 0));
        // The space that no line is broken at is a space, and the hyphen
        // for where a word may be broken a hyphen.
        assert_eq!(font.glyph('\u{A0}'), font.glyph(' '));
        assert_eq!(font.glyph('\u{AD}'), font.glyph('-'));
        // No two characters are drawn alike, but for that hyphen.
        let all: Vec<char> = printable().filter(|&ch| ch != '\u{AD}').collect();
        for (i, a) in all.iter().enumerate() {
            for b in &all[i + 1..] {
                assert_ne!(font.glyph(*a), font.glyph(*b), "{a:?} and {b:?}");
            }
        }
    }

    #[test]
    fn accented_letters_are_their_letter_with_a_mark_above_or_below() {
        let font = Font::builtin();
        // Small letters keep every row of the letter; the mark is above
        // row 5, where they start, or below row 11, where they end.
        for (plain, marked) in [
            ('a', "àáâãäå"),
            ('e', "èéêë"),
            ('o', "òóôõö"),
            ('u', "ùúûü"),
            ('n', "ñ"),
            ('y', "ýÿ"),
            ('c', "ç"),
            ('C', "Ç"),
        ] {
            let (first, last) = if plain == 'C' { (2, 11) } else { (5, 11) };
            for ch in marked.chars() {
                let (glyph, base) = (font.glyph(ch), font.glyph(plain));
                assert_eq!(glyph[first..=last], base[first..=last], "{ch:?}");
                assert!(
                    glyph[..first]
                        .iter()
                        .chain(&glyph[last + 1..])
                        .any(|&r| r != 0)
                );
            }
        }
        // Capitals make room: the mark in the two rows at the top, a row
        // free, and the letter a row shorter down to the same line.
        for ch in "ÀÁÂÃÄÈÉÊËÌÍÎÏÑÒÓÔÕÖÙÚÛÜÝ".chars() {
            let glyph = font.glyph(ch);
            assert!(glyph[0] != 0 && glyph[1] != 0 && glyph[2] == 0, "{ch:?}");
            assert!(glyph[3] != 0 && glyph[11] != 0, "{ch:?}");
            assert!(glyph[12..].iter().all(|&row| row == 0), "{ch:?}");
        }
    }

    #[test]
    fn glyphs_leave_a_gap_between_neighbours() {
        // Only the underscore may touch the next cell, so that runs of them join up.
        let font = Font::builtin();
        for ch in printable() {
            let touches_edge = font.glyph(ch).iter().any(|&row| row & 1 != 0);
            assert_eq!(touches_edge, ch == '_', "{ch:?}");
        }
    }

    #[test]
    fn rows_are_read_left_to_right_from_the_given_start_row() {
        let mut art = String::from(include_str!("glyphs.txt"));
        art = art.replacen("=- 7\n#######.", "=- 9\n#.....##", 1);
        let font = Font::parse(&art).unwrap();
        let minus = font.glyph('-');
        assert_eq!(minus[9], 0b1000_0011);
        assert_eq!(minus.iter().filter(|&&r| r != 0).count(), 1);
    }

    #[test]
    fn malformed_drawings_are_rejected() {
        assert!(Font::parse("=A\n###\n").is_err());
        assert!(Font::parse("........\n").is_err());
        // Only what is printable in ASCII and Latin-1 can be drawn.
        for header in ["=\u{20AC}", "=\u{A0}", "=\u{AD} 7", "=\u{85}", "= "] {
            let why = Font::parse(&format!("{header}\n........\n")).err().unwrap();
            assert!(why.contains("not a printable character"), "{why}");
        }
        assert!(
            Font::parse("=A\n........\n")
                .err()
                .unwrap()
                .contains("no drawing")
        );
    }

    #[test]
    fn the_halves_of_a_glyph_are_counted() {
        let font = Font::builtin();
        for ch in (32u8..127).chain(0xA0..=0xFF).map(char::from).chain(['→']) {
            let glyph = font.glyph(ch);
            let count = |rows: &[u8]| rows.iter().map(|r| r.count_ones() as u8).sum::<u8>();
            assert_eq!(
                font.halves(ch),
                (count(&glyph[..8]), count(&glyph[8..])),
                "{ch:?}"
            );
        }
        assert_eq!(font.halves(' '), (0, 0));
        // An underscore is all in the lower half, a quote in the upper.
        let (upper, lower) = font.halves('_');
        assert!(upper == 0 && lower > 0);
        let (upper, lower) = font.halves('"');
        assert!(upper > 0 && lower == 0);
    }

    #[test]
    fn unknown_characters_get_the_box() {
        let font = Font::builtin();
        // Outside ASCII and Latin-1, and the control characters in them.
        for ch in ['→', '€', 'Ā', '\u{1}', '\u{7F}', '\u{80}', '\u{9F}'] {
            assert_eq!(font.glyph(ch), &font.missing, "{ch:?}");
        }
        assert_ne!(font.glyph('é'), &font.missing);
        assert_ne!(font.glyph('é'), font.glyph('e'));
    }
}
