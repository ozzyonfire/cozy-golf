//! Camera: a viewport over the map in top-down pixel space.
//!
//! The view looks straight down with a slight oblique tilt: ground x/y map
//! 1:1 to screen x/y (`TILE` px per world unit) and height lifts things up the
//! screen by `Z_PX` per unit. Hills read through shading, a flying ball rises
//! off its shadow, and the projection stays affine (exact triangle fills).
//!
//! The rig follows the action deterministically (updated per sim tick, not per
//! frame) so driver frames match the game: it frames ball + cup while aiming,
//! follows the ball in flight, and yields to manual panning until the next swing.

use crate::{P, TILE, Z_PX, display::Display, scale_range};
use golf_sim::{Event, Hole, Phase, Surface, V3, World};

/// World → screen: screen = top(p, detail) + (ox, oy). Offsets are whole pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Camera {
    pub ox: f32,
    pub oy: f32,
    /// Map pixels per regular map pixel: 1 for the course, `PUTT_DETAIL` for
    /// the close-up green, which draws twice as many pixels per tile.
    pub detail: f32,
}

/// Detail of the putting view: the green at 48 px per tile.
pub const PUTT_DETAIL: f32 = 2.0;

pub fn top(p: V3, detail: f32) -> (f32, f32) {
    (p.x * TILE * detail, (p.y * TILE - p.z * Z_PX) * detail)
}

impl Camera {
    pub fn project(&self, p: V3) -> (f32, f32) {
        let (x, y) = top(p, self.detail);
        (x + self.ox, y + self.oy)
    }

    /// Screen pixel → the ground point under it (iterates to account for terrain height).
    pub fn unproject(&self, hole: &Hole, sx: f32, sy: f32) -> V3 {
        let mut p = V3::ZERO;
        for _ in 0..8 {
            let x = (sx - self.ox) / (TILE * self.detail);
            let y = ((sy - self.oy) / self.detail + p.z * Z_PX) / TILE;
            p = V3::new(x, y, hole.ground(x, y));
        }
        p
    }
}

/// Extent of everything drawn for a hole (terrain, trees, front cliff, shadow) in screen pixels.
#[derive(Clone, Copy, Debug)]
pub struct Bounds {
    pub min_x: f32,
    pub min_y: f32,
    pub max_x: f32,
    pub max_y: f32,
}

impl Bounds {
    pub fn of(hole: &Hole, detail: f32) -> Bounds {
        let (w, h) = (hole.w as f32, hole.h as f32);
        let mut max_z: f32 = 0.0;
        for cj in 0..=hole.h {
            for ci in 0..=hole.w {
                max_z = max_z.max(hole.corner(ci, cj));
            }
        }
        Bounds {
            min_x: -16.0,
            max_x: (w * TILE * detail + 16.0).ceil(),
            min_y: (-max_z * Z_PX * detail - 38.0).floor(),
            max_y: ((h * TILE + 1.6 * Z_PX) * detail + 20.0).ceil(),
        }
    }
    pub fn width(&self) -> usize {
        (self.max_x - self.min_x) as usize
    }
    pub fn height(&self) -> usize {
        (self.max_y - self.min_y) as usize
    }
}

