//! golf-view: turns a `World` (+ UI state) into pixels, entirely in software at
//! the native pixel-art resolution. The game and the headless driver share this
//! path, so a driver screenshot is exactly what the player sees.
//!
//! Frame = cached terrain layer (animated water + cloud shadows)
//!       → ground decals (ball/golfer shadows, landing marker)
//!       → depth-sorted sprites (props, flag, golfer, ball)
//!       → effects, aim preview → HUD.

pub mod art;
pub mod camera;
pub mod display;
pub mod font;
pub mod fx;
pub mod hud;
pub mod palette;
pub mod raster;
pub mod round;
pub mod stamps;
pub mod run;
pub mod sfx;
mod terrain;

use art::Art;
use golf_sim::aim::Dispersion;
use golf_sim::meter::Meter;
use golf_sim::{Event, PathPoint, Phase, Surface, V3, World, math};
use palette::{INK, SHADOW, WHITE};
pub use raster::Canvas;

/// Reference resolution: a phone in portrait (the primary target). The real
/// size adapts to the screen (`native_size`); desktop is typically 480x270.
pub const W: usize = 195;
pub const H: usize = 422;
/// Default zoom: the short side of the screen shows about this many native pixels.
pub const NATIVE_SHORT: f32 = 190.0;
/// Zoom limits (pinch / wheel): the short side stays within this many native pixels.
pub const NATIVE_SHORT_MIN: f32 = 120.0;
pub const NATIVE_SHORT_MAX: f32 = 420.0;
/// Screen pixels per world unit (one course tile) on the ground.
pub const TILE: f32 = 24.0;
/// Screen pixels per world unit of height (the oblique tilt).
pub const Z_PX: f32 = 14.0;
/// The ball sprite's centre sits this far (world units) above its position.
const BALL_LIFT: f32 = 2.0 / Z_PX;

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Rgba(pub u8, pub u8, pub u8, pub u8);

pub type P = (f32, f32);

/// Snap to a pixel centre so small sprites don't shimmer.
pub fn snap(p: P) -> P {
    (p.0.floor() + 0.5, p.1.floor() + 0.5)
}

pub use camera::{Camera, Rig};

/// Pick the native resolution for a physical screen (in *physical* pixels):
/// the largest integer pixel scale that keeps the short side at least
/// `NATIVE_SHORT` native pixels. Returns (native_w, native_h, scale).
/// 960x540 → 480x270 @2, phone portrait 1170x2532 → 195x422 @6.
pub fn native_size(screen_w: f32, screen_h: f32) -> (usize, usize, u32) {
    let short = screen_w.min(screen_h).max(1.0);
    native_size_at(screen_w, screen_h, ((short / NATIVE_SHORT).floor() as u32).max(1))
}

/// Native resolution at a given integer scale (physical px per native px).
pub fn native_size_at(screen_w: f32, screen_h: f32, scale: u32) -> (usize, usize, u32) {
    let scale = scale.max(1);
    let w = (screen_w / scale as f32).ceil().max(1.0) as usize;
    let h = (screen_h / scale as f32).ceil().max(1.0) as usize;
    (w, h, scale)
}

/// Integer scales allowed for zooming on this screen: (most zoomed out, most zoomed in).
pub fn scale_range(screen_w: f32, screen_h: f32) -> (u32, u32) {
    let short = screen_w.min(screen_h).max(1.0);
    let lo = ((short / NATIVE_SHORT_MAX).ceil() as u32).max(1);
    let hi = ((short / NATIVE_SHORT_MIN).floor() as u32).max(lo);
    (lo, hi)
}

/// Presentation state owned by the game (not the sim).
#[derive(Clone, Debug)]
pub struct Ui {
    pub hud: bool,
    pub muted: bool,
    pub help: bool,
    /// Show touch hints and controls wording.
    pub touch: bool,
    pub hole_no: usize,
    pub club: String,
    pub auto_club: bool,
    pub putter: bool,
    pub spin: golf_sim::Spin,
    pub shot_type: golf_sim::ShotType,
    pub aim_deg: f32,
    /// Power whose pure strike reaches the target (the notch on the meter).
    pub target_power: f32,
    /// The swing meter while a swing is in progress.
    pub meter: Option<Meter>,
    /// The swing is struck and waits at the top of the backswing while the
    /// camera returns to the golfer.
    pub windup: bool,
    /// Pure strike path, or pre-spaced dots along the first part of a putt.
    pub preview: Vec<PathPoint>,
    /// Where that shot first meets the ground (`ShotSim::contact`): the ring.
    pub landing: Option<V3>,
    pub tree_contact: Option<golf_sim::trees::TreeHit>,
    pub dispersion: Option<Dispersion>,
    pub toast: Option<String>,
    pub relief_distance: f32,
    pub pouch: Vec<run::PouchItem>,
    pub pouch_focus: Option<usize>,
}

