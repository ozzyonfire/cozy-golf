//! The playable game. macroquad is only the host here: window, input, and a
//! texture to show the software-rendered frame. All rules live in golf-sim and
//! all drawing in golf-view, so what the driver screenshots is what you see.

use golf_sim::meter::{Meter, Outcome};
use golf_sim::{Club, DT, Event, Hole, PathPoint, Phase, Round, Swing, V3, parse_clubs};
use golf_view::{self as view, Scene, Ui, hud, raster::Canvas, round::Screen as RoundScreen};
use golf_view::sfx::UiTransition;
use macroquad::prelude::*;
use std::collections::HashMap;

mod audio;
mod records;
mod round_flow;
mod run_flow;

mod embedded {
    include!(concat!(env!("OUT_DIR"), "/content.rs"));
}

const SEED: u64 = 1;
/// Keyboard target distance change (world units per second).
const DIST_PER_SEC: f32 = 4.0;
const AIM_DEG_PER_SEC: f32 = 70.0;
const MAX_STEPS_PER_FRAME: u32 = 5;
const TOAST_SECS: f32 = 2.5;
/// A press that moves less than this (native px) is a tap, not a pan.
const TAP_SLOP: f32 = 3.0;
const DOUBLE_TAP_SECS: f64 = 0.3;
/// Finger-distance ratio that steps the zoom by one integer scale.
const PINCH_STEP: f32 = 1.25;
/// Grab radius (native px) around the landing ring for drag-to-aim; generous
/// because a fingertip covers ~10 native px on a phone.
const RING_GRAB: f32 = 16.0;

fn window_conf() -> Conf {
    Conf {
        window_title: "Cozy Golf".into(),
        window_width: 960,
        window_height: 540,
        window_resizable: true,
        // Physical pixels, so the integer pixel-art scale is crisp on phones.
        high_dpi: true,
        ..Default::default()
    }
}

struct Content {
    holes: Vec<(String, Hole)>,
    clubs: Vec<Club>,
    run: golf_sim::content::RunContent,
}

fn parse_content(holes: &[(String, String)], clubs: &str, run: &str) -> Result<Content, String> {
    let join = |d: Vec<golf_sim::Diagnostic>| d.iter().map(|d| d.to_string()).collect::<Vec<_>>().join("\n");
    let clubs = parse_clubs("clubs.json", clubs).map_err(join)?;
    let run = golf_sim::content::parse_run_content("run.json", run, &clubs).map_err(join)?;
    let holes = holes
        .iter()
        .map(|(name, src)| Hole::parse(name, src).map(|h| (name.clone(), h)).map_err(join))
        .collect::<Result<Vec<_>, _>>()?;
    if holes.is_empty() {
        return Err("no holes in content/holes".into());
    }
    Ok(Content { holes, clubs, run })
}

fn embedded_content() -> Result<Content, String> {
    let holes: Vec<_> = embedded::HOLES.iter().map(|(n, s)| (n.to_string(), s.to_string())).collect();
    parse_content(&holes, embedded::CLUBS, include_str!("../../../content/run.json"))
}

#[cfg(not(target_arch = "wasm32"))]
mod disk {
    use std::path::PathBuf;

    pub fn root() -> PathBuf {
        PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."))
    }

    /// F5: re-read content from disk without restarting (native only).
    pub fn load() -> Result<super::Content, String> {
        let dir = root().join("content/holes");
        let mut paths: Vec<_> = std::fs::read_dir(&dir)
            .map_err(|e| e.to_string())?
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| p.extension().is_some_and(|x| x == "json"))
            .collect();
        paths.sort();
        let mut holes = Vec::new();
        for p in paths {
            let src = std::fs::read_to_string(&p).map_err(|e| e.to_string())?;
            holes.push((p.file_name().unwrap().to_string_lossy().into_owned(), src));
        }
        let clubs = std::fs::read_to_string(root().join("content/clubs.json")).map_err(|e| e.to_string())?;
        let run = std::fs::read_to_string(root().join("content/run.json")).map_err(|e| e.to_string())?;
        super::parse_content(&holes, &clubs, &run)
    }
}

/// The cached shot preview: the pure strike that reaches the target.
struct Preview {
    /// Everything the preview depends on. Includes the hole and wind, so a
    /// new hole with the ball on the same spot can't reuse a stale preview.
    key: (String, f32, f32, V3, u64, V3),
    power: f32,
    path: Vec<PathPoint>,
    landing: Option<V3>,
}

