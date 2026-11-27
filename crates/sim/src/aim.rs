//! Shared aiming decisions and a sampled target envelope.

use crate::{Club, Phase, ShotType, Spin, Surface, Swing, V3, World, math};
use serde::Serialize;

#[derive(Clone, Copy, Debug, PartialEq, Serialize, serde::Deserialize)]
pub struct Target {
    pub aim_deg: f32,
    pub distance: f32,
}

impl Target {
    pub fn cup(world: &World) -> Self {
        Self {
            aim_deg: world.aim_to_cup_deg(),
            distance: world.ball.pos.dist_xy(world.hole.cup),
        }
    }
}

/// Use the nominally weakest club whose simulated reach covers the target.
/// If no club reaches, use the one that gets farthest with rollout. Normal
/// selects putting clubs on the green and nearby fringe.
pub fn auto_club(world: &World, target: Target, spin: Spin, shot_type: ShotType) -> Option<usize> {
    let surface = world.surface();
    let putting = shot_type == ShotType::Normal
        && (surface == Surface::Green || (surface == Surface::Fringe && target.distance <= 3.5));
    let matches = |loft| (loft == 0.0) == putting && shot_type.for_loft(loft) == shot_type;
    let has_matching_club = world
        .clubs
        .iter()
        .any(|club| matches(club.launch_deg));
    if !has_matching_club && shot_type != ShotType::Normal {
        return auto_club(world, target, spin, ShotType::Normal);
    }
    // Try clubs from weakest to strongest by nominal strength, so trees,
    // water or out of bounds along the line can't reorder the bag.
    let mut order: Vec<usize> = (0..world.clubs.len())
        .filter(|&i| !has_matching_club || matches(world.clubs[i].launch_deg))
        .collect();
    order.sort_by(|&a, &b| strength(&world.clubs[a]).total_cmp(&strength(&world.clubs[b])));

    let mut strongest = None;
    for index in order {
        let club = &world.clubs[index];
        let mut swing = Swing {
            club: club.id.clone(),
            aim_deg: target.aim_deg,
            power: 1.0,
            accuracy: 0.0,
            spin,
            shot_type,
        };
        let Some((reach, blocked)) = world.probe_blocked(&swing) else { continue };
        if reach >= target.distance {
            return Some(index);
        }
        if blocked {
            // Something cut the full swing short. The club still fits if an
            // easier swing gets to the target cleanly (over or short of it).
            swing.power = world.power_for(&club.id, target.aim_deg, target.distance, spin, shot_type);
            if let Some((reach, false)) = world.probe_blocked(&swing)
                && (reach - target.distance).abs() <= REACH_TOLERANCE
            {
                return Some(index);
            }
        }
        strongest = Some(index);
    }
    // Nothing reaches: take the strongest club so the player gets as far as
    // possible. Its preview ring shows how far that is.
    strongest
}

/// How close an eased swing must land to count as reaching a blocked target.
const REACH_TOLERANCE: f32 = 0.3;

