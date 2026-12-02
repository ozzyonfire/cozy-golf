//! The stamp book and the receipt on the run end card.

use golf_sim::stamps::{Stamp, StampBook};

use crate::art::Art;
use crate::hud::{Rect, panel};
use crate::palette::{CREAM, CREAM_DARK, GRASS, INK, SAND, SHADOW, YELLOW, mix};
use crate::{Canvas, Rgba, round};

fn layout(w: usize, h: usize) -> (Rect, Rect, i32, i32) {
    let (w, h) = (w as i32, h as i32);
    let columns = if w >= 284 { 4 } else { 2 };
    let rows = Stamp::ALL.len().div_ceil(columns as usize) as i32;
    let cell_h = ((h - 87) / rows).clamp(39, 68);
    let page_w = (w - 10).min(if columns == 4 { 374 } else { 218 });
    let page_h = 45 + rows * cell_h + 5;
    let page = Rect { x: (w - page_w) / 2, y: ((h - page_h - 39) / 2).max(0), w: page_w, h: page_h };
    let back = Rect { x: (w - 116) / 2, y: page.y + page.h + 6, w: 116, h: 29 };
    (page, back, columns, cell_h)
}

pub fn back_button(w: usize, h: usize) -> Rect {
    layout(w, h).1
}

fn border(c: &mut Canvas, r: Rect, color: Rgba) {
    c.rect(r.x + 2, r.y, r.w - 4, 1, color);
    c.rect(r.x + 2, r.y + r.h - 1, r.w - 4, 1, color);
    c.rect(r.x, r.y + 2, 1, r.h - 4, color);
    c.rect(r.x + r.w - 1, r.y + 2, 1, r.h - 4, color);
    for x in [r.x + 1, r.x + r.w - 2] {
        c.set(x, r.y + 1, color);
        c.set(x, r.y + r.h - 2, color);
    }
}

fn mark(c: &mut Canvas, stamp: Stamp, x: i32, y: i32, scale: i32, earned: bool) {
    let Some(sprite) = Art::get().get_sprite(stamp.icon()) else { return };
    for (i, color) in sprite.px.iter().enumerate() {
        if let Some(color) = color
            && (earned || *color == INK)
        {
            let sx = (i % sprite.w) as i32 - sprite.ax;
            let sy = (i / sprite.w) as i32 - sprite.ay;
            c.rect(x + sx * scale, y + sy * scale, scale, scale, if earned { *color } else { CREAM_DARK });
        }
    }
}

pub(crate) fn draw(c: &mut Canvas, book: &StampBook) {
    let (page, back, columns, cell_h) = layout(c.w, c.h);
    c.rect_blend(0, 0, c.w as i32, c.h as i32, SHADOW, 0.53);
    panel(c, page.x, page.y, page.w, page.h);
    round::centered(c, page, page.y + 8, "STAMP BOOK", GRASS[0], 2);
    let count = format!("ACORN TRAIL  /  {} OF {}", book.earned.len(), Stamp::ALL.len());
    round::centered(c, page, page.y + 23, &count, INK, 1);

    let progress = if book.highest_rung_finished > 0 || book.earned.contains(&Stamp::Trail) {
        format!("HIGHEST RUNG FINISHED  {}", book.highest_rung_finished)
    } else {
        "FINISH THE TRAIL TO UNLOCK RUNGS".into()
    };
    c.rect(page.x + 8, page.y + 32, page.w - 16, 11, SAND[4]);
    round::centered(c, page, page.y + 35, &progress, GRASS[0], 1);

    let cell_w = (page.w - 12) / columns;
    let scale = if cell_h >= 51 { 2 } else { 1 };
    let title_y = if scale == 2 { (cell_h - 23).min(39) } else { 17 };
    let muted_ink = mix(INK, CREAM_DARK, 0.36);
    for (i, stamp) in Stamp::ALL.into_iter().enumerate() {
        let i = i as i32;
        let r = Rect {
            x: page.x + 6 + i % columns * cell_w + 2,
            y: page.y + 45 + i / columns * cell_h + 2,
            w: cell_w - 4,
            h: cell_h - 4,
        };
        let earned = book.earned.contains(&stamp);
        if earned {
            c.rect(r.x + 1, r.y + 1, r.w - 2, r.h - 2, SAND[4]);
        }
        border(c, r, if earned { SAND[1] } else { CREAM_DARK });
        mark(c, stamp, r.x + r.w / 2, r.y + title_y / 2, scale, earned);
        round::centered(c, r, r.y + title_y, stamp.title(), if earned { GRASS[0] } else { muted_ink }, 1);
        if !earned {
            for (n, hint) in stamp.hint().into_iter().enumerate() {
                round::centered(c, r, r.y + title_y + 7 + 6 * n as i32, hint, muted_ink, 1);
            }
        } else {
            round::centered(c, r, r.y + title_y + 9, "EARNED", GRASS[1], 1);
        }
    }
    round::action(c, back, "BACK TO TITLE");
}

pub(crate) fn receipt(c: &mut Canvas, r: Rect, stamps: &[Stamp]) {
    c.rect(r.x + 1, r.y + 1, r.w - 2, r.h - 2, SAND[4]);
    border(c, r, SAND[1]);
    let label = if stamps.len() == 1 { "NEW STAMP" } else { "NEW STAMPS" };
    round::centered(c, r, r.y + 4, label, GRASS[0], 1);
    let center = r.x + r.w / 2;
    let y = r.y + r.h - 8;
    if let [stamp] = stamps {
        let width = crate::font::width(stamp.title(), 1);
        mark(c, *stamp, center - width / 2 - 4, y, 1, true);
        crate::font::draw(c, center - width / 2 + 4, y - 2, stamp.title(), INK, 1);
    } else {
        let start = center - (stamps.len() as i32 - 1) * 6;
        for (i, &stamp) in stamps.iter().enumerate() {
            mark(c, stamp, start + i as i32 * 12, y, 1, true);
        }
    }
    for x in [r.x + 9, r.x + r.w - 10] {
        c.rect(x - 2, r.y + 9, 5, 1, YELLOW);
        c.rect(x, r.y + 7, 1, 5, YELLOW);
    }
    c.set(r.x + 5, r.y + 14, CREAM);
    c.set(r.x + r.w - 6, r.y + 14, CREAM);
}
