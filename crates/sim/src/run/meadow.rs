use crate::content::{MeadowChoice, MeadowEffect, MeadowEvent};

use super::{
    Diagnostic, HOLES, Modifier, Reward, Rng, Run, RunPhase, Trail, TrailNodeKind,
    generate_route_hole, insert_stop,
};

pub struct EventCard<'a> {
    pub choice: &'a MeadowChoice,
    pub unavailable: Option<&'static str>,
}

impl Run {
    pub fn meadow_event(&self) -> Option<&MeadowEvent> {
        if self.phase != RunPhase::Meadow {
            return None;
        }
        let TrailNodeKind::Meadow { event } = &self.trail.as_ref()?[self.trail_row()][0].kind
        else {
            return None;
        };
        self.content.events.iter().find(|card| card.id == *event)
    }

    pub fn event_card(&self, index: usize) -> Option<EventCard<'_>> {
        let choice = self.meadow_event()?.choices.get(index)?;
        let unavailable = match choice.effect {
            MeadowEffect::TradeItemForRelic if self.pouch.is_empty() => Some("POUCH EMPTY"),
            MeadowEffect::TradeItemForRelic if self.meadow_relic().is_none() => {
                Some("NO RELICS TO TRADE")
            }
            MeadowEffect::Picnic | MeadowEffect::SkipNextRest if self.acorns == self.acorn_cap() => {
                Some("ACORNS FULL")
            }
            MeadowEffect::SkipNextRest if self.skip_rest || !self.has_future_clubhouse() => {
                Some("NO REST TO TRADE")
            }
            _ => None,
        };
        Some(EventCard {
            choice,
            unavailable,
        })
    }

    fn has_future_clubhouse(&self) -> bool {
        self.trail.as_ref().is_some_and(|trail| {
            trail[self.trail_row() + 1..]
                .iter()
                .any(|row| row[0].kind == TrailNodeKind::Clubhouse)
        })
    }

    fn meadow_relic(&self) -> Option<usize> {
        if self.upgrade_pool().count() <= HOLES - self.index() {
            return None;
        }
        let relics: Vec<_> = self
            .upgrade_pool()
            .filter(|&i| matches!(self.content.upgrades[i].reward, Reward::Relic { .. }))
            .collect();
        let mut rng = effect_rng(self.seed, self.trail_row());
        (!relics.is_empty()).then(|| relics[(rng.next_u64() % relics.len() as u64) as usize])
    }

    pub(super) fn resolve_meadow(&mut self, effect: MeadowEffect) -> Result<(), String> {
        match effect {
            MeadowEffect::TradeItemForRelic => {
                let relic = self.meadow_relic().expect("checked meadow choice");
                self.pouch.remove(0);
                self.grant(relic);
            }
            MeadowEffect::SkipNextRest | MeadowEffect::Picnic => {
                self.acorns = (self.acorns + 2).min(self.acorn_cap());
                self.skip_rest |= effect == MeadowEffect::SkipNextRest;
            }
            MeadowEffect::SoggyNextHole | MeadowEffect::RerollModifiers => {
                let row = self.trail_row();
                let index = self.index() + 1;
                modify_next_row(self.trail.as_mut().unwrap(), self.seed, row, index, effect, self.rules.route_bonus_cap)
                    .map_err(|errors| {
                        errors
                            .iter()
                            .map(ToString::to_string)
                            .collect::<Vec<_>>()
                            .join("\n")
                    })?;
            }
            MeadowEffect::WalkOn => {}
        }
        Ok(())
    }
}

pub(super) fn insert_meadows(seed: u64, trail: &mut Trail, events: &[MeadowEvent]) {
    if events.is_empty() {
        return;
    }
    let mut rng = Rng::new(seed ^ 0x4D45_4144_4F57);
    let count = 1 + (rng.next_u64() % 2) as usize;
    let mut hole = 0;
    let mut gaps = Vec::new();
    for (row, nodes) in trail.iter().enumerate() {
        if nodes[0].hole().is_some() {
            if (2..HOLES - 1).contains(&hole) && trail[row - 1][0].hole().is_some() {
                gaps.push(row);
            }
            hole += 1;
        }
    }
    let mut event_pool: Vec<_> = events.iter().collect();
    let mut stops = Vec::new();
    for _ in 0..count {
        let gap = (rng.next_u64() % gaps.len() as u64) as usize;
        let event_index = (rng.next_u64() % event_pool.len() as u64) as usize;
        let event = if event_pool.len() == 1 {
            event_pool[0]
        } else {
            event_pool.swap_remove(event_index)
        };
        stops.push((gaps.swap_remove(gap), event.id.clone()));
    }
    stops.sort_unstable_by_key(|(row, _)| std::cmp::Reverse(*row));
    for (row, event) in stops {
        insert_stop(trail, row, TrailNodeKind::Meadow { event });
    }
}

