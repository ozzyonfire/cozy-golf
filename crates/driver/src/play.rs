//! `play --script`: drive the game's own App with taps, drags, keys and
//! waits, and snapshot frames along the way.

use std::path::{Path, PathBuf};

use golf_app::script::{Point, Step};
use golf_sim::{Phase, RoundInput, Swing};
use serde::Deserialize;
use golf_app::{App, Content};
use golf_view::raster::Canvas;
use serde_json::json;

use super::{
    Args, configure, load_clubs, load_hole, parse_crop, print_json, read, run, setup, stage_ball, stage_preview,
    tile_sheet, write_frame_png, write_png,
};

/// Default ticks between `play --contact` frames: half a second, so a
/// 10-second script samples 20 frames and leaves room for `png`/`mark` ones.
const CONTACT_EVERY: u64 = 30;
/// Default columns: 8 × 195 px frames keep the sheet about 1600 px wide.
const CONTACT_COLS: usize = 8;


#[derive(Deserialize)]
#[serde(untagged)]
enum ScriptStep {
    Input(Step),
    /// Submit a known shot and let it settle through the same App ticks as a tapped swing.
    Swing { swing: Swing },
}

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
    if let Some(screen) = args.get("screen") {
        if !matches!(screen, "map" | "runstatus" | "clubhouse" | "meadow") || args.get("state").is_some() {
            return Err("play --screen expects map, runstatus, clubhouse or meadow without --state".into());
        }
        args.req("script")?;
        return run::stage(args, screen);
    }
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
    scripted(args, app)
}

pub(super) fn scripted(args: &Args, mut app: App) -> Result<(), String> {
    let path = args.req("script")?;
    let steps: Vec<ScriptStep> = serde_json::from_str(&read(Path::new(path))?).map_err(|e| format!("{path}: {e}"))?;
    app.render();

    let mut sheet = match args.get("contact") {
        Some(_) => Some(Contact::new(args)?),
        None => None,
    };
    if let Some(sheet) = &mut sheet {
        sheet.add(&mut app, "0 start".into());
    }
    let mut log = vec![state(&app, 0)];
    for (i, step) in steps.iter().enumerate() {
        let description = match step {
            ScriptStep::Input(step) => describe(step),
            ScriptStep::Swing { swing } => format!("swing {}", swing.club),
        };
        let label = format!("{} {description}", i + 1);
        let mut on_tick = |app: &mut App| {
            if let Some(sheet) = &mut sheet {
                sheet.tick(app, &label);
            }
        };
        let result = match step {
            ScriptStep::Input(step) => {
                app.run_step_observed(step, &mut |app, png| write_frame_png(args, Path::new(png), app), &mut on_tick)
            }
            ScriptStep::Swing { swing } => scripted_swing(&mut app, swing.clone(), &mut on_tick),
        };
        result.map_err(|e| format!("{path}: step {}: {e}", i + 1))?;
        if let Some(sheet) = &mut sheet
            && matches!(step, ScriptStep::Input(Step::Png { .. } | Step::Mark { .. }))
        {
            sheet.add(&mut app, label);
        }
        log.push(state(&app, i + 1));
    }
    if let Some(png) = args.get("png") {
        write_frame_png(args, Path::new(png), &mut app)?;
    }
    let contact = match (sheet, args.get("contact")) {
        (Some(mut sheet), Some(out)) => {
            sheet.finish(&mut app, steps.len());
            let canvas = sheet.render(args)?;
            write_png(Path::new(out), &canvas)?;
            json!({
                "path": out,
                "every": sheet.every,
                "cols": sheet.cols,
                "size": [canvas.w, canvas.h],
                "hash": super::golden::hash(&canvas),
                "frames": sheet.labels,
            })
        }
        _ => serde_json::Value::Null,
    };
    super::state::dump(&app, args)?;
    let swings = match app.play() {
        golf_app::Play::Round(round) => json!(round.inputs()),
        golf_app::Play::Run(run) => json!(run.replay().inputs),
        golf_app::Play::Hole { .. } => serde_json::Value::Null,
    };
    let mut report = json!({ "steps": log, "inputs": swings, "last": app.world().snapshot() });
    if !contact.is_null() {
        report["contact"] = contact;
    }
    print_json(&report);
    Ok(())
}

