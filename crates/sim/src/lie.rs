//! Launch and strike adjustments for the ground under a stationary ball.

use crate::{Surface, math, meter::Window};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Lie {
    /// Nominal flat-ground distance multiplier. Terrain and wind still affect reach.
    pub distance: f32,
    pub window: Window,
    pub miss_curve: f32,
    min_loft: f32,
}

const CLEAN: Lie = Lie {
    distance: 1.0,
    window: Window::STANDARD,
    miss_curve: 1.0,
    min_loft: 0.0,
};

impl Surface {
    pub fn lie(self, loft: f32) -> Lie {
        match self {
            Self::Rough => Lie {
                distance: 0.85,
                window: Window { sweet: 0.027, zone: 0.14 },
                ..CLEAN
            },
            Self::ThickRough => Lie {
                distance: 0.70,
                window: Window { sweet: 0.014, zone: 0.09 },
                miss_curve: 1.45,
                ..CLEAN
            },
            Self::Sand => Lie {
                // Low-loft clubs dig in. High-loft clubs (including wedge variants) escape.
                distance: 0.45 + 0.40 * ((loft - 24.0) / (45.0 - 24.0)).clamp(0.0, 1.0),
                window: Window { sweet: 0.024, zone: 0.13 },
                ..CLEAN
            },
            // Preserve the close-cut chip: a lofted club nips the ball up.
            Self::Green if loft > 0.0 => Lie { distance: 0.65 * 0.65, min_loft: 38.0, ..CLEAN },
            _ => CLEAN,
        }
    }
}

impl Lie {
    pub fn launch_speed(self, speed: f32) -> f32 {
        // Ballistic range (and braking distance on flat ground) scales with speed squared.
        speed * math::sqrt(self.distance)
    }

    pub fn launch_angle(self, loft: f32) -> f32 {
        loft.max(self.min_loft)
    }
}
