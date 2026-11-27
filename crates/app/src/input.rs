//! Host input: pointers (touch and mouse), keys, the wheel and resizes, in
//! physical pixels. Gestures, pinch zoom and key bindings are resolved here.

use golf_sim::aim::Target;
use golf_sim::{Phase, RoundInput, ShotType, Spin};
use golf_view::hud;
use serde::{Deserialize, Serialize};

use crate::{AIM_DEG_PER_SEC, App, DIST_PER_SEC, Gesture, Viewport};

/// The pointer id for the mouse. Touches use their own ids. Once a touch is
/// seen, mouse input is ignored (browsers replay touches as clicks).
pub const MOUSE: u64 = u64::MAX;

/// A press that moves less than this (native px) is a tap, not a pan.
const TAP_SLOP: f32 = 3.0;
const DOUBLE_TAP_SECS: f64 = 0.3;
/// Finger-distance ratio that steps the zoom by one integer scale.
const PINCH_STEP: f32 = 1.25;
/// Grab radius (native px) around the landing ring for drag-to-aim; generous
/// because a fingertip covers ~10 native px on a phone.
const RING_GRAB: f32 = 16.0;

/// Positions are physical pixels from the top left of the screen.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Input {
    PointerDown { id: u64, x: f32, y: f32 },
    PointerMove { id: u64, x: f32, y: f32 },
    PointerUp { id: u64, x: f32, y: f32 },
    KeyDown { key: Key },
    KeyUp { key: Key },
    /// Positive steps zoom in, anchored at the pointer.
    Wheel { steps: i32, x: f32, y: f32 },
    /// The screen in physical pixels and physical pixels per CSS pixel.
    Resize { w: usize, h: usize, dpi: f32 },
}

/// App-level keys. Hosts map their own key codes onto these.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Key {
    Left,
    Right,
    Up,
    Down,
    A,
    B,
    C,
    D,
    E,
    F,
    F6,
    G,
    J,
    K,
    M,
    Q,
    R,
    S,
    T,
    U,
    W,
    X,
    Space,
    Enter,
    Escape,
    Shift,
    Plus,
    Minus,
    #[serde(rename = "1")]
    Digit1,
    #[serde(rename = "2")]
    Digit2,
    #[serde(rename = "3")]
    Digit3,
}

/// One pointer press, move or release of the primary pointer.
#[derive(Clone, Copy)]
enum Ptr {
    Down((f32, f32)),
    Move((f32, f32)),
    Up((f32, f32)),
}

fn distance(a: (f32, f32), b: (f32, f32)) -> f32 {
    (a.0 - b.0).hypot(a.1 - b.1)
}

impl App {
    pub fn input(&mut self, input: Input) {
        match input {
            Input::PointerDown { id, x, y } => self.pointer(id, Ptr::Down((x, y))),
            Input::PointerMove { id, x, y } => self.pointer(id, Ptr::Move((x, y))),
            Input::PointerUp { id, x, y } => self.pointer(id, Ptr::Up((x, y))),
            Input::KeyDown { key } => {
                if self.held.insert(key) {
                    self.key(key);
                }
            }
            Input::KeyUp { key } => {
                self.held.remove(&key);
            }
            Input::Wheel { steps, x, y } => {
                if self.in_play() && steps != 0 {
                    self.zoom_by(steps.signum(), (x, y));
                }
            }
            Input::Resize { w, h, dpi } => self.set_viewport(Viewport::screen(w.max(1), h.max(1), Some(dpi))),
        }
    }

    /// Change the screen and refit the layers.
    pub fn set_viewport(&mut self, viewport: Viewport) {
        if self.viewport != viewport {
            self.viewport = viewport;
            self.fit();
        }
    }

    pub fn viewport(&self) -> Viewport {
        self.viewport
    }

    fn in_play(&self) -> bool {
        self.round_screen.is_none() && self.run_screen.is_none()
    }

