//! golf-app: everything the player interacts with, without a window.
//!
//! `App` owns the round or run, the target, AUTO club selection, spin, shot
//! type, the swing meter, pointer, pinch and key gestures, the relief panel,
//! the menus, the preview cache and the camera. A host feeds it [`Input`]s and
//! `dt`, renders it, plays the queued sound cues and performs the [`Request`]s
//! that need files or storage. The macroquad game and the headless driver are
//! both hosts, so a driver screenshot comes from the same code a player runs.
//!
//! Like the sim, this crate has no clock, no filesystem and no global RNG.

use golf_sim::aim::{ClubSelection, Dispersion, Target, dispersion};
use golf_sim::content::{ItemEffect, Reward, RunContent, Upgrade};
use golf_sim::lie::Stance;
use golf_sim::meter::{Meter, Outcome};
use golf_sim::run::{Run, RunInput, RunReplay};
use golf_sim::stamps::StampBook;
use golf_sim::{
    Club, DT, Event, Hole, PathPoint, Phase, ReliefChoice, Round, RoundInput,
    RoundReplay, ShotType, Spin, Surface, Swing, V3, World, parse_clubs,
};
use golf_view::display::{Display, Layer};
use golf_view::raster::Canvas;
use golf_view::round::Screen as RoundScreen;
use golf_view::run::Screen as RunScreen;
use golf_view::sfx::{self, Cue, UiTransition};
use golf_view::{self as view, Rig, Scene, Ui, hud};
use std::collections::{BTreeMap, BTreeSet};

mod daily;
mod input;
mod menus;
pub mod script;
mod stage;
mod state;

use daily::DailyRun;
pub use daily::{DailyDate, DailyResult};
pub use input::{Input, Key, MOUSE};
pub use stage::{ScoreStage, StagedShot};
pub use state::{State, StateSource};

/// The authored round's seed.
pub const SEED: u64 = 1;
/// Keyboard target distance change (world units per second).
const DIST_PER_SEC: f32 = 4.0;
const AIM_DEG_PER_SEC: f32 = 70.0;
const MAX_STEPS_PER_FRAME: u32 = 5;
const TOAST_SECS: f32 = 2.5;
/// Longest a struck swing waits for the camera to return to the golfer.
const WINDUP_MAX_SECS: f32 = 1.0;
/// How long the holed card shows before the scorecard.
pub const HOLED_SECS: f32 = 2.0;

/// Holes, clubs and run rules, already parsed. Hosts load the text.
#[derive(Clone)]
pub struct Content {
    /// File name (for replays) and hole, in course order.
    pub holes: Vec<(String, Hole)>,
    pub clubs: Vec<Club>,
    /// Acorn Trail rules. Without them, the title screen offers only the round.
    pub run: Option<RunContent>,
}

impl Content {
    /// Parse content from source text, joining diagnostics into one message.
    pub fn parse(holes: &[(String, String)], clubs: &str, run: &str) -> Result<Content, String> {
        let join = |d: Vec<golf_sim::Diagnostic>| {
            d.iter().map(|d| d.to_string()).collect::<Vec<_>>().join("\n")
        };
        let clubs = parse_clubs("clubs.json", clubs).map_err(join)?;
        let run = golf_sim::content::parse_run_content("run.json", run, &clubs).map_err(join)?;
        let holes = holes
            .iter()
            .map(|(name, src)| Hole::parse(name, src).map(|h| (name.clone(), h)).map_err(join))
            .collect::<Result<Vec<_>, _>>()?;
        if holes.is_empty() {
            return Err("no holes in content/holes".into());
        }
        Ok(Content { holes, clubs, run: Some(run) })
    }

    pub fn round(&self) -> Round {
        Round::new(self.holes.iter().map(|(_, hole)| hole.clone()).collect(), self.clubs.clone(), SEED)
            .expect("content requires at least one hole")
    }
}

/// What is being played.
pub enum Play {
    /// The authored round, with its menus and personal bests.
    Round(Round),
    /// Acorn Trail.
    Run(Box<Run>),
    /// One hole on its own, with an optional pouch. The driver stages these.
    Hole { world: Box<World>, pouch: Vec<Upgrade> },
}

/// Personal bests, as the host has stored them.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Bests {
    pub holes: Vec<Option<u32>>,
    pub round: Option<u64>,
}

/// Work the host does for the app: files, storage and logging.
#[derive(Clone, Debug)]
pub enum Request {
    /// A hole was scored. `bests` already includes it; store it and, if the
    /// stored records differ, hand them back with [`App::set_bests`].
    SaveBests(Bests),
    SaveRoundReplay(RoundReplay),
    SaveRunReplay(RunReplay),
    LoadDailyBest(DailyDate),
    SaveDailyBest(DailyDate, DailyResult),
    LoadStampBook,
    SaveStampBook(StampBook),
    SaveState { path: String, state: Box<State> },
    /// A message for the developer console.
    Log(String),
}

