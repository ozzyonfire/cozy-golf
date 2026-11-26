//! The playable game. macroquad is only the host here: window, input, and a
//! textures to show the software-rendered frame. All rules live in golf-sim and
//! all drawing in golf-view, so what the driver screenshots is what you see.

use golf_sim::aim::{ClubSelection, Dispersion, Target, dispersion};
use golf_sim::lie::Stance;
use golf_sim::meter::{Meter, Outcome};
use golf_sim::{Club, DT, Event, Hole, PathPoint, Phase, ReliefChoice, Round, RoundInput, ShotType, Spin, Swing, V3, parse_clubs};
use golf_view::{self as view, Scene, Ui, hud, raster::Canvas, round::Screen as RoundScreen};
use golf_view::display::{Display, Layer};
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
    key: (String, Target, V3, u64, f32, V3, Stance, Spin, ShotType, u64, u32),
    power: f32,
    path: Vec<PathPoint>,
    landing: Option<V3>,
    tree_contact: Option<golf_sim::trees::TreeHit>,
    dispersion: Option<Dispersion>,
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
    ReliefLine { offset: f32 },
    /// Keep the original center if automatic club selection shifts the card.
    Spin(hud::Circle),
    /// A press that's already been handled (buttons, meter taps).
    Button,
}

enum Ptr {
    Down(Vec2),
    Move(Vec2),
    Up(Vec2),
}

/// Macroquad draws in logical pixels. Layer placement is in physical pixels
/// so the GPU presents each native pixel at an integer scale.
fn draw_layer(texture: &Texture2D, layer: Layer, dpi: f32) {
    let scale = layer.scale as f32;
    let dest = vec2(layer.w as f32 * scale, layer.h as f32 * scale) / dpi;
    draw_texture_ex(
        texture,
        layer.x as f32 / dpi,
        layer.y as f32 / dpi,
        WHITE,
        DrawTextureParams { dest_size: Some(dest), ..Default::default() },
    );
}

fn layer_texture(canvas: &Canvas) -> Texture2D {
    let texture = Texture2D::from_rgba8(canvas.w as u16, canvas.h as u16, &canvas.px);
    texture.set_filter(FilterMode::Nearest);
    texture
}

fn frame_material() -> Material {
    use macroquad::miniquad::{UniformDesc, UniformType};

    load_material(
        ShaderSource::Glsl {
            vertex: "#version 100
                attribute vec3 position;
                attribute vec2 texcoord;
                #ifdef GL_FRAGMENT_PRECISION_HIGH
                    varying highp vec2 uv;
                #else
                    varying mediump vec2 uv;
                #endif
                uniform mat4 Model;
                uniform mat4 Projection;
                void main() {
                    gl_Position = Projection * Model * vec4(position, 1.0);
                    uv = texcoord;
                }",
            fragment: "#version 100
                #ifdef GL_FRAGMENT_PRECISION_HIGH
                    precision highp float;
                    varying highp vec2 uv;
                #else
                    precision mediump float;
                    varying mediump vec2 uv;
                #endif
                uniform sampler2D Texture;
                uniform sampler2D Course;
                uniform vec4 CourseUv;
                void main() {
                    vec4 ui = texture2D(Texture, uv);
                    if (ui.a == 1.0) {
                        gl_FragColor = ui;
                    } else {
                        vec3 course = texture2D(Course, CourseUv.xy + uv * CourseUv.zw).rgb;
                        if (ui.a == 0.0) {
                            gl_FragColor = vec4(course, 1.0);
                        } else {
                            #ifdef GL_FRAGMENT_PRECISION_HIGH
                                // Match Display::composite's RGBA8 source-over rounding.
                                float a = floor(ui.a * 255.0 + 0.5);
                                vec3 fg = floor(ui.rgb * 255.0 + 0.5);
                                vec3 bg = floor(course * 255.0 + 0.5);
                                vec3 rgb = floor((fg * a + bg * (255.0 - a) + 127.5) / 255.0);
                                gl_FragColor = vec4(rgb / 255.0, 1.0);
                            #else
                                gl_FragColor = vec4(mix(course, ui.rgb, ui.a), 1.0);
                            #endif
                        }
                    }
                }",
        },
        MaterialParams {
            uniforms: vec![UniformDesc::new("CourseUv", UniformType::Float4)],
            textures: vec!["Course".into()],
            ..Default::default()
        },
    )
    .expect("frame texture material")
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
    selection: ClubSelection,
    spin: Spin,
    shot_type: ShotType,
    /// The intended target stays fixed when the club changes its reachable distance.
    target: Target,
    meter: Option<Meter>,
    gesture: Gesture,
    touch_id: Option<u64>,
    /// Every finger currently down (physical px), for pinch.
    fingers: HashMap<u64, Vec2>,
    touch_mode: bool,
    /// Zoom: offset from the default integer scale for this screen.
    zoom: i32,
    /// Manual zoom override for the current visit to the green.
    putt_zoom: Option<i32>,
    /// After a zoom: keep this map pixel under this physical screen point.
    zoom_anchor: Option<((f32, f32), Vec2)>,
    last_tap: f64,
    display: Display,
    /// Macroquad reports touches in physical pixels, but mouse and screen
    /// dimensions in logical pixels. Convert the latter with this factor.
    dpi: f32,
    pending: Option<RoundInput>,
    pouch_focus: Option<usize>,
    relief_distance: f32,
    acc: f32,
    toast: Option<(String, f32)>,
    world_canvas: Canvas,
    world_texture: Texture2D,
    ui_texture: Option<Texture2D>,
    frame_material: Material,
    /// Re-solved only when the preview key changes.
    preview: Option<Preview>,
}