/// Presentation scale for distances: world units (tiles) to yards.
pub const YARDS_PER_UNIT: f32 = 10.0;

pub fn yards(units: f32) -> i32 {
    (units * YARDS_PER_UNIT).round() as i32
}

impl Ui {
    /// A sensible UI for headless renders: aiming at the cup with the first club.
    pub fn idle(world: &World) -> Ui {
        Ui {
            hud: true,
            muted: false,
            help: true,
            touch: false,
            hole_no: 1,
            club: world.clubs.first().map(|c| c.name.clone()).unwrap_or_default(),
            auto_club: false,
            putter: world.clubs.first().is_some_and(|c| c.launch_deg == 0.0),
            spin: golf_sim::Spin::NONE,
            shot_type: golf_sim::ShotType::Normal,
            aim_deg: world.aim_to_cup_deg(),
            target_power: 0.0,
            meter: None,
            windup: false,
            preview: Vec::new(),
            pouch: Vec::new(),
            pouch_focus: None,
            landing: None,
            tree_contact: None,
            dispersion: None,
            toast: None,
            relief_distance: world.default_relief_distance(),
        }
    }
}

#[derive(Default)]
pub struct Scene {
    pub fx: fx::Fx,
    pub rig: Rig,
    terrain: Option<terrain::Layer>,
    /// The same map at `camera::PUTT_DETAIL`, built on the first putt.
    terrain_detail: Option<terrain::Layer>,
    overlay: Canvas,
    overlay_state: Option<Overlay<'static>>,
}

#[derive(PartialEq)]
enum Overlay<'a> {
    Hidden,
    Hud(hud::State<'a>),
    RunHud { hud: hud::State<'a>, status: run::Status<'a> },
    RunMenu(run::Menu),
    Stamps(golf_sim::stamps::StampBook),
    Round {
        ui: round::Ui<'a>,
        intro: round::Intro<'a>,
        holed: Option<hud::State<'a>>,
    },
}

impl Overlay<'_> {
    fn into_owned(self) -> Overlay<'static> {
        match self {
            Self::Hidden => Overlay::Hidden,
            Self::Hud(hud) => Overlay::Hud(hud.into_owned()),
            Self::RunHud { hud, status } => Overlay::RunHud {
                hud: hud.into_owned(),
                status: status.into_owned(),
            },
            Self::RunMenu(menu) => Overlay::RunMenu(menu),
            Self::Stamps(book) => Overlay::Stamps(book),
            Self::Round { ui, intro, holed } => Overlay::Round {
                ui: ui.into_owned(),
                intro: intro.into_owned(),
                holed: holed.map(hud::State::into_owned),
            },
        }
    }

    fn draw(&self, out: &mut Canvas) {
        match self {
            Self::Hidden => {}
            Self::Hud(state) => hud::draw(out, state, true),
            Self::RunHud { hud, status } => {
                hud::draw(out, hud, true);
                run::status(out, status, hud.showing_relief());
            }
            Self::RunMenu(menu) => run::draw(out, menu),
            Self::Stamps(book) => stamps::draw(out, book),
            Self::Round { ui, intro, holed } => {
                if let Some(state) = holed {
                    hud::draw(out, state, false);
                }
                round::draw(out, intro, ui);
            }
        }
    }
}

enum Item<'a> {
    Sprite(&'a str, P, bool),
    /// Screen position and height above the ground (world units).
    Ball(P, f32),
    Flag(P, bool, u64),
}

impl Scene {
    pub fn new() -> Scene {
        Scene::default()
    }

    /// Call after every `World::step` with the events it returned.
    pub fn on_step(&mut self, world: &World, events: &[Event]) {
        self.fx.on_step(world, events);
        self.rig.on_step(world, events);
    }

    /// Forget effects and re-frame the camera (e.g. when loading a new hole).
    pub fn reset(&mut self) {
        self.fx = fx::Fx::default();
        self.rig.unsnap();
    }

    /// The viewport size the camera frames for. Set before stepping/rendering.
    pub fn set_viewport(&mut self, w: usize, h: usize) {
        self.rig.set_viewport(w, h, 1.0);
    }

