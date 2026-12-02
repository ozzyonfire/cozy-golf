//! Round cards and their shared pointer layout, in native canvas pixels.

use std::borrow::Cow;

use golf_sim::{HoleScore, RoundTotal, World};

use crate::hud::{Rect, panel};
use crate::palette::{CREAM, CREAM_DARK, GRASS, INK, RED, SAND, SHADOW, WHITE};
use crate::{Canvas, Rgba, font, yards};

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Screen {
    Title,
    Stamps,
    Intro,
    Holed,
    Scorecard,
    Summary,
}

#[derive(PartialEq)]
pub struct Ui<'a> {
    pub screen: Screen,
    pub index: usize,
    pub scores: Cow<'a, [HoleScore]>,
    pub total: RoundTotal,
    pub best_round: Option<u64>,
    pub best_holes: Cow<'a, [Option<u32>]>,
    pub page: usize,
    pub muted: bool,
    pub daily_date: Option<String>,
}

impl Ui<'_> {
    pub(crate) fn into_owned(self) -> Ui<'static> {
        Ui {
            screen: self.screen,
            index: self.index,
            scores: Cow::Owned(self.scores.into_owned()),
            total: self.total,
            best_round: self.best_round,
            best_holes: Cow::Owned(self.best_holes.into_owned()),
            page: self.page,
            muted: self.muted,
            daily_date: self.daily_date,
        }
    }
}

#[derive(PartialEq)]
pub(crate) struct Intro<'a> {
    name: Cow<'a, str>,
    par: u32,
    distance: i32,
}

impl<'a> Intro<'a> {
    pub fn new(world: &'a World) -> Self {
        let hole = &world.hole;
        Self {
            name: Cow::Borrowed(&hole.name),
            par: hole.par,
            distance: yards(hole.tee.dist_xy(hole.cup)),
        }
    }

    pub fn into_owned(self) -> Intro<'static> {
        Intro { name: Cow::Owned(self.name.into_owned()), par: self.par, distance: self.distance }
    }
}

pub struct Layout {
    pub action: Rect,
    pub play_run: Option<Rect>,
    pub daily: Option<Rect>,
    pub stamps: Option<Rect>,
    pub previous: Option<Rect>,
    pub next: Option<Rect>,
    pub sound: Rect,
    pub page: usize,
    card: Rect,
    rows: std::ops::Range<usize>,
    row_h: i32,
}

pub fn layout(w: usize, h: usize, ui: &Ui<'_>) -> Layout {
    let (w, h) = (w as i32, h as i32);
    let table = matches!(ui.screen, Screen::Scorecard | Screen::Summary);
    let card_w = (w - 24).min(if table { 242 } else { 222 });
    let row_h = if h >= 340 { 23 } else { 19 };
    let footer = if ui.screen == Screen::Summary { 43 } else { 28 };
    let capacity = ((h - 124 - footer) / row_h).max(1) as usize;
    let pages = ui.scores.len().div_ceil(capacity);
    let page = ui.page.min(pages.saturating_sub(1));
    let first = page * capacity;
    let end = (first + capacity).min(ui.scores.len());
    let paged = table && ui.scores.len() > capacity;
    let compact_title = ui.screen == Screen::Title && h < 155;
    let card_h = match ui.screen {
        Screen::Title if compact_title => 76,
        Screen::Title => 98,
        Screen::Intro => 89,
        Screen::Stamps | Screen::Holed => 0,
        Screen::Scorecard | Screen::Summary => {
            45 + (end - first) as i32 * row_h + footer + if paged { 23 } else { 0 }
        }
    };
    let buttons_side_by_side = ui.screen == Screen::Title && w >= 285;
    let daily = ui.screen == Screen::Title && ui.daily_date.is_some();
    let columns = if buttons_side_by_side {
        if daily { 4 } else { 3 }
    } else if daily && h < 275 {
        2
    } else {
        1
    };
    let card = Rect {
        x: (w - card_w) / 2,
        y: if ui.screen == Screen::Title {
            let bottom = match columns {
                1 if daily => 161,
                1 => 122,
                2 => 84,
                _ => 45,
            };
            (h * 2 / 5 - card_h / 2).min(h - bottom - card_h).max(2)
        } else {
            (h - card_h - 49) / 2
        },
        w: card_w,
        h: card_h,
    };
    let action_w = if columns > 1 {
        ((w - 32) / columns).min(128)
    } else {
        (card.w - 12).min(154)
    };
    let action = Rect {
        x: (w - columns * action_w - (columns - 1) * 6) / 2,
        y: match ui.screen {
            Screen::Title if daily && compact_title && columns == 2 => card.y + card.h + 4,
            Screen::Title if columns > 1 => card.y + card.h + 7,
            Screen::Title if daily => (h * 3 / 4 - 65).max(card.y + card.h + 6).min(h - 155),
            Screen::Title => (h * 3 / 4 - 45).max(card.y + card.h + 6).min(h - 116),
            Screen::Holed => h - 52,
            _ => card.y + card.h + 10,
        },
        w: action_w,
        h: if compact_title { 27 } else { 33 },
    };
    let page_y = card.y + 43 + (end - first) as i32 * row_h;
    let previous = (paged && first > 0).then_some(Rect {
        x: card.x + 10,
        y: page_y,
        w: 23,
        h: 22,
    });
    let next = (paged && end < ui.scores.len()).then_some(Rect {
        x: card.x + card.w - 33,
        y: page_y,
        w: 23,
        h: 22,
    });
    let row_step = if daily { action.h + 6 } else { 39 };
    let button = |index| Rect {
        x: action.x + (index % columns) * (action.w + 6),
        y: action.y + (index / columns) * row_step,
        ..action
    };
    Layout {
        action,
        play_run: (ui.screen == Screen::Title).then(|| button(1)),
        daily: daily.then(|| button(2)),
        stamps: (ui.screen == Screen::Title).then(|| button(if daily { 3 } else { 2 })),
        previous,
        next,
        sound: Rect {
            x: w - 32,
            y: if ui.screen == Screen::Holed {
                action.y - 34
            } else {
                6
            },
            w: 26,
            h: 26,
        },
        page,
        card,
        rows: first..end,
        row_h,
    }
}

