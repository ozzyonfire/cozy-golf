//! Content parsing + validation. Errors are structured diagnostics with a
//! location and a hint, so a human or an agent can fix the file without guessing.

use crate::math::V3;
use crate::noise;
use crate::trees::{Species, Tree, Trees};
use std::sync::Arc;
use serde::{Deserialize, Serialize};
use std::fmt;

/// Most diagnostics reported per file, like a compiler that stops after N errors.
pub const MAX_DIAGNOSTICS: usize = 20;
/// World units per height level in hole files ('0'..'9').
pub const HEIGHT_STEP: f32 = 0.25;
/// How far (in tiles) surface borders are pushed around by noise. Must stay
/// small (< 0.29) so every tile centre keeps its primary material.
pub const SURFACE_WARP: f32 = 0.18;

#[derive(Debug, Clone, Serialize)]
pub struct Diagnostic {
    pub file: String,
    pub at: String,
    pub message: String,
    pub hint: Option<String>,
}

impl fmt::Display for Diagnostic {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}:{}: error: {}", self.file, self.at, self.message)?;
        if let Some(h) = &self.hint {
            write!(f, "\n    hint: {h}")?;
        }
        Ok(())
    }
}

struct Diags {
    file: String,
    list: Vec<Diagnostic>,
}

impl Diags {
    fn new(file: &str) -> Self {
        Self { file: file.to_string(), list: Vec::new() }
    }
    fn push(&mut self, at: impl Into<String>, message: impl Into<String>, hint: Option<&str>) {
        if self.list.len() < MAX_DIAGNOSTICS {
            self.list.push(Diagnostic {
                file: self.file.clone(),
                at: at.into(),
                message: message.into(),
                hint: hint.map(str::to_string),
            });
        }
    }
    fn json(&mut self, e: &serde_json::Error) {
        let mut msg = e.to_string();
        if let Some(i) = msg.rfind(" at line ") {
            msg.truncate(i);
        }
        self.push(format!("line {}, col {}", e.line(), e.column()), msg, None);
    }
    fn finish<T>(self, value: impl FnOnce() -> T) -> Result<T, Vec<Diagnostic>> {
        if self.list.is_empty() { Ok(value()) } else { Err(self.list) }
    }
}

// ---------------------------------------------------------------- surfaces

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Surface {
    Tee,
    Fairway,
    Rough,
    Green,
    Sand,
    Water,
    OutOfBounds,
    ThickRough,
    Fringe,
    SecondCut,
}

pub struct SurfaceParams {
    /// Fraction of the into-ground velocity returned on a bounce.
    pub restitution: f32,
    /// Fraction of along-ground velocity kept on a bounce.
    pub bounce_keep: f32,
    /// Rolling deceleration, world units / s².
    pub roll_friction: f32,
    /// Ball landing here costs a stroke and returns to the last rest spot.
    pub hazard: bool,
}

pub const SURFACE_LEGEND: &str =
    "T tee, F fairway, R rough, H thick rough, G green, S sand, W water, # out of bounds (trees)";

impl Surface {
    pub fn from_char(c: char) -> Option<Surface> {
        Some(match c {
            'T' => Surface::Tee,
            'F' => Surface::Fairway,
            'R' => Surface::Rough,
            'H' => Surface::ThickRough,
            'G' => Surface::Green,
            'S' => Surface::Sand,
            'W' => Surface::Water,
            '#' => Surface::OutOfBounds,
            _ => return None,
        })
    }

    pub fn params(self) -> SurfaceParams {
        let p = |restitution, bounce_keep, roll_friction| SurfaceParams {
            restitution,
            bounce_keep,
            roll_friction,
            hazard: false,
        };
        match self {
            Surface::Tee | Surface::Fairway => p(0.25, 0.414, 2.2),
            Surface::Fringe => p(0.23, 0.44, 1.75),
            Surface::SecondCut => p(0.24, 0.47, 3.0),
            Surface::Rough => p(0.15, 0.35, 4.5),
            Surface::ThickRough => p(0.10, 0.25, 6.0),
            Surface::Green => p(0.18, 0.25, 1.25),
            Surface::Sand => p(0.05, 0.10, 9.0),
            Surface::Water | Surface::OutOfBounds => SurfaceParams { hazard: true, ..p(0.0, 0.0, 99.0) },
        }
    }
}

