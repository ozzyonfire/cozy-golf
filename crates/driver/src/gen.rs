//! Driver integration for procedural holes, including the shared autoplay gate.

use crate::{Args, contact_sheet, load_clubs, print_json, report_diags, write_png};
use golf_driver::evaluation::{Distribution, evaluate_casual};
use golf_sim::{
    Club, Diagnostic, World,
    content::HoleFile,
    r#gen::{Params, generate_file},
    rng::Rng,
};
use golf_view::{Scene, Ui, camera::Bounds, raster::Canvas};
use serde::Serialize;
use std::path::Path;

const MAX_ATTEMPTS: usize = 16;

pub(super) struct Accepted {
    pub file: HoleFile,
    pub world: World,
}

#[derive(Serialize)]
pub(super) struct Attempt {
    pub seed: u64,
    pub calibrated_par: u32,
    pub casual_at_target_par: Distribution,
    pub verdict: String,
}

pub(super) struct CheckedHole {
    pub accepted: Option<Accepted>,
    pub attempts: Vec<Attempt>,
}

/// Try the requested seed, then deterministic sub-seeds. An exhausted gate
/// returns the rejected attempt reports with no playable hole.
pub(super) fn generate_checked(
    seed: u64,
    params: Params,
    clubs: &[Club],
) -> Result<CheckedHole, Vec<Diagnostic>> {
    let mut rerolls = Rng::new(seed);
    let mut candidate_seed = seed;
    let mut attempts = Vec::new();
    for _ in 0..MAX_ATTEMPTS {
        let mut file = generate_file(candidate_seed, params)?;
        let hole = file.validate(&format!("generated hole seed {candidate_seed}"))?;
        let mut world = World::new(hole, clubs.to_vec(), candidate_seed);
        let casual = evaluate_casual(&world);
        let calibrated_par = casual.calibrated_par();
        let verdict = casual.verdict(calibrated_par);
        let accepted = verdict == "ok";
        attempts.push(Attempt {
            seed: candidate_seed,
            calibrated_par,
            casual_at_target_par: casual,
            verdict,
        });
        if accepted {
            file.set_par(calibrated_par);
            world.hole.par = calibrated_par;
            return Ok(CheckedHole {
                accepted: Some(Accepted { file, world }),
                attempts,
            });
        }
        candidate_seed = rerolls.next_u64();
    }
    Ok(CheckedHole {
        accepted: None,
        attempts,
    })
}

#[derive(Serialize)]
struct HoleReport {
    seed: u64,
    name: Option<String>,
    calibrated_par: Option<u32>,
    json: Option<String>,
    png: Option<String>,
    attempts: Vec<Attempt>,
}

#[derive(Serialize)]
struct BatchReport {
    par: u32,
    requested: usize,
    accepted: usize,
    attempts: usize,
    rejected: usize,
    /// Fraction of requested holes that needed a second or later candidate.
    reroll_rate: f64,
    contact_sheet: Option<String>,
    holes: Vec<HoleReport>,
}

pub(super) fn cmd_gen(args: &Args) -> Result<(), String> {
    args.req("seed")?;
    let seed = args.num("seed", 0u64)?;
    let count = args.num("count", 1usize)?;
    if count == 0 {
        return Err("--count must be at least 1".into());
    }
    let size = args
        .get("size")
        .map(|v| {
            v.split_once('x')
                .and_then(|(w, h)| Some((w.parse().ok()?, h.parse().ok()?)))
                .ok_or_else(|| {
                    format!("--size: expected width x height in tiles like 17x38, got '{v}'")
                })
        })
        .transpose()?;
    let params = Params {
        par: args.num("par", 4)?,
        size,
        difficulty: args.num("difficulty", 0.5)?,
    };
    let clubs = load_clubs(args)?;
    let png_dir = args.get("png").map(Path::new);
    let json_dir = args.get("json").map(Path::new);

    let mut frames = Vec::new();
    let mut holes = Vec::new();
    let mut accepted = 0;
    let mut attempts = 0;
    let mut rerolled = 0;
    for i in 0..count {
        let seed = seed.wrapping_add(i as u64);
        let checked = generate_checked(seed, params, &clubs).map_err(report_diags)?;
        attempts += checked.attempts.len();
        rerolled += usize::from(checked.attempts.len() > 1);
        let mut report = HoleReport {
            seed,
            name: None,
            calibrated_par: None,
            json: None,
            png: None,
            attempts: checked.attempts,
        };
        if let Some(hole) = checked.accepted {
            accepted += 1;
            // Keep the index in the filenames and contact sheet order.
            let stem = format!("{accepted:03}-par{}-{seed}", params.par);
            if let Some(dir) = json_dir {
                std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
                let path = dir.join(format!("{stem}.json"));
                let json = serde_json::to_string_pretty(&hole.file).map_err(|e| e.to_string())?;
                std::fs::write(&path, format!("{json}\n"))
                    .map_err(|e| format!("{}: {e}", path.display()))?;
                report.json = Some(path.display().to_string());
            }
            if let Some(dir) = png_dir {
                let path = dir.join(format!("{stem}.png"));
                let image = overview(&hole.world);
                write_png(&path, &image)?;
                frames.push(image);
                report.png = Some(path.display().to_string());
            }
            report.calibrated_par = Some(hole.world.hole.par);
            report.name = Some(hole.world.hole.name);
        }
        holes.push(report);
    }
    let sheet = match png_dir {
        Some(dir) if !frames.is_empty() => {
            let path = dir.join("contact.png");
            write_png(&path, &contact_sheet(&frames, None))?;
            Some(path.display().to_string())
        }
        _ => None,
    };
    print_json(&BatchReport {
        par: params.par,
        requested: count,
        accepted,
        attempts,
        rejected: attempts - accepted,
        reroll_rate: rerolled as f64 / count as f64,
        contact_sheet: sheet,
        holes,
    });
    if accepted < count {
        return Err(format!(
            "{} of {count} holes exhausted all {MAX_ATTEMPTS} candidates",
            count - accepted
        ));
    }
    Ok(())
}

