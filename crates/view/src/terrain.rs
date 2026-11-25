//! The terrain layer: rendered once per hole into a cached map-sized canvas with
//! a per-pixel world-position buffer. Each frame a viewport of it is composited
//! onto the screen with animated water, cloud shadows and the sky behind.

use crate::art::Art;
use crate::camera::Bounds;
use crate::palette::{self as pal, DIRT, FOREST, GRASS, PUTTING, SAND, SHADOW, SKY, WATER, bayer, mix, ramp};
use crate::raster::Canvas;
use crate::{Camera, Rgba, snap};
use golf_sim::noise::{fbm, hash01, value};
use golf_sim::rng::Rng;
use golf_sim::{Hole, Surface, V3};

const SKIRT_BOTTOM: f32 = -0.6;
/// ~1 screen pixel in world units, for border detection.
const EDGE: f32 = 0.085;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    None,
    Land,
    Water,
    Shore,
    Skirt,
    /// The diorama's shadow on the sky backdrop.
    BgShadow,
}

/// A static prop placed on the course.
#[derive(Clone, Debug)]
pub struct Decor {
    pub pos: V3,
    pub sprite: String,
    pub flip: bool,
}

pub struct Layer {
    pub fingerprint: u64,
    /// Camera used to render the layer: map pixel = top(p) + (ox, oy).
    cam: Camera,
    pub base: Canvas,
    kind: Vec<Kind>,
    wx: Vec<f32>,
    wy: Vec<f32>,
    depth: Vec<f32>,
    pub decor: Vec<Decor>,
}

fn light(n: V3) -> f32 {
    // Afternoon sun from the upper left.
    let l = V3::new(-0.5, -0.55, 0.75).normalized();
    n.dot(l) - l.z
}

impl Layer {
    pub fn build(hole: &Hole) -> Layer {
        let b = Bounds::of(hole);
        let (lw, lh) = (b.width(), b.height());
        let n = lw * lh;
        let cam = Camera { ox: -b.min_x, oy: -b.min_y };
        let cam = &cam;
        let mut layer = Layer {
            fingerprint: hole.fingerprint(),
            cam: *cam,
            base: Canvas::new(lw, lh, SKY[0]),
            kind: vec![Kind::None; n],
            wx: vec![0.0; n],
            wy: vec![0.0; n],
            depth: vec![0.0; n],
            decor: Vec::new(),
        };
        layer.background(hole, cam);

        // Back (top) rows first: with the tilt, nearer rows may overlap them.
        let (w, h) = (hole.w, hole.h);
        for j in 0..h {
            for i in 0..w {
                let c = |ci: usize, cj: usize| V3::new(ci as f32, cj as f32, hole.corner(ci, cj));
                let (p00, p10, p01, p11) = (c(i, j), c(i + 1, j), c(i, j + 1), c(i + 1, j + 1));
                for tri in [[p00, p10, p01], [p10, p11, p01]] {
                    layer.tri(cam, tri, |x, y, p| top_pixel(hole, p, x, y));
                }
                if j == h - 1 {
                    layer.skirt(cam, hole, p01, p11);
                }
            }
        }

        layer.place_decor(hole);
        layer.bake_shadows(hole, cam);
        layer
    }

    fn tri(&mut self, cam: &Camera, w: [V3; 3], shade: impl Fn(i32, i32, V3) -> (Rgba, Kind, f32)) {
        let s = w.map(|p| cam.project(p));
        let lw = self.base.w;
        let (kind, wx, wy, depth) = (&mut self.kind, &mut self.wx, &mut self.wy, &mut self.depth);
        self.base.fill_world_tri(s, w, &mut |x, y, p| {
            let (c, k, dep) = shade(x, y, p);
            let i = y as usize * lw + x as usize;
            kind[i] = k;
            wx[i] = p.x;
            wy[i] = p.y;
            depth[i] = dep;
            Some(c)
        });
    }

