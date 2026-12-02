//! Particles, ball trail and cup animation, driven by sim events and ticks.

use crate::palette::{CREAM, GRASS, SAND, WATER, WHITE};
use crate::raster::Canvas;
use crate::{Camera, Rgba, Z_PX, snap};
use golf_sim::rng::Rng;
use golf_sim::{DT, Event, Phase, Surface, V3, World, math};

#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
enum Debris {
    Grass,
    Sand,
    Spray,
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
struct Particle {
    pos: V3,
    vel: V3,
    age: u64,
    life: u64,
    color: Rgba,
    kind: Debris,
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
struct Splash {
    at: V3,
    tick: u64,
}

#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
pub struct Fx {
    parts: Vec<Particle>,
    trail: Vec<(u64, V3)>,
    splash: Option<Splash>,
    holed_at: Option<u64>,
    rng: Option<Rng>,
}

const TRAIL_TICKS: u64 = 18;
const CUP_TICKS: u64 = 32;

impl Fx {
    fn burst(parts: &mut Vec<Particle>, rng: &mut Rng, at: V3, kind: Debris, count: usize, power: f32) {
        let (colors, spread, rise, life): (&[Rgba], _, _, _) = match kind {
            Debris::Grass => (&GRASS[4..6], 0.75, 1.35, 18),
            Debris::Sand => (&[SAND[0], SAND[1], SAND[4]], 1.85, 1.35, 22),
            Debris::Spray => (&[WATER[4], WATER[5], WHITE], 1.35, 2.7, 25),
        };
        for _ in 0..count {
            let a = rng.range(0.0, std::f32::consts::TAU);
            let s = rng.range(0.35, 1.0) * spread * power;
            let vel = V3::new(math::cos(a) * s, math::sin(a) * s, rng.range(0.5, 1.0) * rise * power);
            let color = colors[(rng.next_f32() * colors.len() as f32) as usize];
            let life = life + rng.range(0.0, 7.0) as u64;
            parts.push(Particle { pos: at, vel, age: 0, life, color, kind });
        }
    }

    pub fn on_step(&mut self, world: &World, events: &[Event]) {
        // Mix in the world seed so different rounds can have different sprays.
        let rng = self.rng.get_or_insert_with(|| Rng::new(world.seed ^ 0xF00D));
        for e in events {
            match *e {
                Event::Swing { speed, .. } => {
                    self.trail.clear();
                    let p = world.last_rest;
                    match world.hole.surface_at(p.x, p.y) {
                        Surface::Sand => Self::burst(&mut self.parts, rng, p, Debris::Sand, 10, 1.0),
                        Surface::Fairway | Surface::Fringe | Surface::SecondCut | Surface::Rough | Surface::ThickRough | Surface::Tee if speed > 4.0 => {
                            Self::burst(&mut self.parts, rng, p, Debris::Grass, 4, 0.8);
                        }
                        _ => {}
                    }
                }
                Event::Tree { at, kind } => match kind {
                    golf_sim::trees::TreeHit::Trunk => Self::burst(&mut self.parts, rng, at, Debris::Sand, 6, 0.65),
                    _ => Self::burst(&mut self.parts, rng, at, Debris::Grass, 12, 1.25),
                },
                Event::Bounce { surface, at } => {
                    let speed = world.ball.vel.len();
                    let power = (0.6 + speed * 0.1).min(1.35);
                    if surface == Surface::Sand {
                        Self::burst(&mut self.parts, rng, at, Debris::Sand, 17, power.max(1.0));
                    } else if speed > 0.65 {
                        Self::burst(&mut self.parts, rng, at, Debris::Grass, 6, power);
                    }
                }
                Event::Penalty { surface: Surface::Water, mut at, .. } => {
                    at.z = world.hole.water_level;
                    self.splash = Some(Splash { at, tick: world.tick });
                    Self::burst(&mut self.parts, rng, at, Debris::Spray, 15, 1.25);
                }
                Event::Penalty { at, .. } => Self::burst(&mut self.parts, rng, at, Debris::Grass, 8, 1.0),
                Event::Holed { .. } => self.holed_at = Some(world.tick),
                _ => {}
            }
        }

        for p in &mut self.parts {
            p.age += 1;
            p.vel.z -= 12.0 * DT;
            p.pos += p.vel * DT;
            let ground = world.hole.ground(p.pos.x, p.pos.y);
            let floor = if matches!(p.kind, Debris::Spray) { world.hole.water_level.max(ground) } else { ground };
            if p.pos.z < floor {
                p.pos.z = floor;
                p.vel = V3::ZERO;
            }
        }
        self.parts.retain(|p| p.age < p.life);

        if world.phase == Phase::Moving && world.ball.airborne && world.shot_ticks.is_multiple_of(2) {
            self.trail.push((world.tick, world.ball.pos));
        }
        self.trail.retain(|(tick, _)| world.tick.saturating_sub(*tick) < TRAIL_TICKS);
    }