// ---------------------------------------------------------------- holes

const DEFAULT_GREEN_SPEED: f32 = 10.0;
const GREEN_SPEED_RANGE: std::ops::RangeInclusive<f32> = 8.0..=12.0;

/// The on-disk hole format, also used when authoring holes procedurally.
#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct HoleFile {
    pub(crate) name: String,
    pub(crate) par: u32,
    /// [x, y] = [column, row] of the tee tile.
    pub(crate) tee: [i64; 2],
    /// [x, y] = [column, row] of the cup tile.
    pub(crate) cup: [i64; 2],
    pub(crate) surface: Vec<String>,
    pub(crate) height: Vec<String>,
    /// Fixed wind [x, y] in tiles/s². Omit to roll it from the seed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) wind: Option<[f32; 2]>,
    /// Stimp-like speed. Higher values reduce green and fringe rolling friction.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) green_speed: Option<f32>,
    /// Multiplier on fairway rolling friction.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) fairway_friction: Option<f32>,
    /// Tree bases in continuous world coordinates, with the species name.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) trees: Vec<(f32, f32, String)>,
}

/// A hole: a w×h tile grid. Tile (i, j) covers world x∈[i,i+1), y∈[j,j+1).
/// Terrain is a smooth heightfield over tile corners.
#[derive(Clone, Debug)]
pub struct Hole {
    pub name: String,
    pub par: u32,
    pub w: usize,
    pub h: usize,
    tiles: Vec<Surface>,
    corners: Vec<f32>,
    pub tee: V3,
    pub cup: V3,
    pub wind: Option<V3>,
    green_speed: f32,
    fairway_friction: f32,
    /// Surface height of ponds: the lowest land tile bordering water.
    pub water_level: f32,
    pub(crate) trees: Arc<Trees>,
    fingerprint: u64,
}

impl Hole {
    pub fn parse(file: &str, src: &str) -> Result<Hole, Vec<Diagnostic>> {
        let f: HoleFile = match serde_json::from_str(src) {
            Ok(f) => f,
            Err(e) => {
                let mut d = Diags::new(file);
                d.json(&e);
                return Err(d.list);
            }
        };
        f.validate(file)
    }
}

impl HoleFile {
    pub fn set_par(&mut self, par: u32) {
        self.par = par;
    }

