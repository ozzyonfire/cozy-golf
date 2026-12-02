//! golf-driver: the single deterministic entry point for tests, tools and agents.
//! Everything prints JSON to stdout; diagnostics go to stderr.

use golf_driver::search::search;
use golf_sim::aim::{Dispersion, Target, auto_club, dispersion};
use golf_app::{App, Play, StagedShot, Viewport};
use golf_sim::lie::Stance;
use golf_sim::{Club, DT, Event, Hole, Phase, ReliefChoice, ReliefTaken, RoundInput, ShotType, Spin, Surface, Swing, V3, World, parse_clubs, score_name};
use golf_view::raster::Canvas;
use golf_view::sfx::{self, Cue};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

mod autoplay;
mod feel;
mod golden;
mod r#gen;
mod play;
mod round;
mod run;
mod state;

const USAGE: &str = "\
golf-driver <command> [options]     (alias: cargo drive <command> ...)

commands:
  validate [--content DIR]
      Parse and check all content. Compiler-style diagnostics on stderr.

  run (--hole FILE | --state FILE | --replay FILE) [--seed N] [--shots FILE] [--shot JSON]...
      [--png FILE] [--frames DIR] [--contact FILE] [--every N] [--scale N] [--trace FILE] [--sfx]
      Play shots headlessly as fast as possible. Prints a JSON report.
      A shot is {\"club\": \"iron\", \"power\": 0.8} plus optional
      \"aim_deg\" (absolute, world space) or \"aim_offset_deg\" (relative to the cup),
      \"accuracy\" (swing meter: 0 pure, -1 full hook, +1 full slice),
      \"shot\" (\"normal\", \"punch\", or \"flop\"), and
      \"spin\" (e.g. {\"top\":-1,\"side\":0.25} for backspin and right spin).
      Omit \"club\" to auto-select by distance to the cup.
      --png writes the final frame, --frames writes one PNG every N ticks
      while the ball moves, --contact tiles those frames into one sheet
      (--crop x,y,w,h zooms ×3 on a native-pixel region; also applies to --png), --trace writes one JSON snapshot per tick.
      --sfx includes a timeline of shot audio cues at their sim ticks.
      --ball x,y starts the ball at a playable world position for staging a lie.
      --wind x,y overrides the authored or seeded wind (also works with play).
      --state FILE loads a snapshot before staging; --dump-state FILE saves it after play.
      Final-frame staging: --preview SHOT (aim arc, ring, dispersion, meter notch, spin), --toast TEXT,
      --meter '{\"cursor\":0.6}' or '{\"cursor\":0.05,\"power\":0.7}' (swing meter),
      --hud false, --muted true, --touch true (touch hints). --size WxH sets the native
      viewport (default phone portrait 195x422; desktop 480x270).
      --screen-size WxH renders at physical size (e.g. 1170x2532). With it,
      --zoom min|max|OFFSET changes the course scale, and --crop uses physical pixels.
      --dpi D (with --screen-size) caps the HUD at 3 CSS px per native px, as the
      game does, e.g. --screen-size 2560x1440 --dpi 1 for a big desktop browser.
      --scale N multiplies the output (default 1 with --screen-size, otherwise 2).
      --settle TICKS keeps time running after the last shot so effects play out.
      --items ID[,ID] supplies a pouch for use_item actions in --shots.

  run --screen title|intro|holed|scorecard|summary [--date YYYY-MM-DD] [--png FILE] [--size WxH | --screen-size WxH] [--zoom min|max|OFFSET] [--muted true]
      Stage a round screen with sample scores. --hole-no N sets the backdrop.
      --date shows the Daily Trail entry on the title screen.

  run --screen stamps [--stamps ID,ID | --stamp-book FILE] [--rung N] [--size WxH] [--png FILE]
  run --screen runstart|caddie|offer|route|map|clubhouse|meadow|runintro|runstatus|runend [--seed N | --date YYYY-MM-DD] [--replay FILE] [--png FILE]
  run --screen runintro|runstatus|runend --hole-index 0..8 [--seed N | --date YYYY-MM-DD] [--png FILE]
      --strokes N plays up to N strokes on a staged runstatus hole.
      --goal-toast true plays until the staged hole goal is met.
      [--size WxH | --screen-size WxH] [--zoom min|max|OFFSET]
      Stage a run screen with optional --rung N, --caddie ID or a saved replay. --screen meadow accepts --event ID.
      For runstatus, --items ID[,ID]
      stages the pouch and --pouch-focus SLOT opens its tooltip (zero-based).

  play --script FILE [--hole FILE | --state FILE] [--dump-state FILE] [--seed N]
      [--ball x,y] [--wind x,y] [--items ID,ID] [--preview SHOT]
      [--size WxH | --screen-size WxH] [--touch true] [--png FILE]
      [--contact FILE [--every N] [--cols C] [--crop x,y,w,h]]
  play --screen caddie|map|runstatus|clubhouse|meadow --script FILE [run staging flags]
      Drive the game's App with scripted input, as a player would. The script is
      a JSON list of steps: {\"tap\":[x,y]} (UI native px), {\"tap\":{\"world\":[x,y]}},
      {\"tap\":\"swing\"} (named: swing, club_card, club_up, club_down, spin, sound,
      unplayable, normal, punch, flop, pouch1, pouch2, drop_beside, back_on_line,
      replay, relief_line, action, play_run, previous, next, rung_left, rung_right, card1..card3, ball,
      cup, ring), {\"drag\":{\"from\":P,\"to\":P,\"steps\"?:8,\"secs\"?:0}},
      {\"pinch\":{\"at\":P,\"from\":40,\"to\":80}}, {\"key\":\"space\"},
      {\"hold\":\"left\",\"secs\":0.5}, {\"wait\":SECS} (60 Hz ticks), {\"png\":\"out/x.png\"},
      {\"mark\":\"label\"} (a labelled frame for --contact, no PNG of its own).
      {\"swing\":{...}} submits a known shot and waits for it to settle.
      --contact tiles the session into one sheet: the first frame, one every N
      ticks (default 30), one at each png and mark step and the last, C across
      (default 8), labelled \"STEP KIND T<tick>\". --crop zooms each frame ×3.
      Without --hole it starts at the title screen with the whole course; --seed
      sets the Acorn Trail seed. --date YYYY-MM-DD enables Daily Trail. Prints the state after each step.

  runsim [--seed N | --date YYYY-MM-DD] [--skill novice|casual|good|perfect] [--picks first|random|relic|club|item] [--rung N] [--caddie ID] [--stamps ID,ID | --stamp-book FILE] [--out FILE]
  runsim --replay FILE
      Autoplay or replay Acorn Trail and report scores, goals, picks and items.

  round --replay FILE [--png FILE] [--size WxH | --screen-size WxH] [--zoom min|max|OFFSET]
      Play a round replay and report per-hole scores and the total.

  best --hole FILE [--seed N] [--shots FILE] [--club ID] [--top N]
      Brute-force search for the best next shot (after any --shots).

  feel [--content DIR]
      Measure flight, the swing meter, putting, lies and trees on controlled fixtures.

  bench --hole FILE [--frames N] [--size WxH | --screen-size WxH] [--zoom min|max|OFFSET]
      Time terrain build + per-frame render (sim preview included). Stage a lie with --ball x,y.

  art [--png FILE] [--scale N]
      Render every sprite on a labelled sheet (default out/art.png).

  autoplay --hole FILE [--seed N] [--skill novice|casual|good|perfect]
      [--trials N] [--max-strokes N] [--out FILE]
      Report seeded scores and a casual par verdict (default: 30 casual trials).
      The default stroke cap is 10. Unfinished trials score cap + 1.
      --out saves the first trial replay.

  golden [--bless] [--scene NAME[,NAME]]
      Render the staged scenes in content/golden/scenes.json (driver command
      lines, captured at --scale 1) and compare each frame with hashes.json.
      A mismatch writes expected | actual | diff to out/golden/<name>.png and
      exits non-zero. --bless accepts the new frames and expected PNGs.

  gen --seed N [--par 4] [--count K] [--difficulty 0.5] [--size WxH]
      [--png DIR] [--json DIR]
      Generate portrait holes and reroll candidates that miss the autoplay gate.
      --par chooses the layout. The casual median sets the exported par.
      --size is in tiles. --png writes whole-hole screenshots and a contact sheet.

common:
  --content DIR   content root (default: content)
";

// ---------------------------------------------------------------- args

struct Args {
    flags: HashMap<String, Vec<String>>,
}

impl Args {
    fn parse(raw: &[String]) -> Result<Args, String> {
        let mut flags: HashMap<String, Vec<String>> = HashMap::new();
        let mut it = raw.iter().peekable();
        while let Some(a) = it.next() {
            let Some(key) = a.strip_prefix("--") else {
                return Err(format!("unexpected argument '{a}'"));
            };
            let (key, val) = match key.split_once('=') {
                Some((k, v)) => (k.to_string(), v.to_string()),
                None if matches!(key, "sfx" | "bless") && it.peek().is_none_or(|v| v.starts_with("--")) => (key.into(), "true".into()),
                None => (key.to_string(), it.next().ok_or(format!("--{key} needs a value"))?.clone()),
            };
            flags.entry(key).or_default().push(val);
        }
        Ok(Args { flags })
    }
    fn get(&self, k: &str) -> Option<&str> {
        self.flags.get(k).and_then(|v| v.last()).map(String::as_str)
    }
    fn all(&self, k: &str) -> &[String] {
        self.flags.get(k).map_or(&[], Vec::as_slice)
    }
    fn req(&self, k: &str) -> Result<&str, String> {
        self.get(k).ok_or(format!("missing --{k}"))
    }
    fn num<T: std::str::FromStr>(&self, k: &str, default: T) -> Result<T, String> {
        self.get(k).map_or(Ok(default), |v| v.parse().map_err(|_| format!("--{k}: '{v}' is not a number")))
    }
}

// ---------------------------------------------------------------- content

fn report_diags(diags: Vec<golf_sim::Diagnostic>) -> String {
    for d in &diags {
        eprintln!("{d}");
    }
    format!("{} error(s)", diags.len())
}

fn read(path: &Path) -> Result<String, String> {
    std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))
}

fn load_clubs(args: &Args) -> Result<Vec<Club>, String> {
    let path = PathBuf::from(args.get("content").unwrap_or("content")).join("clubs.json");
    parse_clubs(&path.display().to_string(), &read(&path)?).map_err(report_diags)
}

fn load_hole(path: &str) -> Result<Hole, String> {
    Hole::parse(path, &read(Path::new(path))?).map_err(report_diags)
}

// ---------------------------------------------------------------- shots

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ShotSpec {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    club: Option<String>,
    power: f32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    aim_deg: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    aim_offset_deg: Option<f32>,
    /// Swing-meter strike quality: 0 pure, -1 full hook, +1 full slice.
    #[serde(default, skip_serializing_if = "is_zero")]
    accuracy: f32,
    #[serde(default, skip_serializing_if = "Spin::is_zero")]
    spin: Spin,
    #[serde(default, rename = "shot", skip_serializing_if = "ShotType::is_normal")]
    shot_type: ShotType,
}

fn is_zero(v: &f32) -> bool {
    *v == 0.0
}

impl ShotSpec {
    fn target(&self, world: &World) -> Target {
        let cup = Target::cup(world);
        Target {
            aim_deg: self.aim_deg.unwrap_or(cup.aim_deg + self.aim_offset_deg.unwrap_or(0.0)),
            ..cup
        }
    }

    fn resolve(&self, world: &World) -> Swing {
        let target = self.target(world);
        let club = self.club.clone().unwrap_or_else(|| {
            auto_club(world, target, self.spin, self.shot_type)
                .map(|index| world.clubs[index].id.clone()).unwrap_or_default()
        });
        Swing { club, aim_deg: target.aim_deg, power: self.power, accuracy: self.accuracy, spin: self.spin, shot_type: self.shot_type }
    }
}

impl From<&Swing> for ShotSpec {
    fn from(s: &Swing) -> Self {
        ShotSpec {
            club: Some(s.club.clone()),
            power: s.power,
            aim_deg: Some(s.aim_deg),
            aim_offset_deg: None,
            accuracy: s.accuracy,
            spin: s.spin,
            shot_type: s.shot_type,
        }
    }
}

/// `--meter '{"cursor":0.6}'` (waiting for the power tap) or
/// `--meter '{"cursor":0.05,"power":0.7}'` (power set, waiting for accuracy),
/// `--meter '{"cursor":0.4,"putt":true}'` (two-tap putting meter).
fn stage_meter(app: &mut App, v: &str) -> Result<(), String> {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct M {
        cursor: f32,
        power: Option<f32>,
        #[serde(default)]
        putt: Option<bool>,
    }
    let m: M = serde_json::from_str(v).map_err(|e| format!("--meter: {e} (expected {{\"cursor\": 0.6, \"power\"?: 0.7, \"putt\"?: true}})"))?;
    app.stage_meter(m.cursor, m.power, m.putt);
    Ok(())
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(untagged)]
enum Command {
    Swing(ShotSpec),
    Action(ScriptAction),
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum ScriptAction {
    DeclareUnplayable,
    Relief(ReliefChoice),
    UseItem { slot: usize },
}

impl ScriptAction {
    fn apply(self, world: &mut World, pouch: &mut Vec<golf_sim::content::Upgrade>) -> Result<Vec<Event>, String> {
        let events = match self {
            Self::DeclareUnplayable => world.declare_unplayable(),
            Self::Relief(choice) => world.take_relief(choice),
            Self::UseItem { slot } => {
                let Some(card) = pouch.get(slot) else { return Err("no item in that slot (use --items to stage the pouch)".into()) };
                let golf_sim::content::Reward::Item { effect } = card.reward else {
                    return Err("that slot does not contain a consumable".into());
                };
                world.use_item(effect)?;
                pouch.remove(slot);
                Vec::new()
            }
        };
        if let Some(Event::Rejected { reason }) = events.first() {
            return Err(reason.clone());
        }
        Ok(events)
    }
}

#[derive(Serialize, Deserialize)]
struct Replay {
    #[serde(default = "legacy_replay_version")]
    version: u32,
    hole: String,
    seed: u64,
    shots: Vec<Command>,
}

const REPLAY_VERSION: u32 = 2;

fn legacy_replay_version() -> u32 {
    1
}

fn collect_relief(events: &[Event], relief: &mut Vec<ReliefTaken>) {
    relief.extend(events.iter().filter_map(|event| match event {
        Event::Relief(taken) => Some(*taken),
        _ => None,
    }));
}

#[derive(Serialize)]
struct ShotReport {
    swing: Swing,
    shot: ShotType,
    auto_club: Option<String>,
    dispersion: Option<Dispersion>,
    lie: Surface,
    stance_slope: Option<golf_sim::lie::StanceSlope>,
    slope_effect: Option<golf_sim::lie::SlopeEffect>,
    events: Vec<Event>,
    rest: V3,
    surface: Surface,
    strokes: u32,
    phase: Phase,
}

/// What a shot report knows before the swing.
struct ShotStart {
    swing: Swing,
    shot: ShotType,
    auto_club: Option<String>,
    dispersion: Option<Dispersion>,
    lie: Surface,
    stance: Option<Stance>,
}

impl ShotStart {
    fn new(world: &World, swing: Swing, automatic: bool) -> Self {
        let pure = Swing { accuracy: 0.0, ..swing.clone() };
        let dispersion = world.simulate(&pure).aim_point().and_then(|at| dispersion(world, &pure, at));
        let auto_club = automatic.then(|| swing.club.clone());
        let club = world.club(&swing.club);
        let shot = club.map_or(swing.shot_type, |c| swing.shot_type.for_loft(c.launch_deg));
        let stance = club.filter(|_| swing.aim_deg.is_finite())
            .map(|c| world.stance(c.launch_deg, swing.aim_deg, shot));
        let lie = stance.map_or_else(|| world.surface(), |s| s.surface);
        ShotStart { swing, shot, auto_club, dispersion, lie, stance }
    }

    fn report(self, world: &World, events: Vec<Event>) -> ShotReport {
        ShotReport {
            swing: self.swing,
            shot: self.shot,
            auto_club: self.auto_club,
            dispersion: self.dispersion,
            lie: self.lie,
            stance_slope: self.stance.map(|s| s.slope),
            slope_effect: self.stance.map(|s| s.lie.slope_effect),
            events,
            rest: world.ball.pos,
            surface: world.surface(),
            strokes: world.strokes,
            phase: world.phase,
        }
    }
}

/// Play a swing on a bare world (searches and setup).
fn play(world: &mut World, swing: Swing, automatic: bool) -> ShotReport {
    let start = ShotStart::new(world, swing.clone(), automatic);
    let mut events = world.step(Some(&swing));
    while world.phase == Phase::Moving {
        events.extend(world.step(None));
    }
    start.report(world, events)
}

/// Play a swing through the app, one 60 Hz tick at a time, as the game does.
fn play_app(app: &mut App, swing: Swing, automatic: bool, on_tick: &mut dyn FnMut(&mut App, &[Event])) -> Result<ShotReport, String> {
    let start = ShotStart::new(app.world(), swing.clone(), automatic);
    app.stage_swing(&swing, automatic)?;
    let mut events = app.tick(DT);
    on_tick(app, &events);
    while app.world().phase == Phase::Moving {
        let ev = app.tick(DT);
        on_tick(app, &ev);
        events.extend(ev);
    }
    Ok(start.report(app.world(), events))
}

fn parse_shots(args: &Args) -> Result<Vec<Command>, String> {
    let mut shots = Vec::new();
    if let Some(f) = args.get("shots") {
        shots = serde_json::from_str(&read(Path::new(f))?).map_err(|e| format!("{f}: {e}"))?;
    }
    for s in args.all("shot") {
        shots.push(Command::Swing(serde_json::from_str(s).map_err(|e| format!("--shot '{s}': {e}"))?));
    }
    Ok(shots)
}

/// Load the starting world and ordered replay or script entries.
fn setup(args: &Args) -> Result<(String, World, Vec<Command>), String> {
    let (hole_path, seed, mut shots, legacy) = match args.get("replay") {
        Some(f) => {
            let r: Replay = serde_json::from_str(&read(Path::new(f))?).map_err(|e| format!("{f}: {e}"))?;
            if !matches!(r.version, 1 | REPLAY_VERSION) {
                return Err(format!("{f}: unsupported hole replay version {}", r.version));
            }
            (r.hole, r.seed, r.shots, r.version == 1)
        }
        None => (args.req("hole")?.to_string(), args.num("seed", 1u64)?, Vec::new(), false),
    };
    shots.extend(parse_shots(args)?);
    let world = World::new(load_hole(&hole_path)?, load_clubs(args)?, seed).with_legacy_penalties(legacy);
    Ok((hole_path, world, shots))
}

// ---------------------------------------------------------------- png

thread_local! {
    /// While `golden` renders a scene, PNG writes land here instead of on disk
    /// and JSON reports are dropped (see `golden::capture`).
    static CAPTURE: std::cell::RefCell<Option<HashMap<PathBuf, Canvas>>> = const { std::cell::RefCell::new(None) };
}

fn write_png(path: &Path, c: &Canvas) -> Result<(), String> {
    let captured = CAPTURE.with_borrow_mut(|cap| {
        cap.as_mut()
            .map(|frames| frames.insert(path.to_path_buf(), Canvas { w: c.w, h: c.h, px: c.px.clone() }))
            .is_some()
    });
    if captured {
        return Ok(());
    }
    let err = |e: &dyn std::fmt::Display| format!("{}: {e}", path.display());
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| err(&e))?;
    }
    let file = std::fs::File::create(path).map_err(|e| err(&e))?;
    let mut enc = png::Encoder::new(std::io::BufWriter::new(file), c.w as u32, c.h as u32);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    let mut w = enc.write_header().map_err(|e| err(&e))?;
    w.write_image_data(&c.px).map_err(|e| err(&e))
}

fn parse_size(flag: &str, value: &str) -> Result<(usize, usize), String> {
    match value.split_once('x').map(|(a, b)| (a.parse::<usize>(), b.parse::<usize>())) {
        Some((Ok(w), Ok(h))) if (64..=4096).contains(&w) && (64..=4096).contains(&h) => Ok((w, h)),
        _ => Err(format!("--{flag}: expected WxH pixels (64–4096 per side), got '{value}'")),
    }
}

/// Apply the screen and presentation flags shared by every staged frame:
/// --size or --screen-size (with --zoom and --dpi), --touch, --muted, --hud.
fn configure(app: &mut App, args: &Args) -> Result<(), String> {
    if let Some(date) = run::date(args)? {
        app.set_daily_date(date);
    }
    if let Some(wind) = args.get("wind") {
        let (x, y) = parse_pair(wind).ok_or("--wind: expected finite components x,y")?;
        let wind = V3::new(x, y, 0.0);
        if args.get("state").is_some() {
            app.override_wind(wind);
        } else {
            app.stage_wind(wind);
        }
    }
    if let Some(size) = args.get("screen-size") {
        if args.get("size").is_some() {
            return Err("use either --screen-size or --size".into());
        }
        let (w, h) = parse_size("screen-size", size)?;
        let dpi = match args.get("dpi") {
            Some(_) => Some(args.num::<f32>("dpi", 1.0)?),
            None => None,
        };
        app.set_viewport(Viewport::screen(w, h, dpi));
        app.stage_zoom(None);
    } else if let Some(size) = args.get("size") {
        let (w, h) = parse_size("size", size)?;
        app.set_viewport(Viewport::native(w, h));
    }
    if let Some(zoom) = args.get("zoom") {
        if app.viewport().native {
            return Err("--zoom requires a physical screen size".into());
        }
        app.stage_zoom(Some(match zoom {
            "min" => i32::MIN,
            "max" => i32::MAX,
            _ => args.num("zoom", 0)?,
        }));
    }
    if let Some(touch) = args.get("touch") {
        app.stage_touch(touch != "false");
    }
    if let Some(muted) = args.get("muted") {
        app.set_muted(muted == "true");
    }
    if let Some(hud) = args.get("hud") {
        app.stage_hud(hud != "false");
    }
    Ok(())
}

fn output_scale(args: &Args, app: &App) -> Result<usize, String> {
    args.num("scale", if app.viewport().native { 2 } else { 1 })
}

/// `--preview SHOT`: set up the shot as the player would, previewing its power.
fn stage_preview(app: &mut App, args: &Args) -> Result<(), String> {
    let Some(spec) = args.get("preview") else { return Ok(()) };
    let spec: ShotSpec = serde_json::from_str(spec).map_err(|e| format!("--preview: {e}"))?;
    let target = spec.target(app.world());
    app.stage_shot(&StagedShot {
        club: spec.club.clone(),
        aim_deg: target.aim_deg,
        distance: Some(target.distance),
        power: Some(spec.power),
        spin: spec.spin,
        shot_type: spec.shot_type,
    })
    .map_err(|e| format!("--preview: {e}"))
}

fn write_frame_png(args: &Args, path: &Path, app: &mut App) -> Result<(), String> {
    let scale = output_scale(args, app)?;
    let frame = app.frame();
    match parse_crop(args)? {
        Some(crop) => write_png(path, &crop_canvas(&frame, crop)),
        None if scale > 1 => write_png(path, &frame.upscaled(scale)),
        None => write_png(path, &frame),
    }
}

// ---------------------------------------------------------------- commands

fn print_json(v: &impl Serialize) {
    if CAPTURE.with_borrow(Option::is_some) {
        return;
    }
    println!("{}", serde_json::to_string_pretty(v).expect("serializable"));
}

fn cmd_validate(args: &Args) -> Result<(), String> {
    let root = PathBuf::from(args.get("content").unwrap_or("content"));
    let mut errors = 0;
    let mut ok = Vec::new();
    match load_clubs(args) {
        Ok(c) => {
            ok.push(format!("clubs.json ({} clubs)", c.len()));
            match run::load_content(args, &c) {
                Ok(data) => ok.push(format!("run.json ({} rewards, {} caddies, {} meadow events, {} hole goals)", data.upgrades().len(), data.caddies().len(), data.events().len(), data.goals().len())),
                Err(e) => {
                    eprintln!("{e}");
                    errors += 1;
                }
            }
        }
        Err(_) => errors += 1,
    }
    let dir = root.join("holes");
    let mut paths: Vec<_> = std::fs::read_dir(&dir)
        .map_err(|e| format!("{}: {e}", dir.display()))?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|x| x == "json"))
        .collect();
    paths.sort();
    for p in paths {
        match load_hole(&p.display().to_string()) {
            Ok(h) => ok.push(format!("{} \"{}\" {}x{} par {}", p.display(), h.name, h.w, h.h, h.par)),
            Err(_) => errors += 1,
        }
    }
    for line in &ok {
        eprintln!("ok  {line}");
    }
    if errors > 0 { Err(format!("{errors} file(s) failed validation")) } else { Ok(()) }
}

/// Collects frames for --frames (PNG per frame) and --contact (one sheet).
struct Recorder {
    dir: Option<PathBuf>,
    sheet: Option<Vec<Canvas>>,
    every: u64,
    scale: usize,
    n: u32,
    failure: Option<String>,
}

impl Recorder {
    fn active(&self) -> bool {
        self.dir.is_some() || self.sheet.is_some()
    }
    fn capture(&mut self, app: &mut App) {
        self.n += 1;
        let frame = app.frame();
        if let Some(dir) = &self.dir {
            let scaled = (self.scale > 1).then(|| frame.upscaled(self.scale));
            let path = dir.join(format!("{:04}.png", self.n));
            if let Err(e) = write_png(&path, scaled.as_ref().unwrap_or(&frame)) {
                self.failure.get_or_insert(e);
            }
        }
        if let Some(sheet) = &mut self.sheet {
            sheet.push(frame);
        }
    }
}

type Crop = (usize, usize, usize, usize);

fn parse_crop(args: &Args) -> Result<Option<Crop>, String> {
    let Some(v) = args.get("crop") else { return Ok(None) };
    match v.split(',').map(|n| n.trim().parse::<usize>()).collect::<Result<Vec<_>, _>>().as_deref() {
        Ok([x, y, w, h]) if *w > 0 && *h > 0 => Ok(Some((*x, *y, *w, *h))),
        _ => Err(format!("--crop: expected x,y,w,h in native pixels, got '{v}'")),
    }
}

/// Cut a native-pixel region and upscale it ×3 so details are visible.
fn crop_canvas(f: &Canvas, (cx, cy, cw, ch): Crop) -> Canvas {
    let mut c = Canvas::new(cw, ch, golf_view::palette::INK);
    for y in 0..ch.min(f.h.saturating_sub(cy)) {
        let n = cw.min(f.w.saturating_sub(cx)) * 4;
        let s = ((cy + y) * f.w + cx) * 4;
        c.px[y * cw * 4..y * cw * 4 + n].copy_from_slice(&f.px[s..s + n]);
    }
    c.upscaled(3)
}

/// Frames tiled 4 across, each labelled with its index.
fn contact_sheet(frames: &[Canvas], crop: Option<Crop>) -> Canvas {
    let labels: Vec<String> = (1..=frames.len()).map(|k| k.to_string()).collect();
    tile_sheet(frames, &labels, 4, crop, false)
}

/// Tile frames `cols` across with a label on each: drawn over the frame's
/// top-left corner, or (`below`) in a strip under it, cut to the frame width.
fn tile_sheet(frames: &[Canvas], labels: &[String], cols: usize, crop: Option<Crop>, below: bool) -> Canvas {
    use golf_view::{font, palette};
    let cropped;
    let frames = if let Some(r) = crop {
        cropped = frames.iter().map(|f| crop_canvas(f, r)).collect::<Vec<_>>();
        &cropped
    } else {
        frames
    };
    let (cols, gap) = (cols.max(1), 4usize);
    let strip = if below { 14 } else { 0 };
    let fw = frames.iter().map(|f| f.w).max().unwrap_or(golf_view::W);
    let fh = frames.iter().map(|f| f.h).max().unwrap_or(golf_view::H) + strip;
    let rows = frames.len().div_ceil(cols).max(1);
    let mut sheet = Canvas::new(cols * (fw + gap) + gap, rows * (fh + gap) + gap, palette::INK);
    for (k, f) in frames.iter().enumerate() {
        let (ox, oy) = (gap + k % cols * (fw + gap), gap + k / cols * (fh + gap));
        for y in 0..f.h {
            let src = &f.px[y * f.w * 4..(y + 1) * f.w * 4];
            let d = ((oy + y) * sheet.w + ox) * 4;
            sheet.px[d..d + src.len()].copy_from_slice(src);
        }
        let mut label: String = labels.get(k).map_or("", String::as_str).replace('_', "-");
        while label.chars().count() > 1 && font::width(&label, 2) + 6 > f.w as i32 {
            label.pop();
        }
        let ly = if below { oy + f.h } else { oy } as i32;
        sheet.rect(ox as i32, ly, font::width(&label, 2) + 6, 14, palette::INK);
        font::draw(&mut sheet, ox as i32 + 3, ly + 2, &label, palette::CREAM, 2);
    }
    sheet
}

fn record_cues(timeline: &mut Option<Vec<serde_json::Value>>, tick: u64, events: &[Event]) {
    use serde_json::json;
    if let Some(timeline) = timeline {
        timeline.extend(sfx::cues(events, &[]).map(|cue| match cue {
            Cue::SwingWhoosh { strength } => json!({ "tick": tick, "cue": "swing_whoosh", "strength": strength }),
            Cue::Bounce { surface } => json!({ "tick": tick, "cue": "bounce", "surface": surface }),
            Cue::Splash => json!({ "tick": tick, "cue": "splash" }),
            Cue::SandThud => json!({ "tick": tick, "cue": "sand_thud" }),
            Cue::TreeKnock => json!({ "tick": tick, "cue": "tree_knock" }),
            Cue::Brush => json!({ "tick": tick, "cue": "brush" }),
            Cue::CupRattle => json!({ "tick": tick, "cue": "cup_rattle" }),
            Cue::Holed { score } => json!({ "tick": tick, "cue": "holed", "score": score }),
            Cue::MeterTick => json!({ "tick": tick, "cue": "meter_tick" }),
            Cue::MeterLock => json!({ "tick": tick, "cue": "meter_lock" }),
            Cue::ClubSwitch => json!({ "tick": tick, "cue": "club_switch" }),
            Cue::ButtonTap => json!({ "tick": tick, "cue": "button_tap" }),
            Cue::PageTurn => json!({ "tick": tick, "cue": "page_turn" }),
            Cue::RoundChime => json!({ "tick": tick, "cue": "round_chime" }),
            Cue::AcornsChanged { gain } => json!({ "tick": tick, "cue": "acorns_changed", "gain": gain }),
        }));
    }
}

fn stage_ball(app: &mut App, args: &Args) -> Result<(), String> {
    if let Some(position) = args.get("ball") {
        let (x, y) = parse_pair(position)
            .ok_or("--ball: expected finite world coordinates x,y")?;
        app.stage_ball(x, y).map_err(|e| format!("--ball: {e}"))?;
    }
    Ok(())
}

fn parse_pair(value: &str) -> Option<(f32, f32)> {
    let (x, y) = value.split_once(',')?;
    let (x, y) = (x.trim().parse::<f32>().ok()?, y.trim().parse::<f32>().ok()?);
    (x.is_finite() && y.is_finite()).then_some((x, y))
}

/// Queue a relief or unplayable decision and run the tick that applies it.
fn decide(app: &mut App, input: RoundInput) -> Result<Vec<Event>, String> {
    app.submit(input);
    let events = app.tick(DT);
    if let Some(Event::Rejected { reason }) = events.first() {
        return Err(reason.clone());
    }
    Ok(events)
}

fn cmd_run(args: &Args) -> Result<(), String> {
    let loaded = state::load(args)?;
    if let Some(screen) = args.get("screen").filter(|s| *s != "relief" && loaded.is_none()) {
        return match screen {
            "runstart" | "caddie" | "offer" | "route" | "map" | "clubhouse" | "meadow" | "runintro" | "runstatus" | "runend" => run::stage(args, screen),
            _ => round::stage(args, screen),
        };
    }
    let (mut app, shots) = if let Some(mut app) = loaded {
        if let Some(screen) = args.get("screen").filter(|s| *s != "relief") {
            state::stage_screen(&mut app, screen)?;
            if screen == "stamps" {
                app.merge_stamp_book(run::stamp_book(args)?);
            }
        }
        if args.get("items").is_some() {
            let cards = run::staged_items(args, &app.content().clubs)?;
            app.stage_items(cards);
        }
        (app, parse_shots(args)?)
    } else {
        let (path, world, shots) = setup(args)?;
        let pouch = run::staged_items(args, &world.clubs)?;
        (App::for_hole_at(path, world, pouch), shots)
    };
    configure(&mut app, args)?;
    stage_ball(&mut app, args)?;
    let mut rec = Recorder {
        dir: args.get("frames").map(PathBuf::from),
        sheet: args.get("contact").map(|_| Vec::new()),
        every: args.num("every", 4)?.max(1),
        scale: output_scale(args, &app)?,
        n: 0,
        failure: None,
    };
    let mut trace = String::new();
    let tracing = args.get("trace").is_some();
    let mut sfx = (args.get("sfx") == Some("true")).then(Vec::new);

    if let Some(dir) = &rec.dir {
        let _ = std::fs::remove_dir_all(dir);
    }
    let mut reports = Vec::new();
    let mut skipped = 0;
    if !shots.is_empty() && (app.round_screen().is_some() || app.run_screen().is_some()) {
        return Err("use play --script to continue from a menu".into());
    }
    let implicit_replay = args.get("state").is_none() && args.get("replay").is_none()
        && shots.iter().all(|command| matches!(command, Command::Swing(_)));
    let mut relief = Vec::new();
    let mut items_used = Vec::new();
    let mut on_tick = |app: &mut App, ev: &[Event]| {
        let w = app.world();
        record_cues(&mut sfx, w.tick, ev);
        if tracing {
            trace.push_str(&serde_json::to_string(&w.snapshot()).expect("serializable"));
            trace.push('\n');
        }
        if rec.active() && (w.phase != Phase::Moving || w.tick.is_multiple_of(rec.every)) {
            rec.capture(app);
        }
    };
    for (i, command) in shots.iter().enumerate() {
        if app.world().phase == Phase::Holed {
            skipped += 1;
            continue;
        }
        if matches!(command, Command::Swing(_)) && app.world().phase == Phase::Relief {
            if !implicit_replay {
                return Err(format!("entry {}: choose relief before swinging", i + 1));
            }
            let events = decide(&mut app, RoundInput::Relief(ReliefChoice::Replay))
                .map_err(|e| format!("entry {}: {e}", i + 1))?;
            on_tick(&mut app, &events);
            collect_relief(&events, &mut relief);
        }
        match command {
            Command::Swing(spec) => {
                let swing = spec.resolve(app.world());
                let report = play_app(&mut app, swing, spec.club.is_none(), &mut on_tick)
                    .map_err(|e| format!("entry {}: {e}", i + 1))?;
                collect_relief(&report.events, &mut relief);
                reports.push(report);
            }
            Command::Action(action) => {
                let events = match *action {
                    ScriptAction::DeclareUnplayable => decide(&mut app, RoundInput::DeclareUnplayable),
                    ScriptAction::Relief(choice) => decide(&mut app, RoundInput::Relief(choice)),
                    ScriptAction::UseItem { slot } => {
                        let id = match &app.play() {
                            Play::Hole { pouch, .. } => pouch.get(slot).map(|card| card.id.clone()),
                            Play::Run(run) => run.pouch().nth(slot).map(|card| card.id.clone()),
                            Play::Round(_) => None,
                        };
                        app.use_item(slot)
                            .map_err(|e| if id.is_none() { format!("{e} (use --items to stage the pouch)") } else { e })
                            .map(|_| {
                                items_used.push(serde_json::json!({ "slot": slot, "id": id }));
                                Vec::new()
                            })
                    }
                }
                .map_err(|e| format!("entry {}: {e}", i + 1))?;
                on_tick(&mut app, &events);
                collect_relief(&events, &mut relief);
            }
        }
    }
    if args.get("screen") == Some("relief") && app.world().phase != Phase::Relief {
        return Err("--screen relief: finish the script in water or declare unplayable".into());
    }
    // Keep time running so effects (splashes, sparkles) play out on camera.
    let settle: u64 = args.num("settle", 0)?;
    if settle == 0 && !shots.is_empty() {
        // Without --settle, show the camera framing at rest, not mid-ease.
        app.stage_camera_settled();
    }
    for _ in 0..settle {
        let ev = app.tick(DT);
        let tick = app.world().tick;
        record_cues(&mut sfx, tick, &ev);
        if rec.active() && tick % rec.every == 0 {
            rec.capture(&mut app);
        }
    }
    if let Some(e) = rec.failure.take() {
        return Err(e);
    }
    if let (Some(f), Some(frames)) = (args.get("contact"), &rec.sheet) {
        write_png(Path::new(f), &contact_sheet(frames, parse_crop(args)?))?;
    }
    if let Some(f) = args.get("trace") {
        std::fs::write(f, trace).map_err(|e| format!("{f}: {e}"))?;
    }
    let world = app.world();
    let spec = args.get("preview").and_then(|s| serde_json::from_str::<ShotSpec>(s).ok());
    let target = spec.as_ref().map_or_else(|| Target::cup(world), |s| s.target(world));
    let (spin, shot_type) = spec.as_ref().map_or((Spin::NONE, ShotType::Normal), |s| (s.spin, s.shot_type));
    let suggested = (world.phase == Phase::Aiming)
        .then(|| auto_club(world, target, spin, shot_type))
        .flatten()
        .map(|index| world.clubs[index].id.clone());
    stage_preview(&mut app, args)?;
    if let Some(d) = args.get("relief-distance") {
        let d: f32 = d.parse().map_err(|_| format!("--relief-distance: '{d}' is not a number"))?;
        if !d.is_finite() || d < 0.0 {
            return Err("--relief-distance must be finite and nonnegative".into());
        }
        app.stage_relief_distance(d);
    }
    if let Some(slot) = args.get("pouch-focus") {
        app.stage_pouch_focus(Some(slot.parse().map_err(|_| "--pouch-focus: expected a slot number")?));
    }
    if let Some(t) = args.get("toast") {
        app.stage_toast(t);
    }
    if let Some(m) = args.get("meter") {
        stage_meter(&mut app, m)?;
    }
    if let Some(f) = args.get("png") {
        write_frame_png(args, Path::new(f), &mut app)?;
    }
    app.prepare();
    state::dump(&app, args)?;
    let dispersion = app.ui().dispersion;
    let world = app.world();

    #[derive(Serialize)]
    struct Out<'a> {
        hole: &'a str,
        green_speed: f32,
        seed: u64,
        wind: V3,
        auto_club: Option<String>,
        dispersion: Option<Dispersion>,
        shots: Vec<ShotReport>,
        relief: Vec<ReliefTaken>,
        items_used: Vec<serde_json::Value>,
        skipped_after_holed: usize,
        result: Option<String>,
        last: golf_sim::Snapshot,
        #[serde(skip_serializing_if = "Option::is_none")]
        sfx: Option<Vec<serde_json::Value>>,
    }
    print_json(&Out {
        hole: &world.hole.name,
        green_speed: world.hole.green_speed(),
        seed: world.seed,
        wind: world.shot_wind(),
        auto_club: suggested,
        dispersion,
        shots: reports,
        relief,
        items_used,
        skipped_after_holed: skipped,
        result: (world.phase == Phase::Holed).then(|| score_name(world.strokes, world.hole.par)),
        last: world.snapshot(),
        sfx,
    });
    Ok(())
}

fn club_ids(world: &World, only: Option<&str>) -> Vec<String> {
    match only {
        Some(id) => vec![id.to_string()],
        None => world.clubs.iter().map(|c| c.id.clone()).collect(),
    }
}

fn cmd_best(args: &Args) -> Result<(), String> {
    let (_, mut world, shots) = setup(args)?;
    let mut pouch = run::staged_items(args, &world.clubs)?;
    for command in &shots {
        match command {
            Command::Swing(s) => {
                if world.phase == Phase::Relief {
                    world.take_relief(ReliefChoice::Replay);
                }
                let swing = s.resolve(&world);
                play(&mut world, swing, s.club.is_none());
            }
            Command::Action(action) => {
                action.apply(&mut world, &mut pouch)?;
            }
        }
    }
    if world.phase == Phase::Relief {
        world.take_relief(ReliefChoice::Replay);
    }
    if world.phase == Phase::Holed {
        return Err("ball is already holed".into());
    }
    if let Some(id) = args.get("club")
        && world.club(id).is_none()
    {
        return Err(format!("unknown club '{id}'"));
    }
    let top: usize = args.num("top", 5)?;
    let mut c = search(&world, &club_ids(&world, args.get("club")));
    c.truncate(top);
    print_json(&c);
    Ok(())
}

/// Frame-cost budget check: render N frames of the idle hole with the aim preview.
fn cmd_bench(args: &Args) -> Result<(), String> {
    let (_, world, _) = setup(args)?;
    let n: u32 = args.num("frames", 300)?;
    let mut app = App::for_hole(world, Vec::new());
    configure(&mut app, args)?;
    stage_ball(&mut app, args)?;
    let t0 = std::time::Instant::now();
    let hole = app.world().hole.clone();
    app.scene_mut().prepare_terrain(&hole);
    let terrain = t0.elapsed();
    // The app caches the preview until aim/club/power change, so an idle
    // frame simulates nothing; time the simulation separately.
    let t_sim = std::time::Instant::now();
    app.prepare();
    let sim_ms = t_sim.elapsed().as_secs_f64() * 1000.0;
    app.render();
    let first = t0.elapsed();
    let t1 = std::time::Instant::now();
    for _ in 0..n {
        app.tick(DT);
        app.render();
    }
    let per = t1.elapsed().as_secs_f64() * 1000.0 / n as f64;
    print_json(&serde_json::json!({
        "first_frame_ms": first.as_secs_f64() * 1000.0,
        "terrain_build_ms": terrain.as_secs_f64() * 1000.0,
        "preview_sim_ms": sim_ms,
        "frame_ms": per,
        "budget_ms": 16.7,
        "verdict": if per < 4.0 { "ok" } else if per < 16.7 { "watch: wasm is ~1.5-2x slower" } else { "OVER BUDGET" },
    }));
    Ok(())
}

fn cmd_art(args: &Args) -> Result<(), String> {
    let out = args.get("png").unwrap_or("out/art.png");
    write_png(Path::new(out), &golf_view::art_sheet().upscaled(args.num("scale", 3)?))?;
    eprintln!("wrote {out}");
    Ok(())
}

fn main() -> ExitCode {
    let raw: Vec<String> = std::env::args().skip(1).collect();
    let Some((cmd, rest)) = raw.split_first() else {
        eprint!("{USAGE}");
        return ExitCode::from(2);
    };
    let result = Args::parse(rest).and_then(|args| match cmd.as_str() {
        "validate" => cmd_validate(&args),
        "run" => cmd_run(&args),
        "round" => round::replay(&args),
        "play" => play::cmd_play(&args),
        "runsim" => run::simulate(&args),
        "best" => cmd_best(&args),
        "autoplay" => autoplay::run(&args),
        "gen" => r#gen::cmd_gen(&args),
        "art" => cmd_art(&args),
        "bench" => cmd_bench(&args),
        "feel" => feel::run(&args),
        "golden" => golden::run(&args),
        "help" | "--help" | "-h" => {
            print!("{USAGE}");
            Ok(())
        }
        other => Err(format!("unknown command '{other}'\n\n{USAGE}")),
    });
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("error: {e}");
            ExitCode::FAILURE
        }
    }
}
