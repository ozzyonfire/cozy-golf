//! Juice: particles and the ball trail. Driven only by sim events + ticks with
//! its own seeded RNG, so effects are deterministic and show up in driver frames.

use crate::palette::{GRASS, PUTTING, SAND, WATER, WHITE, YELLOW, PINK, LAVENDER, SHADOW};
use crate::raster::Canvas;
use crate::{Camera, Rgba, snap};
use golf_sim::rng::Rng;
use golf_sim::{DT, Event, Phase, Surface, V3, World, math};

#[derive(Clone)]
struct Particle {
    pos: V3,
    vel: V3,
    life: u16,
    max: u16,
    color: Rgba,
    ring: bool,
}

pub struct Fx {
    parts: Vec<Particle>,
    trail: Vec<V3>,
    rng: Rng,
}

impl Default for Fx {
    fn default() -> Self {
        Fx { parts: Vec::new(), trail: Vec::new(), rng: Rng::new(0xF00D) }
    }
}

fn surface_colors(s: Surface) -> &'static [Rgba] {
    match s {
        Surface::Sand => &SAND[1..5],
        Surface::Green => &PUTTING[1..5],
        Surface::Rough | Surface::OutOfBounds => &GRASS[1..5],
        _ => &GRASS[2..6],
    }
}

impl Fx {
    fn burst(&mut self, at: V3, colors: &[Rgba], n: usize, speed: f32, up: f32) {
        for _ in 0..n {
            let a = self.rng.range(0.0, std::f32::consts::TAU);
            let s = self.rng.range(0.3, 1.0) * speed;
            let vel = V3::new(math::cos(a) * s, math::sin(a) * s, self.rng.range(0.5, 1.0) * up);
            let color = colors[(self.rng.next_f32() * colors.len() as f32) as usize % colors.len()];
            let max = 30 + (self.rng.next_f32() * 30.0) as u16;
            self.parts.push(Particle { pos: at, vel, life: 0, max, color, ring: false });
        }
    }

    pub fn on_step(&mut self, world: &World, events: &[Event]) {
        for e in events {
            match e {
                Event::Swing { .. } => {
                    let p = world.last_rest;
                    let s = world.hole.surface_at(p.x, p.y);
                    let n = if s == Surface::Sand { 18 } else { 7 };
                    self.burst(p, surface_colors(s), n, 1.6, 3.0);
                }
                Event::Bounce { surface, at } => {
                    let speed = world.ball.vel.len();
                    let n = ((2.0 + speed * 0.7) as usize).min(12) * if *surface == Surface::Sand { 3 } else { 1 };
                    self.burst(*at, surface_colors(*surface), n, 0.8 + speed * 0.12, 2.0 + speed * 0.2);
                }
                Event::Penalty { surface: Surface::Water, at, .. } => {
                    for k in 0..3 {
                        self.parts.push(Particle { pos: *at, vel: V3::ZERO, life: k * 12, max: 50 + k * 12, color: WATER[5], ring: true });
                    }
                    self.burst(*at, &[WATER[4], WATER[5], WHITE, WHITE], 30, 1.6, 6.0);
                    self.burst(*at, &[WHITE, WATER[5]], 10, 0.4, 8.0);
                }
                Event::Penalty { at, .. } => self.burst(*at, &GRASS[1..4], 12, 1.2, 3.0),
                Event::Holed { .. } => {
                    let cup = world.hole.cup;
                    self.burst(cup, &[YELLOW, WHITE, PINK, LAVENDER], 28, 1.6, 6.0);
                }
                _ => {}
            }
        }

        for p in &mut self.parts {
            p.life += 1;
            if p.ring {
                continue;
            }
            p.vel.z -= 9.0 * DT;
            p.pos += p.vel * DT;
            let g = world.hole.ground(p.pos.x, p.pos.y);
            if p.pos.z < g {
                p.pos.z = g;
                p.vel = V3::ZERO;
            }
        }
        self.parts.retain(|p| p.life < p.max);

        if world.phase == Phase::Moving && world.ball.airborne {
            self.trail.push(world.ball.pos);
            if self.trail.len() > 14 {
                self.trail.remove(0);
            }
        } else if !self.trail.is_empty() {
            self.trail.remove(0);
        }
    }

    pub fn draw(&self, c: &mut Canvas, cam: &Camera, lift: f32) {
        let n = self.trail.len();
        for (k, p) in self.trail.iter().enumerate() {
            let (x, y) = snap(cam.project(*p + V3::new(0.0, 0.0, lift)));
            c.blend(x as i32, y as i32, WHITE, (k + 1) as f32 / n as f32 * 0.6);
        }
        for p in &self.parts {
            let (x, y) = snap(cam.project(p.pos));
            let fade = 1.0 - p.life as f32 / p.max as f32;
            if p.ring {
                let r = 2.5 + p.life as f32 * 0.22;
                c.ellipse_ring((x, y), r, r * 0.75, p.color, fade.min(0.9));
            } else {
                c.blend(x as i32, y as i32, p.color, (fade * 2.0).min(1.0));
                if p.vel.z != 0.0 {
                    c.blend(x as i32, y as i32 + 1, SHADOW, 0.15 * fade);
                }
            }
        }
    }
}
