//! Round progression wraps the single-hole physics. Menus and presentation
//! timing live in the host. Swings and advances are the replayable decisions.

use serde::{Deserialize, Serialize};

use crate::{Club, Event, Hole, Phase, ReliefChoice, Swing, World};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum RoundInput {
    Swing(Swing),
    DeclareUnplayable,
    Relief(ReliefChoice),
    Advance,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RoundReplay {
    pub version: u32,
    pub holes: Vec<String>,
    pub seed: u64,
    pub inputs: Vec<RoundInput>,
}

impl RoundReplay {
    pub const LEGACY_VERSION: u32 = 1;
    pub const VERSION: u32 = 2;
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct HoleScore {
    pub name: String,
    pub par: u32,
    /// Set only when the ball is holed, including any penalty strokes.
    pub strokes: Option<u32>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
pub struct RoundTotal {
    pub strokes: u64,
    pub par: u64,
}

impl RoundTotal {
    /// Running totals use only holes with a finished score.
    pub fn from_scores(scores: &[HoleScore]) -> Self {
        scores
            .iter()
            .filter_map(|s| s.strokes.map(|n| (n, s.par)))
            .fold(Self::default(), |sum, (strokes, par)| Self {
                strokes: sum.strokes + u64::from(strokes),
                par: sum.par + u64::from(par),
            })
    }

    pub fn vs_par(self) -> i64 {
        self.strokes as i64 - self.par as i64
    }
}

pub struct Round {
    holes: Vec<Hole>,
    scores: Vec<HoleScore>,
    index: usize,
    world: World,
    inputs: Vec<RoundInput>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RoundPosition {
    pub index: usize,
    scores: Vec<HoleScore>,
    inputs: Vec<RoundInput>,
}

impl Round {
    pub fn position(&self) -> RoundPosition {
        RoundPosition { index: self.index, scores: self.scores.clone(), inputs: self.inputs.clone() }
    }

    pub fn restore_position(&mut self, position: RoundPosition, world: World) -> Result<(), &'static str> {
        if position.index >= self.holes.len() || position.scores.len() != self.holes.len() {
            return Err("round position does not match the course");
        }
        self.holes[position.index] = world.hole.clone();
        self.index = position.index;
        self.scores = position.scores;
        self.inputs = position.inputs;
        self.world = world;
        Ok(())
    }

    pub fn new(holes: Vec<Hole>, clubs: Vec<Club>, seed: u64) -> Result<Self, &'static str> {
        Self::new_with(holes, |hole| World::new(hole, clubs, seed))
    }

    pub(crate) fn new_with(
        holes: Vec<Hole>,
        world: impl FnOnce(Hole) -> World,
    ) -> Result<Self, &'static str> {
        let first = holes.first().ok_or("round needs at least one hole")?;
        let scores = holes
            .iter()
            .map(|h| HoleScore {
                name: h.name.clone(),
                par: h.par,
                strokes: None,
            })
            .collect();
        let world = world(first.clone());
        Ok(Self {
            holes,
            scores,
            index: 0,
            world,
            inputs: Vec::new(),
        })
    }

    pub fn with_legacy_penalties(mut self, legacy: bool) -> Self {
        self.world = self.world.with_legacy_penalties(legacy);
        self
    }

    pub fn world(&self) -> &World {
        &self.world
    }

    pub(crate) fn world_mut(&mut self) -> &mut World {
        &mut self.world
    }

    pub(crate) fn hole_at(&self, index: usize) -> &Hole {
        &self.holes[index]
    }

    /// Override the current hole's generated or authored wind.
    pub fn set_wind(&mut self, wind: crate::math::V3) {
        self.world.wind = wind;
    }

    pub(crate) fn use_item(&mut self, effect: crate::content::ItemEffect) -> Result<(), &'static str> {
        self.world.use_item(effect)
    }

    pub fn index(&self) -> usize {
        self.index
    }

    pub fn scores(&self) -> &[HoleScore] {
        &self.scores
    }

    pub fn inputs(&self) -> &[RoundInput] {
        &self.inputs
    }

    pub fn total(&self) -> RoundTotal {
        RoundTotal::from_scores(&self.scores)
    }

    pub fn is_last_hole(&self) -> bool {
        self.index + 1 == self.holes.len()
    }

    pub fn is_complete(&self) -> bool {
        self.is_last_hole() && self.world.phase == Phase::Holed
    }

    pub(crate) fn replace_next_hole(&mut self, hole: Hole) {
        let next = self.index + 1;
        self.scores[next].name.clone_from(&hole.name);
        self.scores[next].par = hole.par;
        self.holes[next] = hole;
    }

    pub(crate) fn advance_with(&mut self, world: impl FnOnce(Hole) -> World) -> Vec<Event> {
        if self.world.phase != Phase::Holed || self.is_last_hole() {
            return vec![Event::Rejected {
                reason: "no next hole available".into(),
            }];
        }
        self.index += 1;
        self.world = world(self.holes[self.index].clone())
            .with_legacy_penalties(self.world.legacy_penalties);
        self.inputs.push(RoundInput::Advance);
        Vec::new()
    }

    /// A swing or an empty input runs a physics tick. Advance starts the next
    /// hole at tick zero and is only valid once the current hole is scored.
    pub fn step(&mut self, input: Option<RoundInput>) -> Vec<Event> {
        let swing = match input {
            Some(RoundInput::Advance) => {
                let clubs = self.world.clubs.clone();
                let seed = self.world.seed;
                return self.advance_with(|hole| World::new(hole, clubs, seed));
            }
            Some(input @ (RoundInput::DeclareUnplayable | RoundInput::Relief(_))) => {
                let events = match input {
                    RoundInput::Relief(choice) => self.world.take_relief(choice),
                    _ => self.world.declare_unplayable(),
                };
                if !events.iter().any(|e| matches!(e, Event::Rejected { .. })) {
                    self.inputs.push(input);
                }
                return events;
            }
            Some(RoundInput::Swing(swing)) => {
                if self.world.phase != Phase::Aiming {
                    return vec![Event::Rejected {
                        reason: "ball is not ready for a swing".into(),
                    }];
                }
                Some(swing)
            }
            None => None,
        };
        let events = self.world.step(swing.as_ref());
        for event in &events {
            if let Event::Holed { strokes, .. } = event {
                self.scores[self.index].strokes = Some(*strokes);
            }
        }
        if let Some(swing) = swing
            && events.iter().any(|e| matches!(e, Event::Swing { .. }))
        {
            self.inputs.push(RoundInput::Swing(swing));
        }
        events
    }
}
