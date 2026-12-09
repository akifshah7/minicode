//! The picture of the window: a block of pixels and the few drawing
//! operations the editor needs. Everything is drawn here first and then
//! copied to the screen, which also makes a screenshot a plain copy.

use crate::font::{CELL_H, CELL_W, Glyph};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

impl Rect {
    /// A negative width or height gives an empty rectangle.
    pub fn new(x: i32, y: i32, w: i32, h: i32) -> Rect {
        Rect {
            x,
            y,
            w: w.max(0),
            h: h.max(0),
        }
    }

    pub fn right(&self) -> i32 {
        self.x + self.w
    }

    pub fn bottom(&self) -> i32 {
        self.y + self.h
    }

    pub fn contains(&self, x: i32, y: i32) -> bool {
        x >= self.x && x < self.right() && y >= self.y && y < self.bottom()
    }

    pub fn intersect(&self, other: Rect) -> Rect {
        let x = self.x.max(other.x);
        let y = self.y.max(other.y);
        Rect::new(
            x,
            y,
            self.right().min(other.right()) - x,
            self.bottom().min(other.bottom()) - y,
        )
    }
}

const OPAQUE: u32 = 0xFF00_0000;

/// The colour `under` with `ink` over it: as much of the colour of `ink`
/// as its top byte says, out of 255, and the rest of `under`.
pub fn stained(under: u32, ink: u32) -> u32 {
    let much = ink >> 24;
    let part = |shift: u32| {
        let (under, over) = ((under >> shift) & 0xFF, (ink >> shift) & 0xFF);
        ((under * (255 - much) + over * much + 127) / 255) << shift
    };
    part(16) | part(8) | part(0)
}

pub struct Canvas {
    pub w: i32,
    pub h: i32,
    /// Rows of `0xFFRRGGBB` pixels, top row first.
    pub px: Vec<u32>,
    clip: Rect,
}

impl Canvas {
    pub fn new(w: i32, h: i32) -> Canvas {
        let (w, h) = (w.max(1), h.max(1));
        Canvas {
            w,
            h,
            px: vec![OPAQUE; (w * h) as usize],
            clip: Rect::new(0, 0, w, h),
        }
    }

    pub fn resize(&mut self, w: i32, h: i32) {
        *self = Canvas::new(w, h);
    }

    /// Limits all drawing to `rect` until the next call.
    pub fn set_clip(&mut self, rect: Rect) {
        self.clip = rect.intersect(Rect::new(0, 0, self.w, self.h));
    }

    pub fn reset_clip(&mut self) {
        self.clip = Rect::new(0, 0, self.w, self.h);
    }

    pub fn fill(&mut self, rect: Rect, color: u32) {
        let r = rect.intersect(self.clip);
        if r.w == 0 || r.h == 0 {
            return;
        }
        let color = color | OPAQUE;
        for y in r.y..r.bottom() {
            let start = (y * self.w + r.x) as usize;
            self.px[start..start + r.w as usize].fill(color);
        }
    }

    /// Draws a glyph with its top-left corner at `x`,`y`, each font pixel
    /// `scale` screen pixels on a side.
    pub fn glyph(&mut self, glyph: &Glyph, x: i32, y: i32, scale: i32, color: u32) {
        let clip = self.clip;
        let (w, h) = (CELL_W * scale, CELL_H * scale);
        if x >= clip.right() || y >= clip.bottom() || x + w <= clip.x || y + h <= clip.y {
            return;
        }
        let inside = x >= clip.x && y >= clip.y && x + w <= clip.right() && y + h <= clip.bottom();
        if scale == 1 && inside {
            let color = color | OPAQUE;
            for (row, &bits) in glyph.iter().enumerate() {
                if bits == 0 {
                    continue;
                }
                let start = ((y + row as i32) * self.w + x) as usize;
                let line = &mut self.px[start..start + CELL_W as usize];
                for (i, pixel) in line.iter_mut().enumerate() {
                    if bits & (0x80 >> i) != 0 {
                        *pixel = color;
                    }
                }
            }
            return;
        }
        for (row, &bits) in glyph.iter().enumerate() {
            let mut i = 0;
            while i < CELL_W {
                if bits & (0x80 >> i) == 0 {
                    i += 1;
                    continue;
                }
                let run_start = i;
                while i < CELL_W && bits & (0x80 >> i) != 0 {
                    i += 1;
                }
                self.fill(
                    Rect::new(
                        x + run_start * scale,
                        y + row as i32 * scale,
                        (i - run_start) * scale,
                        scale,
                    ),
                    color,
                );
            }
        }
    }