fn overview(world: &World) -> Canvas {
    let bounds = Bounds::of(&world.hole, 1.0);
    let mut scene = Scene::new();
    scene.set_viewport(bounds.width(), bounds.height());
    let mut ui = Ui::idle(world);
    ui.hud = false;
    golf_view::render(&mut scene, world, &ui)
}

#[cfg(test)]
mod tests {
    use super::*;
    use golf_sim::{Hole, parse_clubs};

    fn clubs() -> Vec<Club> {
        parse_clubs("clubs.json", include_str!("../../../content/clubs.json")).unwrap()
    }

    #[test]
    fn gate_finds_finishable_holes_across_all_layouts() {
        let clubs = clubs();
        // Twelve independent generations: run them on all cores so this
        // test doesn't dominate `cargo test --workspace`.
        std::thread::scope(|scope| {
            let cases: Vec<_> = (3..=5)
                .flat_map(|par| (20..=23).map(move |seed| (par, seed)))
                .map(|(par, seed)| {
                    let clubs = &clubs;
                    let check = move || {
                        let params = Params {
                            par,
                            ..Params::default()
                        };
                        let checked = generate_checked(seed, params, clubs).unwrap();
                        let accepted = checked.accepted.expect("finishable candidate");
                        let final_attempt = checked.attempts.last().unwrap();
                        assert!(final_attempt.casual_at_target_par.unfinished_pct <= 10.0);
                        assert_eq!(accepted.world.hole.par, final_attempt.calibrated_par);
                    };
                    (par, seed, scope.spawn(check))
                })
                .collect();
            for (par, seed, case) in cases {
                if let Err(panic) = case.join() {
                    eprintln!("par {par} seed {seed} failed");
                    std::panic::resume_unwind(panic);
                }
            }
        });
    }

    #[test]
    fn gate_is_repeatable_and_exports_the_calibrated_par() {
        let clubs = clubs();
        let params = Params {
            par: 3,
            difficulty: 0.8,
            ..Params::default()
        };
        let (first, again) = std::thread::scope(|scope| {
            let again = scope.spawn(|| generate_checked(0, params, &clubs).unwrap());
            let first = generate_checked(0, params, &clubs).unwrap();
            (first, again.join().unwrap())
        });
        assert!(first.attempts.len() > 1);
        assert_ne!(first.attempts[0].verdict, "ok");
        assert_ne!(first.attempts.last().unwrap().calibrated_par, params.par);
        assert_eq!(
            serde_json::to_string(&first.attempts).unwrap(),
            serde_json::to_string(&again.attempts).unwrap()
        );

        let accepted = first.accepted.unwrap();
        let json = serde_json::to_string(&accepted.file).unwrap();
        assert_eq!(
            json,
            serde_json::to_string(&again.accepted.unwrap().file).unwrap()
        );
        let loaded = World::new(
            Hole::parse("export.json", &json).unwrap(),
            clubs,
            accepted.world.seed,
        );
        let casual = evaluate_casual(&loaded);
        assert_eq!(casual.verdict(loaded.hole.par), "ok");
        assert_eq!(casual.calibrated_par(), loaded.hole.par);
        assert_eq!(loaded.hole.par, accepted.world.hole.par);
    }
}
