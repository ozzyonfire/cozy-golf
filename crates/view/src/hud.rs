//! In-canvas HUD: pixel font on cream panels, so screenshots include it.
//! Layout adapts to the canvas size and shares control geometry with input.

use std::borrow::Cow;

use crate::font;
use crate::palette::{CREAM, CREAM_DARK, FOREST, GRASS, INK, PUTTING, RED, SAND, SHADOW, WATER, WHITE, YELLOW, mix};
use crate::raster::Canvas;
use crate::{Ui, yards};
use golf_sim::meter::{Meter, Stage, Window};
use golf_sim::{Phase, ReliefOptions, ReliefReason, ShotType, Spin, Surface, V3, World};

#[derive(Clone, Copy, Debug)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

impl Rect {
    pub fn contains(&self, x: f32, y: f32) -> bool {
        x >= self.x as f32 && y >= self.y as f32 && x < (self.x + self.w) as f32 && y < (self.y + self.h) as f32
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Circle {
    pub cx: f32,
    pub cy: f32,
    pub r: f32,
}

impl Circle {
    pub fn contains(&self, x: f32, y: f32) -> bool {
        let (dx, dy) = (x - self.cx, y - self.cy);
        dx * dx + dy * dy <= self.r * self.r
    }
    pub fn dist(&self, x: f32, y: f32) -> f32 {
        ((x - self.cx).powi(2) + (y - self.cy).powi(2)).sqrt()
    }
}

/// Touch targets, in native pixels.
#[derive(Clone, Copy, Debug)]
pub struct Layout {
    pub swing: Circle,
    pub club: Rect,
    /// Upper half of the club card, with the ▲ arrow: next stronger club.
    pub club_up: Rect,
    /// Lower half of the club card, with the ▼ arrow: next weaker club.
    pub club_down: Rect,
    pub spin: Option<Circle>,
    pub shots: Option<[Rect; 3]>,
    shot_buttons: Option<[Rect; 3]>,
    club_scale: i32,
    club_wrap: Option<usize>,
    pub sound: Rect,
    /// The swing meter track (above the bottom row, full width).
    pub meter: Rect,
    pub unplayable: Rect,
    pub pouch: [Rect; golf_sim::run::POUCH_CAPACITY],
}

impl Layout {
    pub fn shot_at(&self, x: f32, y: f32) -> Option<ShotType> {
        self.shots?.into_iter().zip(ShotType::ALL)
            .find_map(|(rect, shot)| rect.contains(x, y).then_some(shot))
    }
}

const CARD_H: i32 = 31;
const WIND_W: i32 = 60;
const SPIN_RADIUS: f32 = 13.0;
const SPIN_POINT_RADIUS: f32 = 9.0;

#[derive(PartialEq)]
pub(crate) struct State<'a> {
    name: Cow<'a, str>,
    par: u32,
    modifier: Option<golf_sim::run::Modifier>,
    green_speed: Option<f32>,
    pin: i32,
    strokes: u32,
    wind: V3,
    phase: Phase,
    relief: Option<ReliefOptions>,
    can_declare_unplayable: bool,
    club: Cow<'a, str>,
    auto_club: bool,
    spin: Spin,
    shot_type: ShotType,
    can_spin: bool,
    lie: Option<Surface>,
    /// Stance cross slope in degrees, positive with the ball above the feet.
    lie_tilt_deg: f32,
    slope_rows: [Option<(&'static str, i32)>; 2],
    meter: Option<Meter>,
    /// Putter selected: two-tap meter without the accuracy zone.
    putting: bool,
    window: Window,
    target_power: f32,
    help: bool,
    touch: bool,
    muted: bool,
    toast: Option<Cow<'a, str>>,
    pouch: Cow<'a, [crate::run::PouchItem]>,
    pouch_focus: Option<usize>,
    active_item: Option<golf_sim::content::ItemEffect>,
}

impl<'a> State<'a> {
    pub fn new(world: &'a World, ui: &'a Ui) -> Self {
        let hole = &world.hole;
        let loft = world.clubs.iter().find(|c| c.name == ui.club).map(|c| c.launch_deg);
        let stance = (world.phase == Phase::Aiming)
            .then(|| world.stance(loft.unwrap_or(0.0), ui.aim_deg, ui.shot_type));
        let slope_rows = stance.map_or([None; 2], |s| {
            let slope = s.lie.slope_effect;
            let row = |delta, rising, falling| {
                if delta > 0.0 {
                    Some((rising, 1))
                } else if delta < 0.0 {
                    Some((falling, -1))
                } else {
                    None
                }
            };
            [
                row(slope.loft_delta_deg, "UPHILL", "DOWNHILL"),
                row(-slope.aim_delta_deg, "BALL ABOVE FEET", "BALL BELOW FEET"),
            ]
        });
        Self {
            name: Cow::Borrowed(&hole.name),
            par: hole.par,
            modifier: None,
            green_speed: stance.filter(|s| s.surface == Surface::Green).map(|_| hole.green_speed()),
            pin: yards(world.ball.pos.dist_xy(hole.cup)),
            strokes: world.strokes,
            wind: world.shot_wind(),
            // A struck swing waiting for the camera already plays like a shot.
            phase: if ui.windup { Phase::Moving } else { world.phase },
            relief: world.relief_options(ui.relief_distance),
            can_declare_unplayable: ui.meter.is_none() && !ui.windup && world.can_declare_unplayable(),
            club: Cow::Borrowed(&ui.club),
            auto_club: ui.auto_club,
            spin: ui.spin,
            shot_type: ui.shot_type,
            can_spin: loft.is_some_and(|loft| loft > 0.0),
            meter: ui.meter,
            lie: stance.map(|s| s.surface),
            lie_tilt_deg: stance.map_or(0.0, |s| s.slope.across_deg),
            slope_rows,
            putting: ui.meter.map_or(loft == Some(0.0), |m| m.putt),
            window: ui.meter.map_or_else(
                || stance.map_or(Window::STANDARD, |s| s.lie.window),
                |m| m.window,
            ),
            target_power: ui.target_power,
            help: ui.help && !ui.windup,
            touch: ui.touch,
            muted: ui.muted,
            toast: ui.toast.as_deref().map(Cow::Borrowed),
            pouch: Cow::Borrowed(&ui.pouch),
            pouch_focus: ui.pouch_focus,
            active_item: world.shot_item(),
        }
    }

    pub fn showing_relief(&self) -> bool {
        self.relief.is_some()
    }

    pub(crate) fn with_toast(mut self, toast: Option<&'a str>) -> Self {
        self.toast = toast.map(Cow::Borrowed);
        self
    }

    pub fn with_modifier(mut self, modifier: Option<golf_sim::run::Modifier>) -> Self {
        self.modifier = modifier;
        self
    }

    pub fn into_owned(self) -> State<'static> {
        State {
            name: Cow::Owned(self.name.into_owned()),
            club: Cow::Owned(self.club.into_owned()),
            auto_club: self.auto_club,
            spin: self.spin,
            shot_type: self.shot_type,
            can_spin: self.can_spin,
            toast: self.toast.map(|s| Cow::Owned(s.into_owned())),
            pouch: Cow::Owned(self.pouch.into_owned()),
            pouch_focus: self.pouch_focus,
            active_item: self.active_item,
            par: self.par,
            modifier: self.modifier,
            green_speed: self.green_speed,
            pin: self.pin,
            strokes: self.strokes,
            wind: self.wind,
            phase: self.phase,
            relief: self.relief,
            can_declare_unplayable: self.can_declare_unplayable,
            meter: self.meter,
            putting: self.putting,
            window: self.window,
            lie: self.lie,
            lie_tilt_deg: self.lie_tilt_deg,
            slope_rows: self.slope_rows,
            target_power: self.target_power,
            help: self.help,
            touch: self.touch,
            muted: self.muted,
        }
    }
}

pub fn layout(w: usize, h: usize, club: &str, show_shot_controls: bool, touch: bool) -> Layout {
    let (w, h) = (w as i32, h as i32);
    let name = club.to_uppercase();
    let swing = Circle { cx: (w - 30) as f32 + 0.5, cy: (h - 30) as f32 + 0.5, r: 22.0 };
    let full_width = font::width(&name, 2).max(if show_shot_controls { 46 } else { 30 }) + 26;
    let spin_space = if show_shot_controls { 30 } else { 0 };
    let available = w - 52 - 6 - spin_space - 2;
    let split = name.rsplit_once(' ');
    let wrapped = split
        .map(|(first, last)| {
            let width = font::width(first, 2).max(font::width(last, 2)) + 26;
            (first.len(), width)
        })
        .filter(|&(_, width)| full_width > available && width <= available);
    let (cw, club_scale, club_wrap) = if let Some((split, width)) = wrapped {
        (width, 2, Some(split))
    } else if full_width <= available {
        (full_width, 2, None)
    } else {
        let available = available.max(56);
        let width = (font::width(&name, 1) + 19).max(56);
        let small_wrap = split.filter(|&(first, last)| {
            width > available && font::width(first, 1).max(font::width(last, 1)) + 19 <= available
        });
        (width.min(available), 1, small_wrap.map(|(first, _)| first.len()))
    };
    let club = Rect { x: 6, y: h - CARD_H - 6, w: cw, h: CARD_H };
    let club_split = club.y + CARD_H / 2;
    let club_up_h = if touch { 22 } else { CARD_H / 2 };
    let club_down_h = if touch { 22 } else { CARD_H - CARD_H / 2 };
    let club_up = Rect { y: club_split - club_up_h, h: club_up_h, ..club };
    let club_down = Rect { y: club_split, h: club_down_h, ..club };
    let spin = show_shot_controls.then_some(Circle {
        cx: (club.x + club.w + 4) as f32 + SPIN_RADIUS,
        cy: h as f32 - 21.5,
        r: SPIN_RADIUS,
    });
    let shot_w = ((w - 64) / 3).clamp(25, 40);
    // Two 22 px club hits reach up to h - 44. Move the painted shot row
    // four pixels up and add two pixels of hit area along its top edge.
    let shots_y = club.y - 23 - if touch { 4 } else { 0 };
    // The meter shows while aiming too, so it has its own row above the shot
    // selector (or just clear of the SWING button's top edge for putts).
    let meter_y = if show_shot_controls {
        shots_y - 17
    } else {
        (swing.cy - swing.r) as i32 - 14
    };
    let shot_buttons = show_shot_controls.then(|| std::array::from_fn(|i| Rect {
        x: 6 + i as i32 * shot_w, y: shots_y, w: shot_w, h: 20,
    }));
    let shots = shot_buttons.map(|buttons| buttons.map(|r| {
        if touch { Rect { y: r.y - 2, h: r.h + 2, ..r } } else { r }
    }));
    // Portrait keeps it in one place whatever the club card's width.
    let sound = if w > h && w - 84 >= club.x + cw + spin_space + 6 {
        Rect { x: w - 84, y: h - 35, w: 26, h: 26 }
    } else {
        // Portrait and narrow screens: under the wind card, out of the thumb zone.
        Rect { x: w - 32, y: 6 + CARD_H + 4, w: 26, h: 26 }
    };
    // Pouch and UNPLAYABLE sit just above the meter's panel; both hide
    // while the meter runs.
    let extras_y = meter_y - 31;
    Layout {
        swing,
        club,
        club_up,
        club_down,
        spin,
        shots,
        shot_buttons,
        club_scale,
        club_wrap,
        sound,
        meter: Rect { x: 12, y: meter_y, w: (w - 24).min(260), h: 10 },
        unplayable: Rect { x: w - 79, y: extras_y + 1, w: 73, h: 23 },
        pouch: std::array::from_fn(|i| Rect {
            x: 6 + i as i32 * 31, y: extras_y, w: 28, h: 24,
        }),
    }
}

fn shot_buttons(c: &mut Canvas, rects: [Rect; 3], selected: ShotType) {
    let first = rects[0];
    panel(c, first.x, first.y, first.w * 3, first.h);
    for (i, (r, shot)) in rects.into_iter().zip(ShotType::ALL).enumerate() {
        let label = match shot {
            ShotType::Normal => "NORMAL",
            ShotType::Punch => "PUNCH",
            ShotType::Flop => "FLOP",
        };
        if i > 0 {
            c.rect(r.x, r.y + 3, 1, r.h - 6, CREAM_DARK);
        }
        if shot == selected {
            c.rect(r.x + 2, r.y + 2, r.w - 4, r.h - 4, YELLOW);
        }
        font::draw(c, r.x + (r.w - font::width(label, 1)) / 2, r.y + 7, label, INK, 1);
    }
}

/// Spin for a strike at screen point (x, y) on the spin ball. As in real golf,
/// striking right of centre spins the ball left (a draw), so `side` is the
/// negated horizontal offset of the strike point.
pub fn spin_at(ball: Circle, x: f32, y: f32) -> Spin {
    spin_point((x - ball.cx) / SPIN_POINT_RADIUS, (ball.cy - y) / SPIN_POINT_RADIUS)
}

/// Spin for a strike point on the ball face, each axis -1..1: `strike_x`
/// positive is right of centre (draw spin), `top` positive is above (topspin).
pub fn spin_point(strike_x: f32, top: f32) -> Spin {
    let side = -strike_x;
    if side * side + top * top < 0.15 * 0.15 {
        return Spin::NONE;
    }
    // Preserve the drag angle when the finger moves off the ball.
    let radius = (side * side + top * top).sqrt().max(1.0);
    let round = |v: f32| (v / radius * 100.0).round() / 100.0;
    Spin { top: round(top), side: round(side) }
}

fn spin_ball(c: &mut Canvas, ball: Circle, spin: Spin, lie: Option<(Surface, f32)>) {
    let (cx, cy, r) = (ball.cx, ball.cy, ball.r - 0.5);
    c.ellipse((cx, cy + 2.0), r, r, SHADOW, 0.35);
    c.ellipse((cx, cy), r, r, INK, 1.0);
    c.ellipse((cx, cy), r - 1.0, r - 1.0, CREAM_DARK, 1.0);
    c.ellipse((cx - 0.5, cy - 1.0), r - 2.0, r - 2.0, WHITE, 1.0);
    for (x, y) in [(0, -6), (0, 6), (-6, 0), (6, 0)] {
        c.rect(cx as i32 + x, cy as i32 + y, 1, 1, CREAM_DARK);
    }
    if let Some((surface, tilt_deg)) = lie {
        lie_patch(c, ball, surface, tilt_deg);
    }
    let spin = spin.on_ball();
    // The dot is the strike point: right of centre draws the ball left.
    let point = (cx - spin.side * SPIN_POINT_RADIUS, cy - spin.top * SPIN_POINT_RADIUS);
    c.ellipse(point, 2.5, 2.5, INK, 1.0);
    c.ellipse(point, 1.5, 1.5, RED, 1.0);
}

/// Ground of each lie, drawn over the foot of the spin ball as seen from
/// behind it: how deep the ball sits (fraction of its height), how ragged
/// the top edge is, and the ramp from the lit top row to the shaded bottom.
struct LieLook {
    depth: f32,
    blades: &'static [i32],
    colors: [crate::Rgba; 3],
    /// Pixels the ground sits below the ball (a teed-up ball).
    gap: i32,
}

fn lie_look(surface: Surface) -> Option<LieLook> {
    const FLAT: &[i32] = &[0];
    const CUT: &[i32] = &[0, 1, 0, 0, 1, 0, 1, 0];
    const ROUGH: &[i32] = &[0, 2, 1, 3, 0, 1, 2, 0, 3, 1];
    const THICK: &[i32] = &[1, 4, 2, 5, 0, 3, 5, 1, 4, 2, 0, 3];
    let look = |depth, blades, colors, gap| Some(LieLook { depth, blades, colors, gap });
    match surface {
        Surface::Tee => look(0.0, CUT, [GRASS[5], GRASS[4], GRASS[3]], 3),
        Surface::Fairway => look(0.08, CUT, [GRASS[5], GRASS[4], GRASS[3]], 0),
        Surface::SecondCut => look(0.14, CUT, [GRASS[4], GRASS[3], GRASS[2]], 0),
        Surface::Fringe => look(0.08, CUT, [PUTTING[3], PUTTING[2], PUTTING[1]], 0),
        Surface::Green => look(0.04, FLAT, [PUTTING[4], PUTTING[3], PUTTING[2]], 0),
        Surface::Rough => look(0.24, ROUGH, [GRASS[4], GRASS[3], GRASS[2]], 0),
        Surface::ThickRough => look(0.42, THICK, [GRASS[3], GRASS[2], GRASS[1]], 0),
        Surface::Sand => look(0.3, FLAT, [SAND[4], SAND[3], SAND[2]], 0),
        Surface::Water | Surface::OutOfBounds => None,
    }
}

/// The lie under the spin ball: a patch of the surface over the ball's foot,
/// tilted with the cross slope (exaggerated so a few degrees read).
fn lie_patch(c: &mut Canvas, ball: Circle, surface: Surface, tilt_deg: f32) {
    let Some(look) = lie_look(surface) else { return };
    let (cx, cy, r) = (ball.cx, ball.cy, ball.r - 0.5);
    let bottom = (cy + r).round() as i32;
    let ground = bottom + look.gap - (look.depth * 2.0 * r).round() as i32;
    // Ball above the feet: ground rises toward the ball, right of a
    // right-handed player seen from behind.
    let rise = (tilt_deg * 1.5).clamp(-18.0, 18.0) / 57.3;
    let half = r.round() as i32 + 3;
    let base = bottom + look.gap + 1;
    let x0 = cx.floor() as i32;
    if look.gap > 0 {
        // A peg between the ball and the ground.
        c.rect(x0 - 1, bottom, 2, look.gap, crate::palette::DIRT[4]);
        c.rect(x0, bottom, 1, look.gap, crate::palette::DIRT[3]);
    }
    // Round the ends of the patch so it reads as a tuft, not a box.
    const ROUND: [i32; 3] = [3, 1, 0];
    for dx in -half..=half {
        let x = x0 + dx;
        let corner = ROUND.get((half - dx.abs()) as usize).copied().unwrap_or(0);
        let blade = look.blades[(dx + half) as usize % look.blades.len()];
        let top = ground - (rise * dx as f32).round() as i32 - blade + corner;
        let floor = base - corner;
        for y in top..=floor {
            let row = y - top;
            let color = if y == floor || dx.abs() == half {
                INK
            } else if row == 0 {
                look.colors[0]
            } else if row >= 3 && (x + y) % 2 == 0 {
                look.colors[2]
            } else {
                look.colors[1]
            };
            c.set(x, y, color);
        }
    }
}

/// Rounded cream panel with a soft drop shadow.
pub fn panel(c: &mut Canvas, x: i32, y: i32, w: i32, h: i32) {
    c.rect_blend(x + 1, y + 2, w, h, SHADOW, 0.35);
    c.rect(x + 1, y, w - 2, h, INK);
    c.rect(x, y + 1, w, h - 2, INK);
    c.rect(x + 1, y + 1, w - 2, h - 2, CREAM);
    c.rect(x + 2, y + h - 3, w - 4, 1, CREAM_DARK);
}

fn arrow(c: &mut Canvas, cx: f32, cy: f32, dx: f32, dy: f32, len: f32) {
    let (tx, ty) = (cx + dx * len, cy + dy * len);
    c.line((cx - dx * len, cy - dy * len), (tx, ty), RED);
    c.line((cx - dx * len, cy - dy * len + 1.0), (tx, ty + 1.0), RED);
    let (px, py) = (-dy, dx);
    for side in [1.0, -1.0] {
        c.line((tx, ty), (tx - dx * 3.5 + px * 3.0 * side, ty - dy * 3.5 + py * 3.0 * side), RED);
    }
}

fn power_color(t: f32) -> crate::Rgba {
    if t < 0.5 { mix(GRASS[4], YELLOW, t * 2.0) } else { mix(YELLOW, RED, (t - 0.5) * 2.0) }
}

pub(crate) fn sound_button(c: &mut Canvas, r: Rect, muted: bool) {
    panel(c, r.x, r.y, r.w, r.h);
    let (x, y) = (r.x + 5, r.y + 12);
    c.rect(x, y - 2, 4, 5, INK);
    c.rect(x + 3, y - 3, 2, 7, INK);
    c.rect(x + 5, y - 5, 2, 11, INK);
    if muted {
        c.line(((x + 10) as f32, (y - 2) as f32), ((x + 14) as f32, (y + 2) as f32), RED);
        c.line(((x + 10) as f32, (y + 2) as f32), ((x + 14) as f32, (y - 2) as f32), RED);
    } else {
        c.rect(x + 9, y - 1, 1, 3, INK);
        c.rect(x + 10, y - 3, 1, 2, INK);
        c.rect(x + 10, y + 2, 1, 2, INK);
        c.rect(x + 12, y - 3, 1, 7, INK);
        c.rect(x + 11, y - 4, 1, 1, INK);
        c.rect(x + 11, y + 4, 1, 1, INK);
    }
}

/// Round SWING button; its label follows the meter stage.
fn swing_button(c: &mut Canvas, b: Circle, ui: &State<'_>, enabled: bool) {
    // Slightly under the hit radius so the pixel circle has no cardinal nubs.
    let (cx, cy, r) = (b.cx, b.cy, b.r - 0.4);
    let active = ui.meter.is_some();
    c.ellipse((cx, cy + 2.0), r, r, SHADOW, 0.35);
    c.ellipse((cx, cy + if active { 1.0 } else { 0.0 }), r, r, INK, 1.0);
    c.ellipse((cx, cy + if active { 1.0 } else { 0.0 }), r - 1.0, r - 1.0, if active { YELLOW } else { CREAM }, 1.0);
    let label = match ui.meter.map(|m| m.stage) {
        None if ui.putting => "PUTT",
        None => "SWING",
        Some(Stage::Rising | Stage::Falling) => "POWER",
        Some(Stage::Locked { .. }) => "HIT!",
    };
    let lw = font::width(label, 1);
    let col = if enabled { INK } else { CREAM_DARK };
    font::draw(c, (cx - lw as f32 / 2.0) as i32, (cy - 2.0) as i32 + active as i32, label, col, 1);
}

/// The three-tap meter: power grows right from the sweet line (0); the
/// accuracy zone sits around the line; a notch marks the power that reaches
/// the target ring.
fn meter(c: &mut Canvas, r: Rect, ui: &State<'_>) {
    // Putts have no accuracy phase, so power uses the whole track.
    let zone = if ui.putting { 0.0 } else { ui.window.zone };
    let span = 1.0 + zone;
    let x_of = |v: f32| r.x + ((v + zone) / span * r.w as f32).round() as i32;
    panel(c, r.x - 4, r.y - 4, r.w + 8, r.h + 8);
    c.rect(r.x, r.y, r.w, r.h, CREAM_DARK);
    if !ui.putting {
        // Accuracy zone and sweet band.
        let (z0, z1) = (x_of(-zone), x_of(zone));
        c.rect(z0, r.y, z1 - z0, r.h, mix(CREAM_DARK, YELLOW, 0.45));
        let (s0, s1) = (x_of(-ui.window.sweet), x_of(ui.window.sweet));
        c.rect(s0, r.y, (s1 - s0).max(1), r.h, GRASS[4]);
    }
    // Power fill. Before the swing, a faint fill shows how far the cursor
    // needs to travel for the target.
    let (fill_to, fade) = match ui.meter {
        Some(m) => (m.power().unwrap_or(m.cursor.max(0.0)), if m.power().is_some() { 0.35 } else { 0.0 }),
        None => (ui.target_power, 0.6),
    };
    let (a, b) = (x_of(0.0), x_of(fill_to));
    for x in a..b {
        let col = power_color((x - a) as f32 / (x_of(1.0) - a).max(1) as f32);
        c.rect(x, r.y + 2, 1, r.h - 4, mix(col, CREAM, fade));
    }
    for k in 1..4 {
        c.rect(x_of(k as f32 / 4.0), r.y + r.h - 3, 1, 3, INK);
    }
    if !ui.putting {
        // Sweet line.
        c.rect(x_of(0.0), r.y - 1, 1, r.h + 2, WHITE);
    }
    // Target notch: a little ink triangle above the track.
    let tx = x_of(ui.target_power);
    for k in 0..3 {
        c.rect(tx - k, r.y - 2 - k, 1 + 2 * k, 1, INK);
    }
    c.rect(tx, r.y, 1, r.h, INK);
    // Cursor.
    if let Some(m) = ui.meter {
        let x = x_of(m.cursor.clamp(-zone, 1.0));
        c.rect(x - 1, r.y - 2, 3, r.h + 4, INK);
        c.rect(x, r.y - 1, 1, r.h + 2, WHITE);
    }
}

/// One entry in the hole card's lie line: the surface swatch or a stance slope.
enum LieItem {
    Surface(Cow<'static, str>, crate::Rgba),
    Slope(&'static str, i32),
}

impl LieItem {
    fn width(&self) -> i32 {
        match self {
            LieItem::Surface(label, _) => 11 + font::width(label, 1),
            LieItem::Slope(label, _) => 11 + font::width(label, 1),
        }
    }

    fn draw(&self, c: &mut Canvas, x: i32, y: i32) {
        match self {
            LieItem::Surface(label, color) => {
                c.rect(x, y, 7, 6, INK);
                c.rect(x + 1, y + 1, 5, 4, *color);
                font::draw(c, x + 11, y + 1, label, INK, 1);
            }
            LieItem::Slope(label, rise) => {
                c.line((x as f32, (y + 3 + rise) as f32), ((x + 7) as f32, (y + 3 - rise) as f32), GRASS[2]);
                c.rect(x + 3, y, 2, 2, INK);
                font::draw(c, x + 11, y + 1, label, INK, 1);
            }
        }
    }
}

/// The lie under the ball (with the rough's distance cost or the green's
/// speed) and any noticeable stance slopes, for the hole card.
fn lie_items(surface: Surface, green_speed: Option<f32>, slope_rows: [Option<(&'static str, i32)>; 2]) -> Vec<LieItem> {
    let (name, color) = match surface {
        Surface::Tee => ("TEE", GRASS[4]),
        Surface::Fairway => ("FAIRWAY", GRASS[3]),
        Surface::Rough => ("ROUGH", GRASS[2]),
        Surface::Fringe => ("FRINGE", PUTTING[1]),
        Surface::SecondCut => ("SECOND CUT", GRASS[3]),
        Surface::ThickRough => ("THICK ROUGH", GRASS[1]),
        Surface::Green => ("GREEN", PUTTING[3]),
        Surface::Sand => ("BUNKER", SAND[3]),
        Surface::Water => ("WATER", WATER[2]),
        Surface::OutOfBounds => ("OUT OF BOUNDS", FOREST[2]),
    };
    let label = if matches!(surface, Surface::SecondCut | Surface::Rough | Surface::ThickRough) {
        let penalty = ((1.0 - surface.lie(0.0).distance) * 100.0).round() as u32;
        Cow::Owned(format!("{name} -{penalty}%"))
    } else if let Some(speed) = green_speed {
        Cow::Owned(format!("{name} {speed:.1}"))
    } else {
        Cow::Borrowed(name)
    };
    let mut items = vec![LieItem::Surface(label, color)];
    items.extend(slope_rows.into_iter().flatten().map(|(label, rise)| LieItem::Slope(label, rise)));
    items
}

/// Flow lie items into lines no wider than `max` (at least one item a line).
fn flow(items: &[LieItem], max: i32) -> Vec<(i32, std::ops::Range<usize>)> {
    let mut lines: Vec<(i32, std::ops::Range<usize>)> = Vec::new();
    for (i, item) in items.iter().enumerate() {
        let w = item.width();
        match lines.last_mut() {
            Some((lw, range)) if *lw + 6 + w <= max => {
                *lw += 6 + w;
                range.end = i + 1;
            }
            _ => lines.push((w, i..i + 1)),
        }
    }
    lines
}

pub(crate) const RELIEF_COLORS: [crate::Rgba; 3] = [PUTTING[3], YELLOW, CREAM_DARK];

pub struct ReliefLayout {
    pub panel: Rect,
    pub choices: [Rect; 3],
    pub sound: Rect,
}

pub fn relief_layout(w: usize, h: usize) -> ReliefLayout {
    let wide = w >= 288 && w > h;
    let width = if wide { 276 } else { 134 };
    let height = if wide { 65 } else { 113 };
    let panel = Rect { x: (w as i32 - width) / 2, y: h as i32 - height - 6, w: width, h: height };
    let choices = std::array::from_fn(|i| {
        let i = i as i32;
        Rect {
            x: panel.x + 6 + if wide { 88 * i } else { 0 },
            y: panel.y + 29 + if wide { 0 } else { 23 * i },
            w: if wide { 86 } else { 122 },
            h: 22,
        }
    });
    let sound = Rect { x: panel.x + panel.w - 29, y: panel.y + 3, w: 26, h: 24 };
    ReliefLayout { panel, choices, sound }
}

fn draw_relief(c: &mut Canvas, options: ReliefOptions, ui: &State<'_>, show_sound: bool) {
    let lay = relief_layout(c.w, c.h);
    let r = lay.panel;
    panel(c, r.x, r.y, r.w, r.h);
    let title = match options.reason {
        ReliefReason::Water => "WATER RELIEF",
        ReliefReason::Unplayable => "UNPLAYABLE",
        ReliefReason::OutOfBounds => "OUT OF BOUNDS",
    };
    font::draw(c, r.x + 8, r.y + 7, title, INK, 1);
    font::draw(c, r.x + 8, r.y + 17, "+1 STROKE", GRASS[2], 1);
    if show_sound {
        sound_button(c, lay.sound, ui.muted);
    }
    let labels = ["DROP BESIDE", "BACK ON LINE", "REPLAY"];
    let enabled = [options.beside.is_some(), options.line.is_some(), true];
    for (i, button) in lay.choices.into_iter().enumerate() {
        let Rect { x, y, w, h } = button;
        let color = if enabled[i] { RELIEF_COLORS[i] } else { CREAM_DARK };
        c.rect(x, y, w, h, INK);
        c.rect(x + 1, y + 1, w - 2, h - 2, CREAM);
        c.rect(x + 3, y + 4, 12, 14, color);
        font::draw(c, x + 7, y + 8, &format!("{}", i + 1), INK, 1);
        let ink = if enabled[i] { INK } else { GRASS[1] };
        font::draw(c, x + 18, y + 8, labels[i], ink, 1);
    }
    if options.line.is_some() {
        let hint = if ui.touch { "DRAG MARKER 2" } else { "DRAG 2 OR USE W/S" };
        font::draw(c, r.x + 8, r.y + r.h - 10, hint, GRASS[2], 1);
    }
}

fn full_card_width(name: &str, info: &str) -> i32 {
    font::width(name, 2).max(font::width(info, 1)) + 14
}

/// Clear space between the wide top cards, above the swing hint.
pub(crate) fn top_card_gap(world: &World, width: i32) -> Option<(i32, i32)> {
    let info = format!("PAR {}  SHOT {}  PIN {}Y", world.hole.par, world.strokes, yards(world.ball.pos.dist_xy(world.hole.cup)));
    let hole_card = full_card_width(&world.hole.name.to_uppercase(), &info);
    (hole_card + WIND_W + 18 <= width).then_some((6 + hole_card + 2, width - WIND_W - 6))
}

fn draw_pouch(c: &mut Canvas, lay: Layout, ui: &State<'_>) {
    if ui.phase != Phase::Aiming || ui.meter.is_some() {
        return;
    }
    for (i, (slot, item)) in lay.pouch.into_iter().zip(ui.pouch.iter()).enumerate() {
        panel(c, slot.x, slot.y, slot.w, slot.h);
        if ui.pouch_focus == Some(i) {
            c.rect(slot.x + 2, slot.y + 2, slot.w - 4, slot.h - 5, SAND[3]);
        }
        let x = slot.x + if ui.touch { 14 } else { 11 };
        crate::run::icon(c, &item.id, x, slot.y + 11);
        if item.unavailable.is_some() {
            c.rect_blend(x - 5, slot.y + 6, 11, 11, SAND[4], 0.6);
        }
        if !ui.touch {
            font::draw(c, slot.x + 19, slot.y + 9, ["J", "K"][i], INK, 1);
        }
    }
    if let Some((i, item)) = ui.pouch_focus.and_then(|i| ui.pouch.get(i).map(|item| (i, item))) {
        let slot = lay.pouch[0];
        let name = item.name.to_uppercase();
        let info = item.unavailable.unwrap_or(&item.description).to_uppercase();
        let confirm = if item.unavailable.is_some() {
            ""
        } else if ui.touch {
            "TAP AGAIN TO USE"
        } else {
            ["J OR CLICK TO USE", "K OR CLICK TO USE"][i]
        };
        let width = [name.as_str(), info.as_str(), confirm].into_iter()
            .map(|label| font::width(label, 1)).max().unwrap_or(0) + 12;
        let height = if confirm.is_empty() { 22 } else { 31 };
        let y = slot.y - height - 3;
        panel(c, slot.x, y, width, height);
        font::draw(c, slot.x + 6, y + 4, &name, INK, 1);
        font::draw(c, slot.x + 6, y + 12, &info, INK, 1);
        font::draw(c, slot.x + 6, y + 21, confirm, GRASS[2], 1);
    } else if let Some(effect) = ui.active_item {
        let x = 6 + ui.pouch.len() as i32 * 31;
        let label = crate::run::active_item_label(effect);
        let y = lay.pouch[0].y - 18;
        panel(c, x, y, font::width(label, 1) + 12, 15);
        font::draw(c, x + 6, y + 5, label, GRASS[2], 1);
    }
}

pub(crate) fn draw(c: &mut Canvas, ui: &State<'_>, show_sound: bool) {
    let w = c.w as i32;
    let lay = layout(c.w, c.h, &ui.club, ui.can_spin && !ui.putting, ui.touch);
    if show_sound && ui.relief.is_none() {
        sound_button(c, lay.sound, ui.muted);
    }

    // Narrow screens get compact cards so the hole card and wind never overlap.
    let name = ui.name.to_uppercase();
    let info = format!("PAR {}  SHOT {}  PIN {}Y", ui.par, ui.strokes, ui.pin);
    let full_w = full_card_width(&name, &info);
    let compact = full_w + WIND_W + 18 > w;
    let wind_w = if compact { 44 } else { WIND_W };
    let modifier_h = if ui.modifier.is_some() { 10 } else { 0 };
    // The lie line flows into the space left of the wind card.
    let lie = ui.lie.filter(|_| ui.phase != Phase::Holed)
        .map(|surface| lie_items(surface, ui.green_speed, ui.slope_rows))
        .unwrap_or_default();
    let lie_max = w - wind_w - 18 - 14;
    let lie_lines = flow(&lie, lie_max);
    let lie_w = lie_lines.iter().map(|(lw, _)| *lw).max().unwrap_or(0) + 14;
    let card_h = CARD_H + modifier_h + 10 * lie_lines.len() as i32;
    if compact {
        let max_info_w = w - 44 - 18 - 14;
        let info = if font::width(&info, 1) <= max_info_w {
            info
        } else {
            format!("PAR {} SHOT {} {}Y", ui.par, ui.strokes, ui.pin)
        };
        panel(c, 6, 6, (font::width(&name, 1).max(font::width(&info, 1)) + 14).max(lie_w), card_h);
        font::draw(c, 13, 12, &name, INK, 1);
        font::draw(c, 13, 23, &info, GRASS[2], 1);
    } else {
        panel(c, 6, 6, full_w.max(lie_w), card_h);
        font::draw(c, 13, 11, &name, INK, 2);
        font::draw(c, 13, 26, &info, GRASS[2], 1);
    }

    let extra_y = 6 + CARD_H - 2;
    if let Some(modifier) = ui.modifier {
        let label = modifier.name().to_uppercase();
        c.rect(12, extra_y - 2, font::width(&label, 1) + 3, 9, SAND[3]);
        font::draw(c, 13, extra_y, &label, INK, 1);
    }
    for (line, (_, range)) in lie_lines.iter().enumerate() {
        let mut x = 13;
        let y = extra_y + modifier_h + 10 * line as i32 - 1;
        for item in &lie[range.clone()] {
            item.draw(c, x, y);
            x += item.width() + 6;
        }
    }

    let (wx, wy) = (ui.wind.x, ui.wind.y);
    let strength = ui.wind.len_xy();
    let (x0, y0) = (w - wind_w - 6, 6);
    panel(c, x0, y0, wind_w, CARD_H);
    font::draw(c, x0 + 7, y0 + 6, "WIND", INK, 1);
    if compact {
        font::draw(c, x0 + 7, y0 + 18, &format!("{strength:.1}"), INK, 1);
    } else {
        font::draw(c, x0 + 7, y0 + 18, &format!("{strength:.1}"), INK, 2);
    }
    if strength > 0.05 {
        let l = (wx * wx + wy * wy).sqrt();
        let len = 4.0 + 5.0 * (strength / 1.5).min(1.0);
        let len = if compact { len.min(6.0) } else { len };
        arrow(c, (x0 + wind_w - 16) as f32, (y0 + 16) as f32, wx / l, wy / l, len);
    }

    if let Some(options) = ui.relief {
        draw_relief(c, options, ui, show_sound);
        return;
    }

    if ui.can_declare_unplayable {
        let r = lay.unplayable;
        panel(c, r.x, r.y, r.w, r.h);
        let label = if ui.touch { "UNPLAYABLE" } else { "U UNPLAYABLE" };
        font::draw(c, r.x + (r.w - font::width(label, 1)) / 2, r.y + 9, label, INK, 1);
    }

    if ui.phase != Phase::Holed {
        // Club card (bottom-left): the upper half (▲) clubs up, the lower half (▼) down.
        let club = ui.club.to_uppercase();
        let r = lay.club;
        panel(c, r.x, r.y, r.w, r.h);
        if let Some(split) = lay.club_wrap {
            let (first_y, last_y) = if lay.club_scale == 1 { (8, 18) } else { (4, 16) };
            font::draw(c, r.x + 7, r.y + first_y, &club[..split], INK, lay.club_scale);
            font::draw(c, r.x + 7, r.y + last_y, &club[split + 1..], INK, lay.club_scale);
            if ui.auto_club {
                font::draw(c, r.x + r.w - 19, r.y + 13, "AUTO", GRASS[2], 1);
            }
        } else {
            font::draw(c, r.x + 7, r.y + 6, "CLUB", GRASS[2], 1);
            if ui.auto_club {
                let x = r.x + r.w - 14 - font::width("AUTO", 1);
                font::draw(c, x, r.y + 6, "AUTO", GRASS[2], 1);
            }
            let y = if lay.club_scale == 1 { 16 } else { 15 };
            let club = crate::round::fit_name(&club, r.w - 19, lay.club_scale);
            font::draw(c, r.x + 7, r.y + y, &club, INK, lay.club_scale);
        }
        let ax = r.x + r.w - 10;
        for k in 0..3 {
            c.rect(ax + 1 - k, r.y + 8 + k, 1 + 2 * k, 1, INK);
            c.rect(ax + 1 - k, r.y + 22 - k, 1 + 2 * k, 1, INK);
        }

        if let Some(ball) = lay.spin.filter(|_| ui.phase == Phase::Aiming) {
            spin_ball(c, ball, ui.spin, ui.lie.map(|surface| (surface, ui.lie_tilt_deg)));
        }
        if let Some(shots) = lay.shot_buttons.filter(|_| ui.phase == Phase::Aiming && ui.meter.is_none()) {
            shot_buttons(c, shots, ui.shot_type);
        }

        // Swing button (bottom-right).
        swing_button(c, lay.swing, ui, ui.phase == Phase::Aiming);

        // Swing meter: idle while aiming, showing the power the target needs.
        if ui.meter.is_some() || ui.phase == Phase::Aiming {
            meter(c, lay.meter, ui);
        }

    }

    draw_pouch(c, lay, ui);

    // Toast.
    if let Some(msg) = &ui.toast {
        let msg = msg.to_uppercase();
        let scale = if font::width(&msg, 3) + 30 <= w { 3 } else { 2 };
        let tw = font::width(&msg, scale);
        let (tx, ty) = ((w - tw) / 2, 54);
        panel(c, tx - 10, ty - 8, tw + 20, 5 * scale + 16);
        font::draw_shadowed(c, tx, ty, &msg, RED, CREAM_DARK, scale);
    }

    // Hint under the top cards: the meter's next step while swinging,
    // otherwise first-shot help.
    let hint = match (ui.phase, ui.meter.map(|m| m.stage), ui.touch) {
        (Phase::Holed, _, _) => None,
        (_, Some(Stage::Rising | Stage::Falling), true) => Some("TAP AT THE NOTCH FOR POWER"),
        (_, Some(Stage::Rising | Stage::Falling), false) => Some("SPACE AT THE NOTCH FOR POWER"),
        (_, Some(Stage::Locked { .. }), true) => Some("TAP ON THE WHITE LINE"),
        (_, Some(Stage::Locked { .. }), false) => Some("SPACE ON THE WHITE LINE"),
        (_, None, true) if ui.help => Some("TAP TARGET  THEN SWING"),
        (_, None, false) if ui.help && w < 164 => Some("< > AIM   SPACE SWING"),
        (_, None, false) if ui.help => Some("< > AIM  W S DIST  ^ V CLUB  SPACE SWING"),
        _ => None,
    };
    if let Some(hint) = hint {
        let hw = font::width(hint, 1);
        let (hx, mut hy) = ((w - hw) / 2, 6 + card_h + 8);
        // Drop below the portrait sound button rather than cover it.
        let s = lay.sound;
        if show_sound && hx + hw + 5 > s.x && hy - 4 < s.y + s.h + 2 && hy + 9 > s.y {
            hy = s.y + s.h + 6;
        }
        panel(c, hx - 5, hy - 4, hw + 10, 13);
        font::draw(c, hx, hy, hint, INK, 1);
    }
}
