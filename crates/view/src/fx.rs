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
