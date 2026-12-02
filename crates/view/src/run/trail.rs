//! The Acorn Trail board and its shared drawing and touch geometry.

use golf_sim::run::{HOLES, Modifier, Run, TrailNode, TrailNodeKind};

use super::icon;
use crate::hud::{Rect, panel};
use crate::palette::{CREAM, CREAM_DARK, DIRT, FOREST, GRASS, INK, PUTTING, SAND, YELLOW};
use crate::{Canvas, P, font, round};

#[derive(PartialEq, Eq)]
pub(super) struct Menu {
    rows: Vec<Vec<TrailNode>>,
    path: Vec<usize>,
    choices: Vec<usize>,
    has_clubhouse: bool,
}

impl Menu {
    pub(super) fn new(run: &Run) -> Option<Self> {
        Some(Self {
            rows: run.trail()?.to_vec(),
            path: run.trail_path().to_vec(),
            has_clubhouse: run.trail()?.len() > HOLES,
            choices: run.reachable_nodes().to_vec(),
        })
    }
}

pub(super) struct Layout {
    pub(super) board: Rect,
    top: i32,
    bottom: i32,
    node_w: i32,
    node_h: i32,
    rows: usize,
}

impl Layout {
    pub(super) fn new(w: usize, h: usize, rows: usize) -> Self {
        let (w, h) = (w as i32, h as i32);
        let width = (w - 8).min(if w > h { 330 } else { 220 });
        let board = Rect {
            x: (w - width) / 2,
            y: 4,
            w: width,
            h: h - 8,
        };
        Self {
            board,
            rows,
            top: board.y + if h < 220 { 30 } else { 38 },
            bottom: board.y + board.h - 31,
            node_w: ((width - 8) / 3 - 2).min(73),
            node_h: if h < 220 {
                13
            } else if h < 300 {
                17
            } else {
                22
            },
        }
    }

    fn node(&self, row: usize, node: usize, count: usize) -> Rect {
        let r = self.board;
        let lane = (r.w - 8) / 3;
        let x = if count == 1 {
            r.x + r.w / 2
        } else {
            r.x + r.w / 2 - lane + 2 * lane * node as i32 / (count as i32 - 1)
        };
        let y = self.bottom - (self.bottom - self.top) * row as i32 / (self.rows as i32 - 1);
        Rect {
            x: x - self.node_w / 2,
            y: y - self.node_h / 2,
            w: self.node_w,
            h: self.node_h,
        }
    }

    pub(super) fn target(&self, row: usize, node: usize, count: usize) -> Rect {
        let r = self.node_rect(row, node, count);
        Rect {
            x: r.x - 1,
            y: r.y - 3,
            w: r.w + 1,
            h: (r.h + 3).max(22),
        }
    }

    fn node_rect(&self, row: usize, node: usize, count: usize) -> Rect {
        let mut r = self.node(row, node, count);
        if row + 1 == self.rows && count == 1 {
            let width = 110.min(self.board.w - 8);
            r.x -= (width - r.w) / 2;
            r.w = width;
        }
        r
    }
}

