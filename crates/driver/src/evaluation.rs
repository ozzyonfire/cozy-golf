//! Seeded play trials for par calibration. The human bot plans from pure-shot
//! previews, then strikes once with timing error from the swing meter (two taps for putts).

use crate::search::search;
use golf_sim::content::Relic;
use golf_sim::math::{self, V3};
use golf_sim::meter::{FALL_SECS, Meter, Outcome, RISE_SECS};
use golf_sim::rng::Rng;
use golf_sim::world::GRAVITY;
use golf_sim::{Event, Phase, ReliefChoice, ReliefTaken, ShotSim, ShotType, Spin, Surface, Swing, World};
use serde::Serialize;
use std::num::NonZeroUsize;

pub const DEFAULT_TRIALS: NonZeroUsize = NonZeroUsize::new(30).unwrap();
pub const DEFAULT_MAX_STROKES: u32 = 10;
const MIN_FINISH_PERCENT: f64 = 90.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Skill {
    Novice,
    Casual,
    Good,
    Perfect,
}

impl std::str::FromStr for Skill {
    type Err = String;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "novice" => Ok(Self::Novice),
            "casual" => Ok(Self::Casual),
            "good" => Ok(Self::Good),
            "perfect" => Ok(Self::Perfect),
            _ => Err(format!(
                "--skill: expected novice, casual, good, or perfect, got '{value}'"
            )),
        }
    }
}

impl Skill {
    /// Power-lock and accuracy-tap standard deviations in cursor units.
    pub fn timing_sigma(self) -> (f32, f32) {
        match self {
            Self::Novice => (0.070, 0.085),
            Self::Casual => (0.035, 0.050),
            Self::Good => (0.018, 0.028),
            Self::Perfect => (0.0, 0.0),
        }
    }
}

#[derive(Debug, PartialEq, Serialize)]
pub struct Distribution {
    pub trials: usize,
    pub mean: f64,
    pub p10: f64,
    pub p50: f64,
    pub p90: f64,
    pub at_or_under_par_pct: f64,
    pub unfinished_pct: f64,
}

impl Distribution {
    /// Rounded casual median. The file format supports pars 2 through 6.
    pub fn calibrated_par(&self) -> u32 {
        (self.p50.round() as u32).clamp(2, 6)
    }

    /// A hole is finishable if at least 90% of casual trials finish within the cap.
    pub fn verdict(&self, par: u32) -> String {
        let target = f64::from(par);
        let detail = format!(
            "casual mean {:.2}, par {par}, {:.1}% unfinished",
            self.mean, self.unfinished_pct
        );
        if self.unfinished_pct > 100.0 - MIN_FINISH_PERCENT || self.mean > target + 1.0 {
            format!("TOO HARD ({detail})")
        } else if self.mean < target - 0.3 {
            format!("TOO EASY ({detail})")
        } else {
            "ok".into()
        }
    }
}

pub struct PlayedShot {
    pub swing: Swing,
    pub rest: V3,
    pub surface: Surface,
    pub relief: Option<ReliefTaken>,
}

pub struct Trial {
    pub strokes: u32,
    pub holed: bool,
    pub shots: Vec<PlayedShot>,
}

pub struct Evaluation {
    pub distribution: Distribution,
    pub first_trial: Trial,
}

/// Evaluate a fresh hole with the template's clubs and seed. Trial zero uses
/// the original seed for replay; later trials use deterministic sub-seeds.
/// A finish must score within the cap. Unfinished trials count as cap + 1
/// for the mean and percentiles, so failed attempts never improve a score.
pub fn evaluate(world: &World, skill: Skill, trials: NonZeroUsize, cap: u32) -> Evaluation {
    let mut seeds = Rng::new(world.seed);
    let fresh = |seed| World::new(world.hole.clone(), world.clubs.clone(), seed);
    let first_trial = play(fresh(world.seed), skill, cap, true);
    let mut scores = Vec::with_capacity(trials.get());
    let mut under = 0;
    let mut unfinished = 0;

    let mut record = |trial: &Trial| {
        scores.push(if trial.holed {
            u64::from(trial.strokes)
        } else {
            u64::from(cap) + 1
        });
        under += usize::from(trial.holed && trial.strokes <= world.hole.par);
        unfinished += usize::from(!trial.holed);
    };
    record(&first_trial);
    for _ in 1..trials.get() {
        // No timing noise and constant wind give the perfect bot identical shots.
        if skill == Skill::Perfect && world.hole.wind.is_some() {
            record(&first_trial);
        } else {
            record(&play(fresh(seeds.next_u64()), skill, cap, false));
        }
    }
    scores.sort_unstable();
    let n = trials.get() as f64;
    let percentile = |p| {
        let index = p * (n - 1.0);
        let lo = scores[index as usize] as f64;
        let hi = scores[f64::ceil(index) as usize] as f64;
        lo + (hi - lo) * f64::fract(index)
    };
    Evaluation {
        distribution: Distribution {
            trials: trials.get(),
            mean: scores.iter().map(|&score| score as f64).sum::<f64>() / n,
            p10: percentile(0.1),
            p50: percentile(0.5),
            p90: percentile(0.9),
            at_or_under_par_pct: under as f64 * 100.0 / n,
            unfinished_pct: unfinished as f64 * 100.0 / n,
        },
        first_trial,
    }
}

