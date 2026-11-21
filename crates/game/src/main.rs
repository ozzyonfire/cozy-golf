//! The playable game. macroquad is only the host here: window, input, and a
//! texture to show the software-rendered frame. All rules live in golf-sim and
//! all drawing in golf-view, so what the driver screenshots is what you see.

use golf_sim::{Club, DT, Event, Hole, Phase, Swing, World, parse_clubs, score_name};
use golf_view::{self as view, Scene, Ui, raster::Canvas};
use macroquad::prelude::*;

mod embedded {
    include!(concat!(env!("OUT_DIR"), "/content.rs"));
}

const SEED: u64 = 1;
const CHARGE_PER_SEC: f32 = 0.9;
const AIM_DEG_PER_SEC: f32 = 70.0;
const MAX_STEPS_PER_FRAME: u32 = 5;
const TOAST_SECS: f32 = 2.5;

fn window_conf() -> Conf {
    Conf { window_title: "Cozy Golf".into(), window_width: 960, window_height: 540, window_resizable: true, ..Default::default() }
}

struct Content {
    holes: Vec<(String, Hole)>,
    clubs: Vec<Club>,
}

fn parse_content(holes: &[(String, String)], clubs: &str) -> Result<Content, String> {
    let join = |d: Vec<golf_sim::Diagnostic>| d.iter().map(|d| d.to_string()).collect::<Vec<_>>().join("\n");
    let clubs = parse_clubs("clubs.json", clubs).map_err(join)?;
    let holes = holes
        .iter()
        .map(|(name, src)| Hole::parse(name, src).map(|h| (name.clone(), h)).map_err(join))
        .collect::<Result<Vec<_>, _>>()?;
    if holes.is_empty() {
        return Err("no holes in content/holes".into());
    }
    Ok(Content { holes, clubs })
}

fn embedded_content() -> Result<Content, String> {
    let holes: Vec<_> = embedded::HOLES.iter().map(|(n, s)| (n.to_string(), s.to_string())).collect();
    parse_content(&holes, embedded::CLUBS)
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
        super::parse_content(&holes, &clubs)
    }

    /// Write the round as a replay the driver can run: `cargo drive run --replay <file>`.
    pub fn save_replay(hole_file: &str, seed: u64, shots: &[golf_sim::Swing]) {
        let stem = hole_file.trim_end_matches(".json");
        let path = root().join("replays").join(format!("{stem}.json"));
        let json = serde_json::json!({ "hole": format!("content/holes/{hole_file}"), "seed": seed, "shots": shots });
        let _ = std::fs::create_dir_all(path.parent().unwrap());
        if let Err(e) = std::fs::write(&path, serde_json::to_string_pretty(&json).unwrap()) {
            eprintln!("replay not saved: {e}");
        }
    }
}

struct Game {
    content: Content,
    hole_idx: usize,
    world: World,
    scene: Scene,
    club_idx: usize,
    aim_deg: f32,
    power: f32,
    charging: bool,
    pending: Option<Swing>,
    shots: Vec<Swing>,
    acc: f32,
    toast: Option<(String, f32)>,
    canvas: Canvas,
    texture: Texture2D,
}

impl Game {
    fn new(content: Content) -> Game {
        let canvas = Canvas::new(view::W, view::H, view::palette::SKY[0]);
        let texture = Texture2D::from_rgba8(view::W as u16, view::H as u16, &canvas.px);
        texture.set_filter(FilterMode::Nearest);
        let world = World::new(content.holes[0].1.clone(), content.clubs.clone(), SEED);
        let mut g = Game {
            scene: Scene::new(),
            content,
            hole_idx: 0,
            world,
            club_idx: 0,
            aim_deg: 0.0,
            power: 0.7,
            charging: false,
            pending: None,
            shots: Vec::new(),
            acc: 0.0,
            toast: None,
            canvas,
            texture,
        };
        g.load_hole(0);
        g
    }

    fn load_hole(&mut self, idx: usize) {
        self.hole_idx = idx % self.content.holes.len();
        let hole = self.content.holes[self.hole_idx].1.clone();
        self.world = World::new(hole, self.content.clubs.clone(), SEED);
        self.scene.reset();
        self.toast = None;
        self.aim_deg = self.world.aim_to_cup_deg();
        self.club_idx = 0;
        self.charging = false;
        self.pending = None;
        self.shots.clear();
        self.acc = 0.0;
    }

    fn club(&self) -> &Club {
        &self.content.clubs[self.club_idx]
    }

    fn toast(&mut self, msg: impl Into<String>) {
        self.toast = Some((msg.into(), TOAST_SECS));
    }

