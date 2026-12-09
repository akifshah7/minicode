//! The built-in fixed-width font: every printable ASCII character drawn by
//! hand as an 8x16 bitmap in `glyphs.txt`, which is compiled into the program.

pub const CELL_W: i32 = 8;
pub const CELL_H: i32 = 16;

/// One glyph: sixteen rows, the leftmost pixel in the top bit of each byte.
pub type Glyph = [u8; CELL_H as usize];

pub struct Font {
    ascii: [Glyph; 128],
    missing: Glyph,
    /// How many pixels each glyph has in its upper and in its lower half,
    /// for drawing text much smaller than this (see `minimap.rs`); the
    /// last pair is that of `missing`.
    halves: [(u8, u8); 129],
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
        let mut ascii = [[0u8; CELL_H as usize]; 128];
        let mut defined = [false; 128];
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
                if !(33..127).contains(&code) {
                    return Err(format!(
                        "line {n}: {ch:?} is not a printable ASCII character"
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
            ascii[*code][*row] = bits;
            *row += 1;
        }
        if let Some(code) = (33..127).find(|&c| !defined[c]) {
            return Err(format!("no drawing for {:?}", code as u8 as char));
        }

        // Characters the font cannot draw show as a hollow box.
        let mut missing = [0u8; CELL_H as usize];
        for (row, bits) in missing.iter_mut().enumerate().take(12).skip(3) {
            *bits = if row == 3 || row == 11 {
                0b0111_1100
            } else {
                0b0100_0100
            };
        }
        let mut halves = [(0, 0); 129];
        for (pair, glyph) in halves.iter_mut().zip(ascii.iter().chain([&missing])) {
            let count = |rows: &[u8]| rows.iter().map(|row| row.count_ones() as u8).sum();
            let (upper, lower) = glyph.split_at(CELL_H as usize / 2);
            *pair = (count(upper), count(lower));
        }
        Ok(Font {
            ascii,
            missing,
            halves,
        })
    }

    pub fn glyph(&self, ch: char) -> &Glyph {
        match ch as u32 {
            32..=126 => &self.ascii[ch as usize],
            _ => &self.missing,
        }
    }

    /// The number of pixels in the upper and in the lower eight rows of
    /// the glyph of `ch`: each between 0 and 64.
    pub fn halves(&self, ch: char) -> (u8, u8) {
        match ch as u32 {
            32..=126 => self.halves[ch as usize],
            _ => self.halves[128],
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builtin_font_draws_every_printable_ascii_character() {
        let font = Font::parse(include_str!("glyphs.txt")).unwrap();
        for code in 33u8..127 {
            let glyph = font.glyph(code as char);
            assert!(
                glyph.iter().any(|&row| row != 0),
                "{:?} is blank",
                code as char
            );
        }
        assert!(font.glyph(' ').iter().all(|&row| row == 0));
    }

    #[test]
    fn glyphs_leave_a_gap_between_neighbours() {
        // Only the underscore may touch the next cell, so that runs of them join up.
        let font = Font::builtin();
        for code in 33u8..127 {
            let touches_edge = font.glyph(code as char).iter().any(|&row| row & 1 != 0);
            assert_eq!(touches_edge, code == b'_', "{:?}", code as char);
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
        for ch in (32u8..127).map(char::from).chain(['é']) {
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
        assert_eq!(font.glyph('é'), font.glyph('\u{1}'));
        assert_ne!(font.glyph('é'), font.glyph('e'));
    }
}
