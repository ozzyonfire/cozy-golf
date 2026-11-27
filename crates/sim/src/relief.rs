//! Penalty relief lives beside shot physics. Hosts select a rule and, for
//! back-on-the-line, a distance behind the reference point in world tiles.

use crate::{Event, Phase, Surface, V3, World};
use serde::{Deserialize, Serialize};

const WATER_DROP_RADIUS: f32 = 2.0;
const UNPLAYABLE_DROP_RADIUS: f32 = 0.75;
const DROP_STEP: f32 = 0.125;
const LINE_STEP: f32 = 0.05;
const LINE_MARKER_GAP: f32 = 1.25;

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "choice", rename_all = "snake_case", deny_unknown_fields)]
pub enum ReliefChoice {
    DropBeside,
    BackOnLine {
        #[serde(default)]
        distance: f32,
    },
    Replay,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReliefReason {
    Water,
    OutOfBounds,
    Unplayable,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct ReliefOptions {
    pub reason: ReliefReason,
    pub reference: V3,
    pub beside: Option<V3>,
    pub line: Option<V3>,
    pub replay: V3,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct ReliefTaken {
    pub reason: ReliefReason,
    pub choice: ReliefChoice,
    pub at: V3,
    pub strokes: u32,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub(crate) struct Pending {
    pub reason: ReliefReason,
    pub reference: V3,
}

impl World {
    pub fn can_declare_unplayable(&self) -> bool {
        self.phase == Phase::Aiming && !self.legacy_penalties && self.poor_lie(self.ball.pos)
    }

    fn poor_lie(&self, at: V3) -> bool {
        matches!(
            self.hole.surface_at(at.x, at.y),
            Surface::ThickRough | Surface::Sand
        ) || self.hole.trees.under_canopy(at)
    }

    pub fn declare_unplayable(&mut self) -> Vec<Event> {
        if !self.can_declare_unplayable() {
            return rejected("unplayable relief requires a bunker, thick rough or tree canopy");
        }
        self.relief = Some(Pending {
            reason: ReliefReason::Unplayable,
            reference: self.ball.pos,
        });
        self.phase = Phase::Relief;
        Vec::new()
    }

    pub fn relief_reference(&self) -> Option<V3> {
        self.relief.map(|pending| pending.reference)
    }

    pub fn relief_line_end(&self) -> Option<V3> {
        let reference = self.relief_reference()?;
        let (dir, limit) = self.relief_ray(reference)?;
        Some(reference + dir * limit)
    }

    pub fn relief_options(&self, distance: f32) -> Option<ReliefOptions> {
        let pending = self.relief?;
        Some(ReliefOptions {
            reason: pending.reason,
            reference: pending.reference,
            beside: self.lateral_drop(pending),
            line: self.line_drop(pending.reference, distance),
            replay: self.last_rest,
        })
    }

    /// Start marker 2 farther down the line when there is room for a legal drop.
    pub fn default_relief_distance(&self) -> f32 {
        let Some(pending) = self.relief else { return 0.0 };
        let Some((dir, limit)) = self.relief_ray(pending.reference) else { return 0.0 };
        let beside = self.lateral_drop(pending)
            .map_or(0.0, |at| (at - pending.reference).dot(dir).max(0.0));
        let preferred = (beside + LINE_MARKER_GAP).min(limit);
        let steps = ((limit - preferred) / LINE_STEP).ceil() as usize;
        for i in 0..=steps {
            let distance = (preferred + i as f32 * LINE_STEP).min(limit);
            let at = pending.reference + dir * distance;
            if self.playable_drop(at, pending.reference).is_some() {
                return distance;
            }
        }
        self.line_drop(pending.reference, preferred)
            .and_then(|at| self.relief_line_distance(at))
            .unwrap_or(0.0)
    }

    /// Project a cursor position onto the horizontal relief ray.
    pub fn relief_line_distance(&self, at: V3) -> Option<f32> {
        let reference = self.relief?.reference;
        let (dir, limit) = self.relief_ray(reference)?;
        Some((at - reference).dot(dir).clamp(0.0, limit))
    }

    pub fn take_relief(&mut self, choice: ReliefChoice) -> Vec<Event> {
        let Some(pending) = self.relief else {
            return rejected("no relief is pending");
        };
        let at = match choice {
            ReliefChoice::DropBeside => self.lateral_drop(pending),
            ReliefChoice::BackOnLine { distance } => self.line_drop(pending.reference, distance),
            ReliefChoice::Replay => Some(self.last_rest),
        };
        let Some(at) = at else {
            return rejected("no playable drop for this relief choice");
        };
        if pending.reason == ReliefReason::Unplayable {
            self.strokes += 1;
            self.previous_shot = None;
        }
        vec![self.finish_relief(pending.reason, choice, at)]
    }

    pub(crate) fn finish_relief(
        &mut self,
        reason: ReliefReason,
        choice: ReliefChoice,
        at: V3,
    ) -> Event {
        self.relief = None;
        self.ball = crate::world::Ball {
            pos: at,
            vel: V3::ZERO,
            airborne: false,
        };
        self.phase = Phase::Aiming;
        Event::Relief(ReliefTaken {
            reason,
            choice,
            at,
            strokes: self.strokes,
        })
    }

    fn playable_drop(&self, at: V3, reference: V3) -> Option<V3> {
        if at.dist_xy(self.hole.cup) < reference.dist_xy(self.hole.cup)
            || self.hole.surface_at(at.x, at.y).params().hazard
            || self.hole.trees.under_trunk(at)
        {
            return None;
        }
        Some(self.hole.on_ground(at.x, at.y))
    }

    fn lateral_drop(&self, pending: Pending) -> Option<V3> {
        let reference = pending.reference;
        let unplayable = pending.reason == ReliefReason::Unplayable;
        let radius = if unplayable {
            UNPLAYABLE_DROP_RADIUS
        } else {
            WATER_DROP_RADIUS
        };
        let steps = (radius / DROP_STEP) as i32;
        let min_sq = if unplayable { 4 } else { 1 };
        let mut best: Option<((bool, i32), V3)> = None;
        for dy in -steps..=steps {
            for dx in -steps..=steps {
                let offset_sq = dx * dx + dy * dy;
                if !(min_sq..=steps * steps).contains(&offset_sq) {
                    continue;
                }
                if best.is_some_and(|(key, _)| (false, offset_sq) >= key) {
                    continue;
                }
                let at = reference + V3::new(dx as f32 * DROP_STEP, dy as f32 * DROP_STEP, 0.0);
                if let Some(at) = self.playable_drop(at, reference) {
                    let key = (unplayable && self.poor_lie(at), offset_sq);
                    if best.is_none_or(|(prev, _)| key < prev) {
                        best = Some((key, at));
                    }
                }
            }
        }
        best.map(|(_, at)| at)
    }

    fn relief_ray(&self, reference: V3) -> Option<(V3, f32)> {
        let away = (reference - self.hole.cup).with_z(0.0);
        if away.len_xy() < 0.001 {
            return None;
        }
        let dir = away.normalized();
        let exit = |origin: f32, direction: f32, edge: f32| {
            if direction > 0.0 {
                (edge - origin) / direction
            } else if direction < 0.0 {
                -origin / direction
            } else {
                f32::INFINITY
            }
        };
        let limit = exit(reference.x, dir.x, self.hole.w as f32).min(exit(
            reference.y,
            dir.y,
            self.hole.h as f32,
        ));
        Some((dir, limit))
    }

    fn line_drop(&self, reference: V3, distance: f32) -> Option<V3> {
        if !distance.is_finite() || distance < 0.0 {
            return None;
        }
        let (dir, limit) = self.relief_ray(reference)?;
        let min = if self.relief?.reason == ReliefReason::Unplayable {
            0.25
        } else {
            LINE_STEP
        };
        if limit < min {
            return None;
        }
        let distance = distance.clamp(min, limit);
        let candidate = |d| self.playable_drop(reference + dir * d, reference);
        if let Some(at) = candidate(distance) {
            return Some(at);
        }
        // Search outwards from the requested spot, preferring the closer
        // point to the reference on a tie. Include both end points.
        let steps = ((distance - min).max(limit - distance) / LINE_STEP) as usize + 1;
        (1..=steps).find_map(|i| {
            let offset = i as f32 * LINE_STEP;
            candidate((distance - offset).max(min))
                .or_else(|| candidate((distance + offset).min(limit)))
        })
    }
}

fn rejected(reason: &str) -> Vec<Event> {
    vec![Event::Rejected {
        reason: reason.into(),
    }]
}
