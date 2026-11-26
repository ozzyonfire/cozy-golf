use golf_sim::{Event, Phase, Surface, Swing, V3, World};
use serde::Serialize;

#[derive(Serialize, Clone)]
pub struct Candidate {
    pub swing: Swing,
    score: f32,
    holed: bool,
    penalty: bool,
    rest: V3,
    surface: Surface,
    dist_to_cup: f32,
}

pub fn search(world: &World, clubs: &[String]) -> Vec<Candidate> {
    let base = world.aim_to_cup_deg();
    let on_green = matches!(world.surface(), Surface::Green | Surface::Fringe);
    let mut out = Vec::new();
    for club in clubs {
        let putting = on_green && world.club(club).is_some_and(|c| c.launch_deg == 0.0);
        // A short putt may take less than a tenth of the meter. Keep the
        // broad search for full swings and give putting a finer power grid.
        let power_divisions = if putting { 100 } else { 20 };
        for k in -30..=30 {
            for p in 1..=power_divisions {
                let swing = Swing {
                    club: club.clone(),
                    aim_deg: base + k as f32 * 1.5,
                    power: p as f32 / power_divisions as f32,
                    accuracy: 0.0,
                    spin: golf_sim::Spin::NONE,
                    shot_type: golf_sim::ShotType::Normal,
                };
                let sim = world.simulate(&swing);
                let end = &sim.end;
                let holed = end.phase == Phase::Holed;
                let penalty = sim
                    .events
                    .iter()
                    .any(|e| matches!(e, Event::Penalty { .. }));
                let dist = end.ball.pos.dist_xy(end.hole.cup);
                let rest = end.ball.pos;
                let surface = end.hole.surface_at(rest.x, rest.y);
                let score = if holed {
                    -1.0
                } else if penalty {
                    1000.0 + dist
                } else {
                    dist + if surface == Surface::Green { 0.0 } else { 0.5 }
                };
                out.push(Candidate {
                    swing,
                    score,
                    holed,
                    penalty,
                    rest,
                    surface,
                    dist_to_cup: dist,
                });
            }
        }
    }
    // Among equivalent shots, choose the club suited to the lie and keep
    // the aim close to the pin. An explicit --club still searches that club.
    let preference = |c: &Candidate| match c.swing.club.as_str() {
        "putter" if on_green => 0,
        "wedge" if !on_green && world.strokes > 0 => 0,
        "putter" => 2,
        _ => 1,
    };
    out.sort_by(|a, b| {
        a.score
            .total_cmp(&b.score)
            .then_with(|| preference(a).cmp(&preference(b)))
            .then_with(|| {
                (a.swing.aim_deg - base)
                    .abs()
                    .total_cmp(&(b.swing.aim_deg - base).abs())
            })
    });
    out
}
