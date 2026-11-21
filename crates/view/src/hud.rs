//! In-canvas HUD: pixel font on cream panels, so screenshots include it.

use crate::font;
use crate::palette::{CREAM, CREAM_DARK, GRASS, INK, RED, SHADOW, YELLOW, mix};
use crate::raster::Canvas;
use crate::{H, Ui, W};
use golf_sim::World;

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

pub fn draw(c: &mut Canvas, world: &World, ui: &Ui) {
    let hole = &world.hole;

    // Hole card (top-left).
    let name = hole.name.to_uppercase();
    let info = format!("HOLE {}   PAR {}   STROKES {}", ui.hole_no, hole.par, world.strokes);
    let pw = font::width(&name, 2).max(font::width(&info, 1)) + 14;
    panel(c, 6, 6, pw, 31);
    font::draw(c, 13, 11, &name, INK, 2);
    font::draw(c, 13, 26, &info, GRASS[2], 1);

    // Wind (top-right).
    let (wx, wy) = (world.wind.x, world.wind.y);
    let strength = world.wind.len_xy();
    let (x0, y0) = (W as i32 - 66, 6);
    panel(c, x0, y0, 60, 31);
    font::draw(c, x0 + 7, y0 + 6, "WIND", INK, 1);
    font::draw(c, x0 + 7, y0 + 18, &format!("{strength:.1}"), INK, 2);
    if strength > 0.05 {
        let (sx, sy) = (wx - wy, (wx + wy) * 0.5);
        let l = (sx * sx + sy * sy).sqrt();
        arrow(c, (x0 + 44) as f32, (y0 + 16) as f32, sx / l, sy / l, 4.0 + 5.0 * (strength / 1.5).min(1.0));
    }

    // Club card (bottom-left).
    let club = ui.club.to_uppercase();
    let cw = font::width(&club, 2).max(30) + 26;
    let (cx, cy) = (6, H as i32 - 37);
    panel(c, cx, cy, cw, 31);
    font::draw(c, cx + 7, cy + 6, "CLUB", GRASS[2], 1);
    font::draw(c, cx + 7, cy + 15, &club, INK, 2);
    let ax = cx + cw - 10;
    for k in 0..3 {
        c.rect(ax + 1 - k, cy + 8 + k, 1 + 2 * k, 1, INK);
        c.rect(ax + 1 - k, cy + 22 - k, 1 + 2 * k, 1, INK);
    }

    // Power meter.
    if ui.charging {
        let (bw, bh) = (130, 12);
        let (bx, by) = ((W as i32 - bw) / 2, H as i32 - 28);
        panel(c, bx - 4, by - 4, bw + 8, bh + 8);
        c.rect(bx, by, bw, bh, CREAM_DARK);
        let fill = (ui.power * bw as f32) as i32;
        for x in 0..fill {
            let t = x as f32 / bw as f32;
            let col = if t < 0.5 { mix(GRASS[4], YELLOW, t * 2.0) } else { mix(YELLOW, RED, (t - 0.5) * 2.0) };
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
        let tw = font::width(&msg, 3);
        let (tx, ty) = ((W as i32 - tw) / 2, 52);
        panel(c, tx - 10, ty - 8, tw + 20, 31);
        font::draw_shadowed(c, tx, ty, &msg, RED, CREAM_DARK, 3);
    }

    // Controls hint.
    let hint = if world.phase == golf_sim::Phase::Holed {
        Some("ENTER NEXT HOLE   R PLAY AGAIN")
    } else if ui.help {
        Some("< > AIM   ^ V CLUB   SPACE SWING")
    } else {
        None
    };
    if let Some(hint) = hint {
        let hw = font::width(hint, 1);
        font::draw_shadowed(c, W as i32 - hw - 8, H as i32 - 11, hint, INK, CREAM, 1);
    }
}