/// The cached shot preview: the pure strike that reaches the target.
struct Preview {
    /// Everything the preview depends on. Includes the hole and wind, so a
    /// new hole with the ball on the same spot can't reuse a stale preview.
    key: PreviewKey,
    power: f32,
    path: Vec<PathPoint>,
    landing: Option<V3>,
    tree_contact: Option<golf_sim::trees::TreeHit>,
    dispersion: Option<Dispersion>,
}

type PreviewKey = (String, Target, V3, u64, f32, V3, Stance, Spin, ShotType, u64, u32, Option<u32>);

/// The single active pointer gesture (touch or mouse).
#[derive(Clone, Copy, Debug)]
enum Gesture {
    Idle,
    /// Pressed on the course; becomes a Pan once it moves past TAP_SLOP.
    Tap { start: (f32, f32), last: (f32, f32) },
    Pan { last: (f32, f32) },
    /// Two fingers: zoom. `d0` is the finger distance at the last zoom step.
    /// Stays active until every finger lifts (no stray pan/tap afterwards).
    Pinch { d0: f32 },
    /// Three fingers saved a state. Consume the remaining releases.
    Snapshot,
    /// Dragging the landing ring: the target follows the finger.
    Aim,
    ReliefLine { offset: f32 },
    /// Keep the original center if automatic club selection shifts the card.
    Spin(hud::Circle),
    /// A press that's already been handled (buttons, meter taps).
    Button,
}

/// The physical screen. `native` is the driver's preset: one physical pixel
/// per native pixel, with putting zoom staged on a virtual 2× screen.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Viewport {
    pub w: usize,
    pub h: usize,
    /// Physical pixels per CSS pixel. None skips the HUD scale cap.
    pub dpi: Option<f32>,
    pub native: bool,
}

impl Viewport {
    pub fn native(w: usize, h: usize) -> Self {
        Self { w, h, dpi: None, native: true }
    }

    pub fn screen(w: usize, h: usize, dpi: Option<f32>) -> Self {
        Self { w, h, dpi, native: false }
    }
}

pub struct App {
    content: Content,
    play: Play,
    run_screen: Option<RunScreen>,
    round_screen: Option<RoundScreen>,
    score_page: usize,
    holed_left: f32,
    bests: Bests,
    scene: Scene,
    selection: ClubSelection,
    spin: Spin,
    shot_type: ShotType,
    /// The intended target stays fixed when the club changes its reachable distance.
    target: Target,
    meter: Option<Meter>,
    gesture: Gesture,
    touch_id: Option<u64>,
    /// Every finger currently down (physical px), for pinch.
    fingers: BTreeMap<u64, (f32, f32)>,
    touch_mode: bool,
    held: BTreeSet<Key>,
    /// Zoom: offset from the default integer scale for this screen.
    zoom: i32,
    /// Manual zoom override for the current visit to the green.
    putt_zoom: Option<i32>,
    /// After a zoom: keep this map pixel under this physical screen point.
    zoom_anchor: Option<((f32, f32), (f32, f32))>,
    /// Seconds of play, summed from `tick`.
    clock: f64,
    last_tap: f64,
    viewport: Viewport,
    display: Display,
    /// Physical pixels per output pixel for `frame` (2 for the driver's
    /// staged putting zoom on a native viewport).
    sample_step: usize,
    pending: Option<RoundInput>,
    /// A struck swing held at the top of the backswing while the camera
    /// returns to the golfer, with the seconds it has waited.
    windup: Option<(RoundInput, f32)>,
    pouch_focus: Option<usize>,
    relief_distance: f32,
    acc: f32,
    toast: Option<(String, f32)>,
    muted: bool,
    run_seed: u64,
    stamp_book: StampBook,
    run_fx: view::fx::RunFx,
    today: Option<DailyDate>,
    daily_run: Option<DailyRun>,
    daily_bests: BTreeMap<DailyDate, DailyResult>,
    course: Canvas,
    /// Re-solved only when the preview key changes.
    preview: Option<Preview>,
    sounds: Vec<Cue>,
    requests: Vec<Request>,
    state_number: u64,
    stage: stage::Stage,
}

impl App {
    /// The game: the authored round's title screen.
    pub fn new(content: Content) -> App {
        let round = content.round();
        let mut app = App::with_play(content, Play::Round(round));
        app.round_screen = Some(RoundScreen::Title);
        app.requests.push(Request::LoadStampBook);
        app
    }

