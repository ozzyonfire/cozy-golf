//! The terrain layer: rendered once per hole into a cached map-sized canvas with
//! a per-pixel world-position buffer. Each frame a viewport of it is composited
//! onto the screen with animated water, cloud shadows and the sky behind.

use crate::art::Art;
use crate::camera::Bounds;
use crate::palette::{self as pal, DIRT, FOREST, GRASS, PUTTING, SAND, SHADOW, SKY, WATER, bayer, mix, ramp};
use crate::raster::{Canvas, for_world_tri_pixel};
use crate::{Camera, Rgba, snap};
use golf_sim::content::{HEIGHT_STEP, SURFACE_WARP};
use golf_sim::noise::{fbm, hash01, value};
use golf_sim::rng::Rng;
use golf_sim::{Hole, Surface, V3};

const SKIRT_BOTTOM: f32 = -0.6;
/// ~1 screen pixel in world units, for border detection.
const EDGE: f32 = 0.085;
const WIDE_EDGE: f32 = EDGE * 2.5;
const _: () = assert!(SURFACE_WARP + WIDE_EDGE < 0.5);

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
    water: Vec<WaterSample>,
    pub decor: Vec<Decor>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct WaterSample {
    x: f32,
    y: f32,
    depth: f32,
}

fn surface_bit(surface: Surface) -> u8 {
    1 << surface as u8
}

/// Materials that can contribute to this tile or any of its border probes.
/// The half-tile interpolation reach, warp and probe offset together reach
/// less than one tile past the rasterized tile. Outside the map is forest.
struct TileSurfaces {
    mask: u8,
    centre: Surface,
    x: f32,
    y: f32,
    stable: u64,
}

impl TileSurfaces {
    fn new(hole: &Hole, i: usize, j: usize) -> Self {
        let mut mask = 0;
        if i == 0 || j == 0 || i + 1 == hole.w || j + 1 == hole.h {
            mask |= surface_bit(Surface::OutOfBounds);
        }
        for y in j.saturating_sub(1)..=(j + 1).min(hole.h - 1) {
            for x in i.saturating_sub(1)..=(i + 1).min(hole.w - 1) {
                mask |= surface_bit(hole.surface(x, y));
            }
        }
        let centre = hole.surface(i, j);
        let mut tile = Self { mask, centre, x: i as f32, y: j as f32, stable: 0 };
        if mask == surface_bit(centre) {
            return tile;
        }

        // Mark eighths of this tile where the centre material is guaranteed
        // to receive a majority of the bilinear weight, even after warping.
        // A matching cardinal neighbour lets its weight count too.
        let same = |x: usize, y: usize| hole.surface(x, y) == centre;
        let (left, right) = (same(i.saturating_sub(1), j), same((i + 1).min(hole.w - 1), j));
        let (up, down) = (same(i, j.saturating_sub(1)), same(i, (j + 1).min(hole.h - 1)));
        let reach = |cell: u32, before: bool, after: bool| {
            let start = cell as f32 * 0.125 - 0.5 - SURFACE_WARP;
            let end = (cell + 1) as f32 * 0.125 - 0.5 + SURFACE_WARP;
            (end.max(-start), (start >= 0.0 || before) && (end <= 0.0 || after))
        };
        for v in 0..8 {
            let (dy, same_y) = reach(v, up, down);
            for u in 0..8 {
                let (dx, same_x) = reach(u, left, right);
                let mut weight = (1.0 - dx) * (1.0 - dy);
                if same_x {
                    weight += dx * (1.0 - dy);
                }
                if same_y {
                    weight += (1.0 - dx) * dy;
                }
                if weight > 0.501 {
                    tile.stable |= 1 << (v * 8 + u);
                }
            }
        }
        tile
    }

    #[inline]
    fn at(&self, hole: &Hole, x: f32, y: f32) -> Surface {
        if self.mask == surface_bit(self.centre) {
            return self.centre;
        }
        let (u, v) = ((x - self.x) * 8.0, (y - self.y) * 8.0);
        if (0.0..8.0).contains(&u) && (0.0..8.0).contains(&v)
            && self.stable & (1 << (v as u32 * 8 + u as u32)) != 0
        {
            return self.centre;
        }
        hole.surface_at(x, y)
    }

