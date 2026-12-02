//! golf-sim: the whole game rules + physics as a pure function of
//! (content, seed, inputs). Rules for this crate (see CLAUDE.md):
//! - no rendering, windowing, clock, filesystem or global state
//! - all randomness from `Rng` seeded by the world seed
//! - transcendental math through `math::*` (libm) for cross-platform determinism

pub mod aim;
pub mod content;
pub mod r#gen;
pub mod lie;
pub mod math;
pub mod meter;
pub mod noise;
pub mod rng;
pub mod relief;
pub mod round;
pub mod run;
pub mod stamps;
pub mod trees;
pub mod world;

pub use content::{Club, Diagnostic, Hole, Surface, parse_clubs};
pub use math::V3;
pub use relief::{ReliefChoice, ReliefOptions, ReliefReason, ReliefTaken};
pub use round::{HoleScore, Round, RoundInput, RoundReplay, RoundTotal};
pub use world::{DT, Event, PathPoint, Phase, ShotSim, ShotType, Snapshot, Spin, Swing, TICK_HZ, World, score_name};