    pub fn set_display(&mut self, display: &display::Display) {
        let world = display.world;
        let ui_to_world = display.ui.scale as f32 / world.scale as f32;
        self.rig.set_viewport(world.w, world.h, ui_to_world);
    }

    pub fn viewport(&self) -> (usize, usize) {
        self.rig.viewport()
    }

    /// Native screen pixel of a world point (current camera).
    pub fn world_to_screen(&self, p: V3) -> P {
        self.rig.camera().project(p)
    }

    /// The course point and its numbered badge start the same drag.
    pub fn relief_marker_targets(&self, spot: V3, min_radius: f32) -> [hud::Circle; 2] {
        let (cx, cy) = snap(self.world_to_screen(spot));
        let (w, h) = self.viewport();
        let (bx, by) = relief_badge_position((cx, cy), 1, w, h, self.rig.relief_panel_top());
        [
            hud::Circle { cx, cy, r: 10.0_f32.max(min_radius) },
            hud::Circle { cx: bx as f32, cy: by as f32, r: 9.0_f32.max(min_radius) },
        ]
    }

    /// Grab the marker without moving it under an off-center finger. Tapping
    /// the visible ray also starts a drag, even when the marker is off-screen.
    pub fn relief_drag_offset(&self, world: &World, distance: f32, x: f32, y: f32, min_radius: f32) -> Option<f32> {
        let options = world.relief_options(distance)?;
        let spot = options.line?;
        let cursor = self.screen_to_ground(world, x, y);
        let cursor_distance = world.relief_line_distance(cursor)?;
        if self.relief_marker_targets(spot, min_radius).iter().any(|c| c.contains(x, y)) {
            return Some(world.relief_line_distance(spot)? - cursor_distance);
        }
        let ray = (world.relief_line_end()? - options.reference).with_z(0.0).normalized();
        let on_ray = options.reference + ray * cursor_distance;
        let at = world.hole.on_ground(on_ray.x, on_ray.y);
        let (rx, ry) = self.world_to_screen(at);
        ((rx - x).hypot(ry - y) <= 6.0).then_some(0.0)
    }

    /// Ground point under a native screen pixel.
    pub fn screen_to_ground(&self, world: &World, x: f32, y: f32) -> V3 {
        self.rig.camera().unproject(&world.hole, x, y)
    }

    /// Build the terrain cache ahead of rendering, if necessary.
    /// Builds the close-up green layer the first time a putt needs it.
    pub fn prepare_terrain(&mut self, hole: &golf_sim::Hole) {
        let detail = self.rig.detail();
        let slot = if detail > 1.0 { &mut self.terrain_detail } else { &mut self.terrain };
        if slot.as_ref().is_none_or(|t| t.fingerprint != hole.fingerprint()) {
            *slot = Some(terrain::Layer::build(hole, detail));
        }
    }

    fn terrain_layer(&self) -> &terrain::Layer {
        let slot = if self.rig.detail() > 1.0 { &self.terrain_detail } else { &self.terrain };
        slot.as_ref().expect("prepare_terrain before rendering")
    }