/// Rough full-power carry used only to order clubs: v² · sin 2θ, with putters
/// ranked by speed alone.
fn strength(club: &Club) -> f32 {
    if club.launch_deg == 0.0 {
        return club.speed * club.speed;
    }
    club.speed * club.speed * math::sin(math::rad(2.0 * club.launch_deg))
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Dispersion {
    /// Rounded convex hull of the sampled aim points in ground coordinates.
    pub outline: Vec<V3>,
    /// Full world-space width across the aim and depth along it, in tiles.
    pub width: f32,
    pub depth: f32,
}

/// Sample a pure strike and near misses for the same intended power. The
/// accuracy samples use fixed timing errors, so tighter lie windows map the
/// same error to stronger hooks and slices.
pub fn dispersion(world: &World, swing: &Swing, pure_aim: V3) -> Option<Dispersion> {
    let club = world.club(&swing.club)?;
    if world.phase != Phase::Aiming || club.launch_deg == 0.0 {
        return None;
    }
    let window = world.stance(club.launch_deg, swing.aim_deg, swing.shot_type).lie.window;
    let mut points = vec![pure_aim];
    let mut sample = swing.clone();
    // Faster clubs are harder to control. Give them a wider timing sample
    // at the same lie, then let the real meter and launch resolve each miss.
    let speed_ratio = club.speed / 13.0;
    let timing = (speed_ratio * speed_ratio).clamp(0.72, 1.45);
    for cursor in [-0.104, -0.072, 0.0, 0.072, 0.104] {
        sample.accuracy = window.accuracy_at(cursor * timing);
        for power_error in [-0.035, 0.035] {
            sample.power = (swing.power + power_error).clamp(0.0, 1.0);
            if let Some((contact, _)) = world.probe_aim(&sample) {
                points.push(contact);
            }
        }
    }

    let angle = math::rad(swing.aim_deg);
    let along = V3::new(math::cos(angle), math::sin(angle), 0.0);
    let across = V3::new(-along.y, along.x, 0.0);
    let extent = |axis| {
        let (low, high) = points
            .iter()
            .map(|p| (*p - pure_aim).dot(axis))
            .fold((0.0_f32, 0.0_f32), |(low, high), d| {
                (low.min(d), high.max(d))
            });
        high - low
    };
    let width = extent(across);
    let depth = extent(along);
    let hull = convex_hull(points);
    (hull.len() >= 3).then(|| Dispersion {
        outline: round_corners(&hull),
        width,
        depth,
    })
}

fn round_corners(hull: &[V3]) -> Vec<V3> {
    let mut outline = Vec::with_capacity(hull.len() * 6);
    for (i, &corner) in hull.iter().enumerate() {
        let prev = hull[(i + hull.len() - 1) % hull.len()];
        let next = hull[(i + 1) % hull.len()];
        let start = corner + (prev - corner) * 0.4;
        let end = corner + (next - corner) * 0.4;
        // A quadratic corner stays within the sampled hull, including when
        // a tree or uneven lie puts the pure strike off-centre.
        for step in 0..=5 {
            let t = step as f32 / 5.0;
            let u = 1.0 - t;
            outline.push(start * (u * u) + corner * (2.0 * u * t) + end * (t * t));
        }
    }
    outline
}

fn convex_hull(mut points: Vec<V3>) -> Vec<V3> {
    points.sort_by(|a, b| a.x.total_cmp(&b.x).then(a.y.total_cmp(&b.y)));
    points.dedup();
    if points.len() < 3 {
        return points;
    }

    fn chain(points: impl Iterator<Item = V3>) -> Vec<V3> {
        let mut hull: Vec<V3> = Vec::new();
        for point in points {
            while hull.len() >= 2 {
                let last = hull[hull.len() - 1];
                let prev = hull[hull.len() - 2];
                if (last - prev).cross(point - last).z > 0.0 {
                    break;
                }
                hull.pop();
            }
            hull.push(point);
        }
        hull.pop();
        hull
    }

    let mut hull = chain(points.iter().copied());
    hull.extend(chain(points.into_iter().rev()));
    hull
}

/// AUTO picks the club once per shot. Moving the target keeps the club, and
/// choosing a club by hand clears the AUTO label until the next shot.
#[derive(Default)]
pub struct ClubSelection {
    index: usize,
    manual: bool,
}

impl ClubSelection {
    pub fn with_index(index: usize, auto: bool) -> Self {
        Self { index, manual: !auto }
    }

    pub fn index(&self) -> usize {
        self.index
    }

    pub fn is_auto(&self) -> bool {
        !self.manual
    }

    pub fn override_with(&mut self, index: usize) {
        self.index = index;
        self.manual = true;
    }

    pub fn reset(&mut self, world: &World, target: Target, spin: Spin, shot_type: ShotType) {
        self.manual = false;
        self.index = auto_club(world, target, spin, shot_type).unwrap_or(0);
    }
}
