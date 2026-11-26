//! Seeded run progression. Round owns scoring and World owns shot physics.

use serde::{Deserialize, Serialize};

use crate::content::{ClubTuning, Reward, RunContent, STARTER_CLUBS, Upgrade};
use crate::r#gen::{self, Params};
use crate::rng::Rng;
use crate::{
    Club, Diagnostic, Event, Hole, HoleScore, Phase, ReliefChoice, Round, RoundInput, RoundTotal, Swing, World,
};

pub const HOLES: usize = 9;
pub const START_ACORNS: u32 = 10;
pub const MAX_ACORNS: u32 = 13;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum RunInput {
    Swing(Swing),
    DeclareUnplayable,
    Relief(ReliefChoice),
    Choose { index: usize },
    Advance,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RunReplay {
    pub version: u32,
    pub seed: u64,
    pub inputs: Vec<RunInput>,
}

impl RunReplay {
    pub const LEGACY_VERSION: u32 = 2;
    pub const VERSION: u32 = 3;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RunPhase {
    Playing,
    Offer,
    Ready,
    Complete,
    AcornsSpent,
}

pub struct Run {
    seed: u64,
    hole_seeds: Vec<u64>,
    offer_rng: Rng,
    round: Round,
    input: Vec<RunInput>,
    relief_taken: Vec<(usize, crate::ReliefTaken)>,
    content: RunContent,
    starters: Vec<Club>,
    acquired: Vec<usize>,
    offers: Vec<usize>,
    acorns: u32,
    phase: RunPhase,
}

impl Run {
    pub fn new(seed: u64, clubs: &[Club], content: RunContent) -> Result<Self, Vec<Diagnostic>> {
        let mut rng = Rng::new(seed);
        let mut hole_seeds = Vec::with_capacity(HOLES);
        let mut holes = Vec::with_capacity(HOLES);
        for index in 0..HOLES {
            let hole_seed = rng.next_u64();
            hole_seeds.push(hole_seed);
            let par = [3, 3, 4, 3, 4, 4, 5, 4, 5][index];
            let difficulty = 0.1 + 0.7 * index as f32 / (HOLES - 1) as f32;
            holes.push(r#gen::generate(
                hole_seed,
                Params {
                    par,
                    difficulty,
                    size: None,
                },
            )?);
        }
        if !STARTER_CLUBS.iter().all(|id| clubs.iter().any(|club| club.id == *id)) {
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
        .expect("run generates nine holes");
        Ok(Self {
            seed,
            hole_seeds,
            offer_rng: rng,
            round,
            content,
            starters,
            input: Vec::new(),
            relief_taken: Vec::new(),
            acquired: Vec::new(),
            offers: Vec::new(),
            acorns: START_ACORNS,
            phase: RunPhase::Playing,
        })
    }

    pub fn with_legacy_penalties(mut self, legacy: bool) -> Self {
        self.round = self.round.with_legacy_penalties(legacy);
        self
    }

    pub fn world(&self) -> &World {
        self.round.world()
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

    /// Show the running cost on the current hole before the score is posted.
    pub fn acorns(&self) -> u32 {
        if self.phase == RunPhase::Playing {
            self.acorns
                .saturating_sub(self.world().strokes.saturating_sub(self.world().hole.par))
        } else {
            self.acorns
        }
    }

    pub fn offers(&self) -> impl ExactSizeIterator<Item = &Upgrade> {
        self.offers.iter().map(|&i| &self.content.upgrades[i])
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

    pub fn replay(&self) -> RunReplay {
        RunReplay {
            version: if self.world().legacy_penalties { RunReplay::LEGACY_VERSION } else { RunReplay::VERSION },
            seed: self.seed,
            inputs: self.input.clone(),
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
            Some(RunInput::Choose { index }) => {
                if self.phase != RunPhase::Offer || *index >= self.offers.len() {
                    return rejected("choose one of the three current offers");
                }
                self.acquired.push(self.offers[*index]);
                self.offers.clear();
                self.phase = RunPhase::Ready;
                self.input.push(RunInput::Choose { index: *index });
                return Vec::new();
            }
            Some(RunInput::Advance) => {
                if self.phase != RunPhase::Ready {
                    return rejected("choose an upgrade before advancing");
                }
                let seed = self.hole_seeds[self.index() + 1];
                let (clubs, tuning, relics) = self.loadout();
                let events = self.round.advance_with(|hole: Hole| {
                    World::new(hole, clubs, seed).with_upgrades(tuning, relics)
                });
                self.phase = RunPhase::Playing;
                self.input.push(RunInput::Advance);
                return events;
            }
            Some(_) if self.phase != RunPhase::Playing => return rejected("no hole is in play"),
            Some(RunInput::Swing(swing)) => Some(RoundInput::Swing(swing.clone())),
            Some(RunInput::DeclareUnplayable) => Some(RoundInput::DeclareUnplayable),
            Some(RunInput::Relief(choice)) => Some(RoundInput::Relief(*choice)),
            None if self.phase != RunPhase::Playing => return Vec::new(),
            None => None,
        };
        let accepted = self.round.inputs().len();
        let events = self.round.step(round_input);
        if let Some(input) = input
            && self.round.inputs().len() > accepted
        {
            self.input.push(input);
        }
        let hole = self.index() + 1;
        self.relief_taken.extend(events.iter().filter_map(|event| match event {
            Event::Relief(taken) => Some((hole, *taken)),
            _ => None,
        }));
        let world = self.world();
        if world.phase == Phase::Holed {
            self.acorns = score_acorns(self.acorns, world.strokes, world.hole.par);
            self.phase = if self.round.is_complete() {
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

    fn loadout(
        &self,
    ) -> (
        Vec<Club>,
        Vec<(String, ClubTuning)>,
        Vec<crate::content::Relic>,
    ) {
        let mut clubs = self.starters.clone();
        let mut tuning = Vec::new();
        let mut relics = Vec::new();
        for upgrade in self.acquired() {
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
            }
        }
        (clubs, tuning, relics)
    }

    fn deal(&mut self) {
        let mut pool: Vec<_> = (0..self.content.upgrades.len())
            .filter(|i| !self.acquired.contains(i))
            .collect();
        for _ in 0..3 {
            let slot = (self.offer_rng.next_u64() % pool.len() as u64) as usize;
            self.offers.push(pool.swap_remove(slot));
        }
    }
}

fn score_acorns(acorns: u32, strokes: u32, par: u32) -> u32 {
    if strokes < par {
        (acorns + 1).min(MAX_ACORNS)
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
        let mut run = Run::new(seed, &clubs, data).unwrap();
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
            let winning = (1..=20).map(|p| putt(p as f32 / 20.0)).find(|input| {
                matches!(input, RunInput::Swing(s) if original.world().simulate(s).end.phase == Phase::Holed)
            }).unwrap();
            original.apply(winning).unwrap();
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
                    original.starters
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
        played.apply(RunInput::Relief(ReliefChoice::DropBeside)).unwrap();
        let saved: RunReplay = serde_json::from_str(
            &serde_json::to_string(&played.replay()).unwrap(),
        ).unwrap();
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
        assert!(original.world().clubs.iter().map(|club| &club.id)
            .eq(clubs.iter().map(|club| &club.id)));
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
        assert_eq!(score_acorns(8, 4, 4), 8);
        assert_eq!(score_acorns(8, 6, 4), 6);
        assert_eq!(score_acorns(6, 3, 4), 7);
        assert_eq!(score_acorns(8, 1, 4), 9);
        assert_eq!(score_acorns(MAX_ACORNS, 2, 4), MAX_ACORNS);
        assert_eq!(score_acorns(1, 6, 4), 0);
    }
}
