//! Launch and strike adjustments for the ground under a stationary ball.

use crate::{ShotType, Surface, math, meter::Window};
use serde::Serialize;

const SLOPE_THRESHOLD_DEG: f32 = 2.0;
const FULL_EFFECT_DEG: f32 = 14.0;
const LOFT_CHANGE_DEG: f32 = 3.0;
const AIM_CHANGE_DEG: f32 = 5.0;
const UPHILL_CARRY_LOSS: f32 = 0.08;
const DOWNHILL_FRICTION_LOSS: f32 = 0.15;
const DOWNHILL_WINDOW_LOSS: f32 = 0.12;

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct StanceSlope {
    /// Positive uphill, negative downhill.
    pub along_deg: f32,
    /// Positive when the ball is above a right-handed player's feet.
    pub across_deg: f32,
}

impl StanceSlope {
    pub(crate) fn from_gradient(gx: f32, gy: f32, aim_deg: f32) -> Self {
        let aim = math::rad(aim_deg);
        let (x, y) = (math::cos(aim), math::sin(aim));
        let degrees = |grade| math::deg(math::atan2(grade, 1.0));
        // The player's feet are left of the shot line, and screen y points down.
        Self {
            along_deg: degrees(gx * x + gy * y),
            across_deg: degrees(gy * x - gx * y),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct SlopeEffect {
    pub loft_delta_deg: f32,
    pub aim_delta_deg: f32,
    /// Multiplier on the surface lie's nominal distance.
    pub distance_scale: f32,
    pub roll_friction_scale: f32,
    pub window_scale: f32,
}

impl SlopeEffect {
    const NONE: Self = Self {
        loft_delta_deg: 0.0,
        aim_delta_deg: 0.0,
        distance_scale: 1.0,
        roll_friction_scale: 1.0,
        window_scale: 1.0,
    };

    fn for_slope(slope: StanceSlope, loft: f32) -> Self {
        if loft == 0.0 {
            return Self::NONE;
        }
        let strength = |deg: f32| {
            let scaled = (deg.abs() - SLOPE_THRESHOLD_DEG) / (FULL_EFFECT_DEG - SLOPE_THRESHOLD_DEG);
            scaled.clamp(0.0, 1.0) * deg.signum()
        };
        let along = strength(slope.along_deg);
        let across = strength(slope.across_deg);
        if along == 0.0 && across == 0.0 {
            return Self::NONE;
        }
        let uphill = along.max(0.0);
        let downhill = (-along).max(0.0);
        let loft_delta_deg = (along * LOFT_CHANGE_DEG).max(-loft * 0.5);
        // Extra loft alone would lengthen a low-loft shot. Account for the
        // change in ballistic range before applying the uphill carry loss.
        let distance_scale = if uphill > 0.0 {
            let range_at = |angle| math::sin(2.0 * math::rad(angle));
            (range_at(loft) / range_at(loft + loft_delta_deg)).min(1.0)
                * (1.0 - UPHILL_CARRY_LOSS * uphill)
        } else {
            1.0
        };
        Self {
            loft_delta_deg,
            aim_delta_deg: -across * AIM_CHANGE_DEG,
            distance_scale,
            roll_friction_scale: 1.0 - DOWNHILL_FRICTION_LOSS * downhill,
            window_scale: 1.0 - DOWNHILL_WINDOW_LOSS * downhill,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stance {
    pub surface: Surface,
    pub slope: StanceSlope,
    pub lie: Lie,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Lie {
    /// Nominal flat-ground distance multiplier. Terrain and wind still affect reach.
    pub distance: f32,
    pub window: Window,
    pub miss_curve: f32,
    /// Fraction of the requested spin a clean strike can impart from this lie.
    pub spin_grip: f32,
    pub slope_effect: SlopeEffect,
    min_loft: f32,
}

const CLEAN: Lie = Lie {
    distance: 1.0,
    window: Window::STANDARD,
    miss_curve: 1.0,
    spin_grip: 1.0,
    slope_effect: SlopeEffect::NONE,
    min_loft: 0.0,
};

impl Surface {
    pub fn lie(self, loft: f32) -> Lie {
        match self {
            Self::Fringe if loft > 0.0 => Lie { distance: 0.85, min_loft: 32.0, spin_grip: 0.9, ..CLEAN },
            Self::SecondCut => Lie {
                distance: 0.95,
                spin_grip: 0.85,
                window: Window { sweet: 0.032, zone: 0.15 },
                ..CLEAN
            },
            Self::Rough => Lie {
                distance: 0.85,
                spin_grip: 0.60,
                window: Window { sweet: 0.027, zone: 0.14 },
                ..CLEAN
            },
            Self::ThickRough => Lie {
                distance: 0.70,
                window: Window { sweet: 0.014, zone: 0.09 },
                miss_curve: 1.45,
                spin_grip: 0.30,
                ..CLEAN
            },
            Self::Sand => {
                // A sand wedge gives the most room for error. Very steep lob
                // wedges trade away that forgiveness for a softer landing.
                let escape = (1.0 - (loft - 56.0).abs() / 4.0).max(0.0);
                Lie {
                    spin_grip: 0.40,
                    distance: 0.45 + 0.40 * ((loft - 24.0) / (45.0 - 24.0)).clamp(0.0, 1.0) + 0.18 * escape,
                    window: Window { sweet: 0.024 + 0.010 * escape, zone: 0.13 + 0.03 * escape },
                    ..CLEAN
                }
            }
            // Preserve the close-cut chip: a lofted club nips the ball up.
            Self::Green if loft > 0.0 => Lie { distance: 0.65 * 0.65, min_loft: 38.0, ..CLEAN },
            _ => CLEAN,
        }
    }

    pub(crate) fn shot_lie(self, loft: f32, shot_type: ShotType) -> Lie {
        let mut lie = self.lie(loft);
        match shot_type {
            ShotType::Normal => {}
            ShotType::Punch => lie.distance *= 0.64,
            ShotType::Flop => {
                let (distance, window) = match self {
                    Self::ThickRough => (0.65, 0.60),
                    Self::Sand => (0.82, 0.75),
                    _ => (1.0, 1.0),
                };
                // Very lofted clubs trade speed for height already.
                lie.distance *= (0.82 + (loft - 48.0).max(0.0) * 0.008) * distance;
                lie.window.sweet *= window;
                lie.window.zone *= window;
            }
        }
        lie
    }
}

impl Lie {
    pub(crate) fn with_slope(mut self, slope: StanceSlope, loft: f32, shot_type: ShotType) -> Self {
        let effect = SlopeEffect::for_slope(slope, self.shot_angle(loft, shot_type));
        self.distance *= effect.distance_scale;
        self.window.sweet *= effect.window_scale;
        self.window.zone *= effect.window_scale;
        self.slope_effect = effect;
        self
    }

    pub fn launch_speed(self, speed: f32) -> f32 {
        // Ballistic range (and braking distance on flat ground) scales with speed squared.
        speed * math::sqrt(self.distance)
    }

    pub fn launch_angle(self, loft: f32) -> f32 {
        self.shot_angle(loft, ShotType::Normal)
    }

    pub(crate) fn shot_angle(self, loft: f32, shot_type: ShotType) -> f32 {
        let angle = match shot_type {
            ShotType::Normal => loft.max(self.min_loft),
            ShotType::Punch => (loft * 0.16).clamp(4.0, 8.0),
            ShotType::Flop => loft + (90.0 - loft) * 0.75,
        };
        angle + self.slope_effect.loft_delta_deg
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slope_effect_has_a_dead_zone_and_caps_steep_grades() {
        let effect = |along_deg, across_deg| {
            SlopeEffect::for_slope(StanceSlope { along_deg, across_deg }, 24.0)
        };
        assert_eq!(effect(1.0, -1.5), SlopeEffect::NONE);
        assert_eq!(effect(14.0, 14.0), effect(60.0, 60.0));
        assert_eq!(effect(-14.0, -14.0), effect(-60.0, -60.0));
    }

    #[test]
    fn stance_effects_stack_with_surface_penalties() {
        let rough = Surface::ThickRough.lie(24.0);
        let uphill = rough.with_slope(StanceSlope { along_deg: 10.0, across_deg: 0.0 }, 24.0, ShotType::Normal);
        let downhill = rough.with_slope(StanceSlope { along_deg: -10.0, across_deg: 0.0 }, 24.0, ShotType::Normal);
        assert!(uphill.distance < rough.distance);
        assert!(downhill.window.sweet < rough.window.sweet);
        assert!(downhill.window.zone < rough.window.zone);
        assert_eq!(downhill.miss_curve, rough.miss_curve);
    }
}
