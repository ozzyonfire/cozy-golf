use std::path::{Path, PathBuf};

use golf_app::{App, Bests, Content, Play, ScoreStage};
use golf_sim::{Event, HoleScore, Phase, Round, RoundInput, RoundReplay, RoundTotal, World};
use golf_view::round::Screen;

use super::{Args, DT, configure, load_clubs, load_hole, print_json, read, write_frame_png};

fn write_frame(args: &Args, app: &mut App) -> Result<(), String> {
    let Some(path) = args.get("png") else {
        return Ok(());
    };
    write_frame_png(args, Path::new(path), app)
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
        .map(|p| load_hole(p).map(|h| (p.clone(), h)))
        .collect::<Result<Vec<_>, _>>()?;
    let clubs = load_clubs(args)?;
    let round = Round::new(holes.iter().map(|(_, h)| h.clone()).collect(), clubs.clone(), replay.seed)?
        .with_legacy_penalties(replay.version == RoundReplay::LEGACY_VERSION);
    let content = Content { holes, clubs, run: None };
    let mut app = App::with_play(content, Play::Round(round));
    configure(&mut app, args)?;
    let mut relief = Vec::new();

    for (i, input) in replay.inputs.into_iter().enumerate() {
        let hole = app.round().map_or(0, Round::index) + 1;
        let rejected = |reason: &str| format!("{path}: input {} (hole {hole}): {reason}", i + 1);
        if input == RoundInput::Advance {
            if !app.advance_hole() {
                return Err(rejected("no next hole available"));
            }
            app.close_menus();
            continue;
        }
        app.close_menus();
        app.submit(input);
        let events = app.tick(DT);
        if let Some(Event::Rejected { reason }) = events.first() {
            return Err(rejected(reason));
        }
        relief.extend(events.iter().filter_map(relief_event));
        while app.world().phase == Phase::Moving {
            let events = app.tick(DT);
            relief.extend(events.iter().filter_map(relief_event));
        }
    }

    let round = app.round().expect("a round replay plays a round");
    let screen = match (round.is_complete(), round.world().phase) {
        (true, _) => Some(Screen::Summary),
        (_, Phase::Holed) => Some(Screen::Scorecard),
        _ => None,
    };
    let total = round.total();
    let summary = serde_json::json!({
        "seed": replay.seed,
        "hole": round.index() + 1,
        "complete": round.is_complete(),
        "scores": round.scores(),
        "total": total,
        "vs_par": total.vs_par(),
        "last": round.world().snapshot(),
        "relief": relief,
    });
    let bests = Bests {
        holes: round.scores().iter().map(|s| s.strokes).collect(),
        round: round.is_complete().then_some(total.strokes),
    };
    app.set_bests(bests);
    match screen {
        Some(screen) => app.show(screen),
        None => app.close_menus(),
    }
    write_frame(args, &mut app)?;
    print_json(&summary);
    Ok(())
}

pub fn stage(args: &Args, name: &str) -> Result<(), String> {
    let screen = match name {
        "title" => Screen::Title,
        "stamps" => Screen::Stamps,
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
    let mut app = App::for_hole_at(paths[index].to_string_lossy().into_owned(), world, Vec::new());
    configure(&mut app, args)?;
    app.stage_scores(ScoreStage {
        index,
        scores: scores.clone(),
        best_holes,
        best_round: (screen == Screen::Summary).then(|| total.strokes.saturating_sub(1)),
    });
    if screen == Screen::Stamps {
        app.merge_stamp_book(super::run::stamp_book(args)?);
    }
    app.show(screen);
    app.stage_page(args.num("page", 0)?);
    write_frame(args, &mut app)?;
    super::state::dump(&app, args)?;
    print_json(
        &serde_json::json!({ "screen": name, "scores": scores, "total": total, "vs_par": total.vs_par() }),
    );
    Ok(())
}