    pub fn render_world(&mut self, world: &World, ui: &Ui, out: &mut Canvas) {
        let hole = &world.hole;
        debug_assert_eq!(self.viewport(), (out.w, out.h));
        if !self.rig.is_snapped() {
            self.rig.snap(world);
        }
        self.rig.frame_landing(world, ui);
        let cam = self.fx.camera(self.rig.camera(), world.tick);
        self.prepare_terrain(hole);
        let layer = self.terrain_layer();
        layer.composite(out, &cam, world.tick);

        let art = Art::get();
        let ball = world.ball.pos;
        let ground_at = |p: V3| hole.on_ground(p.x, p.y);

        // Golfer: at the ball while aiming, otherwise where the shot was taken.
        let golfer_at = if world.phase == Phase::Aiming { ball } else { world.last_rest };
        let a = math::rad(ui.aim_deg);
        let facing_right = math::cos(a) >= 0.0;
        let pose = match world.phase {
            Phase::Holed => "golfer_cheer",
            _ if ui.meter.is_some() || ui.windup => "golfer_back",
            Phase::Moving if world.shot_ticks < 45 => "golfer_follow",
            _ => "golfer_address",
        };
        let gp = snap(cam.project(golfer_at));
        let golfer_screen = (gp.0 + if facing_right { -5.0 } else { 5.0 }, gp.1 - 1.0);

        // Ground decals.
        if matches!(world.phase, Phase::Aiming | Phase::Moving)
            && !world.ball.airborne
            && world.surface() == Surface::Green
        {
            self.draw_green_read(out, &cam, world);
        }
        out.ellipse((golfer_screen.0 + 1.0, golfer_screen.1 + 0.5), 5.0, 2.5, SHADOW, 0.35);
        if world.phase != Phase::Holed {
            let h = (ball.z - hole.ground(ball.x, ball.y)).max(0.0);
            let r = (2.6 - h * 0.4).max(1.4) * if cam.detail > 1.0 { 1.4 } else { 1.0 };
            out.ellipse(snap(cam.project(ground_at(ball))), r, r * 0.75, SHADOW, 0.45);
        }

        self.fx.draw_trail(out, &cam, BALL_LIFT, world.tick);
        // Nearby trees can pass below an airborne ball. Limit the depth
        // override to sprites that might overlap the ball on screen.
        let ball_screen = snap(cam.project(ball + V3::new(0.0, 0.0, BALL_LIFT)));
        // Depth-sorted sprites (back to front by world y: further up the screen is further away).
        let mut items: Vec<(f32, Item)> = layer
            .decor
            .iter()
            .map(|d| {
                let screen = snap(cam.project(d.pos));
                let mut depth = d.pos.y;
                if world.phase != Phase::Holed && d.tree_top.is_some_and(|top| ball.z > top)
                    && (ball_screen.0 - screen.0).abs() < 17.0
                    && (-4.0..37.0).contains(&(screen.1 - ball_screen.1))
                {
                    depth = depth.min(ball.y - 0.001);
                }
                (depth, Item::Sprite(d.sprite.as_str(), screen, d.flip))
            })
            .collect();
        let wind_right = world.wind.x >= 0.0;
        items.push((hole.cup.y, Item::Flag(snap(cam.project(hole.cup)), wind_right, world.tick)));
        items.push((golfer_at.y - 0.02, Item::Sprite(pose, golfer_screen, !facing_right)));
        if world.phase != Phase::Holed && world.phase != Phase::Relief {
            let on_tee = world.strokes == 0 && world.phase == Phase::Aiming;
            if on_tee {
                items.push((ball.y - 0.01, Item::Sprite("peg", snap(cam.project(ball)), false)));
            }
            let lift = if on_tee { BALL_LIFT + 1.0 / Z_PX } else { BALL_LIFT };
            let height = (ball.z - hole.ground(ball.x, ball.y)).max(0.0);
            items.push((ball.y, Item::Ball(snap(cam.project(ball + V3::new(0.0, 0.0, lift))), height)));
        } else if world.phase == Phase::Holed && let Some(lift) = self.fx.cup_hop(world.tick) {
            items.push((ball.y, Item::Ball(snap(cam.project(ball + V3::new(0.0, 0.0, lift))), lift)));
        }
        items.sort_by(|a, b| a.0.total_cmp(&b.0));
        for (_, item) in &items {
            match *item {
                Item::Sprite(name, (x, y), flip) => out.blit(art.sprite(name), x as i32, y as i32, flip),
                Item::Ball((x, y), height) => {
                    // The close-up green draws the ball one size up.
                    let size = (height > 2.2) as usize + (height > 0.9) as usize + (cam.detail > 1.0) as usize;
                    let name = ["ball", "ball_m", "ball_l", "ball_l"][size];
                    out.blit(art.sprite(name), x as i32, y as i32, false)
                }
                Item::Flag((x, y), right, tick) => {
                    let (x, y) = (x as i32, y as i32);
                    let top = y - 26;
                    let lean = self.fx.cup_age(tick).map_or(0.0, |age| {
                        2.5 * math::sin(age as f32 * 0.55) * (1.0 - age as f32 / 20.0).max(0.0)
                    });
                    let tip = x + lean.round() as i32;
                    out.line((tip as f32 + 1.0, top as f32 + 1.0), (x as f32 + 1.0, y as f32 - 1.0), palette::CREAM_DARK);
                    out.line((tip as f32, top as f32), (x as f32, y as f32 - 1.0), WHITE);
                    let frame = if (tick / 20) % 2 == 0 { "flag_a" } else { "flag_b" };
                    out.blit(art.sprite(frame), if right { tip + 1 } else { tip }, top, !right);
                    out.set(tip, top - 1, INK);
                }
            }
        }

        self.draw_preview(out, &cam, ui, world);
        self.fx.draw(out, &cam, world.tick);
        if let Some(options) = world.relief_options(ui.relief_distance) {
            draw_relief(out, &cam, world, options, self.rig.relief_panel_top());
        }
    }