    pub fn validate(&self, file: &str) -> Result<Hole, Vec<Diagnostic>> {
        let f = self;
        let mut d = Diags::new(file);
        let h = f.surface.len();
        let w = f.surface.first().map_or(0, |r| r.chars().count());
        if h == 0 || w == 0 {
            d.push("surface", "surface grid is empty", Some(SURFACE_LEGEND));
            return Err(d.list);
        }

        let mut tiles = Vec::with_capacity(w * h);
        for (r, row) in f.surface.iter().enumerate() {
            let n = row.chars().count();
            if n != w {
                d.push(
                    format!("surface[row {r}]"),
                    format!("row has {n} tiles, expected {w}"),
                    Some("every row must be as wide as row 0"),
                );
            }
            for (c, ch) in row.chars().enumerate() {
                match Surface::from_char(ch) {
                    Some(s) => tiles.push(s),
                    None => d.push(
                        format!("surface[row {r}, col {c}]"),
                        format!("unknown surface '{ch}'"),
                        Some(SURFACE_LEGEND),
                    ),
                }
            }
        }

        if f.height.len() != h {
            d.push(
                "height",
                format!("height has {} rows, surface has {h}", f.height.len()),
                Some("height and surface grids must have the same shape"),
            );
        }
        let mut levels = Vec::with_capacity(w * h);
        for (r, row) in f.height.iter().enumerate() {
            let n = row.chars().count();
            if n != w {
                d.push(format!("height[row {r}]"), format!("row has {n} tiles, expected {w}"), None);
            }
            for (c, ch) in row.chars().enumerate() {
                match ch.to_digit(10) {
                    Some(v) => levels.push(v as f32 * HEIGHT_STEP),
                    None => d.push(
                        format!("height[row {r}, col {c}]"),
                        format!("'{ch}' is not a height"),
                        Some("heights are digits 0-9; each step is a quarter tile"),
                    ),
                }
            }
        }

        if !(2..=6).contains(&f.par) {
            d.push("par", format!("par {} is out of range", f.par), Some("par must be 2..=6"));
        }

        let grid_ok = d.list.is_empty();
        let mut check_point = |key: &str, p: [i64; 2], want: Surface| {
            let [x, y] = p;
            if x < 0 || y < 0 || x as usize >= w || y as usize >= h {
                d.push(key, format!("[{x}, {y}] is outside the {w}x{h} grid"), Some("coordinates are [column, row], 0-based"));
            } else if grid_ok && tiles[y as usize * w + x as usize] != want {
                let got = tiles[y as usize * w + x as usize];
                d.push(key, format!("[{x}, {y}] is on {got:?}, expected {want:?}"), Some("coordinates are [column, row], 0-based"));
            }
        };
        check_point("tee", f.tee, Surface::Tee);
        check_point("cup", f.cup, Surface::Green);

        if let Some([wx, wy]) = f.wind
            && (wx * wx + wy * wy) > 9.0
        {
            d.push("wind", "wind stronger than 3.0 is not playable", None);
        }

        let green_speed = f.green_speed.unwrap_or(DEFAULT_GREEN_SPEED);
        if !GREEN_SPEED_RANGE.contains(&green_speed) {
            d.push(
                "green_speed",
                format!("green speed {green_speed} is out of range"),
                Some("use a value from 8 to 12, or omit green_speed for the default of 10"),
            );
        }

        let fairway_friction = f.fairway_friction.unwrap_or(1.0);
        if !(1.0..=2.0).contains(&fairway_friction) {
            d.push(
                "fairway_friction",
                format!("fairway friction multiplier {fairway_friction} is out of range"),
                Some("use a value from 1 to 2, or omit fairway_friction for the default of 1"),
            );
        }

        let mut authored = Vec::with_capacity(f.trees.len());
        for (i, (x, y, name)) in f.trees.iter().enumerate() {
            let at = format!("trees[{i}]");
            let Some(species) = Species::parse(name) else {
                d.push(&at, format!("unknown tree species '{name}'"), Some("use oak, pine, blossom or bush"));
                continue;
            };
            if !(0.0..w as f32).contains(x) || !(0.0..h as f32).contains(y) {
                d.push(&at, "tree base is outside the grid", Some("use world coordinates within the hole, e.g. a tile centre ends in .5"));
                continue;
            }
            if grid_ok && matches!(tiles[*y as usize * w + *x as usize], Surface::Water | Surface::Tee | Surface::Green | Surface::OutOfBounds) {
                d.push(&at, "tree base needs playable land outside the tee and green", Some("place it on fairway, rough, thick rough or sand"));
                continue;
            }
            let pos = V3::new(*x, *y, 0.0);
            if [f.tee, f.cup].iter().any(|&[i, j]| pos.dist_xy(V3::new(i as f32 + 0.5, j as f32 + 0.5, 0.0)) < 0.55)
                || authored.iter().any(|&(tx, ty, _)| pos.dist_xy(V3::new(tx, ty, 0.0)) < 0.15)
            {
                d.push(&at, "tree base is too close to another tree, the tee or the cup", Some("space out the tree bases"));
                continue;
            }
            authored.push((*x, *y, species));
        }

        let corners = if d.list.is_empty() { corner_heights(w, h, &levels) } else { Vec::new() };
        let water_level = if d.list.is_empty() { water_level(w, h, &tiles, &levels) } else { 0.0 };
        d.finish(|| {
            let mut hole = Hole {
                name: f.name.clone(),
                par: f.par,
                w,
                h,
                tiles,
                corners,
                tee: V3::ZERO,
                cup: V3::ZERO,
                wind: f.wind.map(|[x, y]| V3::new(x, y, 0.0)),
                green_speed,
                fairway_friction,
                water_level,
                trees: Arc::default(),
                fingerprint: 0,
            };
            hole.tee = hole.on_ground(f.tee[0] as f32 + 0.5, f.tee[1] as f32 + 0.5);
            hole.cup = hole.on_ground(f.cup[0] as f32 + 0.5, f.cup[1] as f32 + 0.5);
            let seed = hole.geometry_fingerprint();
            hole.trees = Arc::new(Trees::place(&hole, &authored, seed));
            hole.fingerprint = authored.iter().fold(seed, |h, &(x, y, species)| {
                [x.to_bits() as u64, y.to_bits() as u64, species as u64].into_iter()
                    .fold(h, |h, n| (h ^ n).wrapping_mul(0x0000_0100_0000_01B3))
            });
            hole
        })
    }
}

