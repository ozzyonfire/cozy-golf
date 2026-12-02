//! The illustrated Acorn Trail board and its shared drawing and touch geometry.

use golf_sim::run::{Goal, HOLES, Modifier, Run, TrailNode, TrailNodeKind};

use super::{acorn_pop, goal_label, icon, short_reward};
use crate::fx::{RunFrame, WALK_HOP_TICKS};
use crate::art::Art;
use crate::hud::Rect;
use crate::palette::{CREAM, DIRT, FOREST, GRASS, PUTTING, SAND, WATER, YELLOW};
use crate::{Canvas, Rgba, font, round};

#[derive(PartialEq, Eq)]
pub(super) struct Menu {
    rows: Vec<Vec<TrailNode>>,
    path: Vec<usize>,
    choices: Vec<usize>,
    destination: Option<usize>,
}

impl Menu {
    pub(super) fn new(run: &Run, walking: bool) -> Option<Self> {
        let rows = run.trail()?;
        let mut path = run.trail_path().to_vec();
        let destination = if walking { path.pop() } else { None };
        let choices = if walking {
            rows[path.len() - 1][path[path.len() - 1]].next.clone()
        } else {
            run.reachable_nodes().to_vec()
        };
        Some(Self { rows: rows.to_vec(), path, choices, destination })
    }
}

pub(super) struct Layout {
    pub(super) board: Rect,
    top: i32,
    bottom: i32,
    lane: i32,
    compact: bool,
    wide: bool,
    rows: usize,
}

impl Layout {
    pub(super) fn new(w: usize, h: usize, rows: usize, goal_lines: usize) -> Self {
        let (w, h) = (w as i32, h as i32);
        let width = (w - 8).min(if w > h { 344 } else { 224 });
        let board = Rect {
            x: (w - width) / 2,
            y: 4,
            w: width,
            h: h - 8,
        };
        let wide = width >= 230;
        let compact = h < 220 && wide;
        Self {
            board,
            rows,
            top: board.y + if compact { 23 } else { 37 },
            bottom: board.y + board.h - if wide { 49 } else { 58 } - 9 * goal_lines as i32,
            lane: (width - if wide { 36 } else { 8 }) / 3,
            compact,
            wide,
        }
    }

    fn node(&self, row: usize, column: usize, nodes: &[TrailNode]) -> Rect {
        let count = nodes.len();
        let center = self.board.x + self.board.w / 2;
        let x = if count == 1 {
            center
        } else {
            center - self.lane
                + 2 * self.lane * column as i32 / (count as i32 - 1)
                + [0, 1, -1][row % 3]
        };
        let y = self.bottom - (self.bottom - self.top) * row as i32 / (self.rows as i32 - 1);
        let h = ((self.bottom - self.top) / (self.rows as i32 - 1) - 1).clamp(12, 22);
        let w = match &nodes[column].kind {
            TrailNodeKind::Clubhouse => 55,
            TrailNodeKind::Meadow { .. } => 46,
            TrailNodeKind::Grove { route, .. } if self.compact => 66 + font::width(&route.name, 1),
            TrailNodeKind::Grove { route, .. } => (20 + font::width(&route.name, 1)).max(63),
            TrailNodeKind::Hole(_) => (self.lane - 1).min(if self.compact { 60 } else { 47 }),
        };
        Rect {
            x: x - w / 2,
            y: y - h / 2,
            w,
            h,
        }
    }

