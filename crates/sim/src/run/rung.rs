//! Cumulative rules for Acorn Trail's difficulty selector.

use serde::{Deserialize, Serialize};

use super::{MAX_ACORNS, START_ACORNS};

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum Rung {
    StartingAcornLoss { acorns: u32 },
    ShopSurcharge { acorns: u32 },
    HarderRoutes { percent: u32, bonus_cap: u32 },
    GroveCreek { green_speed: f32, creek_width: f32 },
    AcornCap { acorns: u32 },
}

impl Rung {
    pub fn label(self) -> String {
        match self {
            Self::StartingAcornLoss { acorns } => format!("{acorns} FEWER START ACORNS"),
            Self::ShopSurcharge { acorns } => format!("SHOP PRICES +{acorns}"),
            Self::HarderRoutes { .. } => "TOUGHER, LEANER ROUTES".into(),
            Self::GroveCreek { .. } => "WIDE CREEK, FAST GREEN".into(),
            Self::AcornCap { acorns } => format!("ACORN CAP {acorns}"),
        }
    }

    pub(crate) fn valid(self) -> bool {
        match self {
            Self::StartingAcornLoss { acorns } => (1..START_ACORNS).contains(&acorns),
            Self::ShopSurcharge { acorns } => (1..=MAX_ACORNS).contains(&acorns),
            Self::HarderRoutes { percent, bonus_cap } => (1..=100).contains(&percent) && bonus_cap <= 3,
            Self::GroveCreek { green_speed, creek_width } => {
                (10.0 < green_speed && green_speed <= 12.0) && (3.0..=10.0).contains(&creek_width)
            }
            Self::AcornCap { acorns } => (1..MAX_ACORNS).contains(&acorns),
        }
    }
}

pub(super) struct Rules {
    pub(super) starting_loss: u32,
    pub(super) surcharge: u32,
    pub(super) harder_routes: u32,
    pub(super) route_bonus_cap: u32,
    pub(super) grove: Option<(f32, f32)>,
    pub(super) cap: u32,
}

impl Rules {
    pub(super) fn new(rungs: &[Rung]) -> Self {
        let mut rules = Self {
            starting_loss: 0,
            surcharge: 0,
            harder_routes: 0,
            route_bonus_cap: 3,
            grove: None,
            cap: MAX_ACORNS,
        };
        for &rung in rungs {
            match rung {
                Rung::StartingAcornLoss { acorns } => rules.starting_loss = acorns,
                Rung::ShopSurcharge { acorns } => rules.surcharge = acorns,
                Rung::HarderRoutes { percent, bonus_cap } => {
                    rules.harder_routes = percent;
                    rules.route_bonus_cap = bonus_cap;
                }
                Rung::GroveCreek { green_speed, creek_width } => rules.grove = Some((green_speed, creek_width)),
                Rung::AcornCap { acorns } => rules.cap = acorns,
            }
        }
        rules
    }

    pub(super) fn starting_acorns(&self, base: u32) -> u32 {
        base.saturating_sub(self.starting_loss).clamp(1, self.cap)
    }
}
