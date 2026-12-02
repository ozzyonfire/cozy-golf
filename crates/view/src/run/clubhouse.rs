//! Clubhouse cards and shared pointer geometry.

use golf_sim::run::{CLUBHOUSE_PRICES, Run};

use super::{Card, Layout, copy, description, icon, large_icon};
use crate::hud::{Rect, panel};
use crate::palette::{CREAM_DARK, GRASS, SAND};
use crate::{Canvas, round};

#[derive(PartialEq, Eq)]
pub(super) struct Menu {
    stock: [Option<(Card, Option<&'static str>)>; 3],
    rested: bool,
    cap: u32,
    rest_acorns: u32,
    rest_blocked: bool,
}

impl Menu {
    pub(super) fn new(run: &Run) -> Self {
        Self {
            stock: std::array::from_fn(|slot| {
                run.shop_card(slot)
                    .map(|card| (Card::from(card.upgrade), card.unavailable))
            }),
            rested: run.clubhouse_rested(),
            cap: run.acorn_cap(),
            rest_acorns: run.clubhouse_rest_acorns(),
            rest_blocked: run.clubhouse_rest_blocked(),
        }
    }
}

pub(super) fn layout(w: i32, h: i32) -> Layout {
    let wide = w >= 380;
    let compact = h < 240;
    let width = (w - 12).min(if wide { 376 } else { 208 });
    let card_height = if wide { 91 } else { 53 };
    let header = if compact && !wide { 32 } else { 46 };
    let gap = if compact { 3 } else { 5 };
    let cards_height = if wide {
        card_height
    } else {
        3 * card_height + 2 * gap
    };
    let height = header + cards_height + 43;
    let x = (w - width) / 2;
    let y = ((h - height) / 2).max(1);
    let card = Rect {
        x,
        y,
        w: width,
        h: height,
    };
    let offers = std::array::from_fn(|i| {
        let i = i as i32;
        let column = (width - 26) / 3;
        Rect {
            x: x + 8 + if wide { i * (column + 5) } else { 0 },
            y: y + header + if wide { 0 } else { i * (card_height + gap) },
            w: if wide { column } else { width - 16 },
            h: card_height,
        }
    });
    let button_w = (width - 22) / 2;
    let buttons_y = y + header + cards_height + 8;
    let rest = Rect {
        x: x + 8,
        y: buttons_y,
        w: button_w,
        h: 26,
    };
    let leave = Rect {
        x: x + width - 8 - button_w,
        ..rest
    };
    Layout {
        action: Some(leave),
        rest: Some(rest),
        rung_buttons: None,
        offers,
        card_count: 3,
        card,
    }
}

pub(super) fn draw(c: &mut Canvas, menu: &Menu, acorns: u32, touch: bool, acorn: Option<crate::fx::AcornFrame>) {
    let lay = layout(c.w as i32, c.h as i32);
    let r = lay.card;
    let compact = c.h < 240 && c.w < 380;
    panel(c, r.x, r.y, r.w, r.h);
    if !compact {
        large_icon(c, "clubhouse", r.x + r.w / 2, r.y + 14);
    }
    copy(c, r, r.y + if compact { 5 } else { 26 }, "CLUBHOUSE", 2);
    let balance_y = r.y + if compact { 20 } else { 38 };
    let display_count = acorn.map_or(acorns, |frame| frame.count);
    copy(
        c,
        r,
        balance_y,
        &format!("{display_count}/{} ACORNS", menu.cap),
        1,
    );
    super::acorn_pop(c, r.x + r.w - 12, balance_y, acorn);

    for (slot, &b) in lay.cards().iter().enumerate() {
        panel(c, b.x, b.y, b.w, b.h);
        let Some((card, unavailable)) = &menu.stock[slot] else {
            copy(c, b, b.y + (b.h - 5) / 2, "SOLD OUT", 1);
            continue;
        };
        let wide = b.h > 60;
        let fill = if unavailable.is_some() {
            CREAM_DARK
        } else {
            SAND[4]
        };
        c.rect(b.x + 2, b.y + 2, b.w - 4, b.h - 5, fill);
        let area = if wide {
            b
        } else {
            Rect {
                x: b.x + 26,
                w: b.w - 29,
                ..b
            }
        };
        let ix = if wide { b.x + b.w / 2 } else { b.x + 13 };
        let iy = b.y + if wide { 17 } else { b.h / 2 };
        if compact {
            icon(c, &card.id, ix, iy)
        } else {
            large_icon(c, &card.id, ix, iy)
        }
        let price = CLUBHOUSE_PRICES[slot];
        let category = ["RELIC", "CLUB", "ITEM"][slot];
        let label = if touch {
            format!("{category} / {price} ACORNS")
        } else {
            format!("{}  {category} / {price} ACORNS", slot + 1)
        };
        round::centered(
            c,
            area,
            b.y + if wide { 31 } else { 5 },
            &label,
            GRASS[1],
            1,
        );
        copy(c, area, b.y + if wide { 44 } else { 14 }, &card.name, 2);
        description(c, area, b.y + if wide { 59 } else { 27 }, &card.description);
        if let Some(reason) = unavailable {
            round::centered(c, area, b.y + b.h - 11, reason, GRASS[0], 1);
        }
    }
    let rest = lay.rest.unwrap();
    if menu.rested || menu.rest_blocked || acorns == menu.cap {
        panel(c, rest.x, rest.y, rest.w, rest.h);
        copy(
            c,
            rest,
            rest.y + 10,
            if menu.rest_blocked {
                "REST SKIPPED"
            } else if menu.rested { "RESTED" } else { "ACORNS FULL" },
            1,
        );
    } else {
        let label = if touch {
            format!("REST +{}", menu.rest_acorns)
        } else {
            format!("R REST +{}", menu.rest_acorns)
        };
        round::action(c, rest, &label);
    }
    round::action(c, lay.action.unwrap(), "LEAVE");
}
