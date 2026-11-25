//! Sprites. Two sources:
//! - hand-drawn: `content/art/sprites.txt`, one char per pixel (palette::sprite_color)
//! - procedural: trees, bushes, rocks: sphere-shaded blobs, dithered onto palette ramps
//!
//! Both end up as `Sprite`s with an anchor (the point that sits on the ground).

use crate::palette::{self, BARK, BLOSSOM, FOREST, GRASS, INK, ROCK};
use crate::Rgba;
use golf_sim::noise::hash01;
use golf_sim::rng::Rng;
use std::collections::HashMap;
use std::sync::OnceLock;

const SPRITES_TXT: &str = include_str!("../../../content/art/sprites.txt");

#[derive(Clone, Debug)]
pub struct Sprite {
    pub w: usize,
    pub h: usize,
    pub ax: i32,
    pub ay: i32,
    pub px: Vec<Option<Rgba>>,
}

impl Sprite {
    fn empty(w: usize, h: usize, ax: i32, ay: i32) -> Sprite {
        Sprite { w, h, ax, ay, px: vec![None; w * h] }
    }
    fn get(&self, x: i32, y: i32) -> Option<Rgba> {
        if x < 0 || y < 0 || x as usize >= self.w || y as usize >= self.h { None } else { self.px[y as usize * self.w + x as usize] }
    }
    /// Grow by 1px and draw an ink outline around opaque pixels (4-neighbour).
    fn outlined(&self) -> Sprite {
        let mut o = Sprite::empty(self.w + 2, self.h + 2, self.ax + 1, self.ay + 1);
        for y in 0..o.h as i32 {
            for x in 0..o.w as i32 {
                let me = self.get(x - 1, y - 1);
                o.px[y as usize * o.w + x as usize] = me.or_else(|| {
                    let n = [(0, 1), (0, -1), (1, 0), (-1, 0)].iter().any(|(dx, dy)| self.get(x - 1 + dx, y - 1 + dy).is_some());
                    n.then_some(INK)
                });
            }
        }
        o
    }
}

pub struct Art {
    sprites: HashMap<String, Sprite>,
}

impl Art {
    pub fn get() -> &'static Art {
        static ART: OnceLock<Art> = OnceLock::new();
        ART.get_or_init(|| Art::load().unwrap_or_else(|e| panic!("content/art/sprites.txt:\n{}", e.join("\n"))))
    }

    pub fn sprite(&self, name: &str) -> &Sprite {
        self.sprites.get(name).unwrap_or_else(|| panic!("no sprite named '{name}'"))
    }

    pub fn get_sprite(&self, name: &str) -> Option<&Sprite> {
        self.sprites.get(name)
    }

    pub fn names(&self) -> Vec<&str> {
        let mut n: Vec<&str> = self.sprites.keys().map(String::as_str).collect();
        n.sort();
        n
    }

    pub fn load() -> Result<Art, Vec<String>> {
        let mut sprites = parse_text(SPRITES_TXT)?;
        for k in 0..3 {
            sprites.insert(format!("oak_{k}"), gen_oak(k, &GRASS, false));
            sprites.insert(format!("bush_{k}"), gen_bush(k));
        }
        sprites.insert("blossom_0".into(), gen_oak(7, &BLOSSOM, true));
        for k in 0..2 {
            sprites.insert(format!("pine_{k}"), gen_pine(k));
            sprites.insert(format!("rock_{k}"), gen_rock(k));
        }
        Ok(Art { sprites })
    }
}