    /// The cliff face along the front (bottom) edge of the diorama.
    fn skirt(&mut self, cam: &Camera, hole: &Hole, a: V3, b: V3) {
        let (a2, b2) = (a.with_z(SKIRT_BOTTOM), b.with_z(SKIRT_BOTTOM));
        for tri in [[a, b, b2], [a, b2, a2]] {
            self.tri(cam, tri, |x, y, p| {
                let top = hole.ground(p.x, hole.h as f32);
                (skirt_pixel(top - p.z, p, x, y), Kind::Skirt, 0.0)
            });
        }
    }

    /// The diorama's soft shadow floating on the sky below it.
    fn background(&mut self, hole: &Hole, cam: &Camera) {
        let (w, h) = (hole.w as f32, hole.h as f32);
        let corners = [V3::new(0.0, 0.0, -1.1), V3::new(w, 0.0, -1.1), V3::new(w, h, -1.1), V3::new(0.0, h, -1.1)].map(|p| {
            let (x, y) = cam.project(p);
            V3::new(x + 5.0, y + 5.0, 0.0)
        });
        let s = corners.map(|p| (p.x, p.y));
        let lw = self.base.w;
        for tri in [[0, 1, 2], [0, 2, 3]] {
            let (sv, wv) = (tri.map(|k| s[k]), tri.map(|k| corners[k]));
            let kind = &mut self.kind;
            self.base.fill_world_tri(sv, wv, &mut |x, y, _| {
                if bayer(x, y) < 0.75 {
                    kind[y as usize * lw + x as usize] = Kind::BgShadow;
                }
                None
            });
        }
    }

    fn place_decor(&mut self, hole: &Hole) {
        let mut rng = Rng::new(hole.fingerprint());
        let (w, h) = (hole.w, hole.h);
        let tile = |i: i64, j: i64| {
            if i < 0 || j < 0 || i as usize >= w || j as usize >= h { Surface::OutOfBounds } else { hole.surface(i as usize, j as usize) }
        };
        for j in 0..h {
            for i in 0..w {
                let centre = V3::new(i as f32 + 0.5, j as f32 + 0.5, 0.0);
                let near_play = centre.dist_xy(hole.tee) < 1.8 || centre.dist_xy(hole.cup) < 2.2;
                let front_edge = j == h - 1;
                let mut put = |rng: &mut Rng, name: String, spread: f32| {
                    let p = V3::new(centre.x + rng.range(-spread, spread), centre.y + rng.range(-spread, spread), 0.0);
                    let flip = rng.next_f32() < 0.5;
                    self.decor.push(Decor { pos: hole.on_ground(p.x, p.y), sprite: name, flip });
                };
                let neighbours = [(0, 1), (0, -1), (1, 0), (-1, 0)].map(|(di, dj)| tile(i as i64 + di, j as i64 + dj));
                match hole.surface(i, j) {
                    Surface::OutOfBounds if front_edge => {
                        let r = rng.next_f32();
                        let k = rng.next_f32();
                        if r < 0.3 {
                            put(&mut rng, format!("bush_{}", (k * 3.0) as usize), 0.25);
                        } else if r < 0.5 {
                            put(&mut rng, format!("tuft_{}", (k * 2.0) as usize), 0.3);
                        }
                    }
                    Surface::OutOfBounds => {
                        let n = if rng.next_f32() < 0.3 { 2 } else { 1 };
                        for _ in 0..n {
                            if rng.next_f32() < 0.85 {
                                let r = rng.next_f32();
                                let k = rng.next_f32();
                                let name = if r < 0.6 {
                                    format!("oak_{}", (k * 3.0) as usize)
                                } else if r < 0.93 {
                                    format!("pine_{}", (k * 2.0) as usize)
                                } else {
                                    "blossom_0".into()
                                };
                                put(&mut rng, name, 0.3);
                            }
                        }
                    }
                    Surface::Rough if !near_play => {
                        let r = rng.next_f32();
                        let k = rng.next_f32();
                        if neighbours.contains(&Surface::Water) && r < 0.45 {
                            put(&mut rng, format!("reeds_{}", (k * 2.0) as usize), 0.2);
                        } else if r < 0.10 {
                            let colours = ["flower_pink", "flower_yellow", "flower_white", "flower_lav"];
                            let c = colours[(k * 4.0) as usize];
                            for _ in 0..2 + (k * 7.0) as usize % 3 {
                                put(&mut rng, c.into(), 0.4);
                            }
                        } else if r < 0.14 {
                            put(&mut rng, format!("bush_{}", (k * 3.0) as usize), 0.2);
                        } else if r < 0.17 {
                            put(&mut rng, format!("rock_{}", (k * 2.0) as usize), 0.25);
                        } else if r < 0.42 {
                            put(&mut rng, format!("tuft_{}", (k * 2.0) as usize), 0.4);
                        }
                    }
                    Surface::Water if neighbours.iter().all(|s| *s == Surface::Water)
                        && rng.next_f32() < 0.3 => {
                            let k = rng.next_f32();
                            put(&mut rng, format!("lilypad_{}", (k < 0.3) as usize), 0.3);
                        }
                    _ => {}
                }
            }
        }
        // Tee markers.
        for dx in [-0.6f32, 0.6] {
            let p = hole.tee + V3::new(dx, -0.35, 0.0);
            self.decor.push(Decor { pos: hole.on_ground(p.x, p.y), sprite: "tee_marker".into(), flip: false });
        }
    }