impl Hole {
    pub fn surface(&self, i: usize, j: usize) -> Surface {
        self.tiles[j * self.w + i]
    }

    /// Surface under a world point. Borders are smoothed (bilinear blend of
    /// neighbouring tile centres) and lightly noise-warped, so courses read as
    /// organic shapes rather than tile staircases. Derive fringe and second cut
    /// from the same blend. Physics and rendering both use this.
    pub fn surface_at(&self, x: f32, y: f32) -> Surface {
        let (w, h) = (self.w as f32, self.h as f32);
        if x < 0.0 || y < 0.0 || x >= w || y >= h {
            return Surface::OutOfBounds;
        }
        let dx = (noise::value(x * 1.7 + 17.0, y * 1.7, 1) - 0.5) * 2.0 * SURFACE_WARP;
        let dy = (noise::value(x * 1.7, y * 1.7 + 31.0, 2) - 0.5) * 2.0 * SURFACE_WARP;
        let (sx, sy) = (x + dx - 0.5, y + dy - 0.5);
        let (i0, j0) = (sx.floor(), sy.floor());
        let (fx, fy) = (sx - i0, sy - j0);
        let tile = |i: f32, j: f32| self.surface((i.clamp(0.0, w - 1.0)) as usize, (j.clamp(0.0, h - 1.0)) as usize);
        let samples = [
            (tile(i0, j0), (1.0 - fx) * (1.0 - fy)),
            (tile(i0 + 1.0, j0), fx * (1.0 - fy)),
            (tile(i0, j0 + 1.0), (1.0 - fx) * fy),
            (tile(i0 + 1.0, j0 + 1.0), fx * fy),
        ];
        let mut weights = [0.0; Surface::ThickRough as usize + 1];
        for (surface, weight) in samples {
            weights[surface as usize] += weight;
        }
        let mut best = (samples[0].0, -1.0f32);
        for (s, _) in samples {
            let weight = weights[s as usize];
            if weight > best.1 {
                best = (s, weight);
            }
        }
        // The losing material's blend weight forms a narrow, warped band
        // outside its edge. Hazard surfaces and tee tiles keep their boundaries.
        match best.0 {
            Surface::Fairway | Surface::Rough | Surface::ThickRough
                if weights[Surface::Green as usize] >= 0.20 => Surface::Fringe,
            Surface::Rough if weights[Surface::Fairway as usize] >= 0.24 => Surface::SecondCut,
            surface => surface,
        }
    }

    /// Stable identity of the hole's geometry (for render caches and seeding decor).
    pub fn fingerprint(&self) -> u64 {
        self.fingerprint
    }

    pub fn green_speed(&self) -> f32 {
        self.green_speed
    }

    pub(crate) fn speed_up_green(&mut self, scale: f32) {
        self.green_speed *= scale;
    }

    pub(crate) fn friction_scale(&self, surface: Surface) -> f32 {
        match surface {
            Surface::Green | Surface::Fringe => DEFAULT_GREEN_SPEED / self.green_speed,
            Surface::Fairway => self.fairway_friction,
            _ => 1.0,
        }
    }

    pub fn trees(&self) -> &[Tree] {
        &self.trees.all
    }