    /// Start in play (no menu) with the given round, run or hole.
    pub fn with_play(content: Content, play: Play) -> App {
        let holes = content.holes.len();
        let world = match &play {
            Play::Round(r) => r.world(),
            Play::Run(r) => r.world(),
            Play::Hole { world, .. } => world,
        };
        let target = Target::cup(world);
        let mut app = App {
            content,
            play,
            run_screen: None,
            round_screen: None,
            score_page: 0,
            holed_left: 0.0,
            bests: Bests { holes: vec![None; holes], round: None },
            scene: Scene::new(),
            selection: ClubSelection::default(),
            spin: Spin::NONE,
            shot_type: ShotType::Normal,
            target,
            meter: None,
            gesture: Gesture::Idle,
            touch_id: None,
            fingers: BTreeMap::new(),
            touch_mode: false,
            held: BTreeSet::new(),
            zoom: 0,
            putt_zoom: None,
            zoom_anchor: None,
            clock: 0.0,
            last_tap: -1.0,
            viewport: Viewport::native(view::W, view::H),
            display: Display::native(view::W, view::H),
            sample_step: 1,
            pending: None,
            windup: None,
            pouch_focus: None,
            relief_distance: 0.0,
            acc: 0.0,
            toast: None,
            muted: false,
            run_seed: SEED,
            stamp_book: StampBook::default(),
            run_fx: view::fx::RunFx::default(),
            today: None,
            daily_run: None,
            daily_bests: BTreeMap::new(),
            course: Canvas::new(view::W, view::H, view::palette::SKY[0]),
            preview: None,
            sounds: Vec::new(),
            requests: Vec::new(),
            state_number: 0,
            stage: stage::Stage::default(),
        };
        app.reset_hole();
        app.fit();
        app
    }

    /// A single hole, as the driver stages it. The pouch supplies items.
    pub fn for_hole(world: World, pouch: Vec<Upgrade>) -> App {
        let name = world.hole.name.clone();
        App::for_hole_at(name, world, pouch)
    }

    /// A single hole with its source path for saving snapshots.
    pub fn for_hole_at(path: String, world: World, pouch: Vec<Upgrade>) -> App {
        let content = Content {
            holes: vec![(path, world.hole.clone())],
            clubs: world.clubs.clone(),
            run: None,
        };
        App::with_play(content, Play::Hole { world: Box::new(world), pouch })
    }

    // ------------------------------------------------------------ host API

    pub fn content(&self) -> &Content {
        &self.content
    }

    /// Replace the content (F5 reload) and return to the title screen.
    pub fn reload(&mut self, content: Content) {
        self.bests = Bests { holes: vec![None; content.holes.len()], round: None };
        self.content = content;
        self.reset_round(RoundScreen::Title);
    }

    /// Set today's UTC date. Keep the start date of a run in progress.
    pub fn set_daily_date(&mut self, date: DailyDate) {
        if self.today != Some(date) {
            self.today = Some(date);
            self.requests.push(Request::LoadDailyBest(date));
        }
    }

    /// Merge a result and return the best known result for that date.
    pub fn merge_daily_best(&mut self, date: DailyDate, result: DailyResult) -> DailyResult {
        let best = self.daily_bests.entry(date).or_insert(result);
        if result.beats(*best) {
            *best = result;
        }
        *best
    }

    /// Associate a driver-staged run with its start date.
    pub fn stage_daily_run(&mut self, date: DailyDate) {
        self.daily_run = Some(DailyRun { date, starting_stamps: self.stamp_book.clone() });
        if let Some(run) = self.run().filter(|run| run.is_finished()) {
            self.merge_daily_best(date, DailyResult::from_run(run));
        }
    }

    pub fn stamp_book(&self) -> &StampBook {
        &self.stamp_book
    }

    /// Bring stored stamps into the current session, including concurrent saves.
    pub fn merge_stamp_book(&mut self, book: StampBook) {
        self.stamp_book.merge(&book);
    }

    pub fn play(&self) -> &Play {
        &self.play
    }

    pub fn world(&self) -> &World {
        world_of(&self.play)
    }

    pub fn run(&self) -> Option<&Run> {
        match &self.play {
            Play::Run(run) => Some(run),
            _ => None,
        }
    }

    pub fn round(&self) -> Option<&Round> {
        match &self.play {
            Play::Round(round) => Some(round),
            _ => None,
        }
    }

    pub fn bests(&self) -> &Bests {
        &self.bests
    }

    pub fn set_bests(&mut self, bests: Bests) {
        self.bests = bests;
    }

    pub fn muted(&self) -> bool {
        self.muted
    }

    pub fn set_muted(&mut self, muted: bool) {
        self.muted = muted;
    }

    /// The seed the next Acorn Trail starts with. The game sets it from the clock.
    pub fn set_run_seed(&mut self, seed: u64) {
        self.run_seed = seed;
    }

    pub fn touch_mode(&self) -> bool {
        self.touch_mode
    }

    pub fn round_screen(&self) -> Option<RoundScreen> {
        self.round_screen
    }

    pub fn run_screen(&self) -> Option<RunScreen> {
        self.run_screen
    }

    pub fn club(&self) -> &Club {
        &self.world().clubs[self.selection.index()]
    }

