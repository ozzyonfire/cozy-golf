//! Optional objectives evaluated from accepted shots and their outcomes.

use serde::{Deserialize, Serialize};

use crate::content::Relic;
use crate::math::V3;
use crate::{Event, Hole, ReliefReason, Surface};

use super::{Rng, Trail, TrailNodeKind};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Goal {
    pub id: String,
    pub rule: GoalRule,
    pub reward: GoalReward,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum GoalRule {
    TeeTarget,
    TwoPutts,
    OnePutt,
    CleanPar,
    TeeCarry { short_yards: u32, long_yards: u32 },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GoalReward {
    Acorn,
    ClubhouseDiscount,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GoalResult {
    pub hole: usize,
    pub id: String,
    pub met: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
struct Counts {
    shots: u32,
    putts: u32,
    penalized: bool,
    tee_met: bool,
    landed: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Progress {
    current: Counts,
    before_shot: Counts,
    met: bool,
}

impl GoalRule {
    pub fn target_yards(self, par: u32) -> Option<u32> {
        match self {
            Self::TeeCarry {
                short_yards,
                long_yards,
            } => Some(if par == 3 { short_yards } else { long_yards }),
            _ => None,
        }
    }
}

impl Progress {
    pub(super) fn met(self) -> bool {
        self.met
    }

    pub(super) fn undo(&mut self) {
        self.current = self.before_shot;
        self.met = self.current.tee_met;
    }

    /// Return whether the goal was newly met on this tick. Whole-hole
    /// objectives wait for the cup, while tee objectives can tick immediately.
    pub(super) fn observe(
        &mut self,
        rule: GoalRule,
        hole: &Hole,
        events: &[Event],
        putter: bool,
    ) -> bool {
        let was_met = self.met;
        for event in events {
            match event {
                Event::Swing { .. } => {
                    self.before_shot = self.current;
                    self.current.shots += 1;
                    self.current.putts += u32::from(putter);
                }
                Event::Bounce { at, .. }
                | Event::Relic {
                    rule: Relic::WaterSkip,
                    at,
                } => {
                    self.record_landing(rule, hole, *at);
                }
                Event::Rest { surface, .. } if self.current.shots == 1 => {
                    self.finish_tee(rule, hole, *surface);
                }
                Event::Penalty { .. } => {
                    self.current.penalized = true;
                    if self.current.shots == 1 {
                        self.current.tee_met = false;
                    }
                }
                Event::Relief(taken) if taken.reason == ReliefReason::Unplayable => {
                    self.current.penalized = true;
                }
                Event::Relic {
                    rule: Relic::Mulligan,
                    ..
                } => self.undo(),
                Event::Holed { strokes, par } => {
                    if self.current.shots == 1 {
                        if self.current.putts == 0 {
                            self.record_landing(rule, hole, hole.cup);
                        }
                        self.finish_tee(rule, hole, Surface::Green);
                    }
                    self.met |= match rule {
                        GoalRule::TwoPutts => self.current.putts <= 2,
                        GoalRule::OnePutt => self.current.putts <= 1,
                        GoalRule::CleanPar => strokes <= par && !self.current.penalized,
                        _ => false,
                    };
                }
                _ => {}
            }
        }
        !was_met && self.met
    }

    fn record_landing(&mut self, rule: GoalRule, hole: &Hole, at: V3) {
        if self.current.shots == 1 && !self.current.landed {
            self.current.landed = true;
            if let Some(yards) = rule.target_yards(hole.par) {
                self.current.tee_met = at.dist_xy(hole.tee) * 10.0 >= yards as f32;
            }
        }
    }

    fn finish_tee(&mut self, rule: GoalRule, hole: &Hole, surface: Surface) {
        if rule == GoalRule::TeeTarget {
            let target = if hole.par == 3 {
                Surface::Green
            } else {
                Surface::Fairway
            };
            self.current.tee_met = surface == target;
        }
        self.met |= self.current.tee_met;
    }
}

/// Deal goals from a separate stream. Every route on a selected hole row
/// carries a goal, even if the player takes a different branch.
pub(super) fn assign(seed: u64, trail: &mut Trail, goals: &[Goal], legacy_putts: bool) {
    if goals.is_empty() {
        return;
    }
    let mut rng = Rng::new(seed ^ 0x474F_414C_5300);
    let last_shop = trail
        .iter()
        .rposition(|row| row[0].kind == TrailNodeKind::Clubhouse);
    for (index, row) in trail.iter_mut().enumerate().skip(1) {
        if row[0].hole().is_none() || rng.next_u64() % 16 >= 7 {
            continue;
        }
        let eligible: Vec<_> = goals
            .iter()
            .filter(|goal| {
                goal.reward == GoalReward::Acorn || last_shop.is_some_and(|shop| index < shop)
            })
            .collect();
        if eligible.is_empty() {
            continue;
        }
        for node in row {
            let route = match &mut node.kind {
                TrailNodeKind::Hole(route) | TrailNodeKind::Grove { route, .. } => route,
                _ => unreachable!("selected a hole row"),
            };
            let mut goal = eligible[(rng.next_u64() % eligible.len() as u64) as usize].clone();
            // Preserve v17's goal and reward at the same slot in the seeded deal.
            if legacy_putts && goal.rule == GoalRule::OnePutt && goal.id == "one_putt" {
                goal.id = "two_putts".into();
                goal.rule = GoalRule::TwoPutts;
            }
            route.goal = Some(goal);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ReliefChoice, ReliefTaken};

    fn hole(par: u32) -> Hole {
        let data = serde_json::json!({
            "name": "Short", "par": par, "tee": [1, 1], "cup": [3, 1],
            "surface": ["#####", "#TFG#", "#####"],
            "height": ["00000", "00000", "00000"]
        });
        Hole::parse("short.json", &data.to_string()).unwrap()
    }

    fn swing() -> Event {
        Event::Swing {
            club: "test".into(),
            speed: 1.0,
        }
    }

    #[test]
    fn tee_target_uses_the_final_lie_and_only_the_tee_shot() {
        for (par, target, miss) in [
            (3, Surface::Green, Surface::Fringe),
            (4, Surface::Fairway, Surface::SecondCut),
        ] {
            let hole = hole(par);
            let rest = |surface| Event::Rest {
                surface,
                at: hole.cup,
            };
            let bounce = Event::Bounce {
                surface: target,
                at: hole.cup,
            };
            let mut progress = Progress::default();
            assert!(!progress.observe(
                GoalRule::TeeTarget,
                &hole,
                &[swing(), bounce, rest(miss)],
                false
            ));
            assert!(!progress.observe(GoalRule::TeeTarget, &hole, &[swing(), rest(target)], false));
            let mut progress = Progress::default();
            assert!(progress.observe(GoalRule::TeeTarget, &hole, &[swing(), rest(target)], false));
            assert!(!progress.observe(GoalRule::TeeTarget, &hole, &[swing(), rest(target)], false));
            progress.undo();
            assert!(progress.met());
            // The last accepted shot after a fresh tee shot may itself be undone.
            let mut tee = Progress::default();
            assert!(tee.observe(GoalRule::TeeTarget, &hole, &[swing(), rest(target)], false));
            tee.undo();
            assert!(!tee.met());
            assert!(tee.observe(GoalRule::TeeTarget, &hole, &[swing(), rest(target)], false));
        }
    }

    #[test]
    fn putting_goals_wait_for_the_cup_and_apply_their_own_limit() {
        let hole = hole(4);
        for (rule, limit) in [(GoalRule::TwoPutts, 2), (GoalRule::OnePutt, 1)] {
            for putts in 0..=3 {
                let mut progress = Progress::default();
                assert!(!progress.observe(rule, &hole, &[swing()], false));
                for _ in 0..putts {
                    assert!(!progress.observe(rule, &hole, &[swing()], true));
                }
                let holed = Event::Holed {
                    strokes: 1 + putts,
                    par: 4,
                };
                assert_eq!(
                    progress.observe(rule, &hole, &[holed.clone()], false),
                    putts <= limit
                );
                assert!(!progress.observe(rule, &hole, &[holed], false));
            }
        }
    }

    #[test]
    fn clean_par_requires_both_the_score_and_no_charged_penalty() {
        let hole = hole(4);
        let rule = GoalRule::CleanPar;
        let holed = Event::Holed { strokes: 4, par: 4 };
        let penalty = Event::Penalty {
            surface: Surface::Water,
            at: hole.cup,
            strokes: 2,
        };
        let unplayable = Event::Relief(ReliefTaken {
            reason: ReliefReason::Unplayable,
            at: hole.cup,
            choice: ReliefChoice::Replay,
            strokes: 2,
        });
        for event in [penalty.clone(), unplayable] {
            let mut progress = Progress::default();
            assert!(!progress.observe(rule, &hole, &[swing(), event, holed.clone()], false));
        }
        let mut progress = Progress::default();
        assert!(!progress.observe(rule, &hole, &[swing(), penalty], false));
        progress.undo();
        assert!(!progress.observe(
            rule,
            &hole,
            &[
                swing(),
                Event::Relic {
                    rule: Relic::Mulligan,
                    at: hole.cup
                }
            ],
            false
        ));
        assert!(progress.observe(rule, &hole, &[swing(), holed], false));
        let mut bogey = Progress::default();
        assert!(!bogey.observe(rule, &hole, &[Event::Holed { strokes: 5, par: 4 }], false));
    }

    #[test]
    fn tee_carry_uses_the_first_touchdown_and_requires_a_playable_finish() {
        let hole = hole(4);
        let rule = GoalRule::TeeCarry {
            short_yards: 10,
            long_yards: 20,
        };
        let at = |yards: f32| hole.tee + V3::new(yards / 10.0, 0.0, 0.0);
        let bounce = |yards| Event::Bounce {
            surface: Surface::Fairway,
            at: at(yards),
        };
        let rest = || Event::Rest {
            surface: Surface::Fairway,
            at: at(30.0),
        };
        let mut short = Progress::default();
        assert!(!short.observe(
            rule,
            &hole,
            &[swing(), bounce(19.0), bounce(21.0), rest()],
            false
        ));
        let mut long = Progress::default();
        assert!(!long.observe(rule, &hole, &[swing(), bounce(21.0)], false));
        assert!(long.observe(rule, &hole, &[rest()], false));
        let mut water = Progress::default();
        let penalty = Event::Penalty {
            surface: Surface::Water,
            at: at(21.0),
            strokes: 2,
        };
        assert!(!water.observe(rule, &hole, &[swing(), bounce(21.0), penalty], false));
    }
}