    #[inline]
    fn near(&self, hole: &Hole, p: V3, targets: u8, radius: f32) -> bool {
        self.mask & targets != 0 && [
            (p.x + radius, p.y),
            (p.x - radius, p.y),
            (p.x, p.y + radius),
            (p.x, p.y - radius),
        ].into_iter().any(|(x, y)| targets & surface_bit(self.at(hole, x, y)) != 0)
    }
}

struct TileLight {
    x: f32,
    y: f32,
    dx: [f32; 2],
    dy: [f32; 2],
    flat: bool,
}

impl TileLight {
    fn new(p00: V3, p10: V3, p01: V3, p11: V3) -> Self {
        let dx = [p10.z - p00.z, p11.z - p01.z];
        let dy = [p01.z - p00.z, p11.z - p10.z];
        Self {
            x: p00.x,
            y: p00.y,
            dx,
            dy,
            flat: dx == [0.0; 2] && dy == [0.0; 2],
        }
    }

    fn at(&self, hole: &Hole, sun: V3, p: V3) -> f32 {
        let (x, y) = (p.x - self.x, p.y - self.y);
        // Interpolation can put a sample on the next tile's boundary.
        let normal = if (0.0..1.0).contains(&x) && (0.0..1.0).contains(&y) {
            if self.flat {
                return 0.0;
            }
            let gx = self.dx[0] * (1.0 - y) + self.dx[1] * y;
            let gy = self.dy[0] * (1.0 - x) + self.dy[1] * x;
            V3::new(-gx, -gy, 1.0).normalized()
        } else {
            hole.normal(p.x, p.y)
        };
        (normal.dot(sun) - sun.z) * 5.0
    }
}

/// Disjoint screen rows. Each band uses the full map camera and paints tiles
/// back to front, so splitting the raster never changes coverage or draw order.
struct TerrainRows<'a> {
    width: usize,
    rows: std::ops::Range<i32>,
    px: &'a mut [[u8; 4]],
    kind: &'a mut [Kind],
    water: &'a mut [WaterSample],
}

