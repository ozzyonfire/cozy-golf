use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use golf_app::{App, Content, DailyDate, DailyResult, Play};
use golf_driver::evaluation::{Bot, Skill};
use golf_sim::content::{ItemEffect, MeadowEffect, Reward, RunContent, Upgrade, parse_run_content};
use golf_sim::rng::Rng;
use golf_sim::run::{CLUBHOUSE_PRICES, GoalResult, HOLES, Modifier, Run, RunInput, RunPhase, RunReplay};
use golf_sim::stamps::{Stamp, StampBook};
use golf_sim::{Club, Surface, Swing};
use golf_view::art::Art;
use golf_view::run::Screen;
use serde::{Deserialize, Serialize};
use serde_json::json;

use super::{
    Args, configure, load_clubs, print_json, read, report_diags, stage_preview, write_frame_png,
};

pub fn load_content(args: &Args, clubs: &[Club]) -> Result<RunContent, String> {
    let path = PathBuf::from(args.get("content").unwrap_or("content")).join("run.json");
    let data = parse_run_content(&path.display().to_string(), &read(&path)?, clubs)
        .map_err(report_diags)?;
    let art = Art::load().map_err(|errors| errors.join("\n"))?;
    for (i, u) in data.upgrades().iter().enumerate() {
        if art.get_sprite(&u.id).is_none() {
            return Err(format!(
                "{}:upgrades[{i}].id: error: no sprite named '{}'\n    hint: add this id to content/art/sprites.txt",
                path.display(),
                u.id
            ));
        }
    }
    for caddie in data.caddies() {
        for id in [caddie.id.clone(), format!("{}_mini", caddie.id)] {
            if art.get_sprite(&id).is_none() {
                return Err(format!("content/art/sprites.txt: missing caddie sprite '{id}'"));
            }
        }
    }
    for (i, event) in data.events().iter().enumerate() {
        if art.get_sprite(&event.id).is_none() {
            return Err(format!(
                "{}:events[{i}].id: error: no sprite named '{}'\n    hint: add this id to content/art/sprites.txt",
                path.display(),
                event.id
            ));
        }
    }
    for stamp in Stamp::ALL {
        if art.get_sprite(stamp.icon()).is_none() {
            return Err(format!("content/art/sprites.txt: missing sprite '{}'", stamp.icon()));
        }
    }
    Ok(data)
}

pub fn staged_items(args: &Args, clubs: &[Club]) -> Result<Vec<Upgrade>, String> {
    let Some(ids) = args.get("items") else {
        return Ok(Vec::new());
    };
    let content = load_content(args, clubs)?;
    let ids: Vec<_> = ids.split(',').map(str::trim).collect();
    if ids.len() > golf_sim::run::POUCH_CAPACITY {
        return Err(format!(
            "--items: at most {} items",
            golf_sim::run::POUCH_CAPACITY
        ));
    }
    ids.into_iter()
        .map(|id| {
            content
                .upgrades()
                .iter()
                .find(|u| u.id == id && matches!(u.reward, Reward::Item { .. }))
                .cloned()
                .ok_or_else(|| format!("--items: unknown item '{id}'"))
        })
        .collect()
}

pub fn stamp_book(args: &Args) -> Result<StampBook, String> {
    let mut book = match (args.get("stamps"), args.get("stamp-book")) {
        (Some(_), Some(_)) => Err("use either --stamps or --stamp-book".to_string()),
        (None, Some(path)) => serde_json::from_str(&read(Path::new(path))?)
            .map_err(|e| format!("{path}: {e}")),
        (Some(ids), None) => {
            let mut book = StampBook::default();
            for id in ids.split(',').map(str::trim) {
                let stamp = Stamp::deserialize(serde::de::value::StrDeserializer::<serde::de::value::Error>::new(id))
                    .map_err(|_| format!("--stamps: unknown stamp '{id}'"))?;
                book.earned.insert(stamp);
            }
            Ok(book)
        }
        (None, None) => Ok(StampBook::default()),
    }?;
    if args.get("screen") == Some("stamps") && args.get("rung").is_some() {
        book.highest_rung_finished = args.num("rung", 0)?;
        book.earned.insert(Stamp::Trail);
    }
    Ok(book)
}

#[derive(Serialize)]
struct Pick {
    after_hole: usize,
    offers: Vec<String>,
    index: usize,
    picked: String,
}

#[derive(Serialize)]
struct Purchase {
    after_hole: usize,
    slot: usize,
    id: String,
    price: u32,
}

#[derive(Serialize)]
struct Rest {
    after_hole: usize,
    acorns: u32,
}

#[derive(Serialize)]
struct EventPick {
    after_hole: usize,
    event: String,
    choice: usize,
    label: String,
    effect: MeadowEffect,
    acorns_gained: u32,
    traded_item: Option<String>,
    relic_gained: Option<String>,
}

struct RunLog {
    picks: Vec<Pick>,
    opening_acorns: Vec<u32>,
    closing_acorns: Vec<u32>,
    purchases: Vec<Purchase>,
    rests: Vec<Rest>,
    clubhouse_visits: usize,
    events: Vec<EventPick>,
}