    pub fn is_auto_club(&self) -> bool {
        self.selection.is_auto()
    }

    pub fn target(&self) -> Target {
        self.target
    }

    pub fn spin(&self) -> Spin {
        self.spin
    }

    pub fn shot_type(&self) -> ShotType {
        self.shot_type
    }

    pub fn meter(&self) -> Option<Meter> {
        self.meter
    }

    pub fn toast_text(&self) -> Option<&str> {
        self.toast.as_ref().map(|(m, _)| m.as_str())
    }

    pub fn relief_distance(&self) -> f32 {
        self.relief_distance
    }

    pub fn display(&self) -> Display {
        self.display
    }

    pub fn scene(&self) -> &Scene {
        &self.scene
    }

    /// For benchmarks that time the terrain cache on its own.
    pub fn scene_mut(&mut self) -> &mut Scene {
        &mut self.scene
    }

    /// Sound cues since the last call, in order. Nothing is queued while muted.
    pub fn drain_sounds(&mut self) -> Vec<Cue> {
        std::mem::take(&mut self.sounds)
    }

    /// File, storage and log work since the last call.
    pub fn drain_requests(&mut self) -> Vec<Request> {
        std::mem::take(&mut self.requests)
    }

    /// The HUD layout for the current club, in UI native pixels.
    pub fn hud_layout(&self) -> hud::Layout {
        let club = self.club();
        hud::layout(self.display.ui.w, self.display.ui.h, &club.name, club.launch_deg > 0.0, self.touch_mode)
    }

    /// Advance real time: held keys, the swing meter, the fixed-step sim and
    /// toasts. Returns the sim events of the ticks that ran.
    pub fn tick(&mut self, dt: f32) -> Vec<Event> {
        self.clock += f64::from(dt);
        self.run_fx.tick(dt);
        if self.run_screen.is_some() {
            if self.toast_text() == Some(view::run::GOAL_TOAST) {
                self.tick_toast(dt);
            }
            return Vec::new();
        }
        if let Some(screen) = self.round_screen {
            return if screen == RoundScreen::Holed { self.tick_holed(dt) } else { Vec::new() };
        }
        self.hold_keys(dt);
        if let Some(out) = self.meter.as_mut().and_then(|m| m.advance(dt)) {
            self.finish_swing(out);
        }
        self.wind_up(dt);

        // Fixed-timestep sim.
        let mut all = Vec::new();
        self.acc += dt;
        let mut steps = 0;
        while self.acc >= DT && steps < MAX_STEPS_PER_FRAME {
            all.extend(self.step());
            self.acc -= DT;
            steps += 1;
            if self.follow_run_phase() {
                self.acc = 0.0;
                break;
            }
        }
        if steps == MAX_STEPS_PER_FRAME {
            self.acc = 0.0;
        }

        self.tick_toast(dt);
        all
    }

    fn tick_toast(&mut self, dt: f32) {
        if let Some((_, t)) = &mut self.toast {
            *t -= dt;
            if *t <= 0.0 {
                self.toast = None;
            }
        }
    }

    /// One sim tick in play, applying the pending input.
    fn step(&mut self) -> Vec<Event> {
        let input = self.pending.take();
        let was_relief = self.world().phase == Phase::Relief;
        if input == Some(RoundInput::DeclareUnplayable) {
            self.scene.rig.recenter();
        }
        let events = self.step_play(input);
        if !was_relief && self.world().phase == Phase::Relief {
            self.relief_distance = self.world().default_relief_distance();
            self.gesture = Gesture::Idle;
        }
        self.emit(&events, &[]);
        for e in &events {
            self.on_event(e.clone());
        }
        events
    }

    fn step_play(&mut self, input: Option<RoundInput>) -> Vec<Event> {
        let acorns_before = self.run().map(Run::acorns);
        let events = match &mut self.play {
            Play::Run(run) => run.step(input.map(|input| match input {
                RoundInput::Swing(swing) => RunInput::Swing(swing),
                RoundInput::DeclareUnplayable => RunInput::DeclareUnplayable,
                RoundInput::Relief(choice) => RunInput::Relief(choice),
                RoundInput::Advance => RunInput::Advance,
            })),
            Play::Round(round) => round.step(input),
            Play::Hole { world, .. } => match input {
                None => world.step(None),
                Some(RoundInput::Swing(swing)) if world.phase == Phase::Aiming => world.step(Some(&swing)),
                Some(RoundInput::Swing(_)) => {
                    vec![Event::Rejected { reason: "ball is not ready for a swing".into() }]
                }
                Some(RoundInput::DeclareUnplayable) => world.declare_unplayable(),
                Some(RoundInput::Relief(choice)) => world.take_relief(choice),
                Some(RoundInput::Advance) => {
                    vec![Event::Rejected { reason: "no next hole available".into() }]
                }
            },
        };
        if let Play::Run(run) = &self.play
            && events.iter().any(|event| matches!(event, Event::Swing { .. } | Event::Holed { .. }))
        {
            let mut earned = false;
            for stamp in run.new_stamps() {
                if self.stamp_book.earned.insert(stamp) {
                    self.run_fx.earn_stamp(stamp);
                    earned = true;
                }
            }
            let advanced = run.finished_rung().is_some_and(|rung| {
                self.stamp_book.record_rung_finish(rung)
            });
            if earned || advanced {
                self.requests.push(Request::SaveStampBook(self.stamp_book.clone()));
            }
        }
        if let Some(before) = acorns_before {
            self.animate_acorns(before);
        }
        let world = world_of(&self.play);
        self.scene.on_step(world, &events);
        events
    }