    pub fn ui_canvas(&self) -> &Canvas {
        &self.overlay
    }

    /// Rasterize the overlay only when its visible state or dimensions change.
    /// Returns true if the host needs to upload new UI pixels.
    fn update_overlay(&mut self, layer: display::Layer, state: Overlay<'_>) -> bool {
        let resized = (self.overlay.w, self.overlay.h) != (layer.w, layer.h);
        if !resized && self.overlay_state.as_ref() == Some(&state) {
            return false;
        }
        let clear = Rgba(0, 0, 0, 0);
        if resized {
            self.overlay = Canvas::new(layer.w, layer.h, clear);
        } else {
            self.overlay.clear(clear);
        }
        state.draw(&mut self.overlay);
        self.overlay_state = Some(state.into_owned());
        true
    }

    pub fn render_ui(&mut self, world: &World, ui: &Ui, layer: display::Layer) -> bool {
        let state = if ui.hud { Overlay::Hud(hud::State::new(world, ui)) } else { Overlay::Hidden };
        self.update_overlay(layer, state)
    }

    pub fn render_round(
        &mut self,
        world: &World,
        ui: round::Ui<'_>,
        out: &mut Canvas,
        layer: display::Layer,
    ) -> bool {
        let mut course = Ui::idle(world);
        course.help = false;
        self.render_world(world, &course, out);
        let holed = if ui.screen == round::Screen::Holed {
            course.toast = Some(golf_sim::score_name(world.strokes, world.hole.par));
            Some(hud::State::new(world, &course))
        } else {
            None
        };
        self.update_overlay(layer, Overlay::Round { ui, intro: round::Intro::new(world), holed })
    }

    pub fn render_stamps(
        &mut self,
        world: &World,
        book: &golf_sim::stamps::StampBook,
        out: &mut Canvas,
        layer: display::Layer,
    ) -> bool {
        self.render_world(world, &Ui::idle(world), out);
        self.update_overlay(layer, Overlay::Stamps(book.clone()))
    }

    pub fn render_run(
        &mut self,
        run: &golf_sim::run::Run,
        screen: run::Screen,
        touch: bool,
        daily_end: Option<run::DailyEnd>,
        goal_toast: bool,
        effects: fx::RunFrame,
        out: &mut Canvas,
        layer: display::Layer,
    ) -> bool {
        // Hold the departing map's course layer until the iris covers it.
        if effects.walk.is_none_or(|age| age >= fx::WALK_MAP_TICKS) {
            self.render_world(run.world(), &Ui::idle(run.world()), out);
        }
        let menu = run::Menu::new(run, screen, touch, daily_end, goal_toast, effects);
        self.update_overlay(layer, Overlay::RunMenu(menu))
    }

    pub fn render_run_play(
        &mut self,
        run: &golf_sim::run::Run,
        ui: &Ui,
        effects: fx::RunFrame,
        out: &mut Canvas,
        layer: display::Layer,
    ) -> bool {
        self.render_world(run.world(), ui, out);
        let goal_toast = ui.toast.as_deref() == Some(run::GOAL_TOAST);
        let state = if ui.hud {
            Overlay::RunHud {
                hud: hud::State::new(run.world(), ui)
                    .with_modifier(run.modifier())
                    .with_toast(if goal_toast { None } else { ui.toast.as_deref() }),
                status: run::Status::new(run, goal_toast, effects),
            }
        } else {
            Overlay::Hidden
        };
        self.update_overlay(layer, state)
    }

