//! `play --script`: drive the game's own App with taps, drags, keys and
//! waits, and snapshot frames along the way.

use std::path::{Path, PathBuf};

use golf_app::script::Step;
use golf_app::{App, Content};
use serde_json::json;

use super::{Args, configure, load_clubs, load_hole, print_json, read, run, setup, stage_ball, stage_preview, write_frame_png};

/// Every hole in the content directory, in course order.
pub fn load_holes(args: &Args) -> Result<Vec<(String, golf_sim::Hole)>, String> {
    let dir = PathBuf::from(args.get("content").unwrap_or("content")).join("holes");
    let entries = std::fs::read_dir(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let mut paths: Vec<_> = entries
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|ext| ext == "json"))
        .collect();
    paths.sort();
    let holes = paths
        .iter()
        .map(|p| {
            let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            load_hole(&p.to_string_lossy()).map(|h| (name, h))
        })
        .collect::<Result<Vec<_>, _>>()?;
    if holes.is_empty() {
        return Err(format!("{}: no holes", dir.display()));
    }
    Ok(holes)
}

fn state(app: &App, step: usize) -> serde_json::Value {
    let world = app.world();
    let target = app.target();
    json!({
        "step": step,
        "screen": app.round_screen().map(|s| format!("{s:?}").to_lowercase())
            .or_else(|| app.run_screen().map(|s| format!("run_{s:?}").to_lowercase())),
        "hole": world.hole.name,
        "phase": world.phase,
        "strokes": world.strokes,
        "ball": world.ball.pos,
        "club": app.club().id,
        "auto_club": app.is_auto_club(),
        "target": { "aim_deg": target.aim_deg, "distance": target.distance },
        "meter": app.meter().map(|m| json!({ "cursor": m.cursor, "power": m.power() })),
        "toast": app.toast_text(),
    })
}

pub fn cmd_play(args: &Args) -> Result<(), String> {
    let path = args.req("script")?;
    let steps: Vec<Step> = serde_json::from_str(&read(Path::new(path))?).map_err(|e| format!("{path}: {e}"))?;
    let mut app = if let Some(mut app) = super::state::load(args)? {
        if args.get("items").is_some() {
            let cards = run::staged_items(args, &app.content().clubs)?;
            app.stage_items(cards);
        }
        app
    } else if args.get("hole").is_some() || args.get("replay").is_some() {
        let (path, world, shots) = setup(args)?;
        if !shots.is_empty() {
            return Err("play: use taps and keys in --script instead of --shot(s)".into());
        }
        App::for_hole_at(path, world, run::staged_items(args, &load_clubs(args)?)?)
    } else {
        let clubs = load_clubs(args)?;
        let rules = run::load_content(args, &clubs)?;
        App::new(Content { holes: load_holes(args)?, clubs, run: Some(rules) })
    };
    configure(&mut app, args)?;
    stage_ball(&mut app, args)?;
    if args.get("state").is_none() || args.get("seed").is_some() {
        app.set_run_seed(args.num("seed", 1)?);
    }
    stage_preview(&mut app, args)?;
    app.render();

    let mut log = vec![state(&app, 0)];
    for (i, step) in steps.iter().enumerate() {
        app.run_step(step, &mut |app, png| write_frame_png(args, Path::new(png), app))
            .map_err(|e| format!("{path}: step {}: {e}", i + 1))?;
        log.push(state(&app, i + 1));
    }
    if let Some(png) = args.get("png") {
        write_frame_png(args, Path::new(png), &mut app)?;
    }
    super::state::dump(&app, args)?;
    let swings = match app.play() {
        golf_app::Play::Round(round) => json!(round.inputs()),
        golf_app::Play::Run(run) => json!(run.replay().inputs),
        golf_app::Play::Hole { .. } => serde_json::Value::Null,
    };
    print_json(&json!({ "steps": log, "inputs": swings, "last": app.world().snapshot() }));
    Ok(())
}