pub fn evaluate_casual(world: &World) -> Distribution {
    evaluate(world, Skill::Casual, DEFAULT_TRIALS, DEFAULT_MAX_STROKES).distribution
}

/// A seeded player for one hole. Callers apply each chosen swing to their
/// own simulation so progression and upgrades stay in the sim.
pub struct Bot {
    skill: Skill,
    timing: Rng,
    last_plan: Option<(V3, Swing)>,
    trail_shots: bool,
    same_lie_retries: u32,
}

impl Bot {
    pub fn new(skill: Skill, seed: u64) -> Self {
        Self {
            skill,
            timing: Rng::new(seed ^ 0xC02E_601F),
            last_plan: None,
            trail_shots: false,
            same_lie_retries: 0,
        }
    }

    pub fn with_trail_shots(mut self) -> Self {
        self.trail_shots = true;
        self
    }

    pub fn relief_choice(&self, world: &World) -> Option<ReliefChoice> {
        let options = world.relief_options(0.0)?;
        Some(if options.beside.is_some() {
            ReliefChoice::DropBeside
        } else if options.line.is_some() {
            ReliefChoice::BackOnLine { distance: 0.0 }
        } else {
            ReliefChoice::Replay
        })
    }

    pub fn next_swing(&mut self, world: &World) -> Option<Swing> {
        if self.skill == Skill::Perfect {
            let clubs: Vec<_> = world.clubs.iter().map(|club| club.id.clone()).collect();
            search(world, &clubs)
                .into_iter()
                .next()
                .map(|best| best.swing)
        } else {
            let position = world.ball.pos;
            let retry = self.last_plan.as_ref()
                .filter(|(origin, _)| *origin == position)
                .map(|(_, swing)| swing);
            self.same_lie_retries = if retry.is_some() { self.same_lie_retries + 1 } else { 0 };
            let power_margin = self.skill.timing_sigma().0;
            let recovery = (self.trail_shots && self.same_lie_retries >= 2
                && world.surface() != Surface::Green)
                .then(|| plan_recovery(world, power_margin))
                .flatten();
            let swing = recovery.or_else(|| plan(world, retry, power_margin, self.trail_shots))?;
            self.last_plan = Some((position, swing.clone()));
            let meter = world.swing_meter(world.club(&swing.club)?, swing.aim_deg, swing.shot_type);
            Some(strike(swing, meter, self.skill, &mut self.timing))
        }
    }
}

fn play(mut world: World, skill: Skill, cap: u32, record_shots: bool) -> Trial {
    let mut bot = Bot::new(skill, world.seed);
    let mut shots = Vec::new();
    while world.phase == Phase::Aiming && world.strokes < cap {
        let shot = bot.next_swing(&world);
        let Some(swing) = shot else { break };
        world.step(Some(&swing));
        let mut relief = None;
        while world.phase == Phase::Moving {
            relief = world.step(None).into_iter().find_map(|event| match event {
                Event::Relief(taken) => Some(taken),
                _ => None,
            });
        }
        if let Some(choice) = bot.relief_choice(&world) {
            relief = world.take_relief(choice).into_iter().find_map(|event| match event {
                Event::Relief(taken) => Some(taken),
                _ => None,
            });
        }
        if record_shots {
            let rest = world.ball.pos;
            shots.push(PlayedShot {
                swing,
                relief,
                rest,
                surface: world.hole.surface_at(rest.x, rest.y),
            });
        }
    }
    Trial {
        strokes: world.strokes,
        holed: world.phase == Phase::Holed && world.strokes <= cap,
        shots,
    }
}

