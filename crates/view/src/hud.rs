//! In-canvas HUD: pixel font on cream panels, so screenshots include it.
//! Layout adapts to the canvas size; `layout()` exposes the touch targets so
//! the game hit-tests exactly what is drawn.

use crate::font;
use crate::palette::{CREAM, CREAM_DARK, GRASS, INK, RED, SHADOW, YELLOW, mix};
use crate::raster::Canvas;
use crate::Ui;
use golf_sim::{Phase, World};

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
}

const CARD_H: i32 = 31;

pub fn layout(w: usize, h: usize, ui: &Ui) -> Layout {
    let (w, h) = (w as i32, h as i32);
    let club = ui.club.to_uppercase();
    let cw = font::width(&club, 2).max(30) + 26;
    Layout {
        swing: Circle { cx: (w - 30) as f32 + 0.5, cy: (h - 30) as f32 + 0.5, r: 22.0 },
        club: Rect { x: 6, y: h - CARD_H - 6, w: cw, h: CARD_H },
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

/// Round SWING button; while charging, a power ring fills clockwise from the top.
fn swing_button(c: &mut Canvas, b: Circle, ui: &Ui, enabled: bool) {
    // Slightly under the hit radius so the pixel circle has no cardinal nubs.
    let (cx, cy, r) = (b.cx, b.cy, b.r - 0.4);
    c.ellipse((cx, cy + 2.0), r, r, SHADOW, 0.35);
    c.ellipse((cx, cy), r, r, INK, 1.0);
    c.ellipse((cx, cy), r - 1.0, r - 1.0, if ui.charging { CREAM_DARK } else { CREAM }, 1.0);
    if ui.charging {
        let filled = ui.power * std::f32::consts::TAU;
        for y in (cy - r) as i32..=(cy + r) as i32 {
            for x in (cx - r) as i32..=(cx + r) as i32 {
                let (dx, dy) = (x as f32 + 0.5 - cx, y as f32 + 0.5 - cy);
                let d = (dx * dx + dy * dy).sqrt();
                if d < r - 2.0 && d > r - 7.0 {
                    // Angle clockwise from 12 o'clock.
                    let a = dx.atan2(-dy).rem_euclid(std::f32::consts::TAU);
                    if a <= filled {
                        c.set(x, y, power_color(a / std::f32::consts::TAU));
                    }
                }
            }
        }
    }
    let label = "SWING";
    let lw = font::width(label, 1);
    let col = if enabled { INK } else { CREAM_DARK };
    font::draw(c, (cx - lw as f32 / 2.0) as i32, (cy - 2.0) as i32, label, col, 1);
}

pub fn draw(c: &mut Canvas, world: &World, ui: &Ui) {
    let hole = &world.hole;
    let (w, h) = (c.w as i32, c.h as i32);
    let lay = layout(c.w, c.h, ui);

    // Hole card (top-left) and wind (top-right). Narrow screens (zoomed in)
    // get compact cards so the two never overlap.
    let name = hole.name.to_uppercase();
    let info = format!("HOLE {}  PAR {}  STROKES {}", ui.hole_no, hole.par, world.strokes);
    let full_w = font::width(&name, 2).max(font::width(&info, 1)) + 14;
    let compact = full_w + 60 + 18 > w;
    let wind_w = if compact {
        let info = format!("PAR {}  SHOT {}", hole.par, world.strokes);
        panel(c, 6, 6, font::width(&name, 1).max(font::width(&info, 1)) + 14, CARD_H);
        font::draw(c, 13, 12, &name, INK, 1);
        font::draw(c, 13, 23, &info, GRASS[2], 1);
        44
    } else {
        panel(c, 6, 6, full_w, CARD_H);
        font::draw(c, 13, 11, &name, INK, 2);
        font::draw(c, 13, 26, &info, GRASS[2], 1);
        60
    };

    let (wx, wy) = (world.wind.x, world.wind.y);
    let strength = world.wind.len_xy();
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

    // Club card (bottom-left): tap to change club.
    let club = ui.club.to_uppercase();
    let r = lay.club;
    panel(c, r.x, r.y, r.w, r.h);
    font::draw(c, r.x + 7, r.y + 6, "CLUB", GRASS[2], 1);
    font::draw(c, r.x + 7, r.y + 15, &club, INK, 2);
    let ax = r.x + r.w - 10;
    for k in 0..3 {
        c.rect(ax + 1 - k, r.y + 8 + k, 1 + 2 * k, 1, INK);
        c.rect(ax + 1 - k, r.y + 22 - k, 1 + 2 * k, 1, INK);
    }

    // Swing button (bottom-right).
    swing_button(c, lay.swing, ui, world.phase == Phase::Aiming);

    // Power meter between the two cards, when there's room.
    let room = (lay.swing.cx - lay.swing.r) as i32 - (r.x + r.w) - 16;
    if ui.charging && room >= 40 {
        let (bw, bh) = (room.min(130), 10);
        let bx = r.x + r.w + 8 + (room - bw) / 2;
        let by = h - 24;
        panel(c, bx - 4, by - 4, bw + 8, bh + 8);
        c.rect(bx, by, bw, bh, CREAM_DARK);
        let fill = (ui.power * bw as f32) as i32;
        for x in 0..fill {
            let col = power_color(x as f32 / bw as f32);
            c.rect(bx + x, by, 1, bh, col);
            c.set(bx + x, by + 1, mix(col, CREAM, 0.5));
        }
        for k in 1..4 {
            c.rect(bx + bw * k / 4, by + bh - 3, 1, 3, INK);
        }
    }

    // Toast.
    if let Some(msg) = &ui.toast {
        let msg = msg.to_uppercase();
        let scale = if font::width(&msg, 3) + 30 <= w { 3 } else { 2 };
        let tw = font::width(&msg, scale);
        let (tx, ty) = ((w - tw) / 2, 54);
        panel(c, tx - 10, ty - 8, tw + 20, 5 * scale + 16);
        font::draw_shadowed(c, tx, ty, &msg, RED, CREAM_DARK, scale);
    }

    // Hint: bottom centre when there's room between the cards, else under the top cards.
    let hint = match (world.phase == Phase::Holed, ui.touch) {
        (true, true) => Some("TAP FOR NEXT HOLE"),
        (true, false) => Some("ENTER NEXT HOLE   R PLAY AGAIN"),
        (false, true) if ui.help => Some("TAP AIM  DRAG RING  HOLD SWING"),
        (false, false) if ui.help => Some("< > AIM   ^ V CLUB   SPACE SWING"),
        _ => None,
    };
    if let Some(hint) = hint
        && !ui.charging
    {
        let hw = font::width(hint, 1);
        let (hx, hy) = if hw + 8 <= room { (r.x + r.w + 8 + (room - hw) / 2, h - 19) } else { ((w - hw) / 2, 6 + CARD_H + 8) };
        panel(c, hx - 5, hy - 4, hw + 10, 13);
        font::draw(c, hx, hy, hint, INK, 1);
    }
}
