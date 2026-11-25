//! Driver integration for procedural holes, including the shared autoplay gate.

use crate::{
    AUTOPLAY_MAX_STROKES, Args, Verdict, autoplay, contact_sheet, load_clubs, print_json,
    report_diags, write_png,
};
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
    pub strokes: u32,
    pub holed: bool,
    pub verdict: &'static str,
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
        let file = generate_file(candidate_seed, params)?;
        let hole = file.validate(&format!("generated hole seed {candidate_seed}"))?;
        let mut world = World::new(hole, clubs.to_vec(), candidate_seed);
        autoplay(&mut world, AUTOPLAY_MAX_STROKES);
        let verdict = Verdict::from_world(&world);
        attempts.push(Attempt {
            seed: candidate_seed,
            strokes: world.strokes,
            holed: world.phase == golf_sim::Phase::Holed,
            verdict: verdict.message(),
        });
        if verdict == Verdict::Ok {
            let world = World::new(world.hole, world.clubs, candidate_seed);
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
    let bounds = Bounds::of(&world.hole);
    let mut scene = Scene::new();
    scene.set_viewport(bounds.width(), bounds.height());
    let mut ui = Ui::idle(world);
    ui.hud = false;
    golf_view::render(&mut scene, world, &ui)
}

#[cfg(test)]
mod tests {
    use super::*;
    use golf_sim::{Phase, r#gen::generate, parse_clubs};

    fn clubs() -> Vec<Club> {
        parse_clubs("clubs.json", include_str!("../../../content/clubs.json")).unwrap()
    }

    #[test]
    fn first_attempts_are_finishable_at_least_nine_times_in_ten_per_par() {
        let clubs = clubs();
        let samples = 12;
        for par in 3..=5 {
            let params = Params {
                par,
                ..Params::default()
            };
            let finished = (20..20 + samples)
                .filter(|&seed| {
                    let hole = generate(seed, params).unwrap();
                    let mut world = World::new(hole, clubs.clone(), seed);
                    autoplay(&mut world, AUTOPLAY_MAX_STROKES);
                    world.phase == Phase::Holed
                })
                .count();
            assert!(
                finished * 100 >= samples as usize * 90,
                "par {par}: {finished}/{samples} finished"
            );
        }
    }

    #[test]
    fn gate_is_repeatable_and_emits_only_holes_within_one_stroke_of_par() {
        let clubs = clubs();
        let params = Params {
            par: 3,
            ..Params::default()
        };
        // Exercise the retry path on a compact hole where the bot can ace.
        let params = Params {
            size: Some((14, 22)),
            ..params
        };
        let first = generate_checked(1, params, &clubs).unwrap();
        let again = generate_checked(1, params, &clubs).unwrap();
        assert!(first.attempts.len() > 1);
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
        let mut loaded = World::new(
            golf_sim::Hole::parse("export.json", &json).unwrap(),
            clubs,
            1,
        );
        autoplay(&mut loaded, AUTOPLAY_MAX_STROKES);
        assert!(Verdict::from_world(&loaded) == Verdict::Ok);
        assert_eq!(loaded.strokes, first.attempts.last().unwrap().strokes);
    }
}