impl RunLog {
    fn new(run: &Run) -> Self {
        Self {
            picks: Vec::new(),
            opening_acorns: vec![run.acorns()],
            closing_acorns: Vec::new(),
            purchases: Vec::new(),
            rests: Vec::new(),
            clubhouse_visits: 0,
            events: Vec::new(),
        }
    }

    fn apply(&mut self, run: &mut Run, input: RunInput) -> Result<(), String> {
        let hole = run.index();
        let before = run.acorns();
        match input {
            RunInput::ChooseCaddie { .. } => {
                run.apply(input)?;
                self.opening_acorns[0] = run.acorns();
            }
            RunInput::Choose { index } => {
                let offers: Vec<_> = run.offers().map(|u| u.id.clone()).collect();
                run.apply(input)?;
                self.closing_acorns.push(before);
                self.picks.push(Pick {
                    after_hole: hole + 1,
                    picked: offers[index].clone(),
                    offers,
                    index,
                });
            }
            RunInput::ChooseEvent { choice } => {
                let event = run.meadow_event().ok_or("no meadow encounter is active")?.id.clone();
                let card = run.event_card(choice).ok_or("no meadow choice at that index")?;
                let label = card.choice.label.clone();
                let effect = card.choice.effect;
                let trade = effect == MeadowEffect::TradeItemForRelic;
                let traded_item = if trade { run.pouch().next().map(|item| item.id.clone()) } else { None };
                run.apply(input)?;
                self.events.push(EventPick {
                    after_hole: hole + 1,
                    event, choice, label, effect,
                    acorns_gained: run.acorns() - before,
                    traded_item,
                    relic_gained: if trade { run.acquired().last().map(|relic| relic.id.clone()) } else { None },
                });
            }
            RunInput::Buy { slot } => {
                let card = run.shop_card(slot).ok_or("no card for sale in that slot")?;
                let purchase = Purchase {
                    after_hole: hole + 1, slot, id: card.upgrade.id.clone(), price: card.price,
                };
                run.apply(input)?;
                self.purchases.push(purchase);
            }
            RunInput::Rest => {
                run.apply(input)?;
                self.rests.push(Rest { after_hole: hole + 1, acorns: run.acorns() - before });
            }
            RunInput::ChooseNode { .. } => {
                run.apply(input)?;
                if run.phase() == RunPhase::Clubhouse {
                    self.clubhouse_visits += 1;
                }
            }
            _ => run.apply(input)?,
        }
        if run.index() != hole {
            self.opening_acorns.push(run.acorns());
        }
        Ok(())
    }
}

pub fn date(args: &Args) -> Result<Option<DailyDate>, String> {
    args.get("date")
        .map(|date| date.parse().map_err(|err| format!("--date: {err}")))
        .transpose()
}

fn setup(args: &Args) -> Result<(Run, RunLog), String> {
    let daily = date(args)?;
    let rung = args.num("rung", 0)?;
    if daily.is_some() && rung != 0 {
        return Err("Daily Trail uses rung 0".into());
    }
    if daily.is_some() && ["seed", "replay", "stamps", "stamp-book"].iter().any(|key| args.get(key).is_some()) {
        return Err("--date supplies the run seed and a shared starting pool; omit --seed, --replay, --stamps and --stamp-book".into());
    }
    let replay = args
        .get("replay")
        .map(|path| {
            let replay: RunReplay = serde_json::from_str(&read(Path::new(path))?)
                .map_err(|e| format!("{path}: {e}"))?;
            if !RunReplay::supports(replay.version) {
                return Err(format!(
                    "{path}: unsupported run replay version {}",
                    replay.version
                ));
            }
            Ok::<_, String>(replay)
        })
        .transpose()?;
    let clubs = load_clubs(args)?;
    let mut content = load_content(args, &clubs)?;
    if let Some(id) = args.get("event") {
        if args.get("screen") != Some("meadow") || replay.is_some() || args.get("dump-state").is_some() {
            return Err("--event requires --screen meadow without --replay or --dump-state".into());
        }
        if !content.retain_event(id) {
            return Err(format!("--event: unknown meadow event '{id}'"));
        }
    }
    let mut run = if let Some(replay) = &replay {
        if ["stamps", "stamp-book", "caddie", "rung"].iter().any(|key| args.get(key).is_some()) {
            return Err("the replay already supplies the rung, starting stamp book and caddie choice".into());
        }
        Run::from_replay_start(replay, &clubs, content)
    } else if let Some(date) = daily {
        Run::daily(date.seed(), &clubs, content)
    } else {
        let mut book = stamp_book(args)?;
        if matches!(args.get("screen"), Some("runstart" | "caddie"))
            && rung > book.unlocked_rung(content.max_rung())
        {
            book.earned.insert(Stamp::Trail);
            book.record_rung_finish(rung - 1);
        }
        Run::with_rung(args.num("seed", 1)?, &clubs, content, book, rung)
    }.map_err(report_diags)?;
    let mut log = RunLog::new(&run);
    if let Some(replay) = replay {
        for (i, input) in replay.inputs.into_iter().enumerate() {
            log.apply(&mut run, input)
                .map_err(|e| format!("run replay input {}: {e}", i + 1))?;
        }
    }
    Ok((run, log))
}

