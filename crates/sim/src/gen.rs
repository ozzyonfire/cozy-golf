//! Seeded portrait holes in the same tile format as hand-authored content.

use crate::content::{Diagnostic, Hole, HoleFile};
use crate::math::{cos, sin};
use crate::noise::value;
use crate::rng::Rng;
use crate::run::Modifier;

#[derive(Clone, Copy, Debug)]
pub struct Params {
    /// Target par, 3 through 5.
    pub par: u32,
    /// Override the par-specific dimensions in tiles (width, height).
    pub size: Option<(usize, usize)>,
    /// 0 opens the landing areas, 1 narrows them and brings hazards in.
    pub difficulty: f32,
}

impl Default for Params {
    fn default() -> Self {
        Self {
            par: 4,
            size: None,
            difficulty: 0.5,
        }
    }
}

/// Build terrain and run the same validation as for a JSON hole. The driver
/// applies the separate autoplay gate, which depends on the selected clubs.
pub fn generate(seed: u64, params: Params) -> Result<Hole, Vec<Diagnostic>> {
    generate_file(seed, params)?.validate("generated hole")
}

/// Build the editable JSON representation, with the original per-tile height
/// levels intact. Use `HoleFile::validate` before playing the result.
pub fn generate_file(seed: u64, params: Params) -> Result<HoleFile, Vec<Diagnostic>> {
    generate_route(seed, params, None)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum GroveTwist {
    SplitFairway,
    CreekCarry,
    Amphitheatre,
}

impl GroveTwist {
    pub fn name(self) -> &'static str {
        match self {
            Self::SplitFairway => "Split Fairway",
            Self::CreekCarry => "Creek Carry",
            Self::Amphitheatre => "Amphitheatre",
        }
    }

    pub fn description(self) -> &'static str {
        match self {
            Self::SplitFairway => "Cut past the sand or take the wide lane.",
            Self::CreekCarry => "Lay up, then carry the creek.",
            Self::Amphitheatre => "Terraced banks cradle the green.",
        }
    }
}

/// A seeded par five with wide landing areas and one defining feature.
pub fn generate_grove(seed: u64) -> Result<(Hole, GroveTwist), Vec<Diagnostic>> {
    generate_grove_with_creek(seed, None)
}