    /// Puts a picture into `rect`: `pixels` has rows as wide as `rect`,
    /// the top row first. Rows that `pixels` does not have stay as they
    /// are.
    pub fn copy(&mut self, rect: Rect, pixels: &[u32]) {
        let r = rect.intersect(self.clip);
        for y in r.y..r.bottom() {
            let from = ((y - rect.y) * rect.w + (r.x - rect.x)) as usize;
            let Some(row) = pixels.get(from..from + r.w as usize) else {
                break;
            };
            let start = (y * self.w + r.x) as usize;
            for (pixel, &new) in self.px[start..start + r.w as usize].iter_mut().zip(row) {
                *pixel = new | OPAQUE;
            }
        }
    }

    /// Lays a picture over what is in `rect`: `ink` has rows as `copy`
    /// takes them, and every pixel of it has in its top byte how much of
    /// its colour goes on, out of 255 (see `stained`).
    pub fn stain(&mut self, rect: Rect, ink: &[u32]) {
        let r = rect.intersect(self.clip);
        for y in r.y..r.bottom() {
            let from = ((y - rect.y) * rect.w + (r.x - rect.x)) as usize;
            let Some(row) = ink.get(from..from + r.w as usize) else {
                break;
            };
            let start = (y * self.w + r.x) as usize;
            for (pixel, &ink) in self.px[start..start + r.w as usize].iter_mut().zip(row) {
                if ink >> 24 != 0 {
                    *pixel = stained(*pixel, ink) | OPAQUE;
                }
            }
        }
    }