fn choose(run: &mut Run, policy: &str, log: &mut RunLog, rng: &mut Rng) -> Result<(), String> {
    let index = if policy == "random" {
        (rng.next_u64() % run.offers().len() as u64) as usize
    } else {
        run.offers()
            .position(|u| {
                matches!(
                    (&u.reward, policy),
                    (Reward::Relic { .. }, "relic") | (Reward::Club { .. }, "club")
                ) || (policy == "item" && useful_bot_item(&u.reward))
            })
            .unwrap_or(0)
    };
    log.apply(run, RunInput::Choose { index })
}

fn useful_bot_item(reward: &Reward) -> bool {
    // The bot already plans from the complete shot path.
    matches!(reward, Reward::Item { effect } if *effect != ItemEffect::LaserLine)
}

fn choose_route(
    run: &mut Run,
    policy: &str,
    log: &mut RunLog,
    rng: &mut Rng,
) -> Result<(), String> {
    let count = run.trail().map_or_else(|| run.routes().len(), |_| run.reachable_nodes().len());
    if count == 0 {
        return Err("no reachable routes".into());
    }
    let index = if policy == "random" && count > 1 {
        (rng.next_u64() % count as u64) as usize
    } else {
        0
    };
    log.apply(run, run.route_input(index).expect("checked route index"))
}

fn shop(run: &mut Run, policy: &str, log: &mut RunLog, rng: &mut Rng) -> Result<(), String> {
    let affordable = |slot| run.shop_card(slot).is_some_and(|card| {
        // The earliest shop can come after two holes. Leave room for the
        // opening stretch's mistakes before spending acorns on a reward.
        let reserve = if run.index() == 1 { 6 } else { 1 };
        card.unavailable.is_none() && run.acorns().saturating_sub(card.price) >= reserve
            && (policy != "item" || useful_bot_item(&card.upgrade.reward))
    });
    let minimum = match policy {
        "relic" => 11,
        "club" if run.index() == 1 => run.acorn_cap(),
        "club" => 10,
        "item" => 7,
        _ => 6,
    };
    let slot = if run.acorns() < minimum {
        None
    } else {
        match policy {
            "random" => {
                let mut choices = vec![None];
                choices.extend((0..CLUBHOUSE_PRICES.len()).filter(|&slot| affordable(slot)).map(Some));
                choices[(rng.next_u64() % choices.len() as u64) as usize]
            }
            "relic" => Some(0).filter(|&slot| affordable(slot)),
            "club" => Some(1).filter(|&slot| affordable(slot)),
            "item" => Some(2).filter(|&slot| affordable(slot)),
            _ => (0..CLUBHOUSE_PRICES.len()).find(|&slot| affordable(slot)),
        }
    };
    if let Some(slot) = slot {
        log.apply(run, RunInput::Buy { slot })?;
    } else if run.acorns() < run.acorn_cap() && !run.clubhouse_rest_blocked() {
        log.apply(run, RunInput::Rest)?;
    }
    log.apply(run, RunInput::Leave)
}

fn choose_event(run: &mut Run, policy: &str, log: &mut RunLog, rng: &mut Rng) -> Result<(), String> {
    let event = run.meadow_event().ok_or("no meadow encounter is active")?;
    let available: Vec<_> = event.choices.iter().enumerate().filter_map(|(index, choice)| {
        run.event_card(index).filter(|card| card.unavailable.is_none()).map(|_| (index, choice.effect))
    }).collect();
    let next_modifier = || {
        run.trail().and_then(|trail| trail[run.trail_row() + 1][0].hole()).map(|route| route.modifier)
    };
    let choice = if policy == "random" {
        available[(rng.next_u64() % available.len() as u64) as usize].0
    } else {
        available.iter().find(|(_, effect)| match effect {
            MeadowEffect::TradeItemForRelic => policy != "item",
            MeadowEffect::Picnic => true,
            MeadowEffect::SkipNextRest => run.acorns() <= 9,
            MeadowEffect::SoggyNextHole => next_modifier() != Some(Modifier::GoldenHour),
            MeadowEffect::RerollModifiers => {
                matches!(next_modifier(), Some(Modifier::Breezy | Modifier::Wooded | Modifier::NarrowFairway))
                    || (policy == "club" && next_modifier() == Some(Modifier::Soggy))
            }
            MeadowEffect::WalkOn => false,
        }).or_else(|| available.iter().find(|(_, effect)| *effect == MeadowEffect::WalkOn))
            .ok_or("meadow has no walk-on choice")?.0
    };
    log.apply(run, RunInput::ChooseEvent { choice })
}

