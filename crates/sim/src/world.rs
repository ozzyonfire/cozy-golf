//! The deterministic world: `step(input) -> events`, one fixed 60 Hz tick at a time.
//! Same hole + clubs + seed + inputs ⇒ same result, on every platform.

use crate::content::{Club, Hole, Surface};
use crate::math::{self, V3};
use crate::rng::{Rng, hash_str};
use serde::{Deserialize, Serialize};

pub const TICK_HZ: u32 = 60;
pub const DT: f32 = 1.0 / TICK_HZ as f32;

// Physics tuning. World unit = 1 tile.
pub const GRAVITY: f32 = 10.0;
pub const AIR_DRAG: f32 = 0.12;
pub const WIND_ACCEL: f32 = 0.8;
/// Fraction of slope gravity a rolling (not sliding) ball feels: 5/7.
pub const ROLL_SLOPE: f32 = 5.0 / 7.0;
/// Below this into-ground speed a bounce turns into a roll.
pub const MIN_BOUNCE: f32 = 1.0;
pub const REST_SPEED: f32 = 0.05;
pub const CUP_RADIUS: f32 = 0.16;
pub const CUP_MAX_ROLL_SPEED: f32 = 2.2;
pub const CUP_MAX_LAND_SPEED: f32 = 2.2;
/// Safety valve: any shot settles after this many ticks.
pub const MAX_SHOT_TICKS: u32 = TICK_HZ * 20;
/// A full miss (`accuracy` ±1) starts this many degrees off line...
pub const MISS_AIM_DEG: f32 = 6.0;
/// ...curves further that way in flight (sideways accel, units/s²)...
pub const MISS_CURVE: f32 = 1.8;
/// ...and loses this fraction of club speed.
pub const MISS_SPEED_LOSS: f32 = 0.12;

/// The only input the hole physics accepts. `aim_deg` is in world space: 0° = +x, 90° = +y.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Swing {
    pub club: String,
    pub aim_deg: f32,
    pub power: f32,
    /// Strike quality from the swing meter: 0 = pure, -1 = full hook (early,
    /// curves left of the line of travel), +1 = full slice (late, curves right).
    #[serde(default, skip_serializing_if = "is_zero")]
    pub accuracy: f32,
}

fn is_zero(v: &f32) -> bool {
    *v == 0.0
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Phase {
    Aiming,
    Moving,
    Holed,
}

#[derive(Clone, Copy, Debug, Serialize)]
pub struct Ball {
    pub pos: V3,
    pub vel: V3,
    pub airborne: bool,
}

#[derive(Clone, Debug, Serialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum Event {
    Swing { club: String, speed: f32 },
    Rejected { reason: String },
    Bounce { surface: Surface, at: V3 },
    Penalty { surface: Surface, at: V3, strokes: u32 },
    Rest { at: V3, surface: Surface },
    Holed { strokes: u32, par: u32 },
}

#[derive(Clone, Debug)]
pub struct World {
    pub hole: Hole,
    pub clubs: Vec<Club>,
    pub seed: u64,
    pub wind: V3,
    pub ball: Ball,
    pub phase: Phase,
    pub strokes: u32,
    pub tick: u64,
    pub shot_ticks: u32,
    pub last_rest: V3,
    /// Sideways acceleration of the current shot (from a mis-hit).
    pub curve: f32,
}

/// Machine-readable view of the state, for the driver / tests / agents.
#[derive(Clone, Debug, Serialize)]
pub struct Snapshot {
    pub hole: String,
    pub tick: u64,
    pub phase: Phase,
    pub strokes: u32,
    pub par: u32,
    pub ball: Ball,
    pub surface: Surface,
    pub wind: V3,
    pub dist_to_cup: f32,
}

#[derive(Clone, Copy, Debug, Serialize)]
pub struct PathPoint {
    pub pos: V3,
    pub airborne: bool,
}

/// Result of simulating one shot to completion on a copy of the world.
pub struct ShotSim {
    pub path: Vec<PathPoint>,
    pub events: Vec<Event>,
    pub end: World,
}

impl ShotSim {
    /// Where the shot first meets the ground: touchdown for lofted shots, the
    /// stopping point for putts, the splash point for hazards, the cup if holed.
    pub fn contact(&self) -> Option<V3> {
        self.events.iter().find_map(|e| match e {
            Event::Bounce { at, .. } | Event::Penalty { at, .. } | Event::Rest { at, .. } => Some(*at),
            Event::Holed { .. } => Some(self.end.hole.cup),
            _ => None,
        })
    }
}

impl World {
    pub fn new(hole: Hole, clubs: Vec<Club>, seed: u64) -> World {
        let wind = hole.wind.unwrap_or_else(|| {
            let mut rng = Rng::new(seed ^ hash_str(&hole.name));
            let a = rng.range(0.0, std::f32::consts::TAU);
            let s = rng.range(0.0, 1.5);
            V3::new(math::cos(a) * s, math::sin(a) * s, 0.0)
        });
        let tee = hole.tee;
        World {
            hole,
            clubs,
            seed,
            wind,
            ball: Ball { pos: tee, vel: V3::ZERO, airborne: false },
            phase: Phase::Aiming,
            strokes: 0,
            tick: 0,
            shot_ticks: 0,
            last_rest: tee,
            curve: 0.0,
        }
    }