pub(super) fn draw(c: &mut Canvas, menu: &Menu, index: usize, acorns: u32, touch: bool) {
    let layout = Layout::new(c.w, c.h, menu.rows.len());
    let b = layout.board;
    let row = menu.path.len() - 1;
    let choices = &menu.choices;
    panel(c, b.x, b.y, b.w, b.h);
    c.rect(b.x + 2, b.y + 2, b.w - 4, b.h - 5, FOREST[0]);

    round::centered(c, b, b.y + 6, "ACORN TRAIL", CREAM, 2);
    let acorn_x = b.x + b.w / 2 + 17;
    icon(c, "acorn", acorn_x, b.y + 22);
    font::draw(c, acorn_x + 7, b.y + 20, &acorns.to_string(), CREAM, 1);
    font::draw(
        c,
        b.x + b.w / 2 - 34,
        b.y + 20,
        &format!("HOLE {}/{HOLES}", index + 1),
        CREAM,
        1,
    );

    for y in (layout.top..=layout.bottom).step_by(12) {
        for x in (b.x + 8..b.x + b.w - 6).step_by(12) {
            let offset = (x + y) % 7;
            c.set(x + offset, y, FOREST[1]);
            c.set(x + offset + 1, y + 1, FOREST[1]);
        }
    }

    let rect = |row: usize, node| layout.node_rect(row, node, menu.rows[row].len());
    let centre = |r: Rect, y| (r.x as f32 + (r.w / 2) as f32, y as f32);
    for (i, nodes) in menu.rows.iter().enumerate() {
        for (j, node) in nodes.iter().enumerate() {
            let here = rect(i, j);
            for &next in &node.next {
                let there = rect(i + 1, next);
                let chosen = menu.path.get(i) == Some(&j);
                let (shade, glow) = if chosen && menu.path.get(i + 1) == Some(&next) {
                    (DIRT[3], Some(YELLOW))
                } else if chosen && i == row && choices.contains(&next) {
                    (GRASS[3], Some(PUTTING[3]))
                } else if i < row {
                    (FOREST[2], None)
                } else {
                    (GRASS[2], None)
                };
                let a: P = centre(here, here.y);
                let b: P = centre(there, there.y + there.h - 1);
                c.line(a, b, shade);
                if let Some(glow) = glow {
                    c.line((a.0 + 1.0, a.1), (b.0 + 1.0, b.1), glow);
                }
            }
        }
    }

    for (i, nodes) in menu.rows.iter().enumerate() {
        for (j, node) in nodes.iter().enumerate() {
            let r = rect(i, j);
            let choice = (i == row + 1)
                .then(|| choices.iter().position(|&next| next == j))
                .flatten();
            let grove = matches!(node.kind, TrailNodeKind::Grove { .. });
            let (fill, border) = if choice.is_some() {
                (PUTTING[4], GRASS[3])
            } else if grove {
                (YELLOW, DIRT[3])
            } else if i == row && menu.path[i] == j {
                (YELLOW, SAND[1])
            } else if i <= row + 1 && menu.path.get(i) != Some(&j) {
                (FOREST[1], FOREST[2])
            } else if i < row {
                (SAND[2], SAND[0])
            } else {
                (CREAM_DARK, SAND[0])
            };
            c.rect(r.x, r.y, r.w, r.h, border);
            c.rect(r.x + 1, r.y + 1, r.w - 2, r.h - 2, fill);
            let ink = if fill == FOREST[1] { CREAM_DARK } else { INK };
            if let TrailNodeKind::Grove { route, .. } = &node.kind {
                icon(c, "grove", r.x + 17, r.y + r.h / 2);
                let label = Rect { x: r.x + 27, w: r.w - 32, ..r };
                let y = r.y + (r.h - if r.h >= 17 { 11 } else { 5 }) / 2;
                round::centered(c, label, y, &route.name.to_uppercase(), INK, 1);
                if r.h >= 17 {
                    let stats = format!("P{} {}YD +{}", route.par, route.yards, route.bonus_acorns);
                    round::centered(c, label, y + 6, &stats, INK, 1);
                }
            } else if let Some(route) = node.hole() {
                let y = r.y + (r.h - 11) / 2;
                let units = if r.w < 45 { "Y" } else { "YD" };
                let stats = format!(
                    "P{} {}{units} +{}",
                    route.par, route.yards, route.bonus_acorns
                );
                round::centered(c, r, y, &stats, ink, 1);
                let name = route.modifier.name();
                let label = if font::width(name, 1) <= r.w - 2 {
                    name
                } else {
                    match route.modifier {
                        Modifier::NarrowFairway => "Narrow",
                        Modifier::FastGreens => "Fast Green",
                        Modifier::GoldenHour => "Golden Hr",
                        _ => name,
                    }
                };
                round::centered(c, r, y + 6, label, ink, 1);
            } else {
                let center = r.x + r.w / 2;
                if r.h >= 20 {
                    icon(c, "clubhouse", center, r.y + 7);
                    round::centered(c, r, r.y + r.h - 7, "CLUBHOUSE", ink, 1);
                } else if r.w >= 60 {
                    icon(c, "clubhouse", center - 20, r.y + r.h / 2);
                    font::draw(c, center - 11, r.y + (r.h - 5) / 2, "CLUBHOUSE", ink, 1);
                } else {
                    icon(c, "clubhouse", center, r.y + r.h / 2);
                }
            }
            if let Some(choice) = choice {
                c.rect(r.x - 1, r.y - 3, 7, 8, GRASS[1]);
                font::draw(c, r.x + 1, r.y - 2, &(choice + 1).to_string(), CREAM, 1);
            }
        }
    }

    round::centered(
        c,
        b,
        b.y + b.h - 19,
        "BONUS ACORNS AT PAR OR BETTER",
        CREAM_DARK,
        1,
    );
    let hint = if menu.has_clubhouse && touch {
        "TAP A GREEN NODE"
    } else if menu.has_clubhouse {
        "PICK A NUMBERED NODE"
    } else if touch {
        "TAP A GREEN HOLE"
    } else {
        "PICK A NUMBERED HOLE"
    };
    if !choices.is_empty() {
        round::centered(c, b, b.y + b.h - 11, hint, CREAM, 1);
    }
}