pub(crate) fn generate_grove_with_creek(
    seed: u64, creek: Option<(f32, f32)>,
) -> Result<(Hole, GroveTwist), Vec<Diagnostic>> {
    let mut rng = Rng::new(seed);
    let twists = [GroveTwist::SplitFairway, GroveTwist::CreekCarry, GroveTwist::Amphitheatre];
    let seeded_twist = twists[(rng.next_u64() % 3) as usize];
    let twist = if creek.is_some() { GroveTwist::CreekCarry } else { seeded_twist };
    let creek_half_width = creek.map_or(1.35, |(_, width)| width / 2.0);
    let names = ["Alder", "Birch", "Clover", "Fern", "Juniper", "Maple"];
    let name = names[(rng.next_u64() % names.len() as u64) as usize];
    let mirror = if rng.next_f32() < 0.5 { -1.0 } else { 1.0 };
    let phase = rng.range(0.0, std::f32::consts::TAU);
    let tee_y = 54 + (rng.next_u64() % 5) as usize;
    let cup_y = 7;
    let tee_x = 11.0 + mirror * 3.0;
    let cup_x = 11.0 + mirror * 2.0;
    let route = [tee_x, 11.0 - mirror * 2.0, 11.0, cup_x];
    let mut surface = Vec::new();
    let mut height = Vec::new();
    for row in 0..=tee_y + 4 {
        let y = row as f32;
        let t = ((tee_y as f32 - y) / (tee_y - cup_y) as f32).clamp(0.0, 1.0);
        let mut tiles = String::new();
        let mut levels = String::new();
        for col in 0..23 {
            let x = col as f32;
            let dx = x - cup_x;
            let dy = y - cup_y as f32;
            let green = dx * dx / 16.0 + dy * dy / 12.25;
            let side = (x - spline(route, t)) * mirror;
            let fork = if twist == GroveTwist::SplitFairway { swell(t, 0.43, 0.24) } else { 0.0 };
            let fairway = (-4.5 - fork * 4.3..4.5 + fork * 2.1).contains(&side);
            let island = fork > 0.19 && (side + fork * 0.9).abs() < fork * 2.7;
            let creek = twist == GroveTwist::CreekCarry
                && (y - 17.0 - 1.8 * sin(x * 0.31 + phase)).abs() < creek_half_width;
            let woods = (side.abs() > 8.8 + sin(y * 0.27 + phase) && green > 4.1)
                || row == 0 || row == tee_y + 4;
            let tee = (x - tee_x).abs() <= 1.0 && row.abs_diff(tee_y) <= 1;
            let tile = if creek {
                'W'
            } else if green <= 1.0 {
                'G'
            } else if tee {
                'T'
            } else if woods {
                '#'
            } else if island {
                'S'
            } else if fairway && (cup_y..tee_y - 2).contains(&row) {
                'F'
            } else {
                'R'
            };
            let hill = 3.0 + 0.65 * sin(y * 0.21 + x * 0.25 + phase);
            // The open front leaves a clear approach and the putting surface is level.
            let bank = if twist == GroveTwist::Amphitheatre && dy < 1.0 {
                4.0 * swell(green, 2.75, 1.75) * smooth((1.0 - dy) / 3.0)
            } else {
                0.0
            };
            let level = if creek { 0 } else {
                (mix(3.0, hill, smooth(green - 1.0)) + bank).round() as u8
            };
            tiles.push(tile);
            levels.push(char::from(b'0' + level));
        }
        surface.push(tiles);
        height.push(levels);
    }
    let file = HoleFile {
        name: format!("{name} Grove"),
        par: 5,
        tee: [tee_x as i64, tee_y as i64],
        cup: [cup_x as i64, cup_y as i64],
        surface,
        height,
        wind: Some([rng.range(-0.4, 0.4), rng.range(-0.4, 0.4)]),
        green_speed: creek.map(|(speed, _)| speed),
        fairway_friction: None,
        trees: Vec::new(),
    };
    Ok((file.validate("generated grove")?, twist))
}