    /// Bake shadows of static props and the cup into the base layer.
    fn bake_shadows(&mut self, hole: &Hole, cam: &Camera) {
        let art = Art::get();
        for d in &self.decor {
            let s = art.sprite(&d.sprite);
            if s.h < 12 || d.sprite.starts_with("lily") || d.sprite.starts_with("reeds") {
                continue;
            }
            let (x, y) = snap(cam.project(d.pos));
            // Sun from the upper left: shadows fall down-right of the trunk.
            let rx = s.w as f32 * 0.42;
            self.base.ellipse((x + rx * 0.4, y), rx, rx * 0.6, SHADOW, 0.32);
        }
        // Cup.
        let c = snap(cam.project(hole.cup));
        self.base.ellipse(c, 3.2, 2.6, PUTTING[0], 1.0);
        self.base.ellipse((c.0, c.1 - 0.4), 2.6, 2.0, pal::INK, 1.0);
    }

    /// Draw the viewport seen by `cam` onto `out`: sky, then terrain with
    /// water and cloud shadows animated for this tick.
    pub fn composite(&self, out: &mut Canvas, cam: &Camera, tick: u64) {
        let t = tick as f32 / 60.0;
        let (dx, dy) = ((self.cam.ox - cam.ox) as i32, (self.cam.oy - cam.oy) as i32);
        let (lw, lh) = (self.base.w as i32, self.base.h as i32);
        // Cloud shadows are soft and large: sample the noise on a coarse grid
        // aligned to map pixels (so it doesn't swim when the camera pans) and
        // interpolate, instead of evaluating fbm for every pixel.
        const CS: i32 = 8;
        let (gx0, gy0) = (dx.div_euclid(CS), dy.div_euclid(CS));
        let gw = (out.w as i32 + CS - 1) / CS + 2;
        let gh = (out.h as i32 + CS - 1) / CS + 2;
        let mut grid = vec![0.0f32; (gw * gh) as usize];
        for gy in 0..gh {
            for gx in 0..gw {
                let (mx, my) = (((gx0 + gx) * CS) as f32, ((gy0 + gy) * CS) as f32);
                let (wx, wy) = ((mx - self.cam.ox) / crate::TILE, (my - self.cam.oy) / crate::TILE);
                grid[(gy * gw + gx) as usize] = fbm(wx * 0.11 - t * 0.05, wy * 0.11 - t * 0.02, 11);
            }
        }
        let cloud_at = |mx: i32, my: i32| {
            let (fx, fy) = (mx - gx0 * CS, my - gy0 * CS);
            let (gx, gy) = ((fx / CS) as usize, (fy / CS) as usize);
            let (tx, ty) = ((fx % CS) as f32 / CS as f32, (fy % CS) as f32 / CS as f32);
            let g = |x: usize, y: usize| grid[y * gw as usize + x];
            let top = g(gx, gy) + (g(gx + 1, gy) - g(gx, gy)) * tx;
            let bot = g(gx, gy + 1) + (g(gx + 1, gy + 1) - g(gx, gy + 1)) * tx;
            top + (bot - top) * ty
        };
        let base = self.base.px.as_chunks::<4>().0;
        for (y, row) in out.px.chunks_exact_mut(out.w * 4).enumerate() {
            let y = y as i32;
            let sky_t = y as f32 / out.h as f32 * 2.0;
            // The 4×4 dither repeats across each sky row. Wide zoom exposes
            // more of this backdrop, so evaluate its colours once per row.
            let sky = [0, 1, 2, 3].map(|x| ramp(&SKY, sky_t, x, y));
            let sky_shadow = sky.map(|c| mix(c, SHADOW, 0.22));
            let my = y + dy;
            for (x, pixel) in row.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                let mx = x as i32 + dx;
                let inside = mx >= 0 && my >= 0 && mx < lw && my < lh;
                let i = if inside { (my * lw + mx) as usize } else { 0 };
                let kind = if inside { self.kind[i] } else { Kind::None };
                let color = match kind {
                    Kind::None => sky[x & 3],
                    Kind::BgShadow => sky_shadow[x & 3],
                    Kind::Skirt => {
                        *pixel = base[i];
                        continue;
                    }
                    Kind::Land | Kind::Water | Kind::Shore => {
                        let color = if kind == Kind::Land {
                            let [r, g, b, a] = base[i];
                            Rgba(r, g, b, a)
                        } else {
                            water_pixel(self.wx[i], self.wy[i], self.depth[i], kind == Kind::Shore, mx, my, tick)
                        };
                        let cloud = cloud_at(mx, my);
                        let shaded = cloud > 0.6 + (bayer(mx, my) - 0.5) * 0.05;
                        if shaded { mix(color, SHADOW, 0.17) } else { color }
                    }
                };
                *pixel = [color.0, color.1, color.2, color.3];
            }
        }
    }
}