fn walk_on(run: &mut Run, log: &mut RunLog) -> Result<(), String> {
    let choice = run.meadow_event().and_then(|event| {
        event.choices.iter().position(|choice| choice.effect == MeadowEffect::WalkOn)
    }).ok_or("meadow has no walk-on choice")?;
    log.apply(run, RunInput::ChooseEvent { choice })
}

fn play_hole(run: &mut Run, skill: Skill) -> Result<(), String> {
    play_hole_until(run, skill, u32::MAX, false)
}

fn play_hole_until(run: &mut Run, skill: Skill, strokes: u32, stop_at_goal: bool) -> Result<(), String> {
    let mut bot = Bot::new(skill, run.world().seed).with_trail_shots();
    while run.phase() == RunPhase::Playing {
        if let Some(choice) = bot.relief_choice(run.world()) {
            run.apply(RunInput::Relief(choice))?;
            continue;
        }
        if run.world().strokes >= strokes {
            break;
        }
        let item_slot = run.pouch().position(|card| {
            let Reward::Item { effect } = card.reward else {
                return false;
            };
            let world = run.world();
            world.can_use_item(effect).is_ok()
                && match effect {
                    ItemEffect::Mulligan => {
                        world.last_rest.dist_xy(world.hole.cup)
                            <= world.ball.pos.dist_xy(world.hole.cup)
                    }
                    ItemEffect::StillAir => world.surface() != Surface::Green,
                    _ => true,
                }
        });
        if let Some(slot) = item_slot {
            run.apply(RunInput::UseItem { slot })?;
        }
        let swing = bot
            .next_swing(run.world())
            .ok_or("autoplay found no shot")?;
        run.apply(RunInput::Swing(swing))?;
        if stop_at_goal && run.goal_met() {
            break;
        }
    }
    Ok(())
}

fn choose_caddie(run: &mut Run, log: &mut RunLog, policy: &str, requested: Option<&str>) -> Result<(), String> {
    let available: Vec<_> = run.caddies().enumerate()
        .filter_map(|(index, (card, lock))| lock.is_none().then_some((index, card.id.as_str())))
        .collect();
    let lookup = |id| available.iter().find(|&&(_, candidate)| candidate == id).map(|&(index, _)| index);
    let index = if let Some(id) = requested {
        lookup(id).ok_or_else(|| format!("--caddie: unknown or locked caddie '{id}'"))?
    } else if policy == "random" {
        let mut rng = Rng::new(run.world().seed ^ 0x4341_4444_4945);
        available[(rng.next_u64() % available.len() as u64) as usize].0
    } else {
        match policy {
            "club" => lookup("badger"),
            "item" => lookup("rabbit").or_else(|| lookup("badger")),
            "relic" => lookup("rabbit"),
            _ => None,
        }.unwrap_or(0)
    };
    log.apply(run, RunInput::ChooseCaddie { index })
}

fn play_run(run: &mut Run, log: &mut RunLog, skill: Skill, policy: &str, caddie: Option<&str>) -> Result<(), String> {
    choose_caddie(run, log, policy, caddie)?;
    let mut rng = Rng::new(run.world().seed ^ 0x524F_5554_4550_4943);
    let mut shop_rng = Rng::new(run.world().seed ^ 0x5348_4F50_5049_434B);
    let mut event_rng = Rng::new(run.world().seed ^ 0x4D45_4144_4F57_424F);
    while !run.is_finished() {
        match run.phase() {
            RunPhase::Playing => play_hole(run, skill)?,
            RunPhase::Offer => choose(run, policy, log, &mut rng)?,
            RunPhase::Route => choose_route(run, policy, log, &mut rng)?,
            RunPhase::Clubhouse => shop(run, policy, log, &mut shop_rng)?,
            RunPhase::Meadow => choose_event(run, policy, log, &mut event_rng)?,
            _ => return Err("unexpected phase in automated run".into()),
        }
    }
    Ok(())
}

pub fn simulate(args: &Args) -> Result<(), String> {
    let policy = args.get("picks").unwrap_or("first");
    if !matches!(policy, "first" | "random" | "relic" | "club" | "item") {
        return Err("--picks must be first, random, relic, club or item".into());
    }
    let skill = args.get("skill").unwrap_or("perfect").parse::<Skill>()?;
    if let Some(seeds) = args.get("seeds") {
        if ["seed", "date", "replay", "out"]
            .iter()
            .any(|key| args.get(key).is_some())
        {
            return Err("--seeds cannot be combined with --seed, --date, --replay or --out".into());
        }
        return batch(args, seeds, skill, policy);
    }
    let (mut run, mut log) = setup(args)?;
    if args.get("replay").is_none() {
        play_run(&mut run, &mut log, skill, policy, args.get("caddie"))?;
    }
    let replay = run.replay();
    if let Some(path) = args.get("out") {
        let data = serde_json::to_string_pretty(&replay).map_err(|e| e.to_string())?;
        std::fs::write(path, data).map_err(|e| format!("{path}: {e}"))?;
    }
    print_json(&report(&run, &log, replay.seed));
    Ok(())
}

