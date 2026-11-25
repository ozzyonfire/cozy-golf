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
pub mod font;
pub mod fx;
pub mod hud;
pub mod palette;
pub mod raster;
pub mod round;
mod terrain;

use art::Art;
use golf_sim::meter::Meter;
use golf_sim::{Event, PathPoint, Phase, V3, World, math};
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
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
    pub help: bool,
    /// Show touch hints and controls wording.
    pub touch: bool,
    pub hole_no: usize,
    pub club: String,
    pub aim_deg: f32,
    /// Power whose pure strike reaches the target (the notch on the meter).
    pub target_power: f32,
    /// The swing meter while a swing is in progress.
    pub meter: Option<Meter>,
    /// Simulated preview of the intended (pure) shot at `target_power`.
    pub preview: Vec<PathPoint>,
    /// Where that shot first meets the ground (`ShotSim::contact`): the ring.
    pub landing: Option<V3>,
    pub toast: Option<String>,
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
            help: true,
            touch: false,
            hole_no: 1,
            club: world.clubs.first().map(|c| c.name.clone()).unwrap_or_default(),
            aim_deg: world.aim_to_cup_deg(),
            target_power: 0.0,
            meter: None,
            preview: Vec::new(),
            landing: None,
            toast: None,
        }
    }
}

