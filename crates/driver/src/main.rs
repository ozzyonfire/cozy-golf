//! golf-driver: the single deterministic entry point for tests, tools and agents.
//! Everything prints JSON to stdout; diagnostics go to stderr.

use golf_driver::search::search;
use golf_sim::aim::{Dispersion, Target, auto_club, dispersion};
use golf_sim::{Club, Event, Hole, Phase, ReliefChoice, ReliefTaken, ShotType, Spin, Surface, Swing, V3, World, parse_clubs, score_name};
use golf_view::{Scene, Ui, display::Display, raster::Canvas};
use golf_view::sfx::{self, Cue};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

mod autoplay;
mod feel;
mod r#gen;
mod round;
mod run;

const USAGE: &str = "\
golf-driver <command> [options]     (alias: cargo drive <command> ...)

commands:
  validate [--content DIR]
      Parse and check all content. Compiler-style diagnostics on stderr.

  run --hole FILE [--seed N] [--shots FILE] [--shot JSON]... [--replay FILE]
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

  run --screen title|intro|holed|scorecard|summary [--png FILE] [--size WxH | --screen-size WxH] [--zoom min|max|OFFSET] [--muted true]
      Stage a round screen with sample scores. --hole-no N sets the backdrop.

  run --screen runstart|offer|route|runintro|runstatus|runend [--seed N] [--replay FILE] [--png FILE]
      [--size WxH | --screen-size WxH] [--zoom min|max|OFFSET]
      Stage a run screen, optionally using a saved replay. For runstatus, --items ID[,ID]
      stages the pouch and --pouch-focus SLOT opens its tooltip (zero-based).

  runsim [--seed N] [--skill novice|casual|good|perfect] [--picks first|random|relic|club|item] [--out FILE]
  runsim --replay FILE
      Autoplay or replay Acorn Trail and report scores, picks and item activity.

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
                None if key == "sfx" && it.peek().is_none_or(|v| v.starts_with("--")) => (key.into(), "true".into()),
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
fn parse_meter(v: &str, world: &World, loft: Option<f32>, aim_deg: f32, shot_type: ShotType) -> Result<golf_sim::meter::Meter, String> {
    use golf_sim::meter::{Meter, Stage};
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct M {
        cursor: f32,
        power: Option<f32>,
        #[serde(default)]
        putt: Option<bool>,
    }
    let m: M = serde_json::from_str(v).map_err(|e| format!("--meter: {e} (expected {{\"cursor\": 0.6, \"power\"?: 0.7, \"putt\"?: true}})"))?;
    let stage = m.power.map_or(Stage::Rising, |power| Stage::Locked { power });
    let meter = if m.putt.unwrap_or(loft == Some(0.0)) {
        Meter::putt()
    } else {
        Meter::start_with(world.stance(loft.unwrap_or(0.0), aim_deg, shot_type).lie.window)
    };
    Ok(Meter { cursor: m.cursor, stage, ..meter })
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

fn play(
    world: &mut World,
    swing: Swing,
    automatic: bool,
    on_tick: &mut dyn FnMut(&World, &[Event]),
) -> ShotReport {
    let pure = Swing { accuracy: 0.0, ..swing.clone() };
    let dispersion = world.simulate(&pure).aim_point().and_then(|at| dispersion(world, &pure, at));
    let auto_club = automatic.then(|| swing.club.clone());
    let club = world.club(&swing.club);
    let shot = club.map_or(swing.shot_type, |c| swing.shot_type.for_loft(c.launch_deg));
    let stance = club.filter(|_| swing.aim_deg.is_finite())
        .map(|c| world.stance(c.launch_deg, swing.aim_deg, shot));
    let lie = stance.map_or_else(|| world.surface(), |s| s.surface);
    let mut events = world.step(Some(&swing));
    on_tick(world, &events);
    while world.phase == Phase::Moving {
        let ev = world.step(None);
        on_tick(world, &ev);
        events.extend(ev);
    }
    ShotReport {
        swing,
        shot,
        auto_club,
        dispersion,
        lie,
        stance_slope: stance.map(|s| s.slope),
        slope_effect: stance.map(|s| s.lie.slope_effect),
        events,
        rest: world.ball.pos,
        surface: world.surface(),
        strokes: world.strokes,
        phase: world.phase,
    }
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
fn setup(args: &Args) -> Result<(World, Vec<Command>), String> {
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
    Ok((world, shots))
}

// ---------------------------------------------------------------- png

fn write_png(path: &Path, c: &Canvas) -> Result<(), String> {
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

fn new_scene(args: &Args) -> Result<(Scene, Display), String> {
    let mut scene = Scene::new();
    let display = if let Some(size) = args.get("screen-size") {
        if args.get("size").is_some() {
            return Err("use either --screen-size or --size".into());
        }
        let (w, h) = parse_size("screen-size", size)?;
        let zoom = match args.get("zoom") {
            Some("min") => i32::MIN,
            Some("max") => i32::MAX,
            _ => args.num("zoom", 0)?,
        };
        let dpi = match args.get("dpi") {
            Some(_) => Some(args.num::<f32>("dpi", 1.0)?),
            None => None,
        };
        Display::for_screen(w, h, zoom, dpi)
    } else {
        if args.get("zoom").is_some() {
            return Err("--zoom requires --screen-size".into());
        }
        let (w, h) = match args.get("size") {
            Some(size) => parse_size("size", size)?,
            None => (golf_view::W, golf_view::H),
        };
        Display::native(w, h)
    };
    scene.set_display(&display);
    Ok((scene, display))
}

fn output_scale(args: &Args) -> Result<usize, String> {
    args.num("scale", if args.get("screen-size").is_some() { 1 } else { 2 })
}

fn ui_for(world: &World, args: &Args, club: Option<&str>) -> Ui {
    let mut ui = Ui::idle(world);
    ui.hud = args.get("hud") != Some("false");
    ui.muted = args.get("muted") == Some("true");
    ui.help = ui.hud && world.strokes == 0 && world.surface() == Surface::Tee;
    ui.touch = args.get("touch").is_some_and(|v| v != "false");
    if let Some(c) = club.and_then(|id| world.club(id)) {
        ui.club = c.name.clone();
        ui.putter = c.launch_deg == 0.0;
    }
    ui
}

fn set_preview(world: &World, ui: &mut Ui, swing: Swing, automatic: bool) {
    ui.auto_club = automatic;
    let club = world.club(&swing.club);
    ui.putter = club.is_some_and(|c| c.launch_deg == 0.0);
    ui.club = club.map(|club| club.name.clone()).unwrap_or_default();
    ui.shot_type = club.map_or(ShotType::Normal, |c| swing.shot_type.for_loft(c.launch_deg));
    ui.aim_deg = swing.aim_deg;
    ui.target_power = swing.power;
    ui.spin = swing.spin;
    let pure = Swing { accuracy: 0.0, ..swing };
    let sim = world.simulate(&pure);
    ui.landing = sim.aim_point();
    ui.tree_contact = sim.tree_contact();
    ui.dispersion = ui.landing.and_then(|at| dispersion(world, &pure, at));
    ui.preview = golf_view::preview_path(world, ui.putter, sim.path);
}

fn aim_preview<'a>(world: &'a World, args: &Args, ui: &mut Ui) -> Result<Option<&'a str>, String> {
    let spec = args.get("preview").map(serde_json::from_str::<ShotSpec>)
        .transpose().map_err(|e| format!("--preview: {e}"))?;
    let target = spec.as_ref().map_or_else(|| Target::cup(world), |s| s.target(world));
    let spin = spec.as_ref().map_or(Spin::NONE, |s| s.spin);
    let shot_type = spec.as_ref().map_or(ShotType::Normal, |s| s.shot_type);
    let suggested = (world.phase == Phase::Aiming).then(|| auto_club(world, target, spin, shot_type))
        .flatten().map(|index| world.clubs[index].id.as_str());
    if let Some(spec) = &spec {
        let swing = spec.resolve(world);
        set_preview(world, ui, swing, spec.club.is_none());
    } else if let Some(club) = suggested {
        let power = world.power_for(club, target.aim_deg, target.distance, spin, shot_type);
        let swing = Swing { club: club.into(), aim_deg: target.aim_deg, power, accuracy: 0.0, spin, shot_type };
        set_preview(world, ui, swing, true);
    }
    Ok(suggested)
}

fn render_frame(scene: &mut Scene, display: &Display, world: &World, ui: &Ui, sample_step: usize) -> Canvas {
    let mut course = Canvas::new(display.world.w, display.world.h, golf_view::palette::SKY[0]);
    scene.render_world(world, ui, &mut course);
    scene.render_ui(world, ui, display.ui);
    display.composite_sampled(&course, scene.ui_canvas(), sample_step)
}

fn putting_display(display: Display, args: &Args, world: &World) -> Display {
    if args.get("zoom").is_some() {
        return display;
    }
    if args.get("screen-size").is_some() {
        let zoom = golf_view::Rig::putting_zoom(world, &display);
        let dpi = args.get("dpi").and_then(|s| s.parse().ok());
        Display::for_screen(display.w, display.h, zoom, dpi)
    } else {
        // Stage the zoom on a virtual 2× screen and pin the HUD to the
        // requested native viewport. The final PNG keeps that viewport size.
        let (w, h) = (display.w * 2, display.h * 2);
        let mut base = Display::new(w, h, 2 - golf_view::native_size(w as f32, h as f32).2 as i32);
        base.ui = golf_view::display::Layer { w: display.w, h: display.h, scale: 2, x: 0, y: 0 };
        let mut zoomed = Display::new(w, h, golf_view::Rig::putting_zoom(world, &base));
        zoomed.ui = base.ui;
        zoomed
    }
}

fn configure_run_view(scene: &mut Scene, base: Display, args: &Args, world: &World, ui: &Ui) -> Display {
    let putting = golf_view::Rig::putting_framing(world, ui.putter);
    let display = if putting { putting_display(base, args, world) } else { base };
    let changed = scene.viewport() != (display.world.w, display.world.h);
    scene.set_display(&display);
    scene.rig.set_putting(world, putting, changed);
    display
}

fn render_run_frame(scene: &mut Scene, base: Display, args: &Args, world: &World, ui: &Ui) -> Canvas {
    let display = configure_run_view(scene, base, args, world, ui);
    render_frame(scene, &display, world, ui, display.w / base.w)
}

fn write_frame_png(args: &Args, path: &Path, frame: Canvas) -> Result<(), String> {
    let scale = output_scale(args)?;
    match parse_crop(args)? {
        Some(crop) => write_png(path, &crop_canvas(&frame, crop)),
        None if scale > 1 => write_png(path, &frame.upscaled(scale)),
        None => write_png(path, &frame),
    }
}

// ---------------------------------------------------------------- commands

fn print_json(v: &impl Serialize) {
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
                Ok(data) => ok.push(format!("run.json ({} rewards)", data.upgrades().len())),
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
    display: Display,
    n: u32,
    failure: Option<String>,
}

impl Recorder {
    fn active(&self) -> bool {
        self.dir.is_some() || self.sheet.is_some()
    }
    fn capture(&mut self, scene: &mut Scene, args: &Args, world: &World, ui: &Ui) {
        self.n += 1;
        let frame = render_run_frame(scene, self.display, args, world, ui);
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
    let cropped;
    let frames = if let Some(r) = crop {
        cropped = frames.iter().map(|f| crop_canvas(f, r)).collect::<Vec<_>>();
        &cropped
    } else {
        frames
    };
    let (cols, gap) = (4usize, 4usize);
    let fw = frames.iter().map(|f| f.w).max().unwrap_or(golf_view::W);
    let fh = frames.iter().map(|f| f.h).max().unwrap_or(golf_view::H);
    let rows = frames.len().div_ceil(cols).max(1);
    let mut sheet = Canvas::new(cols * (fw + gap) + gap, rows * (fh + gap) + gap, golf_view::palette::INK);
    for (k, f) in frames.iter().enumerate() {
        let (ox, oy) = (gap + k % cols * (fw + gap), gap + k / cols * (fh + gap));
        for y in 0..f.h {
            let src = &f.px[y * f.w * 4..(y + 1) * f.w * 4];
            let d = ((oy + y) * sheet.w + ox) * 4;
            sheet.px[d..d + src.len()].copy_from_slice(src);
        }
        let label = format!("{}", k + 1);
        sheet.rect(ox as i32, oy as i32, golf_view::font::width(&label, 2) + 6, 14, golf_view::palette::INK);
        golf_view::font::draw(&mut sheet, ox as i32 + 3, oy as i32 + 2, &label, golf_view::palette::CREAM, 2);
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
        }));
    }
}

