//! golf-view: turns a `World` (+ UI state) into pixels, entirely in software at
//! the native pixel-art resolution. The game and the headless driver share this
//! path, so a driver screenshot is exactly what the player sees.
//!
//! Frame = cached terrain layer (animated water + cloud shadows)
//!       → ground decals (ball/golfer shadows, landing marker)
//!       → depth-sorted sprites (props, flag, golfer, ball)
//!       → effects, aim preview → HUD.

pub mod art;
pub mod font;
pub mod fx;
pub mod hud;
pub mod palette;
pub mod raster;
mod terrain;

use art::Art;
use golf_sim::{Event, Hole, PathPoint, Phase, V3, World, math};
use palette::{INK, SHADOW, WHITE};
pub use raster::Canvas;

/// Native resolution. The game scales it up by an integer factor.
pub const W: usize = 480;
pub const H: usize = 270;
pub const TILE_W: f32 = 24.0;
pub const TILE_H: f32 = 12.0;
/// Screen pixels per world unit of height.
pub const Z_PX: f32 = 20.0;
/// The ball sprite's centre sits this far (world units) above its position.
const BALL_LIFT: f32 = 2.0 / Z_PX;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rgba(pub u8, pub u8, pub u8, pub u8);

pub type P = (f32, f32);

/// Snap to a pixel centre so small sprites don't shimmer.
pub fn snap(p: P) -> P {
    (p.0.floor() + 0.5, p.1.floor() + 0.5)
}

/// Screen position of the world origin.
#[derive(Clone, Copy, Debug)]
pub struct Camera {
    pub ox: f32,
    pub oy: f32,
}

impl Camera {
    /// Frame the whole hole as a diorama in the middle of the screen.
    pub fn centered_on(hole: &Hole) -> Camera {
        let (w, h) = (hole.w as f32, hole.h as f32);
        let (min_x, max_x) = (-h * TILE_W / 2.0, w * TILE_W / 2.0);
        let min_y = -hole.corner(0, 0) * Z_PX - 30.0;
        let max_y = (w + h) * TILE_H / 2.0 + 0.6 * Z_PX + 4.0;
        Camera {
            ox: (W as f32 / 2.0 - (min_x + max_x) / 2.0).round(),
            oy: (H as f32 / 2.0 - (min_y + max_y) / 2.0).round(),
        }
    }

    pub fn project(&self, p: V3) -> P {
        ((p.x - p.y) * TILE_W / 2.0 + self.ox, (p.x + p.y) * TILE_H / 2.0 - p.z * Z_PX + self.oy)
    }
}

/// Presentation state owned by the game (not the sim).
#[derive(Clone, Debug)]
pub struct Ui {
    pub hud: bool,
    pub help: bool,
    pub hole_no: usize,
    pub club: String,
    pub aim_deg: f32,
    pub power: f32,
    pub charging: bool,
    /// Simulated preview of the current shot (from `World::simulate`).
    pub preview: Vec<PathPoint>,
    pub toast: Option<String>,
}

impl Ui {
    /// A sensible UI for headless renders: aiming at the cup with the first club.
    pub fn idle(world: &World) -> Ui {
        Ui {
            hud: true,
            help: true,
            hole_no: 1,
            club: world.clubs.first().map(|c| c.name.clone()).unwrap_or_default(),
            aim_deg: world.aim_to_cup_deg(),
            power: 0.0,
            charging: false,
            preview: Vec::new(),
            toast: None,
        }
    }
}

#[derive(Default)]
pub struct Scene {
    pub fx: fx::Fx,
    terrain: Option<terrain::Layer>,
}

enum Item<'a> {
    Sprite(&'a str, P, bool),
    Ball(P),
    Flag(P, bool, u64),
}

impl Scene {
    pub fn new() -> Scene {
        Scene::default()
    }

    /// Call after every `World::step` with the events it returned.
    pub fn on_step(&mut self, world: &World, events: &[Event]) {
        self.fx.on_step(world, events);
    }