    /// Touches and the mouse as one pointer. The first finger drives taps,
    /// pans and buttons; a second finger turns the gesture into a pinch.
    fn pointer(&mut self, id: u64, ptr: Ptr) {
        let (Ptr::Down(p) | Ptr::Move(p) | Ptr::Up(p)) = ptr;
        let primary = if id == MOUSE {
            if self.touch_mode {
                return;
            }
            true
        } else {
            self.touch_mode = true;
            match ptr {
                Ptr::Down(_) | Ptr::Move(_) => {
                    self.fingers.insert(id, p);
                }
                Ptr::Up(_) => {
                    self.fingers.remove(&id);
                }
            }
            match ptr {
                Ptr::Down(_) if self.touch_id.is_none() && self.fingers.len() == 1 => {
                    self.touch_id = Some(id);
                    true
                }
                Ptr::Up(_) if self.touch_id == Some(id) => {
                    self.touch_id = None;
                    true
                }
                _ => self.touch_id == Some(id),
            }
        };
        if matches!(self.gesture, Gesture::Snapshot) {
            if self.fingers.is_empty() {
                self.gesture = Gesture::Idle;
            }
            return;
        }
        if id != MOUSE && matches!(ptr, Ptr::Down(_)) && self.fingers.len() == 3 && self.in_play() {
            self.gesture = Gesture::Snapshot;
            self.request_state();
            return;
        }
        if self.in_play() && self.pinch() {
            return;
        }
        if !primary {
            return;
        }
        if let Some(screen) = self.run_screen {
            if let Ptr::Down(p) = ptr {
                let (x, y) = self.display.ui.native(p.0, p.1);
                self.run_tap(screen, x, y);
            }
        } else if let Some(screen) = self.round_screen {
            if let Ptr::Down(p) = ptr {
                let (x, y) = self.display.ui.native(p.0, p.1);
                self.round_tap(screen, x, y);
            }
        } else if self.world().phase == Phase::Relief {
            self.on_relief_pointer(ptr);
        } else {
            self.on_pointer(ptr);
        }
    }

    /// Two fingers down: zoom one integer scale per PINCH_STEP of spread,
    /// anchored at the midpoint. Swing/button presses are never hijacked.
    /// Returns true while the pinch owns the pointer.
    fn pinch(&mut self) -> bool {
        let pts: Vec<(f32, f32)> = self.fingers.values().copied().take(2).collect();
        if let Gesture::Pinch { d0 } = self.gesture {
            if self.fingers.is_empty() {
                self.gesture = Gesture::Idle;
                self.touch_id = None;
            } else if pts.len() == 2 {
                let d = distance(pts[0], pts[1]).max(1.0);
                let mid = ((pts[0].0 + pts[1].0) / 2.0, (pts[0].1 + pts[1].1) / 2.0);
                if d / d0 > PINCH_STEP {
                    self.zoom_by(1, mid);
                    self.gesture = Gesture::Pinch { d0: d };
                } else if d0 / d > PINCH_STEP {
                    self.zoom_by(-1, mid);
                    self.gesture = Gesture::Pinch { d0: d };
                }
            }
            return true;
        }
        if pts.len() == 2 && !matches!(self.gesture, Gesture::Button | Gesture::Spin(_)) {
            self.gesture = Gesture::Pinch { d0: distance(pts[0], pts[1]).max(1.0) };
            return true;
        }
        false
    }