    pub fn cup_age(&self, tick: u64) -> Option<u64> {
        self.holed_at.map(|at| tick.saturating_sub(at)).filter(|age| *age < CUP_TICKS)
    }

    /// Ease the course a few pixels toward the viewer's focus on the cup.
    pub fn camera(&self, mut cam: Camera, tick: u64) -> Camera {
        if let Some(age) = self.cup_age(tick) {
            cam.oy += (4.0 * math::sin(age as f32 * std::f32::consts::PI / CUP_TICKS as f32)).round();
        }
        cam
    }

    pub fn cup_hop(&self, tick: u64) -> Option<f32> {
        let age = self.cup_age(tick)?;
        if age >= 15 {
            return None;
        }
        let t = age as f32 / 15.0;
        Some((1.0 + math::sin(t * std::f32::consts::PI) * 5.0) / Z_PX)
    }

    pub fn draw_trail(&self, c: &mut Canvas, cam: &Camera, lift: f32, tick: u64) {
        for &(at, pos) in &self.trail {
            let age = tick.saturating_sub(at);
            if age < 2 {
                continue;
            }
            let (x, y) = snap(cam.project(pos + V3::new(0.0, 0.0, lift)));
            let alpha = (1.0 - age as f32 / TRAIL_TICKS as f32) * 0.75;
            c.blend(x as i32, y as i32, CREAM, alpha);
        }
    }