    /// Forget effects (e.g. when loading a new hole).
    pub fn reset(&mut self) {
        self.fx = fx::Fx::default();
    }

    pub fn render(&mut self, world: &World, ui: &Ui, out: &mut Canvas) {
        let hole = &world.hole;
        let cam = Camera::centered_on(hole);
        if self.terrain.as_ref().is_none_or(|t| t.fingerprint != hole.fingerprint()) {
            self.terrain = Some(terrain::Layer::build(hole, &cam));
        }
        let layer = self.terrain.as_ref().unwrap();
        layer.composite(out, world.tick);

        let art = Art::get();
        let ball = world.ball.pos;
        let ground_at = |p: V3| hole.on_ground(p.x, p.y);

        // Golfer: at the ball while aiming, otherwise where the shot was taken.
        let golfer_at = if world.phase == Phase::Aiming { ball } else { world.last_rest };
        let a = math::rad(ui.aim_deg);
        let facing_right = math::cos(a) - math::sin(a) >= 0.0;
        let pose = match world.phase {
            Phase::Holed => "golfer_cheer",
            _ if ui.charging => "golfer_back",
            Phase::Moving if world.shot_ticks < 45 => "golfer_follow",
            _ => "golfer_address",
        };
        let gp = snap(cam.project(golfer_at));
        let golfer_screen = (gp.0 + if facing_right { -5.0 } else { 5.0 }, gp.1 - 1.0);

        // Ground decals.
        out.ellipse((golfer_screen.0, golfer_screen.1 + 0.5), 5.0, 2.0, SHADOW, 0.35);
        if world.phase != Phase::Holed {
            let h = (ball.z - hole.ground(ball.x, ball.y)).max(0.0);
            let r = (2.6 - h * 0.4).max(1.4);
            out.ellipse(snap(cam.project(ground_at(ball))), r, r * 0.5, SHADOW, 0.45);
        }

        // Depth-sorted sprites (back to front by world x + y).
        let mut items: Vec<(f32, Item)> = layer
            .decor
            .iter()
            .map(|d| (d.pos.x + d.pos.y, Item::Sprite(d.sprite.as_str(), snap(cam.project(d.pos)), d.flip)))
            .collect();
        let wind_right = world.wind.x - world.wind.y >= 0.0;
        items.push((hole.cup.x + hole.cup.y, Item::Flag(snap(cam.project(hole.cup)), wind_right, world.tick)));
        items.push((golfer_at.x + golfer_at.y - 0.05, Item::Sprite(pose, golfer_screen, !facing_right)));
        if world.phase != Phase::Holed {
            let on_tee = world.strokes == 0 && world.phase == Phase::Aiming;
            if on_tee {
                items.push((ball.x + ball.y - 0.01, Item::Sprite("peg", snap(cam.project(ball)), false)));
            }
            let lift = if on_tee { BALL_LIFT + 1.0 / Z_PX } else { BALL_LIFT };
            items.push((ball.x + ball.y, Item::Ball(snap(cam.project(ball + V3::new(0.0, 0.0, lift))))));
        }
        items.sort_by(|a, b| a.0.total_cmp(&b.0));
        for (_, item) in &items {
            match *item {
                Item::Sprite(name, (x, y), flip) => out.blit(art.sprite(name), x as i32, y as i32, flip),
                Item::Ball((x, y)) => out.blit(art.sprite("ball"), x as i32, y as i32, false),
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
        if !putt
            && let Some(land) = ui.preview.iter().skip(1).find(|p| !p.airborne)
        {
            let c = snap(cam.project(land.pos));
            out.ellipse_ring(c, 5.0, 2.5, WHITE, 0.9);
            out.ellipse_ring((c.0, c.1 + 1.0), 5.0, 2.5, INK, 0.25);
        }
    }
}

/// Convenience for headless use: render a world with a given UI to a new canvas.
pub fn render(scene: &mut Scene, world: &World, ui: &Ui) -> Canvas {
    let mut c = Canvas::new(W, H, palette::SKY[0]);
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