/// Keep a centre coordinate inside the map; centre the map if it fits.
fn clamp_axis(c: f32, view: f32, lo: f32, hi: f32) -> f32 {
    if hi - lo <= view { (lo + hi) / 2.0 } else { c.clamp(lo + view / 2.0, hi - view / 2.0) }
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Rig {
    /// Centre of the view in map pixels.
    pub centre: (f32, f32),
    /// True while the player has panned by hand; cleared by the next swing.
    pub manual: bool,
    snapped: bool,
    putting: bool,
    /// Detail of the current framing (see `Camera::detail`).
    detail: f32,
    view: (f32, f32),
    ui_to_world: f32,
    landing_offset: P,
    landing_in_gap: bool,
    /// Where `frame_landing` wants the landing offset; `landing_offset` eases to it.
    landing_goal: P,
    /// Camera velocity in map pixels per second (critically damped follow).
    vel: P,
    landing_vel: P,
    /// Set by `snap` so the first framing after it applies without easing.
    fresh: bool,
    /// Hurrying back to the golfer before a held swing; cleared by the swing.
    returning: bool,
}

impl Default for Rig {
    fn default() -> Self {
        Rig {
            centre: (0.0, 0.0),
            manual: false,
            snapped: false,
            putting: false,
            detail: 1.0,
            view: (crate::W as f32, crate::H as f32),
            ui_to_world: 1.0,
            landing_offset: (0.0, 0.0),
            landing_in_gap: false,
            landing_goal: (0.0, 0.0),
            vel: (0.0, 0.0),
            landing_vel: (0.0, 0.0),
            fresh: false,
            returning: false,
        }
    }
}

const DT: f32 = 1.0 / golf_sim::TICK_HZ as f32;
/// Seconds the camera takes to settle on a still target. Flight uses a
/// tighter follow so a fast ball stays well inside the view.
const EASE_SECS: f32 = 0.4;
const EASE_FLIGHT_SECS: f32 = 0.22;
/// Returning to the golfer while a struck swing waits.
const EASE_RETURN_SECS: f32 = 0.2;
/// The aim offset that brings a far landing point into view.
const EASE_LANDING_SECS: f32 = 0.25;
/// Camera speed (map px/s, summed over both axes) slow enough to strike.
const WATCH_SPEED: f32 = 120.0;
/// How close (UI px) the camera must be to the golfer framing to strike.
const WATCH_NEAR: f32 = 10.0;

/// One tick of a critically damped spring from `x` toward `goal` that settles
/// in about `secs` (Game Programming Gems 4, "smooth damp"). Velocity carries
/// over between ticks, so the camera eases in as well as out. Plain
/// arithmetic only, so it is identical on every platform.
fn smooth(x: f32, goal: f32, vel: &mut f32, secs: f32) -> f32 {
    let omega = 2.0 / secs;
    let k = omega * DT;
    let decay = 1.0 / (1.0 + k + 0.48 * k * k + 0.235 * k * k * k);
    let change = x - goal;
    let temp = (*vel + omega * change) * DT;
    *vel = (*vel - omega * temp) * decay;
    let next = goal + (change + temp) * decay;
    if (next - goal).abs() < 0.01 && vel.abs() < 0.5 {
        *vel = 0.0;
        return goal;
    }
    next
}

fn smooth2(x: P, goal: P, vel: &mut P, secs: f32) -> P {
    (smooth(x.0, goal.0, &mut vel.0, secs), smooth(x.1, goal.1, &mut vel.1, secs))
}
/// While aiming, keep the ball at least this far (native UI pixels) from the viewport edges
/// (left/right, top, bottom). Top and bottom clear the HUD bars and leave the
/// golfer room; the bottom bar (club card + SWING button) is the taller one.
const FRAME_MARGIN_X: f32 = 36.0;
const FRAME_MARGIN_TOP: f32 = 64.0;
// The shot selector and club card; the meter takes the selector's place.
const FRAME_MARGIN_BOTTOM: f32 = 76.0;
// Below the hole, wind and swing hint cards, including their shadows.
const LANDING_HUD_TOP: f32 = 56.0;
// Ring on the left and a tag up to six characters wide on the right.
const LANDING_LEFT: f32 = 7.0;
const LANDING_RIGHT: f32 = 35.0;

impl Rig {
    pub fn set_viewport(&mut self, w: usize, h: usize, ui_to_world: f32) {
        self.view = (w as f32, h as f32);
        self.ui_to_world = ui_to_world;
    }

    pub fn putting_framing(world: &World, putter: bool) -> bool {
        putter && matches!(world.phase, Phase::Aiming | Phase::Moving)
            && world.surface() == Surface::Green
    }

    /// Largest integer zoom of the detailed green that gives both ball and
    /// cup room inside the fixed HUD, at least `min_scale`.
    pub fn putting_zoom(world: &World, base: &Display, min_scale: u32) -> i32 {
        let (ball, cup) = (top(world.ball.pos, PUTT_DETAIL), top(world.hole.cup, PUTT_DETAIL));
        let hud_scale = base.ui.scale as f32;
        let room_x = base.w as f32 - (2.0 * FRAME_MARGIN_X + 2.0) * hud_scale;
        let room_y = base.h as f32 - (FRAME_MARGIN_TOP + FRAME_MARGIN_BOTTOM + 2.0) * hud_scale;
        let (_, max) = scale_range(base.w as f32, base.h as f32);
        let fits = |scale: u32| {
            let scale = scale as f32;
            (ball.0 - cup.0).abs() * scale <= room_x
                && (ball.1 - cup.1).abs() * scale <= room_y
        };
        let min_scale = min_scale.min(max);
        let scale = (min_scale..=max).rev().find(|&s| fits(s)).unwrap_or(min_scale);
        base.zoom() + (scale - base.world.scale) as i32
    }

    pub fn set_putting(&mut self, world: &World, putting: bool, viewport_changed: bool) {
        if self.putting != putting || (putting && viewport_changed) {
            let left_green = self.putting && !Self::putting_framing(world, true);
            self.putting = putting;
            let detail = if putting { PUTT_DETAIL } else { 1.0 };
            if detail != self.detail {
                // Keep a manual view on the same ground point.
                let k = detail / self.detail;
                self.centre = (self.centre.0 * k, self.centre.1 * k);
                self.vel = (0.0, 0.0);
                self.detail = detail;
            }
            if !self.manual || left_green {
                self.snap(world);
            }
        }
    }

    pub fn viewport(&self) -> (usize, usize) {
        (self.view.0 as usize, self.view.1 as usize)
    }

    pub(crate) fn relief_panel_top(&self) -> f32 {
        let ui_w = (self.view.0 / self.ui_to_world).round() as usize;
        let ui_h = (self.view.1 / self.ui_to_world).round() as usize;
        crate::hud::relief_layout(ui_w, ui_h).panel.y as f32 * self.ui_to_world
    }

    fn clamp(&self, c: (f32, f32), b: &Bounds) -> (f32, f32) {
        (clamp_axis(c.0, self.view.0, b.min_x, b.max_x), clamp_axis(c.1, self.view.1, b.min_y, b.max_y))
    }

    fn target(&self, world: &World, bounds: &Bounds) -> (f32, f32) {
        let ball = self.top(world.ball.pos);
        let cup = self.top(world.hole.cup);
        if self.putting && Self::putting_framing(world, true) {
            let x = (ball.0 + cup.0) * 0.5;
            let y = (ball.1 + cup.1 + (FRAME_MARGIN_BOTTOM - FRAME_MARGIN_TOP) * self.ui_to_world) * 0.5;
            return self.keep_ball_clear((x, y), ball);
        }
        match world.phase {
            Phase::Moving => self.clamp(ball, bounds),
            Phase::Holed => self.clamp(cup, bounds),
            Phase::Relief => {
                let reference = self.top(world.relief_reference().unwrap_or(world.ball.pos));
                let replay = self.top(world.last_rest);
                let dx = (replay.0 - reference.0).clamp(-self.view.0 * 0.35, self.view.0 * 0.35);
                let dy = (replay.1 - reference.1).clamp(-self.view.1 * 0.35, self.view.1 * 0.35);
                let top = 44.0 * self.ui_to_world;
                let bottom = self.relief_panel_top().max(top + 28.0);
                let y = (top + bottom) * 0.5 - (dy * 0.5).clamp((top - bottom) * 0.3, (bottom - top) * 0.3);
                (reference.0 + dx * 0.5, reference.1 + self.view.1 * 0.5 - y)
            }
            Phase::Aiming => {
                let c = self.clamp(((ball.0 + cup.0) / 2.0, (ball.1 + cup.1) / 2.0), bounds);
                self.keep_ball_clear(c, ball)
            }
        }
    }

    fn keep_ball_clear(&self, centre: P, ball: P) -> P {
        // A short viewport at wide zoom can need sky beyond the map edge to
        // fit the fixed HUD margins. Only automatic aim framing does this.
        let frame = |centre: f32, ball: f32, view: f32, lo_margin: f32, hi_margin: f32| {
            let lo = ball - view / 2.0 + hi_margin * self.ui_to_world;
            let hi = ball + view / 2.0 - lo_margin * self.ui_to_world;
            if lo <= hi { centre.clamp(lo, hi) } else { (lo + hi) / 2.0 }
        };
        (
            frame(centre.0, ball.0, self.view.0, FRAME_MARGIN_X, FRAME_MARGIN_X),
            frame(centre.1, ball.1, self.view.1, FRAME_MARGIN_TOP, FRAME_MARGIN_BOTTOM),
        )
    }

    /// Work out how far to shift the aim view so the landing point shows.
    /// The shift eases in over the next ticks, except straight after a snap.
    pub(crate) fn frame_landing(&mut self, world: &World, ui: &crate::Ui) {
        self.landing_goal = self.landing_shift(world, ui);
        if self.fresh {
            self.landing_offset = self.landing_goal;
            self.landing_vel = (0.0, 0.0);
            self.fresh = false;
        }
    }

    fn landing_shift(&mut self, world: &World, ui: &crate::Ui) -> P {
        self.landing_in_gap = false;
        let Some(landing) = ui.landing.filter(|_| world.phase == Phase::Aiming) else { return (0.0, 0.0) };
        if self.manual || self.putting {
            return (0.0, 0.0);
        }
        let ball = self.top(world.ball.pos);
        let land = self.top(landing);
        let (w, h) = self.view;
        let (left, top, right, bottom) = self.landing_limits(ui.hud);
        let land_x = land.0 - self.centre.0 + w / 2.0;
        let ball_x = ball.0 - self.centre.0 + w / 2.0;
        let x_margin = FRAME_MARGIN_X * self.ui_to_world;
        let dx = (land_x - land_x.clamp(left, right))
            .clamp((ball_x - w + x_margin).min(0.0), (ball_x - x_margin).max(0.0));
        let land_y = land.1 - self.centre.1 + h / 2.0;
        let ball_y = ball.1 - self.centre.1 + h / 2.0;
        let aim_top = if ui.hud { top } else { top + 20.0 };
        let mut dy = (land_y - aim_top).min(0.0).max((ball_y - bottom).min(0.0));
        if ui.hud && land_y - dy < top {
            // Wide HUDs can fit a target between the cards while the ball
            // sits to the right of the lie badge, above the swing meter.
            let scale = self.ui_to_world;
            let (ui_w, ui_h) = ((w / scale).round() as usize, (h / scale).round() as usize);
            let gap_top = 18.0 * scale + 1.0;
            let gap_bottom = 37.0 * scale - 6.0;
            if ui_w >= 320
                && gap_top <= gap_bottom
                && let Some((gap_left, gap_right)) = crate::hud::top_card_gap(world, ui_w as i32)
                && land_x - dx >= gap_left as f32 * scale + LANDING_LEFT
                && land_x - dx <= gap_right as f32 * scale - LANDING_RIGHT
                && ball_x - dx >= 128.0 * scale
                && ball_x - dx <= w - 90.0 * scale
            {
                let meter = crate::hud::layout(ui_w, ui_h, &ui.club, !ui.putter, false).meter;
                let gap_dy = land_y - land_y.clamp(gap_top, gap_bottom);
                if ball_y - gap_dy <= (meter.y - 6) as f32 * scale {
                    dy = gap_dy;
                    self.landing_in_gap = true;
                }
            }
        }
        (dx, dy)
    }

    pub(crate) fn landing_limits(&self, hud: bool) -> (f32, f32, f32, f32) {
        let (w, h) = self.view;
        let top = if self.landing_in_gap || !hud { 7.0 } else { LANDING_HUD_TOP * self.ui_to_world + 6.0 };
        let bottom = if hud { h - FRAME_MARGIN_BOTTOM * self.ui_to_world } else { h - 7.0 };
        // Very narrow or short world canvases still need valid clamp limits.
        let left = LANDING_LEFT.min(w / 2.0);
        let top = top.min(h / 2.0);
        (left, top, (w - LANDING_RIGHT).max(left), bottom.max(top))
    }

    /// Advance one sim tick.
    pub fn on_step(&mut self, world: &World, events: &[Event]) {
        if events.iter().any(|e| matches!(e, Event::Swing { .. })) {
            self.manual = false;
            self.returning = false;
        }
        self.fresh = false;
        self.landing_offset = smooth2(self.landing_offset, self.landing_goal, &mut self.landing_vel, EASE_LANDING_SECS);
        let b = Bounds::of(&world.hole, self.detail);
        if !self.snapped {
            self.centre = self.target(world, &b);
            self.vel = (0.0, 0.0);
            self.snapped = true;
        } else if self.manual {
            self.vel = (0.0, 0.0);
        } else {
            let t = self.target(world, &b);
            let secs = if self.returning {
                EASE_RETURN_SECS
            } else if world.phase == Phase::Moving && !self.putting {
                EASE_FLIGHT_SECS
            } else {
                EASE_SECS
            };
            self.centre = smooth2(self.centre, t, &mut self.vel, secs);
        }
        // Relief and putting framings may sit past the map edge for the HUD.
        let framed = world.phase == Phase::Relief || (self.putting && Self::putting_framing(world, true));
        if framed {
            return;
        }
        // The aim target already keeps the ball clear of the HUD, so the
        // spring eases there instead of clamping the view in one jump.
        self.centre = self.clamp(self.centre, &b);
    }

    /// Jump straight to the framing target (new hole, first frame).
    pub fn snap(&mut self, world: &World) {
        self.returning = false;
        self.landing_offset = (0.0, 0.0);
        self.landing_goal = (0.0, 0.0);
        self.landing_vel = (0.0, 0.0);
        self.vel = (0.0, 0.0);
        self.fresh = true;
        self.snapped = true;
        self.manual = false;
        let b = Bounds::of(&world.hole, self.detail);
        self.centre = self.target(world, &b);
    }

    pub fn is_snapped(&self) -> bool {
        self.snapped
    }

    pub fn unsnap(&mut self) {
        self.landing_offset = (0.0, 0.0);
        self.landing_goal = (0.0, 0.0);
        self.putting = false;
        self.detail = 1.0;
        self.snapped = false;
        self.manual = false;
    }

    /// Drag by (dx, dy) native pixels: the map follows the finger.
    pub fn pan(&mut self, world: &World, dx: f32, dy: f32) {
        self.manual = true;
        let b = Bounds::of(&world.hole, self.detail);
        let (ox, oy) = self.landing_offset;
        self.landing_offset = (0.0, 0.0);
        self.landing_goal = (0.0, 0.0);
        self.landing_vel = (0.0, 0.0);
        self.centre = self.clamp((self.centre.0 + ox - dx, self.centre.1 + oy - dy), &b);
    }

    /// Map pixel under a native screen pixel.
    pub fn screen_to_map(&self, x: f32, y: f32) -> (f32, f32) {
        (self.centre.0 + self.landing_offset.0 + x - self.view.0 / 2.0,
         self.centre.1 + self.landing_offset.1 + y - self.view.1 / 2.0)
    }

    /// Move the view so map pixel `map` sits under native screen pixel `at`
    /// (zoom anchoring). Counts as manual camera control.
    pub fn put(&mut self, world: &World, map: (f32, f32), at: (f32, f32)) {
        self.manual = true;
        self.landing_offset = (0.0, 0.0);
        self.landing_goal = (0.0, 0.0);
        self.landing_vel = (0.0, 0.0);
        let b = Bounds::of(&world.hole, self.detail);
        self.centre = self.clamp((map.0 - at.0 + self.view.0 / 2.0, map.1 - at.1 + self.view.1 / 2.0), &b);
    }

    /// True when the golfer (at the ball) sits inside the HUD-clear part of
    /// the view, or the camera is nearly at a framing that puts them there,
    /// and it has slowed down: a good moment to strike.
    pub fn watching_golfer(&self, world: &World) -> bool {
        if !self.snapped {
            return false;
        }
        let speed = |v: P| v.0.abs() + v.1.abs();
        if speed(self.vel) >= WATCH_SPEED || speed(self.landing_vel) >= WATCH_SPEED {
            return false;
        }
        let ball = self.top(world.ball.pos);
        let (x, y) = (
            ball.0 - self.centre.0 - self.landing_offset.0 + self.view.0 / 2.0,
            ball.1 - self.centre.1 - self.landing_offset.1 + self.view.1 / 2.0,
        );
        let s = self.ui_to_world;
        let inside = x >= FRAME_MARGIN_X * s - 1.0
            && x <= self.view.0 - FRAME_MARGIN_X * s + 1.0
            && y >= FRAME_MARGIN_TOP * s - 1.0
            && y <= self.view.1 - FRAME_MARGIN_BOTTOM * s + 1.0;
        if inside {
            return true;
        }
        if self.manual {
            return false;
        }
        let goal = self.target(world, &Bounds::of(&world.hole, self.detail));
        let near = WATCH_NEAR * s;
        (goal.0 - self.centre.0).abs() <= near && (goal.1 - self.centre.1).abs() <= near
    }

    /// Give up manual control and hurry back to the aim framing, which shows
    /// the golfer, before a held swing.
    pub fn return_to_golfer(&mut self) {
        self.manual = false;
        self.returning = true;
    }

    pub fn recenter(&mut self) {
        self.manual = false;
    }

    pub fn camera(&self) -> Camera {
        Camera {
            ox: (self.view.0 / 2.0 - self.centre.0 - self.landing_offset.0).round(),
            oy: (self.view.1 / 2.0 - self.centre.1 - self.landing_offset.1).round(),
            detail: self.detail,
        }
    }

    pub fn detail(&self) -> f32 {
        self.detail
    }

    fn top(&self, p: V3) -> (f32, f32) {
        top(p, self.detail)
    }
}