    #[cfg(test)]
    pub fn pixel(&self, x: i32, y: i32) -> u32 {
        self.px[(y * self.w + x) as usize] & 0xFF_FFFF
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::font::Font;

    fn count(canvas: &Canvas, color: u32) -> usize {
        canvas
            .px
            .iter()
            .filter(|&&p| p & 0xFF_FFFF == color)
            .count()
    }

    #[test]
    fn fill_is_clipped_to_the_canvas_and_the_clip() {
        let mut c = Canvas::new(10, 10);
        c.fill(Rect::new(-5, -5, 8, 8), 0x112233);
        assert_eq!(count(&c, 0x112233), 9);
        c.fill(Rect::new(8, 8, 100, 100), 0x445566);
        assert_eq!(count(&c, 0x445566), 4);
        c.set_clip(Rect::new(4, 4, 2, 2));
        c.fill(Rect::new(0, 0, 10, 10), 0x778899);
        assert_eq!(count(&c, 0x778899), 4);
        assert_eq!(c.pixel(4, 4), 0x778899);
        c.set_clip(Rect::new(20, 20, 5, 5));
        c.fill(Rect::new(0, 0, 100, 100), 0xABCDEF);
        assert_eq!(count(&c, 0xABCDEF), 0);
    }

    #[test]
    fn a_picture_is_laid_over_what_is_there_as_far_as_its_ink_goes() {
        let mut c = Canvas::new(6, 4);
        c.fill(Rect::new(0, 0, 6, 4), 0x000000);
        // Two rows of three: all of white, half of it, none of it; then
        // a colour, of which only the rows that are there are drawn.
        let ink = [
            0xFFFF_FFFF,
            0x80FF_FFFF,
            0x00FF_FFFF,
            0xFF10_2030,
            0x4000_FF00,
            0,
        ];
        c.stain(Rect::new(2, 1, 3, 3), &ink);
        assert_eq!(c.pixel(2, 1), 0xFFFFFF);
        assert_eq!(c.pixel(3, 1), 0x808080);
        assert_eq!(c.pixel(4, 1), 0x000000);
        assert_eq!(c.pixel(2, 2), 0x102030);
        assert_eq!(c.pixel(3, 2), 0x004000);
        assert_eq!(count(&c, 0x000000), 24 - 4);

        // Over a colour, and cut by the clip and by the edge of the canvas.
        let mut c = Canvas::new(6, 4);
        c.fill(Rect::new(0, 0, 6, 4), 0x0000FF);
        c.set_clip(Rect::new(3, 0, 3, 4));
        c.stain(Rect::new(2, 1, 3, 3), &ink);
        assert_eq!(c.pixel(2, 1), 0x0000FF);
        assert_eq!(c.pixel(3, 1), 0x8080FF);
        assert_eq!(c.pixel(3, 2), 0x0040BF);
        c.reset_clip();
        c.stain(Rect::new(4, 3, 3, 3), &ink);
        assert_eq!(c.pixel(4, 3), 0xFFFFFF);
        assert_eq!(c.pixel(5, 3), 0x8080FF);
        c.stain(Rect::new(-2, -1, 3, 3), &ink);
        assert_eq!(c.pixel(0, 0), 0x0000FF);
        c.stain(Rect::new(-1, -1, 3, 3), &ink);
        assert_eq!(c.pixel(0, 0), 0x0040BF);

        // Copied, a picture takes the place of what was there.
        let mut c = Canvas::new(6, 4);
        c.fill(Rect::new(0, 0, 6, 4), 0x0000FF);
        c.copy(Rect::new(4, 2, 3, 3), &ink);
        assert_eq!((c.pixel(4, 2), c.pixel(5, 2)), (0xFFFFFF, 0xFFFFFF));
        assert_eq!((c.pixel(4, 3), c.pixel(5, 3)), (0x102030, 0x00FF00));
        assert_eq!(count(&c, 0x0000FF), 24 - 4);
        c.set_clip(Rect::new(0, 0, 1, 1));
        c.copy(Rect::new(-2, 0, 3, 3), &ink);
        assert_eq!(c.pixel(0, 0), 0xFFFFFF);
        assert_eq!(count(&c, 0x0000FF), 24 - 5);
        assert!(c.px.iter().all(|&pixel| pixel >> 24 == 0xFF));
    }

    #[test]
    fn rect_basics() {
        let r = Rect::new(2, 3, 4, 5);
        assert!(r.contains(2, 3) && r.contains(5, 7));
        assert!(!r.contains(6, 3) && !r.contains(2, 8));
        assert_eq!(r.intersect(Rect::new(4, 0, 10, 5)), Rect::new(4, 3, 2, 2));
        assert_eq!(r.intersect(Rect::new(50, 50, 1, 1)).w, 0);
        assert_eq!(Rect::new(0, 0, -3, 4).w, 0);
    }

    #[test]
    fn glyphs_scale_and_clip() {
        let font = Font::builtin();
        let glyph = font.glyph('H');
        let dots: usize = glyph.iter().map(|r| r.count_ones() as usize).sum();

        let mut c = Canvas::new(40, 40);
        c.glyph(glyph, 3, 3, 1, 0x010203);
        assert_eq!(count(&c, 0x010203), dots);
        // The top-left pixel of H is at column 0 of row 2.
        assert_eq!(c.pixel(3, 5), 0x010203);

        let mut c = Canvas::new(40, 40);
        c.glyph(glyph, 3, 3, 2, 0x010203);
        assert_eq!(count(&c, 0x010203), dots * 4);

        // Half off the left edge: only the right half is drawn, and nothing panics.
        let mut whole = Canvas::new(40, 40);
        whole.glyph(glyph, 4, 0, 1, 0x010203);
        let mut cut = Canvas::new(40, 40);
        cut.glyph(glyph, -4, 0, 1, 0x010203);
        let right_half: usize = glyph.iter().map(|r| (r & 0x0F).count_ones() as usize).sum();
        assert_eq!(count(&cut, 0x010203), right_half);
        assert!(right_half < count(&whole, 0x010203));
        cut.glyph(glyph, 100, 100, 3, 0x010203);
        cut.glyph(glyph, 38, 38, 3, 0x010203);
    }
}