pub(crate) fn generate_route(
    seed: u64,
    params: Params,
    modifier: Option<Modifier>,
) -> Result<HoleFile, Vec<Diagnostic>> {
    let invalid = |at: &str, message: &str, hint: &str| {
        Err(vec![Diagnostic {
            file: "hole generator".into(),
            at: at.into(),
            message: message.into(),
            hint: Some(hint.into()),
        }])
    };
    let default_size = match params.par {
        3 => (14, 25),
        4 => (17, 47),
        5 => (20, 68),
        _ => return invalid("par", "unsupported target par", "choose 3, 4, or 5"),
    };
    let mut rng = Rng::new(seed);
    let (w, h) = params.size.unwrap_or_else(|| {
        let (w, h) = default_size;
        let variation = (rng.next_u64() % u64::from(params.par * 2)) as usize;
        let long_tee = if variation % 3 == 2 { 7 } else { 0 };
        (w, (h + variation + long_tee).min(80))
    });
    if !(12..=32).contains(&w) || !(18..=80).contains(&h) || h <= w {
        return invalid(
            "size",
            "unsupported course dimensions",
            "use 12..=32 columns and 18..=80 rows, taller than wide",
        );
    }
    let difficulty = params.difficulty;
    if !(0.0..=1.0).contains(&difficulty) {
        return invalid(
            "difficulty",
            "difficulty is out of range",
            "use a number from 0 to 1",
        );
    }
    let narrow = modifier == Some(Modifier::NarrowFairway);
    let wooded = modifier == Some(Modifier::Wooded);

    let span = (w - 1) as f32;
    let mirror = if rng.next_f32() < 0.5 { -1.0 } else { 1.0 };
    let lane = |offset| span * (0.5 + mirror * offset);
    let tee_x = lane(rng.range(0.12, 0.28)).round();
    let tee_y = (h - 3) as f32 - rng.range(0.0, 2.0).floor();
    let long = params.par > 3;
    let double_bend = long && rng.next_f32() < 0.45;
    let cup_x = lane(if double_bend {
        rng.range(-0.25, -0.16)
    } else {
        rng.range(0.11, 0.26)
    })
    .round();
    let cup_y = rng.range(3.0, 5.0).floor();

    // Alternate shoulders on long holes to make the bends visible at tile scale.
    let (first_turn, second_turn) = if long {
        (
            rng.range(-0.28, -0.20),
            if double_bend {
                rng.range(0.20, 0.28)
            } else {
                rng.range(-0.09, -0.03)
            },
        )
    } else {
        (rng.range(-0.22, 0.13), rng.range(-0.16, 0.18))
    };
    let fairway = [tee_x, lane(first_turn), lane(second_turn), cup_x];
    let route_x = |t| spline(fairway, t);
    let route_y = |t| tee_y + (cup_y - tee_y) * t;
    let landing_center = if params.par == 4 { 0.54 } else { 0.36 };
    let split = long && rng.next_f32() < 0.33;
    let width = |t| {
        let approach = swell(t, 0.91, 0.23);
        let landing = swell(t, landing_center, 0.25)
            + if params.par == 5 {
                swell(t, 0.69, 0.20) * 0.75
            } else {
                0.0
            };
        2.15 + 0.9 * landing - 0.55 * approach - difficulty * 0.65
            + if params.par > 3 { 0.30 } else { 0.0 }
            - if narrow { 0.35 } else { 0.0 }
    };
    let green_style = rng.next_u64() % 3;
    let green = Oval {
        x: cup_x + rng.range(-0.65, 0.65),
        y: cup_y + rng.range(-0.6, 0.6),
        rx: if green_style == 0 {
            rng.range(2.6, 3.25)
        } else {
            rng.range(1.8, 2.45)
        },
        ry: if green_style == 1 {
            rng.range(2.55, 3.1)
        } else {
            rng.range(1.6, 2.25)
        },
        skew: rng.range(-0.38, 0.38),
    };
    let green_lobe = Oval {
        x: green.x - mirror * 1.6,
        y: green.y + 1.35,
        rx: 1.6,
        ry: 1.65,
        skew: mirror * 0.2,
    };
    let guard_side = if cup_x >= span * 0.65 {
        -1.0
    } else if cup_x <= span * 0.35 {
        1.0
    } else {
        mirror
    };
    let guard = Oval {
        x: green.x + guard_side * (green.rx + 0.4 - difficulty * 0.45),
        y: green.y + rng.range(0.7, 2.35),
        rx: rng.range(1.3, 1.9),
        ry: rng.range(1.05, 1.65),
        skew: -guard_side * 0.45,
    };

    let landing_t = landing_center + rng.range(-0.08, 0.12);
    let landing_x = route_x(landing_t);
    let hazard_side = if landing_x < span * 0.5 { 1.0 } else { -1.0 };
    let landing_bunker = Oval {
        x: landing_x - hazard_side * (width(landing_t) + 0.85),
        y: route_y(landing_t),
        rx: 1.4,
        ry: rng.range(1.3, 2.15),
        skew: hazard_side * 0.33,
    };
    let water_carry = !split && rng.next_f32() < 0.25 + difficulty * 0.15;
    let pond_t = if water_carry {
        (1.0 - 5.5 / (tee_y - cup_y)).max(0.57)
    } else if rng.next_f32() < 0.45 {
        rng.range(0.18, 0.36)
    } else {
        rng.range(0.54, 0.75)
    };
    let pond_x = route_x(pond_t);
    let pond_side = if pond_x < span * 0.5 { 1.0 } else { -1.0 };
    let pond =
        (water_carry || (!split && rng.next_f32() < 0.42 + difficulty * 0.40)).then(|| Oval {
            x: if water_carry {
                pond_x
            } else {
                (pond_x + pond_side * (width(pond_t) + 2.35 - difficulty * 0.95))
                    .clamp(3.9, span - 3.9)
            },
            y: route_y(pond_t),
            rx: if water_carry {
                width(pond_t) + 1.35
            } else {
                rng.range(1.75, 2.6)
            },
            ry: if water_carry {
                rng.range(1.7, 2.25)
            } else {
                rng.range(2.0, 3.2)
            },
            skew: rng.range(-0.45, 0.45),
        });

    let phase = rng.range(0.0, std::f32::consts::TAU);
    let grove_position = rng.range(0.23, 0.8);
    let grove_offset = rng.range(0.0, 1.0);
    let grove_rx = rng.range(1.15, 1.85);
    let grove_ry = rng.range(2.0, 4.5);
    let grove = |t: f32, length: f32| {
        let center = route_x(t);
        // The inside shoulder is wider where the fairway bends toward an edge.
        let side = if center < span * 0.5 { 1.0 } else { -1.0 };
        Oval {
            x: center + side * (width(t) + grove_rx + 1.45 + grove_offset),
            y: route_y(t),
            rx: grove_rx,
            ry: length,
            skew: side * 0.15,
        }
    };
    let first_grove_t = if long { mix(0.25, 0.45, grove_position) } else { grove_position };
    let first_grove = grove(first_grove_t, grove_ry);
    let second_grove = (long && h >= 38)
        .then(|| grove(mix(0.65, 0.79, grove_position), grove_ry + 0.85));
    let tee = Oval {
        x: tee_x + mirror * rng.range(-0.25, 0.45),
        y: tee_y + rng.range(-0.15, 0.35),
        rx: rng.range(1.3, 1.75),
        ry: rng.range(1.18, 1.6),
        skew: mirror * 0.24,
    };
    let carries = if params.par == 3 {
        [rng.range(0.0, 0.14), f32::INFINITY]
    } else {
        // Rough breaks separate the tee shot from the first landing area and,
        // on a par 5, the lay-up from the approach.
        [
            rng.range(0.10, 0.22),
            if params.par == 5 {
                rng.range(0.45, 0.56)
            } else {
                f32::INFINITY
            },
        ]
    };
    let green_level = rng.range(3.0, 5.0);
    let slope = if rng.next_f32() < 0.5 { -1.0 } else { 1.0 };
    let green_crossfall = rng.next_f32() < 0.5;
    let rough_seed = (seed ^ (seed >> 32)) as u32 ^ 67;
    let mut surface = Vec::with_capacity(h);
    let mut height = Vec::with_capacity(h);
    for row in 0..h {
        let y = row as f32;
        let t = ((tee_y - y) / (tee_y - cup_y)).clamp(0.0, 1.0);
        let center = route_x(t);
        let fork = if split {
            swell(t, landing_center, 0.19)
        } else {
            0.0
        };
        let center = mix(center, span * 0.5, fork * 0.55);
        let half_width = width(t) + 0.3 * sin(t * 16.0 + phase) + fork * 2.45;
        // Vary each belt independently over a few rows at a time. A shallow
        // stretch opens into meadow, while deep stretches form scalloped woods.
        let belt = |side| {
            let canopy = value(y * 0.13, phase, side);
            let shoulder = value(y * 0.31, phase + 7.0, side);
            if canopy < 0.35 && shoulder < 0.65 {
                0.0
            } else {
                (0.70 * canopy + 0.30 * shoulder - 0.20) * (3.6 + span * 0.27)
            }
        };
        let (left_belt, right_belt) = (belt(31), belt(32));
        let mut surfaces = String::with_capacity(w);
        let mut levels = String::with_capacity(w);
        for col in 0..w {
            let x = col as f32;
            let lateral = x - center;
            let mut green_dist = green.distance(x, y);
            if green_style == 2 {
                let lobe = green_lobe.distance(x, y);
                // Round off the join between the two putting surfaces.
                let blend = (0.45 - (green_dist - lobe).abs()).max(0.0);
                green_dist = green_dist.min(lobe) - blend * blend / 1.8;
            }
            let tee_dist = tee.distance(x, y);
            let pond_dist = pond.as_ref().map_or(f32::INFINITY, |p| p.distance(x, y));
            let forest_edge = x < left_belt || span - x < right_belt;
            let copse = first_grove.distance(x, y) <= 1.0
                || second_grove.as_ref().is_some_and(|grove| grove.distance(x, y) <= 1.0);
            let guard_dist = guard.distance(x, y);
            let bunker_dist = if long && !split {
                landing_bunker.distance(x, y)
            } else {
                f32::INFINITY
            };
            let in_woods = row == 0
                || row == h - 1
                || ((forest_edge || copse)
                    && lateral.abs() > half_width + 1.0
                    && green_dist > 2.65
                    && tee_dist > 3.4
                    && pond_dist > 1.95
                    && guard_dist > 1.9
                    && bunker_dist > 1.35);
            let carry_line = t + mirror * lateral * 0.25 / (tee_y - cup_y);
            let rough_break = carries
                .iter()
                .any(|&at| (carry_line - at).abs() * (tee_y - cup_y) < 0.9);
            let split_island = lateral.abs() < (fork - 0.29).max(0.0) * 2.4;
            let on_fairway = lateral.abs() < half_width
                && y >= cup_y
                && y < tee_y - 1.6
                && !rough_break
                && !split_island;
            let in_water = pond_dist <= 1.0
                && (water_carry || lateral.abs() > 1.75)
                && green_dist > 1.55
                && tee_dist > 1.9;

            let shoulder_width = if narrow { 2.5 } else { 1.6 };
            let thick_shoulder = (half_width..half_width + shoulder_width).contains(&lateral.abs())
                && y >= cup_y
                && y < tee_y - 2.0
                && value(x * 0.35, y * 0.28, rough_seed) > 0.57;
            let hazard_fringe = pond_dist < 1.45 || guard_dist < 1.50 || bunker_dist < 1.45;

            let tile = if in_woods {
                '#'
            } else if tee_dist <= 1.0 {
                'T'
            } else if green_dist <= 1.0 {
                'G'
            } else if in_water {
                'W'
            } else if guard_dist <= 1.0 || (bunker_dist <= 1.0 && lateral.abs() > 1.2) {
                'S'
            } else if on_fairway {
                'F'
            } else if tee_dist > 1.8 && green_dist > 1.35 && (hazard_fringe || thick_shoulder) {
                'H'
            } else {
                'R'
            };
            surfaces.push(tile);

            // Long, shallow ridges rise out of the rough, with a low mound
            // through the landing area. Feather the tee and green into that
            // terrain before quantizing to tile levels.
            let mound = 0.65 * swell(t, landing_t, 0.20) * swell(lateral, mirror, half_width + 1.0);
            let hills = 3.3
                + 0.9 * sin(y * 0.23 + x * 0.21 + phase)
                + 0.55 * cos(y * 0.13 - x * 0.37 + phase)
                + 0.28 * (lateral.abs() - half_width).max(0.0)
                + mound;
            let grade = if green_crossfall {
                x - cup_x
            } else {
                y - cup_y
            };
            let green_grade = green_level + slope * grade.clamp(-4.0, 4.0) * 0.23;
            let mut elevation = mix(green_grade, hills, smooth((green_dist - 1.6) / 2.4));
            elevation = mix(3.5, elevation, smooth((tee_dist - 1.0) / 2.5));
            let level = if tile == 'W' {
                u8::from(pond_dist > 0.48)
            } else {
                elevation.round().clamp(2.0, 8.0) as u8
            };
            levels.push(char::from(b'0' + level));
        }
        surface.push(surfaces);
        height.push(levels);
    }

    let prefixes = [
        "Alder", "Birch", "Bramble", "Clover", "Fern", "Juniper", "Larkspur", "Maple",
    ];
    let suffix = if pond.is_some() {
        "Pool"
    } else if params.par == 3 {
        "Knoll"
    } else {
        "Glade"
    };
    let prefix = prefixes[(rng.next_u64() & 7) as usize];
    let wind_scale = if modifier == Some(Modifier::Breezy) { 1.65 } else { 1.0 };
    let wind = [rng.range(-0.65, 0.65) * wind_scale, rng.range(-0.65, 0.65) * wind_scale];
    // Guard the inside shoulder of the route. Keep a lane through the
    // fairway and leave the tee, green and forced carry clear.
    let mut trees = Vec::new();
    let mut planting = vec![(0.43, mirror, "oak")];
    if long {
        planting.push((0.69, -mirror, "pine"));
    }
    if wooded {
        planting.extend([(0.28, -mirror, "blossom"), (0.56, -mirror, "oak")]);
    }
    for (t, side, species) in planting {
        let row = mix(tee_y, cup_y, t).round() as usize;
        let shoulder = route_x(t) + side * width(t) * 0.82;
        let tile = |col: usize| surface[row].as_bytes()[col];
        let col = (1..w - 1).filter(|&col| {
            matches!(tile(col), b'F' | b'R' | b'H')
                && (col as f32 - route_x(t)).abs() >= 1.1
                && (col as f32 - shoulder).abs() <= 2.1
        }).min_by(|&a, &b| (a as f32 - shoulder).abs().total_cmp(&(b as f32 - shoulder).abs()));
        if let Some(col) = col {
            trees.push((col as f32 + 0.5, row as f32 + 0.5, species.into()));
        }
    }
    Ok(HoleFile {
        name: format!("{prefix} {suffix}"),
        par: params.par,
        tee: [tee_x as i64, tee_y as i64],
        cup: [cup_x as i64, cup_y as i64],
        surface,
        height,
        wind: Some(wind),
        green_speed: (modifier == Some(Modifier::FastGreens)).then_some(11.5),
        fairway_friction: (modifier == Some(Modifier::Soggy)).then_some(1.35),
        trees,
    })
}

