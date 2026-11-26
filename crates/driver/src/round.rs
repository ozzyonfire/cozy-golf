use std::path::{Path, PathBuf};

use golf_sim::{Event, HoleScore, Phase, Round, RoundInput, RoundReplay, RoundTotal, World};
use golf_view::round::{Screen, Ui};
use golf_view::{Canvas, Scene, display::Display};

use super::{
    Args, load_clubs, load_hole, new_scene, print_json, read, render_frame, ui_for, write_frame_png,
};

fn write_frame(
    args: &Args,
    scene: &mut Scene,
    display: &Display,
    world: &World,
    screen: Option<Ui<'_>>,
) -> Result<(), String> {
    let Some(path) = args.get("png") else {
        return Ok(());
    };
    let frame = if let Some(ui) = screen {
        let mut course = Canvas::new(display.world.w, display.world.h, golf_view::palette::SKY[0]);
        scene.render_round(world, ui, &mut course, display.ui);
        display.composite(&course, scene.ui_canvas())
    } else {
        render_frame(scene, display, world, &ui_for(world, args, None), 1)
    };
    write_frame_png(args, Path::new(path), frame)
}

fn relief_event(event: &Event) -> Option<golf_sim::ReliefTaken> {
    match event {
        Event::Relief(taken) => Some(*taken),
        _ => None,
    }
}

pub fn replay(args: &Args) -> Result<(), String> {
    let path = args.req("replay")?;
    let replay: RoundReplay =
        serde_json::from_str(&read(Path::new(path))?).map_err(|e| format!("{path}: {e}"))?;
    if !matches!(replay.version, RoundReplay::VERSION | RoundReplay::LEGACY_VERSION) {
        return Err(format!(
            "{path}: unsupported round replay version {}",
            replay.version
        ));
    }
    let holes = replay
        .holes
        .iter()
        .map(|p| load_hole(p))
        .collect::<Result<Vec<_>, _>>()?;
    let mut round = Round::new(holes, load_clubs(args)?, replay.seed)?
        .with_legacy_penalties(replay.version == RoundReplay::LEGACY_VERSION);
    let mut relief = Vec::new();
    let (mut scene, display) = new_scene(args)?;

    for (i, input) in replay.inputs.into_iter().enumerate() {
        let advance = input == RoundInput::Advance;
        let events = round.step(Some(input));
        if let Some(Event::Rejected { reason }) = events.first() {
            return Err(format!(
                "{path}: input {} (hole {}): {reason}",
                i + 1,
                round.index() + 1
            ));
        }
        relief.extend(events.iter().filter_map(relief_event));
        if advance {
            scene.reset();
        } else {
            scene.on_step(round.world(), &events);
            while round.world().phase == Phase::Moving {
                let events = round.step(None);
                relief.extend(events.iter().filter_map(relief_event));
                scene.on_step(round.world(), &events);
            }
        }
    }

    let screen = match (round.is_complete(), round.world().phase) {
        (true, _) => Some(Screen::Summary),
        (_, Phase::Holed) => Some(Screen::Scorecard),
        _ => None,
    };
    let total = round.total();
    let best_holes: Vec<_> = round.scores().iter().map(|s| s.strokes).collect();
    let ui = screen.map(|screen| Ui {
        screen,
        index: round.index(),
        scores: round.scores().into(),
        total,
        best_round: round.is_complete().then_some(total.strokes),
        best_holes: best_holes.as_slice().into(),
        page: 0,
        muted: args.get("muted") == Some("true"),
    });
    write_frame(args, &mut scene, &display, round.world(), ui)?;
    print_json(&serde_json::json!({
        "seed": replay.seed,
        "hole": round.index() + 1,
        "complete": round.is_complete(),
        "scores": round.scores(),
        "total": total,
        "vs_par": total.vs_par(),
        "last": round.world().snapshot(),
        "relief": relief,
    }));
    Ok(())
}

pub fn stage(args: &Args, name: &str) -> Result<(), String> {
    let screen = match name {
        "title" => Screen::Title,
        "intro" => Screen::Intro,
        "holed" => Screen::Holed,
        "scorecard" => Screen::Scorecard,
        "summary" => Screen::Summary,
        _ => return Err(format!("--screen: unknown screen '{name}'")),
    };
    let dir = PathBuf::from(args.get("content").unwrap_or("content")).join("holes");
    let entries = std::fs::read_dir(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let mut paths: Vec<_> = entries
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|ext| ext == "json"))
        .collect();
    paths.sort();
    let holes = paths
        .iter()
        .map(|p| load_hole(&p.to_string_lossy()))
        .collect::<Result<Vec<_>, _>>()?;
    if holes.is_empty() {
        return Err(format!("{}: no holes to stage", dir.display()));
    }

    let default_no = if screen == Screen::Summary {
        holes.len()
    } else {
        1
    };
    let index = args
        .num("hole-no", default_no)?
        .checked_sub(1)
        .filter(|i| *i < holes.len())
        .ok_or_else(|| format!("--hole-no: expected 1..={}", holes.len()))?;
    let finished = match screen {
        Screen::Summary => holes.len(),
        Screen::Holed | Screen::Scorecard => index + 1,
        _ => 0,
    };
    let scores: Vec<_> = holes
        .iter()
        .enumerate()
        .map(|(i, h)| {
            let strokes = match i % 3 {
                0 => h.par.saturating_sub(1).max(1),
                1 => h.par,
                _ => h.par + 2,
            };
            HoleScore {
                name: h.name.clone(),
                par: h.par,
                strokes: (i < finished).then_some(strokes),
            }
        })
        .collect();
    let total = RoundTotal::from_scores(&scores);
    let best_holes: Vec<_> = scores
        .iter()
        .map(|s| Some(s.strokes.map_or(s.par, |n| n.min(s.par))))
        .collect();
    let mut world = World::new(
        holes[index].clone(),
        load_clubs(args)?,
        args.num("seed", 1)?,
    );
    if finished > 0 {
        world.phase = Phase::Holed;
        world.ball.pos = world.hole.cup;
        world.strokes = scores[index].strokes.unwrap_or(world.hole.par);
    }
    let ui = Ui {
        screen,
        index,
        scores: scores.as_slice().into(),
        total,
        best_holes: best_holes.as_slice().into(),
        page: args.num("page", 0)?,
        muted: args.get("muted") == Some("true"),
        best_round: (screen == Screen::Summary).then(|| total.strokes.saturating_sub(1)),
    };
    let (mut scene, display) = new_scene(args)?;
    write_frame(args, &mut scene, &display, &world, Some(ui))?;
    print_json(
        &serde_json::json!({ "screen": name, "scores": scores, "total": total, "vs_par": total.vs_par() }),
    );
    Ok(())
}
