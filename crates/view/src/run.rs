//! Run cards, touch targets and the compact in-play bag status.

use std::borrow::Cow;

use golf_sim::World;
use golf_sim::stamps::Stamp;
use golf_sim::content::{ItemEffect, Reward, Upgrade};
use golf_sim::r#gen::GroveTwist;
use golf_sim::run::{GoalReward, GoalRule, HOLES, Modifier, RoutePreview, Run, RunPhase, RunReplay};

use crate::art::Art;
use crate::fx::{self, AcornFrame, RunFrame, WALK_MAP_TICKS};
use crate::hud::{Rect, panel};
use crate::palette::{CREAM_DARK, DIRT, GRASS, INK, SAND, SHADOW, YELLOW};
use crate::{Canvas, font, round, yards};

mod caddie;
mod clubhouse;
mod meadow;
mod trail;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PouchItem {
    pub id: String,
    pub name: String,
    pub description: String,
    pub unavailable: Option<&'static str>,
}

impl PouchItem {
    pub fn from_card(card: &Upgrade, world: &World) -> Option<Self> {
        let Reward::Item { effect } = card.reward else {
            return None;
        };
        let unavailable = world.can_use_item(effect).err();
        Some(Self {
            id: card.id.clone(),
            name: card.name.clone(),
            description: card.description.clone(),
            unavailable,
        })
    }
}

pub(crate) fn active_item_label(effect: ItemEffect) -> &'static str {
    match effect {
        ItemEffect::StillAir => "STILL AIR",
        ItemEffect::LaserLine => "LASER LINE",
        ItemEffect::SandRake => "SAND RAKE",
        ItemEffect::LuckyTee => "LUCKY TEE",
        ItemEffect::Mulligan => "MULLIGAN",
    }
}

pub const GOAL_TOAST: &str = "Goal met!";

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Screen {
    Start,
    Caddie,
    Offer,
    Route,
    Clubhouse,
    Meadow,
    Intro,
    End,
}

#[derive(PartialEq, Eq)]
pub(crate) struct Menu {
    screen: Screen,
    index: usize,
    acorns: u32,
    delta: i64,
    offers: Vec<Card>,
    caddies: Vec<caddie::Card>,
    rung_menu: Option<caddie::RungMenu>,
    rung_badge: Option<usize>,
    acorn_cap: u32,
    caddie: Option<String>,
    complete: bool,
    new_stamps: Vec<Stamp>,
    daily_end: Option<DailyEnd>,
    finished: usize,
    relics: Vec<String>,
    routes: Vec<RoutePreview>,
    trail: Option<trail::Menu>,
    clubhouse: Option<clubhouse::Menu>,
    meadow: Option<meadow::Menu>,
    route_bonus: u32,
    modifier: Option<Modifier>,
    grove_twist: Option<GroveTwist>,
    goal: Option<(GoalRule, GoalReward)>,
    goal_toast: bool,
    fx: RunFrame,
    hole_name: String,
    par: u32,
    yards: i32,
    touch: bool,
}

#[derive(PartialEq, Eq)]
pub struct DailyEnd {
    pub label: &'static str,
    pub result: String,
    pub new_stamps: Vec<Stamp>,
}

#[derive(PartialEq, Eq)]
struct Card {
    id: String,
    name: String,
    description: String,
    category: &'static str,
}

impl From<&Upgrade> for Card {
    fn from(upgrade: &Upgrade) -> Self {
        Self {
            id: upgrade.id.clone(),
            name: upgrade.name.to_uppercase(),
            description: upgrade.description.to_uppercase(),
            category: match upgrade.reward {
                Reward::Club { .. } => "CLUB",
                Reward::Relic { .. } => "BALL RELIC",
                Reward::Item { .. } => "SINGLE USE",
            },
        }
    }
}