    fn geometry_fingerprint(&self) -> u64 {
        let mut h = crate::rng::hash_str(&self.name) ^ ((self.w as u64) << 32 | self.h as u64);
        for (k, s) in self.tiles.iter().enumerate() {
            h = (h ^ (*s as u64 + k as u64 * 7)).wrapping_mul(0x0000_0100_0000_01B3);
        }
        for c in &self.corners {
            h = (h ^ c.to_bits() as u64).wrapping_mul(0x0000_0100_0000_01B3);
        }
        h
    }

    /// Height at tile corner (ci, cj), 0 ≤ ci ≤ w, 0 ≤ cj ≤ h.
    pub fn corner(&self, ci: usize, cj: usize) -> f32 {
        self.corners[cj * (self.w + 1) + ci]
    }

    /// Ground height and its gradient (dz/dx, dz/dy) at a world point.
    pub fn ground_grad(&self, x: f32, y: f32) -> (f32, f32, f32) {
        let cx = x.clamp(0.0, self.w as f32);
        let cy = y.clamp(0.0, self.h as f32);
        let i = (cx as usize).min(self.w - 1);
        let j = (cy as usize).min(self.h - 1);
        let (fx, fy) = (cx - i as f32, cy - j as f32);
        let (h00, h10) = (self.corner(i, j), self.corner(i + 1, j));
        let (h01, h11) = (self.corner(i, j + 1), self.corner(i + 1, j + 1));
        let g = h00 * (1.0 - fx) * (1.0 - fy) + h10 * fx * (1.0 - fy) + h01 * (1.0 - fx) * fy + h11 * fx * fy;
        let gx = (h10 - h00) * (1.0 - fy) + (h11 - h01) * fy;
        let gy = (h01 - h00) * (1.0 - fx) + (h11 - h10) * fx;
        (g, gx, gy)
    }

    pub fn ground(&self, x: f32, y: f32) -> f32 {
        self.ground_grad(x, y).0
    }

    pub fn on_ground(&self, x: f32, y: f32) -> V3 {
        V3::new(x, y, self.ground(x, y))
    }

    pub fn normal(&self, x: f32, y: f32) -> V3 {
        let (_, gx, gy) = self.ground_grad(x, y);
        V3::new(-gx, -gy, 1.0).normalized()
    }
}

fn water_level(w: usize, h: usize, tiles: &[Surface], levels: &[f32]) -> f32 {
    let mut best = f32::MAX;
    for j in 0..h {
        for i in 0..w {
            if tiles[j * w + i] == Surface::Water {
                continue;
            }
            let near_water = [(0i64, 1i64), (0, -1), (1, 0), (-1, 0)].iter().any(|&(di, dj)| {
                let (ni, nj) = (i as i64 + di, j as i64 + dj);
                ni >= 0 && nj >= 0 && (ni as usize) < w && (nj as usize) < h && tiles[nj as usize * w + ni as usize] == Surface::Water
            });
            if near_water {
                best = best.min(levels[j * w + i]);
            }
        }
    }
    if best == f32::MAX { 0.0 } else { best }
}

/// Each corner is the mean height of the (up to 4) tiles touching it, which
/// turns the authored per-tile levels into gentle continuous slopes.
fn corner_heights(w: usize, h: usize, levels: &[f32]) -> Vec<f32> {
    let mut out = Vec::with_capacity((w + 1) * (h + 1));
    for cj in 0..=h {
        for ci in 0..=w {
            let (mut sum, mut n) = (0.0, 0.0);
            for (ti, tj) in [(ci.wrapping_sub(1), cj.wrapping_sub(1)), (ci, cj.wrapping_sub(1)), (ci.wrapping_sub(1), cj), (ci, cj)] {
                if ti < w && tj < h {
                    sum += levels[tj * w + ti];
                    n += 1.0;
                }
            }
            out.push(sum / n);
        }
    }
    out
}