    pub(super) fn target(&self, row: usize, column: usize, nodes: &[TrailNode]) -> Rect {
        let plate = self.node(row, column, nodes);
        let h = plate.h.max(22);
        Rect {
            y: plate.y - (h - plate.h) / 2,
            h,
            ..plate
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Stop {
    Ahead,
    Passed,
    Stamped,
    Here,
    Choice(usize),
}

impl Menu {
    fn stop(&self, row: usize, column: usize) -> Stop {
        let current = self.path.len() - 1;
        match self.path.get(row) {
            Some(&taken) if taken == column && row == current => Stop::Here,
            Some(&taken) if taken == column => Stop::Stamped,
            _ if row == current + 1 => self
                .choices
                .iter()
                .position(|&next| next == column)
                .map_or(Stop::Passed, Stop::Choice),
            _ if row <= current => Stop::Passed,
            _ => Stop::Ahead,
        }
    }
}

pub(super) fn choice_goals<'a>(
    rows: &'a [Vec<TrailNode>],
    row: usize,
    choices: &'a [usize],
) -> impl Iterator<Item = (usize, u32, &'a Goal)> {
    choices.iter().enumerate().filter_map(move |(i, &column)| {
        let route = rows.get(row)?.get(column)?.hole()?;
        Some((i, route.par, route.goal.as_ref()?))
    })
}

pub(super) fn draw(c: &mut Canvas, menu: &Menu, index: usize, acorns: u32, touch: bool, fx: RunFrame) {
    let goals = choice_goals(&menu.rows, menu.path.len(), &menu.choices);
    let goal_lines = choice_goals(&menu.rows, menu.path.len(), &menu.choices).count();
    let layout = Layout::new(c.w, c.h, menu.rows.len(), goal_lines);
    let b = layout.board;
    paper(c, &layout, menu);
    let status = format!("HOLE {}/{HOLES}", index + 1);
    let center = b.x + b.w / 2;
    if layout.compact {
        round::centered(c, b, b.y + 8, "ACORN TRAIL", DIRT[1], 2);
        font::draw(c, b.x + 13, b.y + 10, &status, DIRT[2], 1);
        icon(c, "acorn", b.x + b.w - 31, b.y + 12);
        acorn_pop(c, b.x + b.w - 31, b.y + 12, fx.acorns);
        font::draw(c, b.x + b.w - 24, b.y + 10, &acorns.to_string(), DIRT[1], 1);
    } else {
        round::centered(c, b, b.y + 8, "ACORN TRAIL", DIRT[1], 2);
        let sprig = Art::get().sprite("trail_sprig");
        c.blit(sprig, center - 53, b.y + 13, false);
        c.blit(sprig, center + 53, b.y + 13, true);
        font::draw(c, center - 30, b.y + 22, &status, DIRT[2], 1);
        icon(c, "acorn", center + 13, b.y + 24);
        acorn_pop(c, center + 13, b.y + 24, fx.acorns);
        font::draw(c, center + 20, b.y + 22, &acorns.to_string(), DIRT[1], 1);
    }

    let rect = |row: usize, column| layout.node(row, column, &menu.rows[row]);
    // Lay down faded paths first so a branching trail keeps its strongest ink.
    for layer in 0..3 {
        for (row, nodes) in menu.rows.iter().enumerate() {
            for (column, node) in nodes.iter().enumerate() {
                let from = menu.stop(row, column);
                for &next in &node.next {
                    let to = menu.stop(row + 1, next);
                    let (priority, color) = match (from, to) {
                        (Stop::Stamped, Stop::Stamped | Stop::Here) => (2, DIRT[3]),
                        (Stop::Here, Stop::Choice(_)) => (2, GRASS[2]),
                        (Stop::Ahead | Stop::Choice(_), Stop::Ahead) => (1, SAND[0]),
                        _ => (0, SAND[1]),
                    };
                    if layer == priority {
                        let bend = if (row + column) % 2 == 0 { 1.0 } else { -1.0 };
                        footpath(c, rect(row, column), rect(row + 1, next), bend, color);
                    }
                }
            }
        }
    }

    for (row, nodes) in menu.rows.iter().enumerate() {
        for (column, node) in nodes.iter().enumerate() {
            let stop = menu.stop(row, column);
            draw_node(c, rect(row, column), node, stop, layout.compact, menu.destination.is_none());
        }
    }

    if let (Some(next), Some(age)) = (menu.destination, fx.walk) {
        let row = menu.path.len() - 1;
        let column = menu.path[row];
        let from = badge_center(rect(row, column));
        let to = badge_center(rect(row + 1, next));
        let bend = if (row + column) % 2 == 0 { 1.0 } else { -1.0 };
        let t = (f32::from(age) / f32::from(WALK_HOP_TICKS)).min(1.0);
        let (x, y) = path_point(from, to, bend, t);
        let hop = 7.0 * golf_sim::math::sin(t * std::f32::consts::TAU).abs();
        c.ellipse((x, y + 3.0), 4.0, 1.5, DIRT[3], 0.72);
        icon(c, "trail_golfer", x.round() as i32, (y - hop).round() as i32);
    }

    let hint = if touch {
        "TAP A GREEN STOP"
    } else {
        "PRESS A NUMBER TO CHOOSE"
    };
    let footer = b.y + b.h - if layout.wide { 37 } else { 45 };
    let first_line = footer - 9 * goal_lines as i32;
    if !menu.choices.is_empty() {
        round::centered(c, b, first_line, hint, FOREST[1], 1);
    }
    for (line, (choice, par, goal)) in goals.enumerate() {
        let label = format!("{}  {}  {}", choice + 1, goal_label(goal.rule, par), short_reward(goal.reward));
        let y = first_line + 8 + 9 * line as i32;
        let w = font::width(&label, 1) + 10;
        c.rect(center - w / 2, y - 1, w, 8, SAND[3]);
        round::centered(c, b, y, &label, FOREST[1], 1);
    }
    round::centered(
        c,
        b,
        footer + 7,
        "BONUS ACORNS AT PAR OR BETTER",
        DIRT[2],
        1,
    );
    legend(c, b, footer + 14, layout.wide);
}

fn footpath(c: &mut Canvas, from: Rect, to: Rect, bend: f32, color: Rgba) {
    let a = badge_center(from);
    let b = badge_center(to);
    let dx = (b.0 - a.0) as f32;
    let dy = (b.1 - a.1) as f32;
    let steps = ((dx * dx + dy * dy).sqrt() / 4.7).ceil() as i32;
    for step in 1..steps {
        let (x, y) = path_point(a, b, bend, step as f32 / steps as f32);
        c.rect(x.round() as i32, y.round() as i32, 2, 1 + i32::from(step % 3 == 0), color);
    }
}

fn path_point((ax, ay): (i32, i32), (bx, by): (i32, i32), bend: f32, t: f32) -> (f32, f32) {
    let dx = (bx - ax) as f32;
    let dy = (by - ay) as f32;
    let arc = 4.0 * t * (1.0 - t);
    let sway = bend * (dx.abs() * 0.05).min(dy.abs() * 0.18);
    let eased = t + 0.4 * t * (1.0 - t) * (2.0 * t - 1.0);
    (ax as f32 + dx * t + bend * 7.0 * arc, ay as f32 + dy * eased + sway * arc)
}

fn badge_center(r: Rect) -> (i32, i32) {
    (r.x + 8, r.y + r.h / 2)
}

fn clipped_rect(c: &mut Canvas, r: Rect, color: Rgba) {
    c.rect(r.x, r.y + 2, r.w, r.h - 4, color);
    for y in [r.y, r.y + r.h - 1] {
        c.rect(r.x + 2, y, r.w - 4, 1, color);
    }
    for y in [r.y + 1, r.y + r.h - 2] {
        c.rect(r.x + 1, y, r.w - 2, 1, color);
    }
}

fn draw_node(c: &mut Canvas, r: Rect, node: &TrailNode, stop: Stop, compact: bool, golfer_here: bool) {
    let (x, y) = badge_center(r);
    let (rim, fill, ink) = match stop {
        Stop::Here => (DIRT[3], SAND[3], DIRT[1]),
        Stop::Choice(_) => (GRASS[1], PUTTING[4], FOREST[0]),
        Stop::Stamped => (DIRT[3], SAND[3], DIRT[2]),
        Stop::Passed => (SAND[1], SAND[3], DIRT[2]),
        Stop::Ahead => (SAND[0], SAND[4], DIRT[1]),
    };
    let (sprite, title) = match &node.kind {
        TrailNodeKind::Hole(_) => ("trail_flag", None),
        TrailNodeKind::Grove { route, .. } => ("grove", Some(route.name.as_str())),
        TrailNodeKind::Clubhouse => ("clubhouse", Some("CLUBHOUSE")),
        TrailNodeKind::Meadow { .. } => ("trail_meadow", Some("MEADOW")),
    };
    let plate = matches!(stop, Stop::Choice(_) | Stop::Here);
    if plate {
        clipped_rect(c, r, rim);
        clipped_rect(
            c,
            Rect {
                x: r.x + 1,
                y: r.y + 1,
                w: r.w - 2,
                h: r.h - 2,
            },
            fill,
        );
    }
    let radius = if compact { 6.5 } else { 8.0 };
    let center = (x as f32 + 0.5, y as f32 + 0.5);
    c.ellipse(center, radius, radius, rim, 1.0);
    let badge_fill = if stop == Stop::Here { YELLOW } else { fill };
    c.ellipse(center, radius - 1.0, radius - 1.0, badge_fill, 1.0);
    let faded = match stop {
        Stop::Passed => Some([SAND[1], SAND[2], SAND[3]]),
        Stop::Stamped => Some([DIRT[2], SAND[0], SAND[2]]),
        _ => None,
    };
    if golfer_here && stop == Stop::Here && sprite == "trail_flag" {
        icon(c, "trail_golfer", x, y);
    } else {
        stamp(c, sprite, x, y, faded);
    }

    let label = x + 8;
    if let Some(title) = title {
        let top = if node.hole().is_some() && !compact {
            y - 6
        } else {
            y - 2
        };
        draw_label(c, label, top, title, ink, plate);
    }
    if let Some(route) = node.hole() {
        let stats_y = if compact {
            y - 2
        } else if title.is_some() {
            y + 1
        } else {
            y - 5
        };
        let stats_x = label
            + if compact {
                title.map_or(0, |name| font::width(name, 1) + 4)
            } else {
                0
            };
        let par = format!("P{}", route.par);
        let yards = format!("{}Y", route.yards);
        draw_label(c, stats_x, stats_y, &par, ink, plate);
        draw_label(c, stats_x + 9, stats_y, &yards, ink, plate);
        let (mx, my) = if compact || title.is_some() {
            (stats_x + 28, stats_y + 2)
        } else {
            (label + 3, stats_y + 8)
        };
        if !plate {
            c.rect(mx - 3, my - 3, 16, 7, SAND[4]);
        }
        stamp(c, modifier_sprite(route.modifier), mx, my, faded);
        draw_label(
            c,
            mx + 5,
            my - 2,
            &format!("+{}", route.bonus_acorns),
            ink,
            plate,
        );
    }
    match stop {
        Stop::Choice(index) => {
            // A keycap overlaps the badge, inside the colored touch plate.
            let y = r.y + 1;
            c.rect(r.x + 1, y, 6, 7, GRASS[1]);
            font::draw(c, r.x + 2, y + 1, &(index + 1).to_string(), CREAM, 1);
        }
        Stop::Here if sprite != "trail_flag" => icon(c, "trail_golfer", r.x + 4, y - 1),
        Stop::Stamped => {
            for (dx, dy) in [(0, 1), (1, 2), (2, 1), (3, 0), (4, -1)] {
                c.set(r.x + 1 + dx, y + 3 + dy, DIRT[1]);
            }
        }
        _ => {}
    }
}

fn draw_label(c: &mut Canvas, x: i32, y: i32, label: &str, ink: Rgba, plate: bool) {
    if !plate {
        c.rect(x - 1, y - 1, font::width(label, 1) + 2, 7, SAND[4]);
    }
    font::draw(c, x, y, label, ink, 1);
}

fn stamp(c: &mut Canvas, name: &str, x: i32, y: i32, faded: Option<[Rgba; 3]>) {
    let sprite = Art::get().sprite(name);
    if let Some(ramp) = faded {
        for (i, p) in sprite.px.iter().enumerate() {
            if let Some(Rgba(r, g, b, _)) = p {
                let value = (3 * u16::from(*r) + 6 * u16::from(*g) + u16::from(*b)) / 10;
                let shade = if value < 90 {
                    0
                } else if value < 155 {
                    1
                } else {
                    2
                };
                c.set(
                    x + (i % sprite.w) as i32 - sprite.ax,
                    y + (i / sprite.w) as i32 - sprite.ay,
                    ramp[shade],
                );
            }
        }
    } else {
        c.blit(sprite, x, y, false);
    }
}

fn modifier_sprite(modifier: Modifier) -> &'static str {
    match modifier {
        Modifier::FastGreens => "trail_fast",
        Modifier::Soggy => "trail_soggy",
        Modifier::GoldenHour => "trail_golden",
        Modifier::Breezy => "trail_breezy",
        Modifier::Wooded => "trail_wooded",
        Modifier::NarrowFairway => "trail_narrow",
    }
}

fn legend(c: &mut Canvas, b: Rect, y: i32, wide: bool) {
    let modifiers = [
        Modifier::FastGreens,
        Modifier::NarrowFairway,
        Modifier::Soggy,
        Modifier::GoldenHour,
        Modifier::Wooded,
        Modifier::Breezy,
    ];
    let cols = if wide { 3 } else { 2 };
    let w = ((b.w - 8) / cols as i32).min(78);
    let left = b.x + (b.w - w * cols as i32) / 2;
    for (i, modifier) in modifiers.into_iter().enumerate() {
        let x = left + (i % cols) as i32 * w;
        let y = y + (i / cols) as i32 * 8;
        icon(c, modifier_sprite(modifier), x + 3, y + 2);
        font::draw(c, x + 8, y, modifier.name(), DIRT[2], 1);
    }
}

fn paper(c: &mut Canvas, layout: &Layout, menu: &Menu) {
    let b = layout.board;
    clipped_rect(c, Rect { y: b.y + 2, ..b }, DIRT[1]);
    clipped_rect(c, b, SAND[0]);
    clipped_rect(
        c,
        Rect {
            x: b.x + 1,
            y: b.y + 1,
            w: b.w - 2,
            h: b.h - 2,
        },
        SAND[4],
    );
    let bottom = b.y + b.h;
    let right = b.x + b.w;
    c.rect(b.x + 5, b.y + 3, b.w - 10, 1, SAND[2]);
    c.rect(b.x + 5, bottom - 4, b.w - 10, 1, SAND[2]);
    c.rect(b.x + 3, b.y + 5, 1, b.h - 10, SAND[3]);
    c.rect(right - 4, b.y + 5, 1, b.h - 10, SAND[3]);
    for y in (b.y + 6..bottom - 4).step_by(5) {
        for x in (b.x + 5..right - 6).step_by(7) {
            let n = (x * 23 + y * 17) % 29;
            if n < 12 {
                c.set(x + n % 5, y + n % 4, SAND[3]);
            }
        }
    }

    // Use the openings around single stops for landmarks. Trails and their
    // labels are drawn over the scenery.
    let left = b.x + layout.lane / 2 + if layout.wide { -4 } else { 2 };
    let right_bank = right - (left - b.x);
    let mut clubhouses = 0;
    for (row, nodes) in menu.rows.iter().enumerate() {
        let r = layout.node(row, 0, nodes);
        let y = r.y + r.h / 2;
        match &nodes[0].kind {
            TrailNodeKind::Grove { .. } => {
                thicket(c, left, y + 2, true);
                thicket(c, right_bank, y - 1, false);
            }
            TrailNodeKind::Clubhouse => {
                let (flower_x, tree_x) = if clubhouses % 2 == 0 {
                    (left, right_bank)
                } else {
                    (right_bank, left)
                };
                flowers(c, flower_x, y);
                thicket(c, tree_x, y - 1, clubhouses % 2 != 0);
                clubhouses += 1;
            }
            TrailNodeKind::Meadow { .. } => {
                flowers(c, left, y);
                flowers(c, right_bank, y + 1);
            }
            TrailNodeKind::Hole(_) if row == 0 => {
                flowers(c, left, y + 1);
                pond(c, right_bank, y - 1);
            }
            TrailNodeKind::Hole(_) if nodes.len() == 2 && !layout.compact => {
                let x = b.x + b.w / 2 + [8, -12, 0][row % 3];
                meadow(c, x, y, 14 + row as i32 % 6);
                icon(c, "trail_grass", x - 5, y);
                icon(c, "trail_grass", x + 6, y + 2);
            }
            _ => {}
        }
    }
    let center = b.x + b.w / 2;
    let footer = bottom - if layout.wide { 41 } else { 49 };
    c.rect(center - b.w / 2 + 8, footer, b.w - 16, 1, SAND[2]);
    for y in (layout.top + 18..layout.bottom - 10).step_by(19) {
        for x in [b.x + 8 + y % 3, right - 9 - y % 4] {
            c.set(x - 1, y - 1, SAND[1]);
            c.rect(x, y, 2, 1, SAND[1]);
        }
    }
}

fn thicket(c: &mut Canvas, x: i32, y: i32, left: bool) {
    let direction = if left { 1 } else { -1 };
    meadow(c, x, y + 3, 16);
    icon(c, "trail_tree", x + direction * 2, y);
    icon(c, "trail_oak", x - direction * 8, y + 5);
    icon(c, "trail_tree", x + direction * 10, y + 6);
    c.set(x - 6, y + 6, GRASS[3]);
    c.set(x + 3, y + 7, GRASS[3]);
    c.set(x + 11, y - 3, SAND[1]);
}

fn meadow(c: &mut Canvas, x: i32, y: i32, width: i32) {
    let p = (x as f32, y as f32);
    let width = width as f32;
    c.ellipse_ring(p, width, 5.0, SAND[3], 1.0);
    c.ellipse((p.0 + 1.0, p.1 + 1.0), width - 4.0, 3.0, SAND[3], 1.0);
}

fn flowers(c: &mut Canvas, x: i32, y: i32) {
    meadow(c, x, y + 4, 17);
    icon(c, "trail_oak", x - 6, y + 4);
    for (dx, dy) in [(-14, 4), (2, 4), (8, 1), (12, 6)] {
        icon(c, "trail_bloom", x + dx, y + dy);
    }
}

fn pond(c: &mut Canvas, x: i32, y: i32) {
    let (px, py) = (x as f32, y as f32);
    c.ellipse((px + 2.0, py + 1.0), 17.0, 7.0, SAND[2], 1.0);
    c.ellipse((px - 4.0, py - 2.0), 10.0, 6.0, SAND[2], 1.0);
    c.ellipse((px + 2.0, py + 1.0), 14.0, 5.0, WATER[3], 1.0);
    c.ellipse((px - 4.0, py - 2.0), 8.0, 4.0, WATER[3], 1.0);
    c.ellipse((px + 3.0, py + 2.0), 12.0, 3.0, WATER[4], 1.0);
    c.rect(x - 8, y - 3, 5, 1, WATER[5]);
    c.rect(x + 3, y + 2, 7, 1, WATER[5]);
    for (dx, dy) in [(-12, 4), (7, -4), (13, -2)] {
        icon(c, "trail_grass", x + dx, y + dy);
    }
}