impl Menu {
    pub(crate) fn new(
        run: &Run, screen: Screen, touch: bool, daily_end: Option<DailyEnd>, goal_toast: bool,
        fx: RunFrame,
    ) -> Self {
        let hole = &run.world().hole;
        let walking_map = fx.walk.is_some_and(|age| age < WALK_MAP_TICKS);
        Self {
            screen,
            index: run.index() - usize::from(walking_map),
            acorns: run.acorns(),
            delta: i64::from(run.world().strokes) - i64::from(run.world().hole.par),
            offers: run
                .offers()
                .map(Card::from)
                .collect(),
            caddies: if screen == Screen::Caddie {
                run.caddies().map(|(card, lock)| caddie::Card::new(run, card, lock)).collect()
            } else {
                Vec::new()
            },
            rung_menu: if screen == Screen::Caddie { caddie::RungMenu::new(run) } else { None },
            rung_badge: (screen == Screen::End && run.rules_version() >= RunReplay::RUNG_VERSION)
                .then_some(run.rung()),
            acorn_cap: run.acorn_cap(),
            caddie: run.caddie().map(|caddie| caddie.id.clone()),
            complete: run.phase() == RunPhase::Complete,
            new_stamps: if screen == Screen::End && daily_end.is_none() { run.new_stamps().collect() } else { Vec::new() },
            daily_end,
            finished: run.scores().iter().filter(|s| s.strokes.is_some()).count(),
            relics: run.relics().map(|(u, _)| u.id.clone()).collect(),
            routes: if screen == Screen::Route && run.trail().is_none() {
                run.routes().cloned().collect()
            } else {
                Vec::new()
            },
            trail: if screen == Screen::Route || walking_map { trail::Menu::new(run, walking_map) } else { None },
            clubhouse: (screen == Screen::Clubhouse).then(|| clubhouse::Menu::new(run)),
            modifier: run.modifier(),
            route_bonus: run.route_bonus(),
            meadow: (screen == Screen::Meadow).then(|| meadow::Menu::new(run)).flatten(),
            grove_twist: run.grove_twist(),
            goal: run.goal().map(|goal| (goal.rule, goal.reward)),
            goal_toast: goal_toast && matches!(screen, Screen::Offer | Screen::End),
            fx,
            hole_name: hole.name.to_uppercase(),
            par: hole.par,
            yards: yards(hole.tee.dist_xy(hole.cup)),
            touch,
        }
    }
}

#[derive(PartialEq, Eq)]
pub(crate) struct Status<'a> {
    index: usize,
    acorns: u32,
    relics: Vec<(Cow<'a, str>, bool)>,
    modifier: Option<Modifier>,
    caddie: Option<Cow<'a, str>>,
    goal: Option<(GoalRule, GoalReward, u32, bool)>,
    goal_toast: bool,
    fx: RunFrame,
}

impl<'a> Status<'a> {
    pub(crate) fn new(run: &'a Run, goal_toast: bool, fx: RunFrame) -> Self {
        Self {
            index: run.index(),
            acorns: fx.acorns.map_or(run.acorns(), |frame| frame.count),
            modifier: run.modifier(),
            caddie: run.caddie().map(|caddie| Cow::Borrowed(caddie.id.as_str())),
            goal: run.goal().map(|goal| (goal.rule, goal.reward, run.world().hole.par, run.goal_met())),
            goal_toast,
            fx,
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
            modifier: self.modifier,
            goal: self.goal,
            goal_toast: self.goal_toast,
            fx: self.fx,
            caddie: self.caddie.map(|id| Cow::Owned(id.into_owned())),
            relics: self
                .relics
                .into_iter()
                .map(|(id, available)| (Cow::Owned(id.into_owned()), available))
                .collect(),
        }
    }
}

pub struct Layout {
    pub action: Option<Rect>,
    pub rest: Option<Rect>,
    pub rung_buttons: Option<[Rect; 2]>,
    offers: [Rect; 3],
    card_count: usize,
    card: Rect,
}

impl Layout {
    pub fn cards(&self) -> &[Rect] {
        &self.offers[..self.card_count]
    }
}

