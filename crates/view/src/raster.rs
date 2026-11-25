//! Software raster primitives. Pixel-centre sampling, no anti-aliasing: crisp
//! pixel art and identical output on every platform.

use crate::art::Sprite;
use crate::palette::mix;
use crate::{P, Rgba};
use golf_sim::V3;

#[derive(Default)]
pub struct Canvas {
    pub w: usize,
    pub h: usize,
    /// RGBA8, row-major, top-left origin.
    pub px: Vec<u8>,
}

impl Canvas {
    pub fn new(w: usize, h: usize, clear: Rgba) -> Canvas {
        let mut c = Canvas { w, h, px: vec![0; w * h * 4] };
        c.clear(clear);
        c
    }

    pub fn clear(&mut self, c: Rgba) {
        for p in self.px.as_chunks_mut::<4>().0 {
            *p = [c.0, c.1, c.2, c.3];
        }
    }

    fn idx(&self, x: i32, y: i32) -> Option<usize> {
        (x >= 0 && y >= 0 && (x as usize) < self.w && (y as usize) < self.h).then(|| (y as usize * self.w + x as usize) * 4)
    }

    pub fn get(&self, x: i32, y: i32) -> Option<Rgba> {
        self.idx(x, y).map(|i| Rgba(self.px[i], self.px[i + 1], self.px[i + 2], self.px[i + 3]))
    }

    pub fn set(&mut self, x: i32, y: i32, c: Rgba) {
        if let Some(i) = self.idx(x, y) {
            self.px[i..i + 4].copy_from_slice(&[c.0, c.1, c.2, c.3]);
        }
    }

    /// Mix toward `c` by `t` (0..1).
    pub fn blend(&mut self, x: i32, y: i32, c: Rgba, t: f32) {
        if let Some(dst) = self.get(x, y) {
            if dst.3 == 255 {
                self.set(x, y, mix(dst, c, t));
            } else {
                // Source-over into the straight-alpha UI canvas. The host and
                // driver blend it over the opaque course when presenting it.
                let retained = f32::from(dst.3) / 255.0 * (1.0 - t);
                let alpha = t + retained;
                if alpha > 0.0 {
                    let rgb = mix(dst, c, t / alpha);
                    self.set(x, y, Rgba(rgb.0, rgb.1, rgb.2, (alpha * 255.0).round() as u8));
                }
            }
        }
    }

    pub fn rect(&mut self, x: i32, y: i32, w: i32, h: i32, c: Rgba) {
        for yy in y..y + h {
            for xx in x..x + w {
                self.set(xx, yy, c);
            }
        }
    }

    pub fn rect_blend(&mut self, x: i32, y: i32, w: i32, h: i32, c: Rgba, t: f32) {
        for yy in y..y + h {
            for xx in x..x + w {
                self.blend(xx, yy, c, t);
            }
        }
    }

    pub fn line(&mut self, a: P, b: P, c: Rgba) {
        let steps = (b.0 - a.0).abs().max((b.1 - a.1).abs()).ceil().max(1.0) as i32;
        for s in 0..=steps {
            let t = s as f32 / steps as f32;
            self.set((a.0 + (b.0 - a.0) * t).floor() as i32, (a.1 + (b.1 - a.1) * t).floor() as i32, c);
        }
    }

    /// Filled ellipse; `t` < 1 blends.
    pub fn ellipse(&mut self, c: P, rx: f32, ry: f32, col: Rgba, t: f32) {
        for y in (c.1 - ry).floor() as i32..=(c.1 + ry).ceil() as i32 {
            for x in (c.0 - rx).floor() as i32..=(c.0 + rx).ceil() as i32 {
                let dx = (x as f32 + 0.5 - c.0) / rx;
                let dy = (y as f32 + 0.5 - c.1) / ry;
                if dx * dx + dy * dy <= 1.0 {
                    self.blend(x, y, col, t);
                }
            }
        }
    }

