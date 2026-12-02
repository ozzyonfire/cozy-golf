//! Portrait cards and their shared pointer targets.

use golf_sim::content::Caddie;
use golf_sim::stamps::Stamp;

use crate::hud::{Rect, panel};
use crate::palette::{CREAM, CREAM_DARK, GRASS, INK, SAND};
use crate::{Canvas, font, round};

use super::{Layout, copy, description, icon, large_icon};

#[derive(PartialEq, Eq)]
pub(super) struct Card {
    id: String,
    name: String,
    perk: String,
    quirk: String,
    lock: Option<Stamp>,
}

impl From<(&Caddie, Option<Stamp>)> for Card {
    fn from((caddie, lock): (&Caddie, Option<Stamp>)) -> Self {
        Self {
            id: caddie.id.clone(),
            name: caddie.name.to_uppercase(),
            perk: caddie.perk_text.to_uppercase(),
            quirk: caddie.quirk_text.to_uppercase(),
            lock,
        }
    }
}

pub(super) fn layout(w: i32, h: i32, count: usize) -> Layout {
    let wide = w >= 350;
    let card_w = (w - 12).min(if wide { 408 } else { 220 });
    let row_h = if wide { 128 } else { ((h - 51) / 3).clamp(36, 66) };
    let height = 36 + if wide { row_h + 6 } else { 3 * (row_h + 4) + 4 };
    let card = Rect { x: (w - card_w) / 2, y: ((h - height) / 2).max(1), w: card_w, h: height };
    let width = if wide { (card_w - 24) / 3 } else { card_w - 12 };
    let offers = std::array::from_fn(|i| Rect {
        x: card.x + 6 + if wide { i as i32 * (width + 6) } else { 0 },
        y: card.y + 36 + if wide { 0 } else { i as i32 * (row_h + 4) },
        w: width,
        h: row_h,
    });
    Layout { action: None, rest: None, offers, card_count: count, card }
}

pub(super) fn draw(c: &mut Canvas, cards: &[Card], touch: bool) {
    let lay = layout(c.w as i32, c.h as i32, cards.len());
    let r = lay.card;
    panel(c, r.x, r.y, r.w, r.h);
    copy(c, r, r.y + 8, "CHOOSE A CADDIE", 2);
    copy(c, r, r.y + 25, if touch { "TAP A PORTRAIT" } else { "CLICK OR PRESS 1  2  3" }, 1);
    for (index, (&b, card)) in lay.cards().iter().zip(cards).enumerate() {
        let wide = b.h > 100;
        let compact = b.h < 57;
        let art_w = if b.w >= 158 { 48 } else { 34 };
        let portrait = if wide {
            Rect { x: b.x + 4, y: b.y + 4, w: b.w - 8, h: 57 }
        } else {
            Rect { x: b.x + 3, y: b.y + 3, w: art_w - 5, h: b.h - 7 }
        };
        let copy_area = if wide {
            b
        } else {
            Rect { x: b.x + art_w, w: b.w - art_w - 2, ..b }
        };
        panel(c, b.x, b.y, b.w, b.h);
        c.rect(b.x + 2, b.y + 2, b.w - 4, b.h - 5, if card.lock.is_some() { CREAM_DARK } else { CREAM });
        c.rect(portrait.x, portrait.y, portrait.w, portrait.h, if card.lock.is_some() { SAND[3] } else { GRASS[4] });
        let x = portrait.x + portrait.w / 2;
        let y = portrait.y + portrait.h / 2;
        if wide || art_w >= 48 {
            large_icon(c, &card.id, x, y);
        } else {
            icon(c, &card.id, x, y);
        }
        if !touch && card.lock.is_none() {
            c.rect(portrait.x + 1, portrait.y + 1, 9, 9, CREAM);
            font::draw(c, portrait.x + 4, portrait.y + 3, &(index + 1).to_string(), INK, 1);
        }
        let title_y = b.y + if wide { 67 } else if compact { 4 } else { 9 };
        copy(c, copy_area, title_y, &card.name, if compact { 1 } else { 2 });
        let perk_y = title_y + if compact { 8 } else { 16 };
        description(c, copy_area, perk_y, &card.perk);
        description(c, copy_area, perk_y + 15, &card.quirk);
        if let Some(stamp) = card.lock {
            let label = format!("NEEDS {}", stamp.title());
            if compact {
                icon(c, stamp.icon(), portrait.x + portrait.w - 5, portrait.y + portrait.h - 5);
            } else {
                round::centered(c, copy_area, b.y + b.h - 11, &label, INK, 1);
            }
        }
    }
}

pub(super) fn mini(c: &mut Canvas, id: &str, x: i32, y: i32) {
    icon(c, &format!("{id}_mini"), x, y);
}
