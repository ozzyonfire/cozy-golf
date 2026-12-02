//! The deterministic world: `step(input) -> events`, one fixed 60 Hz tick at a time.
//! Same hole + clubs + seed + inputs ⇒ same result, on every platform.

use crate::content::CaddiePerk;
use crate::relief::{Pending, ReliefChoice, ReliefOptions, ReliefReason, ReliefTaken};
use crate::content::{Club, ClubTuning, Hole, ItemEffect, Relic, Surface};
use crate::lie::{Stance, StanceSlope};
use crate::math::{self, V3};
use crate::meter::Meter;
use crate::rng::{Rng, hash_str};
use crate::trees::TreeHit;
use serde::{Deserialize, Serialize};

pub const TICK_HZ: u32 = 60;
pub const DT: f32 = 1.0 / TICK_HZ as f32;

// Physics tuning. World unit = 1 tile.
pub const GRAVITY: f32 = 10.0;
pub const AIR_DRAG: f32 = 0.12;
pub const WIND_ACCEL: f32 = 0.8;
pub const SEEDED_WIND_MAX: f32 = 1.5;
/// Fraction of slope gravity a rolling (not sliding) ball feels: 5/7.
pub const ROLL_SLOPE: f32 = 5.0 / 7.0;
/// Below this into-ground speed a bounce turns into a roll.
pub const MIN_BOUNCE: f32 = 0.90;
pub const REST_SPEED: f32 = 0.05;
pub const CUP_RADIUS: f32 = 0.16;
pub const CUP_MAX_ROLL_SPEED: f32 = 0.65;
const PUTT_PACE: f32 = 0.04;
const CUP_ROLL_RADIUS: f32 = 0.012;
pub const CUP_MAX_LAND_SPEED: f32 = 2.2;
/// Safety valve: any shot settles after this many ticks.
pub const MAX_SHOT_TICKS: u32 = TICK_HZ * 20;
/// A full miss (`accuracy` ±1) starts this many degrees off line...
pub const MISS_AIM_DEG: f32 = 5.5;
/// ...curves further that way in flight (sideways accel, units/s²)...
pub const MISS_CURVE: f32 = 1.35;
/// ...and loses this fraction of club speed.
pub const MISS_SPEED_LOSS: f32 = 0.12;
const SIDE_SPIN_CURVE: f32 = 1.2;
/// Sideways kick on the first bounce, as a fraction of the landing speed.
const SIDE_SPIN_KICK: f32 = 0.03;
/// Swallow Feather multiplies how far side spin bends a shot.
const SHAPING_RELIC_SCALE: f32 = 1.7;
/// Club speed whose full side spin bends at the base rate (the 5-iron).
const SHAPE_REFERENCE_SPEED: f32 = 13.0;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ShotType {
    #[default]
    Normal,
    Punch,
    Flop,
}

impl ShotType {
    pub const ALL: [Self; 3] = [Self::Normal, Self::Punch, Self::Flop];

    pub fn is_normal(&self) -> bool {
        *self == Self::Normal
    }

    pub fn for_loft(self, loft: f32) -> Self {
        if loft == 0.0 || (self == Self::Flop && loft < 40.0) {
            Self::Normal
        } else {
            self
        }
    }
}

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
    #[serde(default, skip_serializing_if = "Spin::is_zero")]
    pub spin: Spin,
    #[serde(default, rename = "shot", skip_serializing_if = "ShotType::is_normal")]
    pub shot_type: ShotType,
}

/// Spin on the ball. Positive top rolls forward; positive side curves right
/// of travel (fade/slice spin). Each axis takes values from -1 to 1. The HUD
/// sets it from a strike point, where striking right of centre gives
/// negative side (a draw), as in real golf.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Spin {
    #[serde(skip_serializing_if = "is_zero")]
    pub top: f32,
    #[serde(skip_serializing_if = "is_zero")]
    pub side: f32,
}

impl Spin {
    pub const NONE: Self = Self { top: 0.0, side: 0.0 };

    pub fn is_zero(&self) -> bool {
        *self == Self::NONE
    }

    /// Keep the requested point within the face of the ball.
    pub fn on_ball(self) -> Self {
        let top = self.top.clamp(-1.0, 1.0);
        let side = self.side.clamp(-1.0, 1.0);
        let radius = math::sqrt(top * top + side * side).max(1.0);
        Self { top: top / radius, side: side / radius }
    }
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
    Relief,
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
    Relic { rule: Relic, at: V3 },
    Bounce { surface: Surface, at: V3 },
    Tree { at: V3, kind: TreeHit },
    Penalty { surface: Surface, at: V3, strokes: u32 },
    Relief(ReliefTaken),
    Rest { at: V3, surface: Surface },
    Holed { strokes: u32, par: u32 },
    GoalAchieved,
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
    /// Sideways acceleration of the current shot (from spin and mis-hit).
    pub curve: f32,
    spin: Spin,
    shot_type: ShotType,
    flight_gravity: f32,
    tuning: Vec<(String, ClubTuning)>,
    relics: Vec<Relic>,
    dry_raincap: bool,
    caddie_perk: Option<CaddiePerk>,
    putted: bool,
    first_putt_grip: bool,
    water_skip_used: bool,
    mulligan_used: bool,
    soft_bounce_used: bool,
    roll_scale: f32,
    tree_rng: Rng,
    pub(crate) relief: Option<Pending>,
    pub(crate) legacy_penalties: bool,
    water_entry: Option<V3>,
    shot_item: Option<ItemEffect>,
    pub(crate) previous_shot: Option<ShotStart>,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub(crate) struct ShotStart {
    at: V3,
    strokes: u32,
    water_skip_used: bool,
    mulligan_used: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    putted: bool,
}

/// The physics state needed between shots. The caller supplies the hole and
/// loadout, which are reconstructed from content.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RestState {
    pub seed: u64,
    ball: V3,
    phase: Phase,
    strokes: u32,
    wind: V3,
    tick: u64,
    last_rest: V3,
    relief: Option<Pending>,
    legacy_penalties: bool,
    shot_item: Option<ItemEffect>,
    previous_shot: Option<ShotStart>,
    water_skip_used: bool,
    mulligan_used: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    putted: bool,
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
    #[serde(skip_serializing_if = "Option::is_none")]
    pub relief: Option<ReliefOptions>,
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
    /// First ground or obstacle contact, or the stopping point for a putt.
    pub fn contact(&self) -> Option<V3> {
        aim_contact(&self.events, self.end.hole.cup, ShotType::Normal).map(|(p, _)| p)
    }

    /// The target ring. A punch aims for the finish after rollout.
    pub fn aim_point(&self) -> Option<V3> {
        aim_contact(&self.events, self.end.hole.cup, self.end.shot_type).map(|(p, _)| p)
    }

    pub fn tree_contact(&self) -> Option<TreeHit> {
        aim_contact(&self.events, self.end.hole.cup, self.end.shot_type).and_then(|(_, tree)| tree)
    }
}

fn aim_contact(events: &[Event], cup: V3, shot_type: ShotType) -> Option<(V3, Option<TreeHit>)> {
    events.iter().find_map(|e| match e {
        Event::Bounce { at, .. } if shot_type != ShotType::Punch => Some((*at, None)),
        Event::Relic { rule: Relic::WaterSkip, .. } if shot_type == ShotType::Punch => None,
        Event::Penalty { at, .. } | Event::Rest { at, .. } | Event::Relic { at, .. } => Some((*at, None)),
        Event::Tree { at, kind: kind @ (TreeHit::Trunk | TreeHit::Canopy) } => Some((*at, Some(*kind))),
        Event::Holed { .. } => Some((cup, None)),
        _ => None,
    })
}