pub(crate) fn centered(c: &mut Canvas, r: Rect, y: i32, label: &str, color: Rgba, scale: i32) {
    let x = r.x + (r.w - font::width(label, scale)) / 2;
    font::draw(c, x, y, label, color, scale);
}

fn text_scale(label: &str, w: i32) -> i32 {
    if font::width(label, 2) <= w { 2 } else { 1 }
}

pub(crate) fn action(c: &mut Canvas, r: Rect, label: &str) {
    action_with_subtitle(c, r, label, None);
}

fn action_with_subtitle(c: &mut Canvas, r: Rect, label: &str, subtitle: Option<&str>) {
    c.rect(r.x + 2, r.y + 3, r.w, r.h, SHADOW);
    c.rect(r.x, r.y, r.w, r.h, INK);
    c.rect(r.x + 1, r.y + 1, r.w - 2, r.h - 2, GRASS[1]);
    c.rect(r.x + 2, r.y + 2, r.w - 4, 1, GRASS[3]);
    c.rect(r.x + 2, r.y + r.h - 4, r.w - 4, 2, GRASS[0]);
    let scale = if font::width(label, 2) + 12 <= r.w {
        2
    } else {
        1
    };
    let y = r.y + (r.h - 5 * scale) / 2;
    if let Some(subtitle) = subtitle {
        centered(c, r, y - 4, label, WHITE, scale);
        centered(c, r, y + 5 * scale, subtitle, WHITE, 1);
    } else {
        centered(c, r, y, label, WHITE, scale);
    }
}

fn score_color(delta: i64) -> Rgba {
    match delta.cmp(&0) {
        std::cmp::Ordering::Less => GRASS[1],
        std::cmp::Ordering::Equal => INK,
        std::cmp::Ordering::Greater => RED,
    }
}

pub fn par_label(delta: i64) -> String {
    if delta == 0 {
        "E".into()
    } else {
        format!("{delta:+}")
    }
}

/// Fit a hole name into a fixed-width column, including long custom names.
pub(crate) fn fit_name(name: &str, w: i32, scale: i32) -> String {
    if font::width(name, scale) <= w {
        return name.to_owned();
    }
    let n = ((w / scale + 1) / 4 - 3).max(0) as usize;
    format!("{}...", name.chars().take(n).collect::<String>())
}