fn stage_ball(world: &mut World, args: &Args) -> Result<(), String> {
    if let Some(position) = args.get("ball") {
        let (x, y) = position.split_once(',')
            .and_then(|(x, y)| Some((x.trim().parse::<f32>().ok()?, y.trim().parse::<f32>().ok()?)))
            .filter(|(x, y)| x.is_finite() && y.is_finite())
            .ok_or("--ball: expected finite world coordinates x,y")?;
        if world.hole.surface_at(x, y).params().hazard {
            return Err("--ball: choose a playable position inside the hole".into());
        }
        world.ball.pos = world.hole.on_ground(x, y);
        world.last_rest = world.ball.pos;
    }
    Ok(())
}

fn cmd_run(args: &Args) -> Result<(), String> {
    if let Some(screen) = args.get("screen").filter(|s| *s != "relief") {
        return match screen {
            "runstart" | "offer" | "route" | "runintro" | "runstatus" | "runend" => run::stage(args, screen),
            _ => round::stage(args, screen),
        };
    }
    let (mut world, shots) = setup(args)?;
    stage_ball(&mut world, args)?;
    let mut pouch = run::staged_items(args, &world.clubs)?;
    let (mut scene, display) = new_scene(args)?;
    let mut rec = Recorder {
        dir: args.get("frames").map(PathBuf::from),
        sheet: args.get("contact").map(|_| Vec::new()),
        every: args.num("every", 4)?.max(1),
        scale: output_scale(args)?,
        display,
        n: 0,
        failure: None,
    };
    let mut trace = String::new();
    let tracing = args.get("trace").is_some();
    let mut sfx = (args.get("sfx") == Some("true")).then(Vec::new);
    let mut club: Option<String> = None;

    if let Some(dir) = &rec.dir {
        let _ = std::fs::remove_dir_all(dir);
    }
    let mut reports = Vec::new();
    let mut skipped = 0;
    let implicit_replay = args.get("replay").is_none()
        && shots.iter().all(|command| matches!(command, Command::Swing(_)));
    let mut relief = Vec::new();
    let mut items_used = Vec::new();
    for (i, command) in shots.iter().enumerate() {
        if world.phase == Phase::Holed {
            skipped += 1;
            continue;
        }
        let replay_events = if matches!(command, Command::Swing(_)) && world.phase == Phase::Relief {
            if !implicit_replay {
                return Err(format!("entry {}: choose relief before swinging", i + 1));
            }
            world.take_relief(ReliefChoice::Replay)
        } else {
            Vec::new()
        };
        let mut on_tick = |w: &World, ev: &[Event], club: Option<&str>, aim_deg, automatic, pouch: &[golf_sim::content::Upgrade]| {
            scene.on_step(w, ev);
            record_cues(&mut sfx, w.tick, ev);
            if tracing {
                trace.push_str(&serde_json::to_string(&w.snapshot()).expect("serializable"));
                trace.push('\n');
            }
            if rec.active() && (w.phase != Phase::Moving || w.tick.is_multiple_of(rec.every)) {
                let mut ui = ui_for(w, args, club);
                ui.aim_deg = aim_deg;
                ui.auto_club = automatic;
                run::pouch_ui(&mut ui, w, pouch.iter(), args);
                rec.capture(&mut scene, args, w, &ui);
            }
        };
        if !replay_events.is_empty() {
            on_tick(&world, &replay_events, club.as_deref(), world.aim_to_cup_deg(), false, &pouch);
            collect_relief(&replay_events, &mut relief);
        }
        match command {
            Command::Swing(spec) => {
                let swing = spec.resolve(&world);
                let automatic = spec.club.is_none();
                let aim_deg = swing.aim_deg;
                club = Some(swing.club.clone());
                let report = play(&mut world, swing, automatic, &mut |w, events| {
                    on_tick(w, events, club.as_deref(), aim_deg, automatic, &pouch);
                });
                collect_relief(&report.events, &mut relief);
                reports.push(report);
            }
            Command::Action(action) => {
                if let ScriptAction::UseItem { slot } = *action
                    && let Some(card) = pouch.get(slot)
                {
                    items_used.push(serde_json::json!({ "slot": slot, "id": card.id }));
                }
                let events = action.apply(&mut world, &mut pouch).map_err(|e| format!("entry {}: {e}", i + 1))?;
                on_tick(&world, &events, club.as_deref(), world.aim_to_cup_deg(), false, &pouch);
                collect_relief(&events, &mut relief);
            }
        }
    }
    if args.get("screen") == Some("relief") && world.phase != Phase::Relief {
        return Err("--screen relief: finish the script in water or declare unplayable".into());
    }
    // Keep time running so effects (splashes, sparkles) play out on camera.
    let settle: u64 = args.num("settle", 0)?;
    for _ in 0..settle {
        let ev = world.step(None);
        scene.on_step(&world, &ev);
        record_cues(&mut sfx, world.tick, &ev);
        if rec.active() && world.tick % rec.every == 0 {
            let mut ui = ui_for(&world, args, club.as_deref());
            run::pouch_ui(&mut ui, &world, pouch.iter(), args);
            rec.capture(&mut scene, args, &world, &ui);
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
    let mut ui = ui_for(&world, args, club.as_deref());
    let suggested = aim_preview(&world, args, &mut ui)?;
    run::pouch_ui(&mut ui, &world, pouch.iter(), args);
    ui.relief_distance = args.num("relief-distance", ui.relief_distance)?;
    if !ui.relief_distance.is_finite() || ui.relief_distance < 0.0 {
        return Err("--relief-distance must be finite and nonnegative".into());
    }
    if let Some(f) = args.get("png") {
        if let Some(t) = args.get("toast") {
            ui.toast = Some(t.to_string());
        }
        if let Some(m) = args.get("meter") {
            let loft = world.clubs.iter().find(|c| c.name == ui.club).map(|c| c.launch_deg);
            ui.meter = Some(parse_meter(m, &world, loft, ui.aim_deg, ui.shot_type)?);
        }
        let frame = render_run_frame(&mut scene, display, args, &world, &ui);
        write_frame_png(args, Path::new(f), frame)?;
    }

    #[derive(Serialize)]
    struct Out<'a> {
        hole: &'a str,
        green_speed: f32,
        seed: u64,
        wind: V3,
        auto_club: Option<&'a str>,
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
        dispersion: ui.dispersion,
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
    let (mut world, shots) = setup(args)?;
    let mut pouch = run::staged_items(args, &world.clubs)?;
    for command in &shots {
        match command {
            Command::Swing(s) => {
                if world.phase == Phase::Relief {
                    world.take_relief(ReliefChoice::Replay);
                }
                let swing = s.resolve(&world);
                play(&mut world, swing, s.club.is_none(), &mut |_, _| {});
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
    let (mut world, _) = setup(args)?;
    stage_ball(&mut world, args)?;
    let n: u32 = args.num("frames", 300)?;
    let (mut scene, display) = new_scene(args)?;
    let mut ui = ui_for(&world, args, None);
    let (vw, vh) = scene.viewport();
    let mut canvas = Canvas::new(vw, vh, golf_view::palette::INK);
    let t0 = std::time::Instant::now();
    scene.prepare_terrain(&world.hole);
    let terrain = t0.elapsed();
    scene.render_world(&world, &ui, &mut canvas);
    scene.render_ui(&world, &ui, display.ui);
    let first = t0.elapsed();
    let mut w = world.clone();
    // The game caches the preview until aim/club/power change, so an idle
    // frame simulates nothing; time the simulation separately.
    let t_sim = std::time::Instant::now();
    let target = Target::cup(&w);
    if let Some(index) = auto_club(&w, target, Spin::NONE, ShotType::Normal) {
        let club = w.clubs[index].id.clone();
        let power = w.power_for(&club, target.aim_deg, target.distance, Spin::NONE, ShotType::Normal);
        let swing = Swing { club, aim_deg: target.aim_deg, power, accuracy: 0.0, spin: Spin::NONE, shot_type: ShotType::Normal };
        set_preview(&w, &mut ui, swing, true);
    }
    let sim_ms = t_sim.elapsed().as_secs_f64() * 1000.0;
    let display = configure_run_view(&mut scene, display, args, &w, &ui);
    let mut canvas = Canvas::new(display.world.w, display.world.h, golf_view::palette::INK);
    let t1 = std::time::Instant::now();
    for _ in 0..n {
        let ev = w.step(None);
        scene.on_step(&w, &ev);
        scene.render_world(&w, &ui, &mut canvas);
        scene.render_ui(&w, &ui, display.ui);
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
        "runsim" => run::simulate(&args),
        "best" => cmd_best(&args),
        "autoplay" => autoplay::run(&args),
        "gen" => r#gen::cmd_gen(&args),
        "art" => cmd_art(&args),
        "bench" => cmd_bench(&args),
        "feel" => feel::run(&args),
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