fn total_vs_par(run: &Run) -> i64 {
    DailyResult::from_run(run).vs_par
}

struct SeedResult {
    seed: u64,
    caddie: String,
    stamps: Vec<Stamp>,
    completed: bool,
    hole: usize,
    vs_par: i64,
    acorns: u32,
    picks: Vec<Pick>,
    purchases: Vec<Purchase>,
    rests: usize,
    clubhouse_visits: usize,
    events: Vec<EventPick>,
    goals: Vec<GoalResult>,
}

fn play_seed(
    seed: u64,
    clubs: &[Club],
    content: &RunContent,
    book: &StampBook,
    rung: usize,
    skill: Skill,
    policy: &str,
    caddie: Option<&str>,
) -> Result<SeedResult, String> {
    let mut run = Run::with_rung(seed, clubs, content.clone(), book.clone(), rung).map_err(report_diags)?;
    let mut log = RunLog::new(&run);
    play_run(&mut run, &mut log, skill, policy, caddie)?;
    Ok(SeedResult {
        seed,
        caddie: run.caddie().expect("automated caddie choice").id.clone(),
        stamps: run.new_stamps().collect(),
        completed: run.phase() == RunPhase::Complete,
        hole: run.index() + 1,
        vs_par: total_vs_par(&run),
        acorns: run.acorns(),
        picks: log.picks,
        purchases: log.purchases,
        rests: log.rests.len(),
        clubhouse_visits: log.clubhouse_visits,
        events: log.events,
        goals: run.goals().to_vec(),
    })
}

#[derive(Default)]
struct PickCount {
    offered: usize,
    picked: usize,
}

fn batch(args: &Args, seeds: &str, skill: Skill, policy: &str) -> Result<(), String> {
    let (first, last) = seeds
        .split_once("..")
        .and_then(|(first, last)| Some((first.parse::<u64>().ok()?, last.parse::<u64>().ok()?)))
        .filter(|(first, last)| first <= last)
        .ok_or("--seeds must be an ascending inclusive range like 1..50")?;
    let count = usize::try_from(u128::from(last) - u128::from(first) + 1)
        .map_err(|_| "--seeds range is too large")?;
    let clubs = load_clubs(args)?;
    let content = load_content(args, &clubs)?;
    let book = stamp_book(args)?;
    let rung = args.num("rung", 0)?;
    let requested = args.get("caddie");
    let workers = count.min(std::thread::available_parallelism().map_or(1, usize::from));

    let mut histogram = BTreeMap::new();
    let mut caddies: BTreeMap<_, _> = content.caddies().iter()
        .map(|card| (card.id.as_str(), (0, 0)))
        .collect();
    let mut stamps_earned = BTreeMap::new();
    let mut completed = 0;
    let mut acorns = 0.0;
    let mut scores = Vec::new();
    let mut purchases = BTreeMap::new();
    let mut acorns_spent = 0;
    let mut rests = 0;
    let mut visits = 0;
    let mut goal_counts: BTreeMap<_, _> = content.goals().iter()
        .map(|goal| (goal.id.as_str(), (0usize, 0usize)))
        .collect();
    let mut event_choices = BTreeMap::<String, BTreeMap<usize, usize>>::new();
    let mut upgrades: BTreeMap<_, _> = content
        .upgrades()
        .iter()
        .map(|upgrade| (upgrade.id.as_str(), PickCount::default()))
        .collect();

    std::thread::scope(|scope| {
        let handles: Vec<_> = (0..workers)
            .map(|worker| {
                let clubs = &clubs;
                let content = &content;
                let book = &book;
                scope.spawn(move || {
                    (first + worker as u64..=last)
                        .step_by(workers)
                        .map(|seed| {
                            play_seed(seed, clubs, content, book, rung, skill, policy, requested)
                                .map_err(|err| format!("runsim seed {seed}: {err}"))
                        })
                        .collect::<Result<Vec<_>, _>>()
                })
            })
            .collect();
        for handle in handles {
            for result in handle.join().map_err(|_| "runsim worker panicked")?? {
                completed += usize::from(result.completed);
                let (runs, finishes) = caddies.get_mut(result.caddie.as_str()).unwrap();
                *runs += 1;
                *finishes += usize::from(result.completed);
                *histogram.entry(result.hole).or_insert(0) += 1;
                scores.push(result.vs_par);
                stamps_earned.insert(result.seed, result.stamps);
                acorns += f64::from(result.acorns);
                rests += result.rests;
                visits += result.clubhouse_visits;
                for goal in result.goals {
                    let (offered, met) = goal_counts.get_mut(goal.id.as_str()).unwrap();
                    *offered += 1;
                    *met += usize::from(goal.met);
                }
                for pick in result.events {
                    *event_choices.entry(pick.event).or_default().entry(pick.choice).or_default() += 1;
                }
                for purchase in result.purchases {
                    acorns_spent += purchase.price;
                    *purchases.entry(purchase.id).or_insert(0) += 1;
                }
                for pick in result.picks {
                    upgrades.get_mut(pick.picked.as_str()).unwrap().picked += 1;
                    for offered in pick.offers {
                        upgrades.get_mut(offered.as_str()).unwrap().offered += 1;
                    }
                }
            }
        }
        Ok::<_, String>(())
    })?;
    scores.sort_unstable();
    let n = count as f64;
    let percentile = |p| {
        let index: f64 = p * (n - 1.0);
        let lo = scores[index as usize] as f64;
        let hi = scores[index.ceil() as usize] as f64;
        lo + (hi - lo) * index.fract()
    };
    let upgrade_pick_rates: BTreeMap<_, _> = upgrades
        .into_iter()
        .map(|(id, PickCount { picked, offered })| {
            let rate = (offered > 0).then(|| picked as f64 / offered as f64);
            (
                id,
                json!({ "picked": picked, "offered": offered, "rate": rate }),
            )
        })
        .collect();
    let caddies: BTreeMap<_, _> = caddies.into_iter().map(|(id, (runs, completed))| {
        let rate = (runs > 0).then(|| completed as f64 / runs as f64);
        (id, json!({ "runs": runs, "completed": completed, "completion_rate": rate }))
    }).collect();
    let goal_met_rates: BTreeMap<_, _> = goal_counts.into_iter().map(|(id, (offered, met))| {
        let rate = (offered > 0).then(|| met as f64 / offered as f64);
        (id, json!({ "offered": offered, "met": met, "rate": rate }))
    }).collect();
    println!(
        "{}",
        json!({
            "goal_met_rates": goal_met_rates,
            "caddies": caddies,
            "seeds": { "first": first, "last": last },
            "skill": skill,
            "rung": rung,
            "picks": policy,
            "runs": count,
            "completed": completed,
            "completion_rate": completed as f64 / n,
            "end_holes": histogram,
            "stamps_earned": stamps_earned,
            "score_vs_par": {
                "mean": scores.iter().map(|&score| score as f64).sum::<f64>() / n,
                "p10": percentile(0.1),
                "p50": percentile(0.5),
                "p90": percentile(0.9),
            },
            "mean_acorns": acorns / n,
            "upgrade_pick_rates": upgrade_pick_rates,
            "event_choices": event_choices,
            "clubhouse": { "visits": visits, "rests": rests, "acorns_spent": acorns_spent, "purchases": purchases },
        })
    );
    Ok(())
}