    /// Queue an input for the next sim tick (the game's swing, relief and
    /// unplayable decisions all go through here).
    pub fn submit(&mut self, input: RoundInput) {
        self.pending = Some(input);
    }

    // ------------------------------------------------------------ state

    fn emit(&mut self, events: &[Event], ui: &[UiTransition]) {
        if !self.muted {
            self.sounds.extend(sfx::cues(events, ui));
        }
    }

    fn animate_acorns(&mut self, before: u32) {
        if let Some(after) = self.run().map(Run::acorns)
            && before != after
        {
            self.run_fx.change_acorns(before, after);
            self.emit(&[], &[UiTransition::AcornsChanged { gain: after > before }]);
        }
    }

    fn reset_hole(&mut self) {
        self.scene.reset();
        self.toast = None;
        self.apply_wind_override();
        self.reset_target();
        self.meter = None;
        self.gesture = Gesture::Idle;
        self.pending = None;
        self.windup = None;
        self.pouch_focus = None;
        self.relief_distance = 0.0;
        self.preview = None;
        self.putt_zoom = None;
        self.zoom_anchor = None;
        self.last_tap = -1.0;
        self.acc = 0.0;
    }

    /// Aim at the cup, as far as the cup (the club's reach caps it).
    fn reset_target(&mut self) {
        let world = self.world();
        let target = Target::cup(world);
        let mut selection = ClubSelection::default();
        selection.reset(world, target, Spin::NONE, ShotType::Normal);
        self.target = target;
        self.spin = Spin::NONE;
        self.shot_type = ShotType::Normal;
        self.selection = selection;
    }

    fn set_target(&mut self, target: Target) {
        // Moving the target keeps the club. AUTO only picks at the start of a shot.
        self.target = target;
    }

    fn set_shot_type(&mut self, shot_type: ShotType) {
        if shot_type == self.shot_type {
            return;
        }
        // Keep the club unless it can't play this shot type (e.g. FLOP needs loft).
        if shot_type.for_loft(self.club().launch_deg) != shot_type {
            let (target, spin) = (self.target, self.spin);
            let mut selection = ClubSelection::default();
            selection.reset(self.world(), target, spin, shot_type);
            self.selection = selection;
        }
        self.shot_type = shot_type.for_loft(self.club().launch_deg);
    }

    fn select_club(&mut self, idx: usize) {
        if self.selection.index() != idx {
            self.emit(&[], &[UiTransition::ClubChanged]);
        }
        self.selection.override_with(idx);
        self.shot_type = self.shot_type.for_loft(self.club().launch_deg);
        if self.club().launch_deg == 0.0 {
            self.spin = Spin::NONE;
        }
    }

    fn toast(&mut self, msg: impl Into<String>) {
        self.toast = Some((msg.into(), TOAST_SECS));
    }

    fn aiming(&self) -> bool {
        self.world().phase == Phase::Aiming && self.pending.is_none() && self.windup.is_none()
    }

    /// Release a held swing once the camera shows the golfer, or after
    /// `WINDUP_MAX_SECS` so a swing never waits long.
    fn wind_up(&mut self, dt: f32) {
        let Some((_, waited)) = &mut self.windup else { return };
        *waited += dt;
        let waited = *waited;
        if waited >= WINDUP_MAX_SECS || self.scene.rig.watching_golfer(world_of(&self.play)) {
            self.pending = self.windup.take().map(|(input, _)| input);
        }
    }

    /// SWING button / Space / any tap while the meter runs: start the meter,
    /// set power, then set accuracy (three taps; a putt strikes on the power tap).
    fn meter_press(&mut self) {
        if !self.aiming() {
            return;
        }
        match &mut self.meter {
            None => {
                self.meter = Some(self.world().swing_meter(self.club(), self.target.aim_deg, self.shot_type));
                self.emit(&[], &[UiTransition::MeterStarted]);
            }
            Some(m) => {
                if let Some(out) = m.tap() {
                    self.finish_swing(out);
                } else {
                    self.emit(&[], &[UiTransition::PowerLocked]);
                }
            }
        }
    }