#[derive(Default)]
pub struct Scene {
    pub fx: fx::Fx,
    pub rig: Rig,
    terrain: Option<terrain::Layer>,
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
        self.rig.set_viewport(w, h);
    }

    pub fn viewport(&self) -> (usize, usize) {
        self.rig.viewport()
    }

    /// Native screen pixel of a world point (current camera).
    pub fn world_to_screen(&self, p: V3) -> P {
        self.rig.camera().project(p)
    }

    /// Ground point under a native screen pixel.
    pub fn screen_to_ground(&self, world: &World, x: f32, y: f32) -> V3 {
        self.rig.camera().unproject(&world.hole, x, y)
    }

    pub fn render(&mut self, world: &World, ui: &Ui, out: &mut Canvas) {
        let hole = &world.hole;
        self.rig.set_viewport(out.w, out.h);
        if !self.rig.is_snapped() {
            self.rig.snap(world);
        }
        let cam = self.rig.camera();
        if self.terrain.as_ref().is_none_or(|t| t.fingerprint != hole.fingerprint()) {
            self.terrain = Some(terrain::Layer::build(hole));
        }
        let layer = self.terrain.as_ref().unwrap();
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
            _ if ui.meter.is_some() => "golfer_back",
            Phase::Moving if world.shot_ticks < 45 => "golfer_follow",
            _ => "golfer_address",
        };
        let gp = snap(cam.project(golfer_at));
        let golfer_screen = (gp.0 + if facing_right { -5.0 } else { 5.0 }, gp.1 - 1.0);

        // Ground decals.
        out.ellipse((golfer_screen.0 + 1.0, golfer_screen.1 + 0.5), 5.0, 2.5, SHADOW, 0.35);
        if world.phase != Phase::Holed {
            let h = (ball.z - hole.ground(ball.x, ball.y)).max(0.0);
            let r = (2.6 - h * 0.4).max(1.4);
            out.ellipse(snap(cam.project(ground_at(ball))), r, r * 0.75, SHADOW, 0.45);
        }

        // Depth-sorted sprites (back to front by world y: further up the screen is further away).
        let mut items: Vec<(f32, Item)> = layer
            .decor
            .iter()
            .map(|d| (d.pos.y, Item::Sprite(d.sprite.as_str(), snap(cam.project(d.pos)), d.flip)))
            .collect();
        let wind_right = world.wind.x >= 0.0;
        items.push((hole.cup.y, Item::Flag(snap(cam.project(hole.cup)), wind_right, world.tick)));
        items.push((golfer_at.y - 0.02, Item::Sprite(pose, golfer_screen, !facing_right)));
        if world.phase != Phase::Holed {
            let on_tee = world.strokes == 0 && world.phase == Phase::Aiming;
            if on_tee {
                items.push((ball.y - 0.01, Item::Sprite("peg", snap(cam.project(ball)), false)));
            }
            let lift = if on_tee { BALL_LIFT + 1.0 / Z_PX } else { BALL_LIFT };
            let height = (ball.z - hole.ground(ball.x, ball.y)).max(0.0);
            items.push((ball.y, Item::Ball(snap(cam.project(ball + V3::new(0.0, 0.0, lift))), height)));
        }
        items.sort_by(|a, b| a.0.total_cmp(&b.0));
        for (_, item) in &items {
            match *item {
                Item::Sprite(name, (x, y), flip) => out.blit(art.sprite(name), x as i32, y as i32, flip),
                Item::Ball((x, y), height) => {
                    let name = if height > 2.2 { "ball_l" } else if height > 0.9 { "ball_m" } else { "ball" };
                    out.blit(art.sprite(name), x as i32, y as i32, false)
                }
                Item::Flag((x, y), right, tick) => {
                    let (x, y) = (x as i32, y as i32);
                    let top = y - 26;
                    out.rect(x, top, 1, y - top, WHITE);
                    out.rect(x + 1, top + 1, 1, y - top - 1, palette::CREAM_DARK);
                    let frame = if (tick / 20) % 2 == 0 { "flag_a" } else { "flag_b" };
                    out.blit(art.sprite(frame), if right { x + 1 } else { x }, top, !right);
                    out.set(x, top - 1, INK);
                }
            }
        }

        self.draw_preview(out, &cam, ui, world);
        self.fx.draw(out, &cam, BALL_LIFT);
        if ui.hud {
            hud::draw(out, world, ui);
        }
    }

    pub fn render_round(&mut self, world: &World, ui: &round::Ui<'_>, out: &mut Canvas) {
        let mut course = Ui::idle(world);
        course.hud = ui.screen == round::Screen::Holed;
        course.help = false;
        if course.hud {
            course.toast = Some(golf_sim::score_name(world.strokes, world.hole.par));
        }
        self.render(world, &course, out);
        round::draw(out, world, ui);
    }

    fn draw_preview(&self, out: &mut Canvas, cam: &Camera, ui: &Ui, world: &World) {
        if world.phase != Phase::Aiming || ui.preview.len() < 2 {
            return;
        }
        let putt = !ui.preview.iter().any(|p| p.airborne);
        let pts: Vec<&PathPoint> = if putt {
            ui.preview.iter().take(50).collect()
        } else {
            ui.preview.iter().skip(1).take_while(|p| p.airborne).collect()
        };
        for (k, p) in pts.iter().enumerate() {
            if k % 3 == 2 {
                let (x, y) = snap(cam.project(p.pos + V3::new(0.0, 0.0, BALL_LIFT)));
                let (x, y) = (x as i32, y as i32);
                out.rect_blend(x, y + 1, 2, 1, INK, if putt { 0.7 } else { 0.4 });
                out.rect(x, y, 2, 1, WHITE);
            }
        }
        if let Some(land) = ui.landing {
            let c = snap(cam.project(land));
            out.ellipse_ring(c, 5.0, 4.0, WHITE, 0.9);
            out.ellipse_ring((c.0, c.1 + 1.0), 5.0, 4.0, INK, 0.25);
            // Carry in yards, on a tag beside the ring.
            let label = format!("{}Y", yards(land.dist_xy(world.ball.pos)));
            let (lx, ly) = (c.0 as i32 + 8, c.1 as i32 - 3);
            let lw = font::width(&label, 1);
            out.rect_blend(lx - 2, ly - 2, lw + 4, 9, INK, 0.55);
            font::draw(out, lx, ly, &label, WHITE, 1);
        }
    }
}

/// Convenience for headless use: render at the scene's viewport size.
pub fn render(scene: &mut Scene, world: &World, ui: &Ui) -> Canvas {
    let (w, h) = scene.viewport();
    let mut c = Canvas::new(w, h, palette::SKY[0]);
    scene.render(world, ui, &mut c);
    c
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