fn scripted_swing(app: &mut App, swing: Swing, on_tick: &mut dyn FnMut(&mut App)) -> Result<(), String> {
    if app.world().phase != Phase::Aiming || app.run_screen().is_some() || app.round_screen().is_some() {
        return Err("a scripted swing requires the ball to be ready in play".into());
    }
    app.submit(RoundInput::Swing(swing));
    loop {
        let events = app.tick(golf_sim::DT);
        app.render();
        on_tick(app);
        for event in events {
            if let golf_sim::Event::Rejected { reason } = event {
                return Err(reason);
            }
        }
        if app.world().phase != Phase::Moving {
            return Ok(());
        }
    }
}

/// `play --contact`: frames sampled every `every` ticks of the session plus
/// one at each `png` and `mark` step, each labelled "STEP KIND T<tick>".
struct Contact {
    every: u64,
    cols: usize,
    tick: u64,
    /// Tick of the last frame added, so the closing frame isn't a duplicate.
    last: Option<u64>,
    frames: Vec<Canvas>,
    labels: Vec<String>,
}

impl Contact {
    fn new(args: &Args) -> Result<Self, String> {
        Ok(Contact {
            every: args.num("every", CONTACT_EVERY)?.max(1),
            cols: args.num("cols", CONTACT_COLS)?.max(1),
            tick: 0,
            last: None,
            frames: Vec::new(),
            labels: Vec::new(),
        })
    }

    fn add(&mut self, app: &mut App, label: String) {
        self.frames.push(app.frame());
        self.labels.push(format!("{label} T{}", self.tick));
        self.last = Some(self.tick);
    }

    fn tick(&mut self, app: &mut App, label: &str) {
        self.tick += 1;
        if self.tick.is_multiple_of(self.every) {
            self.add(app, label.to_string());
        }
    }

    /// Close the sheet on the final frame unless it's already the last one.
    fn finish(&mut self, app: &mut App, steps: usize) {
        if self.last != Some(self.tick) {
            self.add(app, format!("{steps} end"));
        }
    }

    fn render(&self, args: &Args) -> Result<Canvas, String> {
        Ok(tile_sheet(&self.frames, &self.labels, self.cols, parse_crop(args)?, true))
    }
}

/// Short label for a step: "tap swing", "wait 0.5", "png aim".
fn describe(step: &Step) -> String {
    let point = |p: &Point| match p {
        Point::Ui([x, y]) => format!("{x},{y}"),
        Point::World { world: [x, y] } => format!("w{x},{y}"),
        Point::Named(name) => name.clone(),
    };
    let key = |k: &golf_app::Key| serde_json::to_value(k).ok().and_then(|v| v.as_str().map(str::to_owned)).unwrap_or_default();
    match step {
        Step::Tap { tap } => format!("tap {}", point(tap)),
        Step::Drag { drag } => format!("drag {}>{}", point(&drag.from), point(&drag.to)),
        Step::Pinch { pinch } => format!("pinch {}>{}", pinch.from, pinch.to),
        Step::Key { key: k } => format!("key {}", key(k)),
        Step::Hold { hold, secs } => format!("hold {} {secs}", key(hold)),
        Step::Wait { wait } => format!("wait {wait}"),
        Step::Png { png } => {
            let stem = Path::new(png).file_stem().map(|s| s.to_string_lossy().into_owned());
            format!("png {}", stem.unwrap_or_else(|| png.clone()))
        }
        Step::Mark { mark } => format!("mark {mark}"),
    }
}