    fn finish_swing(&mut self, out: Outcome) {
        // Putts are always pure, so they get no strike-quality toast.
        let putt = self.meter.take().is_some_and(|m| m.putt);
        match out {
            Outcome::Cancelled => self.toast("Swing cancelled"),
            Outcome::Hit { power, accuracy } => {
                // Round so replays/shot files stay readable.
                let r = |v: f32| (v * 1000.0).round() / 1000.0;
                let swing = Swing {
                    club: self.club().id.clone(),
                    aim_deg: r(self.target.aim_deg),
                    power: r(power),
                    accuracy: r(accuracy),
                    spin: self.spin,
                    shot_type: self.shot_type,
                };
                let strike = match accuracy {
                    _ if putt => None,
                    0.0 => Some("Pure!"),
                    a if a < -0.5 => Some("Hooked!"),
                    a if a > 0.5 => Some("Sliced!"),
                    _ => None,
                };
                if let Some(strike) = strike {
                    self.toast(strike);
                }
                // Strike at once when the golfer is in view. Otherwise bring
                // the camera back to them first so the player sees the shot
                // leave the club.
                if self.scene.rig.watching_golfer(self.world()) {
                    self.pending = Some(RoundInput::Swing(swing));
                } else {
                    self.scene.rig.return_to_golfer();
                    self.windup = Some((RoundInput::Swing(swing), 0.0));
                }
            }
        }
    }

    fn choose_relief(&mut self, index: usize) {
        if self.pending.is_some() {
            return;
        }
        let Some(options) = self.world().relief_options(self.relief_distance) else { return };
        let choice = match index {
            0 if options.beside.is_some() => ReliefChoice::DropBeside,
            1 if options.line.is_some() => ReliefChoice::BackOnLine { distance: self.relief_distance },
            2 => ReliefChoice::Replay,
            _ => return,
        };
        self.pending = Some(RoundInput::Relief(choice));
    }

    fn pouch_cards(&self) -> Vec<&Upgrade> {
        match &self.play {
            Play::Run(run) => run.pouch().collect(),
            Play::Hole { pouch, .. } => pouch.iter().collect(),
            Play::Round(_) => Vec::new(),
        }
    }

    /// Use the item in `slot` now (no tooltip step).
    pub fn use_item(&mut self, slot: usize) -> Result<ItemEffect, String> {
        let effect = match self.pouch_cards().get(slot).map(|card| &card.reward) {
            Some(Reward::Item { effect }) => *effect,
            Some(_) => return Err("that slot does not contain a consumable".into()),
            None => return Err("no item in that slot".into()),
        };
        match &mut self.play {
            Play::Run(run) => {
                let before = run.acorns();
                run.apply(RunInput::UseItem { slot })?;
                self.animate_acorns(before);
            }
            Play::Hole { world, pouch } => {
                world.use_item(effect)?;
                pouch.remove(slot);
            }
            Play::Round(_) => unreachable!("rounds have no pouch"),
        }
        self.pouch_focus = None;
        self.preview = None;
        self.emit(&[], &[UiTransition::RoundAction]);
        if effect == ItemEffect::Mulligan {
            self.scene.rig.recenter();
            self.reset_target();
            self.toast("Shot undone");
        } else if self.selection.is_auto() {
            let (target, spin, shot_type) = (self.target, self.spin, self.shot_type);
            let mut selection = ClubSelection::default();
            selection.reset(self.world(), target, spin, shot_type);
            self.selection = selection;
        }
        Ok(effect)
    }

    /// First press shows the tooltip, the second uses the item.
    fn press_pouch(&mut self, slot: usize) {
        let Some(Reward::Item { effect }) = self.pouch_cards().get(slot).map(|card| card.reward.clone()) else {
            return;
        };
        if self.pouch_focus != Some(slot) || self.world().can_use_item(effect).is_err() {
            self.pouch_focus = Some(slot);
            return;
        }
        if let Err(reason) = self.use_item(slot) {
            self.toast(reason);
        }
    }

    fn on_event(&mut self, e: Event) {
        match e {
            Event::Swing { .. } => {
                self.preview = None;
                self.spin = Spin::NONE;
                self.shot_type = ShotType::Normal;
            }
            Event::Rejected { reason } => self.toast(reason),
            Event::Penalty { surface, .. } => {
                self.toast(match surface {
                    Surface::Water => "Splash! +1 stroke",
                    _ => "Into the trees! +1 stroke",
                });
                if self.world().phase != Phase::Relief {
                    self.reset_target();
                }
            }
            Event::Relief(taken) => {
                self.scene.rig.recenter();
                self.reset_target();
                if taken.reason != golf_sim::ReliefReason::OutOfBounds {
                    self.toast = None;
                }
            }
            Event::Rest { .. } => self.reset_target(),
            Event::Holed { strokes, .. } => {
                if matches!(self.play, Play::Round(_)) {
                    self.finish_hole(strokes);
                }
            }
            Event::Relic { rule, .. } => {
                use golf_sim::content::Relic;
                match rule {
                    Relic::WaterSkip => self.toast("Water skip!"),
                    Relic::Mulligan => {
                        self.reset_target();
                        self.toast("Free retry!");
                    }
                    _ => {}
                }
            }
            Event::GoalAchieved => self.toast(view::run::GOAL_TOAST),
            Event::Tree { .. } | Event::Bounce { .. } => {}
        }
    }