/// The single active pointer gesture (touch or mouse).
#[derive(Clone, Copy)]
enum Gesture {
    Idle,
    /// Pressed on the course; becomes a Pan once it moves past TAP_SLOP.
    Tap { start: Vec2, last: Vec2 },
    Pan { last: Vec2 },
    /// Two fingers: zoom. `d0` is the finger distance at the last zoom step.
    /// Stays active until every finger lifts (no stray pan/tap afterwards).
    Pinch { d0: f32 },
    /// Dragging the landing ring: the target follows the finger.
    Aim,
    /// A press that's already been handled (buttons, meter taps).
    Button,
}

enum Ptr {
    Down(Vec2),
    Move(Vec2),
    Up(Vec2),
}

/// Screen ↔ native mapping for the current frame. Everything here is in
/// *physical* pixels: macroquad reports touches in physical pixels but the
/// screen size and mouse in logical (CSS) pixels, so those get multiplied by
/// the DPI scale. Mixing the two broke taps on high-DPI phones.
#[derive(Clone, Copy)]
struct Screen {
    /// Physical pixels per native pixel.
    scale: f32,
    ox: f32,
    oy: f32,
    dpi: f32,
}

impl Screen {
    fn native(&self, p: Vec2) -> (f32, f32) {
        ((p.x - self.ox) / self.scale, (p.y - self.oy) / self.scale)
    }
}

struct Game {
    audio: audio::Audio,
    content: Content,
    round: Round,
    run: Option<golf_sim::run::Run>,
    run_screen: Option<view::run::Screen>,
    round_screen: Option<RoundScreen>,
    score_page: usize,
    holed_left: f32,
    records: records::Records,
    scene: Scene,
    club_idx: usize,
    aim_deg: f32,
    /// Distance to the target the player picked (clamped to the club's reach
    /// when solving for power, so switching clubs keeps the intent).
    want_dist: f32,
    meter: Option<Meter>,
    gesture: Gesture,
    touch_id: Option<u64>,
    /// Every finger currently down (physical px), for pinch.
    fingers: HashMap<u64, Vec2>,
    touch_mode: bool,
    /// Zoom: offset from the default integer scale for this screen.
    zoom: i32,
    /// After a zoom: keep this map pixel under this physical screen point.
    zoom_anchor: Option<((f32, f32), Vec2)>,
    last_tap: f64,
    screen: Screen,
    pending: Option<Swing>,
    acc: f32,
    toast: Option<(String, f32)>,
    canvas: Canvas,
    texture: Texture2D,
    /// Re-solved only when the club, target, ball or hole change.
    preview: Option<Preview>,
}

impl Game {
    fn new(content: Content, audio: audio::Audio) -> Game {
        let canvas = Canvas::new(view::W, view::H, view::palette::SKY[0]);
        let texture = Texture2D::from_rgba8(view::W as u16, view::H as u16, &canvas.px);
        texture.set_filter(FilterMode::Nearest);
        let round = content.round();
        let records = records::Records::load(&content.holes);
        let mut g = Game {
            audio,
            scene: Scene::new(),
            content,
            round,
            run: None,
            run_screen: None,
            round_screen: Some(RoundScreen::Title),
            score_page: 0,
            holed_left: 0.0,
            records,
            club_idx: 0,
            aim_deg: 0.0,
            want_dist: 0.0,
            meter: None,
            gesture: Gesture::Idle,
            touch_id: None,
            fingers: HashMap::new(),
            touch_mode: false,
            zoom: 0,
            zoom_anchor: None,
            last_tap: -1.0,
            screen: Screen { scale: 2.0, ox: 0.0, oy: 0.0, dpi: 1.0 },
            pending: None,
            acc: 0.0,
            toast: None,
            canvas,
            texture,
            preview: None,
        };
        g.reset_hole();
        g
    }

    fn reset_hole(&mut self) {
        self.scene.reset();
        self.toast = None;
        self.reset_target();
        self.club_idx = 0;
        self.meter = None;
        self.gesture = Gesture::Idle;
        self.pending = None;
        self.preview = None;
        self.zoom_anchor = None;
        self.last_tap = -1.0;
        self.acc = 0.0;
    }

    /// Aim at the cup, as far as the cup (the club's reach caps it).
    fn reset_target(&mut self) {
        let world = Self::active_world(&self.round, self.run.as_ref());
        self.aim_deg = world.aim_to_cup_deg();
        self.want_dist = world.ball.pos.dist_xy(world.hole.cup);
    }