    fn draw_green_read(&self, out: &mut Canvas, cam: &Camera, world: &World) {
        let hole = &world.hole;
        // The close-up green has room for twice the markers, drawn as streaks.
        let close = cam.detail > 1.0;
        for j in 0..hole.h {
            for i in 0..hole.w {
                if hole.surface(i, j) != Surface::Green {
                    continue;
                }
                let marks: &[(f32, f32, usize)] = if close { &CLOSE_MARKS } else { &CLOSE_MARKS[..2] };
                for &(ox, oy, offset) in marks {
                    let (x, y) = (i as f32 + ox, j as f32 + oy);
                    let (_, gx, gy) = hole.ground_grad(x, y);
                    let grade = math::sqrt(gx * gx + gy * gy);
                    if grade < 0.025 {
                        continue;
                    }
                    let t = ((world.tick + (i * 11 + j * 17 + offset) as u64) % 52) as f32 / 52.0;
                    let downhill = V3::new(-gx, -gy, 0.0) * (1.0 / grade);
                    let speed = (grade * 2.8).clamp(0.22, 0.52);
                    let head = V3::new(x, y, 0.0) + downhill * ((t - 0.5) * speed);
                    let mid = head - downhill * 0.09;
                    let tail = head - downhill * 0.17;
                    if hole.surface_at(head.x, head.y) != Surface::Green
                        || hole.surface_at(mid.x, mid.y) != Surface::Green
                        || hole.surface_at(tail.x, tail.y) != Surface::Green
                    {
                        continue;
                    }
                    let alpha = 0.72 + math::sin(t * std::f32::consts::PI) * 0.24;
                    let project = |p: V3| snap(cam.project(hole.on_ground(p.x, p.y)));
                    if close {
                        // A streak fading uphill, so the fall line reads at a glance.
                        let tail = head - downhill * 0.3;
                        if hole.surface_at(tail.x, tail.y) != Surface::Green {
                            continue;
                        }
                        let (tx, ty) = cam.project(hole.on_ground(tail.x, tail.y));
                        let (hx, hy) = project(head);
                        let steps = (hx - tx).abs().max((hy - ty).abs()).round().max(1.0) as i32;
                        for s in 0..steps {
                            let f = s as f32 / steps as f32;
                            let (x, y) = ((tx + (hx - tx) * f).round(), (ty + (hy - ty) * f).round());
                            out.blend(x as i32, y as i32 + 1, palette::PUTTING[0], alpha * 0.3 * f);
                            out.blend(x as i32, y as i32, palette::PUTTING[4], alpha * (0.2 + 0.7 * f));
                        }
                        let size = if grade >= 0.075 { 2 } else { 1 };
                        out.rect_blend(hx as i32, hy as i32 + size, 2, 1, palette::PUTTING[0], alpha * 0.4);
                        out.rect_blend(hx as i32, hy as i32, 2, size, palette::PUTTING[4], alpha);
                        continue;
                    }
                    let (tx, ty) = project(tail);
                    let (mx, my) = project(mid);
                    let (hx, hy) = project(head);
                    out.blend(tx as i32, ty as i32, palette::PUTTING[0], alpha * 0.75);
                    out.blend(mx as i32, my as i32, palette::PUTTING[0], alpha * 0.55);
                    out.rect_blend(hx as i32, hy as i32, 2, if grade >= 0.075 { 2 } else { 1 }, palette::PUTTING[4], alpha);
                }
            }
        }
    }

    fn draw_preview(&self, out: &mut Canvas, cam: &Camera, ui: &Ui, world: &World) {
        if world.phase != Phase::Aiming {
            return;
        }
        if let Some(dispersion) = &ui.dispersion {
            draw_dispersion(out, cam, dispersion);
        }
        let putt = ui.putter;
        let mark = |out: &mut Canvas, p: V3| {
            let (x, y) = snap(cam.project(p + V3::new(0.0, 0.0, BALL_LIFT)));
            let (x, y) = (x as i32, y as i32);
            let (width, height) = if putt { (3, 2) } else { (2, 1) };
            out.rect_blend(x, y + height, width, 1, INK, if putt { 0.55 } else { 0.4 });
            out.rect(x, y, width, height, WHITE);
        };
        if world.shot_item() == Some(golf_sim::content::ItemEffect::LaserLine) {
            // Sample in screen space so the slow end of the roll stays legible.
            let mut last = ui.preview.first().map(|p| cam.project(p.pos));
            for dot in ui.preview.iter().skip(1) {
                let p = cam.project(dot.pos);
                if last.is_none_or(|(x, y)| (p.0 - x).hypot(p.1 - y) >= 6.0) {
                    mark(out, dot.pos);
                    last = Some(p);
                }
            }
            if let Some(end) = ui.preview.last() {
                mark(out, end.pos);
            }
        } else if putt {
            for dot in &ui.preview {
                mark(out, dot.pos);
            }
        } else if let Some(first) = ui.preview.first() {
            let start = first.pos;
            if ui.shot_type == golf_sim::ShotType::Punch {
                let mut last = start;
                let limit = ui.landing.map_or(f32::INFINITY, |p| p.dist_xy(start) - 0.23);
                for p in ui.preview.iter().skip(1).take_while(|p| p.pos.dist_xy(start) < limit) {
                    if p.pos.dist_xy(last) >= 0.32 {
                        mark(out, p.pos);
                        last = p.pos;
                    }
                }
            } else {
                // Stop the flight dots at first contact, before any bounces.
                let carry = ui.landing.map_or(f32::INFINITY, |p| p.dist_xy(start) - 0.2);
                let flight = ui.preview.iter().skip(3).take_while(|p| p.airborne && p.pos.dist_xy(start) < carry);
                for p in flight.step_by(3) {
                    mark(out, p.pos);
                }
            }
        }
        if let Some(land) = ui.landing {
            let (x, y) = snap(cam.project(land));
            let (left, top, right, bottom) = self.rig.landing_limits(ui.hud);
            let c = (x.clamp(left, right), y.clamp(top.ceil(), bottom.ceil().max(top.ceil())));
            if c == (x, y) {
                out.ellipse_ring(c, 5.0, 4.0, WHITE, 0.9);
                out.ellipse_ring((c.0, c.1 + 1.0), 5.0, 4.0, INK, 0.25);
            } else {
                // A long preview or a manual pan can put the target outside
                // the playable view. Point toward it instead of moving its ring.
                let (dx, dy) = (x - c.0, y - c.1);
                let length = dx.hypot(dy);
                let (dx, dy) = (dx / length, dy / length);
                let tip = (c.0 + dx * 4.0, c.1 + dy * 4.0);
                let base = (c.0 - dx * 2.0, c.1 - dy * 2.0);
                for side in [-3.0, 3.0] {
                    let from = (base.0 - dy * side, base.1 + dx * side);
                    out.line((from.0, from.1 + 1.0), (tip.0, tip.1 + 1.0), INK);
                    out.line(from, tip, WHITE);
                }
            }
            // Distance to the ring, on a tag beside it.
            let label = match ui.tree_contact {
                Some(golf_sim::trees::TreeHit::Trunk) => "TRUNK".into(),
                Some(golf_sim::trees::TreeHit::Canopy) => "CANOPY".into(),
                _ => format!("{}Y", yards(land.dist_xy(world.ball.pos))),
            };
            let (lx, ly) = (c.0 as i32 + 8, c.1 as i32 - 3);
            let lw = font::width(&label, 1);
            out.rect_blend(lx - 2, ly - 2, lw + 4, 9, INK, 0.55);
            font::draw(out, lx, ly, &label, WHITE, 1);
        }
    }
}