fn top_pixel(hole: &Hole, p: V3, x: i32, y: i32) -> (Rgba, Kind, f32) {
    let s = hole.surface_at(p.x, p.y);
    let nb = |dx: f32, dy: f32| hole.surface_at(p.x + dx, p.y + dy);
    let near = |t: Surface, r: f32| nb(r, 0.0) == t || nb(-r, 0.0) == t || nb(0.0, r) == t || nb(0.0, -r) == t;

    if s == Surface::Water {
        let depth = ((hole.water_level - p.z) / 0.25).clamp(0.0, 1.0);
        let shore = !(nb(EDGE, 0.0) == s && nb(-EDGE, 0.0) == s && nb(0.0, EDGE) == s && nb(0.0, -EDGE) == s);
        let k = if shore { Kind::Shore } else { Kind::Water };
        return (water_pixel(p.x, p.y, depth, shore, x, y, 0), k, depth);
    }

    let lit = light(hole.normal(p.x, p.y)) * 5.0;
    let hsh = hash01((p.x * 12.0).floor() as i32, (p.y * 12.0).floor() as i32, 7);
    // Mowing stripes run across the line of play (holes play up the screen).
    let stripe = (p.y * 0.8).floor() as i32;
    let checker = ((p.x * 1.5).floor() + (p.y * 1.5).floor()) as i32;

    // Flat ground sits on whole ramp steps (solid colour); dithering only
    // appears for slopes, mowing patterns and soft patches.
    let patch = (value(p.x * 0.7, p.y * 0.7, 9) - 0.5) * 1.8;
    let (r, mut idx): (&[Rgba], f32) = match s {
        Surface::Fairway => (&GRASS, 3.0 + if stripe.rem_euclid(2) == 0 { 0.5 } else { 0.0 }),
        Surface::Tee => (&GRASS, 4.0 + if checker.rem_euclid(2) == 0 { 0.5 } else { 0.0 }),
        Surface::Rough => (&GRASS, 2.0 + patch.clamp(-0.6, 0.9)),
        Surface::Green => (&PUTTING, 2.0 + if checker.rem_euclid(2) == 0 { 0.5 } else { 0.0 }),
        Surface::Sand => (&SAND, 3.0),
        Surface::OutOfBounds => (&FOREST, 2.0 + patch.clamp(-0.8, 0.6)),
        Surface::Water => unreachable!(),
    };
    idx += lit;
    idx += match s {
        Surface::Rough if hsh < 0.10 => 1.0,
        Surface::Rough if hsh > 0.91 => -1.0,
        Surface::Sand if hsh < 0.07 => -1.0,
        Surface::Sand if hsh > 0.96 => 1.0,
        Surface::OutOfBounds if hsh < 0.25 => -1.0,
        Surface::OutOfBounds if hsh > 0.9 => 1.0,
        _ if hsh < 0.025 => -0.8,
        _ => 0.0,
    };

    // Borders between surfaces.
    if near(Surface::Water, EDGE * 1.5) {
        return (ramp(&DIRT, 2.4 + lit, x, y), Kind::Land, 0.0);
    }
    let r: &[Rgba] = match s {
        Surface::Sand if !(nb(EDGE, 0.0) == s && nb(-EDGE, 0.0) == s && nb(0.0, EDGE) == s && nb(0.0, -EDGE) == s) => {
            idx -= 1.3;
            r
        }
        Surface::Green if near(Surface::Fairway, EDGE) || near(Surface::Rough, EDGE) => {
            idx -= 0.7;
            r
        }
        Surface::Fairway | Surface::Rough | Surface::Tee if near(Surface::Green, EDGE * 2.5) => {
            idx = 1.3 + lit;
            &PUTTING
        }
        Surface::Rough if near(Surface::Fairway, EDGE) || near(Surface::Tee, EDGE) => {
            idx -= 1.0;
            r
        }
        Surface::Rough | Surface::Fairway if near(Surface::Sand, EDGE) => {
            idx -= 1.0;
            r
        }
        _ => r,
    };
    (ramp(r, idx, x, y), Kind::Land, 0.0)
}