    pub fn club(&self, id: &str) -> Option<&Club> {
        self.clubs.iter().find(|c| c.id == id)
    }

    /// World-space angle from the ball to the cup.
    pub fn aim_to_cup_deg(&self) -> f32 {
        let d = self.hole.cup - self.ball.pos;
        math::deg(math::atan2(d.y, d.x))
    }

    pub fn snapshot(&self) -> Snapshot {
        Snapshot {
            hole: self.hole.name.clone(),
            tick: self.tick,
            phase: self.phase,
            strokes: self.strokes,
            par: self.hole.par,
            ball: self.ball,
            surface: self.hole.surface_at(self.ball.pos.x, self.ball.pos.y),
            wind: self.wind,
            dist_to_cup: self.ball.pos.dist_xy(self.hole.cup),
        }
    }

    /// Advance exactly one tick. A swing is only accepted while `Aiming`.
    pub fn step(&mut self, input: Option<&Swing>) -> Vec<Event> {
        self.tick += 1;
        let mut ev = Vec::new();
        match self.phase {
            Phase::Aiming => {
                if let Some(s) = input {
                    self.launch(s, &mut ev);
                }
            }
            Phase::Moving => {
                self.shot_ticks += 1;
                if self.shot_ticks > MAX_SHOT_TICKS {
                    self.rest(&mut ev);
                } else if self.ball.airborne {
                    self.fly(&mut ev);
                } else {
                    self.roll(&mut ev);
                }
            }
            Phase::Holed => {}
        }
        ev
    }

    /// Play a swing to completion on a clone. Used for aim previews and search.
    pub fn simulate(&self, swing: &Swing) -> ShotSim {
        let mut w = self.clone();
        let mut path = vec![PathPoint { pos: w.ball.pos, airborne: false }];
        let mut events = w.step(Some(swing));
        while w.phase == Phase::Moving {
            events.extend(w.step(None));
            path.push(PathPoint { pos: w.ball.pos, airborne: w.ball.airborne });
        }
        ShotSim { path, events, end: w }
    }

    /// How far (from the ball, horizontally) a shot first reaches the ground:
    /// the landing point for lofted clubs, the resting point for putts.
    pub fn reach(&self, swing: &Swing) -> f32 {
        self.simulate(swing).contact().map_or(0.0, |p| p.dist_xy(self.ball.pos))
    }

    /// The power (0..1) whose pure strike reaches `dist`, by bisection on
    /// `reach`. Clamps to full power when `dist` is out of range.
    pub fn power_for(&self, club: &str, aim_deg: f32, dist: f32) -> f32 {
        let at = |power: f32| self.reach(&Swing { club: club.into(), aim_deg, power, accuracy: 0.0 });
        if at(1.0) <= dist {
            return 1.0;
        }
        let (mut lo, mut hi) = (0.0f32, 1.0f32);
        for _ in 0..16 {
            let mid = (lo + hi) / 2.0;
            if at(mid) < dist { lo = mid } else { hi = mid }
        }
        (lo + hi) / 2.0
    }

    fn launch(&mut self, s: &Swing, ev: &mut Vec<Event>) {
        let Some(club) = self.club(&s.club).cloned() else {
            let have: Vec<_> = self.clubs.iter().map(|c| c.id.as_str()).collect();
            ev.push(Event::Rejected { reason: format!("unknown club '{}' (have: {})", s.club, have.join(", ")) });
            return;
        };
        if !(s.power.is_finite() && s.aim_deg.is_finite() && s.accuracy.is_finite()) {
            ev.push(Event::Rejected { reason: "power, aim_deg and accuracy must be finite".into() });
            return;
        }
        let miss = s.accuracy.clamp(-1.0, 1.0);
        let is_putter = club.launch_deg == 0.0;
        let tight_lie = !is_putter
            && self.hole.surface_at(self.ball.pos.x, self.ball.pos.y) == Surface::Green;
        // A lofted club nips the ball up off the close-cut turf.
        let lie_speed = if tight_lie { 0.65 } else { 1.0 };
        let loft = if tight_lie { club.launch_deg.max(38.0) } else { club.launch_deg };
        let speed = club.speed * lie_speed * s.power.clamp(0.0, 1.0) * (1.0 - MISS_SPEED_LOSS * miss.abs());
        // Positive angles turn clockwise on screen (+x toward +y), i.e. right of the line.
        let aim_error = if is_putter { MISS_AIM_DEG * 0.5 } else { MISS_AIM_DEG };
        let (a, th) = (math::rad(s.aim_deg + miss * aim_error), math::rad(loft));
        self.curve = miss * MISS_CURVE;
        let horiz = speed * math::cos(th);
        self.ball.vel = V3::new(math::cos(a) * horiz, math::sin(a) * horiz, speed * math::sin(th));
        self.ball.airborne = self.ball.vel.z > 0.0;
        self.last_rest = self.ball.pos;
        self.strokes += 1;
        self.shot_ticks = 0;
        self.phase = Phase::Moving;
        ev.push(Event::Swing { club: club.id, speed });
    }