/// Grain marker positions within a green tile, with animation phase offsets.
const CLOSE_MARKS: [(f32, f32, usize); 4] = [(0.28, 0.27, 0), (0.74, 0.70, 19), (0.76, 0.24, 7), (0.24, 0.76, 33)];

/// A regular putt previews part of its roll; Laser Line keeps the full sim path.
pub fn preview_path(world: &World, putter: bool, path: Vec<PathPoint>) -> Vec<PathPoint> {
    if putter && world.shot_item() != Some(golf_sim::content::ItemEffect::LaserLine) {
        putt_preview(&path)
    } else {
        path
    }
}

/// Keep only the dots in the first 40% of the simulated roll, spaced by distance.
pub fn putt_preview(path: &[PathPoint]) -> Vec<PathPoint> {
    let distance = |pair: &[PathPoint]| pair[0].pos.dist_xy(pair[1].pos);
    let limit = path.windows(2).map(distance).sum::<f32>() * 0.4;
    let mut dots = Vec::new();
    let mut travelled = 0.0;
    let mut next = 0.12_f32.min(limit);
    for pair in path.windows(2) {
        let len = distance(pair);
        let end = travelled + len;
        while len > 0.0 && next <= end && next <= limit {
            let start = pair[0].pos;
            let pos = start + (pair[1].pos - start) * ((next - travelled) / len);
            dots.push(PathPoint { pos, airborne: false });
            next += 0.18;
        }
        if end >= limit {
            break;
        }
        travelled = end;
    }
    dots
}

const RELIEF_MARKER_OFFSETS: [(i32, i32); 3] = [(-12, 7), (12, 7), (0, -14)];

fn relief_badge_position((x, y): P, i: usize, w: usize, h: usize, panel_top: f32) -> (i32, i32) {
    let (dx, dy) = RELIEF_MARKER_OFFSETS[i];
    let safe_bottom = (panel_top - 12.0).clamp(18.0, (h as f32 - 10.0).max(18.0));
    (
        (x as i32 + dx).clamp(10, (w as i32 - 10).max(10)),
        (y as i32 + dy).clamp(9, safe_bottom as i32),
    )
}