/// Format:
/// ```text
/// sprite NAME ANCHOR_X ANCHOR_Y [outline]
/// rows of palette chars ('.' = transparent), ended by a blank line
/// ```
fn parse_text(src: &str) -> Result<HashMap<String, Sprite>, Vec<String>> {
    let mut out = HashMap::new();
    let mut errs = Vec::new();
    let mut lines = src.lines().enumerate().peekable();
    while let Some((n, line)) = lines.next() {
        let line = line.trim_end();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let parts: Vec<&str> = line.split_whitespace().collect();
        let (name, ax, ay, outline) = match parts.as_slice() {
            ["sprite", name, ax, ay, rest @ ..] => match (ax.parse::<i32>(), ay.parse::<i32>()) {
                (Ok(ax), Ok(ay)) => (name.to_string(), ax, ay, rest.contains(&"outline")),
                _ => {
                    errs.push(format!("line {}: anchor must be two integers", n + 1));
                    continue;
                }
            },
            _ => {
                errs.push(format!("line {}: expected `sprite NAME AX AY [outline]`, got `{line}`", n + 1));
                continue;
            }
        };
        let mut rows: Vec<(usize, &str)> = Vec::new();
        while let Some((rn, r)) = lines.peek().copied() {
            if r.trim().is_empty() {
                break;
            }
            rows.push((rn, r.trim_end()));
            lines.next();
        }
        let w = rows.iter().map(|(_, r)| r.chars().count()).max().unwrap_or(0);
        let mut s = Sprite::empty(w, rows.len(), ax, ay);
        for (y, (rn, r)) in rows.iter().enumerate() {
            for (x, ch) in r.chars().enumerate() {
                match palette::sprite_color(ch) {
                    Some(c) => s.px[y * w + x] = c,
                    None => errs.push(format!("line {}, col {}: '{ch}' is not a palette colour (sprite {name})", rn + 1, x + 1)),
                }
            }
        }
        if out.insert(name.clone(), if outline { s.outlined() } else { s }).is_some() {
            errs.push(format!("line {}: duplicate sprite '{name}'", n + 1));
        }
    }
    if errs.is_empty() { Ok(out) } else { Err(errs) }
}

// ---------------------------------------------------------------- procedural

struct Blob {
    cx: f32,
    cy: f32,
    r: f32,
    z: f32,
}

/// Light for sprites: from the upper-left, in sprite space (y down).
fn sprite_light(nx: f32, ny: f32, nz: f32) -> f32 {
    let (lx, ly, lz) = (-0.55f32, -0.65f32, 0.52f32);
    let l = (lx * lx + ly * ly + lz * lz).sqrt();
    (nx * lx + ny * ly + nz * lz) / l
}

/// Paint sphere-shaded blobs onto `s` using `ramp`. `squash` flattens vertically.
fn paint_blobs(s: &mut Sprite, blobs: &[Blob], ramp: &[Rgba], base: f32, squash: f32, seed: u32, accent: Option<(Rgba, f32)>) {
    for y in 0..s.h {
        for x in 0..s.w {
            let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
            let mut best: Option<(f32, f32, f32, f32)> = None;
            let mut second = f32::MIN;
            for b in blobs {
                let dx = (px - b.cx) / b.r;
                let dy = (py - b.cy) * squash / b.r;
                let d2 = dx * dx + dy * dy;
                if d2 < 1.0 {
                    let hz = (1.0 - d2).sqrt();
                    let elev = hz * b.r + b.z;
                    match best {
                        Some((e, ..)) if e >= elev => second = second.max(elev),
                        _ => {
                            if let Some((e, ..)) = best {
                                second = second.max(e);
                            }
                            best = Some((elev, dx, dy, hz));
                        }
                    }
                }
            }
            let Some((elev, nx, ny, nz)) = best else { continue };
            let mut idx = base + sprite_light(nx, ny, nz) * 2.6;
            let hsh = hash01(x as i32, y as i32, seed);
            if hsh < 0.16 {
                idx -= 1.0;
            } else if hsh > 0.93 {
                idx += 1.0;
            }
            if elev - second < 0.9 {
                idx -= 1.0; // crease between clumps
            }
            let mut col = palette::ramp(ramp, idx, x as i32, y as i32);
            if let Some((c, p)) = accent
                && hash01(x as i32, y as i32, seed ^ 0xabc) < p
                && nx < 0.3
            {
                col = c;
            }
            s.px[y * s.w + x] = Some(col);
        }
    }
}

fn paint_trunk(s: &mut Sprite, x0: i32, y0: i32, y1: i32, w: i32) {
    for y in y0..=y1 {
        let flare = if y == y1 { 1 } else { 0 };
        for x in x0 - flare..x0 + w + flare {
            let c = if x <= x0 { BARK[2] } else if x >= x0 + w - 1 { BARK[0] } else { BARK[1] };
            if x >= 0 && (x as usize) < s.w {
                s.px[y as usize * s.w + x as usize] = Some(c);
            }
        }
    }
}