fn report(run: &Run, log: &RunLog, seed: u64) -> serde_json::Value {
    let holes: Vec<_> = run
        .scores()
        .iter()
        .zip(run.hole_seeds())
        .enumerate()
        .map(|(i, (s, seed))| {
            let route = run.route_picks().iter().find(|pick| pick.hole == i + 1);
            let strokes = s
                .strokes
                .or_else(|| (i == run.index()).then_some(run.world().strokes));
            let acorns = log.opening_acorns.get(i).map(|&opening| {
                let closing = log
                    .closing_acorns
                    .get(i)
                    .copied()
                    .unwrap_or_else(|| run.acorns());
                (
                    closing.saturating_sub(opening),
                    opening.saturating_sub(closing),
                )
            });
            json!({
                "hole": i + 1,
                "seed": seed,
                "name": s.name,
                "par": s.par,
                "strokes": strokes,
                "vs_par": strokes.map(|n| i64::from(n) - i64::from(s.par)),
                "acorns_earned": acorns.map(|(earned, _)| earned),
                "acorns_spent": acorns.map(|(_, spent)| spent),
                "holed": s.strokes.is_some(),
                "reached": i <= run.index(),
                "modifier": route.map(|pick| pick.route.modifier).or_else(|| {
                    (i == 0).then(|| run.trail().and_then(|trail| trail[0][0].hole()).map(|hole| hole.modifier)).flatten()
                }),
            })
        })
        .collect();
    let reason = match run.phase() {
        RunPhase::Complete => Some("completed"),
        RunPhase::AcornsSpent => Some("out_of_acorns"),
        _ => None,
    };
    json!({
        "seed": seed,
        "rung": run.rung(),
        "acorn_cap": run.acorn_cap(),
        "caddie": run.caddie().map(|card| &card.id),
        "goals_offered": run.goals().len(),
        "goals_met": run.goals().iter().filter(|goal| goal.met).count(),
        "goals": run.goals(),
        "end": reason.map(|reason| json!({
            "hole": run.index() + 1,
            "name": run.world().hole.name,
            "reason": reason,
            "acorns": run.acorns(),
        })),
        "phase": run.phase(),
        "acorns": run.acorns(),
        "starting_acorns": log.opening_acorns[0],
        "holes_reached": run.index() + 1,
        "holes_completed": run.scores().iter().filter(|s| s.strokes.is_some()).count(),
        "total": run.total(),
        "vs_par": run.total().vs_par(),
        "total_vs_par": total_vs_par(run),
        "holes": holes,
        "picks": log.picks,
        "stamps_earned": run.new_stamps().collect::<Vec<_>>(),
        "routes": run.route_picks(),
        "clubhouse_visits": log.clubhouse_visits,
        "events": log.events,
        "purchases": log.purchases,
        "rests": log.rests,
        "relief": run.relief_taken(),
        "items_gained": run.items_gained(),
        "items_used": run.items_used(),
        "pouch": run.pouch().map(|u| &u.id).collect::<Vec<_>>(),
        "clubs": run.acquired().filter(|u| matches!(u.reward, Reward::Club { .. }))
            .map(|u| &u.id).collect::<Vec<_>>(),
        "relics": run.relics().map(|(u, _)| &u.id).collect::<Vec<_>>(),
    })
}

