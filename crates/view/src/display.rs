//! Physical placement shared by the game host and headless screenshots.

use crate::{Canvas, Rgba, native_size, native_size_at, scale_range};

/// A native-pixel layer placed on a physical-pixel display.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Layer {
    pub w: usize,
    pub h: usize,
    pub scale: u32,
    pub x: i32,
    pub y: i32,
}

impl Layer {
    fn centred(w: usize, h: usize, (nw, nh, scale): (usize, usize, u32)) -> Self {
        let offset = |physical, native| {
            (physical as i64 - native as i64 * i64::from(scale)).div_euclid(2) as i32
        };
        Self { w: nw, h: nh, scale, x: offset(w, nw), y: offset(h, nh) }
    }

    pub fn native(&self, x: f32, y: f32) -> (f32, f32) {
        ((x - self.x as f32) / self.scale as f32, (y - self.y as f32) / self.scale as f32)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Display {
    pub w: usize,
    pub h: usize,
    pub world: Layer,
    pub ui: Layer,
}

impl Display {
    pub fn new(w: usize, h: usize, zoom: i32) -> Self {
        let (pw, ph) = (w as f32, h as f32);
        let ui_size = native_size(pw, ph);
        let (lo, hi) = scale_range(pw, ph);
        let scale = (ui_size.2 as i32).saturating_add(zoom).clamp(lo as i32, hi as i32);
        Self {
            w,
            h,
            world: Layer::centred(w, h, native_size_at(pw, ph, scale as u32)),
            ui: Layer::centred(w, h, ui_size),
        }
    }

    /// Native-sized output for existing driver screenshots and crops.
    pub fn native(w: usize, h: usize) -> Self {
        let layer = Layer::centred(w, h, (w, h, 1));
        Self { w, h, world: layer, ui: layer }
    }

    pub fn composite(&self, world: &Canvas, ui: &Canvas) -> Canvas {
        let mut out = Canvas::new(self.w, self.h, Rgba(0, 0, 0, 255));
        for (layer, canvas) in [(self.world, world), (self.ui, ui)] {
            debug_assert_eq!((layer.w, layer.h), (canvas.w, canvas.h));
            let scale = layer.scale as usize;
            for (y, row) in out.px.chunks_exact_mut(self.w * 4).enumerate() {
                let sy = (y as i32 - layer.y) as usize / scale;
                let source = &canvas.px[sy * canvas.w * 4..][..canvas.w * 4];
                for (x, dst) in row.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                    let sx = (x as i32 - layer.x) as usize / scale;
                    let src = &source[sx * 4..][..4];
                    match src[3] {
                        0 => {}
                        255 => dst.copy_from_slice(src),
                        alpha => {
                            let a = u32::from(alpha);
                            for i in 0..3 {
                                dst[i] = ((u32::from(src[i]) * a + u32::from(dst[i]) * (255 - a) + 127) / 255) as u8;
                            }
                        }
                    }
                }
            }
        }
        out
    }
}
