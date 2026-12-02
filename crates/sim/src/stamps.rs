//! Acorn Trail feats and the player's persistent collection.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use crate::{ShotType, Surface, run::MAX_ACORNS};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Stamp {
    Birdie,
    Eagle,
    CleanTrail,
    Trail,
    FullPockets,
    ChipIn,
    ShotSampler,
    GoldenHour,
}

impl Stamp {
    pub const ALL: [Self; 8] = [
        Self::Birdie, Self::Eagle, Self::CleanTrail, Self::Trail,
        Self::FullPockets, Self::ChipIn, Self::ShotSampler, Self::GoldenHour,
    ];

    pub fn icon(self) -> &'static str {
        match self {
            Self::Birdie => "stamp_birdie",
            Self::Eagle => "stamp_eagle",
            Self::CleanTrail => "stamp_clean_trail",
            Self::Trail => "stamp_trail",
            Self::FullPockets => "stamp_full_pockets",
            Self::ChipIn => "stamp_chip_in",
            Self::ShotSampler => "stamp_shot_sampler",
            Self::GoldenHour => "stamp_golden_hour",
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Self::Birdie => "BIRDIE",
            Self::Eagle => "EAGLE",
            Self::CleanTrail => "CLEAN TRAIL",
            Self::Trail => "TRAILBLAZER",
            Self::FullPockets => "FULL POCKETS",
            Self::ChipIn => "CHIP IN",
            Self::ShotSampler => "SHOT SAMPLER",
            Self::GoldenHour => "GOLDEN HOUR",
        }
    }

    pub fn hint(self) -> [&'static str; 2] {
        match self {
            Self::Birdie => ["BIRDIE A HOLE", "1 UNDER PAR"],
            Self::Eagle => ["EAGLE A HOLE", "2 UNDER PAR"],
            Self::CleanTrail => ["FINISH WITH", "NO PENALTIES"],
            Self::Trail => ["FINISH ALL", "NINE HOLES"],
            Self::FullPockets => ["FINISH WITH", "13 ACORNS"],
            Self::ChipIn => ["HOLE OUT FROM", "OFF THE GREEN"],
            Self::ShotSampler => ["3 SHOT TYPES", "IN ONE HOLE"],
            Self::GoldenHour => ["PAR OR BETTER", "AT GOLDEN HOUR"],
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct StampBook {
    pub earned: BTreeSet<Stamp>,
    #[serde(default)]
    pub highest_rung_finished: usize,
}

impl StampBook {
    pub fn is_empty(&self) -> bool {
        self.earned.is_empty() && self.highest_rung_finished == 0
    }

    pub fn unlocked_rung(&self, max_rung: usize) -> usize {
        if self.highest_rung_finished > 0 || self.earned.contains(&Stamp::Trail) {
            self.highest_rung_finished.saturating_add(1).min(max_rung)
        } else {
            0
        }
    }

    pub fn record_rung_finish(&mut self, rung: usize) -> bool {
        if rung > self.highest_rung_finished {
            self.highest_rung_finished = rung;
            true
        } else {
            false
        }
    }

    pub fn merge(&mut self, other: &Self) {
        self.earned.extend(other.earned.iter().copied());
        self.record_rung_finish(other.highest_rung_finished);
    }
}

/// Only accepted shots and assessed penalties contribute to these feats.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub(crate) struct TrailFeats {
    pub(crate) earned: BTreeSet<Stamp>,
    took_penalty: bool,
    last_lie: Option<Surface>,
    shots: [bool; ShotType::ALL.len()],
}

impl TrailFeats {
    pub(crate) fn shot(&mut self, shot: ShotType, lie: Surface) {
        self.last_lie = Some(lie);
        self.shots[shot as usize] = true;
        if self.shots.iter().all(|&used| used) {
            self.earned.insert(Stamp::ShotSampler);
        }
    }

    pub(crate) fn penalty(&mut self) {
        self.took_penalty = true;
    }

    pub(crate) fn next_hole(&mut self) {
        self.last_lie = None;
        self.shots.fill(false);
    }

    pub(crate) fn hole(&mut self, strokes: u32, par: u32, golden_hour: bool) {
        match i64::from(par) - i64::from(strokes) {
            1 => { self.earned.insert(Stamp::Birdie); }
            2 => { self.earned.insert(Stamp::Eagle); }
            _ => {}
        }
        if self.last_lie.is_some_and(|lie| lie != Surface::Green) {
            self.earned.insert(Stamp::ChipIn);
        }
        if golden_hour && strokes <= par {
            self.earned.insert(Stamp::GoldenHour);
        }
    }

    pub(crate) fn complete(&mut self, acorns: u32) {
        self.earned.insert(Stamp::Trail);
        if !self.took_penalty {
            self.earned.insert(Stamp::CleanTrail);
        }
        if acorns == MAX_ACORNS {
            self.earned.insert(Stamp::FullPockets);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_hole_feats_and_resets_shot_types_between_holes() {
        let mut feats = TrailFeats::default();
        feats.shot(ShotType::Punch, Surface::Fairway);
        feats.next_hole();
        feats.shot(ShotType::Normal, Surface::Green);
        feats.shot(ShotType::Flop, Surface::Fringe);
        feats.hole(2, 4, true);
        assert_eq!(feats.earned, BTreeSet::from([Stamp::Eagle, Stamp::ChipIn, Stamp::GoldenHour]));

        feats.shot(ShotType::Punch, Surface::Fairway);
        feats.shot(ShotType::Normal, Surface::Green);
        feats.hole(3, 4, false);
        assert!(feats.earned.contains(&Stamp::ShotSampler));
        assert!(feats.earned.contains(&Stamp::Birdie));
    }

    #[test]
    fn stamp_book_reads_legacy_progress_and_merges_the_highest_finish() {
        let mut book: StampBook = serde_json::from_str(r#"{"earned":[]}"#).unwrap();
        assert_eq!(book.highest_rung_finished, 0);
        assert_eq!(book.unlocked_rung(5), 0);

        let legacy: StampBook = serde_json::from_str(r#"{"earned":["birdie","trail"]}"#).unwrap();
        book.merge(&legacy);
        assert_eq!(book.highest_rung_finished, 0);
        assert_eq!(book.unlocked_rung(5), 1);
        for rung in 1..=5 {
            assert_eq!(book.unlocked_rung(5), rung);
            assert!(book.record_rung_finish(rung));
        }
        assert_eq!(book.unlocked_rung(5), 5);
        assert!(!book.record_rung_finish(2));
        book.merge(&legacy);
        assert_eq!(book.highest_rung_finished, 5);
        assert!(book.earned.contains(&Stamp::Birdie));
        let json = serde_json::to_string(&book).unwrap();
        assert_eq!(serde_json::from_str::<StampBook>(&json).unwrap(), book);
    }

    #[test]
    fn awards_completion_feats_only_when_requirements_are_met() {
        let mut clean = TrailFeats::default();
        clean.complete(MAX_ACORNS);
        assert_eq!(clean.earned, BTreeSet::from([Stamp::Trail, Stamp::CleanTrail, Stamp::FullPockets]));

        let mut penalized = TrailFeats::default();
        penalized.penalty();
        penalized.next_hole();
        penalized.complete(MAX_ACORNS - 1);
        assert_eq!(penalized.earned, BTreeSet::from([Stamp::Trail]));
    }
}