fn title(c: &mut Canvas, r: Rect, ui: &Ui<'_>) {
    let x = r.x + r.w / 2;
    c.rect(x - 11, r.y + 28, 22, 2, GRASS[4]);
    c.rect(x - 6, r.y + 26, 12, 2, GRASS[3]);
    c.rect(x - 1, r.y + 9, 1, 19, INK);
    c.rect(x, r.y + 10, 9, 5, RED);
    c.rect(x + 9, r.y + 11, 2, 3, RED);
    c.set(x - 4, r.y + 26, WHITE);
    let compact = r.h < 90;
    let scale = ((r.w - 12) / font::width("COZY GOLF", 1)).clamp(1, if compact { 3 } else { 4 });
    let heading_y = r.y + if compact { 33 } else { 38 };
    centered(c, r, heading_y + scale, "COZY GOLF", CREAM_DARK, scale);
    centered(c, r, heading_y, "COZY GOLF", GRASS[0], scale);
    c.rect(
        r.x + 11,
        r.y + if compact { 53 } else { 68 },
        r.w - 22,
        1,
        CREAM_DARK,
    );
    let par: u64 = ui.scores.iter().map(|s| u64::from(s.par)).sum();
    let holes = if ui.scores.len() == 1 {
        "HOLE"
    } else {
        "HOLES"
    };
    let details = format!("{} {holes} / PAR {par}", ui.scores.len());
    centered(
        c,
        r,
        r.y + if compact { 61 } else { 77 },
        &details,
        GRASS[1],
        text_scale(&details, r.w - 22),
    );
}

fn intro(c: &mut Canvas, r: Rect, hole: &Intro<'_>, ui: &Ui<'_>) {
    let number = format!("HOLE {} / {}", ui.index + 1, ui.scores.len());
    centered(
        c,
        r,
        r.y + 10,
        &number,
        GRASS[1],
        text_scale(&number, r.w - 18),
    );
    let name = hole.name.to_uppercase();
    let scale = ((r.w - 18) / font::width(&name, 1).max(1)).clamp(1, 3);
    centered(
        c,
        r,
        r.y + 32 - (5 * scale) / 2 + 4,
        &fit_name(&name, r.w - 18, scale),
        INK,
        scale,
    );
    c.rect(r.x + 10, r.y + 52, r.w - 20, 25, SAND[3]);
    c.rect(r.x + r.w / 2, r.y + 57, 1, 15, CREAM_DARK);
    let left = Rect { w: r.w / 2, ..r };
    let right = Rect {
        x: r.x + left.w,
        ..left
    };
    let distance = hole.distance;
    let scale = if r.w >= 148 { 2 } else { 1 };
    centered(
        c,
        left,
        r.y + 64 - (5 * scale) / 2,
        &format!("PAR {}", hole.par),
        INK,
        scale,
    );
    centered(
        c,
        right,
        r.y + 64 - (5 * scale) / 2,
        &format!("{distance} YD"),
        INK,
        scale,
    );
}

