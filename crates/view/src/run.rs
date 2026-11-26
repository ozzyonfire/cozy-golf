//! Run cards, touch targets and the compact in-play bag status.

use std::borrow::Cow;

use golf_sim::content::Reward;
use golf_sim::run::{HOLES, MAX_ACORNS, Run, RunPhase, START_ACORNS};

use crate::art::Art;
use crate::hud::{Rect, panel};
use crate::palette::{CREAM_DARK, GRASS, INK, SAND, SHADOW};
use crate::{Canvas, font, round};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Screen {
    Start,
    Offer,
    End,
}

#[derive(PartialEq, Eq)]
pub(crate) struct Menu {
    screen: Screen,
    index: usize,
    acorns: u32,
    delta: i64,
    offers: Vec<Card>,
    complete: bool,
    finished: usize,
    relics: Vec<String>,
}

#[derive(PartialEq, Eq)]
struct Card {
    id: String,
    name: String,
    description: String,
    is_club: bool,
}

impl Menu {
    pub(crate) fn new(run: &Run, screen: Screen) -> Self {
        Self {
            screen,
            index: run.index(),
            acorns: run.acorns(),
            delta: i64::from(run.world().strokes) - i64::from(run.world().hole.par),
            offers: run
                .offers()
                .map(|upgrade| Card {
                    id: upgrade.id.clone(),
                    name: upgrade.name.to_uppercase(),
                    description: upgrade.description.to_uppercase(),
                    is_club: matches!(upgrade.reward, Reward::Club { .. }),
                })
                .collect(),
            complete: run.phase() == RunPhase::Complete,
            finished: run.scores().iter().filter(|s| s.strokes.is_some()).count(),
            relics: run.relics().map(|(u, _)| u.id.clone()).collect(),
        }
    }
}

#[derive(PartialEq, Eq)]
pub(crate) struct Status<'a> {
    index: usize,
    acorns: u32,
    relics: Vec<(Cow<'a, str>, bool)>,
}

impl<'a> Status<'a> {
    pub(crate) fn new(run: &'a Run) -> Self {
        Self {
            index: run.index(),
            acorns: run.acorns(),
            relics: run
                .relics()
                .map(|(u, rule)| {
                    (
                        Cow::Borrowed(u.id.as_str()),
                        run.world().relic_available(rule),
                    )
                })
                .collect(),
        }
    }

    pub(crate) fn into_owned(self) -> Status<'static> {
        Status {
            index: self.index,
            acorns: self.acorns,
            relics: self
                .relics
                .into_iter()
                .map(|(id, available)| (Cow::Owned(id.into_owned()), available))
                .collect(),
        }
    }
}

pub struct Layout {
    pub action: Rect,
    pub offers: [Rect; 3],
    card: Rect,
}

pub fn layout(w: usize, h: usize, screen: Screen) -> Layout {
    let (w, h) = (w as i32, h as i32);
    let wide = w >= 380 && h >= 150;
    let short = h < 180;
    let compact_offers = !wide && h < 215;
    let card_w = (w - 16).min(if screen == Screen::Offer { 376 } else { 224 });
    let body_h = match screen {
        Screen::Offer if wide => 140,
        Screen::Offer if compact_offers => 109,
        Screen::Offer => 205,
        Screen::Start | Screen::End if short => 88,
        Screen::Start | Screen::End => 134,
    };
    let x = (w - card_w) / 2;
    let action_space = if short { 30 } else { 46 };
    let beneath = if screen == Screen::Offer {
        0
    } else {
        action_space
    };
    let y = ((h - body_h - beneath) / 2).max(1);
    let card = Rect {
        x,
        y,
        w: card_w,
        h: body_h,
    };
    let offers = std::array::from_fn(|i| {
        if wide {
            let width = (card_w - 30) / 3;
            Rect {
                x: x + 9 + i as i32 * (width + 6),
                y: y + 52,
                w: width,
                h: 77,
            }
        } else if compact_offers {
            Rect {
                x: x + 7,
                y: y + 27 + i as i32 * 26,
                w: card_w - 14,
                h: 24,
            }
        } else {
            Rect {
                x: x + 8,
                y: y + 47 + i as i32 * 50,
                w: card_w - 16,
                h: 44,
            }
        }
    });
    let action_w = (card_w - 8).min(150);
    let action = Rect {
        x: (w - action_w) / 2,
        y: y + body_h + if short { 4 } else { 9 },
        w: action_w,
        h: if short { 24 } else { 33 },
    };
    Layout {
        action,
        offers,
        card,
    }
}

