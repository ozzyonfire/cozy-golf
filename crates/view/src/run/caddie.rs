//! Portrait cards and their shared pointer targets.

use golf_sim::content::{Caddie, CaddieQuirk};
use golf_sim::run::Run;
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

impl Card {
    pub(super) fn new(run: &Run, caddie: &Caddie, lock: Option<Stamp>) -> Self {
        let quirk = match caddie.quirk {
            CaddieQuirk::StartingAcorns { count } if run.caddie_starting_acorns(caddie) != count => {
                format!("START WITH {} ACORNS", run.caddie_starting_acorns(caddie))
            }
            _ => caddie.quirk_text.to_uppercase(),
        };
        Self {
            id: caddie.id.clone(),
            name: caddie.name.to_uppercase(),
            perk: caddie.perk_text.to_uppercase(),
            quirk,
            lock,
        }
    }
}

#[derive(PartialEq, Eq)]
pub(super) struct RungMenu {
    rung: usize,
    highest: usize,
    twists: Vec<String>,
}

impl RungMenu {
    pub(super) fn new(run: &Run) -> Option<Self> {
        run.shows_rungs().then(|| Self {
            rung: run.rung(),
            highest: run.highest_selectable_rung(),
            twists: run.rung_twists().iter().map(|twist| twist.label()).collect(),
        })
    }
}

pub(super) fn layout(w: i32, h: i32, count: usize, selector: bool) -> Layout {
    let wide = w >= 350;
    let card_w = (w - 12).min(if wide { 408 } else { 220 });
    let selector_h = if selector { if wide { 55 } else { 72 } } else { 0 };
    let header = 36 + selector_h;
    let row_h = if wide { (h - header - 10).clamp(84, 128) }
        else { ((h - header - 17) / 3).clamp(36, 66) };
    let height = header + if wide { row_h + 6 } else { 3 * (row_h + 4) + 4 };
    let card = Rect { x: (w - card_w) / 2, y: ((h - height) / 2).max(1), w: card_w, h: height };
    let width = if wide { (card_w - 24) / 3 } else { card_w - 12 };
    let offers = std::array::from_fn(|i| Rect {
        x: card.x + 6 + if wide { i as i32 * (width + 6) } else { 0 },
        y: card.y + header + if wide { 0 } else { i as i32 * (row_h + 4) },
        w: width,
        h: row_h,
    });
    let rung_buttons = selector.then(|| [card.x + 9, card.x + card.w - 39].map(|x| {
        Rect { x, y: card.y + 6, w: 30, h: 26 }
    }));
    Layout { action: None, rest: None, rung_buttons, offers, card_count: count, card }
}

pub(super) fn draw(c: &mut Canvas, cards: &[Card], touch: bool, rung: Option<&RungMenu>) {
    let lay = layout(c.w as i32, c.h as i32, cards.len(), rung.is_some());
    let r = lay.card;
    panel(c, r.x, r.y, r.w, r.h);
    if let (Some(rung), Some(buttons)) = (rung, lay.rung_buttons) {
        draw_rungs(c, r, rung, buttons);
        c.rect(r.x + 8, lay.offers[0].y - 36, r.w - 16, 1, CREAM_DARK);
    }
    copy(c, r, lay.offers[0].y - 28, "CHOOSE A CADDIE", 2);
    copy(c, r, lay.offers[0].y - 11, if touch { "TAP A PORTRAIT" } else { "CLICK OR PRESS 1  2  3" }, 1);
    for (index, (&b, card)) in lay.cards().iter().zip(cards).enumerate() {
        let wide = c.w >= 350;
        let art_h = if b.h < 112 { 30 } else { 57 };
        let compact = b.h < 57;
        let art_w = if b.w >= 158 { 48 } else { 34 };
        let portrait = if wide {
            Rect { x: b.x + 4, y: b.y + 4, w: b.w - 8, h: art_h }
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
        let title_y = b.y + if wide { art_h + 10 } else if compact { 4 } else { 9 };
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

fn draw_rungs(c: &mut Canvas, r: Rect, menu: &RungMenu, buttons: [Rect; 2]) {
    for (i, (button, available)) in buttons.into_iter()
        .zip([menu.rung > 0, menu.rung < menu.highest]).enumerate()
    {
        panel(c, button.x, button.y, button.w, button.h);
        let color = if available { GRASS[0] } else { CREAM_DARK };
        let center_x = button.x + button.w / 2;
        let center_y = button.y + button.h / 2 - 1;
        let direction = if i == 0 { -1 } else { 1 };
        for step in 0..5 {
            c.rect(center_x + direction * (step - 2), center_y - (4 - step), 1, 9 - step * 2, color);
        }
    }
    copy(c, r, r.y + 14, &format!("RUNG {}", menu.rung), 2);
    if menu.twists.is_empty() {
        copy(c, r, r.y + 37, "CLASSIC TRAIL", 1);
        if menu.highest == 0 {
            copy(c, r, r.y + 46, "FINISH TO UNLOCK RUNG 1", 1);
        }
    } else {
        let wide = r.w >= 338;
        for (i, twist) in menu.twists.iter().enumerate() {
            let i = i as i32;
            let mut column = r;
            if wide {
                column.w /= 2;
                column.x += i % 2 * column.w;
            }
            let row = if wide { i / 2 } else { i };
            copy(c, column, r.y + 34 + row * 7, twist, 1);
        }
    }
}

pub(super) fn mini(c: &mut Canvas, id: &str, x: i32, y: i32) {
    icon(c, &format!("{id}_mini"), x, y);
}
