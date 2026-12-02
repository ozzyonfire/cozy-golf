//! The playable game. macroquad is only the host here: window, input
//! mapping, textures, sound and files. Game logic lives in golf-app, rules in
//! golf-sim and drawing in golf-view, so the driver runs what you play.

use golf_app::{App, Content, DailyDate, Input, Key, MOUSE, Request};
use golf_view::display::Layer;
use golf_view::raster::Canvas;
use macroquad::prelude::*;

mod audio;
mod records;

mod embedded {
    include!(concat!(env!("OUT_DIR"), "/content.rs"));
}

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

fn embedded_content() -> Result<Content, String> {
    let holes: Vec<_> = embedded::HOLES.iter().map(|(n, s)| (n.to_string(), s.to_string())).collect();
    Content::parse(&holes, embedded::CLUBS, include_str!("../../../content/run.json"))
}

#[cfg(not(target_arch = "wasm32"))]
mod disk {
    use std::path::PathBuf;

    pub fn root() -> PathBuf {
        PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."))
    }

    /// F5: re-read content from disk without restarting (native only).
    pub fn load() -> Result<golf_app::Content, String> {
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
        let read = |name: &str| std::fs::read_to_string(root().join(name)).map_err(|e| e.to_string());
        golf_app::Content::parse(&holes, &read("content/clubs.json")?, &read("content/run.json")?)
    }

    /// Write a replay atomically into `replays/`.
    pub fn save_replay(name: &str, replay: &impl serde::Serialize) -> std::io::Result<()> {
        let dir = root().join("replays");
        std::fs::create_dir_all(&dir)?;
        let temp = dir.join(format!(".{name}-{}.tmp", std::process::id()));
        std::fs::write(&temp, serde_json::to_vec_pretty(replay)?)?;
        std::fs::rename(temp, dir.join(format!("{name}.json")))
    }

    pub fn last_state_number() -> u64 {
        std::fs::read_dir(root().join("out")).into_iter().flatten()
            .filter_map(Result::ok)
            .filter_map(|entry| {
                let name = entry.file_name();
                name.to_str()?.strip_prefix("state-")?.strip_suffix(".json")?.parse().ok()
            })
            .max().unwrap_or(0)
    }

    pub fn save_state(path: &str, state: &golf_app::State) -> std::io::Result<()> {
        let data = serde_json::to_vec_pretty(state)?;
        let path = root().join(path);
        std::fs::create_dir_all(root().join("out"))?;
        let mut file = std::fs::OpenOptions::new().write(true).create_new(true).open(path)?;
        std::io::Write::write_all(&mut file, &data)
    }
}

/// macroquad keys and the app keys they press.
const KEYS: &[(KeyCode, Key)] = &[
    (KeyCode::Left, Key::Left), (KeyCode::Right, Key::Right), (KeyCode::Up, Key::Up),
    (KeyCode::Down, Key::Down), (KeyCode::A, Key::A), (KeyCode::B, Key::B), (KeyCode::C, Key::C),
    (KeyCode::D, Key::D), (KeyCode::E, Key::E), (KeyCode::F, Key::F), (KeyCode::G, Key::G),
    (KeyCode::J, Key::J), (KeyCode::K, Key::K), (KeyCode::M, Key::M), (KeyCode::Q, Key::Q),
    (KeyCode::R, Key::R), (KeyCode::S, Key::S), (KeyCode::T, Key::T), (KeyCode::U, Key::U),
    (KeyCode::W, Key::W), (KeyCode::X, Key::X), (KeyCode::Space, Key::Space),
    (KeyCode::Enter, Key::Enter), (KeyCode::Escape, Key::Escape), (KeyCode::LeftShift, Key::Shift),
    (KeyCode::Equal, Key::Plus), (KeyCode::KpAdd, Key::Plus), (KeyCode::Minus, Key::Minus),
    (KeyCode::KpSubtract, Key::Minus), (KeyCode::Key1, Key::Digit1), (KeyCode::Key2, Key::Digit2),
    (KeyCode::Key3, Key::Digit3), (KeyCode::F6, Key::F6),
];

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