struct Oval {
    x: f32,
    y: f32,
    rx: f32,
    ry: f32,
    skew: f32,
}

impl Oval {
    /// Squared distance in the oval's local coordinates; the rim is at 1.
    fn distance(&self, x: f32, y: f32) -> f32 {
        let dy = y - self.y;
        let u = (x - self.x - self.skew * dy) / self.rx;
        let v = dy / self.ry;
        u * u + v * v
    }
}

fn mix(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

fn smooth(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn swell(t: f32, center: f32, radius: f32) -> f32 {
    smooth(1.0 - (t - center).abs() / radius)
}

/// Catmull–Rom spline through four lateral waypoints. Duplicate the ends
/// for the one-sided tangents at the tee and green.
fn spline(points: [f32; 4], t: f32) -> f32 {
    let s = t * 3.0;
    let i = (s as usize).min(2);
    let u = s - i as f32;
    let p0 = points[i.saturating_sub(1)];
    let p1 = points[i];
    let p2 = points[i + 1];
    let p3 = points[(i + 2).min(3)];
    p1 + 0.5
        * u
        * (p2 - p0 + u * (2.0 * p0 - 5.0 * p1 + 4.0 * p2 - p3 + u * (3.0 * (p1 - p2) + p3 - p0)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Surface;

    #[test]
    fn modifiers_change_the_generated_hole_config() {
        let seed = 731;
        let params = Params::default();
        let file = |modifier| generate_route(seed, params, modifier).unwrap();
        let base = file(None);
        let hole = |modifier| file(Some(modifier)).validate("route").unwrap();
        let normal = base.validate("base").unwrap();
        let wind = hole(Modifier::Breezy).wind.unwrap();
        assert_eq!(wind, normal.wind.unwrap() * 1.65);
        assert_eq!(hole(Modifier::FastGreens).green_speed(), 11.5);
        let soggy = hole(Modifier::Soggy);
        assert_eq!(soggy.friction_scale(Surface::Fairway), 1.35);
        assert_eq!(soggy.friction_scale(Surface::Rough), 1.0);

        let tiles = |file: &HoleFile, tile| {
            file.surface.iter().flat_map(|row| row.bytes()).filter(|&c| c == tile).count()
        };
        let narrow = file(Some(Modifier::NarrowFairway));
        assert!(tiles(&narrow, b'F') < tiles(&base, b'F'));
        assert!(tiles(&narrow, b'H') > tiles(&base, b'H'));
        assert!(hole(Modifier::Wooded).trees().len() > normal.trees().len());
        assert_eq!(
            serde_json::to_value(file(Some(Modifier::GoldenHour))).unwrap(),
            serde_json::to_value(base).unwrap()
        );
    }

    #[test]
    fn seed_reproduces_editable_content_and_hole() {
        let params = Params {
            par: 5,
            size: Some((22, 72)),
            difficulty: 0.75,
        };
        let json = |seed| serde_json::to_string(&generate_file(seed, params).unwrap()).unwrap();
        let src = json(731);
        assert_eq!(src, json(731));
        assert_ne!(src, json(732));

        let direct = generate(731, params).unwrap();
        let loaded = Hole::parse("export.json", &src).unwrap();
        assert_eq!(direct.fingerprint(), loaded.fingerprint());
        assert_eq!(direct.tee, loaded.tee);
        assert_eq!(direct.cup, loaded.cup);
        assert_eq!(direct.wind, loaded.wind);
    }

    #[test]
    fn generated_holes_validate_across_sizes_and_difficulties() {
        for par in 3..=5 {
            for (size, difficulty) in [(None, 0.5), (Some((12, 18)), 1.0), (Some((32, 80)), 0.0)] {
                for seed in 0..64 {
                    let params = Params {
                        par,
                        size,
                        difficulty,
                    };
                    let file = generate_file(seed, params).unwrap();
                    let hole = file.validate("generated").unwrap();
                    assert_eq!(hole.par, par);
                    assert!(hole.h > hole.w);
                    assert!(hole.tee.y > hole.h as f32 * 0.75);
                    assert!(hole.cup.y <= hole.h as f32 * 0.25);
                    assert_eq!(hole.surface_at(hole.tee.x, hole.tee.y), Surface::Tee);
                    assert_eq!(hole.surface_at(hole.cup.x, hole.cup.y), Surface::Green);
                    let (_, gx, gy) = hole.ground_grad(hole.cup.x, hole.cup.y);
                    assert!(gx.abs() + gy.abs() <= 0.125, "seed {seed}, {params:?}");
                    for (row, tiles) in file.surface.iter().enumerate() {
                        for (col, tile) in tiles.bytes().enumerate() {
                            if tile == b'W' {
                                let level = (file.height[row].as_bytes()[col] - b'0') as f32;
                                assert!(level * crate::content::HEIGHT_STEP < hole.water_level);
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn unsupported_parameters_return_diagnostics() {
        let defaults = Params::default();
        for (params, field) in [
            (Params { par: 2, ..defaults }, "par"),
            (
                Params {
                    size: Some((30, 18)),
                    ..defaults
                },
                "size",
            ),
            (
                Params {
                    difficulty: f32::NAN,
                    ..defaults
                },
                "difficulty",
            ),
        ] {
            assert_eq!(generate(0, params).unwrap_err()[0].at, field);
        }
    }
}