// ---------------------------------------------------------------- clubs

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Club {
    pub id: String,
    pub name: String,
    /// Launch speed at full power, tiles/s.
    pub speed: f32,
    /// Launch angle above horizontal. 0 = putt (ball starts rolling).
    pub launch_deg: f32,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct ClubTuning {
    pub(crate) miss: f32,
    pub(crate) roll: f32,
}

impl Default for ClubTuning {
    fn default() -> Self {
        Self { miss: 1.0, roll: 1.0 }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ClubsFile {
    clubs: Vec<Club>,
}

pub fn parse_clubs(file: &str, src: &str) -> Result<Vec<Club>, Vec<Diagnostic>> {
    let mut d = Diags::new(file);
    let f: ClubsFile = match serde_json::from_str(src) {
        Ok(f) => f,
        Err(e) => {
            d.json(&e);
            return Err(d.list);
        }
    };
    if f.clubs.is_empty() {
        d.push("clubs", "no clubs defined", None);
    }
    for (k, c) in f.clubs.iter().enumerate() {
        let at = format!("clubs[{k}] ({})", c.id);
        if f.clubs[..k].iter().any(|o| o.id == c.id) {
            d.push(&at, format!("duplicate club id '{}'", c.id), None);
        }
        if !(c.speed > 0.0 && c.speed <= 40.0) {
            d.push(&at, format!("speed {} out of range", c.speed), Some("speed must be in (0, 40] tiles/s"));
        }
        if !(0.0..=70.0).contains(&c.launch_deg) {
            d.push(&at, format!("launch_deg {} out of range", c.launch_deg), Some("launch_deg must be 0..=70"));
        }
    }
    d.finish(|| f.clubs)
}

/// An upgrade's id also identifies its icon in the sprite sheet.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Upgrade {
    pub id: String,
    pub name: String,
    pub description: String,
    pub reward: Reward,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub requires_stamp: Option<crate::stamps::Stamp>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum Reward {
    Club {
        base: String,
        speed_scale: f32,
        miss_scale: f32,
        roll_scale: f32,
    },
    Relic {
        rule: Relic,
    },
    Item {
        effect: ItemEffect,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Relic {
    WaterSkip,
    SandGlide,
    CalmWind,
    Mulligan,
    SoftBounce,
    GreenGrip,
    ShotShaping,
    BirdieBonus,
    HeavyBall,
    PunchRoll,
    FlopStop,
    WetBackspin,
    CarryFastGreens,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ItemEffect {
    Mulligan,
    StillAir,
    LaserLine,
    SandRake,
    LuckyTee,
}

/// The id also names the portrait and its small HUD sprite.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Caddie {
    pub id: String,
    pub name: String,
    pub perk_text: String,
    pub quirk_text: String,
    pub perk: CaddiePerk,
    pub quirk: CaddieQuirk,
    #[serde(default)]
    pub requires_stamp: Option<crate::stamps::Stamp>,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum CaddiePerk {
    Wind { scale: f32 },
    RoughLie,
    FirstPuttGrip,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum CaddieQuirk {
    StartingAcorns { count: u32 },
    ShopSurcharge { acorns: u32 },
    DriverCarry { scale: f32 },
}

/// The id also names the encounter vignette sprite.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MeadowEvent {
    pub id: String,
    pub name: String,
    pub description: String,
    pub choices: Vec<MeadowChoice>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MeadowChoice {
    pub label: String,
    pub description: String,
    pub effect: MeadowEffect,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MeadowEffect {
    TradeItemForRelic,
    Picnic,
    SoggyNextHole,
    SkipNextRest,
    RerollModifiers,
    WalkOn,
}

#[derive(Clone, Debug)]
pub struct RunContent {
    pub(crate) rungs: Vec<crate::run::Rung>,
    pub(crate) goals: Vec<crate::run::Goal>,
    pub(crate) upgrades: Vec<Upgrade>,
    pub(crate) caddies: Vec<Caddie>,
    pub(crate) events: Vec<MeadowEvent>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RunFile {
    #[serde(default)]
    rungs: Vec<crate::run::Rung>,
    #[serde(default)]
    goals: Vec<crate::run::Goal>,
    upgrades: Vec<Upgrade>,
    caddies: Vec<Caddie>,
    #[serde(default)]
    events: Vec<MeadowEvent>,
}

impl RunContent {
    pub fn max_rung(&self) -> usize {
        self.rungs.len()
    }

    pub fn goals(&self) -> &[crate::run::Goal] {
        &self.goals
    }

    pub fn caddies(&self) -> &[Caddie] {
        &self.caddies
    }

    pub fn events(&self) -> &[MeadowEvent] {
        &self.events
    }

    /// Narrow the event pool for driver staging.
    pub fn retain_event(&mut self, id: &str) -> bool {
        self.events.retain(|event| event.id == id);
        !self.events.is_empty()
    }

    pub fn upgrades(&self) -> &[Upgrade] {
        &self.upgrades
    }
}

pub const STARTER_CLUBS: [&str; 4] = ["driver", "iron", "wedge", "putter"];

pub fn parse_run_content(
    file: &str,
    src: &str,
    clubs: &[Club],
) -> Result<RunContent, Vec<Diagnostic>> {
    let mut d = Diags::new(file);
    let data: RunFile = match serde_json::from_str(src) {
        Ok(data) => data,
        Err(e) => {
            d.json(&e);
            return Err(d.list);
        }
    };
    for id in STARTER_CLUBS {
        if !clubs.iter().any(|c| c.id == id) {
            d.push("upgrades", format!("starter club '{id}' is missing"), Some("define it in clubs.json"));
        }
    }
    if data.upgrades.iter().filter(|u| u.requires_stamp.is_none() && !matches!(u.reward, Reward::Item { .. })).count() < crate::run::HOLES + 1 {
        d.push("upgrades", "too few upgrades to deal three new offers between every hole", Some("define at least ten clubs or relics available without stamps"));
    }
    for (i, upgrade) in data.upgrades.iter().enumerate() {
        let at = format!("upgrades[{i}]");
        if upgrade.id.is_empty()
            || !upgrade.id.bytes().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'_')
            || data.upgrades[..i].iter().any(|u| u.id == upgrade.id)
            || clubs.iter().any(|c| c.id == upgrade.id)
        {
            d.push(&at, format!("invalid or duplicate upgrade id '{}'", upgrade.id), Some("use a unique lowercase sprite id with digits or underscores"));
        }
        if upgrade.name.trim().is_empty() || upgrade.name.chars().count() > 16
            || upgrade.description.trim().is_empty() || upgrade.description.chars().count() > 34
        {
            d.push(&at, "invalid card copy", Some("use a name of 1–16 characters and a description of 1–34 characters"));
        }
        match &upgrade.reward {
            Reward::Club { base, speed_scale, miss_scale, roll_scale } => {
                if !clubs.iter().any(|club| club.id == *base) {
                    d.push(&at, format!("unknown starter club '{base}'"), Some("choose an id from clubs.json"));
                }
                for (label, scale, min, max) in [
                    ("speed_scale", speed_scale, 0.5, 1.5),
                    ("miss_scale", miss_scale, 0.1, 2.0),
                    ("roll_scale", roll_scale, 0.5, 2.0),
                ] {
                    if !(min..=max).contains(scale) {
                        d.push(&at, format!("{label} out of range"), Some(&format!("use {min}..={max}")));
                    }
                }
            }
            Reward::Relic { rule } => {
                if data.upgrades[..i].iter().any(|u| matches!(u.reward, Reward::Relic { rule: other } if other == *rule)) {
                    d.push(&at, "duplicate relic rule", Some("use each passive rule only once"));
                }
            }
            Reward::Item { effect } => {
                if data.upgrades[..i].iter().any(|u| matches!(u.reward, Reward::Item { effect: other } if other == *effect)) {
                    d.push(&at, "duplicate item effect", Some("use each consumable effect only once"));
                }
            }
        }
    }
    if data.caddies.len() != 3 || data.caddies[0].requires_stamp.is_some() {
        d.push("caddies", "expected three caddies with the first available to everyone", None);
    }
    for (i, caddie) in data.caddies.iter().enumerate() {
        let at = format!("caddies[{i}]");
        if caddie.id.is_empty()
            || !caddie.id.bytes().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'_')
            || data.caddies[..i].iter().any(|other| other.id == caddie.id)
            || data.upgrades.iter().any(|other| other.id == caddie.id)
        {
            d.push(&at, "invalid or duplicate caddie id", Some("use a unique lowercase sprite id"));
        }
        if caddie.name.trim().is_empty() || caddie.name.chars().count() > 12
            || [&caddie.perk_text, &caddie.quirk_text].iter().any(|label| {
                label.trim().is_empty() || label.chars().count() > 34
            })
        {
            d.push(&at, "invalid caddie card copy", Some("use a name of 1–12 characters and effects of 1–34 characters"));
        }
        if matches!(caddie.perk, CaddiePerk::Wind { scale } if !(0.0..=1.0).contains(&scale))
            || match caddie.quirk {
                CaddieQuirk::StartingAcorns { count } => !(1..=crate::run::MAX_ACORNS).contains(&count),
                CaddieQuirk::ShopSurcharge { acorns } => acorns > crate::run::MAX_ACORNS,
                CaddieQuirk::DriverCarry { scale } => !(0.5..=1.0).contains(&scale),
            }
        {
            d.push(&at, "caddie effect is out of range", None);
        }
    }
    for (i, event) in data.events.iter().enumerate() {
        let at = format!("events[{i}]");
        if event.id.is_empty()
            || !event.id.bytes().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'_')
            || data.events[..i].iter().any(|other| other.id == event.id)
            || data.caddies.iter().any(|other| other.id == event.id)
            || data.upgrades.iter().any(|other| other.id == event.id)
        {
            d.push(&at, "invalid or duplicate meadow event id", Some("use a unique lowercase sprite id"));
        }
        if !meadow_copy(&event.name, 18) || !meadow_copy(&event.description, 96) {
            d.push(&at, "invalid meadow event copy", Some("use a name of 1–18 characters and a description of 1–96 characters"));
        }
        if !(2..=3).contains(&event.choices.len())
            || event.choices.iter().filter(|choice| choice.effect == MeadowEffect::WalkOn).count() != 1
        {
            d.push(&at, "expected two or three choices, including exactly one walk_on effect", None);
        }
        for (j, choice) in event.choices.iter().enumerate() {
            if !meadow_copy(&choice.label, 18) || !meadow_copy(&choice.description, 58) {
                d.push(&format!("{at}.choices[{j}]"), "invalid meadow choice copy",
                    Some("use a label of 1–18 characters and a description of 1–58 characters"));
            }
        }
    }
    for (i, goal) in data.goals.iter().enumerate() {
        let at = format!("goals[{i}]");
        if goal.id.is_empty()
            || !goal.id.bytes().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'_')
            || data.goals[..i].iter().any(|other| other.id == goal.id)
        {
            d.push(&at, "invalid or duplicate goal id", Some("use a unique lowercase id with digits or underscores"));
        }
        if let crate::run::GoalRule::TeeCarry { short_yards, long_yards } = goal.rule
            && (!(1..=155).contains(&short_yards) || !(short_yards..=155).contains(&long_yards))
        {
            d.push(&at, "invalid tee carry distances", Some("use 1 to 155 yards, with the short mark no farther than the long mark"));
        }
    }
    for (i, &rung) in data.rungs.iter().enumerate() {
        let at = format!("rungs[{i}]");
        if !rung.valid() {
            d.push(&at, "rung effect is out of range", None);
        }
        if data.rungs[..i].iter().any(|other| {
            std::mem::discriminant(other) == std::mem::discriminant(&rung)
        }) {
            d.push(&at, "duplicate rung effect", Some("use each effect once"));
        }
    }
    d.finish(|| RunContent { rungs: data.rungs, upgrades: data.upgrades, caddies: data.caddies, events: data.events, goals: data.goals })
}

fn meadow_copy(text: &str, max: usize) -> bool {
    !text.trim().is_empty() && text.len() <= max
        && text.bytes().all(|c| c == b' ' || c.is_ascii_graphic())
        && text.split_whitespace().all(|word| word.len() <= 18)
}