    pub fn draw(&self, c: &mut Canvas, cam: &Camera, tick: u64) {
        if let Some(splash) = &self.splash {
            let (x, y) = snap(cam.project(splash.at));
            let age = tick.saturating_sub(splash.tick);
            for delay in [0, 7] {
                if (delay..delay + 30).contains(&age) {
                    let t = (age - delay) as f32 / 30.0;
                    let r = 2.0 + t * 12.0;
                    c.ellipse_ring((x, y), r, r * 0.62, WATER[5], (1.0 - t) * 0.8);
                }
            }
        }
        for p in &self.parts {
            let (x, y) = snap(cam.project(p.pos));
            let (x, y) = (x as i32, y as i32);
            let fade = 1.0 - p.age as f32 / p.life as f32;
            let alpha = (fade * 1.8).min(1.0);
            match p.kind {
                Debris::Grass => {
                    c.blend(x, y - 1, p.color, alpha);
                    c.blend(x + if p.vel.x < 0.0 { 1 } else { -1 }, y, GRASS[1], alpha * 0.8);
                }
                Debris::Sand => c.blend(x, y, p.color, alpha),
                Debris::Spray => {
                    c.blend(x, y, p.color, alpha);
                    if p.vel.z > 0.0 {
                        c.blend(x, y + 1, WATER[5], alpha * 0.65);
                    }
                }
            }
        }
    }
}

/// Presentation time for Acorn Trail overlays, separate from world ticks.
#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
pub struct RunFx {
    // A saved walk resumes at the intro of the already selected hole.
    #[serde(skip)]
    walk: f32,
    acorns: Option<AcornChange>,
    stamps: std::collections::VecDeque<golf_sim::stamps::Stamp>,
    stamp_age: f32,
    grove: Option<(u64, f32)>,
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
struct AcornChange {
    from: u32,
    to: u32,
    gain: bool,
    age: f32,
}

// Effect lengths use the same 60 Hz frame units as the headless driver.
pub const WALK_TICKS: u16 = 30;
pub const WALK_HOP_TICKS: u16 = 15;
pub const WALK_MAP_TICKS: u16 = 21;
const ACORN_TICKS: u16 = 36;
const STAMP_TICKS: u16 = 108;
const GROVE_TICKS: u16 = 100;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RunFrame {
    pub walk: Option<u16>,
    pub acorns: Option<AcornFrame>,
    pub stamp: Option<(golf_sim::stamps::Stamp, u16)>,
    pub grove: Option<(u64, u16)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AcornFrame {
    pub count: u32,
    pub gain: bool,
    pub age: u16,
}

impl RunFx {
    /// Whether there is any active effect to include in an app snapshot.
    pub fn is_snapshot_empty(&self) -> bool {
        self.acorns.is_none() && self.stamps.is_empty() && self.grove.is_none()
    }

    pub fn walk(&mut self) {
        self.walk = f32::from(WALK_TICKS);
    }

    /// Consume a press even while the transition is revealing the intro.
    pub fn skip_walk(&mut self) -> bool {
        std::mem::take(&mut self.walk) > 0.0
    }

    pub fn change_acorns(&mut self, before: u32, after: u32) {
        let count = self.frame().acorns.map_or(before, |acorns| acorns.count);
        self.acorns = Some(AcornChange { from: count, to: after, gain: after > before, age: 0.0 });
    }

    pub fn earn_stamp(&mut self, stamp: golf_sim::stamps::Stamp) {
        self.stamps.push_back(stamp);
    }

    pub fn celebrate(&mut self, seed: u64) {
        self.grove = Some((seed, 0.0));
    }

    pub fn tick(&mut self, dt: f32) {
        let ticks = dt / DT;
        self.walk = (self.walk - ticks).max(0.0);
        if let Some(AcornChange { age, .. }) = &mut self.acorns {
            *age += ticks;
            if *age >= f32::from(ACORN_TICKS) {
                self.acorns = None;
            }
        }
        if !self.stamps.is_empty() {
            self.stamp_age += ticks;
            while !self.stamps.is_empty() && self.stamp_age >= f32::from(STAMP_TICKS) {
                self.stamps.pop_front();
                self.stamp_age -= f32::from(STAMP_TICKS);
            }
            if self.stamps.is_empty() {
                self.stamp_age = 0.0;
            }
        }
        if let Some((_, age)) = &mut self.grove {
            *age += ticks;
            if *age >= f32::from(GROVE_TICKS) {
                self.grove = None;
            }
        }
    }

    pub fn frame(&self) -> RunFrame {
        RunFrame {
            walk: (self.walk > 0.0).then(|| (f32::from(WALK_TICKS) - self.walk) as u16),
            acorns: self.acorns.as_ref().map(|&AcornChange { from, to, gain, age }| {
                let progress = (age / (f32::from(ACORN_TICKS) - 6.0)).min(1.0);
                let count = (from as f32 + (to as f32 - from as f32) * progress).round() as u32;
                AcornFrame { count, gain, age: age as u16 }
            }),
            stamp: self.stamps.front().map(|&stamp| (stamp, self.stamp_age as u16)),
            grove: self.grove.map(|(seed, age)| (seed, age as u16)),
        }
    }
}

pub(crate) fn stamp_slide(age: u16, distance: i32) -> i32 {
    let entrance = age.min(STAMP_TICKS.saturating_sub(age));
    distance * i32::from(12_u16.saturating_sub(entrance)).pow(2) / 144
}

pub(crate) fn acorn_offset(acorn: AcornFrame) -> i32 {
    let t = f32::from(acorn.age) / f32::from(ACORN_TICKS);
    if acorn.gain {
        -(44.0 * t * (1.0 - t)).round() as i32
    } else {
        (20.0 * t * t + 10.0 * t).round() as i32
    }
}

pub(crate) fn grove_bounce(age: u16) -> i32 {
    let t = f32::from(age) / 60.0;
    -(11.0 * math::sin(t * 15.0).abs() * (1.0 - t).max(0.0).powi(2)).round() as i32
}

pub(crate) fn grove_petals(c: &mut Canvas, seed: u64, age: u16, card: crate::hud::Rect) {
    let mut rng = Rng::new(seed ^ 0x4752_4f56_45);
    let colors = [crate::palette::YELLOW, GRASS[4], crate::palette::BLOSSOM[4], CREAM];
    for i in 0..30 {
        let t = (f32::from(age) - rng.range(0.0, 24.0)) / 60.0;
        let start = rng.range(-0.67, 0.67);
        let drift = rng.range(-26.0, 26.0);
        let fall = rng.range(24.0, 86.0);
        let phase = rng.range(0.0, std::f32::consts::TAU);
        if !(0.0..1.25).contains(&t) {
            continue;
        }
        let x = card.x + card.w / 2 + (start * card.w as f32 + drift * t + 7.0 * math::sin(phase + t * 5.0)) as i32;
        let y = card.y - 14 + (fall * t + 27.0 * t * t) as i32;
        let color = colors[i % colors.len()];
        let alpha = ((1.25 - t) * 4.0).min(1.0);
        if x <= card.x + 4 || x >= card.x + card.w - 5 || y < card.y {
            let flip = if math::sin(phase + t * 11.0) < 0.0 { -1 } else { 1 };
            c.rect_blend(x, y, 2, 1, color, alpha);
            c.rect_blend(x + flip, y + 1, 2, 1, color, alpha);
            c.blend(x + flip, y + 2, color, alpha);
        }
    }
}

pub(crate) fn trail_iris(c: &mut Canvas, age: u16) {
    let radius = if age < WALK_MAP_TICKS {
        f32::from(WALK_MAP_TICKS - age) / f32::from(WALK_MAP_TICKS - WALK_HOP_TICKS)
    } else {
        f32::from(age - WALK_MAP_TICKS) / f32::from(WALK_TICKS - WALK_MAP_TICKS)
    };
    if radius >= 1.0 {
        return;
    }
    let (w, h) = (c.w as i32, c.h as i32);
    let (cx, cy) = (w / 2, h / 2);
    let radius = radius * math::sqrt((cx * cx + cy * cy) as f32);
    let color = crate::palette::FOREST[0];
    for y in 0..h {
        let dy = y - cy;
        let span = math::sqrt((radius * radius - (dy * dy) as f32).max(0.0)) as i32;
        let left = (cx - span).max(0);
        let right = (cx + span).min(w);
        c.rect(0, y, left, 1, color);
        c.rect(right, y, w - right, 1, color);
    }
}
