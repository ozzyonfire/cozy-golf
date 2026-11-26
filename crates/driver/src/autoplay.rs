use crate::{Args, Command, REPLAY_VERSION, Replay, ScriptAction, ShotSpec, load_clubs, load_hole};
use golf_driver::evaluation::{
    DEFAULT_MAX_STROKES, DEFAULT_TRIALS, Distribution, Evaluation, Skill, evaluate,
};
use golf_sim::{ReliefReason, ReliefTaken, Surface, V3, World, score_name};
use serde::Serialize;
use std::num::NonZeroUsize;
use std::time::Instant;

pub(super) fn run(args: &Args) -> Result<(), String> {
    let hole = args.req("hole")?;
    let skill = args.get("skill").unwrap_or("casual").parse::<Skill>()?;
    let trials = NonZeroUsize::new(args.num("trials", DEFAULT_TRIALS.get())?)
        .ok_or("--trials must be at least 1")?;
    let cap = args.num("max-strokes", DEFAULT_MAX_STROKES)?;
    if cap == 0 {
        return Err("--max-strokes must be at least 1".into());
    }

    let world = World::new(load_hole(hole)?, load_clubs(args)?, args.num("seed", 1u64)?);
    let (power_lock_sigma, accuracy_tap_sigma) = skill.timing_sigma();
    let started = Instant::now();
    let Evaluation {
        distribution,
        first_trial,
    } = evaluate(&world, skill, trials, cap);
    let casual_distribution =
        (skill != Skill::Casual).then(|| evaluate(&world, Skill::Casual, trials, cap).distribution);
    let runtime_ms = started.elapsed().as_secs_f64() * 1000.0;
    let par = world.hole.par;
    let casual = casual_distribution.as_ref().unwrap_or(&distribution);
    let verdict = casual.verdict(par);
    let calibrated_par = casual.calibrated_par();

    #[derive(Serialize)]
    struct Step {
        shot: ShotSpec,
        rest: V3,
        surface: Surface,
        #[serde(skip_serializing_if = "Option::is_none")]
        relief: Option<ReliefTaken>,
    }
    let steps: Vec<_> = first_trial
        .shots
        .iter()
        .map(|played| Step {
            shot: ShotSpec::from(&played.swing),
            rest: played.rest,
            surface: played.surface,
            relief: played.relief,
        })
        .collect();

    if let Some(path) = args.get("out") {
        let mut shots = Vec::new();
        for step in &steps {
            shots.push(Command::Swing(step.shot.clone()));
            if let Some(taken) = step.relief.filter(|taken| taken.reason != ReliefReason::OutOfBounds) {
                shots.push(Command::Action(ScriptAction::Relief(taken.choice)));
            }
        }
        let replay = Replay {
            version: REPLAY_VERSION,
            hole: hole.into(),
            seed: world.seed,
            shots,
        };
        std::fs::write(path, serde_json::to_string_pretty(&replay).unwrap())
            .map_err(|e| format!("{path}: {e}"))?;
    }

    #[derive(Serialize)]
    struct Out<'a> {
        hole: &'a str,
        par: u32,
        seed: u64,
        skill: Skill,
        power_lock_sigma: f32,
        accuracy_tap_sigma: f32,
        max_strokes: u32,
        runtime_ms: f64,
        distribution: Distribution,
        #[serde(skip_serializing_if = "Option::is_none")]
        casual_distribution: Option<Distribution>,
        calibrated_par: u32,
        verdict: String,
        // These fields describe the first trial, which --out records.
        strokes: u32,
        holed: bool,
        result: String,
        steps: Vec<Step>,
    }
    let report = Out {
        hole: &world.hole.name,
        par,
        seed: world.seed,
        skill,
        power_lock_sigma,
        accuracy_tap_sigma,
        max_strokes: cap,
        runtime_ms,
        distribution,
        casual_distribution,
        calibrated_par,
        verdict,
        strokes: first_trial.strokes,
        holed: first_trial.holed,
        result: if first_trial.holed {
            score_name(first_trial.strokes, par)
        } else {
            "not holed".into()
        },
        steps,
    };
    println!("{}", serde_json::to_string(&report).expect("serializable autoplay report"));
    Ok(())
}