fn skirt_pixel(below: f32, p: V3, x: i32, y: i32) -> Rgba {
    if below < 0.06 {
        return GRASS[3];
    }
    if below < 0.11 {
        return GRASS[2];
    }
    if p.z < SKIRT_BOTTOM + 0.05 {
        return DIRT[0];
    }
    let mut idx = 3.3 - below * 2.0;
    if ((p.z * 9.0).floor() as i32).rem_euclid(3) == 0 {
        idx -= 0.5;
    }
    let along = p.x;
    let hsh = hash01((along * 14.0) as i32, (p.z * 20.0) as i32, 5);
    if hsh < 0.05 {
        idx += 1.3;
    } else if hsh > 0.95 {
        idx -= 1.0;
    }
    ramp(&DIRT, idx, x, y)
}

fn water_pixel(wx: f32, wy: f32, depth: f32, shore: bool, x: i32, y: i32, tick: u64) -> Rgba {
    let t = tick as f32 / 60.0;
    if shore {
        let foam = value(wx * 5.0 + t * 0.7, wy * 5.0 - t * 0.3, 21);
        return if foam > 0.45 { WATER[5] } else { WATER[4] };
    }
    let mut idx = 4.0 - depth * 3.2;
    let ripple = value(wx * 2.2 + t * 0.35, wy * 5.5 - t * 0.25, 3);
    if ripple > 0.74 {
        idx += 1.0;
    }
    if hash01((wx * 12.0) as i32, (wy * 12.0) as i32, (tick / 10) as u32) > 0.996 {
        return WATER[5];
    }
    ramp(&WATER, idx, x, y)
}
