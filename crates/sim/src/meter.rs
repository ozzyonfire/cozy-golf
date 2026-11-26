//! The three-tap swing meter, as a pure state machine (no clock: the host
//! passes `dt`). Its outcome becomes the `power` and `accuracy` of a `Swing`.
//!
//! ```text
//!   -ACC_ZONE   0 (sweet line)                      1 (full power)
//!      |=====|==|============================================|
//!   tap 1: cursor starts at 0 and rises; it bounces at full power and
//!          falls back. Reaching 0 again without tap 2 cancels the swing.
//!   tap 2: locks power at the cursor; the cursor now falls toward the line.
//!   tap 3: accuracy from how far the cursor is from the line: early (above)
//!          hooks, late (below) slices. Passing the zone hits a full slice.
//! ```
//!
//! Putts use a two-tap meter (`Meter::putt`): tap 1 starts, tap 2 sets the
//! power and strikes at once, always pure. There's no accuracy phase.

/// Seconds for the cursor to rise from 0 to full power.
pub const RISE_SECS: f32 = 1.1;
/// Seconds per unit of meter for the fall after power is locked.
pub const FALL_SECS: f32 = 0.8;
/// Cursor distance either side of the sweet line that maps to accuracy ±1.
pub const ACC_ZONE: f32 = 0.16;
/// Within this of the line the strike is pure (accuracy 0).
pub const SWEET: f32 = 0.035;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Stage {
    /// Waiting for the power tap, cursor going up.
    Rising,
    /// Waiting for the power tap, cursor coming back down from the top.
    Falling,
    /// Power set; waiting for the accuracy tap.
    Locked { power: f32 },
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Outcome {
    Hit { power: f32, accuracy: f32 },
    Cancelled,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Meter {
    /// Cursor position: 0 = sweet line, 1 = full power, down to -ACC_ZONE.
    pub cursor: f32,
    pub stage: Stage,
    /// Two-tap putting meter: the power tap strikes, with accuracy 0.
    pub putt: bool,
}

impl Default for Meter {
    fn default() -> Self {
        Meter::start()
    }
}

impl Meter {
    /// Tap 1.
    pub fn start() -> Meter {
        Meter { cursor: 0.0, stage: Stage::Rising, putt: false }
    }

    /// Tap 1 for a putt: the next tap strikes.
    pub fn putt() -> Meter {
        Meter { putt: true, ..Meter::start() }
    }

    pub fn power(&self) -> Option<f32> {
        match self.stage {
            Stage::Locked { power } => Some(power),
            _ => None,
        }
    }

    /// Advance by `dt` seconds. Returns an outcome if the meter ran out.
    pub fn advance(&mut self, dt: f32) -> Option<Outcome> {
        match self.stage {
            Stage::Rising => {
                self.cursor += dt / RISE_SECS;
                if self.cursor >= 1.0 {
                    self.cursor = 2.0 - self.cursor;
                    self.stage = Stage::Falling;
                }
                None
            }
            Stage::Falling => {
                self.cursor -= dt / RISE_SECS;
                (self.cursor <= 0.0).then_some(Outcome::Cancelled)
            }
            Stage::Locked { power } => {
                self.cursor -= dt / FALL_SECS;
                (self.cursor <= -ACC_ZONE).then_some(Outcome::Hit { power, accuracy: 1.0 })
            }
        }
    }

    /// Taps 2 and 3 (just tap 2 for a putt).
    pub fn tap(&mut self) -> Option<Outcome> {
        match self.stage {
            Stage::Rising | Stage::Falling if self.putt => {
                Some(Outcome::Hit { power: self.cursor.clamp(0.0, 1.0), accuracy: 0.0 })
            }
            Stage::Rising | Stage::Falling => {
                self.stage = Stage::Locked { power: self.cursor.clamp(0.0, 1.0) };
                None
            }
            Stage::Locked { power } => Some(Outcome::Hit { power, accuracy: accuracy_at(self.cursor) }),
        }
    }
}

/// Accuracy for an accuracy tap at `cursor`: 0 inside the sweet band,
/// negative (hook) when early, positive (slice) when late.
pub fn accuracy_at(cursor: f32) -> f32 {
    if cursor.abs() <= SWEET { 0.0 } else { (-cursor / ACC_ZONE).clamp(-1.0, 1.0) }
}