fn icon(c: &mut Canvas, name: &str, x: i32, y: i32) {
    let art = Art::get();
    c.blit(
        art.get_sprite(name).unwrap_or_else(|| art.sprite("ball")),
        x,
        y,
        false,
    );
}

fn large_icon(c: &mut Canvas, name: &str, x: i32, y: i32) {
    let art = Art::get();
    let sprite = art.get_sprite(name).unwrap_or_else(|| art.sprite("ball"));
    for (i, color) in sprite.px.iter().enumerate() {
        if let Some(color) = color {
            let dx = (i % sprite.w) as i32 - sprite.ax;
            let dy = (i / sprite.w) as i32 - sprite.ay;
            c.rect(x + 2 * dx, y + 2 * dy, 2, 2, *color);
        }
    }
}

fn copy(c: &mut Canvas, r: Rect, y: i32, label: &str, max_scale: i32) {
    let scale = if font::width(label, max_scale) <= r.w - 8 {
        max_scale
    } else {
        1
    };
    round::centered(c, r, y, label, INK, scale);
}

fn line(c: &mut Canvas, r: Rect, y: i32) {
    c.rect(r.x + 9, y, r.w - 18, 1, CREAM_DARK);
}

pub(crate) fn draw(c: &mut Canvas, menu: &Menu) {
    let lay = layout(c.w, c.h, menu.screen);
    let r = lay.card;
    let short = r.h < 100;
    let row = |offset| r.y + if short { offset * 2 / 3 } else { offset };
    let badge = if short { icon } else { large_icon };
    c.rect_blend(0, 0, c.w as i32, c.h as i32, SHADOW, 0.42);
    panel(c, r.x, r.y, r.w, r.h);
    match menu.screen {
        Screen::Start => {
            badge(c, "acorn", r.x + r.w / 2, row(16));
            copy(c, r, row(29), "ACORN TRAIL", if short { 2 } else { 3 });
            copy(
                c,
                r,
                row(51),
                &format!("{HOLES} HOLES  /  {START_ACORNS} ACORNS"),
                2,
            );
            line(c, r, row(67));
            copy(
                c,
                r,
                row(78),
                if r.w < 156 {
                    "OVER PAR COSTS ACORNS."
                } else {
                    "EACH STROKE OVER PAR COSTS AN ACORN."
                },
                1,
            );
            let refill = if r.w < 156 {
                "UNDER PAR EARNS ONE.".into()
            } else {
                format!("UNDER PAR EARNS ONE, UP TO {MAX_ACORNS}.")
            };
            copy(c, r, row(91), &refill, 1);
            copy(
                c,
                r,
                row(109),
                if r.w < 156 {
                    "PICK AFTER EACH HOLE."
                } else {
                    "PICK AN UPGRADE BETWEEN HOLES."
                },
                1,
            );
            round::action(c, lay.action, "TEE OFF");
        }
        Screen::Offer => {
            let compact = lay.offers[0].h < 30;
            let header = if compact { 5 } else { 11 };
            copy(c, r, r.y + header, "PICK AN UPGRADE", 2);
            copy(
                c,
                r,
                r.y + if compact { 18 } else { 29 },
                &format!(
                    "HOLE {}   {}   /   {} ACORNS",
                    menu.index + 1,
                    round::par_label(menu.delta),
                    menu.acorns
                ),
                1,
            );
            for (i, upgrade) in menu.offers.iter().enumerate() {
                let b = lay.offers[i];
                let wide = b.h > 45;
                panel(c, b.x, b.y, b.w, b.h);
                c.rect(b.x + 2, b.y + 2, b.w - 4, b.h - 5, SAND[4]);
                let label = if upgrade.is_club {
                    "CLUB"
                } else {
                    "BALL RELIC"
                };
                let category = format!("{}  {label}", i + 1);
                let name = &upgrade.name;
                let info = &upgrade.description;
                if compact {
                    icon(c, &upgrade.id, b.x + 9, b.y + 11);
                    let area = Rect {
                        x: b.x + 16,
                        w: b.w - 18,
                        ..b
                    };
                    copy(c, area, b.y + 3, &format!("{}  {name} / {label}", i + 1), 1);
                    description(c, area, b.y + 11, info);
                    continue;
                }
                let x = b.x + if wide { b.w / 2 } else { 17 };
                large_icon(c, &upgrade.id, x, b.y + if wide { 15 } else { 20 });
                let area = if wide {
                    b
                } else {
                    Rect {
                        x: b.x + 31,
                        w: b.w - 34,
                        ..b
                    }
                };
                round::centered(
                    c,
                    area,
                    b.y + if wide { 27 } else { 6 },
                    &category,
                    GRASS[1],
                    1,
                );
                copy(c, area, b.y + if wide { 40 } else { 15 }, name, 2);
                description(c, area, b.y + if wide { 55 } else { 29 }, info);
            }
        }
        Screen::End => {
            let complete = menu.complete;
            badge(c, "acorn", r.x + r.w / 2, row(15));
            copy(
                c,
                r,
                row(27),
                if complete {
                    "TRAIL COMPLETE"
                } else {
                    "A REST BY THE GREEN"
                },
                2,
            );
            copy(
                c,
                r,
                row(47),
                &format!("HOLES REACHED   {} / {HOLES}", menu.index + 1),
                1,
            );
            copy(
                c,
                r,
                row(59),
                &format!("HOLES FINISHED  {}", menu.finished),
                1,
            );
            copy(
                c,
                r,
                row(71),
                &format!("ACORNS LEFT     {}", menu.acorns),
                1,
            );
            line(c, r, row(85));
            let relics = &menu.relics;
            copy(
                c,
                r,
                row(94),
                &format!("BALL RELICS FOUND   {}", relics.len()),
                1,
            );
            let left = r.x + r.w / 2 - (relics.len() as i32 - 1) * 8;
            for (i, id) in relics.iter().enumerate() {
                icon(c, id, left + i as i32 * 16, row(114));
            }
            round::action(c, lay.action, "BACK TO TITLE");
        }
    }
}