impl Game {
    fn new(content: Content, audio: audio::Audio) -> Game {
        let canvas = Canvas::new(view::W, view::H, view::palette::SKY[0]);
        let texture = layer_texture(&canvas);
        let frame_material = frame_material();
        frame_material.set_texture("Course", texture.clone());
        let round = content.round();
        let records = records::Records::load(&content.holes);
        let mut g = Game {
            audio,
            scene: Scene::new(),
            content,
            target: Target::cup(round.world()),
            round,
            run: None,
            run_screen: None,
            round_screen: Some(RoundScreen::Title),
            score_page: 0,
            holed_left: 0.0,
            records,
            selection: ClubSelection::default(),
            spin: Spin::NONE,
            shot_type: ShotType::Normal,
            meter: None,
            gesture: Gesture::Idle,
            touch_id: None,
            fingers: HashMap::new(),
            touch_mode: false,
            zoom: 0,
            putt_zoom: None,
            zoom_anchor: None,
            last_tap: -1.0,
            display: Display::native(view::W, view::H),
            dpi: 1.0,
            pending: None,
            pouch_focus: None,
            relief_distance: 0.0,
            acc: 0.0,
            toast: None,
            world_canvas: canvas,
            world_texture: texture,
            ui_texture: None,
            frame_material,
            preview: None,
        };
        g.reset_hole();
        g
    }

    fn reset_hole(&mut self) {
        self.scene.reset();
        self.toast = None;
        self.reset_target();
        self.meter = None;
        self.gesture = Gesture::Idle;
        self.pending = None;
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
        let world = Self::active_world(&self.round, self.run.as_ref());
        self.target = Target::cup(world);
        self.spin = Spin::NONE;
        self.shot_type = ShotType::Normal;
        self.selection.reset(world, self.target, self.spin, self.shot_type);
    }

    fn set_target(&mut self, target: Target) {
        if target != self.target {
            let world = Self::active_world(&self.round, self.run.as_ref());
            self.selection.retarget(world, target, self.spin, self.shot_type);
            self.target = target;
        }
    }

    fn set_spin(&mut self, spin: Spin) {
        if self.spin != spin {
            self.spin = spin;
            if self.selection.is_auto() {
                let world = Self::active_world(&self.round, self.run.as_ref());
                self.selection.reset(world, self.target, spin, self.shot_type);
            }
        }
    }