fn draw_relief(
    out: &mut Canvas,
    cam: &Camera,
    world: &World,
    options: golf_sim::ReliefOptions,
    panel_top: f32,
) {
    let reference = snap(cam.project(options.reference));
    out.ellipse(reference, 3.5, 3.5, INK, 1.0);
    out.ellipse(reference, 2.0, 2.0, WHITE, 1.0);
    if options.line.is_some() && let Some(end) = world.relief_line_end() {
        let delta = end - options.reference;
        let count = (delta.len_xy() * 6.0).ceil() as usize;
        for i in 1..count {
            let p = options.reference + delta * (i as f32 / count as f32);
            let p = snap(cam.project(world.hole.on_ground(p.x, p.y)));
            out.ellipse(p, 1.0, 1.0, INK, 1.0);
            out.set(p.0 as i32, p.1 as i32, palette::YELLOW);
        }
    }
    let markers = [options.beside, options.line, Some(options.replay)];
    for (i, spot) in markers.into_iter().enumerate() {
        let Some(spot) = spot else { continue };
        let (x, y) = snap(cam.project(spot));
        let color = hud::RELIEF_COLORS[i];
        let (bx, by) = relief_badge_position((x, y), i, out.w, out.h, panel_top);
        if x >= 4.0 && x <= out.w as f32 - 4.0 && y >= 4.0 && y <= panel_top - 4.0 {
            out.line((x, y), (bx as f32, by as f32), INK);
            out.ellipse((x, y), 4.0, 4.0, INK, 1.0);
            out.ellipse((x, y), 2.5, 2.5, color, 1.0);
        } else {
            // The previous lie can be too far away to fit alongside the bank.
            // Point toward any marker past an edge or behind the relief panel.
            let dx = x - bx as f32;
            let dy = y - by as f32;
            let len = dx.hypot(dy).max(1.0);
            let (dx, dy) = (dx / len, dy / len);
            let tip = (bx as f32 + dx * 10.0, by as f32 + dy * 10.0);
            for side in [-3.0, 3.0] {
                out.line(
                    (bx as f32 + dx * 5.0 - dy * side, by as f32 + dy * 5.0 + dx * side),
                    tip,
                    INK,
                );
            }
        }
        out.rect(bx - 5, by - 5, 11, 11, INK);
        out.rect(bx - 4, by - 4, 9, 9, color);
        font::draw(out, bx - 2, by - 2, &format!("{}", i + 1), INK, 1);
    }
}

fn draw_dispersion(out: &mut Canvas, cam: &Camera, dispersion: &Dispersion) {
    let Some((first, rest)) = dispersion.outline.split_first() else { return };
    let mut from = cam.project(*first);
    let mut next_dot = 0.0;
    for point in rest.iter().chain([first]) {
        let to = cam.project(*point);
        let (dx, dy) = (to.0 - from.0, to.1 - from.1);
        let length = math::sqrt(dx * dx + dy * dy);
        while next_dot < length {
            let t = next_dot / length;
            let x = (from.0 + dx * t).round() as i32;
            let y = (from.1 + dy * t).round() as i32;
            out.blend(x, y + 1, INK, 0.48);
            out.blend(x, y, palette::CREAM, 0.68);
            next_dot += 3.0;
        }
        next_dot -= length;
        from = to;
    }
}

/// Convenience for headless use: render at the scene's viewport size.
pub fn render(scene: &mut Scene, world: &World, ui: &Ui) -> Canvas {
    let (w, h) = scene.viewport();
    let mut c = Canvas::new(w, h, palette::SKY[0]);
    scene.render_world(world, ui, &mut c);
    if !ui.hud {
        return c;
    }
    let display = display::Display::native(w, h);
    scene.render_ui(world, ui, display.ui);
    display.composite(&c, scene.ui_canvas())
}

/// Every sprite on a labelled grid, for reviewing art.
pub fn art_sheet() -> Canvas {
    let art = Art::get();
    let names = art.names();
    let (cols, cell_w, cell_h) = (8, 58, 52);
    let rows = names.len().div_ceil(cols);
    let mut c = Canvas::new(cols * cell_w, rows * cell_h, palette::SKY[1]);
    for (k, name) in names.iter().enumerate() {
        let (cx, cy) = ((k % cols * cell_w) as i32, (k / cols * cell_h) as i32);
        let s = art.sprite(name);
        c.rect(cx + 2, cy + 2, cell_w as i32 - 4, cell_h as i32 - 4, palette::GRASS[3]);
        c.blit(s, cx + cell_w as i32 / 2 - s.w as i32 / 2 + s.ax, cy + 38 - s.h as i32 + s.ay + 1, false);
        font::draw(&mut c, cx + 4, cy + cell_h as i32 - 10, &name.replace('_', " "), INK, 1);
    }
    c
}