fn effect_rng(seed: u64, row: usize) -> Rng {
    Rng::new(seed ^ 0x5649_474E_4554_5445 ^ row as u64)
}

pub(super) fn modify_next_row(
    trail: &mut Trail,
    seed: u64,
    row: usize,
    hole_index: usize,
    effect: MeadowEffect,
    bonus_cap: u32,
) -> Result<(), Vec<Diagnostic>> {
    if !matches!(
        effect,
        MeadowEffect::SoggyNextHole | MeadowEffect::RerollModifiers
    ) {
        return Ok(());
    }
    let mut rng = effect_rng(seed, row);
    let mut names = Vec::new();
    let mut modifiers = Vec::new();
    let mut next = trail[row + 1].clone();
    for node in &mut next {
        let TrailNodeKind::Hole(route) = &mut node.kind else {
            unreachable!("a meadow leads to a regular hole row");
        };
        let modifier = if effect == MeadowEffect::SoggyNextHole {
            Modifier::Soggy
        } else {
            let alternatives: Vec<_> = Modifier::MILD
                .into_iter()
                .chain(Modifier::HARD)
                .filter(|modifier| *modifier != route.modifier && !modifiers.contains(modifier))
                .collect();
            alternatives[(rng.next_u64() % alternatives.len() as u64) as usize]
        };
        let hole = generate_route_hole(route.seed, hole_index, modifier)?;
        let duplicates = names.iter().filter(|name| **name == hole.name).count();
        route.name = if duplicates == 0 {
            hole.name.clone()
        } else {
            format!("{} {}", hole.name, duplicates + 1)
        };
        names.push(hole.name);
        modifiers.push(modifier);
        route.yards = (hole.tee.dist_xy(hole.cup) * 10.0).round() as i32;
        route.modifier = modifier;
        route.bonus_acorns = if effect == MeadowEffect::SoggyNextHole {
            2
        } else {
            modifier.bonus().min(bonus_cap)
        };
    }
    trail[row + 1] = next;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Club;
    use crate::content::{RunContent, parse_run_content};
    use crate::run::{RunInput, RunReplay, TrailNode, score_acorns};

    fn content() -> (Vec<Club>, RunContent) {
        let clubs =
            crate::parse_clubs("clubs.json", include_str!("../../../../content/clubs.json"))
                .unwrap();
        let content = parse_run_content(
            "run.json",
            include_str!("../../../../content/run.json"),
            &clubs,
        )
        .unwrap();
        (clubs, content)
    }

    /// Stage the preceding route menu so these tests can exercise the stop
    /// inputs independently of the swings needed to reach it.
    fn encounter(id: &str) -> Run {
        let (clubs, mut content) = content();
        assert!(content.retain_event(id));
        let mut run = Run::new(1, &clubs, content).unwrap();
        let row = run
            .trail()
            .unwrap()
            .iter()
            .position(|row| matches!(row[0].kind, TrailNodeKind::Meadow { .. }))
            .unwrap();
        run.trail_path.resize(row, 0);
        run.phase = RunPhase::Route;
        assert!(run.apply(RunInput::ChooseEvent { choice: 0 }).is_err());
        run.apply(RunInput::ChooseNode { node: 0 }).unwrap();
        assert_eq!(run.phase(), RunPhase::Meadow);
        assert_eq!(run.meadow_event().unwrap().id, id);
        assert!(run.apply(RunInput::ChooseEvent { choice: 2 }).is_err());
        run
    }

    fn accept(run: &mut Run) {
        let input = RunInput::ChooseEvent { choice: 0 };
        run.apply(input.clone()).unwrap();
        assert_eq!(run.phase(), RunPhase::Route);
        assert_eq!(run.replay().inputs.last(), Some(&input));
        assert!(run.apply(input).is_err());
    }

    #[test]
    fn meadow_rows_preserve_holes_and_clubhouse_gaps() {
        let (clubs, content) = content();
        let mut counts = [false; 3];
        for seed in 1..=24 {
            let earlier =
                Run::with_version(seed, &clubs, content.clone(), RunReplay::CADDIE_VERSION)
                    .unwrap();
            let make = || Run::with_version(seed, &clubs, content.clone(), RunReplay::MEADOW_VERSION).unwrap();
            let run = make();
            let trail = run.trail().unwrap();
            let mut hole = 0;
            let mut seen = Vec::new();
            let mut without_meadows = Vec::new();
            for (row, nodes) in trail.iter().enumerate() {
                if let TrailNodeKind::Meadow { event } = &nodes[0].kind {
                    assert!((2..HOLES - 1).contains(&hole));
                    assert_eq!(nodes.len(), 1);
                    assert!(trail[row - 1].iter().all(|node| node.next == [0]));
                    assert!(trail[row - 1][0].hole().is_some());
                    assert!(trail[row + 1][0].hole().is_some());
                    assert!(nodes[0].next.iter().copied().eq(0..trail[row + 1].len()));
                    assert!(!seen.contains(&event));
                    seen.push(event);
                } else {
                    hole += usize::from(nodes[0].hole().is_some());
                    without_meadows.push(nodes.iter().map(|node| &node.kind).collect::<Vec<_>>());
                }
            }
            assert_eq!(hole, HOLES);
            assert!((1..=2).contains(&seen.len()));
            counts[seen.len()] = true;
            assert!(matches!(
                trail.last().unwrap()[0].kind,
                TrailNodeKind::Grove { .. }
            ));
            assert!(
                without_meadows.into_iter().eq(earlier
                    .trail()
                    .unwrap()
                    .iter()
                    .map(|row| row.iter().map(|node| &node.kind).collect::<Vec<_>>()))
            );
            assert_eq!(
                make().trail(),
                Some(trail)
            );
        }
        assert!(counts[1] && counts[2]);
    }

    #[test]
    fn fox_trades_the_first_item_for_a_seeded_unlocked_relic() {
        let mut run = encounter("meadow_fox");
        let mut repeated = encounter("meadow_fox");
        assert!(run.apply(RunInput::ChooseEvent { choice: 0 }).is_err());
        for run in [&mut run, &mut repeated] {
            let items: Vec<_> = run
                .content
                .upgrades
                .iter()
                .enumerate()
                .filter_map(|(index, card)| {
                    matches!(card.reward, Reward::Item { .. }).then_some(index)
                })
                .take(2)
                .collect();
            run.pouch = items.clone();
            accept(run);
            assert_eq!(run.pouch, items[1..]);
            let (card, _) = run.relics().next().unwrap();
            assert!(card.requires_stamp.is_none());
        }
        assert_eq!(run.acquired, repeated.acquired);
    }

    #[test]
    fn picnic_restores_two_acorns_within_the_cap_and_walk_on_does_nothing() {
        let mut run = encounter("meadow_picnic");
        run.acorns = 6;
        accept(&mut run);
        assert_eq!(run.acorns(), 8);

        let mut capped = encounter("meadow_picnic");
        capped.acorns = capped.acorn_cap() - 1;
        accept(&mut capped);
        assert_eq!(capped.acorns(), capped.acorn_cap());

        let mut walking = encounter("meadow_picnic");
        let before = walking.position();
        let trail = walking.trail.clone();
        walking.apply(RunInput::ChooseEvent { choice: 1 }).unwrap();
        assert_eq!(walking.acorns(), before.acorns);
        assert_eq!(walking.trail, trail);
        assert_eq!(walking.phase(), RunPhase::Route);
    }

    #[test]
    fn lost_golfer_blocks_only_the_next_clubhouse_rest() {
        let mut run = encounter("meadow_golfer");
        run.acorns = 6;
        assert!(run.has_future_clubhouse());
        accept(&mut run);
        assert_eq!(run.acorns(), 8);

        run.open_clubhouse();
        run.phase = RunPhase::Clubhouse;
        assert!(run.clubhouse_rest_blocked());
        assert!(run.apply(RunInput::Rest).is_err());
        run.apply(RunInput::Leave).unwrap();

        run.open_clubhouse();
        run.phase = RunPhase::Clubhouse;
        run.apply(RunInput::Rest).unwrap();
        assert_eq!(run.acorns(), 10);
    }

    #[test]
    fn rain_and_groundskeeper_change_only_the_next_hole_row() {
        for id in ["meadow_rain", "meadow_keeper"] {
            let mut run = encounter(id);
            let next = run.trail_row() + 1;
            let before = run.trail().unwrap().to_vec();
            accept(&mut run);
            let after = run.trail().unwrap();
            assert_eq!(before[..next], after[..next]);
            assert_eq!(before[next + 1..], after[next + 1..]);
            let mut modifiers = Vec::new();
            for (old, changed) in before[next].iter().zip(&after[next]) {
                assert_eq!(old.next, changed.next);
                let old = old.hole().unwrap();
                let changed = changed.hole().unwrap();
                assert_eq!(old.seed, changed.seed);
                if id == "meadow_rain" {
                    assert_eq!(changed.modifier, Modifier::Soggy);
                    assert_eq!(
                        score_acorns(5, changed.par, changed.par, changed.bonus_acorns, false, run.acorn_cap()),
                        7
                    );
                    assert_eq!(
                        score_acorns(5, changed.par + 1, changed.par, changed.bonus_acorns, false, run.acorn_cap()),
                        4
                    );
                } else {
                    assert_ne!(old.modifier, changed.modifier);
                    assert!(!modifiers.contains(&changed.modifier));
                    assert_eq!(changed.bonus_acorns, changed.modifier.bonus());
                }
                modifiers.push(changed.modifier);
            }
            assert!(after[next].iter().all(|node| matches!(
                node,
                TrailNode {
                    kind: TrailNodeKind::Hole(_),
                    ..
                }
            )));
        }
    }
}
