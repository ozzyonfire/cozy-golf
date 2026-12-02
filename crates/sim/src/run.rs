//! Seeded run progression. Round owns scoring and World owns shot physics.

use serde::{Deserialize, Serialize};

mod goal;
mod meadow;
mod rung;
pub use rung::Rung;
pub use goal::{Goal, GoalResult, GoalReward, GoalRule};
pub use meadow::EventCard;

use crate::content::{Caddie, CaddieQuirk, ClubTuning, MeadowEffect, Relic, Reward, RunContent, STARTER_CLUBS, Upgrade};
use crate::r#gen::{self, GroveTwist, Params};
use crate::rng::Rng;
use crate::round::RoundPosition;
use crate::stamps::{Stamp, StampBook, TrailFeats};
use crate::world::RestState;
use crate::{
    Club, Diagnostic, Event, Hole, HoleScore, Phase, ReliefChoice, Round, RoundInput, RoundTotal,
    Swing, World,
};

pub const HOLES: usize = 9;
pub const START_ACORNS: u32 = 10;
pub const MAX_ACORNS: u32 = 13;
pub const POUCH_CAPACITY: usize = 2;
pub const CLUBHOUSE_PRICES: [u32; 3] = [4, 3, 2];
pub const CLUBHOUSE_REST: u32 = 2;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum RunInput {
    Swing(Swing),
    DeclareUnplayable,
    Relief(ReliefChoice),
    ChooseCaddie { index: usize },
    Choose { index: usize },
    UseItem { slot: usize },
    ChooseRoute { index: usize },
    ChooseNode { node: usize },
    ChooseEvent { choice: usize },
    Buy { slot: usize },
    Rest,
    Leave,
    Advance,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RunReplay {
    pub version: u32,
    #[serde(default)]
    pub rung: usize,
    pub seed: u64,
    pub inputs: Vec<RunInput>,
    #[serde(default, skip_serializing_if = "StampBook::is_empty")]
    pub starting_stamps: StampBook,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub daily: bool,
}

impl RunReplay {
    pub const LEGACY_VERSION: u32 = 2;
    pub const LINEAR_VERSION: u32 = 3;
    pub const ROUTE_VERSION: u32 = 4;
    pub const ITEM_VERSION: u32 = 5;
    /// Adds Swallow Feather to the upgrade pool.
    pub const SHAPING_VERSION: u32 = 6;
    /// Replaces route cards with the branching trail map.
    pub const TRAIL_VERSION: u32 = 7;
    /// Adds the synergy relics, still with route cards.
    pub const SYNERGY_VERSION: u32 = 8;
    /// The trail map and the synergy relics together.
    pub const TRAIL_SYNERGY_VERSION: u32 = 9;
    /// Records the starting stamp book, which gates selected rewards.
    pub const STAMP_VERSION: u32 = 10;
    /// Adds clubhouse stops and their shopping inputs (without stamps).
    pub const CLUBHOUSE_VERSION: u32 = 11;
    /// Clubhouse stops and the stamp book together.
    pub const CLUBHOUSE_STAMP_VERSION: u32 = 12;
    /// Replaces the final trail row with a single signature Grove.
    pub const GROVE_VERSION: u32 = 13;
    /// Extends Raincap's backspin bonus to dry turf.
    pub const BALANCE_VERSION: u32 = 14;
    /// Records the opening caddie choice.
    pub const CADDIE_VERSION: u32 = 15;
    /// Adds meadow rows and their encounter choices.
    pub const MEADOW_VERSION: u32 = 16;
    /// Seeded hole goals and their acorn and clubhouse rewards.
    pub const GOAL_VERSION: u32 = 17;
    pub const RUNG_VERSION: u32 = 18;
    pub const VERSION: u32 = Self::RUNG_VERSION;

    /// Whether recordings of this version play on the trail map.
    pub fn has_trail(version: u32) -> bool {
        version == Self::TRAIL_VERSION || version >= Self::TRAIL_SYNERGY_VERSION
    }

    /// Whether recordings of this version carry a starting stamp book.
    pub fn has_stamps(version: u32) -> bool {
        version == Self::STAMP_VERSION || version >= Self::CLUBHOUSE_STAMP_VERSION
    }

    pub fn has_grove(version: u32) -> bool {
        version >= Self::GROVE_VERSION
    }

    pub fn supports(version: u32) -> bool {
        matches!(
            version,
            Self::LEGACY_VERSION
                | Self::LINEAR_VERSION
                | Self::ROUTE_VERSION
                | Self::ITEM_VERSION
                | Self::SHAPING_VERSION
                | Self::TRAIL_VERSION
                | Self::SYNERGY_VERSION
                | Self::TRAIL_SYNERGY_VERSION
                | Self::STAMP_VERSION
                | Self::CLUBHOUSE_VERSION
                | Self::CLUBHOUSE_STAMP_VERSION
                | Self::GROVE_VERSION
                | Self::BALANCE_VERSION
                | Self::CADDIE_VERSION
                | Self::MEADOW_VERSION
                | Self::GOAL_VERSION
                | Self::RUNG_VERSION
        )
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Modifier {
    Breezy,
    FastGreens,
    NarrowFairway,
    Wooded,
    Soggy,
    GoldenHour,
}

impl Modifier {
    const MILD: [Self; 3] = [Self::FastGreens, Self::Soggy, Self::GoldenHour];
    const HARD: [Self; 3] = [Self::Breezy, Self::NarrowFairway, Self::Wooded];

    pub fn name(self) -> &'static str {
        match self {
            Self::Breezy => "Breezy",
            Self::FastGreens => "Fast Greens",
            Self::NarrowFairway => "Narrow Fairway",
            Self::Wooded => "Wooded",
            Self::Soggy => "Soggy",
            Self::GoldenHour => "Golden Hour",
        }
    }

    pub fn description(self) -> &'static str {
        match self {
            Self::Breezy => "Stronger wind",
            Self::FastGreens => "Putts roll farther",
            Self::NarrowFairway => "More thick rough",
            Self::Wooded => "Extra trees",
            Self::Soggy => "Less fairway roll",
            Self::GoldenHour => "Bonus acorns",
        }
    }

    pub fn bonus(self) -> u32 {
        match self {
            Self::FastGreens | Self::Soggy => 1,
            Self::GoldenHour => 2,
            Self::Breezy | Self::NarrowFairway | Self::Wooded => 3,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RoutePreview {
    pub seed: u64,
    pub name: String,
    pub par: u32,
    pub yards: i32,
    pub modifier: Modifier,
    pub bonus_acorns: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub goal: Option<Goal>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RoutePick {
    pub hole: usize,
    /// Column in a trail row, or card index in a v4–v6 replay.
    pub index: usize,
    pub route: RoutePreview,
}

struct Route {
    preview: RoutePreview,
    hole: Hole,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum TrailNodeKind {
    Hole(RoutePreview),
    Grove { route: RoutePreview, twist: GroveTwist },
    Clubhouse,
    Meadow { event: String },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct TrailNode {
    pub kind: TrailNodeKind,
    /// Left-to-right node indices in the following row.
    pub next: Vec<usize>,
}

impl TrailNode {
    pub fn hole(&self) -> Option<&RoutePreview> {
        match &self.kind {
            TrailNodeKind::Hole(route) | TrailNodeKind::Grove { route, .. } => Some(route),
            TrailNodeKind::Clubhouse | TrailNodeKind::Meadow { .. } => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RunPhase {
    Caddie,
    Playing,
    Offer,
    Route,
    Clubhouse,
    Meadow,
    Ready,
    Complete,
    AcornsSpent,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ItemChange {
    pub hole: usize,
    pub id: String,
    pub slot: usize,
}

pub struct ShopCard<'a> {
    pub upgrade: &'a Upgrade,
    pub price: u32,
    pub unavailable: Option<&'static str>,
}

#[derive(Default)]
struct Clubhouse {
    stock: [Option<usize>; 3],
    rested: bool,
}

pub struct Run {
    daily: bool,
    rung: usize,
    rules: rung::Rules,
    caddie: Option<usize>,
    starting_stamps: StampBook,
    feats: TrailFeats,
    seed: u64,
    version: u32,
    hole_seeds: Vec<u64>,
    offer_rng: Rng,
    round: Round,
    input: Vec<RunInput>,
    relief_taken: Vec<(usize, crate::ReliefTaken)>,
    content: RunContent,
    starters: Vec<Club>,
    acquired: Vec<usize>,
    applied_upgrades: usize,
    pouch: Vec<usize>,
    items_gained: Vec<ItemChange>,
    items_used: Vec<ItemChange>,
    offers: Vec<usize>,
    routes: Vec<Route>,
    trail: Option<Trail>,
    trail_path: Vec<usize>,
    clubhouse: Clubhouse,
    skip_rest: bool,
    route_picks: Vec<RoutePick>,
    goal_progress: goal::Progress,
    goals: Vec<GoalResult>,
    clubhouse_discounts: u32,
    acorns: u32,
    phase: RunPhase,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RunPosition {
    #[serde(default)]
    rung: usize,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    daily: bool,
    #[serde(default)]
    starting_stamps: StampBook,
    #[serde(default)]
    feats: TrailFeats,
    seed: u64,
    rules_version: u32,
    round: RoundPosition,
    offer_rng: Rng,
    inputs: Vec<RunInput>,
    relief_taken: Vec<(usize, crate::ReliefTaken)>,
    acquired: Vec<String>,
    applied_upgrades: usize,
    pouch: Vec<String>,
    offers: Vec<String>,
    items_gained: Vec<ItemChange>,
    items_used: Vec<ItemChange>,
    route_picks: Vec<RoutePick>,
    #[serde(default)]
    clubhouse_stock: [Option<String>; 3],
    #[serde(default)]
    clubhouse_rested: bool,
    #[serde(default)]
    goal_progress: goal::Progress,
    #[serde(default)]
    goals: Vec<GoalResult>,
    #[serde(default)]
    clubhouse_discounts: u32,
    acorns: u32,
    phase: RunPhase,
}

impl Run {
    pub fn position(&self) -> RunPosition {
        RunPosition {
            rung: self.rung,
            daily: self.daily,
            starting_stamps: self.starting_stamps.clone(),
            feats: self.feats.clone(),
            seed: self.seed,
            rules_version: self.version,
            round: self.round.position(),
            offer_rng: self.offer_rng.clone(),
            inputs: self.input.clone(),
            relief_taken: self.relief_taken.clone(),
            acquired: self.acquired().map(|card| card.id.clone()).collect(),
            applied_upgrades: self.applied_upgrades,
            pouch: self.pouch().map(|card| card.id.clone()).collect(),
            offers: self.offers().map(|card| card.id.clone()).collect(),
            items_gained: self.items_gained.clone(),
            items_used: self.items_used.clone(),
            route_picks: self.route_picks.clone(),
            clubhouse_stock: self.clubhouse.stock.map(|slot| {
                slot.map(|card| self.content.upgrades[card].id.clone())
            }),
            clubhouse_rested: self.clubhouse.rested,
            goal_progress: self.goal_progress,
            goals: self.goals.clone(),
            clubhouse_discounts: self.clubhouse_discounts,
            acorns: self.acorns,
            phase: self.phase,
        }
    }

    pub fn from_position(
        position: RunPosition,
        rest: RestState,
        clubs: &[Club],
        content: RunContent,
    ) -> Result<Self, String> {
        let diagnostics = |errors: Vec<Diagnostic>| {
            errors.iter().map(ToString::to_string).collect::<Vec<_>>().join("\n")
        };
        let mut run = Self::build(
            position.seed, clubs, content, position.rules_version, position.daily, position.rung,
        ).map_err(diagnostics)?;
        run.starting_stamps = position.starting_stamps;
        if let Some(RunInput::ChooseCaddie { index }) = position.inputs.first() {
            run.apply(RunInput::ChooseCaddie { index: *index })?;
        }
        if position.rules_version >= RunReplay::CADDIE_VERSION
            && (position.phase == RunPhase::Caddie) != run.caddie.is_none()
        {
            return Err("invalid caddie choice in state".into());
        }
        run.feats = position.feats;
        let index = position.round.index;
        if index >= HOLES
            || (matches!(position.phase, RunPhase::Offer | RunPhase::Route | RunPhase::Clubhouse | RunPhase::Meadow | RunPhase::Ready)
                && index + 1 >= HOLES)
            || position.acorns > run.acorn_cap() || position.pouch.len() > POUCH_CAPACITY
            || position.applied_upgrades > position.acquired.len()
            || position.clubhouse_discounts > HOLES as u32
        {
            return Err("invalid Acorn Trail position".into());
        }
        let cards = |ids: &[String], item: Option<bool>| {
            ids.iter().map(|id| run.content.upgrades.iter().position(|card| {
                card.id == *id && item.is_none_or(|item| item == matches!(card.reward, Reward::Item { .. }))
            }).ok_or_else(|| format!("unknown or invalid upgrade '{id}'"))).collect::<Result<Vec<_>, _>>()
        };
        let acquired = cards(&position.acquired, Some(false))?;
        let pouch = cards(&position.pouch, Some(true))?;
        run.offers = cards(&position.offers, None)?;
        run.acquired = acquired;
        run.applied_upgrades = position.applied_upgrades;
        run.pouch = pouch;
        if position.phase == RunPhase::Playing && index + 1 < HOLES
            && run.upgrade_pool().count() < 3
        {
            return Err("too few upgrades remain to deal the next offer".into());
        }

        if let Some(trail) = &mut run.trail {
            if position.route_picks.len() != index {
                return Err("invalid trail path length in state".into());
            }
            // Stop visits are omitted from the hole history. The last input
            // identifies a stop that has been entered but not yet left on the map.
            let pending_stop = matches!(position.phase, RunPhase::Clubhouse | RunPhase::Meadow)
                || (position.phase == RunPhase::Route && matches!(
                    position.inputs.last(), Some(RunInput::Leave | RunInput::ChooseEvent { .. })
                ));
            let mut picks = position.route_picks.iter().enumerate();
            let mut event_choices = position.inputs.iter().filter_map(|input| match input {
                RunInput::ChooseEvent { choice } => Some(*choice),
                _ => None,
            });
            let mut extra_rewards = 0;
            let mut blocked_rest = false;
            for row in 1..trail.len() {
                let from = *run.trail_path.last().unwrap();
                let node = if trail[row][0].hole().is_none() {
                    if picks.len() == 0 && !pending_stop {
                        break;
                    }
                    let active = picks.len() == 0;
                    match &trail[row][0].kind {
                        TrailNodeKind::Clubhouse => {
                            extra_rewards += 2;
                            if !active || position.phase != RunPhase::Clubhouse {
                                blocked_rest = false;
                            }
                        }
                        TrailNodeKind::Meadow { event } if !active || position.phase != RunPhase::Meadow => {
                            let effect = event_choices.next().and_then(|choice| {
                                run.content.events.iter().find(|card| card.id == *event)?.choices.get(choice)
                            }).ok_or("invalid meadow choice in state")?.effect;
                            extra_rewards += usize::from(effect == MeadowEffect::TradeItemForRelic);
                            blocked_rest |= effect == MeadowEffect::SkipNextRest;
                            meadow::modify_next_row(trail, run.seed, row, index + 1 - picks.len(), effect, run.rules.route_bonus_cap)
                                .map_err(diagnostics)?;
                        }
                        _ => {}
                    }
                    0
                } else if let Some((hole, pick)) = picks.next() {
                    if pick.hole != hole + 2
                        || trail[row].get(pick.index).and_then(TrailNode::hole) != Some(&pick.route)
                    {
                        return Err("invalid trail path in state".into());
                    }
                    pick.index
                } else {
                    break;
                };
                if !trail[row - 1][from].next.contains(&node) {
                    return Err("invalid trail edge in state".into());
                }
                run.trail_path.push(node);
            }
            let current = &trail[run.trail_path.len() - 1][*run.trail_path.last().unwrap()];
            let valid_stop = match position.phase {
                RunPhase::Clubhouse => current.kind == TrailNodeKind::Clubhouse,
                RunPhase::Meadow => matches!(current.kind, TrailNodeKind::Meadow { .. }),
                _ => pending_stop == current.hole().is_none(),
            };
            if picks.len() != 0 || event_choices.next().is_some() || !valid_stop
                || run.acquired.len() > index + 1 + extra_rewards
            {
                return Err("invalid stop or trail history in state".into());
            }
            run.skip_rest = blocked_rest;
        } else if matches!(position.phase, RunPhase::Clubhouse | RunPhase::Meadow)
            || run.acquired.len() > index + 1
        {
            return Err("invalid Acorn Trail position".into());
        }
        if position.phase == RunPhase::Clubhouse {
            for (slot, id) in position.clubhouse_stock.into_iter().enumerate() {
                if let Some(id) = id {
                    let card = run.content.upgrades.iter().position(|card| {
                        card.id == id && Self::shop_slot(&card.reward) == slot
                    }).ok_or_else(|| format!("invalid clubhouse upgrade '{id}'"))?;
                    if run.acquired.contains(&card) {
                        return Err("clubhouse upgrade already acquired".into());
                    }
                    run.clubhouse.stock[slot] = Some(card);
                }
            }
            run.clubhouse.rested = position.clubhouse_rested;
        }
        for pick in &position.route_picks {
            let played = pick.hole.checked_sub(1).filter(|&played| played <= index)
                .ok_or("invalid route history in state")?;
            run.hole_seeds[played] = pick.route.seed;
        }
        let picked_route = position.route_picks.last().filter(|pick| pick.hole == index + 1);
        let hole = if let Some(pick) = picked_route && run.grove_twist().is_none() {
            generate_route_hole(pick.route.seed, index, pick.route.modifier).map_err(diagnostics)?
        } else {
            run.round.hole_at(index).clone()
        };
        let (clubs, tuning, relics) = run.loadout();
        let mut world = World::new(hole, clubs, rest.seed)
            .with_upgrades(tuning, relics)
            .with_dry_raincap(run.version >= RunReplay::BALANCE_VERSION);
        world.set_caddie_perk(run.caddie().map(|caddie| caddie.perk));
        world.restore_rest(rest)?;
        if run.trail.is_some()
            && matches!(position.phase, RunPhase::Offer | RunPhase::Route | RunPhase::Clubhouse | RunPhase::Meadow)
            && world.phase != Phase::Holed
        {
            return Err("finish the current hole before choosing a trail node".into());
        }
        run.round.restore_position(position.round, world)?;
        if position.phase == RunPhase::Route && run.trail.is_none() {
            run.routes = route_options(run.hole_seeds[index + 1], index + 1).map_err(diagnostics)?;
        }
        run.offer_rng = position.offer_rng;
        run.input = position.inputs;
        run.relief_taken = position.relief_taken;
        run.items_gained = position.items_gained;
        run.items_used = position.items_used;
        run.route_picks = position.route_picks;
        if run.version >= RunReplay::GOAL_VERSION {
            let expected = run.route_picks.iter().filter_map(|pick| {
                pick.route.goal.as_ref().map(|goal| (pick.hole, goal.id.as_str()))
            });
            let saved = position.goals.iter().map(|goal| (goal.hole, goal.id.as_str()));
            let active_met = position.goals.last().is_some_and(|goal| goal.hole == index + 1 && goal.met);
            if !expected.eq(saved) || active_met != position.goal_progress.met() {
                return Err("invalid hole goal history in state".into());
            }
            run.goal_progress = position.goal_progress;
            run.goals = position.goals;
            run.clubhouse_discounts = position.clubhouse_discounts;
        }
        run.acorns = position.acorns;
        run.phase = position.phase;
        Ok(run)
    }

    pub fn new(seed: u64, clubs: &[Club], content: RunContent) -> Result<Self, Vec<Diagnostic>> {
        Self::with_version(seed, clubs, content, RunReplay::VERSION)
    }

    pub fn with_stamp_book(
        seed: u64,
        clubs: &[Club],
        content: RunContent,
        book: StampBook,
    ) -> Result<Self, Vec<Diagnostic>> {
        Self::with_rung(seed, clubs, content, book, 0)
    }

    /// Start a specific rung. The app enforces unlocks, while the driver can play any defined rung.
    pub fn with_rung(
        seed: u64, clubs: &[Club], content: RunContent, book: StampBook, rung: usize,
    ) -> Result<Self, Vec<Diagnostic>> {
        let mut run = Self::build(seed, clubs, content, RunReplay::VERSION, false, rung)?;
        run.starting_stamps = book;
        Ok(run)
    }

    pub fn daily(seed: u64, clubs: &[Club], content: RunContent) -> Result<Self, Vec<Diagnostic>> {
        Self::build(seed, clubs, content, RunReplay::VERSION, true, 0)
    }

    pub fn from_replay_start(
        replay: &RunReplay,
        clubs: &[Club],
        content: RunContent,
    ) -> Result<Self, Vec<Diagnostic>> {
        let mut run = Self::build(
            replay.seed, clubs, content, replay.version, replay.daily, replay.rung,
        )?;
        if RunReplay::has_stamps(replay.version) && !run.daily {
            run.starting_stamps = replay.starting_stamps.clone();
        }
        Ok(run)
    }

    pub fn with_version(
        seed: u64,
        clubs: &[Club],
        content: RunContent,
        version: u32,
    ) -> Result<Self, Vec<Diagnostic>> {
        Self::build(seed, clubs, content, version, false, 0)
    }

    fn build(
        seed: u64, clubs: &[Club], content: RunContent, version: u32, daily: bool, rung: usize,
    ) -> Result<Self, Vec<Diagnostic>> {
        if !RunReplay::supports(version) {
            return Err(vec![Diagnostic {
                file: "run replay".into(),
                at: "version".into(),
                message: format!("unsupported run replay version {version}"),
                hint: Some(format!("use run replay version 2 to {}", RunReplay::VERSION)),
            }]);
        }
        let max_rung = if daily || version < RunReplay::RUNG_VERSION { 0 } else { content.max_rung() };
        if rung > max_rung {
            return Err(vec![Diagnostic {
                file: "run replay or start".into(),
                at: "rung".into(),
                message: format!("rung {rung} is unavailable"),
                hint: Some(format!("choose rung 0 to {max_rung}")),
            }]);
        }
        let rules = rung::Rules::new(&content.rungs[..rung]);
        let mut rng = Rng::new(seed);
        let mut hole_seeds = Vec::with_capacity(HOLES);
        for _ in 0..HOLES {
            hole_seeds.push(rng.next_u64());
        }
        let (trail, holes) = if RunReplay::has_trail(version) {
            let (mut trail, holes) = generate_trail(seed, &hole_seeds, RunReplay::has_grove(version), &rules)?;
            if version >= RunReplay::CLUBHOUSE_VERSION {
                insert_clubhouses(seed, &mut trail);
            }
            if version >= RunReplay::MEADOW_VERSION {
                meadow::insert_meadows(seed, &mut trail, &content.events);
            }
            if version >= RunReplay::GOAL_VERSION {
                goal::assign(seed, &mut trail, content.goals(), version == RunReplay::GOAL_VERSION);
            }
            (Some(trail), holes)
        } else {
            let holes = hole_seeds.iter().enumerate()
                .map(|(index, &seed)| r#gen::generate(seed, hole_params(index)))
                .collect::<Result<_, _>>()?;
            (None, holes)
        };
        if !STARTER_CLUBS
            .iter()
            .all(|id| clubs.iter().any(|club| club.id == *id))
        {
            return Err(vec![Diagnostic {
                file: "clubs.json".into(),
                at: "clubs".into(),
                message: "run requires driver, iron, wedge and putter".into(),
                hint: Some("load the same clubs used to validate run.json".into()),
            }]);
        }
        let starters = clubs.to_vec();
        let round = Round::new_with(holes, |hole| {
            World::new(hole, starters.clone(), hole_seeds[0])
        })
        .expect("run generates nine holes")
        .with_legacy_penalties(version == RunReplay::LEGACY_VERSION);
        Ok(Self {
            daily: daily && version >= RunReplay::CADDIE_VERSION,
            rung,
            acorns: rules.starting_acorns(START_ACORNS),
            rules,
            caddie: None,
            starting_stamps: StampBook::default(),
            feats: TrailFeats::default(),
            seed,
            version,
            hole_seeds,
            offer_rng: rng,
            round,
            content,
            starters,
            input: Vec::new(),
            relief_taken: Vec::new(),
            acquired: Vec::new(),
            applied_upgrades: 0,
            pouch: Vec::new(),
            items_gained: Vec::new(),
            items_used: Vec::new(),
            offers: Vec::new(),
            routes: Vec::new(),
            trail,
            trail_path: vec![0],
            clubhouse: Clubhouse::default(),
            skip_rest: false,
            route_picks: Vec::new(),
            goal_progress: goal::Progress::default(),
            goals: Vec::new(),
            clubhouse_discounts: 0,
            phase: if version >= RunReplay::CADDIE_VERSION { RunPhase::Caddie } else { RunPhase::Playing },
        })
    }

    pub fn rules_version(&self) -> u32 {
        self.version
    }

    pub fn rung(&self) -> usize {
        self.rung
    }

    pub fn rung_twists(&self) -> &[Rung] {
        &self.content.rungs[..self.rung]
    }

    pub fn shows_rungs(&self) -> bool {
        !self.daily && self.version >= RunReplay::RUNG_VERSION && self.content.max_rung() > 0
    }

    pub fn highest_selectable_rung(&self) -> usize {
        if self.shows_rungs() {
            self.starting_stamps.unlocked_rung(self.content.max_rung())
        } else {
            0
        }
    }

    pub fn select_rung(&mut self, rung: usize) -> Result<(), Vec<Diagnostic>> {
        if self.phase == RunPhase::Caddie && rung != self.rung && rung <= self.highest_selectable_rung() {
            *self = Self::with_rung(
                self.seed, &self.starters, self.content.clone(), self.starting_stamps.clone(), rung,
            )?;
        }
        Ok(())
    }

    pub fn acorn_cap(&self) -> u32 {
        self.rules.cap
    }

    pub fn world(&self) -> &World {
        self.round.world()
    }
    pub fn set_wind(&mut self, wind: crate::math::V3) {
        self.round.set_wind(wind);
    }
    pub fn index(&self) -> usize {
        self.round.index()
    }
    pub fn scores(&self) -> &[HoleScore] {
        self.round.scores()
    }
    pub fn total(&self) -> RoundTotal {
        self.round.total()
    }
    pub fn phase(&self) -> RunPhase {
        self.phase
    }
    pub fn is_finished(&self) -> bool {
        matches!(self.phase, RunPhase::Complete | RunPhase::AcornsSpent)
    }
    pub fn hole_seeds(&self) -> &[u64] {
        &self.hole_seeds
    }

    pub fn routes(&self) -> impl ExactSizeIterator<Item = &RoutePreview> {
        let next = self.trail.as_ref()
            .and_then(|trail| trail.get(self.trail_row() + 1))
            .filter(|row| row[0].hole().is_some());
        let reachable = self.reachable_nodes();
        let count = if next.is_some() { reachable.len() } else { self.routes.len() };
        (0..count).map(move |index| match next {
            Some(row) => row[reachable[index]].hole().unwrap(),
            None => &self.routes[index].preview,
        })
    }

    pub fn trail(&self) -> Option<&[Vec<TrailNode>]> {
        self.trail.as_deref()
    }

    pub fn grove_twist(&self) -> Option<GroveTwist> {
        let node = &self.trail.as_ref()?[self.trail_row()][self.current_node()];
        match node.kind {
            TrailNodeKind::Grove { twist, .. } => Some(twist),
            _ => None,
        }
    }

    pub fn trail_path(&self) -> &[usize] {
        &self.trail_path
    }

    pub fn trail_row(&self) -> usize {
        self.trail_path.len() - 1
    }

    pub fn current_node(&self) -> usize {
        if self.trail.is_some() {
            self.trail_path[self.trail_row()]
        } else {
            self.route_picks.last().map_or(0, |pick| pick.index)
        }
    }

    pub fn reachable_nodes(&self) -> &[usize] {
        match &self.trail {
            Some(trail) if self.phase == RunPhase::Route => {
                &trail[self.trail_row()][self.current_node()].next
            }
            _ => &[],
        }
    }

    /// Numbered choices are ordered left to right, skipping unreachable nodes.
    pub fn route_input(&self, index: usize) -> Option<RunInput> {
        if self.trail.is_some() {
            self.reachable_nodes().get(index).map(|&node| RunInput::ChooseNode { node })
        } else {
            (index < self.routes.len()).then_some(RunInput::ChooseRoute { index })
        }
    }

    pub fn route_picks(&self) -> &[RoutePick] {
        &self.route_picks
    }

    fn played_route(&self) -> Option<&RoutePreview> {
        self.route_picks.last().map(|pick| &pick.route)
            .or_else(|| self.trail.as_ref().and_then(|trail| trail[0][0].hole()))
    }

    pub fn goal(&self) -> Option<&Goal> {
        if self.version < RunReplay::GOAL_VERSION {
            return None;
        }
        self.played_route()?.goal.as_ref()
    }

    pub fn goal_met(&self) -> bool {
        self.goal_progress.met()
    }

    pub fn goals(&self) -> &[GoalResult] {
        &self.goals
    }

    pub fn route_bonus(&self) -> u32 {
        self.played_route().map_or(0, |route| route.bonus_acorns)
    }

    pub fn modifier(&self) -> Option<Modifier> {
        self.played_route().map(|route| route.modifier)
    }

    /// Show the running cost on the current hole before the score is posted.
    pub fn acorns(&self) -> u32 {
        if self.phase == RunPhase::Playing {
            self.acorns
                .saturating_sub(self.world().strokes.saturating_sub(self.world().hole.par))
        } else {
            self.acorns
        }
    }

    pub fn caddie(&self) -> Option<&Caddie> {
        self.caddie.map(|index| &self.content.caddies[index])
    }

    /// Card indices are stable across stamp books and both trail modes.
    pub fn caddies(&self) -> impl ExactSizeIterator<Item = (&Caddie, Option<Stamp>)> {
        let cards = if self.version >= RunReplay::CADDIE_VERSION {
            self.content.caddies.as_slice()
        } else {
            &[]
        };
        cards.iter().map(|caddie| {
            let lock = caddie.requires_stamp.filter(|stamp| {
                !self.daily && !self.starting_stamps.earned.contains(stamp)
            });
            (caddie, lock)
        })
    }

    pub fn offers(&self) -> impl ExactSizeIterator<Item = &Upgrade> {
        self.offers.iter().map(|&i| &self.content.upgrades[i])
    }

    pub fn shop_card(&self, slot: usize) -> Option<ShopCard<'_>> {
        let card = self.clubhouse.stock.get(slot).copied().flatten()?;
        let upgrade = &self.content.upgrades[card];
        let surcharge = match self.caddie().map(|caddie| caddie.quirk) {
            Some(CaddieQuirk::ShopSurcharge { acorns }) => acorns,
            _ => 0,
        };
        let price = CLUBHOUSE_PRICES[slot] + surcharge + self.rules.surcharge - u32::from(self.clubhouse_discounts > 0);
        let unavailable = if self.acorns <= price {
            Some("KEEP 1 ACORN")
        } else if matches!(upgrade.reward, Reward::Item { .. }) {
            (self.pouch.len() >= POUCH_CAPACITY).then_some("POUCH FULL")
        } else if self.upgrade_pool().count() <= HOLES - self.index() {
            // Reserve enough stock for the remaining free reward deals.
            Some("UNAVAILABLE")
        } else {
            None
        };
        Some(ShopCard { upgrade, price, unavailable })
    }

    pub fn clubhouse_rested(&self) -> bool {
        self.clubhouse.rested
    }

    pub fn clubhouse_rest_blocked(&self) -> bool {
        self.skip_rest
    }

    pub fn pouch(&self) -> impl ExactSizeIterator<Item = &Upgrade> {
        self.pouch.iter().map(|&i| &self.content.upgrades[i])
    }

    pub fn items_gained(&self) -> &[ItemChange] {
        &self.items_gained
    }

    pub fn items_used(&self) -> &[ItemChange] {
        &self.items_used
    }

    pub fn acquired(&self) -> impl Iterator<Item = &Upgrade> {
        self.acquired.iter().map(|&i| &self.content.upgrades[i])
    }

    pub fn relics(&self) -> impl Iterator<Item = (&Upgrade, crate::content::Relic)> {
        self.acquired().filter_map(|u| match u.reward {
            Reward::Relic { rule } => Some((u, rule)),
            _ => None,
        })
    }

    pub fn relief_taken(&self) -> &[(usize, crate::ReliefTaken)] {
        &self.relief_taken
    }

    pub fn finished_rung(&self) -> Option<usize> {
        (self.phase == RunPhase::Complete).then_some(self.rung)
    }

    pub fn new_stamps(&self) -> impl Iterator<Item = Stamp> + '_ {
        self.feats.earned.difference(&self.starting_stamps.earned).copied()
    }

    pub fn replay(&self) -> RunReplay {
        RunReplay {
            version: self.version,
            rung: self.rung,
            seed: self.seed,
            inputs: self.input.clone(),
            starting_stamps: self.starting_stamps.clone(),
            daily: self.daily,
        }
    }

    /// Apply one accepted command, settling the shot before returning. A replay
    /// leaves out idle ticks, which have no effect on physics or choices.
    pub fn apply(&mut self, input: RunInput) -> Result<(), String> {
        for event in self.step(Some(input)) {
            if let Event::Rejected { reason } = event {
                return Err(reason);
            }
        }
        while self.world().phase == Phase::Moving {
            self.step(None);
        }
        Ok(())
    }

    pub fn step(&mut self, input: Option<RunInput>) -> Vec<Event> {
        let rejected = |reason: &str| {
            vec![Event::Rejected {
                reason: reason.into(),
            }]
        };
        let round_input = match &input {
            Some(RunInput::ChooseCaddie { index }) => {
                if self.phase != RunPhase::Caddie {
                    return rejected("a caddie can only be chosen before teeing off");
                }
                let Some((caddie, lock)) = self.caddies().nth(*index) else {
                    return rejected("no caddie at this index");
                };
                if lock.is_some() {
                    return rejected("earn the required stamp first");
                }
                let (perk, quirk) = (caddie.perk, caddie.quirk);
                self.caddie = Some(*index);
                if let CaddieQuirk::StartingAcorns { count } = quirk {
                    self.acorns = self.rules.starting_acorns(count);
                }
                let (clubs, _, _) = self.loadout();
                let world = self.round.world_mut();
                world.clubs = clubs;
                world.set_caddie_perk(Some(perk));
                self.phase = RunPhase::Playing;
                self.input.push(RunInput::ChooseCaddie { index: *index });
                return Vec::new();
            }
            Some(RunInput::Choose { index }) => {
                if self.phase != RunPhase::Offer || *index >= self.offers.len() {
                    return rejected("choose one of the three current offers");
                }
                self.phase = if self.trail.is_some() {
                    RunPhase::Route
                } else if self.version >= RunReplay::ROUTE_VERSION {
                    let next = self.index() + 1;
                    self.routes = match route_options(self.hole_seeds[next], next) {
                        Ok(routes) => routes,
                        Err(errors) => {
                            return vec![Event::Rejected {
                                reason: errors
                                    .iter()
                                    .map(ToString::to_string)
                                    .collect::<Vec<_>>()
                                    .join("\n"),
                            }];
                        }
                    };
                    RunPhase::Route
                } else {
                    RunPhase::Ready
                };
                let card = self.offers[*index];
                self.grant(card);
                self.offers.clear();
                self.input.push(RunInput::Choose { index: *index });
                return Vec::new();
            }
            Some(RunInput::ChooseRoute { index }) => {
                if self.phase != RunPhase::Route || *index >= self.routes.len() {
                    return rejected("choose one of the current routes");
                }
                let route = self.routes.swap_remove(*index);
                self.routes.clear();
                let next = self.index() + 1;
                self.hole_seeds[next] = route.preview.seed;
                // Route history records the generated hole name, without the card suffix.
                let played_route = RoutePreview {
                    name: route.hole.name.clone(),
                    ..route.preview
                };
                self.round.replace_next_hole(route.hole);
                self.route_picks.push(RoutePick {
                    hole: next + 1,
                    index: *index,
                    route: played_route,
                });
                return self.advance(RunInput::ChooseRoute { index: *index });
            }
            Some(RunInput::ChooseNode { node }) => {
                if !self.reachable_nodes().contains(node) {
                    return rejected("choose a connected node in the next row");
                }
                let next = self.index() + 1;
                let chosen = &self.trail.as_ref().unwrap()[self.trail_row() + 1][*node];
                let Some(route) = chosen.hole().cloned() else {
                    let clubhouse = chosen.kind == TrailNodeKind::Clubhouse;
                    self.trail_path.push(*node);
                    self.phase = if clubhouse {
                        self.open_clubhouse();
                        RunPhase::Clubhouse
                    } else {
                        RunPhase::Meadow
                    };
                    self.input.push(RunInput::ChooseNode { node: *node });
                    return Vec::new();
                };
                // The convergent finale is already installed in the round.
                if !matches!(chosen.kind, TrailNodeKind::Grove { .. }) {
                    let hole = match generate_route_hole(route.seed, next, route.modifier) {
                        Ok(hole) => hole,
                        Err(errors) => {
                            return rejected(&errors.iter().map(ToString::to_string)
                                .collect::<Vec<_>>().join("\n"));
                        }
                    };
                    self.round.replace_next_hole(hole);
                }
                self.hole_seeds[next] = route.seed;
                self.route_picks.push(RoutePick { hole: next + 1, index: *node, route });
                self.trail_path.push(*node);
                return self.advance(RunInput::ChooseNode { node: *node });
            }
            Some(RunInput::ChooseEvent { choice }) => {
                let Some(card) = self.event_card(*choice) else {
                    return rejected("choose one of the current meadow options");
                };
                if let Some(reason) = card.unavailable {
                    return rejected(reason);
                }
                if let Err(reason) = self.resolve_meadow(card.choice.effect) {
                    return rejected(&reason);
                }
                self.phase = RunPhase::Route;
                self.input.push(RunInput::ChooseEvent { choice: *choice });
                return Vec::new();
            }
            Some(RunInput::Buy { slot }) if self.phase == RunPhase::Clubhouse => {
                let Some(card) = self.shop_card(*slot) else { return rejected("no card for sale in that slot") };
                if let Some(reason) = card.unavailable {
                    return rejected(reason);
                }
                self.acorns -= card.price;
                self.clubhouse_discounts = self.clubhouse_discounts.saturating_sub(1);
                let card = self.clubhouse.stock[*slot].take().unwrap();
                self.grant(card);
                self.input.push(RunInput::Buy { slot: *slot });
                return Vec::new();
            }
            Some(RunInput::Rest) if self.phase == RunPhase::Clubhouse => {
                if self.skip_rest {
                    return rejected("you promised to skip this rest");
                }
                if self.clubhouse.rested || self.acorns == self.acorn_cap() {
                    return rejected("rest only once, with room for acorns");
                }
                self.acorns = (self.acorns + CLUBHOUSE_REST).min(self.acorn_cap());
                self.clubhouse.rested = true;
                self.input.push(RunInput::Rest);
                return Vec::new();
            }
            Some(RunInput::Leave) if self.phase == RunPhase::Clubhouse => {
                self.clubhouse = Clubhouse::default();
                self.clubhouse_discounts = 0;
                self.skip_rest = false;
                self.phase = RunPhase::Route;
                self.input.push(RunInput::Leave);
                return Vec::new();
            }
            Some(RunInput::Buy { .. } | RunInput::Rest | RunInput::Leave) => {
                return rejected("visit a clubhouse first");
            }
            Some(RunInput::Advance) => {
                if self.phase != RunPhase::Ready {
                    return rejected("choose the next route to advance this run");
                }
                return self.advance(RunInput::Advance);
            }
            Some(_) if self.phase != RunPhase::Playing => return rejected("no hole is in play"),
            Some(RunInput::UseItem { slot }) => {
                let Some(&card) = self.pouch.get(*slot) else {
                    return rejected("No item in that slot");
                };
                let upgrade = &self.content.upgrades[card];
                let Reward::Item { effect } = upgrade.reward else {
                    return rejected("That slot does not contain a consumable");
                };
                if let Err(reason) = self.round.use_item(effect) {
                    return rejected(reason);
                }
                if effect == crate::content::ItemEffect::Mulligan && self.goal().is_some() {
                    self.goal_progress.undo();
                    self.goals.last_mut().unwrap().met = self.goal_progress.met();
                }
                self.pouch.remove(*slot);
                self.items_used.push(ItemChange {
                    hole: self.round.index() + 1,
                    id: upgrade.id.clone(),
                    slot: *slot,
                });
                self.input.push(RunInput::UseItem { slot: *slot });
                return Vec::new();
            }
            Some(RunInput::Swing(swing)) => Some(RoundInput::Swing(swing.clone())),
            Some(RunInput::DeclareUnplayable) => Some(RoundInput::DeclareUnplayable),
            Some(RunInput::Relief(choice)) => Some(RoundInput::Relief(*choice)),
            None if self.phase != RunPhase::Playing => return Vec::new(),
            None => None,
        };
        let shot = match &round_input {
            Some(RoundInput::Swing(swing)) => {
                let world = self.world();
                world.club(&swing.club).map(|club| {
                    (swing.shot_type.for_loft(club.launch_deg), world.surface())
                })
            }
            _ => None,
        };
        let goal = self.goal().map(|goal| (goal.rule, goal.reward));
        let putter = matches!(&round_input, Some(RoundInput::Swing(swing))
            if goal.is_some() && self.world().club(&swing.club).is_some_and(|club| club.launch_deg == 0.0));
        let counted_putt = putter && (!matches!(goal, Some((GoalRule::OnePutt, _)))
            || shot.is_some_and(|(_, lie)| lie == crate::Surface::Green));
        let accepted = self.round.inputs().len();
        let mut events = self.round.step(round_input);
        if let Some(input) = input
            && self.round.inputs().len() > accepted
        {
            self.input.push(input);
        }
        if let Some((kind, lie)) = shot
            && events.iter().any(|event| matches!(event, Event::Swing { .. }))
        {
            self.feats.shot(kind, lie);
        }
        if events.iter().any(|event| match event {
            Event::Penalty { .. } => true,
            Event::Relief(taken) => taken.reason == crate::ReliefReason::Unplayable,
            _ => false,
        }) {
            self.feats.penalty();
        }
        let hole = self.index() + 1;
        self.relief_taken
            .extend(events.iter().filter_map(|event| match event {
                Event::Relief(taken) => Some((hole, *taken)),
                _ => None,
            }));
        if let Some((rule, _)) = goal {
            let achieved = self.goal_progress.observe(rule, &self.round.world().hole, &events, counted_putt);
            self.goals.last_mut().unwrap().met = self.goal_progress.met();
            if achieved {
                events.push(Event::GoalAchieved);
            }
        }

        let world = self.world();
        if world.phase == Phase::Holed {
            self.acorns = score_acorns(
                self.acorns, world.strokes, world.hole.par, self.route_bonus(),
                world.relic_available(Relic::BirdieBonus), self.acorn_cap(),
            );
            if self.goal_met() {
                match goal.map(|(_, reward)| reward) {
                    Some(GoalReward::Acorn) => self.acorns = (self.acorns + 1).min(self.acorn_cap()),
                    Some(GoalReward::ClubhouseDiscount) => self.clubhouse_discounts += 1,
                    None => {}
                }
            }
            self.feats.hole(
                self.round.world().strokes,
                self.round.world().hole.par,
                self.modifier() == Some(Modifier::GoldenHour),
            );
            self.phase = if self.round.is_complete() {
                self.feats.complete(self.acorns);
                RunPhase::Complete
            } else if self.acorns == 0 {
                RunPhase::AcornsSpent
            } else {
                self.deal();
                RunPhase::Offer
            };
        } else if world.phase == Phase::Aiming && self.acorns() == 0 {
            self.acorns = 0;
            self.phase = RunPhase::AcornsSpent;
        }
        events
    }

    fn grant(&mut self, card: usize) {
        let upgrade = &self.content.upgrades[card];
        if matches!(upgrade.reward, Reward::Item { .. }) {
            self.items_gained.push(ItemChange {
                hole: self.index() + 1,
                id: upgrade.id.clone(),
                slot: self.pouch.len(),
            });
            self.pouch.push(card);
        } else {
            self.acquired.push(card);
        }
    }

    fn shop_slot(reward: &Reward) -> usize {
        match reward {
            Reward::Relic { .. } => 0,
            Reward::Club { .. } => 1,
            Reward::Item { .. } => 2,
        }
    }

    fn open_clubhouse(&mut self) {
        let mut rng = Rng::new(self.seed ^ 0x5348_4F50 ^ self.index() as u64);
        let mut pools = [Vec::new(), Vec::new(), Vec::new()];
        for card in self.upgrade_pool() {
            pools[Self::shop_slot(&self.content.upgrades[card].reward)].push(card);
        }
        for (card, upgrade) in self.content.upgrades.iter().enumerate() {
            if matches!(upgrade.reward, Reward::Item { .. }) {
                pools[2].push(card);
            }
        }
        self.clubhouse = Clubhouse {
            stock: pools.map(|pool| {
                let roll = rng.next_u64();
                (!pool.is_empty()).then(|| pool[(roll % pool.len() as u64) as usize])
            }),
            rested: false,
        };
    }

    fn advance(&mut self, input: RunInput) -> Vec<Event> {
        let seed = self.hole_seeds[self.index() + 1];
        self.applied_upgrades = self.acquired.len();
        let (clubs, tuning, relics) = self.loadout();
        let dry_raincap = self.version >= RunReplay::BALANCE_VERSION;
        let perk = self.caddie().map(|caddie| caddie.perk);
        let events = self.round.advance_with(|hole: Hole| {
            let mut world = World::new(hole, clubs, seed)
                .with_upgrades(tuning, relics)
                .with_dry_raincap(dry_raincap);
            world.set_caddie_perk(perk);
            world
        });
        self.phase = RunPhase::Playing;
        self.feats.next_hole();
        self.goal_progress = goal::Progress::default();
        if let Some(goal) = self.goal() {
            self.goals.push(GoalResult { hole: self.index() + 1, id: goal.id.clone(), met: false });
        }
        self.input.push(input);
        events
    }

    fn loadout(
        &self,
    ) -> (
        Vec<Club>,
        Vec<(String, ClubTuning)>,
        Vec<crate::content::Relic>,
    ) {
        let mut clubs = self.starters.clone();
        let driver_speed = match self.caddie().map(|caddie| caddie.quirk) {
            // Ballistic carry scales with the square of launch speed.
            Some(CaddieQuirk::DriverCarry { scale }) => Some(crate::math::sqrt(scale)),
            _ => None,
        };
        if let Some(scale) = driver_speed && let Some(driver) = clubs.iter_mut().find(|club| club.id == "driver") {
            driver.speed *= scale;
        }
        let mut tuning = Vec::new();
        let mut relics = Vec::new();
        for upgrade in self.acquired().take(self.applied_upgrades) {
            match &upgrade.reward {
                Reward::Club {
                    base,
                    speed_scale,
                    miss_scale,
                    roll_scale,
                } => {
                    let mut variant = self
                        .starters
                        .iter()
                        .find(|c| c.id == *base)
                        .expect("validated starter club")
                        .clone();
                    variant.id.clone_from(&upgrade.id);
                    variant.name.clone_from(&upgrade.name);
                    variant.speed *= speed_scale;
                    if base == "driver" && let Some(scale) = driver_speed {
                        variant.speed *= scale;
                    }
                    clubs.push(variant);
                    tuning.push((
                        upgrade.id.clone(),
                        ClubTuning {
                            miss: *miss_scale,
                            roll: *roll_scale,
                        },
                    ));
                }
                Reward::Relic { rule } => relics.push(*rule),
                Reward::Item { .. } => {}
            }
        }
        (clubs, tuning, relics)
    }

    fn unlocked(&self, upgrade: &Upgrade) -> bool {
        !RunReplay::has_stamps(self.version)
            || upgrade.requires_stamp.is_none_or(|stamp| self.starting_stamps.earned.contains(&stamp))
    }

    fn upgrade_pool(&self) -> impl Iterator<Item = usize> + '_ {
        (0..self.content.upgrades.len()).filter(|&i| {
            let reward = &self.content.upgrades[i].reward;
            let eligible = match reward {
                Reward::Item { .. } => false,
                Reward::Relic { rule: Relic::ShotShaping } => self.version >= RunReplay::SHAPING_VERSION,
                Reward::Relic { rule: Relic::BirdieBonus | Relic::HeavyBall | Relic::PunchRoll
                    | Relic::FlopStop | Relic::WetBackspin | Relic::CarryFastGreens } =>
                    matches!(self.version, RunReplay::SYNERGY_VERSION | RunReplay::TRAIL_SYNERGY_VERSION..),
                _ => true,
            };
            eligible && self.unlocked(&self.content.upgrades[i]) && !self.acquired.contains(&i)
        })
    }

    fn deal(&mut self) {
        let mut pool: Vec<_> = self.upgrade_pool().collect();
        for _ in 0..3 {
            let slot = (self.offer_rng.next_u64() % pool.len() as u64) as usize;
            self.offers.push(pool.swap_remove(slot));
        }
        if self.version >= RunReplay::ITEM_VERSION && self.pouch.len() < POUCH_CAPACITY {
            let items: Vec<_> = self
                .content
                .upgrades
                .iter()
                .enumerate()
                .filter(|(_, card)| matches!(card.reward, Reward::Item { .. }) && self.unlocked(card))
                .map(|(i, _)| i)
                .collect();
            if !items.is_empty() {
                // Preserve the upgrade draw and keep item offers independent of route picks.
                let mut rng = Rng::new(self.seed ^ 0x504F_5543_48 ^ self.index() as u64);
                self.offers[2] = items[(rng.next_u64() % items.len() as u64) as usize];
            }
        }
    }
}

fn hole_params(index: usize) -> Params {
    Params {
        par: [3, 3, 4, 3, 4, 4, 5, 4, 5][index],
        difficulty: 0.1 + 0.7 * index as f32 / (HOLES - 1) as f32,
        size: None,
    }
}

type Trail = Vec<Vec<TrailNode>>;

fn generate_trail(seed: u64, hole_seeds: &[u64], grove: bool, rules: &rung::Rules) -> Result<(Trail, Vec<Hole>), Vec<Diagnostic>> {
    let mut trail = Vec::with_capacity(HOLES);
    let mut holes = Vec::with_capacity(HOLES);
    for (row, &seed) in hole_seeds.iter().enumerate() {
        if grove && row + 1 == HOLES {
            let (hole, twist) = r#gen::generate_grove_with_creek(seed, rules.grove)?;
            let modifier = Modifier::GoldenHour;
            let route = RoutePreview {
                seed,
                name: hole.name.clone(),
                par: hole.par,
                yards: (hole.tee.dist_xy(hole.cup) * 10.0).round() as i32,
                modifier,
                bonus_acorns: modifier.bonus(),
                goal: None,
            };
            trail.push(vec![TrailNode { kind: TrailNodeKind::Grove { route, twist }, next: Vec::new() }]);
            holes.push(hole);
            break;
        }
        let mut routes = route_options_with_difficulty(seed, row, rules.harder_routes)?;
        for route in &mut routes {
            if row > 0 {
                route.preview.bonus_acorns = route.preview.bonus_acorns.min(rules.route_bonus_cap);
            }
        }
        // With a single start and at most two outgoing paths, row 1 needs two nodes.
        match row {
            0 => routes.truncate(1),
            1 => routes.truncate(2),
            _ => {}
        }
        let nodes: Vec<_> = routes.iter_mut().map(|route| {
            route.preview.name.clone_from(&route.hole.name);
            TrailNode { kind: TrailNodeKind::Hole(route.preview.clone()), next: Vec::new() }
        }).collect();
        trail.push(nodes);
        holes.push(routes.swap_remove(0).hole);
    }

    let mut rng = Rng::new(seed ^ 0x5452_4149_4C);
    for row in 0..HOLES - 1 {
        let from = trail[row].len();
        let to = trail[row + 1].len();
        let roll = rng.next_u64();
        // These fan-out and merge patterns cover both rows in left-to-right
        // order. Equal-width rows keep their lanes and add one adjacent path.
        let edges: &[&[usize]] = match (from, to) {
            (2, 1) => &[&[0], &[0]],
            (3, 1) => &[&[0], &[0], &[0]],
            (1, 2) => &[&[0, 1]],
            (2, 3) => match roll % 3 {
                0 => &[&[0], &[1, 2]],
                1 => &[&[0, 1], &[2]],
                _ => &[&[0, 1], &[1, 2]],
            },
            (3, 2) => match roll % 3 {
                0 => &[&[0], &[0], &[1]],
                1 => &[&[0], &[1], &[1]],
                _ => &[&[0], &[0, 1], &[1]],
            },
            (2, 2) | (3, 3) => {
                for (index, node) in trail[row].iter_mut().enumerate() {
                    node.next.push(index);
                }
                let pairs = (from - 1) as u64;
                let left = (roll % pairs) as usize;
                if (roll / pairs) % 2 == 0 {
                    trail[row][left].next.push(left + 1);
                } else {
                    trail[row][left + 1].next.insert(0, left);
                }
                continue;
            }
            _ => unreachable!("trail generation limits row widths"),
        };
        for (node, next) in trail[row].iter_mut().zip(edges) {
            node.next.extend_from_slice(next);
        }
    }
    Ok((trail, holes))
}

/// Add separate stops between middle holes, keeping all nine playable rows.
fn insert_clubhouses(seed: u64, trail: &mut Trail) {
    let mut rng = Rng::new(seed ^ 0x434C_5542_484F_5553);
    let early = 2 + (rng.next_u64() % 3) as usize;
    let late = 5 + (rng.next_u64() % 3) as usize;
    let count = 1 + (rng.next_u64() % 2) as usize;
    // Insert from back to front so each gap refers to the original hole rows.
    for before in [late, early].into_iter().skip(2 - count) {
        insert_stop(trail, before, TrailNodeKind::Clubhouse);
    }
}

fn insert_stop(trail: &mut Trail, before: usize, kind: TrailNodeKind) {
    let next = (0..trail[before].len()).collect();
    for node in &mut trail[before - 1] {
        node.next = vec![0];
    }
    trail.insert(before, vec![TrailNode { kind, next }]);
}

fn generate_route_hole(seed: u64, index: usize, modifier: Modifier) -> Result<Hole, Vec<Diagnostic>> {
    r#gen::generate_route(seed, hole_params(index), Some(modifier))?.validate("generated route")
}

fn route_options(hole_seed: u64, index: usize) -> Result<Vec<Route>, Vec<Diagnostic>> {
    route_options_with_difficulty(hole_seed, index, 0)
}

fn route_options_with_difficulty(hole_seed: u64, index: usize, harder_routes: u32) -> Result<Vec<Route>, Vec<Diagnostic>> {
    // The original per-position hole seed comes from the run seed. Use a
    // separate stream so drawing routes cannot change the upgrade offers.
    let mut rng = Rng::new(hole_seed ^ 0x4F52_4341_434F_524E);
    let mild = Modifier::MILD[(rng.next_u64() % 3) as usize];
    let hard = Modifier::HARD[(rng.next_u64() % 3) as usize];
    let mut choices = vec![(hole_seed, mild), (rng.next_u64(), hard)];
    if rng.next_u64() % 4 == 0 {
        let remaining: Vec<_> = Modifier::MILD
            .into_iter()
            .chain(Modifier::HARD)
            .filter(|&modifier| modifier != mild && modifier != hard)
            .collect();
        let modifier = remaining[(rng.next_u64() % remaining.len() as u64) as usize];
        choices.push((rng.next_u64(), modifier));
    }
    // This stream changes route modifiers without shifting seeds or trail edges.
    if index > 0 && harder_routes > 0 {
        let mut difficulty = Rng::new(hole_seed ^ 0x5255_4E47_524F_5554);
        for i in 0..choices.len() {
            let modifier = choices[i].1;
            if Modifier::MILD.contains(&modifier) && difficulty.next_u64() % 100 < u64::from(harder_routes) {
                let hard: Vec<_> = Modifier::HARD.into_iter()
                    .filter(|&hard| !choices.iter().any(|&(_, current)| hard == current))
                    .collect();
                choices[i].1 = hard[(difficulty.next_u64() % hard.len() as u64) as usize];
            }
        }
    }
    let mut routes: Vec<Route> = Vec::with_capacity(choices.len());
    for (seed, modifier) in choices {
        let hole = generate_route_hole(seed, index, modifier)?;
        // Keep the generated hole intact. Its name seeds tree placement and terrain.
        let duplicates = routes
            .iter()
            .filter(|route| route.hole.name == hole.name)
            .count();
        let name = if duplicates == 0 {
            hole.name.clone()
        } else {
            format!("{} {}", hole.name, duplicates + 1)
        };
        let preview = RoutePreview {
            seed,
            name,
            par: hole.par,
            yards: (hole.tee.dist_xy(hole.cup) * 10.0).round() as i32,
            modifier,
            bonus_acorns: modifier.bonus(),
            goal: None,
        };
        routes.push(Route { preview, hole });
    }
    Ok(routes)
}

fn score_acorns(acorns: u32, strokes: u32, par: u32, bonus: u32, birdie_bonus: bool, cap: u32) -> u32 {
    if strokes <= par {
        let under_par = u32::from(strokes < par);
        (acorns + under_par * (1 + u32::from(birdie_bonus)) + bonus)
            .min(cap)
    } else {
        acorns.saturating_sub(strokes - par)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn content() -> (Vec<Club>, RunContent) {
        let clubs =
            crate::parse_clubs("clubs.json", include_str!("../../../content/clubs.json")).unwrap();
        let data = crate::content::parse_run_content(
            "run.json",
            include_str!("../../../content/run.json"),
            &clubs,
        )
        .unwrap();
        (clubs, data)
    }

    fn fixture(seed: u64) -> Run {
        let (clubs, data) = content();
        let mut run = Run::with_version(seed, &clubs, data, RunReplay::LINEAR_VERSION).unwrap();
        let data = serde_json::json!({
            "name": "Short", "par": 3, "tee": [1, 1], "cup": [2, 1],
            "surface": ["#####", "#TG##", "#####"],
            "height": ["00000", "00000", "00000"],
            "wind": [0.0, 0.0]
        });
        let hole = Hole::parse("short.json", &data.to_string()).unwrap();
        run.round = Round::new(vec![hole; HOLES], clubs, seed).unwrap();
        run
    }

    fn putt(power: f32) -> RunInput {
        RunInput::Swing(Swing {
            club: "putter".into(),
            aim_deg: 0.0,
            power,
            accuracy: 0.0,
            spin: crate::Spin::NONE,
            shot_type: crate::ShotType::Normal,
        })
    }

    #[test]
    fn caddies_gate_the_opening_input_and_apply_their_quirks() {
        let (clubs, data) = content();
        let choose = |index| RunInput::ChooseCaddie { index };
        let mut heron = Run::new(1, &clubs, data.clone()).unwrap();
        let wind = heron.world().shot_wind();
        assert_eq!(heron.phase(), RunPhase::Caddie);
        assert!(heron.apply(putt(0.5)).is_err());
        assert!(heron.apply(choose(3)).is_err());
        assert!(heron.apply(choose(2)).is_err());
        assert!(heron.replay().inputs.is_empty());
        heron.apply(choose(0)).unwrap();
        assert_eq!(heron.caddie().unwrap().id, "heron");
        assert_eq!(heron.world().shot_wind(), wind * 0.5);
        assert_eq!(heron.acorns(), 8);
        assert_eq!(heron.phase(), RunPhase::Playing);
        assert!(heron.apply(choose(1)).is_err());

        let mut badger = Run::new(1, &clubs, data.clone()).unwrap();
        badger.apply(choose(1)).unwrap();
        badger.open_clubhouse();
        badger.phase = RunPhase::Clubhouse;
        for (slot, price) in CLUBHOUSE_PRICES.into_iter().enumerate() {
            assert_eq!(badger.shop_card(slot).unwrap().price, price + 1);
        }
        badger.apply(RunInput::Buy { slot: 2 }).unwrap();
        assert_eq!(badger.acorns(), START_ACORNS - (CLUBHOUSE_PRICES[2] + 1));

        let mut daily = Run::daily(1, &clubs, data.clone()).unwrap();
        assert!(daily.caddies().all(|(_, stamp)| stamp.is_none()));
        daily.apply(choose(2)).unwrap();
        let driver = clubs.iter().find(|club| club.id == "driver").unwrap();
        assert_eq!(daily.world().club("driver").unwrap().speed, driver.speed * crate::math::sqrt(0.95));
        let book = StampBook { earned: [Stamp::Birdie].into_iter().collect(), ..StampBook::default() };
        let mut unlocked = Run::with_stamp_book(1, &clubs, data.clone(), book).unwrap();
        unlocked.apply(choose(2)).unwrap();
        assert_eq!(unlocked.caddie().unwrap().id, "rabbit");

        for run in [heron, daily, unlocked] {
            let replay: RunReplay = serde_json::from_slice(&serde_json::to_vec(&run.replay()).unwrap()).unwrap();
            let mut rebuilt = Run::from_replay_start(&replay, &clubs, data.clone()).unwrap();
            for input in replay.inputs.clone() {
                rebuilt.apply(input).unwrap();
            }
            assert_eq!(rebuilt.replay(), replay);
            assert_eq!(rebuilt.acorns(), run.acorns());
            assert_eq!(rebuilt.world().shot_wind(), run.world().shot_wind());
            assert_eq!(rebuilt.world().club("driver").unwrap().speed, run.world().club("driver").unwrap().speed);
        }

        for version in RunReplay::LEGACY_VERSION..=RunReplay::BALANCE_VERSION {
            let mut old = Run::with_version(1, &clubs, data.clone(), version).unwrap();
            assert_eq!(old.phase(), RunPhase::Playing);
            assert!(old.caddie().is_none());
            assert_eq!(old.acorns(), START_ACORNS);
            assert!(old.apply(choose(0)).is_err());
        }
    }

    #[test]
    fn stamp_replays_preserve_the_starting_pool_and_legacy_deals() {
        let (clubs, data) = content();
        // The opening three strokes of seed 5 earn Golden Hour on map runs.
        let inputs: Vec<RunInput> = serde_json::from_str(r#"[
            {"type":"swing","club":"driver","aim_deg":-84.2894,"power":0.9496523},
            {"type":"swing","club":"putter","aim_deg":-99.176216,"power":0.7613049},
            {"type":"swing","club":"putter","aim_deg":-49.720097,"power":0.19255295}
        ]"#).unwrap();
        let full = StampBook { earned: Stamp::ALL.into_iter().collect(), ..StampBook::default() };
        let empty = StampBook::default();

        for (version, book, has_trail, expected) in [
            (7, &full, true, ["moss_marble", "steady_iron", "mulligan_acorn"]),
            (8, &full, false, ["swallow_feather", "four_leaf", "mulligan_acorn"]),
            (9, &full, true, ["swallow_feather", "four_leaf", "mulligan_acorn"]),
            (10, &empty, true, ["raincap", "bank_putter", "mulligan_acorn"]),
            (10, &full, true, ["swallow_feather", "four_leaf", "mulligan_acorn"]),
        ] {
            let start = RunReplay { version, seed: 5, inputs: inputs.clone(), starting_stamps: book.clone(), daily: false, rung: 0 };
            let mut run = Run::from_replay_start(&start, &clubs, data.clone()).unwrap();
            assert_eq!(run.trail().is_some(), has_trail);
            for input in &start.inputs {
                run.apply(input.clone()).unwrap();
            }
            assert_eq!(run.phase(), RunPhase::Offer);
            assert!(run.offers().map(|u| u.id.as_str()).eq(expected), "v{version}, {book:?}");
            let earned: Vec<_> = run.new_stamps().collect();
            if version == 10 && book.is_empty() {
                assert_eq!(earned, [Stamp::GoldenHour]);
                assert!(!run.upgrade_pool().any(|i| run.content.upgrades[i].id == "maple_seed"));
            }
            if version == 10 && !book.is_empty() {
                assert!(earned.is_empty());
                assert!(run.upgrade_pool().any(|i| run.content.upgrades[i].id == "maple_seed"));
            }
            run.apply(RunInput::Choose { index: 0 }).unwrap();
            run.apply(if has_trail {
                RunInput::ChooseNode { node: 0 }
            } else {
                RunInput::ChooseRoute { index: 0 }
            }).unwrap();

            let saved = run.replay();
            let replay: RunReplay = serde_json::from_slice(&serde_json::to_vec(&saved).unwrap()).unwrap();
            assert_eq!(&replay.starting_stamps, if version == 10 { book } else { &empty });
            let mut restored = Run::from_replay_start(&replay, &clubs, data.clone()).unwrap();
            for input in replay.inputs {
                restored.apply(input).unwrap();
            }
            assert_eq!(restored.replay(), saved);
            assert_eq!(restored.scores(), run.scores());
            assert_eq!(restored.world().seed, run.world().seed);
            assert_eq!(restored.new_stamps().collect::<Vec<_>>(), earned);
            assert!(restored.acquired().map(|u| u.id.as_str()).eq([expected[0]]));
        }
    }

    #[test]
    fn full_run_replays_offers_picks_loadout_and_scores() {
        let mut original = fixture(17);
        assert!(original.apply(RunInput::Advance).is_err());
        assert!(original.apply(RunInput::Choose { index: 0 }).is_err());
        let mut deals = Vec::new();
        for index in 0..HOLES {
            assert_eq!(original.index(), index);
            assert_eq!(
                original.world().seed,
                if index == 0 {
                    17
                } else {
                    original.hole_seeds[index]
                }
            );
            let world = original.world();
            let distance = world.ball.pos.dist_xy(world.hole.cup);
            let power = world.power_for("putter", 0.0, distance, crate::Spin::NONE, crate::ShotType::Normal);
            original.apply(putt(power)).unwrap();
            assert_eq!(original.scores()[index].strokes, Some(1));
            if index + 1 < HOLES {
                assert_eq!(original.phase(), RunPhase::Offer);
                let ids: Vec<_> = original.offers().map(|u| u.id.clone()).collect();
                assert_eq!(ids.len(), 3);
                assert_ne!(ids[0], ids[1]);
                assert_ne!(ids[1], ids[2]);
                assert_ne!(ids[0], ids[2]);
                assert!(original.acquired().all(|u| !ids.contains(&u.id)));
                assert!(original.apply(RunInput::Choose { index: 3 }).is_err());
                deals.push(ids);
                let pick = index % 3;
                let id = original.offers().nth(pick).unwrap().id.clone();
                let is_club = matches!(
                    original.offers().nth(pick).unwrap().reward,
                    Reward::Club { .. }
                );
                original.apply(RunInput::Choose { index: pick }).unwrap();
                assert!(original.apply(RunInput::Choose { index: pick }).is_err());
                original.apply(RunInput::Advance).unwrap();
                assert_eq!(original.world().club(&id).is_some(), is_club);
                assert!(
                    original
                        .starters
                        .iter()
                        .all(|club| original.world().club(&club.id).is_some())
                );
            }
        }
        assert_eq!(original.phase(), RunPhase::Complete);
        assert_eq!(original.acorns(), MAX_ACORNS);
        let saved = original.replay();
        let replay: RunReplay =
            serde_json::from_str(&serde_json::to_string(&saved).unwrap()).unwrap();
        let mut actual = fixture(replay.seed);
        for input in replay.inputs {
            if matches!(input, RunInput::Choose { .. }) {
                let offer: Vec<_> = actual.offers().map(|u| u.id.clone()).collect();
                assert_eq!(offer, deals[actual.index()]);
            }
            actual.apply(input).unwrap();
        }
        assert_eq!(actual.replay(), saved);
        assert_eq!(actual.phase(), original.phase());
        assert_eq!(actual.acorns(), original.acorns());
        assert_eq!(actual.scores(), original.scores());
        assert!(
            actual
                .acquired()
                .map(|u| &u.id)
                .eq(original.acquired().map(|u| &u.id))
        );
        assert_eq!(actual.world().ball.pos, original.world().ball.pos);
    }

    #[test]
    fn explicit_water_relief_replays_through_run_inputs() {
        let make = || {
            let mut run = fixture(17);
            let hole = Hole::parse(
                "pond.json",
                r#"{
                    "name": "Pond", "par": 3, "tee": [1, 1], "cup": [8, 1],
                    "surface": ["FTFWWFFFG", "FTFWWFFFG", "FTFWWFFFG"],
                    "height": ["000000000", "000000000", "000000000"],
                    "wind": [0, 0]
                }"#,
            )
            .unwrap();
            run.round = Round::new(vec![hole], content().0, 17).unwrap();
            run
        };
        let mut played = make();
        let shot = putt(1.0);
        played.apply(shot.clone()).unwrap();
        assert_eq!(played.world().phase, Phase::Relief);
        assert!(played.apply(shot).is_err());
        played
            .apply(RunInput::Relief(ReliefChoice::DropBeside))
            .unwrap();
        let saved: RunReplay =
            serde_json::from_str(&serde_json::to_string(&played.replay()).unwrap()).unwrap();
        let mut replay = make();
        for input in saved.inputs {
            replay.apply(input).unwrap();
        }
        assert_eq!(played.relief_taken(), replay.relief_taken());
        assert_eq!(played.world().ball.pos, replay.world().ball.pos);
        assert_eq!(played.world().strokes, 2);
    }

    #[test]
    fn generated_seed_replays_a_gentle_stop_without_scoring_unfinished_hole() {
        let (clubs, data) = content();
        let mut original = Run::new(123, &clubs, data.clone()).unwrap();
        original.apply(RunInput::ChooseCaddie { index: 1 }).unwrap();
        assert!(
            original
                .world()
                .clubs
                .iter()
                .map(|club| &club.id)
                .eq(clubs.iter().map(|club| &club.id))
        );
        let par = original.world().hole.par;
        for _ in 0..par {
            original.apply(putt(0.0)).unwrap();
            assert_eq!(original.acorns(), START_ACORNS);
        }
        for left in (0..START_ACORNS).rev() {
            original.apply(putt(0.0)).unwrap();
            assert_eq!(original.acorns(), left);
        }
        assert_eq!(original.phase(), RunPhase::AcornsSpent);
        assert_eq!(original.index(), 0);
        assert_eq!(original.total(), RoundTotal::default());
        assert_eq!(original.world().strokes, par + START_ACORNS);
        assert!(original.apply(putt(0.0)).is_err());

        let replay = original.replay();
        let mut actual = Run::new(replay.seed, &clubs, data).unwrap();
        assert_eq!(actual.hole_seeds(), original.hole_seeds());
        for input in replay.inputs {
            actual.step(None); // idle ticks are intentionally omitted from replays
            actual.apply(input).unwrap();
        }
        assert_eq!(actual.phase(), original.phase());
        assert_eq!(actual.scores(), original.scores());
        assert_eq!(
            actual.world().hole.fingerprint(),
            original.world().hole.fingerprint()
        );
        assert_eq!(actual.world().ball.pos, original.world().ball.pos);
        assert_eq!(actual.world().strokes, original.world().strokes);
    }

    #[test]
    fn run_content_points_to_invalid_upgrades() {
        let (clubs, _) = content();
        let mut data: serde_json::Value =
            serde_json::from_str(include_str!("../../../content/run.json")).unwrap();
        data["upgrades"][0]["reward"]["base"] = serde_json::json!("hybrid");
        data["upgrades"][0]["reward"]["speed_scale"] = serde_json::json!(15.0);
        data["upgrades"][1]["id"] = data["upgrades"][0]["id"].clone();
        let errors =
            crate::content::parse_run_content("run.json", &data.to_string(), &clubs).unwrap_err();
        assert_eq!(errors.len(), 3);
        assert!(
            errors
                .iter()
                .all(|d| d.file == "run.json" && d.hint.is_some())
        );
        assert_eq!(errors[0].at, "upgrades[0]");
        assert_eq!(errors[2].at, "upgrades[1]");
    }

    #[test]
    fn acorns_pay_overage_and_refill_one_below_par() {
        assert_eq!(score_acorns(8, 4, 4, 0, false, MAX_ACORNS), 8);
        assert_eq!(score_acorns(8, 6, 4, 0, false, MAX_ACORNS), 6);
        assert_eq!(score_acorns(6, 3, 4, 0, false, MAX_ACORNS), 7);
        assert_eq!(score_acorns(8, 1, 4, 0, false, MAX_ACORNS), 9);
        assert_eq!(score_acorns(MAX_ACORNS, 2, 4, 0, false, MAX_ACORNS), MAX_ACORNS);
        assert_eq!(score_acorns(1, 6, 4, 0, false, MAX_ACORNS), 0);
        assert_eq!(score_acorns(8, 4, 4, Modifier::GoldenHour.bonus(), false, MAX_ACORNS), 10);
        assert_eq!(score_acorns(8, 3, 4, Modifier::Wooded.bonus(), false, MAX_ACORNS), 12);
        assert_eq!(score_acorns(8, 5, 4, Modifier::Wooded.bonus(), false, MAX_ACORNS), 7);
        assert_eq!(
            score_acorns(MAX_ACORNS, 4, 4, Modifier::GoldenHour.bonus(), false, MAX_ACORNS),
            MAX_ACORNS
        );
    }

    #[test]
    fn robin_badge_adds_one_acorn_under_par_and_respects_the_cap() {
        let mut run = fixture(17);
        let world = run.world();
        let holes = vec![world.hole.clone(); HOLES];
        let clubs = world.clubs.clone();
        run.round = Round::new_with(holes, |hole| {
            World::new(hole, clubs, 17).with_upgrades(vec![], vec![Relic::BirdieBonus])
        }).unwrap();
        let world = run.world();
        let distance = world.ball.pos.dist_xy(world.hole.cup);
        let power = world.power_for("putter", 0.0, distance, crate::Spin::NONE, crate::ShotType::Normal);
        run.apply(putt(power)).unwrap();
        assert_eq!(run.scores()[0].strokes, Some(1));
        assert_eq!(run.acorns(), START_ACORNS + 2);
        assert_eq!(score_acorns(8, 3, 4, 0, true, MAX_ACORNS), 10);
        assert_eq!(score_acorns(8, 2, 4, Modifier::GoldenHour.bonus(), true, MAX_ACORNS), 12);
        assert_eq!(score_acorns(8, 4, 4, 0, true, MAX_ACORNS), 8);
        assert_eq!(score_acorns(8, 5, 4, 0, true, MAX_ACORNS), 7);
        assert_eq!(score_acorns(12, 3, 4, Modifier::GoldenHour.bonus(), true, MAX_ACORNS), MAX_ACORNS);
    }

    #[test]
    fn v6_deals_its_original_pool_including_swallow_feather() {
        let (clubs, data) = content();
        let mut old = Run::with_version(1, &clubs, data.clone(), RunReplay::SHAPING_VERSION).unwrap();
        let current = Run::new(1, &clubs, data).unwrap();
        let pool: Vec<_> = old.upgrade_pool().map(|i| old.content.upgrades[i].id.as_str()).collect();
        assert_eq!(pool, [
            "long_driver", "steady_iron", "spin_wedge", "bank_putter", "skipping_stone",
            "sand_dollar", "wind_ribbon", "four_leaf", "dewdrop", "swallow_feather", "moss_marble",
        ]);
        assert_eq!(current.upgrade_pool().count(), pool.len() + 3);
        old.deal();
        assert!(old.offers().map(|u| u.id.as_str()).eq(["spin_wedge", "four_leaf", "still_air"]));
    }

    fn linear_replay() -> RunReplay {
        serde_json::from_str(include_str!("../tests/fixtures/linear-run.json")).unwrap()
    }

    #[test]
    fn old_runs_keep_the_same_linear_holes_and_offers() {
        let (clubs, data) = content();
        let saved = linear_replay();
        for version in [RunReplay::LEGACY_VERSION, RunReplay::LINEAR_VERSION] {
            let mut run = Run::with_version(saved.seed, &clubs, data.clone(), version).unwrap();
            for command in &saved.inputs {
                if matches!(command, RunInput::Choose { .. }) {
                    let offers: Vec<_> = run.offers().map(|u| u.id.as_str()).collect();
                    assert_eq!(offers, ["spin_wedge", "moss_marble", "four_leaf"]);
                }
                run.apply(command.clone()).unwrap();
            }
            assert_eq!(run.phase(), RunPhase::Playing);
            assert_eq!(run.index(), 1);
            assert_eq!(run.scores()[0].name, "Juniper Pool");
            assert_eq!(run.scores()[0].strokes, Some(3));
            assert_eq!(run.acorns(), 10);
            assert_eq!(run.world().hole.name, "Birch Pool");
            assert_eq!(run.world().seed, 13_819_372_491_320_860_226);
            assert_eq!(
                run.world().legacy_penalties,
                version == RunReplay::LEGACY_VERSION
            );
            assert!(run.route_picks().is_empty());
            assert_eq!(run.replay().version, version);
            assert_eq!(run.replay().inputs, saved.inputs);
        }
    }

    #[test]
    fn a_full_pouch_deals_permanent_rewards() {
        let (clubs, data) = content();
        let mut run = Run::new(17, &clubs, data).unwrap();
        for _ in 0..POUCH_CAPACITY {
            run.phase = RunPhase::Offer;
            run.deal();
            assert!(matches!(
                run.offers().nth(2).unwrap().reward,
                Reward::Item { .. }
            ));
            run.apply(RunInput::Choose { index: 2 }).unwrap();
        }
        assert_eq!(run.pouch().len(), POUCH_CAPACITY);
        run.deal();
        assert!(
            run.offers()
                .all(|card| !matches!(card.reward, Reward::Item { .. }))
        );
    }

    #[test]
    fn routed_v4_replay_keeps_its_third_upgrade_and_route() {
        let (clubs, data) = content();
        let saved: RunReplay =
            serde_json::from_str(include_str!("../tests/fixtures/routed-run.json")).unwrap();
        let mut run = Run::with_version(saved.seed, &clubs, data, saved.version).unwrap();
        for input in &saved.inputs {
            if matches!(input, RunInput::Choose { .. }) {
                assert!(run.offers().map(|u| u.id.as_str()).eq([
                    "spin_wedge",
                    "moss_marble",
                    "four_leaf"
                ]));
            }
            run.apply(input.clone()).unwrap();
        }
        assert_eq!(run.replay(), saved);
        assert_eq!(run.phase(), RunPhase::Playing);
        assert_eq!(run.scores()[0].strokes, Some(3));
        assert_eq!(run.acorns(), 10);
        assert_eq!(run.world().seed, 13_819_372_491_320_860_226);
        assert_eq!(run.world().hole.name, "Birch Pool");
        assert_eq!(run.modifier(), Some(Modifier::GoldenHour));
        assert!(run.world().relic_available(crate::content::Relic::Mulligan));
        assert_eq!(run.pouch().len(), 0);
    }

    #[test]
    fn item_offers_and_slot_uses_replay_without_consuming_rejected_inputs() {
        use crate::content::ItemEffect;
        let (clubs, mut data) = content();
        data.upgrades.retain(|card| !matches!(card.reward, Reward::Item { effect } if effect != ItemEffect::StillAir));
        let route = linear_replay();
        let mut run = Run::with_version(route.seed, &clubs, data.clone(), RunReplay::ITEM_VERSION).unwrap();
        let use_item = RunInput::UseItem { slot: 0 };
        assert!(run.apply(use_item.clone()).is_err());
        for input in route.inputs.into_iter().take(3) {
            run.apply(input).unwrap();
        }
        assert_eq!(run.offers().nth(2).unwrap().id, "still_air");
        run.apply(RunInput::Choose { index: 2 }).unwrap();
        assert!(run.apply(use_item.clone()).is_err());
        run.apply(RunInput::ChooseRoute { index: 0 }).unwrap();
        run.apply(use_item.clone()).unwrap();
        assert_eq!(run.world().shot_item(), Some(ItemEffect::StillAir));
        assert!(run.apply(use_item).is_err());
        run.apply(putt(0.0)).unwrap();
        assert_eq!(run.world().shot_item(), None);
        let saved: RunReplay =
            serde_json::from_str(&serde_json::to_string(&run.replay()).unwrap()).unwrap();
        let mut replay = Run::with_version(saved.seed, &clubs, data, saved.version).unwrap();
        for input in &saved.inputs {
            replay.apply(input.clone()).unwrap();
        }
        assert_eq!(saved.inputs.len(), 7);
        assert_eq!(replay.replay(), saved);
        assert_eq!(run.items_gained(), replay.items_gained());
        assert_eq!(run.items_used(), replay.items_used());
        assert_eq!(run.world().ball.pos, replay.world().ball.pos);
        assert_eq!(run.world().strokes, replay.world().strokes);
        assert_eq!(run.acorns(), replay.acorns());
    }

    #[test]
    fn routes_are_deterministic_and_independent_of_upgrade_choice() {
        let (clubs, data) = content();
        let saved = linear_replay();
        let make = || Run::with_version(saved.seed, &clubs, data.clone(), RunReplay::SHAPING_VERSION).unwrap();
        let mut a = make();
        let mut b = make();
        for command in saved
            .inputs
            .iter()
            .take_while(|input| matches!(input, RunInput::Swing(_)))
        {
            a.apply(command.clone()).unwrap();
            b.apply(command.clone()).unwrap();
        }
        assert!(a.apply(RunInput::ChooseRoute { index: 0 }).is_err());
        a.apply(RunInput::Choose { index: 0 }).unwrap();
        b.apply(RunInput::Choose { index: 1 }).unwrap();
        assert_eq!(a.phase(), RunPhase::Route);
        assert!(a.routes().eq(b.routes()));
        let count = a.routes().len();
        assert!((2..=3).contains(&count));
        assert!(a.apply(RunInput::Advance).is_err());
        assert!(a.apply(RunInput::ChooseRoute { index: count }).is_err());
        let chosen = a.routes().nth(1).unwrap().clone();
        a.apply(RunInput::ChooseRoute { index: 1 }).unwrap();
        assert_eq!(a.phase(), RunPhase::Playing);
        assert_eq!(a.world().hole.name, chosen.name);
        assert_eq!(a.world().hole.par, chosen.par);
        assert_eq!(a.world().seed, chosen.seed);
        assert_eq!(a.modifier(), Some(chosen.modifier));
        assert!(a.apply(RunInput::ChooseRoute { index: 1 }).is_err());

        let saved: RunReplay =
            serde_json::from_str(&serde_json::to_string(&a.replay()).unwrap()).unwrap();
        let mut replayed = Run::with_version(saved.seed, &clubs, data, saved.version).unwrap();
        for command in saved.inputs {
            replayed.apply(command).unwrap();
        }
        assert_eq!(replayed.route_picks(), a.route_picks());
        assert_eq!(
            replayed.world().hole.fingerprint(),
            a.world().hole.fingerprint()
        );
        assert_eq!(replayed.scores(), a.scores());
        assert_eq!(replayed.acorns(), a.acorns());
    }

    #[test]
    fn seeded_trails_cover_every_row_without_crossing() {
        let (clubs, data) = content();
        let mut saw_three = false;
        for seed in 1..=12 {
            let run = Run::with_version(seed, &clubs, data.clone(), RunReplay::TRAIL_SYNERGY_VERSION).unwrap();
            let trail = run.trail().unwrap();
            assert_eq!(trail.len(), HOLES);
            assert_eq!(trail[0].len(), 1);
            assert_eq!(trail[0][0].hole().unwrap().seed, run.world().seed);
            assert_eq!(run.modifier(), Some(trail[0][0].hole().unwrap().modifier));
            assert!(trail[HOLES - 1].iter().all(|node| node.next.is_empty()));
            for (row, pair) in trail.windows(2).enumerate() {
                let [from, to] = pair else { unreachable!() };
                assert!((2..=3).contains(&to.len()));
                saw_three |= to.len() == 3;
                let mut previous = 0;
                let mut reached = vec![false; to.len()];
                for node in from {
                    assert!((1..=2).contains(&node.next.len()));
                    assert!(node.next.windows(2).all(|edge| edge[0] + 1 == edge[1]));
                    for &next in &node.next {
                        assert!(next >= previous);
                        reached[next] = true;
                        previous = next;
                    }
                }
                assert!(reached.into_iter().all(|node| node));
                assert!(to.iter().all(|node| node.hole().unwrap().par == hole_params(row + 1).par));
            }
        }
        assert!(saw_three);

        let mut a = Run::with_version(1, &clubs, data.clone(), RunReplay::TRAIL_SYNERGY_VERSION).unwrap();
        let b = Run::with_version(1, &clubs, data.clone(), RunReplay::TRAIL_SYNERGY_VERSION).unwrap();
        let mut legacy = Run::with_version(1, &clubs, data, RunReplay::SYNERGY_VERSION).unwrap();
        assert_eq!(a.trail(), b.trail());
        a.deal();
        legacy.deal();
        assert!(a.offers().map(|card| &card.id).eq(legacy.offers().map(|card| &card.id)));
        assert!(a.apply(RunInput::ChooseNode { node: 0 }).is_err());
        a.phase = RunPhase::Route;
        assert!(a.apply(RunInput::ChooseNode { node: 2 }).is_err());
        assert!(a.apply(RunInput::ChooseRoute { index: 0 }).is_err());
        assert!(a.replay().inputs.is_empty());
    }

    #[test]
    fn clubhouses_occupy_seeded_middle_rows_between_nine_original_holes() {
        let (clubs, data) = content();
        let mut counts = [false; 3];
        for seed in 1..=16 {
            let old = Run::with_version(seed, &clubs, data.clone(), RunReplay::TRAIL_SYNERGY_VERSION).unwrap();
            let version = RunReplay::CLUBHOUSE_STAMP_VERSION;
            let run = Run::with_version(seed, &clubs, data.clone(), version).unwrap();
            let trail = run.trail().unwrap();
            let count = trail.len() - HOLES;
            assert!((1..=2).contains(&count));
            counts[count] = true;
            assert!(trail.iter().filter(|row| row[0].hole().is_some())
                .flatten().map(TrailNode::hole)
                .eq(old.trail().unwrap().iter().flatten().map(TrailNode::hole)));
            for (row, nodes) in trail.iter().enumerate() {
                if nodes[0].kind == TrailNodeKind::Clubhouse {
                    assert!((2..trail.len() - 1).contains(&row));
                    assert_eq!(nodes.len(), 1);
                    assert!(trail[row - 1].iter().all(|node| node.next == [0]));
                    assert!(nodes[0].next.iter().copied().eq(0..trail[row + 1].len()));
                }
            }
            assert_eq!(Run::with_version(seed, &clubs, data.clone(), version).unwrap().trail(), Some(trail));
        }
        assert!(counts[1] && counts[2]);
    }

    #[test]
    fn only_current_trails_converge_on_a_grove() {
        let (clubs, data) = content();
        for seed in 1..=16 {
            let v12 = RunReplay::CLUBHOUSE_STAMP_VERSION;
            let old = Run::with_version(seed, &clubs, data.clone(), v12).unwrap();
            let run = Run::with_version(seed, &clubs, data.clone(), RunReplay::GROVE_VERSION).unwrap();
            let trail = run.trail().unwrap();
            let previous = old.trail().unwrap();
            let last = trail.len() - 1;
            assert_eq!(trail.len(), previous.len());
            assert_eq!(trail[..last - 1], previous[..last - 1]);
            assert!(previous[last].len() > 1);
            assert_eq!(trail[last].len(), 1);
            assert!(trail[last - 1].iter().all(|node| node.next == [0]));
            let node = &trail[last][0];
            assert!(node.next.is_empty());
            assert!(matches!(node.kind, TrailNodeKind::Grove { .. }));
            assert_eq!(node.hole().unwrap().name, run.round.hole_at(HOLES - 1).name);
        }
    }

    #[test]
    fn meadow_v16_replays_without_goals_or_price_changes() {
        let (clubs, data) = content();
        let replay: RunReplay = serde_json::from_str(include_str!("../tests/fixtures/meadow-run-v16.json")).unwrap();
        assert_eq!(replay.version, RunReplay::MEADOW_VERSION);
        let mut run = Run::from_replay_start(&replay, &clubs, data).unwrap();
        assert!(run.trail().unwrap().iter().flatten().filter_map(TrailNode::hole).all(|route| route.goal.is_none()));
        for input in replay.inputs.iter().cloned() {
            if let RunInput::Buy { slot } = input {
                let card = run.shop_card(slot).unwrap();
                assert_eq!((card.upgrade.id.as_str(), card.price), ("moss_marble", 4));
            }
            run.apply(input).unwrap();
        }
        assert_eq!(run.replay(), replay);
        assert!(run.goals().is_empty());
        assert_eq!(run.phase(), RunPhase::Complete);
        assert_eq!(run.acorns(), 6);
        assert!(run.scores().iter().map(|score| score.strokes.unwrap()).eq([4, 3, 5, 3, 5, 6, 8, 5, 4]));
    }

    #[test]
    fn goal_rewards_respect_the_acorn_cap_and_discount_one_purchase() {
        for (reward, opening, closing) in [
            (GoalReward::Acorn, 6, 8),
            (GoalReward::Acorn, MAX_ACORNS - 1, MAX_ACORNS),
            (GoalReward::ClubhouseDiscount, 6, 7),
        ] {
            let mut run = fixture(17);
            run.version = RunReplay::GOAL_VERSION;
            run.acorns = opening;
            if reward == GoalReward::ClubhouseDiscount {
                run.clubhouse_discounts = 1;
            }
            let world = run.world();
            let power = world.power_for("putter", 0.0, world.ball.pos.dist_xy(world.hole.cup), crate::Spin::NONE, crate::ShotType::Normal);
            let route = RoutePreview {
                seed: 17, name: "Short".into(), par: 3, yards: 10, modifier: Modifier::GoldenHour,
                bonus_acorns: 0,
                goal: Some(Goal { id: "two_putts".into(), rule: GoalRule::TwoPutts, reward }),
            };
            run.route_picks.push(RoutePick { hole: 1, index: 0, route });
            run.goals.push(GoalResult { hole: 1, id: "two_putts".into(), met: false });
            run.apply(putt(power)).unwrap();
            assert!(run.goal_met());
            assert_eq!(run.acorns(), closing);
            if reward == GoalReward::ClubhouseDiscount {
                run.open_clubhouse();
                run.phase = RunPhase::Clubhouse;
                assert_eq!(run.shop_card(1).unwrap().price, CLUBHOUSE_PRICES[1] - 1);
                assert!(run.apply(RunInput::Buy { slot: 3 }).is_err());
                run.apply(RunInput::Rest).unwrap();
                assert_eq!(run.shop_card(1).unwrap().price, CLUBHOUSE_PRICES[1] - 1);
                run.apply(RunInput::Buy { slot: 1 }).unwrap();
                assert_eq!(run.acorns(), closing + CLUBHOUSE_REST - (CLUBHOUSE_PRICES[1] - 1));
                assert_eq!(run.shop_card(2).unwrap().price, CLUBHOUSE_PRICES[2] - 1);
                run.apply(RunInput::Buy { slot: 2 }).unwrap();
                assert_eq!(run.shop_card(0).unwrap().price, CLUBHOUSE_PRICES[0]);
                run.clubhouse_discounts = 1;
                run.apply(RunInput::Leave).unwrap();
                assert_eq!(run.clubhouse_discounts, 0);
            }
        }
    }

    #[test]
    fn trail_rungs_apply_cumulative_rules() {
        let (clubs, data) = content();
        let mut runs: Vec<_> = (0..=data.max_rung()).map(|rung| {
            Run::with_rung(1, &clubs, data.clone(), StampBook::default(), rung).unwrap()
        }).collect();
        assert_eq!(runs.len(), 6);
        let count_hard = |run: &Run| {
            run.trail().unwrap().iter().flatten().filter(|node| {
                node.hole().is_some_and(|route| Modifier::HARD.contains(&route.modifier))
            }).count()
        };
        assert_eq!(runs[0].trail(), runs[2].trail());
        assert!(count_hard(&runs[3]) > count_hard(&runs[2]));
        for (plain, harder) in runs[2].trail().unwrap().iter().zip(runs[3].trail().unwrap()) {
            assert_eq!(plain.len(), harder.len());
            for (a, b) in plain.iter().zip(harder) {
                assert_eq!(a.next, b.next);
                assert_eq!(a.hole().map(|route| route.seed), b.hole().map(|route| route.seed));
            }
        }
        let final_twist = &runs[4].trail().unwrap().last().unwrap()[0].kind;
        assert!(matches!(final_twist, TrailNodeKind::Grove { twist: GroveTwist::CreekCarry, .. }));
        assert_eq!(runs[3].round.hole_at(HOLES - 1).green_speed(), 10.0);
        assert_eq!(runs[4].round.hole_at(HOLES - 1).green_speed(), 12.0);
        let water_tiles = |hole: &Hole| {
            (0..hole.h).flat_map(|y| (0..hole.w).map(move |x| hole.surface(x, y)))
                .filter(|&surface| surface == crate::Surface::Water).count()
        };
        assert!(water_tiles(runs[4].round.hole_at(HOLES - 1)) > water_tiles(runs[3].round.hole_at(HOLES - 1)));

        for (rung, run) in runs.iter_mut().enumerate() {
            assert_eq!(run.rung_twists().len(), rung);
            let base = if rung == 0 { 0 } else { 2 };
            assert_eq!(run.acorns(), START_ACORNS - base);
            run.apply(RunInput::ChooseCaddie { index: 0 }).unwrap();
            assert_eq!(run.acorns(), 8 - base);
            run.open_clubhouse();
            run.phase = RunPhase::Clubhouse;
            run.clubhouse_discounts = 1;
            let price = CLUBHOUSE_PRICES[0] - 1 + if rung < 2 { 0 } else { 2 };
            assert_eq!(run.shop_card(0).unwrap().price, price);

            let cap = if rung < 5 { MAX_ACORNS } else { 11 };
            assert_eq!(run.acorn_cap(), cap);
            assert_eq!(score_acorns(cap - 1, 2, 3, 3, true, run.acorn_cap()), cap);
            run.acorns = cap - 1;
            run.apply(RunInput::Rest).unwrap();
            assert_eq!(run.acorns(), cap);
        }
        let mut badger = Run::with_rung(1, &clubs, data.clone(), StampBook::default(), 2).unwrap();
        badger.apply(RunInput::ChooseCaddie { index: 1 }).unwrap();
        badger.open_clubhouse();
        assert_eq!(badger.shop_card(0).unwrap().price, CLUBHOUSE_PRICES[0] + 3);
        assert!(Run::with_rung(1, &clubs, data, StampBook::default(), 6).is_err());
    }

    #[test]
    fn v17_replays_the_original_two_putt_goal_and_discount() {
        let (clubs, data) = content();
        let replay: RunReplay = serde_json::from_str(include_str!("../tests/fixtures/goal-run-v17.json")).unwrap();
        let mut run = Run::from_replay_start(&replay, &clubs, data).unwrap();
        let mut purchase_checked = false;
        for input in &replay.inputs {
            if let RunInput::Buy { slot } = input {
                assert_eq!(run.shop_card(*slot).unwrap().price, 2);
                purchase_checked = true;
            }
            run.apply(input.clone()).unwrap();
        }
        assert!(purchase_checked);
        assert_eq!(run.replay(), replay);
        assert_eq!(run.goals()[1], GoalResult { hole: 6, id: "two_putts".into(), met: true });
        assert_eq!(run.phase(), RunPhase::Complete);
        assert_eq!(run.total().vs_par(), 7);
        assert_eq!(run.acorns(), 7);
    }

    #[test]
    fn clubhouse_enforces_health_stock_capacity_and_rest_limits() {
        let (clubs, data) = content();
        let mut run = Run::new(1, &clubs, data).unwrap();
        assert!(run.apply(RunInput::Buy { slot: 0 }).is_err());
        assert!(run.apply(RunInput::Rest).is_err());
        assert!(run.apply(RunInput::Leave).is_err());
        run.open_clubhouse();
        run.phase = RunPhase::Clubhouse;
        assert!(run.apply(RunInput::Buy { slot: 3 }).is_err());
        assert!(matches!(run.shop_card(0).unwrap().upgrade.reward, Reward::Relic { .. }));
        assert!(matches!(run.shop_card(1).unwrap().upgrade.reward, Reward::Club { .. }));
        let item = run.clubhouse.stock[2].unwrap();
        run.pouch = vec![item; POUCH_CAPACITY];
        assert!(run.apply(RunInput::Buy { slot: 2 }).is_err());
        run.acorns = 4;
        assert!(run.apply(RunInput::Buy { slot: 0 }).is_err());
        assert!(run.replay().inputs.is_empty());
        run.apply(RunInput::Buy { slot: 1 }).unwrap();
        assert_eq!(run.acorns(), 1);
        assert_eq!(run.acquired().count(), 1);
        assert!(run.shop_card(1).is_none());
        assert!(run.apply(RunInput::Buy { slot: 1 }).is_err());
        run.acorns = MAX_ACORNS - 1;
        run.apply(RunInput::Rest).unwrap();
        assert_eq!(run.acorns(), MAX_ACORNS);
        assert!(run.apply(RunInput::Rest).is_err());
        run.pouch.pop();
        run.apply(RunInput::Buy { slot: 2 }).unwrap();
        assert_eq!(run.acorns(), MAX_ACORNS - 2);
        assert_eq!(run.pouch.len(), POUCH_CAPACITY);
        assert_eq!(run.items_gained().len(), 1);
        assert!(run.apply(RunInput::Rest).is_err());
        assert_eq!(run.replay().inputs, [
            RunInput::Buy { slot: 1 }, RunInput::Rest, RunInput::Buy { slot: 2 },
        ]);
    }

    #[test]
    fn generated_routes_include_two_and_three_distinct_choices() {
        let mut counts = [false; 4];
        let mut saw_duplicate_hole_name = false;
        for seed in 0..32 {
            for index in 1..HOLES {
                let first = route_options(seed, index).unwrap();
                let again = route_options(seed, index).unwrap();
                assert!(
                    first
                        .iter()
                        .map(|r| &r.preview)
                        .eq(again.iter().map(|r| &r.preview))
                );
                counts[first.len()] = true;
                for (i, route) in first.iter().enumerate() {
                    assert!(
                        first[..i]
                            .iter()
                            .all(|other| other.preview.modifier != route.preview.modifier)
                    );
                    assert!(
                        first[..i]
                            .iter()
                            .all(|other| other.preview.name != route.preview.name)
                    );
                    saw_duplicate_hole_name |= first[..i]
                        .iter()
                        .any(|other| other.hole.name == route.hole.name);
                    assert_eq!(
                        route.preview.yards,
                        (route.hole.tee.dist_xy(route.hole.cup) * 10.0).round() as i32
                    );
                }
            }
        }
        assert_eq!(counts, [false, false, true, true]);
        assert!(saw_duplicate_hole_name);
    }
}