/// Upload a canvas into a texture, recreating it when the size changes.
fn upload(texture: &mut Option<Texture2D>, canvas: &Canvas) -> bool {
    match texture {
        Some(tex) if tex.width() as usize == canvas.w && tex.height() as usize == canvas.h => {
            tex.update_from_bytes(canvas.w as u32, canvas.h as u32, &canvas.px);
            false
        }
        _ => {
            *texture = Some(layer_texture(canvas));
            true
        }
    }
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

/// Convert whole days since the Unix epoch to a Gregorian UTC date.
fn utc_date(days: u64) -> Option<DailyDate> {
    // Any 400 consecutive years have 146,097 days.
    let mut year = u16::try_from(1970 + 400 * (days / 146_097)).ok()?;
    let mut day = days % 146_097;
    loop {
        let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
        let year_days = 365 + u64::from(leap);
        if day < year_days {
            for (month, days) in [31, 28 + u64::from(leap), 31, 30, 31, 30, 31, 31, 30, 31, 30, 31]
                .into_iter().enumerate()
            {
                if day < days {
                    return DailyDate::new(year, month as u8 + 1, day as u8 + 1);
                }
                day -= days;
            }
        }
        day -= year_days;
        year = year.checked_add(1)?;
    }
}

struct Host {
    app: App,
    audio: audio::Audio,
    records: records::Records,
    utc_day: Option<u64>,
    dpi: f32,
    world_texture: Option<Texture2D>,
    ui_texture: Option<Texture2D>,
    frame_material: Material,
}

impl Host {
    /// Feed this frame's window, keys, touches and mouse to the app.
    fn input(&mut self) {
        self.dpi = screen_dpi_scale();
        let w = (screen_width() * self.dpi).round().max(1.0) as usize;
        let h = (screen_height() * self.dpi).round().max(1.0) as usize;
        self.app.input(Input::Resize { w, h, dpi: self.dpi });
        // Miniquad uses SystemTime on native and JavaScript Date.now() on web.
        let now = macroquad::miniquad::date::now();
        self.app.set_run_seed((now * 1_000_000.0) as u64);
        let day = now as u64 / 86_400;
        if self.utc_day != Some(day) {
            self.utc_day = Some(day);
            if let Some(date) = utc_date(day) {
                self.app.set_daily_date(date);
            }
        }

        #[cfg(not(target_arch = "wasm32"))]
        if is_key_pressed(KeyCode::F5) {
            match disk::load() {
                Ok(content) => {
                    self.records = records::Records::load(&content.holes);
                    self.app.reload(content);
                    self.app.set_bests(self.records.bests());
                }
                Err(e) => {
                    eprintln!("{e}");
                    self.app.stage_toast("Reload failed: see terminal");
                }
            }
        }
        for &(code, key) in KEYS {
            if is_key_pressed(code) {
                self.app.input(Input::KeyDown { key });
            }
            if is_key_released(code) {
                self.app.input(Input::KeyUp { key });
            }
        }
        for t in touches() {
            let (id, x, y) = (t.id, t.position.x, t.position.y);
            self.app.input(match t.phase {
                TouchPhase::Started => Input::PointerDown { id, x, y },
                TouchPhase::Moved | TouchPhase::Stationary => Input::PointerMove { id, x, y },
                TouchPhase::Ended | TouchPhase::Cancelled => Input::PointerUp { id, x, y },
            });
        }
        let (mx, my) = mouse_position();
        let (x, y) = (mx * self.dpi, my * self.dpi);
        if is_mouse_button_pressed(MouseButton::Left) {
            self.app.input(Input::PointerDown { id: MOUSE, x, y });
        } else if is_mouse_button_down(MouseButton::Left) {
            self.app.input(Input::PointerMove { id: MOUSE, x, y });
        }
        if is_mouse_button_released(MouseButton::Left) {
            self.app.input(Input::PointerUp { id: MOUSE, x, y });
        }
        let wheel = mouse_wheel().1;
        if wheel != 0.0 {
            self.app.input(Input::Wheel { steps: if wheel > 0.0 { 1 } else { -1 }, x, y });
        }
    }

    /// Sounds, files and logs the app asked for.
    fn serve(&mut self) {
        self.audio.set_muted(self.app.muted());
        self.audio.play(&self.app.drain_sounds());
        for request in self.app.drain_requests() {
            match request {
                Request::LoadDailyBest(date) => {
                    if let Some(best) = records::load_daily_best(date) {
                        self.app.merge_daily_best(date, best);
                    }
                }
                Request::SaveDailyBest(date, result) => {
                    if let Some(best) = records::save_daily_best(date, result) {
                        self.app.merge_daily_best(date, best);
                    }
                }
                Request::LoadStampBook => self.app.merge_stamp_book(records::load_stamps()),
                Request::SaveStampBook(book) => {
                    if let Some(stored) = records::save_stamps(&book) {
                        self.app.merge_stamp_book(stored);
                    }
                }
                Request::SaveBests(bests) => {
                    if let Some(stored) = self.records.save(&bests) {
                        self.app.set_bests(stored);
                    }
                }
                #[cfg(not(target_arch = "wasm32"))]
                Request::SaveRoundReplay(replay) => {
                    if let Err(e) = disk::save_replay("latest-round", &replay) {
                        eprintln!("round replay could not be saved: {e}");
                    }
                }
                #[cfg(not(target_arch = "wasm32"))]
                Request::SaveRunReplay(replay) => {
                    if let Err(e) = disk::save_replay("latest-run", &replay) {
                        eprintln!("run replay could not be saved: {e}");
                    }
                }
                #[cfg(target_arch = "wasm32")]
                Request::SaveRoundReplay(_) | Request::SaveRunReplay(_) => {}
                #[cfg(not(target_arch = "wasm32"))]
                Request::SaveState { path, state } => match disk::save_state(&path, &state) {
                    Ok(()) => eprintln!("saved {path}"),
                    Err(e) => eprintln!("{path}: {e}"),
                },
                #[cfg(target_arch = "wasm32")]
                Request::SaveState { path: _, state } => match serde_json::to_string_pretty(&state) {
                    Ok(json) => {
                        macroquad::logging::info!("{}", json);
                    }
                    Err(e) => {
                        macroquad::logging::error!("{}", e);
                    }
                },
                Request::Log(message) => eprintln!("{message}"),
            }
        }
    }

    fn draw(&mut self) {
        let ui_changed = self.app.render();
        if upload(&mut self.world_texture, self.app.course_canvas()) {
            let texture = self.world_texture.clone().expect("uploaded");
            self.frame_material.set_texture("Course", texture);
        }
        if ui_changed {
            upload(&mut self.ui_texture, self.app.ui_canvas());
        }
        clear_background(BLACK);
        if let Some(texture) = &self.ui_texture {
            let display = self.app.display();
            let (world, ui) = (display.world, display.ui);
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
    let records = records::Records::load(&content.holes);
    let audio = audio::Audio::load().await;
    let mut app = App::new(content);
    #[cfg(not(target_arch = "wasm32"))]
    app.set_state_number(disk::last_state_number());
    app.set_bests(records.bests());
    app.set_muted(audio.muted());
    let mut host = Host {
        app,
        audio,
        records,
        utc_day: None,
        dpi: 1.0,
        world_texture: None,
        ui_texture: None,
        frame_material: frame_material(),
    };
    host.serve();
    loop {
        host.input();
        host.app.tick(get_frame_time().min(0.1));
        host.serve();
        host.draw();
        next_frame().await;
    }
}

#[cfg(test)]
mod tests {
    use super::utc_date;

    #[test]
    fn utc_day_conversion_handles_leap_days_and_year_boundaries() {
        for (days, date) in [
            (0, "1970-01-01"),
            (11016, "2000-02-29"),
            (20789, "2026-12-02"),
            (47541, "2100-03-01"),
            (146097, "2370-01-01"),
        ] {
            assert_eq!(utc_date(days), Some(date.parse().unwrap()));
        }
    }
}