impl World {
    pub fn rest_state(&self) -> Result<RestState, &'static str> {
        if self.phase == Phase::Moving {
            return Err("wait until the ball comes to rest");
        }
        Ok(RestState {
            seed: self.seed,
            ball: self.ball.pos,
            phase: self.phase,
            strokes: self.strokes,
            wind: self.wind,
            tick: self.tick,
            last_rest: self.last_rest,
            relief: self.relief,
            legacy_penalties: self.legacy_penalties,
            shot_item: self.shot_item,
            previous_shot: self.previous_shot,
            water_skip_used: self.water_skip_used,
            mulligan_used: self.mulligan_used,
            putted: self.putted,
        })
    }

    pub fn restore_rest(&mut self, state: RestState) -> Result<(), &'static str> {
        if state.phase == Phase::Moving || (state.phase == Phase::Relief) != state.relief.is_some() {
            return Err("invalid phase or relief data for a resting ball");
        }
        self.seed = state.seed;
        self.ball = Ball { pos: state.ball, vel: V3::ZERO, airborne: false };
        self.phase = state.phase;
        self.strokes = state.strokes;
        self.wind = state.wind;
        self.tick = state.tick;
        self.last_rest = state.last_rest;
        self.relief = state.relief;
        self.legacy_penalties = state.legacy_penalties;
        self.shot_item = state.shot_item;
        self.previous_shot = state.previous_shot;
        self.water_skip_used = state.water_skip_used;
        self.mulligan_used = state.mulligan_used;
        self.putted = state.putted;
        Ok(())
    }

    pub fn new(hole: Hole, clubs: Vec<Club>, seed: u64) -> World {
        let wind = hole.wind.unwrap_or_else(|| {
            let mut rng = Rng::new(seed ^ hash_str(&hole.name));
            let a = rng.range(0.0, std::f32::consts::TAU);
            let s = rng.range(0.0, SEEDED_WIND_MAX);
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
            spin: Spin::NONE,
            shot_type: ShotType::Normal,
            flight_gravity: GRAVITY,
            tuning: Vec::new(),
            relics: Vec::new(),
            dry_raincap: false,
            caddie_perk: None,
            putted: false,
            first_putt_grip: false,
            water_skip_used: false,
            mulligan_used: false,
            soft_bounce_used: false,
            roll_scale: 1.0,
            tree_rng: Rng::new(seed ^ 0x7472_6565),
            relief: None,
            legacy_penalties: false,
            water_entry: None,
            shot_item: None,
            previous_shot: None,
        }
    }

    /// Replay formats recorded before choice-based relief use immediate replay.
    pub fn with_legacy_penalties(mut self, legacy: bool) -> Self {
        self.legacy_penalties = legacy;
        self
    }

    pub(crate) fn with_upgrades(
        mut self,
        tuning: Vec<(String, ClubTuning)>,
        relics: Vec<Relic>,
    ) -> Self {
        if relics.contains(&Relic::CalmWind) {
            self.wind = self.wind * 0.5;
        }
        if relics.contains(&Relic::CarryFastGreens) {
            self.hole.speed_up_green(1.25);
        }
        self.tuning = tuning;
        self.relics = relics;
        self
    }

    pub(crate) fn set_caddie_perk(&mut self, perk: Option<CaddiePerk>) {
        self.caddie_perk = perk;
    }

    pub(crate) fn with_dry_raincap(mut self, enabled: bool) -> Self {
        self.dry_raincap = enabled;
        self
    }

    pub fn relic_available(&self, rule: Relic) -> bool {
        self.relics.contains(&rule)
            && match rule {
                Relic::WaterSkip => !self.water_skip_used,
                Relic::Mulligan => !self.mulligan_used,
                _ => true,
            }
    }

    pub fn club(&self, id: &str) -> Option<&Club> {
        self.clubs.iter().find(|c| c.id == id)
    }

    pub fn surface(&self) -> Surface {
        self.hole.surface_at(self.ball.pos.x, self.ball.pos.y)
    }

    /// Height available for a shot under the branches at the current lie.
    pub fn branch_clearance(&self) -> Option<f32> {
        self.hole.trees.ceiling(self.ball.pos)
    }

    pub fn shot_item(&self) -> Option<ItemEffect> {
        self.shot_item
    }

    pub fn shot_wind(&self) -> V3 {
        if self.shot_item == Some(ItemEffect::StillAir) {
            V3::ZERO
        } else {
            let wind = if let Some(CaddiePerk::Wind { scale }) = self.caddie_perk {
                self.wind * scale
            } else {
                self.wind
            };
            if self.relic_available(Relic::HeavyBall) { wind * 0.5 } else { wind }
        }
    }

    pub fn can_use_item(&self, effect: ItemEffect) -> Result<(), &'static str> {
        if self.phase != Phase::Aiming {
            return Err("Wait until the ball is ready");
        }
        if self.shot_item.is_some() {
            return Err("An item is already active");
        }
        match effect {
            ItemEffect::Mulligan if self.previous_shot.is_none() => Err("Take a shot first"),
            ItemEffect::SandRake if self.surface() != Surface::Sand => Err("Use from sand"),
            ItemEffect::LuckyTee if !matches!(self.surface(), Surface::Rough | Surface::SecondCut | Surface::ThickRough) => Err("Use from rough"),
            _ => Ok(()),
        }
    }

    /// Apply a validated inventory action outside the physics tick.
    pub fn use_item(&mut self, effect: ItemEffect) -> Result<(), &'static str> {
        self.can_use_item(effect)?;
        if effect == ItemEffect::Mulligan {
            if let Some(start) = self.previous_shot.take() {
                self.ball = Ball { pos: start.at, vel: V3::ZERO, airborne: false };
                self.last_rest = start.at;
                self.strokes = start.strokes;
                self.water_skip_used = start.water_skip_used;
                self.mulligan_used = start.mulligan_used;
                self.putted = start.putted;
                self.water_entry = None;
                self.shot_ticks = 0;
                self.curve = 0.0;
            }
        } else {
            self.shot_item = Some(effect);
        }
        Ok(())
    }

    pub fn stance(&self, loft: f32, aim_deg: f32, shot_type: ShotType) -> Stance {
        let surface = match (self.shot_item, self.surface()) {
            (Some(ItemEffect::SandRake), Surface::Sand)
            | (Some(ItemEffect::LuckyTee), Surface::Rough | Surface::SecondCut | Surface::ThickRough) => Surface::Fairway,
            (_, Surface::Sand | Surface::ThickRough) if self.caddie_perk == Some(CaddiePerk::RoughLie) => Surface::Rough,
            (_, surface) => surface,
        };
        let (_, gx, gy) = self.hole.ground_grad(self.ball.pos.x, self.ball.pos.y);
        let slope = StanceSlope::from_gradient(gx, gy, aim_deg);
        let shot_type = shot_type.for_loft(loft);
        let mut lie = surface.shot_lie(loft, shot_type).with_slope(slope, loft, shot_type);
        if loft > 0.0 && self.relic_available(Relic::CarryFastGreens) {
            lie.distance *= 1.15;
        }
        Stance { surface, slope, lie }
    }

    pub fn swing_meter(&self, club: &Club, aim_deg: f32, shot_type: ShotType) -> Meter {
        if club.launch_deg == 0.0 {
            Meter::putt()
        } else {
            Meter::start_with(self.stance(club.launch_deg, aim_deg, shot_type).lie.window)
        }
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
            surface: self.surface(),
            wind: self.shot_wind(),
            dist_to_cup: self.ball.pos.dist_xy(self.hole.cup),
            relief: self.relief_options(self.default_relief_distance()),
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
                if self.phase != Phase::Moving {
                    self.shot_item = None;
                }
            }
            Phase::Relief | Phase::Holed => {}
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

    /// Probe the same target point as a full preview without storing a path.
    pub(crate) fn probe_aim(&self, swing: &Swing) -> Option<(V3, Option<TreeHit>)> {
        let mut probe = self.clone();
        probe.step(Some(swing));
        while probe.phase == Phase::Moving {
            let events = probe.step(None);
            if let Some(contact) = aim_contact(&events, probe.hole.cup, probe.shot_type) {
                return Some(contact);
            }
        }
        None
    }

    /// Distance to the aim contact, and whether a tree, water or out of
    /// bounds cut the shot short rather than the ground.
    pub(crate) fn probe_blocked(&self, swing: &Swing) -> Option<(f32, bool)> {
        let mut probe = self.clone();
        probe.step(Some(swing));
        while probe.phase == Phase::Moving {
            let events = probe.step(None);
            if let Some((at, tree)) = aim_contact(&events, probe.hole.cup, probe.shot_type) {
                let hazard = events.iter().any(|e| matches!(e, Event::Penalty { .. }));
                return Some((at.dist_xy(self.ball.pos), tree.is_some() || hazard));
            }
        }
        None
    }

    /// Horizontal distance to the preview ring.
    pub fn reach(&self, swing: &Swing) -> f32 {
        self.probe_aim(swing).map_or(0.0, |(p, _)| p.dist_xy(self.ball.pos))
    }

    /// Solve for the preview ring's range. Tree impacts can make reach nonmonotonic,
    /// so sample additional power intervals when a probe finds a blocker.
    pub fn power_for(&self, club: &str, aim_deg: f32, dist: f32, spin: Spin, shot_type: ShotType) -> f32 {
        // A captured putt reports the cup, hiding both its true distance and
        // how fast it would have gone through. Solve against the free roll.
        let putter = self.club(club).is_some_and(|c| c.launch_deg == 0.0);
        let free_roll = putter.then(|| {
            let mut world = self.clone();
            world.hole.cup = V3::new(-1.0, -1.0, 0.0);
            world
        });
        let probe = free_roll.as_ref().unwrap_or(self);
        let cup_distance = self.ball.pos.dist_xy(self.hole.cup);
        let dist = if putter && dist > 0.0 && (dist - cup_distance).abs() < PUTT_PACE {
            dist + PUTT_PACE
        } else {
            dist
        };
        let mut swing = Swing { club: club.into(), aim_deg, power: 0.0, accuracy: 0.0, spin, shot_type };
        let mut best = (f32::INFINITY, false, 1.0_f32);
        let mut at = |power: f32| {
            swing.power = power;
            let (range, tree) = probe.probe_aim(&swing).map_or((0.0, None), |(p, tree)| {
                (p.dist_xy(self.ball.pos), tree)
            });
            let hit = tree.is_some();
            let candidate = ((range - dist).abs(), hit, power);
            if candidate < best {
                best = candidate;
            }
            (range, hit)
        };
        let (full, mut blocked) = at(1.0);
        if full > dist && !blocked {
            let (mut lo, mut hi) = (0.0_f32, 1.0_f32);
            for _ in 0..16 {
                let mid = (lo + hi) * 0.5;
                let (range, hit) = at(mid);
                if hit {
                    blocked = true;
                    break;
                }
                if range < dist { lo = mid } else { hi = mid }
            }
            if !blocked {
                return best.2;
            }
        }
        if blocked {
            let (mut lo, mut low_range) = (0.0, 0.0);
            for i in 1..=12 {
                let hi = i as f32 / 12.0;
                let (high_range, _) = at(hi);
                // Refine crossings in both directions. At a discontinuity the
                // closest of the tested powers wins, rather than the midpoint.
                if (low_range < dist) != (high_range < dist) {
                    let (mut a, mut b) = (lo, hi);
                    for _ in 0..12 {
                        let mid = (a + b) * 0.5;
                        if (at(mid).0 < dist) == (low_range < dist) { a = mid } else { b = mid }
                    }
                }
                (lo, low_range) = (hi, high_range);
            }
        }
        best.2
    }

    fn launch(&mut self, s: &Swing, ev: &mut Vec<Event>) {
        let Some(club) = self.club(&s.club).cloned() else {
            let have: Vec<_> = self.clubs.iter().map(|c| c.id.as_str()).collect();
            ev.push(Event::Rejected { reason: format!("unknown club '{}' (have: {})", s.club, have.join(", ")) });
            return;
        };
        if !(s.power.is_finite() && s.aim_deg.is_finite() && s.accuracy.is_finite()
            && s.spin.top.is_finite() && s.spin.side.is_finite())
        {
            ev.push(Event::Rejected { reason: "power, aim_deg, accuracy and spin must be finite".into() });
            return;
        }
        let tuning = self.tuning.iter().find(|(id, _)| *id == club.id)
            .map_or_else(ClubTuning::default, |(_, tuning)| *tuning);
        self.previous_shot = Some(ShotStart {
            at: self.ball.pos,
            strokes: self.strokes,
            water_skip_used: self.water_skip_used,
            mulligan_used: self.mulligan_used,
            putted: self.putted,
        });
        self.soft_bounce_used = false;
        let miss = s.accuracy.clamp(-1.0, 1.0);
        let is_putter = club.launch_deg == 0.0;
        self.first_putt_grip = is_putter && !self.putted && self.caddie_perk == Some(CaddiePerk::FirstPuttGrip);
        self.putted |= is_putter && self.caddie_perk == Some(CaddiePerk::FirstPuttGrip);
        self.shot_type = s.shot_type.for_loft(club.launch_deg);
        let lie = self.stance(club.launch_deg, s.aim_deg, self.shot_type).lie;
        let slope = lie.slope_effect;
        self.roll_scale = tuning.roll * slope.roll_friction_scale;
        if !is_putter && self.relic_available(Relic::HeavyBall) {
            self.roll_scale *= 1.35;
        }
        if self.shot_type == ShotType::Punch && self.relic_available(Relic::PunchRoll) {
            self.roll_scale *= 0.55;
        }
        let loft = lie.shot_angle(club.launch_deg, self.shot_type);
        let mut speed = lie.launch_speed(club.speed) * s.power.clamp(0.0, 1.0)
            * (1.0 - MISS_SPEED_LOSS * miss.abs());
        // Positive angles turn clockwise on screen (+x toward +y), i.e. right of the line.
        let aim_error = if is_putter { MISS_AIM_DEG * 0.5 } else { MISS_AIM_DEG };
        let direction_miss = if is_putter { miss } else { miss * (0.55 + 0.45 * miss.abs()) };
        let a = math::rad(s.aim_deg + slope.aim_delta_deg + direction_miss * aim_error * tuning.miss);
        let th = math::rad(loft);
        self.curve = direction_miss * MISS_CURVE * tuning.miss * lie.miss_curve;
        self.spin = Spin::NONE;
        self.flight_gravity = GRAVITY;
        if !is_putter && !s.spin.is_zero() {
            let loft_grip = (club.launch_deg / 48.0).clamp(0.25, 1.0);
            let grip = lie.spin_grip * loft_grip;
            let spin = s.spin.on_ball();
            // Lofted clubs grip for backspin. Side spin shapes the whole bag
            // alike, so longer, flatter flights bend the most.
            let shaping = if self.relic_available(Relic::ShotShaping) { SHAPING_RELIC_SCALE } else { 1.0 };
            // Faster clubs bend more over their longer flights.
            let pace = club.speed / SHAPE_REFERENCE_SPEED;
            let side_grip = lie.spin_grip * shaping * pace * pace;
            self.spin = Spin { top: spin.top * grip, side: spin.side * side_grip };
            if self.spin.top < 0.0 && self.relic_available(Relic::WetBackspin) {
                if self.hole.friction_scale(Surface::Fairway) > 1.0 {
                    self.spin.top = (self.spin.top * 1.35).max(-1.15);
                } else if self.dry_raincap {
                    self.spin.top = (self.spin.top * 1.25).max(-1.15);
                }
            }
            // Model lift from backspin and downward force from topspin.
            self.flight_gravity = GRAVITY * (1.0 + 0.10 * self.spin.top);
            self.curve += SIDE_SPIN_CURVE * self.spin.side;
        }
        let horiz = speed * math::cos(th);
        self.ball.vel = V3::new(math::cos(a) * horiz, math::sin(a) * horiz, speed * math::sin(th));
        // Lofted swings can catch the branches directly overhead. Low-loft
        // swings keep their normal launch and can escape underneath the crown.
        let branches = if self.shot_type != ShotType::Punch && club.launch_deg >= 23.0 {
            self.branch_clearance()
        } else {
            None
        };
        let mut clipped = None;
        if let Some(clearance) = branches {
            let max_up = math::sqrt(2.0 * self.flight_gravity * (clearance - 0.03).max(0.0));
            if self.ball.vel.z > max_up {
                self.ball.vel.x *= 0.62;
                self.ball.vel.y *= 0.62;
                self.ball.vel.z = max_up;
                speed = self.ball.vel.len();
                clipped = Some(self.ball.pos + V3::new(0.0, 0.0, clearance));
            }
        }
        self.ball.airborne = self.ball.vel.z > 0.0;
        self.last_rest = self.ball.pos;
        self.water_entry = None;
        self.strokes += 1;
        self.shot_ticks = 0;
        self.tree_rng = Rng::new(self.seed ^ (self.strokes as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15));
        self.phase = Phase::Moving;
        ev.push(Event::Swing { club: club.id, speed });
        if let Some(at) = clipped {
            ev.push(Event::Tree { at, kind: TreeHit::Branches });
        }
    }

    fn fly(&mut self, ev: &mut Vec<Event>) {
        let from = self.ball.pos;
        let mut v = self.ball.vel;
        v.z -= self.flight_gravity * DT;
        let h = math::sqrt(v.x * v.x + v.y * v.y);
        if self.curve != 0.0 && h > 1e-3 {
            // Right of travel is (-vy, vx) with y pointing down the screen.
            let (rx, ry) = (-v.y / h, v.x / h);
            v.x += rx * self.curve * DT;
            v.y += ry * self.curve * DT;
        }
        let mut wind_accel = if self.shot_type == ShotType::Punch { WIND_ACCEL * 0.35 } else { WIND_ACCEL };
        let wind = self.shot_wind();
        if wind != V3::ZERO {
            // Faster shots couple more strongly to the air. Relative airflow
            // is stronger into the wind than it is with the wind at the back.
            let speed_ratio = h / 8.5;
            let along = (v.x * wind.x + v.y * wind.y) / h.max(0.01);
            wind_accel *= (0.45 + 0.55 * speed_ratio * speed_ratio)
                * (1.0 - 0.22 * along).clamp(0.65, 1.45);
        }
        v.x += (wind.x * wind_accel - v.x * AIR_DRAG) * DT;
        v.y += (wind.y * wind_accel - v.y * AIR_DRAG) * DT;
        let mut p = self.ball.pos + v * DT;
        let ground = self.hole.ground(p.x, p.y);
        if self.collide_tree(p, v, ev) {
            self.track_water(from, self.ball.pos, None);
            return;
        }
        if p.z > ground {
            self.track_water(from, p, None);
            self.ball.pos = p;
            self.ball.vel = v;
            return;
        }

        // Touchdown.
        p.z = ground;
        self.ball.pos = p;
        let surface = self.hole.surface_at(p.x, p.y);
        self.track_water(from, p, Some(surface));
        if surface == Surface::Water && self.relic_available(Relic::WaterSkip) {
            self.water_skip_used = true;
            self.ball.vel = V3::new(v.x * 0.84, v.y * 0.84, (v.z.abs() * 0.45).max(3.2));
            ev.push(Event::Relic { rule: Relic::WaterSkip, at: p });
            return;
        }
        if surface.params().hazard {
            return self.penalty(surface, p, ev);
        }
        if p.dist_xy(self.hole.cup) < CUP_RADIUS && v.len() < CUP_MAX_LAND_SPEED {
            return self.holed(ev);
        }
        if self.shot_type == ShotType::Flop && self.relic_available(Relic::FlopStop) {
            ev.push(Event::Bounce { surface, at: p });
            return self.rest(ev);
        }
        let n = self.hole.normal(p.x, p.y);
        let vn = v.dot(n);
        if vn < 0.0 {
            let sp = surface.params();
            let normal_part = n * vn;
            let tangent = v - normal_part;
            // Shallow, fast landings skip farther across short grass.
            let skip = if matches!(surface, Surface::Tee | Surface::Fairway) && self.shot_type == ShotType::Normal {
                ((tangent.len() - 10.0) * 0.010).clamp(0.0, 0.055)
            } else {
                0.0
            };
            let mut keep = (sp.bounce_keep + skip) / self.roll_scale.max(1.0);
            let mut restitution = sp.restitution;
            match self.shot_type {
                ShotType::Normal => {}
                ShotType::Punch => {
                    keep *= 1.02;
                    restitution *= 0.65;
                }
                ShotType::Flop => {
                    keep *= 0.25;
                    restitution *= 0.25;
                }
            }
            if !self.soft_bounce_used
                && surface != Surface::Sand
                && self.relic_available(Relic::SoftBounce)
            {
                keep *= 0.55;
                restitution *= 0.55;
                self.soft_bounce_used = true;
            }
            if self.spin.top < 0.0 {
                keep *= 1.0 + 0.75 * self.spin.top;
                restitution *= 1.0 + 0.70 * self.spin.top;
            } else if self.spin.top > 0.0 {
                keep *= 1.0 + 0.16 * self.spin.top;
            }
            if self.shot_type == ShotType::Punch {
                keep = keep.min(4.0 / tangent.len().max(0.01));
            }
            // A clean, strongly spun wedge can pull back on a receptive green.
            if surface == Surface::Green && self.spin.top < -0.78 {
                let zip = ((-self.spin.top - 0.78) / 0.22).min(1.0);
                keep -= 0.15 * zip;
            }
            v = tangent * keep - normal_part * restitution;
            if self.spin.side != 0.0 {
                v += n.cross(tangent) * (SIDE_SPIN_KICK * self.spin.side.clamp(-1.0, 1.0));
            }
            if !self.spin.is_zero() {
                // Contact uses up most of the spin, and the shape ends with the
                // flight so the roll stays readable. Preserve the original miss curve.
                self.curve -= SIDE_SPIN_CURVE * self.spin.side;
                self.spin.top *= 0.25;
                self.spin.side = 0.0;
                self.flight_gravity = GRAVITY * (1.0 + 0.10 * self.spin.top);
            }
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
        let start_speed = self.ball.vel.len_xy();
        let (_, gx, gy) = self.hole.ground_grad(p.x, p.y);
        let friction = self.friction(self.hole.surface_at(p.x, p.y));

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
        let vel = V3::new(vx, vy, 0.0);
        let hit_tree = self.collide_tree(np, vel, ev);
        if !hit_tree {
            self.ball.pos = np;
            self.ball.vel = vel;
        }
        let np = self.ball.pos;
        let surface = self.hole.surface_at(np.x, np.y);
        self.track_water(p, np, Some(surface));
        if surface.params().hazard {
            return self.penalty(surface, np, ev);
        }
        let speed = self.ball.vel.len_xy();
        if !hit_tree && self.captures_roll(p, np, start_speed, speed) {
            return self.holed(ev);
        }
        let (_, gx, gy) = self.hole.ground_grad(np.x, np.y);
        let slope_pull = GRAVITY * ROLL_SLOPE * math::sqrt(gx * gx + gy * gy);
        if speed < REST_SPEED && slope_pull < self.friction(surface) {
            self.rest(ev);
        }
    }

    fn captures_roll(&self, from: V3, to: V3, start_speed: f32, end_speed: f32) -> bool {
        let line = (to - from).with_z(0.0);
        let to_cup = (self.hole.cup - from).with_z(0.0);
        // Use the closest point along the tick so a centered putt does not
        // skip the cup between updates.
        let t = (to_cup.dot(line) / line.dot(line).max(1e-12)).clamp(0.0, 1.0);
        let speed = start_speed + (end_speed - start_speed) * t;
        if speed >= CUP_MAX_ROLL_SPEED {
            return false;
        }
        // Dying putts can fall in off the edge. Fast putts need a cleaner line.
        let paced_speed = math::sqrt(2.0 * Surface::Green.params().roll_friction * PUTT_PACE);
        let slow = (1.0 - speed / paced_speed).clamp(0.0, 1.0);
        let radius = CUP_ROLL_RADIUS + 0.02 * slow * slow;
        to_cup.dist_xy(line * t) < radius
    }

    fn collide_tree(&mut self, to: V3, velocity: V3, ev: &mut Vec<Event>) -> bool {
        let from = self.ball.pos;
        let Some((t, kind, tree)) = self.hole.trees.hit(from, to) else { return false };
        let at = from + (to - from) * t;
        let ground = self.hole.ground(at.x, at.y);
        if at.z < ground - 0.04 {
            return false;
        }
        self.ball.pos = at.with_z(at.z.max(ground));
        if kind == TreeHit::Trunk {
            let radial = (at - tree.base).with_z(0.0);
            let normal = if radial.len_xy() > 1e-5 {
                radial.normalized()
            } else {
                // A vertical hit on the center has no radial direction.
                V3::new(-1.0, 0.0, 0.0)
            };
            let clear = (tree.trunk_radius() - radial.len_xy()).max(0.0) + 0.002;
            self.ball.pos += normal * clear;
            // The trunk kills forward momentum. Let the ball fall on the
            // near side with just enough recoil to clear the collision.
            let recoil = (0.6 + 0.045 * velocity.len()).min(1.1);
            self.ball.vel = (normal * recoil).with_z(-1.0);
        } else {
            let turn = self.tree_rng.range(-0.60, 0.60);
            let (c, s) = (math::cos(turn), math::sin(turn));
            let horizontal = velocity.with_z(0.0).normalized();
            let drift = (0.95 + 0.027 * velocity.len_xy()).min(1.4);
            self.ball.vel = V3::new(
                (horizontal.x * c - horizontal.y * s) * drift,
                (horizontal.x * s + horizontal.y * c) * drift,
                velocity.z.min(-2.0),
            );
            // Consume the entry so the next tick starts on the inside.
            self.ball.pos += (to - from).normalized() * 0.001;
        }
        ev.push(Event::Tree { at, kind });
        if !self.ball.airborne {
            let p = self.ball.pos;
            self.ball.pos = self.hole.on_ground(p.x, p.y);
            self.ball.vel.z = 0.0;
        }
        true
    }

    fn friction(&self, surface: Surface) -> f32 {
        let scale = match surface {
            Surface::Sand if self.relic_available(Relic::SandGlide) => 0.55,
            Surface::Green if self.first_putt_grip || self.relic_available(Relic::GreenGrip) => 1.45,
            _ => 1.0,
        };
        surface.params().roll_friction * self.roll_scale * scale * self.hole.friction_scale(surface)
    }

    fn rest(&mut self, ev: &mut Vec<Event>) {
        self.ball.vel = V3::ZERO;
        self.ball.airborne = false;
        self.ball.pos = self.hole.on_ground(self.ball.pos.x, self.ball.pos.y);
        let surface = self.surface();
        if !self.legacy_penalties && surface.params().hazard {
            return self.penalty(surface, self.ball.pos, ev);
        }
        self.phase = Phase::Aiming;
        ev.push(Event::Rest { at: self.ball.pos, surface });
    }

    // Track the last horizontal crossing even while airborne. Touchdown
    // can be well inside a pond after a high shot or a water skip.
    fn track_water(&mut self, from: V3, to: V3, surface: Option<Surface>) {
        if self.legacy_penalties {
            return;
        }
        let in_water = |p: V3| self.hole.surface_at(p.x, p.y) == Surface::Water;
        if !surface.map_or_else(|| in_water(to), |s| s == Surface::Water) {
            self.water_entry = None;
            return;
        }

        // Walk backward from the wet endpoint so the last crossing wins even
        // if this tick straddled a narrow strip of dry bank.
        let steps = (from.dist_xy(to) * 16.0).ceil().max(1.0) as u32;
        let mut hi = to;
        for i in 1..=steps {
            let mut lo = if i == steps { from } else { to + (from - to) * (i as f32 / steps as f32) };
            if in_water(lo) {
                hi = lo;
                continue;
            }
            for _ in 0..12 {
                let mid = (lo + hi) * 0.5;
                if in_water(mid) {
                    hi = mid;
                } else {
                    lo = mid;
                }
            }
            self.water_entry = Some(self.hole.on_ground(hi.x, hi.y));
            return;
        }
        // A tree impact or a water skip can start a segment already in water.
        self.water_entry.get_or_insert_with(|| self.hole.on_ground(from.x, from.y));
    }

    fn penalty(&mut self, surface: Surface, at: V3, ev: &mut Vec<Event>) {
        if self.relic_available(Relic::Mulligan) {
            self.mulligan_used = true;
            self.strokes -= 1;
            self.ball = Ball { pos: self.last_rest, vel: V3::ZERO, airborne: false };
            self.phase = Phase::Aiming;
            ev.push(Event::Relic { rule: Relic::Mulligan, at });
            return;
        }
        self.strokes += 1;
        ev.push(Event::Penalty { surface, at, strokes: self.strokes });
        if !self.legacy_penalties && surface == Surface::Water {
            let reference = self.water_entry.unwrap_or(at);
            self.ball = Ball { pos: at, vel: V3::ZERO, airborne: false };
            self.relief = Some(Pending { reason: ReliefReason::Water, reference });
            self.phase = Phase::Relief;
        } else {
            let reason = if surface == Surface::Water { ReliefReason::Water } else { ReliefReason::OutOfBounds };
            let event = self.finish_relief(reason, ReliefChoice::Replay, self.last_rest);
            if !self.legacy_penalties {
                ev.push(event);
            }
        }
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

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(row: &str, wind: [f32; 2], relics: Vec<Relic>) -> World {
        practice(row, wind, relics, 1.0)
    }

    fn practice(row: &str, wind: [f32; 2], relics: Vec<Relic>, fairway_friction: f32) -> World {
        let tee = row.find('T').unwrap();
        let cup = row.find('G').unwrap();
        let zeroes = "0".repeat(row.len());
        let data = serde_json::json!({
            "name": "Relic practice", "par": 3, "tee": [tee, 1], "cup": [cup, 1],
            "surface": [row, row, row], "height": [&zeroes, &zeroes, &zeroes], "wind": wind,
            "fairway_friction": fairway_friction,
        });
        let hole = Hole::parse("practice.json", &data.to_string()).unwrap();
        let clubs = crate::parse_clubs("clubs.json", include_str!("../../../content/clubs.json")).unwrap();
        World::new(hole, clubs, 1).with_upgrades(Vec::new(), relics)
    }

    fn shot(club: &str, power: f32) -> Swing {
        Swing { club: club.into(), aim_deg: 0.0, power, accuracy: 0.0, spin: Spin::NONE, shot_type: ShotType::Normal }
    }

    #[test]
    fn still_air_matches_calm_flight_for_one_accepted_swing() {
        let row = "FTFFFFFFFFFFFFFFFFFFFFFFG";
        let mut wind = fixture(row, [0.0, 1.2], vec![]);
        let calm = fixture(row, [0.0, 0.0], vec![]);
        let swing = shot("iron", 0.55);
        assert_ne!(wind.simulate(&swing).end.ball.pos, calm.simulate(&swing).end.ball.pos);
        wind.use_item(ItemEffect::StillAir).unwrap();
        assert_eq!(wind.shot_wind(), V3::ZERO);
        assert!(wind.use_item(ItemEffect::LaserLine).is_err());
        wind.step(Some(&shot("no_such_club", 1.0)));
        assert_eq!(wind.shot_item(), Some(ItemEffect::StillAir));
        let predicted = wind.simulate(&swing);
        assert_eq!(predicted.end.ball.pos, calm.simulate(&swing).end.ball.pos);
        wind.step(Some(&swing));
        while wind.phase == Phase::Moving {
            wind.step(None);
        }
        assert_eq!(wind.ball.pos, predicted.end.ball.pos);
        assert_eq!(wind.shot_item(), None);
        assert_eq!(wind.shot_wind().y, 1.2);
    }

    #[test]
    fn laser_line_changes_preview_state_without_changing_physics() {
        let row = "FTFFFFFFFFFFFFFFFFFFFFFFG";
        let mut world = fixture(row, [0.0, 0.4], vec![]);
        let swing = shot("iron", 0.55);
        let ordinary = world.simulate(&swing);
        world.use_item(ItemEffect::LaserLine).unwrap();
        let laser = world.simulate(&swing);
        assert_eq!(world.shot_item(), Some(ItemEffect::LaserLine));
        assert_eq!(laser.end.shot_item(), None);
        assert_eq!(laser.aim_point(), ordinary.aim_point());
        assert!(laser.path.iter().map(|p| p.pos).eq(ordinary.path.iter().map(|p| p.pos)));
    }

    #[test]
    fn lie_items_use_fairway_launch_and_keep_the_actual_terrain() {
        for (row, surface, effect) in [
            ("FTSSSSSFFFFFFFFG", Surface::Sand, ItemEffect::SandRake),
            ("FTHHHHHFFFFFFFFG", Surface::ThickRough, ItemEffect::LuckyTee),
        ] {
            let mut world = fixture(row, [0.0, 0.0], vec![]);
            assert!(world.use_item(effect).is_err());
            world.ball.pos = world.hole.on_ground(4.5, 1.5);
            let mut fairway = fixture("FTFFFFFFFFFFFFFG", [0.0, 0.0], vec![]);
            fairway.ball.pos = world.ball.pos;
            assert_eq!(world.surface(), surface);
            let swing = shot("iron", 0.7);
            let loft = world.club(&swing.club).unwrap().launch_deg;
            assert_ne!(world.stance(loft, 0.0, ShotType::Normal), fairway.stance(loft, 0.0, ShotType::Normal));
            world.use_item(effect).unwrap();
            assert_eq!(world.stance(loft, 0.0, ShotType::Normal), fairway.stance(loft, 0.0, ShotType::Normal));
            let predicted = world.simulate(&swing);
            world.step(Some(&swing));
            fairway.step(Some(&swing));
            assert_eq!(world.ball.vel, fairway.ball.vel);
            assert_eq!(world.surface(), surface);
            while world.phase == Phase::Moving {
                world.step(None);
            }
            assert_eq!(world.ball.pos, predicted.end.ball.pos);
            assert_eq!(world.shot_item(), None);
        }
    }

    #[test]
    fn mulligan_undoes_a_hazard_shot_and_its_penalty_from_the_original_lie() {
        let mut world = fixture("FTFWWFFFG", [0.0, 0.0], vec![]);
        let origin = world.ball.pos;
        assert!(world.use_item(ItemEffect::Mulligan).is_err());
        let swing = shot("putter", 1.0);
        let mut rested = world.simulate(&swing).end;
        assert_eq!(rested.phase, Phase::Relief);
        assert!(rested.use_item(ItemEffect::Mulligan).is_err());
        rested.take_relief(ReliefChoice::DropBeside);
        assert_eq!(rested.strokes, 2);
        rested.use_item(ItemEffect::Mulligan).unwrap();
        assert_eq!(rested.ball.pos, origin);
        assert_eq!(rested.phase, Phase::Aiming);
        assert_eq!(rested.strokes, 0);
        assert!(rested.use_item(ItemEffect::Mulligan).is_err());
        assert_eq!(rested.simulate(&swing).end.ball.pos, world.simulate(&swing).end.ball.pos);
    }

    fn tree_world() -> World {
        let mut w = fixture("FTFFFFFFFFG", [0.0, 0.0], vec![]);
        let src = r#"{
            "name": "Tree test", "par": 3, "tee": [1, 1], "cup": [10, 1],
            "surface": ["FFFFFFFFFFF", "FTFFFFFFFFG", "FFFFFFFFFFF"],
            "height": ["00000000000", "00000000000", "00000000000"],
            "trees": [[5.0, 1.5, "oak"]]
        }"#;
        w.hole = Hole::parse("tree.json", src).unwrap();
        w
    }

    #[test]
    fn swept_trunk_reflects_and_absorbs_speed() {
        let mut w = tree_world();
        w.ball.pos = V3::new(4.80, 1.5, 0.1);
        w.ball.vel = V3::new(24.0, 0.0, 0.0);
        w.ball.airborne = true;
        let mut events = Vec::new();
        w.fly(&mut events);
        assert!(matches!(events.as_slice(), [Event::Tree { kind: TreeHit::Trunk, .. }]));
        assert!(w.ball.vel.x < 0.0 && w.ball.vel.len() < 6.0);
        assert!(w.ball.pos.x < 5.0);
    }

    #[test]
    fn canopy_slows_and_drops_the_ball_but_has_vertical_clearance() {
        for (z, hit) in [(0.3, false), (1.3, true), (2.3, false)] {
            let mut w = tree_world();
            w.ball.pos = V3::new(4.50, 1.75, z);
            w.ball.vel = V3::new(24.0, 0.0, 1.0);
            w.ball.airborne = true;
            let mut events = Vec::new();
            w.fly(&mut events);
            if hit {
                assert!(matches!(events.as_slice(), [Event::Tree { kind: TreeHit::Canopy, .. }]));
                assert!(w.ball.vel.len() < 13.0 && w.ball.vel.z < 0.0);
                assert_ne!(w.ball.vel.y, 0.0);
                events.clear();
                w.fly(&mut events);
                assert!(events.is_empty(), "an uninterrupted passage only hits once");
            } else {
                assert!(events.is_empty());
                assert!(w.ball.vel.len() > 23.0 && w.ball.vel.z > 0.0);
            }
        }
    }

    #[test]
    fn branches_restrict_high_loft_but_allow_a_low_escape() {
        let w = tree_world();
        for (club, shot_type, clips) in [
            ("wedge", ShotType::Normal, true),
            ("driver", ShotType::Normal, false),
            ("wedge", ShotType::Punch, false),
            ("wedge", ShotType::Flop, true),
        ] {
            let mut w = w.clone();
            w.ball.pos = V3::new(5.0, 1.78, 0.0);
            let events = w.step(Some(&Swing { shot_type, ..shot(club, 1.0) }));
            assert_eq!(events.iter().any(|e| matches!(e, Event::Tree { kind: TreeHit::Branches, .. })), clips);
            if clips {
                assert!(w.ball.vel.z * w.ball.vel.z < 2.0 * GRAVITY * 0.63);
            }
        }
    }

    #[test]
    fn skipping_stone_carries_over_water_once() {
        let ordinary = fixture("FTFWFFFFFFFFG", [0.0, 0.0], vec![]);
        let upgraded = fixture("FTFWFFFFFFFFG", [0.0, 0.0], vec![Relic::WaterSkip]);
        let swing = shot("driver", 0.38);
        let baseline = ordinary.simulate(&swing);
        assert!(matches!(baseline.events.last(), Some(Event::Penalty { surface: Surface::Water, .. })));
        let skipped = upgraded.simulate(&swing);
        assert!(skipped.events.iter().any(|e| matches!(e, Event::Relic { rule: Relic::WaterSkip, .. })));
        assert_eq!(skipped.end.strokes, 1);
        assert_eq!(skipped.end.phase, Phase::Aiming);
        assert!(skipped.end.relief_options(0.0).is_none());
        assert!(skipped.end.ball.pos.x > 4.0);
        assert!(!skipped.end.relic_available(Relic::WaterSkip));
        let mut used = skipped.end;
        used.ball.pos = used.hole.tee;
        assert!(matches!(used.simulate(&swing).events.last(), Some(Event::Penalty { surface: Surface::Water, .. })));
    }

    #[test]
    fn water_relief_uses_the_last_crossing_and_validates_each_drop() {
        let mut w = fixture("FTFWWFFWWFFFFFG", [0.0, 0.0], vec![]);
        let point = |x| V3::new(x, 1.5, 4.0);
        w.track_water(point(2.8), point(3.3), None);
        assert!(w.water_entry.unwrap().x < 3.3);
        w.track_water(point(4.9), point(6.0), None);
        assert!(w.water_entry.is_none());
        w.track_water(point(6.8), point(7.3), None);
        let entry = w.water_entry.unwrap();
        assert!((6.8..7.3).contains(&entry.x));
        assert_eq!(w.hole.surface_at(entry.x, entry.y), Surface::Water);
        let before = entry - V3::new(0.002, 0.0, 0.0);
        assert_ne!(w.hole.surface_at(before.x, before.y), Surface::Water);
        let mut events = Vec::new();
        w.strokes = 1;
        w.penalty(Surface::Water, point(8.4), &mut events);
        assert_eq!(w.phase, Phase::Relief);
        assert_eq!(w.strokes, 2);
        assert_eq!(w.relief_reference(), Some(entry));
        let drops = w.relief_options(0.0).unwrap();
        let ray = entry - w.hole.cup;
        let farther = w.relief_options(1.8).unwrap().line.unwrap();
        let default_distance = w.default_relief_distance();
        let default = w.snapshot().relief.unwrap().line.unwrap();
        assert!(entry.dist_xy(farther) > entry.dist_xy(drops.line.unwrap()));
        assert!(entry.dist_xy(default) >= 1.25);
        assert!(drops.beside.unwrap().dist_xy(default) >= 1.2);
        for (choice, at) in [
            (ReliefChoice::DropBeside, drops.beside.unwrap()),
            (ReliefChoice::BackOnLine { distance: 0.0 }, drops.line.unwrap()),
            (ReliefChoice::BackOnLine { distance: 1.8 }, farther),
            (ReliefChoice::BackOnLine { distance: default_distance }, default),
            (ReliefChoice::Replay, drops.replay),
        ] {
            assert_eq!(at, w.hole.on_ground(at.x, at.y));
            assert!(!w.hole.surface_at(at.x, at.y).params().hazard);
            assert!(!w.hole.trees.under_trunk(at));
            assert!(at.dist_xy(w.hole.cup) >= entry.dist_xy(w.hole.cup));
            match choice {
                ReliefChoice::DropBeside => assert!(at.dist_xy(entry) <= 2.0),
                ReliefChoice::BackOnLine { .. } => {
                    let delta = at - entry;
                    assert!((ray.x * delta.y - ray.y * delta.x).abs() < 1e-5);
                    assert!(ray.with_z(0.0).dot(delta) > 0.0);
                }
                ReliefChoice::Replay => assert_eq!(at, w.last_rest),
            }
            let mut replay = w.clone();
            let applied = replay.take_relief(choice);
            assert!(matches!(applied.as_slice(), [Event::Relief(taken)] if taken.at == at && taken.choice == choice));
            assert_eq!(replay.phase, Phase::Aiming);
            assert_eq!(replay.ball.pos, at);
            assert_eq!(replay.strokes, 2);
            assert!(matches!(replay.take_relief(choice).as_slice(), [Event::Rejected { .. }]));
        }
        assert!(matches!(
            w.take_relief(ReliefChoice::BackOnLine { distance: f32::NAN }).as_slice(),
            [Event::Rejected { .. }]
        ));
        assert_eq!(w.phase, Phase::Relief);
    }

    #[test]
    fn unplayable_charges_one_and_does_not_spend_four_leaf() {
        for lie in [Surface::Sand, Surface::ThickRough, Surface::Fairway] {
            let mut w = match lie {
                Surface::Sand => fixture("FTFFSSFFFFG", [0.0, 0.0], vec![Relic::Mulligan]),
                Surface::ThickRough => fixture("FTFFHHFFFFG", [0.0, 0.0], vec![Relic::Mulligan]),
                _ => tree_world().with_upgrades(vec![], vec![Relic::Mulligan]),
            };
            assert!(!w.can_declare_unplayable());
            let x = if lie == Surface::Fairway { 5.0 } else { 4.6 };
            w.ball.pos = w.hole.on_ground(x, 1.65);
            assert_eq!(w.surface(), lie);
            assert!(w.can_declare_unplayable());
            assert!(w.declare_unplayable().is_empty());
            let options = w.relief_options(0.0).unwrap();
            assert!(!w.hole.trees.under_trunk(options.beside.unwrap()));
            let at = options.beside.unwrap();
            assert!(!w.hole.trees.under_canopy(at));
            assert!(!matches!(w.hole.surface_at(at.x, at.y), Surface::Sand | Surface::ThickRough));
            assert!(matches!(w.take_relief(ReliefChoice::DropBeside).as_slice(),
                [Event::Relief(taken)] if taken.reason == ReliefReason::Unplayable && taken.strokes == 1));
            assert!(w.relic_available(Relic::Mulligan));
            assert_eq!(w.strokes, 1);
            assert_eq!(w.phase, Phase::Aiming);
        }
    }

    #[test]
    fn four_leaf_preempts_water_relief_until_it_is_spent() {
        let w = fixture("FTFWFFFFFFFFG", [0.0, 0.0], vec![Relic::Mulligan]);
        let swing = shot("driver", 0.38);
        let free = w.simulate(&swing).end;
        assert_eq!(free.phase, Phase::Aiming);
        assert_eq!(free.ball.pos, w.ball.pos);
        assert_eq!(free.strokes, 0);
        assert!(free.relief_options(0.0).is_none());
        assert_eq!(free.simulate(&swing).end.phase, Phase::Relief);
    }

    #[test]
    fn sand_dollar_increases_sand_roll() {
        let row = "FTSSSSSSSSSSG";
        let swing = shot("putter", 0.85);
        let baseline = fixture(row, [0.0, 0.0], vec![]).simulate(&swing);
        let gliding = fixture(row, [0.0, 0.0], vec![Relic::SandGlide]).simulate(&swing);
        assert_eq!(baseline.end.snapshot().surface, Surface::Sand);
        assert!(gliding.end.ball.pos.x > baseline.end.ball.pos.x + 0.1);
    }

    #[test]
    fn auto_club_accounts_for_relic_effects_on_putting_reach() {
        use crate::aim::{Target, auto_club};

        let row = "FTGGGGGGGGGGGGGG";
        let setup = |relics| {
            let mut world = fixture(row, [0.0, 0.0], relics);
            world.ball.pos = world.hole.on_ground(4.5, 1.5);
            let mut bank = world.club("putter").unwrap().clone();
            bank.id = "bank_putter".into();
            bank.speed *= 1.2;
            world.clubs.push(bank);
            world
        };
        let ordinary = setup(vec![]);
        let grippy = setup(vec![Relic::GreenGrip]);
        let target = Target { aim_deg: 0.0, distance: ordinary.reach(&shot("putter", 0.90)) };
        let pick = |world: &World| world.clubs[auto_club(world, target, Spin::NONE, ShotType::Normal).unwrap()].id.clone();

        assert_eq!(pick(&ordinary), "putter");
        assert_eq!(pick(&grippy), "bank_putter");
    }

    #[test]
    fn wind_ribbon_reduces_lateral_drift() {
        let row = "FTFFFFFFFFFFFFFFFFFFFFG";
        let swing = shot("driver", 0.68);
        let baseline = fixture(row, [0.0, 1.4], vec![]).simulate(&swing);
        let calm = fixture(row, [0.0, 1.4], vec![Relic::CalmWind]).simulate(&swing);
        assert_eq!(calm.end.wind.y, baseline.end.wind.y * 0.5);
        assert!(calm.contact().unwrap().y < baseline.contact().unwrap().y);
    }

    #[test]
    fn river_pebble_halves_wind_and_checks_rollout() {
        let row = "FTFFFFFFFFFFFFFFFFFFFFG";
        let swing = shot("iron", 0.75);
        let normal = fixture(row, [0.0, 1.2], vec![]).simulate(&swing);
        let heavy = fixture(row, [0.0, 1.2], vec![Relic::HeavyBall]).simulate(&swing);
        assert_eq!(heavy.end.shot_wind().y, 0.6);
        assert!(heavy.contact().unwrap().y < normal.contact().unwrap().y);
        let rollout = |sim: &ShotSim| sim.end.ball.pos.x - sim.contact().unwrap().x;
        assert!(rollout(&heavy) < rollout(&normal) * 0.8);

        let mut heavy = fixture(row, [0.0, 1.2], vec![Relic::HeavyBall, Relic::CalmWind]);
        assert_eq!(heavy.shot_wind().y, 0.3);
        heavy.use_item(ItemEffect::StillAir).unwrap();
        assert_eq!(heavy.shot_wind(), V3::ZERO);
        let putt = shot("putter", 0.5);
        assert_eq!(heavy.simulate(&putt).end.ball.pos, fixture(row, [0.0, 0.0], vec![]).simulate(&putt).end.ball.pos);
    }

    #[test]
    fn pine_runner_extends_only_punch_rollout_and_aim_reach() {
        let row = "FTFFFFFFFFFFFFFFFFFFFFG";
        let base = fixture(row, [0.0, 0.0], vec![]);
        let runner = fixture(row, [0.0, 0.0], vec![Relic::PunchRoll]);
        let mut swing = shot("iron", 0.7);
        assert_eq!(base.simulate(&swing).end.ball.pos, runner.simulate(&swing).end.ball.pos);
        swing.shot_type = ShotType::Punch;
        let ordinary = base.simulate(&swing);
        let longer = runner.simulate(&swing);
        let landing = ordinary.contact().unwrap();
        assert_eq!(longer.contact(), Some(landing));
        assert!(longer.end.ball.pos.x - landing.x > (ordinary.end.ball.pos.x - landing.x) * 1.5);
        assert_eq!(runner.probe_aim(&swing).unwrap().0, longer.end.ball.pos);
        assert!(runner.reach(&swing) > base.reach(&swing));
    }

    #[test]
    fn moss_cushion_stops_a_flop_at_touchdown() {
        let row = "FTFFFFFFFFFFFFFFFFFFFFG";
        let mut swing = shot("wedge", 0.85);
        swing.shot_type = ShotType::Flop;
        let base = fixture(row, [0.0, 0.0], vec![]).simulate(&swing);
        let soft = fixture(row, [0.0, 0.0], vec![Relic::FlopStop]).simulate(&swing);
        assert_eq!(soft.contact(), base.contact());
        assert_eq!(soft.contact(), Some(soft.end.ball.pos));
        assert_ne!(base.contact(), Some(base.end.ball.pos));
        assert_eq!(soft.end.phase, Phase::Aiming);
    }

    #[test]
    fn raincap_keeps_legacy_backspin_and_strengthens_it_on_dry_trails() {
        let row = "FTFFFFFFFFFFFFFFFFFFFFG";
        let mut swing = shot("wedge", 0.85);
        swing.spin = Spin { top: -0.8, side: 0.0 };
        let dry = practice(row, [0.0, 0.0], vec![], 1.0);
        let dry_cap = practice(row, [0.0, 0.0], vec![Relic::WetBackspin], 1.0);
        let wet = practice(row, [0.0, 0.0], vec![], 1.35);
        let wet_cap = practice(row, [0.0, 0.0], vec![Relic::WetBackspin], 1.35);
        assert_eq!(dry.simulate(&swing).end.ball.pos, dry_cap.simulate(&swing).end.ball.pos);
        let normal = wet.simulate(&swing);
        let stronger = wet_cap.simulate(&swing);
        assert!(stronger.contact().unwrap().x > normal.contact().unwrap().x);
        let rollout = |sim: &ShotSim| sim.end.ball.pos.x - sim.contact().unwrap().x;
        assert!(rollout(&stronger) < rollout(&normal));
        let dry_trail_cap = dry_cap.with_dry_raincap(true);
        let wet_trail_cap = wet_cap.clone().with_dry_raincap(true);
        assert!(rollout(&dry_trail_cap.simulate(&swing)) < rollout(&dry.simulate(&swing)));
        assert_eq!(wet_trail_cap.simulate(&swing).end.ball.pos, stronger.end.ball.pos);
        swing.spin.top = 0.8;
        assert_eq!(wet.simulate(&swing).end.ball.pos, wet_cap.simulate(&swing).end.ball.pos);
        assert_eq!(dry.simulate(&swing).end.ball.pos, dry_trail_cap.simulate(&swing).end.ball.pos);
    }

    #[test]
    fn maple_seed_adds_carry_and_speeds_up_greens() {
        let row = "FTFFFFFFFFFFGGGGGGGGGGG";
        let mut base = fixture(row, [0.0, 0.0], vec![]);
        let mut maple = fixture(row, [0.0, 0.0], vec![Relic::CarryFastGreens]);
        let iron = shot("iron", 0.7);
        assert!(maple.reach(&iron) > base.reach(&iron) * 1.10);
        assert_eq!(maple.hole.green_speed(), base.hole.green_speed() * 1.25);
        base.ball.pos = base.hole.on_ground(15.5, 1.5);
        maple.ball.pos = base.ball.pos;
        let putt = shot("putter", 0.45);
        let normal = base.simulate(&putt);
        let faster = maple.simulate(&putt);
        assert!(faster.end.ball.pos.x > normal.end.ball.pos.x + 0.1);
    }

    #[test]
    fn four_leaf_refunds_the_first_hazard_shot() {
        let row = "FT#FFFFFFFFFG";
        let swing = shot("putter", 1.0);
        let baseline = fixture(row, [0.0, 0.0], vec![]).simulate(&swing);
        let retried = fixture(row, [0.0, 0.0], vec![Relic::Mulligan]).simulate(&swing);
        assert_eq!(baseline.end.strokes, 2);
        assert_eq!(retried.end.strokes, 0);
        assert_eq!(retried.end.ball.pos, retried.end.hole.tee);
        assert!(matches!(retried.events.last(), Some(Event::Relic { rule: Relic::Mulligan, .. })));
        assert_eq!(retried.end.simulate(&swing).end.strokes, 2);
    }

    #[test]
    fn dewdrop_stops_a_lofted_ball_sooner() {
        let row = "FTFFFFFFFFFFFFFFFFFFFFG";
        let swing = shot("iron", 0.75);
        let baseline = fixture(row, [0.0, 0.0], vec![]).simulate(&swing);
        let soft = fixture(row, [0.0, 0.0], vec![Relic::SoftBounce]).simulate(&swing);
        assert_eq!(soft.contact(), baseline.contact());
        assert!(soft.end.ball.pos.x < baseline.end.ball.pos.x - 0.1, "baseline {:?} soft {:?}", baseline.events, soft.events);
    }

    #[test]
    fn badger_uses_a_rough_stance_and_preserves_the_ground() {
        for (tile, surface) in [('S', Surface::Sand), ('H', Surface::ThickRough)] {
            let row = format!("FT{tile}{tile}{tile}{tile}G");
            let mut world = fixture(&row, [0.0, 0.0], vec![]);
            world.ball.pos = world.hole.on_ground(3.5, 1.5);
            assert_eq!(world.surface(), surface);
            let friction = world.friction(surface);
            world.set_caddie_perk(Some(CaddiePerk::RoughLie));
            assert_eq!(world.stance(24.0, 0.0, ShotType::Normal).surface, Surface::Rough);
            assert_eq!(world.surface(), surface);
            assert_eq!(world.friction(surface), friction);
        }
    }

    #[test]
    fn rabbit_grips_only_the_first_putt_and_restores_it_with_a_mulligan() {
        let row = "FTFGGGGGGGGGG";
        let mut normal = fixture(row, [0.0, 0.0], vec![]);
        normal.ball.pos = normal.hole.on_ground(5.5, 1.5);
        let mut rabbit = normal.clone();
        rabbit.set_caddie_perk(Some(CaddiePerk::FirstPuttGrip));
        let putt = shot("putter", 0.45);
        let plain_end = normal.simulate(&putt).end;
        let mut first = rabbit.simulate(&putt).end;
        assert!(first.ball.pos.x < plain_end.ball.pos.x);
        let mut moss = normal.clone().with_upgrades(vec![], vec![Relic::GreenGrip]);
        assert_eq!(first.ball.pos, moss.simulate(&putt).end.ball.pos);
        moss.set_caddie_perk(Some(CaddiePerk::FirstPuttGrip));
        assert_eq!(first.ball.pos, moss.simulate(&putt).end.ball.pos);

        let mut restored = rabbit.clone();
        restored.restore_rest(first.rest_state().unwrap()).unwrap();
        normal.ball.pos = first.ball.pos;
        assert_eq!(restored.simulate(&putt).end.ball.pos, normal.simulate(&putt).end.ball.pos);
        first.use_item(ItemEffect::Mulligan).unwrap();
        assert_eq!(first.simulate(&putt).end.ball.pos, rabbit.simulate(&putt).end.ball.pos);
    }

    #[test]
    fn moss_marble_grips_the_green() {
        let row = "FTFGGGGGGGGGG";
        let make_world = |relics| {
            let mut world = fixture(row, [0.0, 0.0], relics);
            world.ball.pos = world.hole.on_ground(5.5, 1.5);
            world
        };
        let swing = shot("putter", 0.85);
        let baseline = make_world(vec![]).simulate(&swing);
        let grip = make_world(vec![Relic::GreenGrip]).simulate(&swing);
        assert_eq!(baseline.end.snapshot().surface, Surface::Green);
        assert!(grip.end.ball.pos.x < baseline.end.ball.pos.x - 0.1);
    }
}