fn scores(c: &mut Canvas, lay: &Layout, ui: &Ui<'_>) {
    let r = lay.card;
    let summary = ui.screen == Screen::Summary;
    let heading = if summary {
        "ROUND COMPLETE"
    } else {
        "SCORECARD"
    };
    let scale = if font::width(heading, 2) + 16 <= r.w {
        2
    } else {
        1
    };
    font::draw(c, r.x + 10, r.y + 11, heading, INK, scale);
    let inner = Rect {
        x: r.x + 7,
        y: r.y + 28,
        w: r.w - 14,
        h: 13,
    };
    c.rect(inner.x, inner.y, inner.w, inner.h, GRASS[1]);
    font::draw(c, inner.x + 4, inner.y + 4, "HOLE", WHITE, 1);

    let col_w = (inner.w / 6).clamp(16, 31);
    let col_x = inner.x + inner.w - 3 * col_w;
    for (i, label) in ["PAR", "SHOTS", "BEST"].into_iter().enumerate() {
        let col = Rect {
            x: col_x + i as i32 * col_w,
            w: col_w,
            ..inner
        };
        centered(c, col, inner.y + 4, label, WHITE, 1);
    }
    let row_top = r.y + 42;
    for (row, index) in lay.rows.clone().enumerate() {
        let s = &ui.scores[index];
        let y = row_top + row as i32 * lay.row_h;
        let current = index == ui.index && !summary;
        let tint = if current {
            SAND[3]
        } else if row % 2 == 0 {
            SAND[4]
        } else {
            CREAM
        };
        c.rect(inner.x, y, inner.w, lay.row_h - 1, tint);
        let num = (index + 1).to_string();
        let name_x = inner.x + 4 + font::width(&num, 1).max(7) + 4;
        font::draw(c, inner.x + 4, y + (lay.row_h - 5) / 2, &num, GRASS[1], 1);
        let name = s.name.to_uppercase();
        let name_w = col_x - name_x - 3;
        let scale = text_scale(&name, name_w);
        font::draw(
            c,
            name_x,
            y + (lay.row_h - 5 * scale) / 2,
            &fit_name(&name, name_w, scale),
            INK,
            scale,
        );
        let value = |n: Option<u32>| n.map_or_else(|| "-".into(), |n| n.to_string());
        let best = ui.best_holes.get(index).copied().flatten();
        let shot_color = s
            .strokes
            .map_or(GRASS[1], |n| score_color(i64::from(n) - i64::from(s.par)));
        for (i, (text, col)) in [
            (s.par.to_string(), INK),
            (value(s.strokes), shot_color),
            (value(best), GRASS[1]),
        ]
        .into_iter()
        .enumerate()
        {
            let cell = Rect {
                x: col_x + i as i32 * col_w,
                w: col_w,
                ..inner
            };
            let scale = text_scale(&text, col_w - 4);
            centered(c, cell, y + (lay.row_h - 5 * scale) / 2, &text, col, scale);
        }
    }

    for (button, label) in [(lay.previous, "<"), (lay.next, ">")] {
        if let Some(b) = button {
            panel(c, b.x, b.y, b.w, 19);
            centered(c, b, b.y + 6, label, INK, 1);
        }
    }
    let y = r.y + r.h - if summary { 43 } else { 26 };
    c.rect(inner.x, y, inner.w, 1, CREAM_DARK);
    let total = format!("TOTAL {}", ui.total.strokes);
    let delta = par_label(ui.total.vs_par());
    let total_scale = if inner.w >= 128 { 2 } else { 1 };
    font::draw(c, inner.x + 4, y + 8, &total, INK, total_scale);
    let delta_x = inner.x + inner.w - 4 - font::width(&delta, total_scale);
    let vs_x = delta_x - font::width("TO PAR", 1) - 5;
    if vs_x > inner.x + 9 + font::width(&total, total_scale) {
        font::draw(
            c,
            vs_x,
            y + 8 + (5 * total_scale - 5) / 2,
            "TO PAR",
            GRASS[1],
            1,
        );
    }
    font::draw(
        c,
        delta_x,
        y + 8,
        &delta,
        score_color(ui.total.vs_par()),
        total_scale,
    );
    if summary {
        let best = ui.best_round.map_or_else(
            || "-".into(),
            |n| format!("{n} ({})", par_label(n as i64 - ui.total.par as i64)),
        );
        let best = format!("BEST ROUND {best}");
        font::draw(
            c,
            inner.x + 4,
            y + 25,
            &best,
            GRASS[1],
            text_scale(&best, inner.w - 8),
        );
    }
}

pub(crate) fn draw(c: &mut Canvas, intro_hole: &Intro<'_>, ui: &Ui<'_>) {
    let lay = layout(c.w, c.h, ui);
    if ui.screen != Screen::Holed {
        let alpha = if ui.screen == Screen::Title { 59 } else { 110 };
        c.clear(Rgba(SHADOW.0, SHADOW.1, SHADOW.2, alpha));
        let r = lay.card;
        panel(c, r.x, r.y, r.w, r.h);
        match ui.screen {
            Screen::Title => title(c, r, ui),
            Screen::Intro => intro(c, r, intro_hole, ui),
            Screen::Scorecard | Screen::Summary => scores(c, &lay, ui),
            Screen::Stamps | Screen::Holed => {}
        }
    }
    let label = match ui.screen {
        Screen::Title => "PLAY COURSE",
        Screen::Stamps => "BACK TO TITLE",
        Screen::Intro => "TEE OFF",
        Screen::Holed => "CONTINUE",
        Screen::Scorecard => "NEXT HOLE",
        Screen::Summary => "BACK TO TITLE",
    };
    action(c, lay.action, label);
    if let Some(button) = lay.play_run {
        action(c, button, if lay.daily.is_some() { "ACORN TRAIL" } else { "PLAY RUN" });
    }
    if let Some((button, date)) = lay.daily.zip(ui.daily_date.as_ref()) {
        let subtitle = if c.w >= 380 { format!("{date}  (D)") } else { date.clone() };
        action_with_subtitle(c, button, "DAILY TRAIL", Some(&subtitle));
    }
    if let Some(button) = lay.stamps {
        action(c, button, "STAMP BOOK");
    }
    crate::hud::sound_button(c, lay.sound, ui.muted);
}