    fn set_shot_type(&mut self, shot_type: ShotType) {
        if shot_type == self.shot_type {
            return;
        }
        if self.selection.is_auto() || shot_type.for_loft(self.club().launch_deg) != shot_type {
            let world = Self::active_world(&self.round, self.run.as_ref());
            self.selection.reset(world, self.target, self.spin, shot_type);
        }
        self.shot_type = shot_type.for_loft(self.club().launch_deg);
    }

    fn club(&self) -> &Club {
        &self.world().clubs[self.selection.index()]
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

        if self.world().phase == Phase::Relief {
            let step = (is_key_pressed(KeyCode::W) as i32 - is_key_pressed(KeyCode::S) as i32) as f32;
            if let Some(spot) = self.world().relief_line_end()
                && let Some(limit) = self.world().relief_line_distance(spot)
            {
                self.relief_distance = (self.relief_distance + 0.25 * step).clamp(0.0, limit);
            }
            for (i, key) in [KeyCode::Key1, KeyCode::Key2, KeyCode::Key3].into_iter().enumerate() {
                if is_key_pressed(key) {
                    self.choose_relief(i);
                }
            }
        }

        let n_clubs = self.world().clubs.len();

        if self.world().phase == Phase::Aiming && self.meter.is_none() && self.pending.is_none() {
            for (slot, key) in [KeyCode::J, KeyCode::K].into_iter().enumerate() {
                if is_key_pressed(key) {
                    self.press_pouch(slot);
                }
            }
            if is_key_pressed(KeyCode::Escape) {
                self.pouch_focus = None;
            }
            if is_key_pressed(KeyCode::U) && self.world().can_declare_unplayable() {
                self.pending = Some(RoundInput::DeclareUnplayable);
            }
            let mut target = self.target;
            let fine = if is_key_down(KeyCode::LeftShift) { 0.2 } else { 1.0 };
            if is_key_down(KeyCode::Left) || is_key_down(KeyCode::A) {
                target.aim_deg -= AIM_DEG_PER_SEC * dt * fine;
            }
            if is_key_down(KeyCode::Right) || is_key_down(KeyCode::D) {
                target.aim_deg += AIM_DEG_PER_SEC * dt * fine;
            }
            if is_key_down(KeyCode::W) {
                target.distance += DIST_PER_SEC * dt * fine;
            }
            if is_key_down(KeyCode::S) {
                target.distance = (target.distance - DIST_PER_SEC * dt * fine).max(0.5);
            }
            self.set_target(target);
            if is_key_pressed(KeyCode::Up) {
                self.select_club((self.selection.index() + n_clubs - 1) % n_clubs);
            }
            if is_key_pressed(KeyCode::Down) {
                self.select_club((self.selection.index() + 1) % n_clubs);
            }
            if self.club().launch_deg > 0.0 {
                if is_key_pressed(KeyCode::B) {
                    let next = match self.shot_type {
                        ShotType::Normal => ShotType::Punch,
                        ShotType::Punch => ShotType::Flop,
                        ShotType::Flop => ShotType::Normal,
                    };
                    self.set_shot_type(next);
                }
                let pressed = |key| is_key_pressed(key) as i32;
                let side = pressed(KeyCode::E) - pressed(KeyCode::Q);
                let top = pressed(KeyCode::T) - pressed(KeyCode::F);
                if is_key_pressed(KeyCode::X) {
                    self.set_spin(Spin::NONE);
                } else if side != 0 || top != 0 {
                    let x = (self.spin.side + 0.25 * side as f32).clamp(-1.0, 1.0);
                    let y = (self.spin.top + 0.25 * top as f32).clamp(-1.0, 1.0);
                    self.set_spin(hud::spin_point(x, y));
                }
            }
        }
        if is_key_pressed(KeyCode::Space) {
            self.pouch_focus = None;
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
        let centre = vec2(screen_width(), screen_height()) * self.dpi / 2.0;
        if is_key_pressed(KeyCode::Equal) || is_key_pressed(KeyCode::KpAdd) {
            self.zoom_by(1, centre);
        }
        if is_key_pressed(KeyCode::Minus) || is_key_pressed(KeyCode::KpSubtract) {
            self.zoom_by(-1, centre);
        }
        let wheel = mouse_wheel().1;
        if wheel != 0.0 {
            let m: Vec2 = mouse_position().into();
            self.zoom_by(if wheel > 0.0 { 1 } else { -1 }, m * self.dpi);
        }

        // Fixed-timestep sim.
        self.acc += dt;
        let mut steps = 0;
        while self.acc >= DT && steps < MAX_STEPS_PER_FRAME {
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
        if self.selection.index() != idx {
            self.audio.emit(&[], &[UiTransition::ClubChanged]);
        }
        self.selection.override_with(idx, self.target);
        self.shot_type = self.shot_type.for_loft(self.club().launch_deg);
        if self.club().launch_deg == 0.0 {
            self.spin = Spin::NONE;
        }
    }

    /// SWING button / Space / any tap while the meter runs: start the meter,
    /// set power, then set accuracy (three taps; a putt strikes on the power tap).
    fn meter_press(&mut self) {
        if self.world().phase != Phase::Aiming || self.pending.is_some() {
            return;
        }
        match &mut self.meter {
            None => {
                self.meter = Some(self.world().swing_meter(self.club(), self.target.aim_deg, self.shot_type));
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
                let swing = Swing {
                    club: self.club().id.clone(),
                    aim_deg: r(self.target.aim_deg),
                    power: r(power),
                    accuracy: r(accuracy),
                    spin: self.spin,
                    shot_type: self.shot_type,
                };
                if accuracy == 0.0 {
                    self.toast("Pure!");
                } else if accuracy < -0.5 {
                    self.toast("Hooked!");
                } else if accuracy > 0.5 {
                    self.toast("Sliced!");
                }
                self.pending = Some(RoundInput::Swing(swing));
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
            let m = Vec2::from(mouse_position()) * self.dpi;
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
        if pts.len() == 2 && !matches!(self.gesture, Gesture::Button | Gesture::Spin(_)) {
            out.clear();
            self.gesture = Gesture::Pinch { d0: pts[0].distance(pts[1]).max(1.0) };
        }
    }

    /// Step the zoom, keeping the map point under `at` (physical px) in place.
    fn zoom_by(&mut self, dz: i32, at: Vec2) {
        let (x, y) = self.display.world.native(at.x, at.y);
        let map = self.scene.rig.screen_to_map(x, y);
        let zoom = self.display.zoom() + dz;
        if view::Rig::putting_framing(self.world(), self.club().launch_deg == 0.0) {
            self.putt_zoom = Some(zoom);
        } else {
            self.zoom = zoom;
        }
        self.zoom_anchor = Some((map, at));
    }

    fn layout(&self) -> hud::Layout {
        let club = self.club();
        let show_spin = club.launch_deg > 0.0;
        hud::layout(self.display.ui.w, self.display.ui.h, &club.name, show_spin)
    }

    fn on_pointer(&mut self, ev: Ptr) {
        if self.world().phase == Phase::Relief {
            self.on_relief_pointer(ev);
            return;
        }
        let lay = self.layout();
        let aiming = self.world().phase == Phase::Aiming && self.pending.is_none();
        match ev {
            Ptr::Down(p) => {
                let (x, y) = self.display.ui.native(p.x, p.y);
                let (wx, wy) = self.display.world.native(p.x, p.y);
                let slot = lay.pouch.into_iter().position(|r| r.contains(x, y))
                    .filter(|&slot| aiming && self.meter.is_none()
                        && self.run.as_ref().is_some_and(|run| slot < run.pouch().len()));
                if slot.is_none() {
                    self.pouch_focus = None;
                }
                self.gesture = if let Some(slot) = slot {
                    self.press_pouch(slot);
                    Gesture::Button
                } else if lay.sound.contains(x, y) {
                    self.audio.toggle_mute();
                    Gesture::Button
                } else if self.meter.is_some() || lay.swing.contains(x, y) {
                    // While the meter runs, a tap anywhere else counts: big target.
                    self.meter_press();
                    Gesture::Button
                } else if aiming && lay.unplayable.contains(x, y) && self.world().can_declare_unplayable() {
                    self.pending = Some(RoundInput::DeclareUnplayable);
                    Gesture::Button
                } else if lay.club.contains(x, y) {
                    if aiming {
                        self.select_club((self.selection.index() + 1) % self.world().clubs.len());
                    }
                    Gesture::Button
                } else if let Some(ball) = lay.spin.filter(|ball| aiming && ball.contains(x, y)) {
                    self.set_spin(hud::spin_at(ball, x, y));
                    Gesture::Spin(ball)
                } else if let Some(shot_type) = lay.shot_at(x, y).filter(|_| aiming) {
                    self.set_shot_type(shot_type);
                    Gesture::Button
                } else if aiming && self.near_landing(wx, wy) {
                    Gesture::Aim
                } else {
                    Gesture::Tap { start: p, last: p }
                };
            }
            Ptr::Move(p) => match self.gesture {
                Gesture::Tap { start, last } => {
                    if (p - start).length() / self.display.ui.scale as f32 > TAP_SLOP {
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
                Gesture::Spin(ball) if aiming && self.meter.is_none() => {
                    let (x, y) = self.display.ui.native(p.x, p.y);
                    self.set_spin(hud::spin_at(ball, x, y));
                }
                Gesture::Aim if aiming && self.meter.is_none() => {
                    let (x, y) = self.display.world.native(p.x, p.y);
                    self.target_at(x, y);
                }
                _ => {}
            },
            Ptr::Up(p) => {
                match self.gesture {
                    Gesture::Spin(ball) if aiming && self.meter.is_none() => {
                        let (x, y) = self.display.ui.native(p.x, p.y);
                        self.set_spin(hud::spin_at(ball, x, y));
                    }
                    Gesture::Tap { .. } => {
                        let (x, y) = self.display.world.native(p.x, p.y);
                        self.tap(x, y);
                    }
                    _ => {}
                }
                self.gesture = Gesture::Idle;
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

    fn on_relief_pointer(&mut self, ev: Ptr) {
        let lay = hud::relief_layout(self.display.ui.w, self.display.ui.h);
        match ev {
            Ptr::Down(p) => {
                let (x, y) = self.display.ui.native(p.x, p.y);
                self.gesture = if lay.sound.contains(x, y) {
                    self.audio.toggle_mute();
                    Gesture::Button
                } else if let Some(i) = lay.choices.iter().position(|r| r.contains(x, y)) {
                    self.choose_relief(i);
                    Gesture::Button
                } else if lay.panel.contains(x, y) {
                    Gesture::Button
                } else {
                    let (x, y) = self.display.world.native(p.x, p.y);
                    if let Some(offset) = self.scene.relief_drag_offset(self.world(), self.relief_distance, x, y) {
                        self.move_relief_marker(x, y, offset);
                        Gesture::ReliefLine { offset }
                    } else {
                        Gesture::Tap { start: p, last: p }
                    }
                };
            }
            Ptr::Move(p) => match self.gesture {
                Gesture::ReliefLine { offset } => {
                    let (x, y) = self.display.world.native(p.x, p.y);
                    self.move_relief_marker(x, y, offset);
                }
                Gesture::Tap { start, last }
                    if (p - start).length() / self.display.ui.scale as f32 > TAP_SLOP =>
                {
                    self.pan(p - last);
                    self.gesture = Gesture::Pan { last: p };
                }
                Gesture::Pan { last } => {
                    self.pan(p - last);
                    self.gesture = Gesture::Pan { last: p };
                }
                _ => {}
            },
            Ptr::Up(_) => self.gesture = Gesture::Idle,
        }
    }

    fn move_relief_marker(&mut self, x: f32, y: f32, offset: f32) {
        let at = self.scene.screen_to_ground(self.world(), x, y);
        if let Some(distance) = self.world().relief_line_distance(at) {
            self.relief_distance = (distance + offset).max(0.0);
        }
    }

    fn pan(&mut self, delta: Vec2) {
        let s = self.display.world.scale as f32;
        let world = Self::active_world(&self.round, self.run.as_ref());
        self.scene.rig.pan(world, delta.x / s, delta.y / s);
    }

    fn tap(&mut self, x: f32, y: f32) {
        let now = get_time();
        if now - self.last_tap < DOUBLE_TAP_SECS {
            self.scene.rig.recenter();
        }
        self.last_tap = now;
        if self.world().phase == Phase::Aiming && self.pending.is_none() && self.meter.is_none() {
            self.target_at(x, y);
        }
    }

    /// Target the ground under a native screen pixel: sets aim and distance.
    fn target_at(&mut self, x: f32, y: f32) {
        let target = self.scene.screen_to_ground(self.world(), x, y);
        let d = target - self.world().ball.pos;
        if d.len_xy() > 0.3 {
            self.set_target(Target {
                aim_deg: golf_sim::math::deg(golf_sim::math::atan2(d.y, d.x)),
                distance: d.len_xy(),
            });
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
            Event::Swing { .. } => {
                self.preview = None;
                self.spin = Spin::NONE;
                self.shot_type = ShotType::Normal;
            }
            Event::Rejected { reason } => self.toast(reason),
            Event::Penalty { surface, .. } => {
                self.toast(match surface {
                    golf_sim::Surface::Water => "Splash! +1 stroke",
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
            Event::Tree { .. } | Event::Bounce { .. } => {}
        }
    }

    fn update_preview(&mut self) {
        if self.world().phase != Phase::Aiming {
            self.preview = None;
            return;
        }
        let w = self.world();
        let club = self.club();
        let stance = w.stance(club.launch_deg, self.target.aim_deg, self.shot_type);
        let key = (club.id.clone(), self.target, w.ball.pos, w.hole.fingerprint(), w.hole.green_speed(), w.wind, stance, self.spin, self.shot_type, w.seed, w.strokes);
        if self.preview.as_ref().is_some_and(|p| p.key == key) {
            return;
        }
        let power = w.power_for(&club.id, self.target.aim_deg, self.target.distance, self.spin, self.shot_type);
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

    fn ui(&self) -> Ui {
        let p = self.preview.as_ref().filter(|_| self.world().phase == Phase::Aiming);
        Ui {
            hud: true,
            muted: self.audio.muted(),
            help: self.world().strokes == 0,
            touch: self.touch_mode,
            hole_no: self.run.as_ref().map_or(self.round.index(), golf_sim::run::Run::index) + 1,
            club: self.club().name.clone(),
            auto_club: self.selection.is_auto(),
            putter: self.club().launch_deg == 0.0,
            spin: self.spin,
            shot_type: self.shot_type,
            aim_deg: self.target.aim_deg,
            target_power: p.map_or(0.0, |p| p.power),
            meter: self.meter,
            preview: p.map(|p| p.path.clone()).unwrap_or_default(),
            landing: p.and_then(|p| p.landing),
            tree_contact: p.and_then(|p| p.tree_contact),
            dispersion: p.and_then(|p| p.dispersion.clone()),
            relief_distance: self.relief_distance,
            pouch: self.run.iter().flat_map(|run| {
                run.pouch().filter_map(|card| view::run::PouchItem::from_card(card, run.world()))
            }).collect(),
            pouch_focus: self.pouch_focus,
            toast: self.toast.as_ref().map(|(m, _)| m.clone()),
        }
    }

    fn fit_screen(&mut self) {
        self.dpi = screen_dpi_scale();
        let pw = (screen_width() * self.dpi).round().max(1.0) as usize;
        let ph = (screen_height() * self.dpi).round().max(1.0) as usize;
        let world = Self::active_world(&self.round, self.run.as_ref());
        let putting = view::Rig::putting_framing(world, self.club().launch_deg == 0.0);
        let base = Display::for_screen(pw, ph, self.zoom, Some(self.dpi));
        let display = if putting {
            let zoom = self.putt_zoom.unwrap_or_else(|| view::Rig::putting_zoom(world, &base));
            Display::for_screen(pw, ph, zoom, Some(self.dpi))
        } else {
            self.putt_zoom = None;
            self.zoom = base.zoom();
            base
        };
        if self.putt_zoom.is_some() {
            self.putt_zoom = Some(display.zoom());
        }
        if (display.world.w, display.world.h) != (self.world_canvas.w, self.world_canvas.h) {
            self.world_canvas = Canvas::new(display.world.w, display.world.h, view::palette::SKY[0]);
            self.world_texture = layer_texture(&self.world_canvas);
            self.frame_material.set_texture("Course", self.world_texture.clone());
        }
        let world_changed = display.world != self.display.world;
        self.display = display;
        self.scene.set_display(&display);
        if let Some((map, at)) = self.zoom_anchor.take().filter(|_| world_changed) {
            let world = Self::active_world(&self.round, self.run.as_ref());
            if !self.scene.rig.is_snapped() {
                self.scene.rig.snap(world);
            }
            let (x, y) = display.world.native(at.x, at.y);
            self.scene.rig.put(world, map, (x, y));
        }
        self.scene.rig.set_putting(world, putting, world_changed);
    }

    fn draw(&mut self) {
        let ui_layer = self.display.ui;
        let ui_changed = if let (Some(run), Some(screen)) = (&self.run, self.run_screen) {
            self.scene.render_run(run, screen, self.touch_mode, &mut self.world_canvas, ui_layer)
        } else if let Some(screen) = self.round_screen {
            let ui = Self::round_ui(&self.round, &self.records, screen, self.score_page, self.audio.muted());
            self.scene.render_round(self.round.world(), ui, &mut self.world_canvas, ui_layer)
        } else {
            self.update_preview();
            let ui = self.ui();
            if let Some(run) = &self.run {
                self.scene.render_run_play(run, &ui, &mut self.world_canvas, ui_layer)
            } else {
                self.scene.render_world(self.round.world(), &ui, &mut self.world_canvas);
                self.scene.render_ui(self.round.world(), &ui, ui_layer)
            }
        };
        if ui_changed {
            let canvas = self.scene.ui_canvas();
            match &self.ui_texture {
                Some(tex) if tex.width() as usize == canvas.w && tex.height() as usize == canvas.h => {
                    tex.update_from_bytes(canvas.w as u32, canvas.h as u32, &canvas.px);
                }
                _ => self.ui_texture = Some(layer_texture(canvas)),
            }
        }
        self.world_texture.update_from_bytes(self.world_canvas.w as u32, self.world_canvas.h as u32, &self.world_canvas.px);
        clear_background(BLACK);
        if let Some(texture) = &self.ui_texture {
            let world = self.display.world;
            let ui = self.display.ui;
            let world_w = world.w as f32 * world.scale as f32;
            let world_h = world.h as f32 * world.scale as f32;
            // Map the UI quad's UVs into the independently scaled course texture.
            let course_uv = vec4(
                (ui.x - world.x) as f32 / world_w,
                (ui.y - world.y) as f32 / world_h,
                ui.w as f32 * ui.scale as f32 / world_w,
                ui.h as f32 * ui.scale as f32 / world_h,
            );
            self.frame_material.set_uniform("CourseUv", course_uv);
            gl_use_material(&self.frame_material);
            draw_layer(texture, ui, self.dpi);
            gl_use_default_material();
        }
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
        game.fit_screen();
        game.draw();
        next_frame().await;
    }
}