impl TerrainRows<'_> {
    fn paint(mut self, hole: &Hole, cam: &Camera) {
        self.background(hole, cam);
        // Back (top) rows first: with the tilt, nearer rows may overlap them.
        // Afternoon sun from the upper left.
        let sun = V3::new(-0.5, -0.55, 0.75).normalized();
        let (w, h) = (hole.w, hole.h);
        for j in 0..h {
            // Content heights are digits. Include the skirt in the lower
            // bound so the last tile row can still paint below the top face.
            let top = cam.project(V3::new(0.0, j as f32, 9.0 * HEIGHT_STEP)).1;
            let bottom = cam.project(V3::new(0.0, (j + 1) as f32, SKIRT_BOTTOM)).1;
            if top > self.rows.end as f32 || bottom < self.rows.start as f32 {
                continue;
            }
            for i in 0..w {
                let c = |ci: usize, cj: usize| V3::new(ci as f32, cj as f32, hole.corner(ci, cj));
                let (p00, p10, p01, p11) = (c(i, j), c(i + 1, j), c(i, j + 1), c(i + 1, j + 1));
                let surfaces = TileSurfaces::new(hole, i, j);
                let light = TileLight::new(p00, p10, p01, p11);
                for tri in [[p00, p10, p01], [p10, p11, p01]] {
                    self.tri(cam, tri, |x, y, p| top_pixel(hole, &surfaces, &light, sun, p, x, y));
                }
                if j == h - 1 {
                    self.skirt(cam, hole, p01, p11);
                }
            }
        }
    }

    fn tri(&mut self, cam: &Camera, w: [V3; 3], shade: impl Fn(i32, i32, V3) -> (Rgba, Kind, f32)) {
        let s = w.map(|p| cam.project(p));
        let start = self.rows.start;
        for_world_tri_pixel(s, w, self.width as i32, self.rows.clone(), |x, y, p| {
            let (c, k, dep) = shade(x, y, p);
            let i = (y - start) as usize * self.width + x as usize;
            self.px[i] = [c.0, c.1, c.2, 255];
            self.kind[i] = k;
            if matches!(k, Kind::Water | Kind::Shore) {
                self.water[i] = WaterSample { x: p.x, y: p.y, depth: dep };
            }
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
        let start = self.rows.start;
        for tri in [[0, 1, 2], [0, 2, 3]] {
            let (sv, wv) = (tri.map(|k| s[k]), tri.map(|k| corners[k]));
            for_world_tri_pixel(sv, wv, self.width as i32, self.rows.clone(), |x, y, _| {
                if bayer(x, y) < 0.75 {
                    self.kind[(y - start) as usize * self.width + x as usize] = Kind::BgShadow;
                }
            });
        }
    }
}

impl Layer {
    pub fn build(hole: &Hole) -> Layer {
        // Share large maps across native cores. Web and small maps use the
        // same raster path without the cost of starting worker threads.
        #[cfg(target_family = "wasm")]
        let workers = 1;
        #[cfg(not(target_family = "wasm"))]
        let workers = if hole.w * hole.h >= 1_200 {
            std::thread::available_parallelism().map_or(1, |n| n.get().min(4))
        } else {
            1
        };
        Self::build_with_workers(hole, workers)
    }

    fn build_with_workers(hole: &Hole, workers: usize) -> Layer {
        let b = Bounds::of(hole);
        let (lw, lh) = (b.width(), b.height());
        let n = lw * lh;
        let cam = Camera { ox: -b.min_x, oy: -b.min_y };
        let mut layer = Layer {
            fingerprint: hole.fingerprint(),
            cam,
            base: Canvas::new(lw, lh, SKY[0]),
            kind: vec![Kind::None; n],
            water: vec![WaterSample::default(); n],
            decor: Vec::new(),
        };
        layer.paint(hole, &cam, workers);
        layer.place_decor(hole);
        layer.bake_shadows(hole, &cam);
        layer
    }

    fn paint(&mut self, hole: &Hole, cam: &Camera, workers: usize) {
        let (width, height) = (self.base.w, self.base.h);
        let band_height = height.div_ceil(workers);
        let stride = width * band_height;
        let bands = self.base.px.as_chunks_mut::<4>().0
            .chunks_mut(stride)
            .zip(self.kind.chunks_mut(stride))
            .zip(self.water.chunks_mut(stride))
            .enumerate()
            .map(|(i, ((px, kind), water))| {
                let start = i * band_height;
                let end = (start + band_height).min(height);
                TerrainRows { width, rows: start as i32..end as i32, px, kind, water }
            });
        #[cfg(not(target_family = "wasm"))]
        if workers > 1 {
            std::thread::scope(|scope| {
                for band in bands {
                    scope.spawn(move || band.paint(hole, cam));
                }
            });
            return;
        }
        for band in bands {
            band.paint(hole, cam);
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
                            let water = self.water[i];
                            water_pixel(water.x, water.y, water.depth, kind == Kind::Shore, mx, my, tick)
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

#[inline]
fn top_pixel(hole: &Hole, surfaces: &TileSurfaces, light: &TileLight, sun: V3, p: V3, x: i32, y: i32) -> (Rgba, Kind, f32) {
    let s = surfaces.at(hole, p.x, p.y);
    let near = |targets, radius| surfaces.near(hole, p, targets, radius);
    let bit = surface_bit;

    if s == Surface::Water {
        let depth = ((hole.water_level - p.z) / 0.25).clamp(0.0, 1.0);
        let shore = near(!bit(s), EDGE);
        let k = if shore { Kind::Shore } else { Kind::Water };
        return (water_pixel(p.x, p.y, depth, shore, x, y, 0), k, depth);
    }

    let lit = light.at(hole, sun, p);
    if near(bit(Surface::Water), EDGE * 1.5) {
        return (ramp(&DIRT, 2.4 + lit, x, y), Kind::Land, 0.0);
    }
    // Top face world coordinates are nonnegative, so truncation rounds down.
    let hsh = hash01((p.x * 12.0) as i32, (p.y * 12.0) as i32, 7);
    // Mowing stripes run across the line of play (holes play up the screen).
    let stripe = (p.y * 0.8) as i32;
    let checker = (p.x * 1.5) as i32 + (p.y * 1.5) as i32;

    // Flat ground sits on whole ramp steps (solid colour); dithering only
    // appears for slopes, mowing patterns and soft patches.
    let patch = || (value(p.x * 0.7, p.y * 0.7, 9) - 0.5) * 1.8;
    let (r, mut idx): (&[Rgba], f32) = match s {
        Surface::Fairway => (&GRASS, 3.0 + if stripe.rem_euclid(2) == 0 { 0.5 } else { 0.0 }),
        Surface::Tee => (&GRASS, 4.0 + if checker.rem_euclid(2) == 0 { 0.5 } else { 0.0 }),
        Surface::Rough => (&GRASS, 2.0 + patch().clamp(-0.6, 0.9)),
        Surface::ThickRough => (&GRASS, 1.0 + patch().clamp(-0.5, 0.5)),
        Surface::Green => (&PUTTING, 2.0 + if checker.rem_euclid(2) == 0 { 0.5 } else { 0.0 }),
        Surface::Sand => (&SAND, 3.0),
        Surface::OutOfBounds => (&FOREST, 2.0 + patch().clamp(-0.8, 0.6)),
        Surface::Water => unreachable!(),
    };
    idx += lit;
    idx += match s {
        Surface::ThickRough => grass_blades(p),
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
    let r: &[Rgba] = match s {
        Surface::Sand if near(!bit(s), EDGE) => {
            idx -= 1.3;
            r
        }
        Surface::Green if near(bit(Surface::Fairway) | bit(Surface::Rough) | bit(Surface::ThickRough), EDGE) => {
            idx -= 0.7;
            r
        }
        Surface::Fairway | Surface::Rough | Surface::Tee if near(bit(Surface::Green), WIDE_EDGE) => {
            idx = 1.3 + lit;
            &PUTTING
        }
        Surface::Rough if near(bit(Surface::Fairway) | bit(Surface::Tee) | bit(Surface::Sand), EDGE) => {
            idx -= 1.0;
            r
        }
        Surface::Fairway if near(bit(Surface::Sand), EDGE) => {
            idx -= 1.0;
            r
        }
        _ => r,
    };
    (ramp(r, idx, x, y), Kind::Land, 0.0)
}

/// Taller, narrow blades anchored in world space so they stay put across camera moves.
fn grass_blades(p: V3) -> f32 {
    let (gx, gy) = (p.x * 5.0, p.y * 4.0);
    let (i, j) = (gx as i32, gy as i32);
    let r = hash01(i, j, 44);
    let (u, v) = (gx - i as f32, gy - j as f32);
    let blade = 0.18 + r * 0.48 + v * if r < 0.5 { 0.22 } else { -0.16 };
    let side = u - blade;
    if r < 0.82 && v > 0.12 + r * 0.28 && v < 0.88 {
        if side.abs() < 0.10 { return 0.9; }
        if side > 0.10 && side < 0.24 { return -0.7; }
    }
    0.0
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn authored_terrain_pixels_match_reference() {
        // Reference hashes for the authored layouts below.
        for (source, expected) in [
            (include_str!("../../../content/holes/01_willow_bend.json"), 0xd429_c19c_1b3e_fe29),
            (include_str!("../../../content/holes/02_meadow.json"), 0x0cd8_9d54_479e_d163),
            (include_str!("../../../content/holes/03_lily_pond.json"), 0xe8f1_f0fd_64e3_2d6d),
            (include_str!("../../../content/holes/04_fern_creek.json"), 0x3608_e9d2_8c92_c15a),
            (include_str!("../../../content/holes/05_foxglove_ridge.json"), 0x6b3b_3fa9_0cc9_d0a1),
        ] {
            let hole = Hole::parse("reference", source).unwrap();
            let layer = Layer::build_with_workers(&hole, 1);
            let hash = layer.base.px.iter().fold(0xcbf2_9ce4_8422_2325u64, |acc, &byte| {
                (acc ^ u64::from(byte)).wrapping_mul(0x0000_0100_0000_01b3)
            });
            assert_eq!(hash, expected, "{}", hole.name);

            #[cfg(not(target_family = "wasm"))]
            {
                let parallel = Layer::build_with_workers(&hole, 4);
                assert!(parallel.base.px == layer.base.px, "{}: base pixels", hole.name);
                assert!(parallel.kind == layer.kind, "{}: pixel kinds", hole.name);
                assert!(parallel.water == layer.water, "{}: water samples", hole.name);
            }
        }
    }
}