    fn update(&mut self) {
        let dt = get_frame_time().min(0.1);
        let n_clubs = self.content.clubs.len();

        if self.world.phase == Phase::Aiming {
            if is_key_down(KeyCode::Left) || is_key_down(KeyCode::A) {
                self.aim_deg -= AIM_DEG_PER_SEC * dt * if is_key_down(KeyCode::LeftShift) { 0.2 } else { 1.0 };
            }
            if is_key_down(KeyCode::Right) || is_key_down(KeyCode::D) {
                self.aim_deg += AIM_DEG_PER_SEC * dt * if is_key_down(KeyCode::LeftShift) { 0.2 } else { 1.0 };
            }
            if is_key_pressed(KeyCode::Up) || is_key_pressed(KeyCode::W) {
                self.club_idx = (self.club_idx + n_clubs - 1) % n_clubs;
            }
            if is_key_pressed(KeyCode::Down) || is_key_pressed(KeyCode::S) {
                self.club_idx = (self.club_idx + 1) % n_clubs;
            }
            if is_key_pressed(KeyCode::Space) {
                self.charging = true;
                self.power = 0.0;
            }
            if self.charging {
                if is_key_down(KeyCode::Space) {
                    self.power = (self.power + CHARGE_PER_SEC * dt).min(1.0);
                }
                if is_key_released(KeyCode::Space) {
                    self.charging = false;
                    self.pending = Some(Swing { club: self.club().id.clone(), aim_deg: self.aim_deg, power: self.power });
                }
                if is_key_pressed(KeyCode::Escape) {
                    self.charging = false;
                }
            }
        }

        if is_key_pressed(KeyCode::R) {
            self.load_hole(self.hole_idx);
        }
        if is_key_pressed(KeyCode::Tab) || (self.world.phase == Phase::Holed && is_key_pressed(KeyCode::Enter)) {
            self.load_hole(self.hole_idx + 1);
        }
        #[cfg(not(target_arch = "wasm32"))]
        if is_key_pressed(KeyCode::F5) {
            match disk::load() {
                Ok(c) => {
                    self.content = c;
                    self.club_idx = self.club_idx.min(self.content.clubs.len() - 1);
                    self.load_hole(self.hole_idx);
                    self.toast("Content reloaded");
                }
                Err(e) => {
                    eprintln!("{e}");
                    self.toast("Reload failed: see terminal");
                }
            }
        }

        // Fixed-timestep sim.
        self.acc += dt;
        let mut steps = 0;
        while self.acc >= DT && steps < MAX_STEPS_PER_FRAME {
            let input = self.pending.take();
            let events = self.world.step(input.as_ref());
            self.scene.on_step(&self.world, &events);
            for e in events {
                self.on_event(e, input.as_ref());
            }
            self.acc -= DT;
            steps += 1;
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

    fn on_event(&mut self, e: Event, input: Option<&Swing>) {
        match e {
            Event::Swing { .. } => self.shots.extend(input.cloned()),
            Event::Rejected { reason } => self.toast(reason),
            Event::Penalty { surface, .. } => {
                self.toast(match surface {
                    golf_sim::Surface::Water => "Splash! +1 stroke",
                    _ => "Into the trees! +1 stroke",
                });
                self.aim_deg = self.world.aim_to_cup_deg();
            }
            Event::Rest { surface, .. } => {
                self.aim_deg = self.world.aim_to_cup_deg();
                if surface == golf_sim::Surface::Green
                    && let Some(i) = self.content.clubs.iter().position(|c| c.launch_deg == 0.0)
                {
                    self.club_idx = i;
                }
            }
            Event::Holed { strokes, par } => {
                self.toast = Some((score_name(strokes, par), f32::INFINITY));
                #[cfg(not(target_arch = "wasm32"))]
                disk::save_replay(&self.content.holes[self.hole_idx].0, self.world.seed, &self.shots);
            }
            Event::Bounce { .. } => {}
        }
    }

    fn ui(&self) -> Ui {
        let preview = if self.world.phase == Phase::Aiming {
            let swing = Swing { club: self.club().id.clone(), aim_deg: self.aim_deg, power: self.power.max(0.15) };
            self.world.simulate(&swing).path
        } else {
            Vec::new()
        };
        Ui {
            hud: true,
            help: self.world.strokes == 0,
            hole_no: self.hole_idx + 1,
            club: self.club().name.clone(),
            aim_deg: self.aim_deg,
            power: self.power,
            charging: self.charging,
            preview,
            toast: self.toast.as_ref().map(|(m, _)| m.clone()),
        }
    }

    fn draw(&mut self) {
        let ui = self.ui();
        self.scene.render(&self.world, &ui, &mut self.canvas);
        self.texture.update_from_bytes(view::W as u32, view::H as u32, &self.canvas.px);

        clear_background(Color::from_rgba(40, 52, 50, 255));
        let (sw, sh) = (screen_width(), screen_height());
        let (vw, vh) = (view::W as f32, view::H as f32);
        let fit = (sw / vw).min(sh / vh);
        let scale = if fit >= 1.0 { fit.floor() } else { fit };
        let (dw, dh) = (vw * scale, vh * scale);
        let (ox, oy) = (((sw - dw) / 2.0).floor(), ((sh - dh) / 2.0).floor());
        draw_texture_ex(&self.texture, ox, oy, WHITE, DrawTextureParams { dest_size: Some(vec2(dw, dh)), ..Default::default() });
    }
}

#[macroquad::main(window_conf)]
async fn main() {
    let content = match embedded_content() {
        Ok(c) => c,
        Err(e) => panic!("content failed validation:\n{e}"),
    };
    let mut game = Game::new(content);
    loop {
        game.update();
        game.draw();
        next_frame().await;
    }
}
