//! UTC calendar input and personal Daily Trail results. The host supplies the
//! date and handles storage.

use std::{cmp::Reverse, fmt, str::FromStr};

use golf_sim::{rng::hash_str, run::Run, stamps::StampBook};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct DailyDate {
    year: u16,
    month: u8,
    day: u8,
}

impl DailyDate {
    pub fn new(year: u16, month: u8, day: u8) -> Option<Self> {
        let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
        let days = match month {
            2 => 28 + u8::from(leap),
            4 | 6 | 9 | 11 => 30,
            1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
            _ => return None,
        };
        (year > 0 && year <= 9999 && (1..=days).contains(&day)).then_some(Self { year, month, day })
    }

    /// FNV-1a (64-bit) over ASCII "cozy-golf/daily/YYYY-MM-DD".
    /// This mapping is fixed. Replays store the resulting seed.
    pub fn seed(self) -> u64 {
        hash_str(&format!("cozy-golf/daily/{self}"))
    }

    pub fn yyyymmdd(self) -> u32 {
        u32::from(self.year) * 10000 + u32::from(self.month) * 100 + u32::from(self.day)
    }
}

impl fmt::Display for DailyDate {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:04}-{:02}-{:02}", self.year, self.month, self.day)
    }
}

impl FromStr for DailyDate {
    type Err = &'static str;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        const INVALID: &str = "expected a valid date in YYYY-MM-DD format";
        match s.as_bytes() {
            [y @ .., b'-', m1, m2, b'-', d1, d2]
                if y.len() == 4 && y.iter().chain([m1, m2, d1, d2]).all(u8::is_ascii_digit) =>
            {
                Self::new(
                    s[..4].parse().map_err(|_| INVALID)?,
                    s[5..7].parse().map_err(|_| INVALID)?,
                    s[8..].parse().map_err(|_| INVALID)?,
                )
                .ok_or(INVALID)
            }
            _ => Err(INVALID),
        }
    }
}

impl TryFrom<String> for DailyDate {
    type Error = &'static str;

    fn try_from(s: String) -> Result<Self, Self::Error> {
        s.parse()
    }
}

impl From<DailyDate> for String {
    fn from(date: DailyDate) -> Self {
        date.to_string()
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct DailyRun {
    pub date: DailyDate,
    /// The player's book at tee-off, for the new-stamp receipt.
    pub starting_stamps: StampBook,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DailyResult {
    pub holes_reached: usize,
    pub vs_par: i64,
    pub acorns: u32,
}

impl DailyResult {
    pub fn from_run(run: &Run) -> Self {
        let partial = if run.scores()[run.index()].strokes.is_none() {
            i64::from(run.world().strokes) - i64::from(run.world().hole.par)
        } else {
            0
        };
        Self {
            holes_reached: run.index() + 1,
            vs_par: run.total().vs_par() + partial,
            acorns: run.acorns(),
        }
    }

    /// Farther into the trail, then fewer strokes vs par, then more acorns.
    pub fn beats(self, other: Self) -> bool {
        (self.holes_reached, Reverse(self.vs_par), self.acorns)
            > (other.holes_reached, Reverse(other.vs_par), other.acorns)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn date_and_seed_are_stable() {
        for (date, seed) in [
            ("2026-12-02", 4549739595231934247),
            ("2026-12-03", 4549738495720306036),
            ("2000-02-29", 7849528758817486471),
        ] {
            let parsed: DailyDate = date.parse().unwrap();
            assert_eq!(parsed.to_string(), date);
            assert_eq!(parsed.seed(), seed);
        }
        for invalid in [
            "1900-02-29",
            "2026-02-29",
            "2026-4-01",
            "2026-04-31",
            "0000-01-01",
            "2026-+4-01",
        ] {
            assert!(invalid.parse::<DailyDate>().is_err(), "{invalid}");
        }
    }
}