    // ------------------------------------------------------------ camera

    /// Step the zoom, keeping the map point under `at` (physical px) in place.
    fn zoom_by(&mut self, dz: i32, at: (f32, f32)) {
        let (x, y) = self.display.world.native(at.0, at.1);
        let map = self.scene.rig.screen_to_map(x, y);
        let zoom = self.display.zoom() + dz;
        if Rig::putting_framing(self.world(), self.club().launch_deg == 0.0) {
            self.putt_zoom = Some(zoom);
        } else {
            self.zoom = zoom;
        }
        self.zoom_anchor = Some((map, at));
    }

    fn pan(&mut self, dx: f32, dy: f32) {
        let s = self.display.world.scale as f32;
        let world = world_of(&self.play);
        self.scene.rig.pan(world, dx / s, dy / s);
    }

    /// Place the course and HUD layers on the screen and frame the camera.
    fn fit(&mut self) {
        let world = world_of(&self.play);
        let putting = Rig::putting_framing(world, world.clubs[self.selection.index()].launch_deg == 0.0);
        let Viewport { w, h, dpi, native } = self.viewport;
        let display = if native {
            let base = Display::native(w, h);
            let display = if putting { native_putting(base, world) } else { base };
            self.sample_step = display.w / base.w;
            display
        } else {
            self.sample_step = 1;
            if let Some(zoom) = self.stage.zoom {
                self.zoom = zoom;
                self.putt_zoom = putting.then_some(zoom);
            }
            let base = Display::for_screen(w, h, self.zoom, dpi);
            let display = if putting {
                // The close-up green draws twice the pixels per tile, so
                // half the course scale still matches the regular view.
                let min_scale = base.world.scale.div_ceil(view::camera::PUTT_DETAIL as u32);
                let zoom = self.putt_zoom.unwrap_or_else(|| Rig::putting_zoom(world, &base, min_scale));
                Display::for_screen(w, h, zoom, dpi)
            } else {
                self.putt_zoom = None;
                self.zoom = base.zoom();
                base
            };
            if self.putt_zoom.is_some() {
                self.putt_zoom = Some(display.zoom());
            }
            display
        };
        if (display.world.w, display.world.h) != (self.course.w, self.course.h) {
            self.course = Canvas::new(display.world.w, display.world.h, view::palette::SKY[0]);
        }
        let world_changed = display.world != self.display.world;
        self.display = display;
        self.scene.set_display(&display);
        if let Some((map, at)) = self.zoom_anchor.take().filter(|_| world_changed) {
            if !self.scene.rig.is_snapped() {
                self.scene.rig.snap(world);
            }
            let (x, y) = display.world.native(at.0, at.1);
            self.scene.rig.put(world, map, (x, y));
        }
        self.scene.rig.set_putting(world, putting, world_changed);
    }

    // ------------------------------------------------------------ render

    fn update_preview(&mut self) {
        if self.world().phase != Phase::Aiming {
            self.preview = None;
            return;
        }
        let w = self.world();
        let club = self.club();
        let stance = w.stance(club.launch_deg, self.target.aim_deg, self.shot_type);
        let staged = self.stage.power;
        let key = (
            club.id.clone(), self.target, w.ball.pos, w.hole.fingerprint(), w.hole.green_speed(),
            w.wind, stance, self.spin, self.shot_type, w.seed, w.strokes, staged.map(f32::to_bits),
        );
        if self.preview.as_ref().is_some_and(|p| p.key == key) {
            return;
        }
        let power = staged.unwrap_or_else(|| {
            w.power_for(&club.id, self.target.aim_deg, self.target.distance, self.spin, self.shot_type)
        });
        let swing = Swing {
            club: club.id.clone(),
            aim_deg: self.target.aim_deg,
            power,
            accuracy: 0.0,
            spin: self.spin,
            shot_type: self.shot_type,
        };
        let sim = w.simulate(&swing);
        let landing = sim.aim_point();
        let dispersion = landing.and_then(|p| dispersion(w, &swing, p));
        let tree_contact = sim.tree_contact();
        let path = view::preview_path(w, club.launch_deg == 0.0, sim.path);
        self.preview = Some(Preview { key, power, landing, tree_contact, path, dispersion });
    }

    /// Refresh the display and preview cache, so `ui()` is current.
    pub fn prepare(&mut self) {
        self.fit();
        if self.run_screen.is_none() && self.round_screen.is_none() {
            self.update_preview();
        }
    }