    fn key(&mut self, key: Key) {
        if key == Key::F6 {
            self.request_state();
            return;
        }
        if key == Key::M {
            self.toggle_mute();
            return;
        }
        if let Some(screen) = self.run_screen {
            self.run_key(screen, key);
            return;
        }
        if let Some(screen) = self.round_screen {
            self.round_key(screen, key);
            return;
        }
        if key == Key::R && matches!(self.play, crate::Play::Round(_)) {
            self.reset_round(golf_view::round::Screen::Intro);
            return;
        }
        if self.world().phase == Phase::Relief {
            let step = match key {
                Key::W => 1.0,
                Key::S => -1.0,
                _ => 0.0,
            };
            if step != 0.0
                && let Some(spot) = self.world().relief_line_end()
                && let Some(limit) = self.world().relief_line_distance(spot)
            {
                self.relief_distance = (self.relief_distance + 0.25 * step).clamp(0.0, limit);
            }
            match key {
                Key::Digit1 => self.choose_relief(0),
                Key::Digit2 => self.choose_relief(1),
                Key::Digit3 => self.choose_relief(2),
                _ => {}
            }
        }
        let n_clubs = self.world().clubs.len();
        if self.aiming() && self.meter.is_none() {
            match key {
                Key::J => self.press_pouch(0),
                Key::K => self.press_pouch(1),
                Key::Escape => self.pouch_focus = None,
                Key::U if self.world().can_declare_unplayable() => {
                    self.pending = Some(RoundInput::DeclareUnplayable);
                }
                Key::Up => self.select_club((self.selection.index() + n_clubs - 1) % n_clubs),
                Key::Down => self.select_club((self.selection.index() + 1) % n_clubs),
                _ => {}
            }
            if self.club().launch_deg > 0.0 {
                match key {
                    Key::B => {
                        let next = match self.shot_type {
                            ShotType::Normal => ShotType::Punch,
                            ShotType::Punch => ShotType::Flop,
                            ShotType::Flop => ShotType::Normal,
                        };
                        self.set_shot_type(next);
                    }
                    Key::X => self.spin = Spin::NONE,
                    Key::E | Key::Q | Key::T | Key::F => {
                        // Q/E move the strike point left/right on the ball.
                        let strike_x = match key {
                            Key::E => 1.0,
                            Key::Q => -1.0,
                            _ => 0.0,
                        };
                        let top = match key {
                            Key::T => 1.0,
                            Key::F => -1.0,
                            _ => 0.0,
                        };
                        let x = (-self.spin.side + 0.25 * strike_x).clamp(-1.0, 1.0);
                        let y = (self.spin.top + 0.25 * top).clamp(-1.0, 1.0);
                        self.spin = hud::spin_point(x, y);
                    }
                    _ => {}
                }
            }
        }
        match key {
            Key::Space => {
                self.pouch_focus = None;
                self.meter_press();
            }
            Key::Escape => {
                if self.meter.take().is_some() {
                    self.toast("Swing cancelled");
                }
            }
            Key::C => self.scene.rig.recenter(),
            Key::Plus | Key::Minus => {
                let centre = (self.viewport.w as f32 / 2.0, self.viewport.h as f32 / 2.0);
                self.zoom_by(if key == Key::Plus { 1 } else { -1 }, centre);
            }
            _ => {}
        }
    }

    /// Held keys move the target while aiming: arrows or A/D aim, W/S distance.
    pub(crate) fn hold_keys(&mut self, dt: f32) {
        if !(self.world().phase == Phase::Aiming && self.meter.is_none() && self.pending.is_none()) {
            return;
        }
        let down = |k| self.held.contains(&k);
        let fine = if down(Key::Shift) { 0.2 } else { 1.0 };
        let mut target = self.target;
        if down(Key::Left) || down(Key::A) {
            target.aim_deg -= AIM_DEG_PER_SEC * dt * fine;
        }
        if down(Key::Right) || down(Key::D) {
            target.aim_deg += AIM_DEG_PER_SEC * dt * fine;
        }
        if down(Key::W) {
            target.distance += DIST_PER_SEC * dt * fine;
        }
        if down(Key::S) {
            target.distance = (target.distance - DIST_PER_SEC * dt * fine).max(0.5);
        }
        self.set_target(target);
    }

