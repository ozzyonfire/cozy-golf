use std::path::{Path, PathBuf};

use golf_driver::evaluation::{Bot, Skill};
use golf_sim::content::{Reward, RunContent, parse_run_content};
use golf_sim::rng::Rng;
use golf_sim::run::{Run, RunInput, RunPhase, RunReplay};
use golf_sim::{Club, Swing};
use golf_view::run::Screen;
use golf_view::{Canvas, art::Art};
use serde::Serialize;
use serde_json::json;

use super::{Args, load_clubs, new_scene, print_json, read, report_diags, ui_for, write_frame_png};

pub fn load_content(args: &Args, clubs: &[Club]) -> Result<RunContent, String> {
    let path = PathBuf::from(args.get("content").unwrap_or("content")).join("run.json");
    let data = parse_run_content(&path.display().to_string(), &read(&path)?, clubs)
        .map_err(report_diags)?;
    let art = Art::load().map_err(|errors| errors.join("\n"))?;
    for (i, u) in data.upgrades().iter().enumerate() {
        if art.get_sprite(&u.id).is_none() {
            return Err(format!(
                "{}:upgrades[{i}].id: error: no sprite named '{}'\n    hint: add this id to content/art/sprites.txt",
                path.display(),
                u.id
            ));
        }
    }
    Ok(data)
}

#[derive(Serialize)]
struct Pick {
    after_hole: usize,
    offers: Vec<String>,
    index: usize,
    picked: String,
}

fn apply(run: &mut Run, input: RunInput, picks: &mut Vec<Pick>) -> Result<(), String> {
    if let RunInput::Choose { index } = input {
        let offers: Vec<_> = run.offers().map(|u| u.id.clone()).collect();
        run.apply(input)?;
        picks.push(Pick {
            after_hole: run.index() + 1,
            picked: offers[index].clone(),
            offers,
            index,
        });
    } else {
        run.apply(input)?;
    }
    Ok(())
}

fn setup(args: &Args) -> Result<(Run, Vec<Pick>), String> {
    let replay = args
        .get("replay")
        .map(|path| {
            let replay: RunReplay = serde_json::from_str(&read(Path::new(path))?)
                .map_err(|e| format!("{path}: {e}"))?;
            if !RunReplay::supports(replay.version) {
                return Err(format!(
                    "{path}: unsupported run replay version {}",
                    replay.version
                ));
            }
            Ok::<_, String>(replay)
        })
        .transpose()?;
    let seed = replay
        .as_ref()
        .map_or_else(|| args.num("seed", 1), |r| Ok(r.seed))?;
    let clubs = load_clubs(args)?;
    let version = replay.as_ref().map_or(RunReplay::VERSION, |r| r.version);
    let mut run = Run::with_version(seed, &clubs, load_content(args, &clubs)?, version)
        .map_err(report_diags)?;
    let mut picks = Vec::new();
    if let Some(replay) = replay {
        for (i, input) in replay.inputs.into_iter().enumerate() {
            apply(&mut run, input, &mut picks)
                .map_err(|e| format!("run replay input {}: {e}", i + 1))?;
        }
    }
    Ok((run, picks))
}

fn choose(run: &mut Run, policy: &str, picks: &mut Vec<Pick>, rng: &mut Rng) -> Result<(), String> {
    let index = if policy == "random" {
        (rng.next_u64() % run.offers().len() as u64) as usize
    } else {
        run.offers()
            .position(|u| {
                matches!(
                    (&u.reward, policy),
                    (Reward::Relic { .. }, "relic") | (Reward::Club { .. }, "club")
                )
            })
            .unwrap_or(0)
    };
    apply(run, RunInput::Choose { index }, picks)
}

fn choose_route(run: &mut Run, policy: &str, rng: &mut Rng) -> Result<(), String> {
    let index = if policy == "random" {
        (rng.next_u64() % run.routes().len() as u64) as usize
    } else {
        0
    };
    run.apply(RunInput::ChooseRoute { index })
}

fn play_hole(run: &mut Run, skill: Skill) -> Result<(), String> {
    let mut bot = Bot::new(skill, run.world().seed);
    while run.phase() == RunPhase::Playing {
        if let Some(choice) = bot.relief_choice(run.world()) {
            run.apply(RunInput::Relief(choice))?;
            continue;
        }
        let swing = bot
            .next_swing(run.world())
            .ok_or("autoplay found no shot")?;
        run.apply(RunInput::Swing(swing))?;
    }
    Ok(())
}