fn description(c: &mut Canvas, r: Rect, y: i32, text: &str) {
    let width = r.w - 6;
    let mut line = String::new();
    let mut y = y;
    for word in text.split_whitespace() {
        if !line.is_empty() {
            if font::width(&line, 1) + 4 + font::width(word, 1) > width {
                copy(c, r, y, &line, 1);
                y += 7;
                line.clear();
            } else {
                line.push(' ');
            }
        }
        line.push_str(word);
    }
    copy(c, r, y, &line, 1);
}

pub(crate) fn status(c: &mut Canvas, status: &Status<'_>, relief: bool) {
    let relics = &status.relics;
    let mut label = format!("{}   HOLE {}/{HOLES}", status.acorns, status.index + 1);
    let relic_width = 13 * relics.len() as i32;
    if 24 + font::width(&label, 1) + relic_width > c.w as i32 - 4 {
        label = status.acorns.to_string();
    }
    let label_width = font::width(&label, 1);
    let width = 24 + label_width + relic_width;
    let (x, y) = if relief {
        (6, 42)
    } else if c.h < 150 {
        (6, c.h as i32 - 55)
    } else {
        ((c.w as i32 - width) / 2, 79)
    };
    panel(c, x, y, width, 17);
    icon(c, "acorn", x + 9, y + 8);
    font::draw(c, x + 17, y + 5, &label, INK, 1);
    for (i, (id, available)) in relics.iter().enumerate() {
        let ix = x + 24 + label_width + i as i32 * 13;
        icon(c, id, ix, y + 8);
        if !available {
            c.rect_blend(ix - 5, y + 3, 11, 10, SAND[4], 0.7);
        }
    }
}