    fn club(&self) -> &Club {
        &self.world().clubs[self.club_idx]
    }

    fn toast(&mut self, msg: impl Into<String>) {
        self.toast = Some((msg.into(), TOAST_SECS));
    }

    fn update(&mut self) {
        let dt = get_frame_time().min(0.1);
        if is_key_pressed(KeyCode::M) {
            self.audio.toggle_mute();
        }
        #[cfg(not(target_arch = "wasm32"))]
        if is_key_pressed(KeyCode::F5) {
            match disk::load() {
                Ok(c) => {
                    self.content = c;
                    self.records = records::Records::load(&self.content.holes);
                    self.reset_round(RoundScreen::Title);
                    return;
                }
                Err(e) => {
                    eprintln!("{e}");
                    self.toast("Reload failed: see terminal");
                }
            }
        }
        if let Some(screen) = self.run_screen {
            self.update_run_screen(screen);
            return;
        }
        if let Some(screen) = self.round_screen {
            self.update_round_screen(screen, dt);
            return;
        }
        if self.run.is_none() && is_key_pressed(KeyCode::R) {
            self.reset_round(RoundScreen::Intro);
            return;
        }

        let n_clubs = self.world().clubs.len();

        if self.world().phase == Phase::Aiming && self.meter.is_none() {
            let fine = if is_key_down(KeyCode::LeftShift) { 0.2 } else { 1.0 };
            if is_key_down(KeyCode::Left) || is_key_down(KeyCode::A) {
                self.aim_deg -= AIM_DEG_PER_SEC * dt * fine;
            }
            if is_key_down(KeyCode::Right) || is_key_down(KeyCode::D) {
                self.aim_deg += AIM_DEG_PER_SEC * dt * fine;
            }
            if is_key_down(KeyCode::W) {
                self.want_dist += DIST_PER_SEC * dt * fine;
            }
            if is_key_down(KeyCode::S) {
                self.want_dist = (self.want_dist - DIST_PER_SEC * dt * fine).max(0.5);
            }
            if is_key_pressed(KeyCode::Up) {
                self.select_club((self.club_idx + n_clubs - 1) % n_clubs);
            }
            if is_key_pressed(KeyCode::Down) {
                self.select_club((self.club_idx + 1) % n_clubs);
            }
        }
        if is_key_pressed(KeyCode::Space) {
            self.meter_press();
        }
        if is_key_pressed(KeyCode::Escape) && self.meter.take().is_some() {
            self.toast("Swing cancelled");
        }
        for ev in self.pointer_events() {
            self.on_pointer(ev);
        }
        if let Some(out) = self.meter.as_mut().and_then(|m| m.advance(dt)) {
            self.finish_swing(out);
        }
        if is_key_pressed(KeyCode::C) {
            self.scene.rig.recenter();
        }
        let centre = vec2(screen_width(), screen_height()) * self.screen.dpi / 2.0;
        if is_key_pressed(KeyCode::Equal) || is_key_pressed(KeyCode::KpAdd) {
            self.zoom_by(1, centre);
        }
        if is_key_pressed(KeyCode::Minus) || is_key_pressed(KeyCode::KpSubtract) {
            self.zoom_by(-1, centre);
        }
        let wheel = mouse_wheel().1;
        if wheel != 0.0 {
            let m: Vec2 = mouse_position().into();
            self.zoom_by(if wheel > 0.0 { 1 } else { -1 }, m * self.screen.dpi);
        }

        // Fixed-timestep sim.
        self.acc += dt;
        let mut steps = 0;
        while self.acc >= DT && steps < MAX_STEPS_PER_FRAME {
            let input = self.pending.take();
            let events = self.step_play(input);
            self.audio.emit(&events, &[]);
            for e in events {
                self.on_event(e);
            }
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

        if let Some((_, t)) = &mut self.toast {
            *t -= dt;
            if *t <= 0.0 {
                self.toast = None;
            }
        }
    }

    fn select_club(&mut self, idx: usize) {
        if self.club_idx != idx {
            self.club_idx = idx;
            self.audio.emit(&[], &[UiTransition::ClubChanged]);
        }
    }

    /// SWING button / Space / any tap while the meter runs: start the meter,
    /// set power, then set accuracy (three taps).
    fn meter_press(&mut self) {
        if self.world().phase != Phase::Aiming || self.pending.is_some() {
            return;
        }
        match &mut self.meter {
            None => {
                self.meter = Some(Meter::start());
                self.audio.emit(&[], &[UiTransition::MeterStarted]);
            }
            Some(m) => {
                if let Some(out) = m.tap() {
                    self.finish_swing(out);
                } else {
                    self.audio.emit(&[], &[UiTransition::PowerLocked]);
                }
            }
        }
    }

    fn finish_swing(&mut self, out: Outcome) {
        self.meter = None;
        match out {
            Outcome::Cancelled => self.toast("Swing cancelled"),
            Outcome::Hit { power, accuracy } => {
                // Round so replays/shot files stay readable.
                let r = |v: f32| (v * 1000.0).round() / 1000.0;
                let swing = Swing { club: self.club().id.clone(), aim_deg: r(self.aim_deg), power: r(power), accuracy: r(accuracy) };
                if accuracy == 0.0 {
                    self.toast("Pure!");
                } else if accuracy < -0.5 {
                    self.toast("Hooked!");
                } else if accuracy > 0.5 {
                    self.toast("Sliced!");
                }
                self.pending = Some(swing);
            }
        }
    }

    /// Touches and the left mouse button as one pointer (physical px). The
    /// first finger drives taps/pans/buttons; a second finger turns the
    /// gesture into a pinch (handled here, not emitted).
    fn pointer_events(&mut self) -> Vec<Ptr> {
        let mut out = Vec::new();
        for t in touches() {
            self.touch_mode = true;
            match t.phase {
                TouchPhase::Started | TouchPhase::Moved | TouchPhase::Stationary => {
                    self.fingers.insert(t.id, t.position);
                }
                TouchPhase::Ended | TouchPhase::Cancelled => {
                    self.fingers.remove(&t.id);
                }
            }
            let mine = self.touch_id == Some(t.id);
            match t.phase {
                TouchPhase::Started if self.touch_id.is_none() && self.fingers.len() == 1 => {
                    self.touch_id = Some(t.id);
                    out.push(Ptr::Down(t.position));
                }
                TouchPhase::Moved | TouchPhase::Stationary if mine => out.push(Ptr::Move(t.position)),
                TouchPhase::Ended | TouchPhase::Cancelled if mine => {
                    self.touch_id = None;
                    out.push(Ptr::Up(t.position));
                }
                _ => {}
            }
        }
        if self.round_screen.is_none() && self.run_screen.is_none() {
            self.pinch(&mut out);
        }
        if !self.touch_mode {
            let m = Vec2::from(mouse_position()) * self.screen.dpi;
            if is_mouse_button_pressed(MouseButton::Left) {
                out.push(Ptr::Down(m));
            } else if is_mouse_button_down(MouseButton::Left) {
                out.push(Ptr::Move(m));
            }
            if is_mouse_button_released(MouseButton::Left) {
                out.push(Ptr::Up(m));
            }
        }
        out
    }

    /// Two fingers down: zoom one integer scale per PINCH_STEP of spread,
    /// anchored at the midpoint. Swing/button presses are never hijacked.
    fn pinch(&mut self, out: &mut Vec<Ptr>) {
        let pts: Vec<Vec2> = self.fingers.values().copied().take(2).collect();
        if let Gesture::Pinch { d0 } = self.gesture {
            out.clear();
            if self.fingers.is_empty() {
                self.gesture = Gesture::Idle;
                self.touch_id = None;
            } else if pts.len() == 2 {
                let (d, mid) = (pts[0].distance(pts[1]).max(1.0), (pts[0] + pts[1]) / 2.0);
                if d / d0 > PINCH_STEP {
                    self.zoom_by(1, mid);
                    self.gesture = Gesture::Pinch { d0: d };
                } else if d0 / d > PINCH_STEP {
                    self.zoom_by(-1, mid);
                    self.gesture = Gesture::Pinch { d0: d };
                }
            }
            return;
        }
        if pts.len() == 2 && !matches!(self.gesture, Gesture::Button) {
            out.clear();
            self.gesture = Gesture::Pinch { d0: pts[0].distance(pts[1]).max(1.0) };
        }
    }

    /// Step the zoom, keeping the map point under `at` (physical px) in place.
    fn zoom_by(&mut self, dz: i32, at: Vec2) {
        let (x, y) = self.screen.native(at);
        let map = self.scene.rig.screen_to_map(x, y);
        self.zoom += dz;
        self.zoom_anchor = Some((map, at));
    }

    fn layout(&self) -> hud::Layout {
        let mut ui = Ui::idle(self.world());
        ui.club = self.club().name.clone();
        hud::layout(self.canvas.w, self.canvas.h, &ui)
    }

    fn on_pointer(&mut self, ev: Ptr) {
        let lay = self.layout();
        let aiming = self.world().phase == Phase::Aiming;
        match ev {
            Ptr::Down(p) => {
                let (x, y) = self.screen.native(p);
                self.gesture = if lay.sound.contains(x, y) {
                    self.audio.toggle_mute();
                    Gesture::Button
                } else if self.meter.is_some() || lay.swing.contains(x, y) {
                    // While the meter runs, a tap anywhere else counts: big target.
                    self.meter_press();
                    Gesture::Button
                } else if lay.club.contains(x, y) {
                    if aiming {
                        self.select_club((self.club_idx + 1) % self.world().clubs.len());
                    }
                    Gesture::Button
                } else if aiming && self.near_landing(x, y) {
                    Gesture::Aim
                } else {
                    Gesture::Tap { start: p, last: p }
                };
            }
            Ptr::Move(p) => match self.gesture {
                Gesture::Tap { start, last } => {
                    if (p - start).length() / self.screen.scale > TAP_SLOP {
                        self.pan(p - last);
                        self.gesture = Gesture::Pan { last: p };
                    } else {
                        self.gesture = Gesture::Tap { start, last: p };
                    }
                }
                Gesture::Pan { last } => {
                    self.pan(p - last);
                    self.gesture = Gesture::Pan { last: p };
                }
                Gesture::Aim => {
                    let (x, y) = self.screen.native(p);
                    self.target_at(x, y);
                }
                _ => {}
            },
            Ptr::Up(p) => {
                if let Gesture::Tap { .. } = self.gesture {
                    let (x, y) = self.screen.native(p);
                    self.tap(x, y);
                }
                self.gesture = Gesture::Idle;
            }
        }
    }

    fn pan(&mut self, delta: Vec2) {
        let s = self.screen.scale;
        let world = Self::active_world(&self.round, self.run.as_ref());
        self.scene.rig.pan(world, delta.x / s, delta.y / s);
    }

    fn tap(&mut self, x: f32, y: f32) {
        let now = get_time();
        if now - self.last_tap < DOUBLE_TAP_SECS {
            self.scene.rig.recenter();
        }
        self.last_tap = now;
        if self.world().phase == Phase::Aiming {
            self.target_at(x, y);
        }
    }

    /// Target the ground under a native screen pixel: sets aim and distance.
    fn target_at(&mut self, x: f32, y: f32) {
        let target = self.scene.screen_to_ground(self.world(), x, y);
        let d = target - self.world().ball.pos;
        if d.len_xy() > 0.3 {
            self.aim_deg = golf_sim::math::deg(golf_sim::math::atan2(d.y, d.x));
            self.want_dist = d.len_xy();
        }
    }

    /// Is (x, y) on the landing ring of the current preview?
    fn near_landing(&self, x: f32, y: f32) -> bool {
        self.preview.as_ref().and_then(|p| p.landing).is_some_and(|p| {
            let (lx, ly) = self.scene.world_to_screen(p);
            (lx - x).hypot(ly - y) <= RING_GRAB
        })
    }

    fn on_event(&mut self, e: Event) {
        match e {
            Event::Swing { .. } => self.preview = None,
            Event::Rejected { reason } => self.toast(reason),
            Event::Penalty { surface, .. } => {
                self.toast(match surface {
                    golf_sim::Surface::Water => "Splash! +1 stroke",
                    _ => "Into the trees! +1 stroke",
                });
                self.reset_target();
            }
            Event::Rest { surface, .. } => {
                self.reset_target();
                if surface == golf_sim::Surface::Green
                    && let Some(i) = self.world().clubs.iter().position(|c| c.launch_deg == 0.0)
                {
                    self.club_idx = i;
                }
            }
            Event::Holed { strokes, .. } => {
                if self.run.is_none() {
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
            Event::Bounce { .. } => {}
        }
    }

    fn update_preview(&mut self) {
        if self.world().phase != Phase::Aiming {
            self.preview = None;
            return;
        }
        let w = self.world();
        let club = self.club().id.clone();
        let key = (club.clone(), self.aim_deg, self.want_dist, w.ball.pos, w.hole.fingerprint(), w.wind);
        if self.preview.as_ref().is_some_and(|p| p.key == key) {
            return;
        }
        let power = w.power_for(&club, self.aim_deg, self.want_dist);
        let sim = w.simulate(&Swing { club, aim_deg: self.aim_deg, power, accuracy: 0.0 });
        self.preview = Some(Preview { key, power, landing: sim.contact(), path: sim.path });
    }

    fn ui(&self) -> Ui {
        let p = self.preview.as_ref().filter(|_| self.world().phase == Phase::Aiming);
        Ui {
            hud: true,
            muted: self.audio.muted(),
            help: self.world().strokes == 0,
            touch: self.touch_mode,
            hole_no: self.run.as_ref().map_or(self.round.index(), golf_sim::run::Run::index) + 1,
            club: self.club().name.clone(),
            aim_deg: self.aim_deg,
            target_power: p.map_or(0.0, |p| p.power),
            meter: self.meter,
            preview: p.map(|p| p.path.clone()).unwrap_or_default(),
            landing: p.and_then(|p| p.landing),
            toast: self.toast.as_ref().map(|(m, _)| m.clone()),
        }
    }

    /// Fit the native canvas to the window: integer scale (default + zoom),
    /// filling the screen. Works in physical pixels (see `Screen`).
    fn fit_screen(&mut self) {
        let dpi = screen_dpi_scale();
        let (pw, ph) = (screen_width() * dpi, screen_height() * dpi);
        let (_, _, base) = view::native_size(pw, ph);
        let (lo, hi) = view::scale_range(pw, ph);
        let scale = (base as i32 + self.zoom).clamp(lo as i32, hi as i32);
        self.zoom = scale - base as i32;
        let (nw, nh, scale) = view::native_size_at(pw, ph, scale as u32);
        if (nw, nh) != (self.canvas.w, self.canvas.h) {
            self.canvas = Canvas::new(nw, nh, view::palette::SKY[0]);
            self.texture = Texture2D::from_rgba8(nw as u16, nh as u16, &self.canvas.px);
            self.texture.set_filter(FilterMode::Nearest);
            self.scene.set_viewport(nw, nh);
        }
        let s = scale as f32;
        self.screen = Screen { scale: s, ox: ((pw - nw as f32 * s) / 2.0).floor(), oy: ((ph - nh as f32 * s) / 2.0).floor(), dpi };
        if let Some((map, at)) = self.zoom_anchor.take() {
            let world = Self::active_world(&self.round, self.run.as_ref());
            if !self.scene.rig.is_snapped() {
                self.scene.rig.snap(world);
            }
            let (x, y) = self.screen.native(at);
            self.scene.rig.put(world, map, (x, y));
        }
    }

    fn draw(&mut self) {
        if let (Some(run), Some(screen)) = (&self.run, self.run_screen) {
            self.scene.render_run(run, screen, &mut self.canvas);
        } else if let Some(screen) = self.round_screen {
            let ui = Self::round_ui(&self.round, &self.records, screen, self.score_page, self.audio.muted());
            self.scene.render_round(self.round.world(), &ui, &mut self.canvas);
        } else {
            self.update_preview();
            let ui = self.ui();
            if let Some(run) = &self.run {
                self.scene.render_run_play(run, &ui, &mut self.canvas);
            } else {
                self.scene.render(self.round.world(), &ui, &mut self.canvas);
            }
        }
        let (nw, nh) = (self.canvas.w, self.canvas.h);
        self.texture.update_from_bytes(nw as u32, nh as u32, &self.canvas.px);
        clear_background(BLACK);
        // macroquad draws in logical pixels: convert from physical.
        let Screen { scale, ox, oy, dpi } = self.screen;
        let dest = vec2(nw as f32 * scale, nh as f32 * scale) / dpi;
        draw_texture_ex(&self.texture, ox / dpi, oy / dpi, WHITE, DrawTextureParams { dest_size: Some(dest), ..Default::default() });
    }
}

#[macroquad::main(window_conf)]
async fn main() {
    let content = match embedded_content() {
        Ok(c) => c,
        Err(e) => {
            eprintln!("content failed validation:\n{e}");
            return;
        }
    };
    // Touches are handled directly; don't also replay them as mouse clicks.
    simulate_mouse_with_touch(false);
    let mut game = Game::new(content, audio::Audio::load().await);
    loop {
        game.fit_screen();
        game.update();
        game.draw();
        next_frame().await;
    }
}