pub fn simulate(args: &Args) -> Result<(), String> {
    let policy = args.get("picks").unwrap_or("first");
    if !matches!(policy, "first" | "random" | "relic" | "club") {
        return Err("--picks must be first, random, relic or club".into());
    }
    let skill = args.get("skill").unwrap_or("perfect").parse::<Skill>()?;
    let (mut run, mut picks) = setup(args)?;
    if args.get("replay").is_none() {
        let mut rng = Rng::new(run.world().seed ^ 0x524F_5554_4550_4943);
        while !run.is_finished() {
            play_hole(&mut run, skill)?;
            if run.phase() == RunPhase::Offer {
                choose(&mut run, policy, &mut picks, &mut rng)?;
                choose_route(&mut run, policy, &mut rng)?;
            }
        }
    }
    let replay = run.replay();
    if let Some(path) = args.get("out") {
        let data = serde_json::to_string_pretty(&replay).map_err(|e| e.to_string())?;
        std::fs::write(path, data).map_err(|e| format!("{path}: {e}"))?;
    }
    print_json(&report(&run, &picks, replay.seed));
    Ok(())
}

fn report(run: &Run, picks: &[Pick], seed: u64) -> serde_json::Value {
    let holes: Vec<_> = run
        .scores()
        .iter()
        .zip(run.hole_seeds())
        .enumerate()
        .map(|(i, (s, seed))| {
            let route = run.route_picks().iter().find(|pick| pick.hole == i + 1);
            json!({
                "hole": i + 1,
                "seed": seed,
                "name": s.name,
                "par": s.par,
                "strokes": s.strokes.or_else(|| (i == run.index()).then_some(run.world().strokes)),
                "holed": s.strokes.is_some(),
                "reached": i <= run.index(),
                "modifier": route.map(|pick| pick.route.modifier),
            })
        })
        .collect();
    json!({
        "seed": seed,
        "phase": run.phase(),
        "acorns": run.acorns(),
        "holes_reached": run.index() + 1,
        "holes_completed": run.scores().iter().filter(|s| s.strokes.is_some()).count(),
        "total": run.total(),
        "vs_par": run.total().vs_par(),
        "holes": holes,
        "picks": picks,
        "routes": run.route_picks(),
        "relief": run.relief_taken(),
        "relics": run.relics().map(|(u, _)| &u.id).collect::<Vec<_>>(),
    })
}

pub fn stage(args: &Args, name: &str) -> Result<(), String> {
    let screen = match name {
        "runstart" => Some(Screen::Start),
        "offer" => Some(Screen::Offer),
        "route" => Some(Screen::Route),
        "runintro" => Some(Screen::Intro),
        "runend" => Some(Screen::End),
        _ => None,
    };
    let (mut run, mut picks) = setup(args)?;
    if args.get("replay").is_none() && screen != Some(Screen::Start) {
        let mut rng = Rng::new(0);
        play_hole(&mut run, Skill::Perfect)?;
        if screen != Some(Screen::Offer) && run.phase() == RunPhase::Offer {
            choose(&mut run, "relic", &mut picks, &mut rng)?;
        }
        if screen != Some(Screen::Route) && run.phase() == RunPhase::Route {
            choose_route(&mut run, "first", &mut rng)?;
        }
        if screen == Some(Screen::End) {
            while run.phase() == RunPhase::Playing {
                run.apply(RunInput::Swing(Swing {
                    club: "putter".into(),
                    aim_deg: 0.0,
                    power: 0.0,
                    accuracy: 0.0,
                    spin: golf_sim::Spin::NONE,
                    shot_type: golf_sim::ShotType::Normal,
                }))?;
            }
        }
    }
    let valid = match screen {
        Some(Screen::Start) => run.replay().inputs.is_empty(),
        Some(Screen::Offer) => run.phase() == RunPhase::Offer,
        Some(Screen::Route) => run.phase() == RunPhase::Route,
        Some(Screen::Intro) => run.phase() == RunPhase::Playing && run.world().strokes == 0,
        Some(Screen::End) => run.is_finished(),
        None => run.phase() == RunPhase::Playing,
    };
    if !valid {
        return Err(format!(
            "cannot stage '{name}' in phase {:?}; use a matching replay or another seed",
            run.phase()
        ));
    }
    if let Some(path) = args.get("png") {
        let (mut scene, display) = new_scene(args)?;
        let mut course = Canvas::new(display.world.w, display.world.h, golf_view::palette::INK);
        if let Some(screen) = screen {
            scene.render_run(
                &run,
                screen,
                args.get("touch") == Some("true"),
                &mut course,
                display.ui,
            );
        } else {
            let mut ui = ui_for(run.world(), args, None);
            ui.hole_no = run.index() + 1;
            scene.render_run_play(&run, &ui, &mut course, display.ui);
        }
        write_frame_png(
            args,
            Path::new(path),
            display.composite(&course, scene.ui_canvas()),
        )?;
    }
    let mut summary = report(&run, &picks, run.replay().seed);
    summary["screen"] = json!(name);
    summary["offers"] = json!(run.offers().map(|u| &u.id).collect::<Vec<_>>());
    summary["route_options"] = json!(run.routes().collect::<Vec<_>>());
    print_json(&summary);
    Ok(())
}
