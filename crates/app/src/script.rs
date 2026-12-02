//! Scripted input: taps, drags, keys and waits, as a player would give them.
//!
//! ```json
//! [{"tap": "swing"}, {"wait": 0.9}, {"tap": "swing"}, {"wait": 0.85},
//!  {"tap": "swing"}, {"wait": 3}, {"png": "out/after.png"}]
//! ```
//!
//! Points are `[x, y]` in UI native pixels (the HUD's own coordinates, as
//! `--crop` uses for a native viewport) or a named target. Course targets
//! (`ball`, `cup`, `ring`) follow the camera; `{"world": [x, y]}` taps a
//! world position. Waits tick the app at 60 Hz and render each tick.
//! `{"mark": "label"}` does nothing in the app; `play --contact` adds a
//! labelled frame to its sheet there.

use golf_sim::{DT, V3};
use golf_view::hud::{Circle, Rect};
use serde::{Deserialize, Serialize};

use crate::{App, Input, Key, MOUSE};

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Point {
    /// UI native pixels.
    Ui([f32; 2]),
    /// A world position (tiles).
    World { world: [f32; 2] },
    Named(String),
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Drag {
    pub from: Point,
    pub to: Point,
    /// Pointer moves between press and release (default 8).
    #[serde(default)]
    pub steps: Option<u32>,
    /// Seconds the drag takes (default 0: no time passes).
    #[serde(default)]
    pub secs: Option<f32>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Pinch {
    pub at: Point,
    /// Finger spread in UI native pixels at the start and end.
    pub from: f32,
    pub to: f32,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Step {
    Tap { tap: Point },
    Drag { drag: Drag },
    Pinch { pinch: Pinch },
    /// Press and release a key.
    Key { key: Key },
    /// Hold a key for some seconds (held keys move the target).
    Hold { hold: Key, secs: f32 },
    /// Advance time, in seconds.
    Wait { wait: f32 },
    Png { png: String },
    /// A labelled point in the session: a no-op for the app; the driver's
    /// `play --contact` adds a frame with this label to the sheet.
    Mark { mark: String },
}

/// Named HUD and course targets for `{"tap": NAME}`.
pub const TARGETS: &[&str] = &[
    "swing", "club", "club_card", "club_up", "club_down", "spin", "sound", "unplayable", "normal", "punch", "flop",
    "pouch1", "pouch2", "drop_beside", "back_on_line", "replay", "relief_line", "action",
    "play_run", "daily", "rest", "stamps", "previous", "next", "card1", "card2", "card3", "ball", "cup", "ring",
];

fn rect_centre(r: Rect) -> (f32, f32) {
    (r.x as f32 + r.w as f32 / 2.0, r.y as f32 + r.h as f32 / 2.0)
}

fn circle_centre(c: Circle) -> (f32, f32) {
    (c.cx, c.cy)
}

/// Pointer id the script uses: a finger when the app is in touch mode.
fn pointer_id(app: &App) -> u64 {
    if app.touch_mode() { 0 } else { MOUSE }
}

impl App {
    /// Physical pixel of a UI native point.
    pub fn ui_to_screen(&self, (x, y): (f32, f32)) -> (f32, f32) {
        let l = self.display.ui;
        (l.x as f32 + x * l.scale as f32, l.y as f32 + y * l.scale as f32)
    }

    /// Physical pixel of a world point under the current camera.
    pub fn world_to_screen(&self, p: V3) -> (f32, f32) {
        let (x, y) = self.scene.world_to_screen(p);
        let l = self.display.world;
        (l.x as f32 + x * l.scale as f32, l.y as f32 + y * l.scale as f32)
    }

    /// Physical pixel of a named target, if it's on screen now.
    pub fn named_target(&self, name: &str) -> Option<(f32, f32)> {
        let ui = |p| Some(self.ui_to_screen(p));
        if let Some(screen) = self.run_screen {
            let lay = self.run_layout(screen);
            return match name {
                "action" => lay.action.and_then(|r| ui(rect_centre(r))),
                "rest" => lay.rest.and_then(|r| ui(rect_centre(r))),
                "rung_left" => lay.rung_buttons.and_then(|buttons| ui(rect_centre(buttons[0]))),
                "rung_right" => lay.rung_buttons.and_then(|buttons| ui(rect_centre(buttons[1]))),
                "card1" => lay.cards().first().and_then(|&r| ui(rect_centre(r))),
                "card2" => lay.cards().get(1).and_then(|&r| ui(rect_centre(r))),
                "card3" => lay.cards().get(2).and_then(|&r| ui(rect_centre(r))),
                _ => None,
            };
        }
        if let Some(screen) = self.round_screen {
            if screen == crate::RoundScreen::Stamps {
                let back = golf_view::stamps::back_button(self.display().ui.w, self.display().ui.h);
                return if name == "action" { ui(rect_centre(back)) } else { None };
            }
            let lay = self.round_layout(screen);
            return match name {
                "action" => ui(rect_centre(lay.action)),
                "sound" => ui(rect_centre(lay.sound)),
                "play_run" => lay.play_run.and_then(|r| ui(rect_centre(r))),
                "daily" => lay.daily.and_then(|r| ui(rect_centre(r))),
                "stamps" => lay.stamps.and_then(|r| ui(rect_centre(r))),
                "previous" => lay.previous.and_then(|r| ui(rect_centre(r))),
                "next" => lay.next.and_then(|r| ui(rect_centre(r))),
                _ => None,
            };
        }
        let world = self.world();
        match name {
            "ball" => return Some(self.world_to_screen(world.ball.pos)),
            "cup" => return Some(self.world_to_screen(world.hole.cup)),
            "ring" => {
                return self.preview.as_ref().and_then(|p| p.landing).map(|p| self.world_to_screen(p));
            }
            _ => {}
        }
        if world.phase == golf_sim::Phase::Relief {
            let lay = golf_view::hud::relief_layout(self.display.ui.w, self.display.ui.h);
            return match name {
                "drop_beside" => ui(rect_centre(lay.choices[0])),
                "back_on_line" => ui(rect_centre(lay.choices[1])),
                "replay" => ui(rect_centre(lay.choices[2])),
                "sound" => ui(rect_centre(lay.sound)),
                "relief_line" => world.relief_options(self.relief_distance)
                    .and_then(|o| o.line)
                    .map(|p| self.world_to_screen(p)),
                _ => None,
            };
        }
        let lay = self.hud_layout();
        let shot = |i: usize| lay.shots.and_then(|s| ui(rect_centre(s[i])));
        match name {
            "swing" => ui(circle_centre(lay.swing)),
            "club" | "club_card" => ui(rect_centre(lay.club)),
            "club_up" => ui(rect_centre(lay.club_up)),
            "club_down" => ui(rect_centre(lay.club_down)),
            "spin" => lay.spin.and_then(|c| ui(circle_centre(c))),
            "sound" => ui(rect_centre(lay.sound)),
            "unplayable" => ui(rect_centre(lay.unplayable)),
            "normal" => shot(0),
            "punch" => shot(1),
            "flop" => shot(2),
            "pouch1" => ui(rect_centre(lay.pouch[0])),
            "pouch2" => ui(rect_centre(lay.pouch[1])),
            _ => None,
        }
    }

    fn resolve(&self, point: &Point) -> Result<(f32, f32), String> {
        match point {
            Point::Ui([x, y]) => Ok(self.ui_to_screen((*x, *y))),
            Point::World { world: [x, y] } => {
                Ok(self.world_to_screen(self.world().hole.on_ground(*x, *y)))
            }
            Point::Named(name) => self.named_target(name).ok_or_else(|| {
                if TARGETS.contains(&name.as_str()) {
                    format!("'{name}' is not on screen now")
                } else {
                    format!("unknown target '{name}' (expected one of: {})", TARGETS.join(", "))
                }
            }),
        }
    }

    /// Advance `secs` at the sim rate, rendering every tick like a frame.
    pub fn wait(&mut self, secs: f32) {
        self.wait_observed(secs, &mut |_| {});
    }

    /// `wait`, calling `on_tick` after each rendered tick.
    fn wait_observed(&mut self, secs: f32, on_tick: &mut dyn FnMut(&mut App)) {
        let ticks = (secs / DT).round().max(0.0) as u32;
        for _ in 0..ticks {
            self.tick(DT);
            self.render();
            on_tick(self);
        }
    }

    /// Run one script step. `png` steps call `snapshot` with the path.
    pub fn run_step(
        &mut self,
        step: &Step,
        snapshot: &mut dyn FnMut(&mut App, &str) -> Result<(), String>,
    ) -> Result<(), String> {
        self.run_step_observed(step, snapshot, &mut |_| {})
    }

    /// `run_step`, calling `on_tick` after every 60 Hz tick the step runs
    /// (waits, holds and timed drags), with the frame already rendered.
    pub fn run_step_observed(
        &mut self,
        step: &Step,
        snapshot: &mut dyn FnMut(&mut App, &str) -> Result<(), String>,
        on_tick: &mut dyn FnMut(&mut App),
    ) -> Result<(), String> {
        // Inputs map through the camera and layout of the last frame.
        self.render();
        let id = pointer_id(self);
        match step {
            Step::Tap { tap } => {
                let (x, y) = self.resolve(tap)?;
                self.input(Input::PointerDown { id, x, y });
                self.input(Input::PointerUp { id, x, y });
            }
            Step::Drag { drag } => {
                let (x0, y0) = self.resolve(&drag.from)?;
                let (x1, y1) = self.resolve(&drag.to)?;
                let steps = drag.steps.unwrap_or(8).max(1);
                let dt = drag.secs.unwrap_or(0.0) / steps as f32;
                self.input(Input::PointerDown { id, x: x0, y: y0 });
                for i in 1..=steps {
                    let t = i as f32 / steps as f32;
                    if dt > 0.0 {
                        self.wait_observed(dt, on_tick);
                    }
                    self.input(Input::PointerMove { id, x: x0 + (x1 - x0) * t, y: y0 + (y1 - y0) * t });
                }
                self.input(Input::PointerUp { id, x: x1, y: y1 });
            }
            Step::Pinch { pinch } => {
                let (x, y) = self.resolve(&pinch.at)?;
                let scale = self.display.ui.scale as f32;
                let finger = |spread: f32, side: f32| (x + side * spread * scale / 2.0, y);
                let (a, b) = (finger(pinch.from, -1.0), finger(pinch.from, 1.0));
                self.input(Input::PointerDown { id: 1, x: a.0, y: a.1 });
                self.input(Input::PointerDown { id: 2, x: b.0, y: b.1 });
                for i in 1..=8 {
                    let spread = pinch.from + (pinch.to - pinch.from) * i as f32 / 8.0;
                    let (a, b) = (finger(spread, -1.0), finger(spread, 1.0));
                    self.input(Input::PointerMove { id: 1, x: a.0, y: a.1 });
                    self.input(Input::PointerMove { id: 2, x: b.0, y: b.1 });
                    self.render();
                }
                let (a, b) = (finger(pinch.to, -1.0), finger(pinch.to, 1.0));
                self.input(Input::PointerUp { id: 1, x: a.0, y: a.1 });
                self.input(Input::PointerUp { id: 2, x: b.0, y: b.1 });
            }
            Step::Key { key } => {
                self.input(Input::KeyDown { key: *key });
                self.input(Input::KeyUp { key: *key });
            }
            Step::Hold { hold, secs } => {
                self.input(Input::KeyDown { key: *hold });
                self.wait_observed(*secs, on_tick);
                self.input(Input::KeyUp { key: *hold });
            }
            Step::Wait { wait } => self.wait_observed(*wait, on_tick),
            Step::Png { png } => snapshot(self, png)?,
            Step::Mark { .. } => {}
        }
        self.render();
        Ok(())
    }
}