pub fn layout_for_run(w: usize, h: usize, screen: Screen, run: &Run, daily_end: Option<&DailyEnd>) -> Layout {
    if screen == Screen::Caddie {
        return caddie::layout(w as i32, h as i32, run.caddies().len(), run.shows_rungs());
    }
    if screen == Screen::Route && let Some(rows) = run.trail() {
        let next = run.trail_row() + 1;
        let choices = run.reachable_nodes();
        let goal_lines = trail::choice_goals(rows, next, choices).count();
        let map = trail::Layout::new(w, h, rows.len(), goal_lines);
        let mut offers = [Rect { x: 0, y: 0, w: 0, h: 0 }; 3];
        for (&node, target) in choices.iter().zip(&mut offers) {
            *target = map.target(next, node, &rows[next]);
        }
        return Layout { action: None, rest: None, rung_buttons: None, offers, card_count: choices.len(), card: map.board };
    }
    let count = match screen {
        Screen::Offer => run.offers().len(),
        Screen::Route => run.routes().len(),
        Screen::Clubhouse => 3,
        Screen::Meadow => run.meadow_event().map_or(0, |event| event.choices.len()),
        Screen::End => daily_end.map_or_else(|| run.new_stamps().count(), |end| end.new_stamps.len()),
        _ => 0,
    };
    layout_menu(w, h, screen, count, daily_end.is_some(), screen == Screen::Intro && run.goal().is_some())
}

pub fn layout(w: usize, h: usize, screen: Screen, card_count: usize) -> Layout {
    layout_menu(w, h, screen, card_count, false, false)
}

const DAILY_BEST_HEIGHT: i32 = 24;

fn layout_menu(w: usize, h: usize, screen: Screen, card_count: usize, daily_best: bool, intro_goal: bool) -> Layout {
    if screen == Screen::Caddie {
        return caddie::layout(w as i32, h as i32, card_count, false);
    }
    if screen == Screen::Clubhouse {
        return clubhouse::layout(w as i32, h as i32);
    }
    if screen == Screen::Meadow {
        return meadow::layout(w as i32, h as i32, card_count);
    }
    let (w, h) = (w as i32, h as i32);
    let wide = w >= 380 && h >= 150;
    if screen == Screen::Route {
        let card_w = (w - 16).min(if wide { 414 } else { 240 });
        let card_h = if wide {
            146
        } else if h < 215 {
            40
        } else {
            57
        };
        let body_h = if wide {
            card_h
        } else {
            37 + card_count as i32 * (card_h + 5)
        };
        let card = Rect {
            x: (w - card_w) / 2,
            y: ((h - body_h) / 2).max(1),
            w: card_w,
            h: body_h,
        };
        let offers = std::array::from_fn(|i| {
            if wide {
                let bw = (card_w - 24 - 8 * (card_count as i32 - 1)) / card_count.max(1) as i32;
                Rect {
                    x: card.x + 12 + i as i32 * (bw + 8),
                    y: card.y + 61,
                    w: bw,
                    h: 73,
                }
            } else {
                Rect {
                    x: card.x + 28,
                    y: card.y + 35 + i as i32 * (card_h + 5),
                    w: card_w - 36,
                    h: card_h,
                }
            }
        });
        return Layout {
            action: None,
            rest: None,
            rung_buttons: None,
            offers,
            card_count,
            card,
        };
    }
    let short = h < 180;
    let compact_offers = !wide && h < 215;
    let card_w = (w - 16).min(if screen == Screen::Offer { 376 } else { 224 });
    let body_h = match screen {
        Screen::Offer if wide => 140,
        Screen::Offer if compact_offers => 109,
        Screen::Offer => 205,
        Screen::Start | Screen::Intro | Screen::End if short => 88,
        Screen::Start | Screen::Intro | Screen::End => 134,
        Screen::Caddie | Screen::Route | Screen::Clubhouse | Screen::Meadow => unreachable!(),
    };
    let body_h = body_h + if screen == Screen::End && card_count > 0 { 27 } else { 0 };
    let body_h = body_h + if daily_best { DAILY_BEST_HEIGHT } else { 0 };
    let body_h = body_h + if intro_goal { 24 } else { 0 };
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
        action: (screen != Screen::Offer).then_some(action),
        rest: None,
        rung_buttons: None,
        offers,
        card_count: if screen == Screen::Offer { card_count } else { 0 },
        card,
    }
}