pub fn stage(args: &Args, name: &str) -> Result<(), String> {
    let screen = match name {
        "runstart" => Some(Screen::Start),
        "caddie" => Some(Screen::Caddie),
        "offer" => Some(Screen::Offer),
        "route" | "map" => Some(Screen::Route),
        "clubhouse" => Some(Screen::Clubhouse),
        "meadow" => Some(Screen::Meadow),
        "runintro" => Some(Screen::Intro),
        "runend" => Some(Screen::End),
        _ => None,
    };
    let goal_toast = args.get("goal-toast") == Some("true");
    if goal_toast && (name != "runstatus" || args.get("hole-index").is_none()) {
        return Err("--goal-toast requires --screen runstatus and --hole-index".into());
    }
    let (mut run, mut log) = setup(args)?;
    if screen == Some(Screen::Caddie) && args.get("caddie").is_some() {
        return Err("--screen caddie shows the choice before selection; omit --caddie".into());
    }
    let show_opening = matches!(screen, Some(Screen::Caddie | Screen::Start));
    if run.phase() == RunPhase::Caddie && (!show_opening || args.get("caddie").is_some())
        && args.get("replay").is_none()
    {
        choose_caddie(&mut run, &mut log, "first", args.get("caddie"))?;
    }
    if args.get("hole-index").is_some() {
        let index = args.num("hole-index", 0usize)?;
        if index >= HOLES || args.get("replay").is_some()
            || !matches!(screen, None | Some(Screen::Intro | Screen::End))
        {
            return Err(format!("--hole-index expects 0..{} on runintro, runstatus, or runend without a replay", HOLES - 1));
        }
        if screen == Some(Screen::End) && index + 1 != HOLES {
            return Err("--screen runend requires the final --hole-index".into());
        }
        let mut rng = Rng::new(0);
        while !run.is_finished() && run.index() < index {
            match run.phase() {
                RunPhase::Playing => play_hole(&mut run, Skill::Good)?,
                RunPhase::Offer => choose(&mut run, "relic", &mut log, &mut rng)?,
                RunPhase::Route => choose_route(&mut run, "first", &mut log, &mut rng)?,
                RunPhase::Meadow => walk_on(&mut run, &mut log)?,
                RunPhase::Clubhouse => {
                    if run.acorns() < run.acorn_cap() && !run.clubhouse_rest_blocked() {
                        log.apply(&mut run, RunInput::Rest)?;
                    }
                    log.apply(&mut run, RunInput::Leave)?;
                }
                _ => return Err("unexpected phase while staging a hole".into()),
            }
        }
        if run.index() != index {
            return Err(format!("run ended before hole index {index}; try another seed"));
        }
        if screen == Some(Screen::End) {
            play_hole(&mut run, Skill::Perfect)?;
        } else if screen.is_none() {
            if goal_toast && run.goal().is_none() {
                return Err("this hole has no goal; try another seed or hole index".into());
            }
            let default_strokes = if goal_toast { u32::MAX } else { 0 };
            play_hole_until(&mut run, Skill::Perfect, args.num("strokes", default_strokes)?, goal_toast)?;
            if goal_toast && !run.goal_met() {
                return Err("the staged shots did not meet this goal".into());
            }
        }
    } else if args.get("replay").is_none() && matches!(screen, Some(Screen::Clubhouse | Screen::Meadow)) {
        let destination = if screen == Some(Screen::Meadow) { RunPhase::Meadow } else { RunPhase::Clubhouse };
        let mut rng = Rng::new(0);
        while !run.is_finished() && run.phase() != destination {
            match run.phase() {
                RunPhase::Playing => play_hole(&mut run, Skill::Perfect)?,
                RunPhase::Offer => choose(&mut run, "relic", &mut log, &mut rng)?,
                RunPhase::Route => choose_route(&mut run, "first", &mut log, &mut rng)?,
                RunPhase::Clubhouse => log.apply(&mut run, RunInput::Leave)?,
                RunPhase::Meadow => walk_on(&mut run, &mut log)?,
                _ => return Err("unexpected phase while staging a trail stop".into()),
            }
        }
    } else if args.get("replay").is_none() && !show_opening {
        let mut rng = Rng::new(0);
        play_hole(&mut run, Skill::Perfect)?;
        if screen != Some(Screen::Offer) && run.phase() == RunPhase::Offer {
            choose(&mut run, "relic", &mut log, &mut rng)?;
        }
        if screen != Some(Screen::Route) && run.phase() == RunPhase::Route {
            choose_route(&mut run, "first", &mut log, &mut rng)?;
        }
        if screen == Some(Screen::End) {
            while run.phase() == RunPhase::Playing {
                run.apply(RunInput::Swing(Swing {
                    club: "putter".into(),
                    aim_deg: 0.0,
                    power: 0.0,
                    accuracy: 0.0,
                    spin: golf_sim::Spin::NONE,
                    shot_type: golf_sim::ShotType::Normal,
                }))?;
            }
        }
    }
    let valid = match screen {
        Some(Screen::Start) => run.index() == 0 && run.world().strokes == 0,
        Some(Screen::Caddie) => run.phase() == RunPhase::Caddie,
        Some(Screen::Offer) => run.phase() == RunPhase::Offer,
        Some(Screen::Route) => run.phase() == RunPhase::Route,
        Some(Screen::Clubhouse) => run.phase() == RunPhase::Clubhouse,
        Some(Screen::Meadow) => run.phase() == RunPhase::Meadow,
        Some(Screen::Intro) => run.phase() == RunPhase::Playing && run.world().strokes == 0,
        Some(Screen::End) => run.is_finished(),
        None => run.phase() == RunPhase::Playing || goal_toast,
    };
    if !valid {
        return Err(format!(
            "cannot stage '{name}' in phase {:?}; use a matching replay or another seed",
            run.phase()
        ));
    }
    let staged = staged_items(args, &run.world().clubs)?;
    let mut summary = report(&run, &log, run.replay().seed);
    summary["current_goal"] = json!(run.goal());
    if let Some(twist) = run.grove_twist() {
        summary["grove_twist"] = json!(twist);
    }
    if screen == Some(Screen::Route) && let Some(trail) = run.trail() {
        summary["trail"] = json!(trail);
        summary["current_row"] = json!(run.trail_row());
        summary["current_node"] = json!(run.current_node());
        summary["reachable_nodes"] = json!(run.reachable_nodes());
    }
    if screen == Some(Screen::Caddie) {
        summary["highest_selectable_rung"] = json!(run.highest_selectable_rung());
        summary["rung_twists"] = json!(run.rung_twists());
        summary["caddie_choices"] = json!(run.caddies().map(|(card, lock)| {
            json!({ "id": card.id, "requires_stamp": lock })
        }).collect::<Vec<_>>());
    }
    if let Some(event) = run.meadow_event() {
        summary["meadow"] = json!({
            "event": event,
            "unavailable": (0..event.choices.len()).map(|i| {
                run.event_card(i).and_then(|card| card.unavailable)
            }).collect::<Vec<_>>()
        });
    }
    summary["offers"] = json!(run.offers().map(|u| &u.id).collect::<Vec<_>>());
    summary["route_options"] = json!(run.routes().collect::<Vec<_>>());
    if screen == Some(Screen::Clubhouse) {
        summary["stock"] = json!(std::array::from_fn::<_, 3, _>(|slot| run.shop_card(slot)
            .map(|card| json!({ "id": card.upgrade.id, "price": card.price, "unavailable": card.unavailable }))));
    }
    if args.get("png").is_some() || args.get("dump-state").is_some() || args.get("script").is_some() {
        let content = if args.get("dump-state").is_some() || args.get("script").is_some() {
            let clubs = load_clubs(args)?;
            Content {
                holes: super::play::load_holes(args)?,
                run: Some(load_content(args, &clubs)?),
                clubs,
            }
        } else {
            Content { holes: Vec::new(), clubs: run.world().clubs.clone(), run: None }
        };
        let goal_screen = if goal_toast {
            match run.phase() {
                RunPhase::Offer => Some(Screen::Offer),
                RunPhase::Complete | RunPhase::AcornsSpent => Some(Screen::End),
                _ => None,
            }
        } else {
            None
        };
        let mut book = run.replay().starting_stamps;
        book.earned.extend(run.new_stamps());
        if let Some(rung) = run.finished_rung() {
            book.record_rung_finish(rung);
        }
        let mut app = App::with_play(content, Play::Run(Box::new(run)));
        configure(&mut app, args)?;
        if let Some(date) = date(args)? {
            app.stage_daily_run(date);
        }
        if goal_toast {
            app.stage_toast(golf_view::run::GOAL_TOAST);
        }
        match screen.or(goal_screen) {
            Some(screen) => app.show_run(screen),
            None => {
                stage_preview(&mut app, args)?;
                if !staged.is_empty() {
                    app.stage_pouch(Some(staged));
                }
                app.stage_pouch_focus(args.get("pouch-focus").and_then(|i| i.parse().ok()));
            }
        }
        if args.get("script").is_some() {
            app.merge_stamp_book(book);
            return super::play::scripted(args, app);
        }
        if let Some(path) = args.get("png") {
            write_frame_png(args, Path::new(path), &mut app)?;
        }
        super::state::dump(&app, args)?;
    }
    summary["screen"] = json!(name);
    print_json(&summary);
    Ok(())
}
