//! Tree placement and swept collision geometry shared by physics and rendering.

use crate::{Hole, Surface, V3, math, rng::Rng};
use serde::Serialize;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Species {
    Oak,
    Pine,
    Blossom,
    Bush,
}

impl Species {
    pub(crate) fn parse(name: &str) -> Option<Self> {
        Some(match name {
            "oak" => Self::Oak,
            "pine" => Self::Pine,
            "blossom" => Self::Blossom,
            "bush" => Self::Bush,
            _ => return None,
        })
    }

    pub fn sprites(self) -> &'static [&'static str] {
        match self {
            Self::Oak => &["oak_0", "oak_1", "oak_2"],
            Self::Pine => &["pine_0", "pine_1"],
            Self::Blossom => &["blossom_0"],
            Self::Bush => &["bush_0", "bush_1", "bush_2"],
        }
    }

    // Trunk radius, canopy radius, canopy bottom and top in world tiles.
    fn dimensions(self) -> (f32, f32, f32, f32) {
        match self {
            Self::Oak => (0.075, 0.47, 0.63, 2.08),
            Self::Pine => (0.055, 0.30, 0.36, 2.22),
            Self::Blossom => (0.075, 0.46, 0.63, 2.08),
            Self::Bush => (0.045, 0.24, 0.0, 0.53),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tree {
    pub base: V3,
    pub species: Species,
    pub sprite: &'static str,
    pub flip: bool,
}

impl Tree {
    pub(crate) fn trunk_radius(self) -> f32 {
        self.species.dimensions().0
    }

    pub fn top(self) -> f32 {
        self.base.z + self.species.dimensions().3
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TreeHit {
    Trunk,
    Canopy,
    Branches,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct Trees {
    pub(crate) all: Vec<Tree>,
    cells: Vec<Vec<usize>>,
    w: usize,
    h: usize,
}

impl Trees {
    pub(crate) fn place(hole: &Hole, authored: &[(f32, f32, Species)], seed: u64) -> Self {
        let mut rng = Rng::new(seed);
        let mut trees = Self {
            all: Vec::new(),
            cells: vec![Vec::new(); hole.w * hole.h],
            w: hole.w,
            h: hole.h,
        };
        let mut add = |x, y, species: Species, rng: &mut Rng| {
            let sprites = species.sprites();
            let sprite = sprites[(rng.next_f32() * sprites.len() as f32) as usize];
            let tree = Tree {
                base: hole.on_ground(x, y),
                species,
                sprite,
                flip: rng.next_f32() < 0.5,
            };
            let radius = species.dimensions().1;
            let id = trees.all.len();
            trees.all.push(tree);
            let (x0, x1, y0, y1) = trees.cells_in(x - radius, x + radius, y - radius, y + radius);
            for j in y0..=y1 {
                for i in x0..=x1 {
                    trees.cells[j * trees.w + i].push(id);
                }
            }
        };

        for j in 0..hole.h {
            for i in 0..hole.w {
                if hole.surface(i, j) != Surface::OutOfBounds {
                    continue;
                }
                let (x, y) = (i as f32 + 0.5, j as f32 + 0.5);
                if j == hole.h - 1 {
                    if rng.next_f32() < 0.3 {
                        add(
                            x + rng.range(-0.25, 0.25),
                            y + rng.range(-0.25, 0.25),
                            Species::Bush,
                            &mut rng,
                        );
                    }
                    continue;
                }
                let count = if rng.next_f32() < 0.3 { 2 } else { 1 };
                for _ in 0..count {
                    if rng.next_f32() < 0.85 {
                        let r = rng.next_f32();
                        let species = if r < 0.60 {
                            Species::Oak
                        } else if r < 0.93 {
                            Species::Pine
                        } else {
                            Species::Blossom
                        };
                        add(
                            x + rng.range(-0.3, 0.3),
                            y + rng.range(-0.3, 0.3),
                            species,
                            &mut rng,
                        );
                    }
                }
            }
        }
        for &(x, y, species) in authored {
            add(x, y, species, &mut rng);
        }
        trees
    }

    fn cells_in(&self, x0: f32, x1: f32, y0: f32, y1: f32) -> (usize, usize, usize, usize) {
        let x = |v: f32| (v as usize).min(self.w - 1);
        let y = |v: f32| (v as usize).min(self.h - 1);
        (x(x0), x(x1), y(y0), y(y1))
    }

    pub(crate) fn under_trunk(&self, p: V3) -> bool {
        self.under_tree(p, |tree| tree.species.dimensions().0)
    }

    pub(crate) fn under_canopy(&self, p: V3) -> bool {
        self.under_tree(p, |tree| tree.species.dimensions().1)
    }

    fn under_tree(&self, p: V3, radius: impl Fn(Tree) -> f32) -> bool {
        let (x, _, y, _) = self.cells_in(p.x, p.x, p.y, p.y);
        self.cells[y * self.w + x].iter().any(|&id| {
            let tree = self.all[id];
            p.dist_xy(tree.base) <= radius(tree)
        })
    }

    pub(crate) fn ceiling(&self, p: V3) -> Option<f32> {
        let (x, _, y, _) = self.cells_in(p.x, p.x, p.y, p.y);
        self.cells[y * self.w + x]
            .iter()
            .filter_map(|&id| {
                let tree = self.all[id];
                let (_, radius, bottom, _) = tree.species.dimensions();
                let ceiling = tree.base.z + bottom - p.z;
                (ceiling > 0.0 && p.dist_xy(tree.base) < radius).then_some(ceiling)
            })
            .min_by(f32::total_cmp)
    }

    pub(crate) fn hit(&self, from: V3, to: V3) -> Option<(f32, TreeHit, Tree)> {
        let (x0, x1, y0, y1) = self.cells_in(
            from.x.min(to.x),
            from.x.max(to.x),
            from.y.min(to.y),
            from.y.max(to.y),
        );
        let delta = to - from;
        let mut best = None;
        for j in y0..=y1 {
            for i in x0..=x1 {
                for &id in &self.cells[j * self.w + i] {
                    let tree = self.all[id];
                    let (trunk, canopy, bottom, top) = tree.species.dimensions();
                    let offset = from - tree.base;
                    for (kind, r, low) in [
                        (TreeHit::Trunk, trunk, -0.04),
                        (TreeHit::Canopy, canopy, bottom),
                    ] {
                        if let Some(t) = enter(offset, delta, r, low, top, kind)
                            && best.is_none_or(|(old, old_kind, _)| {
                                t < old
                                    || (t == old
                                        && kind == TreeHit::Trunk
                                        && old_kind == TreeHit::Canopy)
                            })
                        {
                            best = Some((t, kind, tree));
                        }
                    }
                }
            }
        }
        best
    }
}

/// Intersect horizontal cylinder and vertical slab intervals along one tick.
/// A canopy only checks on entry, so staying inside it costs speed once.
fn enter(p: V3, d: V3, radius: f32, bottom: f32, top: f32, kind: TreeHit) -> Option<f32> {
    let r2 = radius * radius;
    let c = p.x * p.x + p.y * p.y - r2;
    let b = p.x * d.x + p.y * d.y;
    let a = d.x * d.x + d.y * d.y;
    if p.z >= bottom && p.z <= top && c <= 0.0 {
        return (kind == TreeHit::Trunk && b < 0.0).then_some(0.0);
    }
    let (mut near, mut far) = (0.0_f32, 1.0_f32);
    if a > 0.0 {
        let discriminant = b * b - a * c;
        if discriminant < 0.0 {
            return None;
        }
        let root = math::sqrt(discriminant);
        near = near.max((-b - root) / a);
        far = far.min((-b + root) / a);
    } else if c > 0.0 {
        return None;
    }
    if d.z != 0.0 {
        let a = (bottom - p.z) / d.z;
        let b = (top - p.z) / d.z;
        near = near.max(a.min(b));
        far = far.min(a.max(b));
    } else if !(bottom..=top).contains(&p.z) {
        return None;
    }
    (near <= far).then_some(near)
}