    fn fly(&mut self, ev: &mut Vec<Event>) {
        let mut v = self.ball.vel;
        v.z -= GRAVITY * DT;
        let h = math::sqrt(v.x * v.x + v.y * v.y);
        if self.curve != 0.0 && h > 1e-3 {
            // Right of travel is (-vy, vx) with y pointing down the screen.
            let (rx, ry) = (-v.y / h, v.x / h);
            v.x += rx * self.curve * DT;
            v.y += ry * self.curve * DT;
        }
        v.x += (self.wind.x * WIND_ACCEL - v.x * AIR_DRAG) * DT;
        v.y += (self.wind.y * WIND_ACCEL - v.y * AIR_DRAG) * DT;
        let mut p = self.ball.pos + v * DT;
        let ground = self.hole.ground(p.x, p.y);
        if p.z > ground {
            self.ball.pos = p;
            self.ball.vel = v;
            return;
        }

        // Touchdown.
        p.z = ground;
        self.ball.pos = p;
        let surface = self.hole.surface_at(p.x, p.y);
        if surface.params().hazard {
            return self.penalty(surface, p, ev);
        }
        if p.dist_xy(self.hole.cup) < CUP_RADIUS && v.len() < CUP_MAX_LAND_SPEED {
            return self.holed(ev);
        }
        let n = self.hole.normal(p.x, p.y);
        let vn = v.dot(n);
        if vn < 0.0 {
            let sp = surface.params();
            let normal_part = n * vn;
            v = (v - normal_part) * sp.bounce_keep - normal_part * sp.restitution;
        }
        ev.push(Event::Bounce { surface, at: p });
        if v.dot(n) < MIN_BOUNCE {
            self.ball.airborne = false;
            v.z = 0.0;
        }
        self.ball.vel = v;
    }

    fn roll(&mut self, ev: &mut Vec<Event>) {
        let p = self.ball.pos;
        let (_, gx, gy) = self.hole.ground_grad(p.x, p.y);
        let friction = self.hole.surface_at(p.x, p.y).params().roll_friction;

        let mut vx = self.ball.vel.x - GRAVITY * ROLL_SLOPE * gx * DT;
        let mut vy = self.ball.vel.y - GRAVITY * ROLL_SLOPE * gy * DT;
        let s = math::sqrt(vx * vx + vy * vy);
        let dec = friction * DT;
        if s <= dec {
            vx = 0.0;
            vy = 0.0;
        } else {
            let k = (s - dec) / s;
            vx *= k;
            vy *= k;
        }
        let np = self.hole.on_ground(p.x + vx * DT, p.y + vy * DT);
        self.ball.pos = np;
        self.ball.vel = V3::new(vx, vy, 0.0);

        let surface = self.hole.surface_at(np.x, np.y);
        if surface.params().hazard {
            return self.penalty(surface, np, ev);
        }
        let speed = self.ball.vel.len_xy();
        if np.dist_xy(self.hole.cup) < CUP_RADIUS && speed < CUP_MAX_ROLL_SPEED {
            return self.holed(ev);
        }
        let (_, gx, gy) = self.hole.ground_grad(np.x, np.y);
        let slope_pull = GRAVITY * ROLL_SLOPE * math::sqrt(gx * gx + gy * gy);
        if speed < REST_SPEED && slope_pull < surface.params().roll_friction {
            self.rest(ev);
        }
    }

    fn rest(&mut self, ev: &mut Vec<Event>) {
        self.ball.vel = V3::ZERO;
        self.ball.airborne = false;
        self.ball.pos = self.hole.on_ground(self.ball.pos.x, self.ball.pos.y);
        self.phase = Phase::Aiming;
        let surface = self.hole.surface_at(self.ball.pos.x, self.ball.pos.y);
        ev.push(Event::Rest { at: self.ball.pos, surface });
    }

    fn penalty(&mut self, surface: Surface, at: V3, ev: &mut Vec<Event>) {
        self.strokes += 1;
        self.ball = Ball { pos: self.last_rest, vel: V3::ZERO, airborne: false };
        self.phase = Phase::Aiming;
        ev.push(Event::Penalty { surface, at, strokes: self.strokes });
    }

    fn holed(&mut self, ev: &mut Vec<Event>) {
        self.ball = Ball { pos: self.hole.cup, vel: V3::ZERO, airborne: false };
        self.phase = Phase::Holed;
        ev.push(Event::Holed { strokes: self.strokes, par: self.hole.par });
    }
}

pub fn score_name(strokes: u32, par: u32) -> String {
    if strokes == 1 {
        return "Hole in one!".into();
    }
    match strokes as i64 - par as i64 {
        ..=-3 => "Albatross!".into(),
        -2 => "Eagle!".into(),
        -1 => "Birdie!".into(),
        0 => "Par".into(),
        1 => "Bogey".into(),
        2 => "Double bogey".into(),
        n => format!("+{n}"),
    }
}