    fn on_pointer(&mut self, ev: Ptr) {
        let lay = self.hud_layout();
        let aiming = self.aiming();
        match ev {
            Ptr::Down(p) => {
                let (x, y) = self.display.ui.native(p.0, p.1);
                let (wx, wy) = self.display.world.native(p.0, p.1);
                let pouch_len = self.pouch_cards().len();
                let slot = lay.pouch.into_iter().position(|r| r.contains(x, y))
                    .filter(|&slot| aiming && self.meter.is_none() && slot < pouch_len);
                if slot.is_none() {
                    self.pouch_focus = None;
                }
                self.gesture = if let Some(slot) = slot {
                    self.press_pouch(slot);
                    Gesture::Button
                } else if lay.sound.contains(x, y) {
                    self.toggle_mute();
                    Gesture::Button
                } else if self.meter.is_some() || lay.swing.contains(x, y) {
                    // While the meter runs, a tap anywhere else counts: big target.
                    self.meter_press();
                    Gesture::Button
                } else if aiming && lay.unplayable.contains(x, y) && self.world().can_declare_unplayable() {
                    self.pending = Some(RoundInput::DeclareUnplayable);
                    Gesture::Button
                } else if lay.club_up.contains(x, y) || lay.club_down.contains(x, y) {
                    if aiming {
                        // The bag runs weakest to strongest. Stop at either end.
                        let (index, n) = (self.selection.index(), self.world().clubs.len());
                        let next = if lay.club_up.contains(x, y) {
                            (index + 1 < n).then_some(index + 1)
                        } else {
                            index.checked_sub(1)
                        };
                        if let Some(next) = next {
                            self.select_club(next);
                        }
                    }
                    Gesture::Button
                } else if let Some(ball) = lay.spin.filter(|ball| aiming && ball.contains(x, y)) {
                    self.spin = hud::spin_at(ball, x, y);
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
                    if distance(p, start) / self.display.ui.scale as f32 > TAP_SLOP {
                        self.pan(p.0 - last.0, p.1 - last.1);
                        self.gesture = Gesture::Pan { last: p };
                    } else {
                        self.gesture = Gesture::Tap { start, last: p };
                    }
                }
                Gesture::Pan { last } => {
                    self.pan(p.0 - last.0, p.1 - last.1);
                    self.gesture = Gesture::Pan { last: p };
                }
                Gesture::Spin(ball) if aiming && self.meter.is_none() => {
                    let (x, y) = self.display.ui.native(p.0, p.1);
                    self.spin = hud::spin_at(ball, x, y);
                }
                Gesture::Aim if aiming && self.meter.is_none() => {
                    let (x, y) = self.display.world.native(p.0, p.1);
                    self.target_at(x, y);
                }
                _ => {}
            },
            Ptr::Up(p) => {
                match self.gesture {
                    Gesture::Spin(ball) if aiming && self.meter.is_none() => {
                        let (x, y) = self.display.ui.native(p.0, p.1);
                        self.spin = hud::spin_at(ball, x, y);
                    }
                    Gesture::Tap { .. } => {
                        let (x, y) = self.display.world.native(p.0, p.1);
                        self.tap(x, y);
                    }
                    _ => {}
                }
                self.gesture = Gesture::Idle;
            }
        }
    }

    fn on_relief_pointer(&mut self, ev: Ptr) {
        let lay = hud::relief_layout(self.display.ui.w, self.display.ui.h);
        match ev {
            Ptr::Down(p) => {
                let (x, y) = self.display.ui.native(p.0, p.1);
                self.gesture = if lay.sound.contains(x, y) {
                    self.toggle_mute();
                    Gesture::Button
                } else if let Some(i) = lay.choices.iter().position(|r| r.contains(x, y)) {
                    self.choose_relief(i);
                    Gesture::Button
                } else if lay.panel.contains(x, y) {
                    Gesture::Button
                } else {
                    let (x, y) = self.display.world.native(p.0, p.1);
                    let min_radius = self.course_touch_radius();
                    if let Some(offset) = self.scene.relief_drag_offset(self.world(), self.relief_distance, x, y, min_radius) {
                        self.move_relief_marker(x, y, offset);
                        Gesture::ReliefLine { offset }
                    } else {
                        Gesture::Tap { start: p, last: p }
                    }
                };
            }
            Ptr::Move(p) => match self.gesture {
                Gesture::ReliefLine { offset } => {
                    let (x, y) = self.display.world.native(p.0, p.1);
                    self.move_relief_marker(x, y, offset);
                }
                Gesture::Tap { start, last }
                    if distance(p, start) / self.display.ui.scale as f32 > TAP_SLOP =>
                {
                    self.pan(p.0 - last.0, p.1 - last.1);
                    self.gesture = Gesture::Pan { last: p };
                }
                Gesture::Pan { last } => {
                    self.pan(p.0 - last.0, p.1 - last.1);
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

    fn tap(&mut self, x: f32, y: f32) {
        if self.clock - self.last_tap < DOUBLE_TAP_SECS {
            self.scene.rig.recenter();
        }
        self.last_tap = self.clock;
        if self.aiming() && self.meter.is_none() {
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

    /// Minimum touch radius in the independently zoomable course canvas.
    pub(crate) fn course_touch_radius(&self) -> f32 {
        if self.touch_mode {
            11.0 * self.display.ui.scale as f32 / self.display.world.scale as f32
        } else {
            0.0
        }
    }

    pub(crate) fn landing_target(&self) -> Option<hud::Circle> {
        let (cx, cy) = self.scene.world_to_screen(self.preview.as_ref()?.landing?);
        Some(hud::Circle { cx, cy, r: RING_GRAB.max(self.course_touch_radius()) })
    }

    fn near_landing(&self, x: f32, y: f32) -> bool {
        self.landing_target().is_some_and(|c| c.contains(x, y))
    }
}
