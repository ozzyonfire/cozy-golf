//! Meadow encounters and their shared pointer targets.

use golf_sim::content::{MeadowEffect, MeadowEvent};
use golf_sim::run::Run;

use super::{Layout, copy, description, icon, large_icon};
use crate::hud::{Rect, panel};
use crate::palette::{CREAM, CREAM_DARK, FOREST, GRASS, PUTTING, SAND};
use crate::{Canvas, font};

#[derive(PartialEq, Eq)]
pub(super) struct Menu {
    event: MeadowEvent,
    cap: u32,
    unavailable: Vec<Option<&'static str>>,
}

impl Menu {
    pub(super) fn new(run: &Run) -> Option<Self> {
        let event = run.meadow_event()?;
        Some(Self {
            event: event.clone(),
            cap: run.acorn_cap(),
            unavailable: (0..event.choices.len())
                .map(|i| run.event_card(i).and_then(|card| card.unavailable))
                .collect(),
        })
    }
}

const CHOICE_HEIGHT: i32 = 43;
const CHOICE_PITCH: i32 = CHOICE_HEIGHT + 5;

pub(super) fn layout(w: i32, h: i32, count: usize) -> Layout {
    let wide = w >= 350;
    let width = (w - 12).min(if wide { 352 } else { 204 });
    let header = if wide {
        35
    } else if h < 270 {
        104
    } else {
        128
    };
    let height = if wide {
        (header + count as i32 * CHOICE_PITCH + 4).max(158)
    } else {
        header + count as i32 * CHOICE_PITCH + 5
    };
    let x = (w - width) / 2;
    let y = if wide {
        (h - height) / 2
    } else {
        (h - height) * 2 / 3
    }
    .max(1);
    let column = if wide { width / 2 - 4 } else { 0 };
    let card = Rect {
        x,
        y,
        w: width,
        h: height,
    };
    let offers = std::array::from_fn(|index| Rect {
        x: x + 8 + column,
        y: y + header + index as i32 * CHOICE_PITCH,
        w: width - column - 16,
        h: CHOICE_HEIGHT,
    });
    Layout {
        action: None,
        rest: None,
        rung_buttons: None,
        offers,
        card_count: count,
        card,
    }
}

pub(super) fn draw(c: &mut Canvas, menu: &Menu, acorns: u32, touch: bool, acorn: Option<crate::fx::AcornFrame>) {
    let lay = layout(c.w as i32, c.h as i32, menu.event.choices.len());
    let r = lay.card;
    let wide = c.w >= 350;
    let compact = c.h < 270 && !wide;
    panel(c, r.x, r.y, r.w, r.h);

    copy(c, r, r.y + 9, &menu.event.name.to_uppercase(), 2);
    let vignette = Rect {
        x: r.x + 8,
        y: r.y + 30,
        w: if wide { r.w / 2 - 12 } else { r.w - 16 },
        h: if compact { 38 } else { 58 },
    };
    c.rect(vignette.x, vignette.y, vignette.w, vignette.h, SAND[4]);
    let x = vignette.x + vignette.w / 2;
    let y = vignette.y + vignette.h / 2;
    c.ellipse(
        (x as f32, y as f32 + 5.0),
        (vignette.w / 2 - 10) as f32,
        if compact { 12.0 } else { 20.0 },
        PUTTING[4],
        1.0,
    );
    for (i, dx) in [-42, -32, 33, 45].into_iter().enumerate() {
        icon(
            c,
            if i % 2 == 0 {
                "trail_bloom"
            } else {
                "trail_grass"
            },
            x + dx,
            y + 4 + (i % 3) as i32 * 4,
        );
    }
    if compact {
        icon(c, &menu.event.id, x, y);
    } else {
        large_icon(c, &menu.event.id, x, y);
    }

    description(
        c,
        vignette,
        vignette.y + vignette.h + 6,
        &menu.event.description.to_uppercase(),
    );
    let balance_y = if wide {
        r.y + r.h - 17
    } else {
        lay.cards()[0].y - 11
    };
    copy(
        c,
        vignette,
        balance_y,
        &format!("{acorns}/{} ACORNS", menu.cap),
        1,
    );
    super::acorn_pop(c, vignette.x + vignette.w - 10, balance_y, acorn);

    for (index, (&b, choice)) in lay.cards().iter().zip(&menu.event.choices).enumerate() {
        panel(c, b.x, b.y, b.w, b.h);
        let reason = menu.unavailable[index];
        let fill = if reason.is_some() {
            CREAM_DARK
        } else if choice.effect == MeadowEffect::WalkOn {
            CREAM
        } else {
            PUTTING[4]
        };
        c.rect(b.x + 2, b.y + 2, b.w - 4, b.h - 5, fill);
        let title = if touch {
            choice.label.to_uppercase()
        } else {
            format!("{}  {}", index + 1, choice.label.to_uppercase())
        };
        copy(c, b, b.y + 6, &title, 2);
        let title_height = if font::width(&title, 2) <= b.w - 8 {
            10
        } else {
            5
        };
        description(
            c,
            b,
            b.y + 9 + title_height,
            &choice.description.to_uppercase(),
        );
        if let Some(reason) = reason {
            c.rect(b.x + 2, b.y + b.h - 11, b.w - 4, 1, GRASS[3]);
            crate::round::centered(c, b, b.y + b.h - 9, reason, FOREST[0], 1);
        }
    }
}