/// Degrees of putt aim error per unit of accuracy timing sigma.
const PUTT_AIM_DEG_PER_SIGMA: f32 = 25.0;

fn strike(mut swing: Swing, mut meter: Meter, skill: Skill, rng: &mut Rng) -> Swing {
    // Sum of 12 uniform samples, centered to approximate N(0, 1) with unit variance.
    let mut timing_error = |sigma| ((0..12).map(|_| rng.next_f32()).sum::<f32>() - 6.0) * sigma;
    let (power_sigma, accuracy_sigma) = skill.timing_sigma();
    // A late full-power tap sees the cursor on its way back down.
    let rise = meter.rise_secs();
    let error = timing_error(power_sigma) * (RISE_SECS / rise);
    let lock = (swing.power + error).max(0.0);
    meter.advance(lock * rise);
    let putted = meter.tap();
    // Zero cursor is the sweet line. A late tap can run out for a full slice.
    let elapsed = (meter.cursor + timing_error(accuracy_sigma)).max(0.0);
    let outcome = putted.or_else(|| meter.advance(elapsed * FALL_SECS)).or_else(|| meter.tap());
    if let Some(Outcome::Hit { power, accuracy }) = outcome {
        swing.power = power;
        swing.accuracy = accuracy;
    }
    if meter.putt {
        // Putts are pure, but a player places the target by tap and misreads
        // some break. Casual skill misses its line by about a degree.
        swing.aim_deg += timing_error(accuracy_sigma * PUTT_AIM_DEG_PER_SIGMA);
    }
    swing
}

fn plan(world: &World, retry: Option<&Swing>, power_margin: f32, trail_shots: bool) -> Option<Swing> {
    let position = world.ball.pos;
    let base = world.aim_to_cup_deg();
    let distance = position.dist_xy(world.hole.cup);
    let surface = world.surface();
    let on_green = surface == Surface::Green;
    let mut best: Option<(f32, Swing)> = None;
    // A penalty or a shot that went nowhere leaves the bot at the same lie.
    // Favor a different line before committing another stroke to the old plan.
    let retry_cost = |swing: &Swing| {
        if retry.is_some_and(|last| last.club == swing.club
            && last.shot_type == swing.shot_type
            && last.spin == swing.spin
            && (last.aim_deg - swing.aim_deg).abs() < 6.0
            && (last.power - swing.power).abs() < 0.08)
        {
            4.0
        } else {
            0.0
        }
    };

    for putter in world.clubs.iter().filter(|club| club.launch_deg == 0.0) {
        if !on_green && distance > 3.5 && world.clubs.iter().any(|club| club.launch_deg > 0.0) {
            continue;
        }
        let mut free_roll = world.clone();
        free_roll.hole.cup = V3::new(-1.0, -1.0, 0.0);
        let line = (world.hole.cup - position).with_z(0.0).normalized();
        let cup = world.hole.cup;
        let cross = V3::new(-line.y, line.x, 0.0);
        let mut aim_deg = base;
        // Read the break from the path at the cup. Coarse fixed angles
        // leave gaps on fast or sloping greens, even on a pure stroke.
        for _ in 0..6 {
            let swing = Swing {
                club: putter.id.clone(),
                aim_deg,
                power: world.power_for(&putter.id, aim_deg, distance, golf_sim::Spin::NONE, golf_sim::ShotType::Normal),
                accuracy: 0.0,
                spin: golf_sim::Spin::NONE,
                shot_type: golf_sim::ShotType::Normal,
            };
            let preview = world.simulate(&swing);
            let risk = retry_cost(&swing);
            if preview.end.phase == Phase::Holed && risk == 0.0 {
                return Some(swing);
            }
            let roll = free_roll.simulate(&swing);
            let at_cup = roll.path.windows(2).find_map(|pair| {
                let a = (pair[0].pos - cup).dot(line);
                let b = (pair[1].pos - cup).dot(line);
                (a <= 0.0 && b > 0.0).then(|| pair[0].pos + (pair[1].pos - pair[0].pos) * (-a / (b - a)))
            }).unwrap_or(roll.end.ball.pos);
            let error = (at_cup - cup).dot(cross);
            consider(&mut best, swing, &preview, risk, world, 0.0);
            let correction = math::deg(math::atan2(error, distance)).clamp(-25.0, 25.0);
            if correction.abs() < 0.02 {
                break;
            }
            aim_deg -= correction;
        }
    }
    // Stick with a putt that leaves a tap-in. A long or severely sloped lie
    // can still call for a chip.
    if on_green && best.as_ref().is_some_and(|(score, _)| *score < 0.5) {
        return best.map(|(_, swing)| swing);
    }

    // Take a look toward the pin and at nearby layup lines. The club's flat-ground
    // carry plus expected rollout gives an initial power for the intended target.
    // A slightly shorter or longer preview checks for terrain and wind effects.
    let try_synergies = trail_shots && !on_green;
    let approach = try_synergies && (2.0..=12.0).contains(&distance);
    let variants = [
        (true, ShotType::Normal, Spin::NONE),
        (
            try_synergies && world.relic_available(Relic::PunchRoll)
                && world.branch_clearance().is_some(),
            ShotType::Punch,
            Spin::NONE,
        ),
        (approach && world.relic_available(Relic::FlopStop), ShotType::Flop, Spin::NONE),
        (
            approach && world.relic_available(Relic::WetBackspin),
            ShotType::Normal,
            Spin { top: -1.0, side: 0.0 },
        ),
    ];
    for (_, shot_type, spin) in variants.into_iter().filter(|(enabled, ..)| *enabled) {
        let standard = shot_type == ShotType::Normal && spin.is_zero();
        let offsets: &[f32] = if standard { &[0.0, -13.0, 13.0, -26.0, 26.0] } else { &[0.0, -13.0, 13.0] };
        for club in world.clubs.iter().filter(|club| {
            club.launch_deg > 0.0 && shot_type.for_loft(club.launch_deg) == shot_type
                && (standard || club.launch_deg >= 23.0)
        }) {
            for &offset in offsets {
                let aim_deg = base + offset;
                let lie = world.stance(club.launch_deg, aim_deg, shot_type).lie;
                let loft = lie.launch_angle(club.launch_deg);
                let speed = lie.launch_speed(club.speed);
                let range = speed * speed * math::sin(2.0 * math::rad(loft)) / GRAVITY;
                let power = math::sqrt(distance / range).min(1.0);
                for scale in [1.0, 0.87, 1.12] {
                    let swing = Swing {
                        club: club.id.clone(),
                        aim_deg,
                        power: (power * scale).min(1.0),
                        accuracy: 0.0,
                        spin,
                        shot_type,
                    };
                    let risk = retry_cost(&swing) + if on_green { 0.9 } else { offset.abs() * 0.012 };
                    let preview = world.simulate(&swing);
                    consider(&mut best, swing, &preview, risk, world, power_margin);
                }
            }
        }
    }
    best.map(|(_, swing)| swing)
}