    /// 1px ellipse outline.
    pub fn ellipse_ring(&mut self, c: P, rx: f32, ry: f32, col: Rgba, t: f32) {
        let inside = |x: i32, y: i32| {
            let dx = (x as f32 + 0.5 - c.0) / rx;
            let dy = (y as f32 + 0.5 - c.1) / ry;
            dx * dx + dy * dy <= 1.0
        };
        for y in (c.1 - ry).floor() as i32 - 1..=(c.1 + ry).ceil() as i32 + 1 {
            for x in (c.0 - rx).floor() as i32 - 1..=(c.0 + rx).ceil() as i32 + 1 {
                if inside(x, y) && !(inside(x - 1, y) && inside(x + 1, y) && inside(x, y - 1) && inside(x, y + 1)) {
                    self.blend(x, y, col, t);
                }
            }
        }
    }

    /// Fill a screen triangle whose vertices carry world positions; `shade` gets
    /// the pixel and the interpolated world point (exact: the projection is affine).
    pub fn fill_world_tri(&mut self, s: [P; 3], w: [V3; 3], shade: &mut impl FnMut(i32, i32, V3) -> Option<Rgba>) {
        for_world_tri_pixel(s, w, self.w as i32, 0..self.h as i32, |x, y, p| {
            if let Some(col) = shade(x, y, p) {
                self.set(x, y, col);
            }
        });
    }

    /// Draw a sprite with its anchor at (x, y). `flip` mirrors around the anchor.
    pub fn blit(&mut self, s: &Sprite, x: i32, y: i32, flip: bool) {
        for sy in 0..s.h {
            for sx in 0..s.w {
                if let Some(c) = s.px[sy * s.w + sx] {
                    let dx = if flip { s.ax - sx as i32 } else { sx as i32 - s.ax };
                    self.set(x + dx, y + sy as i32 - s.ay, c);
                }
            }
        }
    }

    /// Nearest-neighbour upscale (for screenshots).
    pub fn upscaled(&self, k: usize) -> Canvas {
        let k = k.max(1);
        let (w, h) = (self.w * k, self.h * k);
        let mut px = vec![0; w * h * 4];
        for y in 0..h {
            for x in 0..w {
                let s = ((y / k) * self.w + x / k) * 4;
                let d = (y * w + x) * 4;
                px[d..d + 4].copy_from_slice(&self.px[s..s + 4]);
            }
        }
        Canvas { w, h, px }
    }
}

/// Visit pixels in a triangle using full-canvas coordinates, clipped to a row band.
pub(crate) fn for_world_tri_pixel(
    s: [P; 3],
    w: [V3; 3],
    width: i32,
    rows: std::ops::Range<i32>,
    mut visit: impl FnMut(i32, i32, V3),
) {
    let edge = |p: P, q: P, r: P| (q.0 - p.0) * (r.1 - p.1) - (q.1 - p.1) * (r.0 - p.0);
    let [a, b, c] = s;
    let area = edge(a, b, c);
    if area.abs() < 1e-6 {
        return;
    }
    let orientation = area.signum();
    let inside = |d: f32| d * orientation >= 0.0;
    let x0 = (a.0.min(b.0).min(c.0).floor() as i32).max(0);
    let x1 = (a.0.max(b.0).max(c.0).ceil() as i32).min(width - 1);
    let y0 = (a.1.min(b.1).min(c.1).floor() as i32).max(rows.start);
    let y1 = (a.1.max(b.1).max(c.1).ceil() as i32).min(rows.end - 1);
    for y in y0..=y1 {
        for x in x0..=x1 {
            let p = (x as f32 + 0.5, y as f32 + 0.5);
            let (d0, d1, d2) = (edge(b, c, p), edge(c, a, p), edge(a, b, p));
            if inside(d0) && inside(d1) && inside(d2) {
                let wp = w[0] * (d0 / area) + w[1] * (d1 / area) + w[2] * (d2 / area);
                visit(x, y, wp);
            }
        }
    }
}