    /// The in-play HUD state. Call `prepare` (or `render`) first so the
    /// preview matches the current target.
    pub fn ui(&self) -> Ui {
        let world = self.world();
        let p = self.preview.as_ref().filter(|_| world.phase == Phase::Aiming && self.windup.is_none());
        let club = self.club();
        Ui {
            hud: self.stage.hud,
            muted: self.muted,
            help: world.strokes == 0 && world.surface() == Surface::Tee,
            touch: self.touch_mode,
            hole_no: self.hole_index() + 1,
            club: club.name.clone(),
            auto_club: self.selection.is_auto(),
            putter: club.launch_deg == 0.0,
            spin: self.spin,
            shot_type: self.shot_type,
            aim_deg: self.target.aim_deg,
            target_power: p.map_or(0.0, |p| p.power),
            meter: self.meter,
            windup: self.windup.is_some(),
            preview: p.map(|p| p.path.clone()).unwrap_or_default(),
            landing: p.and_then(|p| p.landing),
            tree_contact: p.and_then(|p| p.tree_contact),
            dispersion: p.and_then(|p| p.dispersion.clone()),
            relief_distance: self.relief_distance,
            pouch: self.pouch_view(),
            pouch_focus: self.pouch_focus,
            toast: self.toast.as_ref().map(|(m, _)| m.clone()),
        }
    }

    fn pouch_view(&self) -> Vec<view::run::PouchItem> {
        let world = self.world();
        let cards = match &self.stage.pouch {
            Some(cards) => cards.iter().collect(),
            None => self.pouch_cards(),
        };
        cards.into_iter().filter_map(|card| view::run::PouchItem::from_card(card, world)).collect()
    }

    fn hole_index(&self) -> usize {
        match &self.play {
            Play::Round(r) => r.index(),
            Play::Run(r) => r.index(),
            Play::Hole { .. } => 0,
        }
    }

    /// Draw the course and HUD (or menu) layers. Returns true when the UI
    /// canvas changed and needs uploading.
    pub fn render(&mut self) -> bool {
        self.prepare();
        let layer = self.display.ui;
        if let (Play::Run(run), Some(screen)) = (&self.play, self.run_screen) {
            let daily_end = self.daily_end(run, screen);
            let goal_toast = self.toast_text() == Some(view::run::GOAL_TOAST);
            return self.scene.render_run(
                run, screen, self.touch_mode, daily_end, goal_toast, self.run_fx.frame(),
                &mut self.course, layer,
            );
        }
        if self.round_screen == Some(RoundScreen::Stamps) {
            let world = world_of(&self.play);
            return self.scene.render_stamps(world, &self.stamp_book, &mut self.course, layer);
        }
        if let Some(screen) = self.round_screen {
            let ui = self.round_ui(screen);
            let world = world_of(&self.play);
            return self.scene.render_round(world, ui, &mut self.course, layer);
        }
        let ui = self.ui();
        match &self.play {
            Play::Run(run) => self.scene.render_run_play(run, &ui, self.run_fx.frame(), &mut self.course, layer),
            Play::Round(r) => {
                self.scene.render_world(r.world(), &ui, &mut self.course);
                self.scene.render_ui(r.world(), &ui, layer)
            }
            Play::Hole { world, .. } => {
                self.scene.render_world(world, &ui, &mut self.course);
                self.scene.render_ui(world, &ui, layer)
            }
        }
    }

    /// The course layer from the last `render`.
    pub fn course_canvas(&self) -> &Canvas {
        &self.course
    }

    /// The HUD / menu layer from the last `render`.
    pub fn ui_canvas(&self) -> &Canvas {
        self.scene.ui_canvas()
    }

    /// Render and composite one frame as a screenshot.
    pub fn frame(&mut self) -> Canvas {
        self.render();
        self.display.composite_sampled(&self.course, self.scene.ui_canvas(), self.sample_step)
    }
}

/// Stage putting zoom for a native-size viewport on a virtual 2× screen and
/// pin the HUD to the native viewport. Frames keep the viewport size.
fn native_putting(display: Display, world: &World) -> Display {
    let (w, h) = (display.w * 2, display.h * 2);
    let mut base = Display::new(w, h, 2 - view::native_size(w as f32, h as f32).2 as i32);
    base.ui = Layer { w: display.w, h: display.h, scale: 2, x: 0, y: 0 };
    // Never below one physical pixel per map pixel, so the sampled frame
    // keeps every pixel of the close-up green.
    let mut zoomed = Display::new(w, h, Rig::putting_zoom(world, &base, base.world.scale));
    zoomed.ui = base.ui;
    zoomed
}

fn world_of(play: &Play) -> &World {
    match play {
        Play::Round(r) => r.world(),
        Play::Run(r) => r.world(),
        Play::Hole { world, .. } => world,
    }
}

#[cfg(test)]
mod tests;