pub(crate) fn icon(c: &mut Canvas, name: &str, x: i32, y: i32) {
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

fn bonus_label(bonus: u32) -> String {
    let acorns = if bonus == 1 { "ACORN" } else { "ACORNS" };
    format!("+{bonus} {acorns} AT PAR OR BETTER")
}

pub(crate) fn draw(c: &mut Canvas, menu: &Menu) {
    c.rect_blend(0, 0, c.w as i32, c.h as i32, SHADOW, 0.42);
    if menu.screen == Screen::Caddie {
        caddie::draw(c, &menu.caddies, menu.touch, menu.rung_menu.as_ref());
        return;
    }
    let acorns = menu.fx.acorns.map_or(menu.acorns, |frame| frame.count);
    if let Some(trail) = &menu.trail {
        trail::draw(c, trail, menu.index, acorns, menu.touch, menu.fx);
        if let Some(age) = menu.fx.walk {
            fx::trail_iris(c, age);
        }
        return;
    }
    if let Some(clubhouse) = &menu.clubhouse {
        clubhouse::draw(c, clubhouse, menu.acorns, menu.touch, menu.fx.acorns);
        return;
    }
    if menu.screen == Screen::Meadow {
        if let Some(meadow) = &menu.meadow {
            meadow::draw(c, meadow, acorns, menu.touch, menu.fx.acorns);
        }
        return;
    }
    let new_stamps = menu.daily_end.as_ref().map_or(&menu.new_stamps, |end| &end.new_stamps);
    let card_count = match menu.screen {
        Screen::Offer => menu.offers.len(),
        Screen::Route => menu.routes.len(),
        Screen::End => new_stamps.len(),
        _ => 0,
    };
    let intro_goal = menu.screen == Screen::Intro && menu.goal.is_some();
    let lay = layout_menu(c.w, c.h, menu.screen, card_count, menu.daily_end.is_some(), intro_goal);
    let r = lay.card;
    let short = c.h < 180 && matches!(menu.screen, Screen::Start | Screen::Intro | Screen::End);
    let row = |offset| r.y + if short { offset * 2 / 3 } else { offset };
    let badge = if short { icon } else { large_icon };
    panel(c, r.x, r.y, r.w, r.h);
    match menu.screen {
        Screen::Start => {
            badge(c, "acorn", r.x + r.w / 2, row(16));
            copy(c, r, row(29), "ACORN TRAIL", if short { 2 } else { 3 });
            copy(
                c,
                r,
                row(51),
                &format!("{HOLES} HOLES  /  {acorns} ACORNS"),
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
                format!("UNDER PAR EARNS ONE, UP TO {}.", menu.acorn_cap)
            };
            copy(c, r, row(91), &refill, 1);
            copy(
                c,
                r,
                row(109),
                if r.w < 156 {
                    "PICK AFTER EACH HOLE."
                } else {
                    "PICK A REWARD AND YOUR ROUTE."
                },
                1,
            );
            round::action(c, lay.action.unwrap(), "TEE OFF");
        }
        Screen::Offer => {
            let compact = lay.offers[0].h < 30;
            let header = if compact { 5 } else { 11 };
            copy(c, r, r.y + header, "PICK A REWARD", 2);
            let balance_y = r.y + if compact { 18 } else { 29 };
            copy(
                c,
                r,
                balance_y,
                &format!(
                    "HOLE {}   {}   /   {} ACORNS",
                    menu.index + 1,
                    round::par_label(menu.delta),
                    acorns
                ),
                1,
            );
            acorn_pop(c, r.x + r.w - 10, balance_y + 2, menu.fx.acorns);
            for (i, (&b, upgrade)) in lay.cards().iter().zip(&menu.offers).enumerate() {
                let wide = b.h > 45;
                panel(c, b.x, b.y, b.w, b.h);
                c.rect(b.x + 2, b.y + 2, b.w - 4, b.h - 5, SAND[4]);
                let label = upgrade.category;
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
        Screen::Route => draw_routes(c, &lay, menu),
        Screen::Caddie | Screen::Clubhouse | Screen::Meadow => unreachable!(),
        Screen::Intro => {
            if let Some(id) = &menu.caddie {
                caddie::mini(c, id, r.x + 15, row(13) + 4);
            }
            copy(
                c,
                r,
                row(13),
                &format!("HOLE {} / {HOLES}", menu.index + 1),
                2,
            );
            copy(c, r, row(35), &menu.hole_name, 3);
            copy(
                c,
                r,
                row(59),
                &format!("PAR {}  /  {} YD", menu.par, menu.yards),
                2,
            );
            if let Some(twist) = menu.grove_twist {
                line(c, r, row(76));
                copy(c, r, row(85), &twist.name().to_uppercase(), 2);
                description(c, r, row(104), &twist.description().to_uppercase());
            } else if let Some(modifier) = menu.modifier {
                line(c, r, row(76));
                copy(c, r, row(85), &modifier.name().to_uppercase(), 2);
                copy(c, r, row(107), &bonus_label(menu.route_bonus), 1);
            }
            if let Some((rule, reward)) = menu.goal {
                let y = r.y + r.h - 24;
                line(c, r, y);
                copy(c, r, y + 5, &format!("GOAL  {}", goal_label(rule, menu.par)), 1);
                copy(c, r, y + 14, match reward {
                    GoalReward::Acorn => "REWARD  +1 ACORN",
                    GoalReward::ClubhouseDiscount => "1 ACORN OFF AT NEXT SHOP",
                }, 1);
            }
            round::action(c, lay.action.unwrap(), "TEE OFF");
        }
        Screen::End => {
            if let Some(id) = &menu.caddie {
                caddie::mini(c, id, r.x + 15, row(15));
            }
            if let Some(rung) = menu.rung_badge {
                let badge = Rect { x: r.x + r.w - 41, y: row(9), w: 34, h: 12 };
                c.rect(badge.x, badge.y, badge.w, badge.h, SAND[4]);
                copy(c, badge, badge.y + 4, &format!("RUNG {rung}"), 1);
            }
            let complete = menu.complete;
            let bounce = menu.fx.grove.map_or(0, |(_, age)| fx::grove_bounce(age));
            if let Some((seed, age)) = menu.fx.grove {
                fx::grove_petals(c, seed, age, r);
            }
            if complete && menu.grove_twist.is_some() {
                let center = r.x + r.w / 2;
                badge(c, "grove", center, row(15) + bounce - if short { 0 } else { 2 });
                c.rect(r.x + 9, row(26) + bounce, r.w - 18, 13, DIRT[3]);
                c.rect(r.x + 10, row(26) + bounce, r.w - 20, 12, YELLOW);
            } else {
                badge(c, "acorn", r.x + r.w / 2, row(15));
            }
            copy(
                c,
                r,
                row(27) + bounce,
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
                &format!("ACORNS LEFT     {acorns}"),
                1,
            );
            acorn_pop(c, r.x + r.w - 12, row(71), menu.fx.acorns);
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
            if !new_stamps.is_empty() {
                crate::stamps::receipt(c, Rect {
                    x: r.x + 7,
                    y: r.y + r.h - 28 - if menu.daily_end.is_some() { DAILY_BEST_HEIGHT } else { 0 },
                    w: r.w - 14,
                    h: 23,
                }, new_stamps);
            }
            if let Some(end) = &menu.daily_end {
                let y = r.y + r.h - DAILY_BEST_HEIGHT;
                line(c, r, y);
                copy(c, r, y + 5, end.label, 1);
                copy(c, r, y + 13, &end.result, 1);
            }
            round::action(c, lay.action.unwrap(), "BACK TO TITLE");
        }
    }
    if menu.goal_toast {
        goal_toast(c, 5);
    }
    if let Some(stamp) = menu.fx.stamp
        && matches!(menu.screen, Screen::Offer | Screen::End)
    {
        stamp_toast(c, if menu.goal_toast { 24 } else { 5 }, stamp);
    }
    if let Some(age) = menu.fx.walk {
        fx::trail_iris(c, age);
    }
}

fn draw_routes(c: &mut Canvas, lay: &Layout, menu: &Menu) {
    let r = lay.card;
    copy(c, r, r.y + 8, "CHOOSE YOUR ROUTE", 2);
    copy(
        c,
        r,
        r.y + 23,
        &format!(
            "HOLE {} / {HOLES}   {}",
            menu.index + 2,
            if menu.touch {
                "TAP A CARD"
            } else {
                "CLICK OR PRESS A NUMBER"
            }
        ),
        1,
    );
    let cards = lay.cards();
    let Some(first) = cards.first() else { return };
    let last = cards.last().unwrap();
    let wide = first.h > 60;
    if wide {
        let left = first.x + first.w / 2;
        let right = last.x + last.w / 2;
        let spine_y = r.y + 53;
        c.rect(left, spine_y, right - left + 1, 1, GRASS[3]);
        icon(c, "acorn", r.x + r.w / 2, r.y + 43);
        c.rect(r.x + r.w / 2, r.y + 48, 1, 6, GRASS[3]);
        for b in cards {
            c.rect(b.x + b.w / 2, spine_y, 1, b.y - spine_y, GRASS[3]);
        }
    } else {
        let x = r.x + 14;
        let start = first.y + 9;
        c.rect(x, start, 1, last.y + last.h / 2 - start + 1, GRASS[3]);
        icon(c, "acorn", x, start);
        for b in cards {
            c.rect(x, b.y + b.h / 2, b.x - x, 1, GRASS[3]);
        }
    }
    for (i, (b, route)) in cards.iter().copied().zip(&menu.routes).enumerate() {
        let compact = b.h < 48;
        panel(c, b.x, b.y, b.w, b.h);
        c.rect(b.x + 2, b.y + 2, b.w - 4, b.h - 5, SAND[4]);
        c.rect(b.x + 5, b.y + 5, 11, 11, GRASS[4]);
        font::draw(c, b.x + 9, b.y + 8, &(i + 1).to_string(), INK, 1);
        let title = Rect {
            x: b.x + 15,
            w: b.w - 15,
            ..b
        };
        copy(
            c,
            title,
            b.y + if wide { 9 } else { 6 },
            &route.name.to_uppercase(),
            1,
        );
        copy(
            c,
            b,
            b.y + if wide { 22 } else { 16 },
            &format!("PAR {} / {} YD", route.par, route.yards),
            1,
        );
        if !compact {
            line(c, b, b.y + if wide { 32 } else { 26 });
        }
        copy(
            c,
            b,
            b.y + if wide {
                37
            } else if compact {
                24
            } else {
                30
            },
            &route.modifier.name().to_uppercase(),
            if wide { 2 } else { 1 },
        );
        if !compact {
            copy(
                c,
                b,
                b.y + if wide { 50 } else { 39 },
                &route.modifier.description().to_uppercase(),
                1,
            );
        }
        let bonus = bonus_label(route.bonus_acorns);
        let bonus = if font::width(&bonus, 1) <= b.w - 8 {
            bonus
        } else {
            format!("+{} AT PAR OR BETTER", route.bonus_acorns)
        };
        round::centered(c, b, b.y + b.h - 10, &bonus, GRASS[1], 1);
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
    let caddie_width = if status.caddie.is_some() { 13 } else { 0 };
    let relic_width = 13 * relics.len() as i32 + caddie_width;
    if 24 + font::width(&label, 1) + relic_width > c.w as i32 - 4 {
        label = status.acorns.to_string();
    }
    let label_width = font::width(&label, 1);
    let summary_width = 24 + label_width + relic_width;
    let goal = status.goal.map(|(rule, reward, par, met)| {
        (format!("{}  {}", goal_label(rule, par), short_reward(reward)), met)
    });
    let width = goal.as_ref().map_or(summary_width, |(text, _)| {
        summary_width.max(font::width(text, 1) + 25)
    });
    let (x, y) = if relief {
        (6, if status.modifier.is_some() { 52 } else { 42 })
    } else if c.h < 150 {
        (6, c.h as i32 - if goal.is_some() { 67 } else { 55 })
    } else {
        ((c.w as i32 - width) / 2, if goal.is_some() { 84 } else { 79 })
    };
    panel(c, x, y, width, if goal.is_some() { 29 } else { 17 });
    icon(c, "acorn", x + 9, y + 8);
    font::draw(c, x + 17, y + 5, &label, INK, 1);
    if let Some(id) = &status.caddie {
        caddie::mini(c, id, x + 24 + label_width, y + 8);
    }
    for (i, (id, available)) in relics.iter().enumerate() {
        let ix = x + 24 + label_width + caddie_width + i as i32 * 13;
        icon(c, id, ix, y + 8);
        if !available {
            c.rect_blend(ix - 5, y + 3, 11, 10, SAND[4], 0.7);
        }
    }
    if let Some((text, met)) = goal {
        c.rect(x + 5, y + 15, width - 10, 1, SAND[2]);
        mark(c, x + 8, y + 19, met);
        font::draw(c, x + 20, y + 19, &text, if met { GRASS[1] } else { INK }, 1);
    }
    acorn_pop(c, x + 9, y + 8, status.fx.acorns);
    if !relief {
        let toast_y = if c.h < 150 { 48 } else { y + if status.goal.is_some() { 32 } else { 21 } };
        if status.goal_toast && status.goal.is_some() {
            goal_toast(c, toast_y);
        }
        if let Some(stamp) = status.fx.stamp {
            stamp_toast(c, toast_y + if status.goal_toast { 19 } else { 0 }, stamp);
        }
    }
}

fn goal_label(rule: GoalRule, par: u32) -> String {
    match rule {
        GoalRule::TeeTarget if par == 3 => "TEE TO GREEN".into(),
        GoalRule::TeeTarget => "TEE TO FAIRWAY".into(),
        GoalRule::TwoPutts => "2 PUTTS OR FEWER".into(),
        GoalRule::OnePutt => "1 PUTT ON GREEN MAX".into(),
        GoalRule::CleanPar => "CLEAN PAR OR BETTER".into(),
        GoalRule::TeeCarry { .. } => format!("TEE CARRY {}+ YD", rule.target_yards(par).unwrap()),
    }
}

fn short_reward(reward: GoalReward) -> &'static str {
    match reward {
        GoalReward::Acorn => "+1 ACORN",
        GoalReward::ClubhouseDiscount => "SHOP -1",
    }
}

fn mark(c: &mut Canvas, x: i32, y: i32, met: bool) {
    if met {
        for (dx, dy) in [(0, 2), (1, 3), (2, 4), (3, 3), (4, 2), (5, 1), (6, 0)] {
            c.set(x + dx, y + dy, GRASS[1]);
        }
    } else {
        c.rect(x + 1, y, 5, 5, DIRT[2]);
        c.rect(x + 2, y + 1, 3, 3, SAND[4]);
    }
}

fn goal_toast(c: &mut Canvas, y: i32) {
    let label = GOAL_TOAST.to_ascii_uppercase();
    let w = font::width(&label, 1) + 29;
    let x = (c.w as i32 - w) / 2;
    panel(c, x, y, w, 17);
    mark(c, x + 7, y + 5, true);
    font::draw(c, x + 20, y + 5, &label, GRASS[1], 1);
}


fn stamp_toast(c: &mut Canvas, y: i32, (stamp, age): (Stamp, u16)) {
    let label = stamp.title();
    let heading = "STAMP EARNED";
    let w = font::width(label, 1).max(font::width(heading, 1)) + 29;
    let center = (c.w as i32 - w) / 2;
    let x = center + fx::stamp_slide(age, c.w as i32 - center);
    panel(c, x, y, w, 23);
    icon(c, stamp.icon(), x + 10, y + 11);
    font::draw(c, x + 20, y + 5, heading, GRASS[1], 1);
    font::draw(c, x + 20, y + 12, label, INK, 1);
}

fn acorn_pop(c: &mut Canvas, x: i32, y: i32, acorn: Option<AcornFrame>) {
    let Some(acorn) = acorn else { return };
    let offset = fx::acorn_offset(acorn);
    let x = x + i32::from(acorn.age / 8);
    let y = y + offset;
    icon(c, "acorn", x, y);
    if acorn.gain && (5..28).contains(&acorn.age) {
        c.set(x - 5, y + 1, YELLOW);
        c.set(x + 5, y - 2, YELLOW);
        c.set(x + 2, y - 5, YELLOW);
    }
}