fn plan_recovery(world: &World, power_margin: f32) -> Option<Swing> {
    // After repeated returns to the same lie, look for a short bailout in
    // any direction. The regular search is centered on the pin.
    let wedge = world.club("wedge")?;
    let mut best = None;
    for offset in [0.0, -45.0, 45.0, -90.0, 90.0, -135.0, 135.0, 180.0] {
        for power in [0.3, 0.5, 0.7] {
            let swing = Swing {
                club: wedge.id.clone(),
                aim_deg: world.aim_to_cup_deg() + offset,
                power,
                accuracy: 0.0,
                spin: Spin::NONE,
                shot_type: ShotType::Punch,
            };
            let preview = world.simulate(&swing);
            if preview.end.ball.pos.dist_xy(world.ball.pos) > 1.0 && !penalized(&preview) {
                consider(&mut best, swing, &preview, 0.0, world, power_margin);
            }
        }
    }
    best.map(|(_, swing)| swing)
}

fn penalized(shot: &ShotSim) -> bool {
    shot.events.iter().any(|event| matches!(event, Event::Penalty { .. }))
}

fn consider(
    best: &mut Option<(f32, Swing)>,
    swing: Swing,
    preview: &ShotSim,
    risk: f32,
    world: &World,
    power_margin: f32,
) {
    let end = &preview.end;
    let rest = end.ball.pos;
    let lie = end.hole.surface_at(rest.x, rest.y);
    let lie_cost = match lie {
        Surface::Green => 0.0,
        Surface::Fringe => 0.18,
        Surface::SecondCut => 0.65,
        Surface::Tee | Surface::Fairway => 0.4,
        Surface::Rough => 1.0,
        Surface::ThickRough => 1.7,
        Surface::Sand => 2.0,
        _ => 5.0,
    };
    let mut score = rest.dist_xy(end.hole.cup) + lie_cost + risk + if penalized(preview) { 100.0 } else { 0.0 };
    if power_margin > 0.0 && best.as_ref().is_none_or(|(lowest, _)| score < *lowest) {
        // Prefer a little clearance over water and OB when a normal power
        // tap error could turn the best pure shot into a penalty.
        for error in [-power_margin, power_margin] {
            let power = (swing.power + error).clamp(0.0, 1.0);
            if power != swing.power && penalized(&world.simulate(&Swing { power, ..swing.clone() })) {
                score += 3.0;
            }
        }
    }
    if best.as_ref().is_none_or(|(lowest, _)| score < *lowest) {
        *best = Some((score, swing));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use golf_sim::{Hole, parse_clubs};

    fn fixture(seed: u64) -> World {
        let hole = Hole::parse(
            "willow.json",
            include_str!("../../../content/holes/01_willow_bend.json"),
        )
        .unwrap();
        let clubs = parse_clubs("clubs.json", include_str!("../../../content/clubs.json")).unwrap();
        World::new(hole, clubs, seed)
    }

    #[test]
    fn generated_groves_pass_the_casual_finishability_gate() {
        use golf_sim::r#gen::{GroveTwist, generate_grove};
        use golf_sim::run::HOLES;

        let clubs = parse_clubs("clubs.json", include_str!("../../../content/clubs.json")).unwrap();
        let mut twists = Vec::new();
        for run_seed in 1..=32 {
            let mut rng = Rng::new(run_seed);
            let seed = (0..HOLES).map(|_| rng.next_u64()).last().unwrap();
            let (hole, twist) = generate_grove(seed).unwrap();
            assert!((4..=5).contains(&hole.par));
            assert!(hole.name.ends_with(" Grove"));
            let world = World::new(hole, clubs.clone(), seed);
            let verdict = evaluate_casual(&world).verdict(world.hole.par);
            assert!(!verdict.starts_with("TOO HARD"), "run seed {run_seed}, {twist:?}: {verdict}");
            twists.push(twist);
        }
        for twist in [GroveTwist::SplitFairway, GroveTwist::CreekCarry, GroveTwist::Amphitheatre] {
            assert!(twists.contains(&twist));
        }
    }

    #[test]
    fn same_seed_repeats_the_distribution_and_first_trial() {
        let world = fixture(42);
        // Independent evaluations: run them side by side to keep the suite quick.
        let (first, again, other) = std::thread::scope(|scope| {
            let casual = || evaluate(&world, Skill::Casual, DEFAULT_TRIALS, DEFAULT_MAX_STROKES);
            let again = scope.spawn(casual);
            let other = scope.spawn(|| evaluate_casual(&fixture(43)));
            (casual(), again.join().unwrap(), other.join().unwrap())
        });
        assert_eq!(first.distribution, again.distribution);
        assert_eq!(first.first_trial.shots.len(), again.first_trial.shots.len());
        for (a, b) in first.first_trial.shots.iter().zip(&again.first_trial.shots) {
            assert_eq!(a.swing, b.swing);
        }
        assert_ne!(first.distribution, other);
    }

    #[test]
    fn casual_scores_worse_than_perfect_on_average() {
        let world = fixture(42);
        let (perfect, casual) = std::thread::scope(|scope| {
            let casual = scope.spawn(|| evaluate_casual(&world));
            let perfect = evaluate(&world, Skill::Perfect, DEFAULT_TRIALS, DEFAULT_MAX_STROKES);
            (perfect, casual.join().unwrap())
        });
        assert!(casual.mean > perfect.distribution.mean);
        assert!(
            perfect
                .first_trial
                .shots
                .iter()
                .all(|shot| shot.swing.accuracy == 0.0)
        );
    }

    #[test]
    fn unfinished_trials_count_above_the_cap() {
        let world = fixture(42);
        let evaluation = evaluate(&world, Skill::Casual, DEFAULT_TRIALS, 1);
        let distribution = evaluation.distribution;
        assert_eq!(distribution.unfinished_pct, 100.0);
        assert_eq!(distribution.at_or_under_par_pct, 0.0);
        assert_eq!(distribution.mean, 2.0);
        assert!(distribution.verdict(world.hole.par).starts_with("TOO HARD"));
    }
}