fn gen_oak(seed: u64, ramp: &[Rgba], blossom: bool) -> Sprite {
    let mut rng = Rng::new(seed.wrapping_mul(977) + 13);
    let (w, h) = (26usize, 32usize);
    let cx = 13.0;
    let mut s = Sprite::empty(w, h, 13, 30);
    paint_trunk(&mut s, 12, 18, 30, 3);
    let j = |r: &mut Rng, a: f32| r.range(-a, a);
    let blobs = [
        Blob { cx, cy: 12.0, r: 9.0 + j(&mut rng, 0.8), z: 0.0 },
        Blob { cx: cx - 6.0 + j(&mut rng, 1.0), cy: 15.0, r: 5.5, z: 1.5 },
        Blob { cx: cx + 6.0 + j(&mut rng, 1.0), cy: 15.0 + j(&mut rng, 1.0), r: 5.5, z: 1.0 },
        Blob { cx: cx - 2.0 + j(&mut rng, 2.0), cy: 6.5, r: 5.5, z: 2.0 },
        Blob { cx: cx + 4.0, cy: 9.0 + j(&mut rng, 1.0), r: 4.5, z: 2.5 },
    ];
    let accent = blossom.then_some((palette::WHITE, 0.05));
    paint_blobs(&mut s, &blobs, ramp, if blossom { 2.6 } else { 2.4 }, 1.0, seed as u32 + 3, accent);
    s.outlined()
}

fn gen_bush(seed: u64) -> Sprite {
    let mut s = Sprite::empty(14, 10, 7, 9);
    let blobs = [
        Blob { cx: 7.0, cy: 5.5, r: 4.5, z: 0.0 },
        Blob { cx: 3.8, cy: 7.0, r: 3.4, z: 0.6 },
        Blob { cx: 10.4, cy: 7.0, r: 3.4, z: 0.4 },
    ];
    let accent = match seed {
        1 => Some((palette::RED, 0.06)),
        2 => Some((palette::WHITE, 0.07)),
        _ => None,
    };
    paint_blobs(&mut s, &blobs, &GRASS, 2.7, 1.1, seed as u32 + 40, accent);
    s.outlined()
}

fn gen_rock(seed: u64) -> Sprite {
    let mut s = Sprite::empty(10, 7, 5, 6);
    let blobs = [Blob { cx: 5.0, cy: 4.2, r: 4.2, z: 0.0 }, Blob { cx: 3.0 + seed as f32 * 3.0, cy: 4.8, r: 2.8, z: 0.4 }];
    paint_blobs(&mut s, &blobs, &ROCK, 1.6, 1.5, seed as u32 + 90, None);
    s.outlined()
}

fn gen_pine(seed: u64) -> Sprite {
    let (w, h) = (18usize, 34usize);
    let mut s = Sprite::empty(w, h, 9, 32);
    paint_trunk(&mut s, 8, 26, 32, 2);
    let cx = 9.0;
    // Tiers from top to bottom: (apex y, base y, half width).
    let tiers = [(1.0, 12.0, 4.5), (6.0, 19.0, 6.5), (11.0, 27.0, 8.5)];
    for (k, (top, bot, hw)) in tiers.iter().enumerate() {
        for y in *top as usize..*bot as usize {
            let t = (y as f32 + 0.5 - top) / (bot - top);
            let half = t * hw;
            for x in 0..w {
                let dx = x as f32 + 0.5 - cx;
                if dx.abs() <= half {
                    let mut idx = 1.8 - dx / hw * 1.4 - t * 0.9 + k as f32 * 0.1;
                    let hsh = hash01(x as i32, y as i32, seed as u32 + 70);
                    if hsh < 0.15 {
                        idx -= 1.0;
                    } else if hsh > 0.94 {
                        idx += 1.0;
                    }
                    s.px[y * w + x] = Some(palette::ramp(&FOREST, idx + 0.5, x as i32, y as i32));
                }
            }
        }
    }
    s.outlined()
}
