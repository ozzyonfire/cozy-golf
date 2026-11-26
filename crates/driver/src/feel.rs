//! Repeatable, headless measurements of the stock bag on controlled lies.

use crate::{Args, load_clubs, print_json};
use golf_sim::{
    Club, Event, Hole, Phase, ShotType, Spin, Surface, Swing, V3, World,
    meter::{FALL_SECS, Window},
    trees::TreeHit,
    world::{CUP_MAX_ROLL_SPEED, SEEDED_WIND_MAX},
};
use golf_view::YARDS_PER_UNIT as YD;
use serde::Serialize;
use serde_json::json;

const WIDTH: usize = 72;
const HEIGHT: usize = 17;
const GRID_STEPS: i32 = 10;
/// Errors a player makes with taps: one native pixel of target placement at
/// putting zoom is a few degrees at 3–5 yd, and the power tap lands within
/// about ±45 ms of the notch on the 1.8 s sweep.
const PUTT_AIM_ERROR_DEG: f32 = 3.0;
const PUTT_POWER_ERROR: f32 = 0.025;

fn fixture(
    clubs: &[Club],
    surface: impl Fn(usize, usize) -> char,
    height: impl Fn(usize, usize) -> char,
    trees: &[(f32, f32, &str)],
    seed: u64,
) -> World {
    let grid = |at: &dyn Fn(usize, usize) -> char| {
        (0..HEIGHT)
            .map(|y| (0..WIDTH).map(|x| at(x, y)).collect::<String>())
            .collect::<Vec<_>>()
    };
    let data = json!({
        "name": "Calibration", "par": 4, "tee": [0, 0], "cup": [70, 15],
        "surface": grid(&|x, y| match (x, y) {
            (0, 0) => 'T',
            (70, 15) => 'G',
            _ => surface(x, y),
        }),
        "height": grid(&height), "trees": trees, "green_speed": 10,
    });
    let hole =
        Hole::parse("calibration.json", &data.to_string()).expect("valid calibration fixture");
    let mut world = World::new(hole, clubs.to_vec(), seed);
    world.wind = V3::ZERO;
    place(&mut world, 2.5, 8.5);
    world
}

fn place(world: &mut World, x: f32, y: f32) {
    world.ball.pos = world.hole.on_ground(x, y);
    world.last_rest = world.ball.pos;
}

fn swing(club: &str) -> Swing {
    Swing {
        club: club.into(),
        aim_deg: 0.0,
        power: 1.0,
        accuracy: 0.0,
        spin: Spin::NONE,
        shot_type: ShotType::Normal,
    }
}

#[derive(Serialize)]
struct Flight {
    carry_yd: f32,
    roll_yd: f32,
    total_yd: f32,
    apex_yd: f32,
    roll_pct: Option<f32>,
}

fn flight(world: &World, swing: &Swing) -> Flight {
    let sim = world.simulate(swing);
    assert_eq!(sim.end.phase, Phase::Aiming);
    let start = world.ball.pos;
    let contact = sim
        .events
        .iter()
        .find_map(|event| match event {
            Event::Bounce { at, .. } => Some(*at),
            _ => None,
        })
        .unwrap_or(start);
    let carry_yd = (contact.x - start.x) * YD;
    // Signed downrange displacement after first bounce, including hops.
    let roll_yd = (sim.end.ball.pos.x - contact.x) * YD;
    Flight {
        carry_yd,
        roll_yd,
        total_yd: carry_yd + roll_yd,
        apex_yd: sim
            .path
            .iter()
            .map(|p| (p.pos.z - start.z) * YD)
            .fold(0.0, f32::max),
        roll_pct: (carry_yd > 0.0).then(|| 100.0 * roll_yd / carry_yd),
    }
}

#[derive(Serialize)]
struct Putt {
    distance_yd: f32,
    power_for: f32,
    makes: usize,
    trials: usize,
    make_pct: f32,
    finish_past_cup_yd: f32,
}

fn putts(green: &World, distance_yd: f32) -> Putt {
    let mut world = green.clone();
    let origin = world.ball.pos;
    let distance = distance_yd / YD;
    world.hole.cup = world.hole.on_ground(origin.x + distance, origin.y);
    let mut putt = swing("putter");
    let power_for = world.power_for(&putt.club, 0.0, distance, Spin::NONE, ShotType::Normal);
    let mut makes = 0;
    for aim in -GRID_STEPS..=GRID_STEPS {
        for power in -GRID_STEPS..=GRID_STEPS {
            putt.aim_deg = PUTT_AIM_ERROR_DEG * aim as f32 / GRID_STEPS as f32;
            putt.power = power_for + PUTT_POWER_ERROR * power as f32 / GRID_STEPS as f32;
            makes += usize::from(world.simulate(&putt).end.phase == Phase::Holed);
        }
    }
    // Move the cup out of the way to see the natural finish of the same strike.
    putt.aim_deg = 0.0;
    putt.power = power_for;
    let finish_past_cup_yd = (green.simulate(&putt).end.ball.pos.x - world.hole.cup.x) * YD;
    let trials = ((2 * GRID_STEPS + 1) * (2 * GRID_STEPS + 1)) as usize;
    Putt {
        distance_yd,
        power_for,
        makes,
        trials,
        make_pct: 100.0 * makes as f32 / trials as f32,
        finish_past_cup_yd,
    }
}

fn rolling_distance(world: &World, speed: f32) -> f32 {
    let mut world = world.clone();
    let start = world.ball.pos;
    world.phase = Phase::Moving;
    world.ball.vel = V3::new(speed, 0.0, 0.0);
    while world.phase == Phase::Moving {
        world.step(None);
    }
    (world.ball.pos.x - start.x) * YD
}

#[derive(Serialize)]
struct TreeSample {
    seed: u64,
    retained_pct: f32,
    finish_from_contact_yd: f32,
    finish_downrange_yd: f32,
}

fn tree_sample(mut world: World, kind: TreeHit, speed: f32) -> TreeSample {
    let seed = world.seed;
    // Controlled horizontal entry, at trunk or crown height.
    let (y, z) = if kind == TreeHit::Trunk {
        (8.5, 0.18)
    } else {
        (8.75, 1.35)
    };
    world.ball.pos = V3::new(4.50, y, z);
    world.ball.vel = V3::new(speed, 0.0, 0.0);
    world.ball.airborne = true;
    world.phase = Phase::Moving;
    let (contact, retained_pct) = loop {
        assert_eq!(world.phase, Phase::Moving, "missed calibration tree");
        let before = world.ball.vel.len();
        let events = world.step(None);
        if let Some(Event::Tree { kind: hit, at }) =
            events.iter().find(|e| matches!(e, Event::Tree { .. }))
        {
            assert_eq!(*hit, kind);
            break (*at, 100.0 * world.ball.vel.len() / before);
        }
    };
    while world.phase == Phase::Moving {
        world.step(None);
    }
    TreeSample {
        seed,
        retained_pct,
        finish_from_contact_yd: world.ball.pos.dist_xy(contact) * YD,
        finish_downrange_yd: (world.ball.pos.x - contact.x) * YD,
    }
}

pub(super) fn run(args: &Args) -> Result<(), String> {
    let clubs = load_clubs(args)?;
    for id in ["putter", "driver", "mid_iron", "sand_wedge"] {
        if !clubs.iter().any(|club| club.id == id) {
            return Err(format!("feel requires club '{id}'"));
        }
    }
    let report = measure(&clubs);
    print_json(&report);
    Ok(())
}

fn measure(clubs: &[Club]) -> serde_json::Value {
    let flat = |_, _| '0';
    let fairway = fixture(clubs, |_, _| 'F', flat, &[], 1);
    let mut green_landing = fixture(clubs, |x, _| if x < 3 { 'F' } else { 'G' }, flat, &[], 1);
    place(&mut green_landing, 2.64, 8.5);
    assert_eq!(green_landing.surface(), Surface::Fairway);
    let green = fixture(clubs, |_, _| 'G', flat, &[], 1);
    let mut flights = Vec::new();
    eprintln!("FLIGHT  carry / roll / total / apex (yd) / roll %");
    for club in clubs {
        for shot in ShotType::ALL {
            if shot.for_loft(club.launch_deg) != shot {
                continue;
            }
            let mut shot_swing = Swing {
                shot_type: shot,
                ..swing(&club.id)
            };
            for (label, world, top) in [
                ("fairway", &fairway, 0.0),
                ("green", &green_landing, 0.0),
                ("green_backspin", &green_landing, -1.0),
                ("fairway_topspin", &fairway, 1.0),
            ] {
                if club.launch_deg == 0.0 && label != "fairway" {
                    continue;
                }
                shot_swing.spin.top = top;
                let m = flight(world, &shot_swing);
                if label.starts_with("green") {
                    let start = world.ball.pos;
                    assert_eq!(
                        world.hole.surface_at(start.x + m.carry_yd / YD, start.y),
                        Surface::Green
                    );
                }
                let pct = m.roll_pct.map_or_else(|| "—".into(), |p| format!("{p:.1}"));
                eprintln!(
                    "  {:10} {shot:?} {label:16} {:.2} / {:.2} / {:.2} / {:.2} / {pct}",
                    club.id, m.carry_yd, m.roll_yd, m.total_yd, m.apex_yd,
                );
                flights
                    .push(json!({"club": club.id, "shot": shot, "condition": label, "metrics": m}));
            }
        }
    }

    // Median of the same seeded magnitude range World::new uses (0..1.5).
    let typical_wind = SEEDED_WIND_MAX * 0.5;
    let mut wind = Vec::new();
    eprintln!("WIND  landing drift / carry change (yd), magnitude {typical_wind}");
    for club in ["mid_iron", "driver"] {
        let shot = swing(club);
        let calm = fairway.simulate(&shot).contact().unwrap();
        for (direction, x, y) in [("cross", 0.0, 1.0), ("head", -1.0, 0.0), ("tail", 1.0, 0.0)] {
            let mut world = fairway.clone();
            world.wind = V3::new(x, y, 0.0) * typical_wind;
            let landing = world.simulate(&shot).contact().unwrap();
            let drift = (landing.y - calm.y) * YD;
            let carry = (landing.x - calm.x) * YD;
            eprintln!("  {club:10} {direction:5} {drift:+.2} / {carry:+.2}");
            wind.push(json!({"club": club, "direction": direction, "lateral_yd": drift, "carry_change_yd": carry}));
        }
    }

    // Full side spin with a pure strike: how far a draw or fade bends.
    let mut shaping = Vec::new();
    eprintln!("SHAPE  full side spin, lateral at landing / at rest (yd)");
    for club in ["wedge", "mid_iron", "iron", "driver"] {
        let mut shot = swing(club);
        shot.spin = Spin { top: 0.0, side: 1.0 };
        let sim = fairway.simulate(&shot);
        let start = fairway.ball.pos;
        let landing = (sim.contact().unwrap().y - start.y) * YD;
        let rest = (sim.end.ball.pos.y - start.y) * YD;
        eprintln!("  {club:10} {landing:+.2} / {rest:+.2}");
        shaping.push(json!({"club": club, "landing_yd": landing, "rest_yd": rest}));
    }

    let short_iron = fairway.club("mid_iron").unwrap();
    let sand_wedge = fairway.club("sand_wedge").unwrap();
    let downhill = fixture(
        clubs,
        |_, _| 'F',
        |x, _| if x < 3 { '2' } else { '0' },
        &[],
        1,
    );
    let stance = downhill.stance(short_iron.launch_deg, 0.0, ShotType::Normal);
    let mut windows = Vec::new();
    eprintln!("METER  pure / full zone (ms), both sides combined");
    for (name, window) in [
        ("standard", Window::STANDARD),
        (
            "second_cut",
            Surface::SecondCut.lie(short_iron.launch_deg).window,
        ),
        ("rough", Surface::Rough.lie(short_iron.launch_deg).window),
        (
            "thick_rough",
            Surface::ThickRough.lie(short_iron.launch_deg).window,
        ),
        (
            "sand_8_iron",
            Surface::Sand.lie(short_iron.launch_deg).window,
        ),
        (
            "sand_wedge",
            Surface::Sand.lie(sand_wedge.launch_deg).window,
        ),
        ("downhill", stance.lie.window),
    ] {
        let ms = |half_width| 2.0 * half_width * FALL_SECS * 1000.0;
        eprintln!(
            "  {name:12} {:.1} / {:.1}",
            ms(window.sweet),
            ms(window.zone)
        );
        windows.push(json!({"lie": name, "pure_ms": ms(window.sweet), "zone_ms": ms(window.zone)}));
    }

    let mut misses = Vec::new();
    eprintln!("METER MISS  signed lateral at first bounce / finish (yd)");
    for club in ["mid_iron", "driver"] {
        for accuracy in [-1.0, -0.5, -0.25, 0.25, 0.5, 1.0] {
            let sim = fairway.simulate(&Swing {
                accuracy,
                ..swing(club)
            });
            let origin = fairway.ball.pos.y;
            let landing = (sim.contact().unwrap().y - origin) * YD;
            let finish = (sim.end.ball.pos.y - origin) * YD;
            eprintln!("  {club:10} {accuracy:+.2} {landing:+.2} / {finish:+.2}");
            misses.push(json!({"club": club, "accuracy": accuracy, "landing_yd": landing, "finish_yd": finish}));
        }
    }

    eprintln!(
        "PUTTING  make % / natural finish past cup (yd), 21×21 grid, ±3° aim, ±0.025 power"
    );
    let putting: Vec<_> = [1.0, 2.0, 3.0, 5.0, 8.0]
        .into_iter()
        .map(|distance| {
            let m = putts(&green, distance);
            eprintln!(
                "  {distance:.0} yd  {:5.1}% ({}/{}) / {:+.2}",
                m.make_pct, m.makes, m.trials, m.finish_past_cup_yd
            );
            m
        })
        .collect();
    // A bilinear patch with a mean side grade of 2.5% along the 5 yd line.
    let mut slope = fixture(
        clubs,
        |_, _| 'G',
        |x, y| {
            if x >= 4 && y >= 9 { '1' } else { '0' }
        },
        &[],
        1,
    );
    place(&mut slope, 3.15, 9.02);
    let mut putt = swing("putter");
    let origin = slope.ball.pos;
    let distant_cup = slope.hole.cup;
    slope.hole.cup = slope.hole.on_ground(origin.x + 0.5, origin.y);
    putt.power = slope.power_for(&putt.club, 0.0, 0.5, Spin::NONE, ShotType::Normal);
    slope.hole.cup = distant_cup;
    let (_, _, side_grade) = slope.hole.ground_grad(origin.x + 0.25, origin.y);
    let sim = slope.simulate(&putt);
    let break_at_cup = sim
        .path
        .windows(2)
        .find_map(|p| {
            let (a, b) = (p[0].pos, p[1].pos);
            let x = origin.x + 0.5;
            (a.x < x && b.x >= x).then(|| a.y + (b.y - a.y) * (x - a.x) / (b.x - a.x))
        })
        .unwrap_or(sim.end.ball.pos.y);
    let break_yd = (break_at_cup - origin.y).abs() * YD;
    let lip_out_yd = rolling_distance(&green, CUP_MAX_ROLL_SPEED);
    eprintln!(
        "  5 yd break at {:.2}% mean side grade  {break_yd:.3} yd",
        100.0 * side_grade
    );
    eprintln!("  Lip-out threshold (free roll from cup)  {lip_out_yd:.2} yd");

    let mut lies = Vec::new();
    eprintln!("LIES  carry (yd) / % of fairway");
    for club in ["mid_iron", "driver", "sand_wedge"] {
        let shot = swing(club);
        let base = flight(&fairway, &shot).carry_yd;
        for (surface, ch, x) in [
            (Surface::Fairway, 'F', 2.5),
            (Surface::SecondCut, 'R', 2.78),
            (Surface::Rough, 'R', 2.5),
            (Surface::ThickRough, 'H', 2.5),
            (Surface::Sand, 'S', 2.5),
        ] {
            if club == "sand_wedge" && !matches!(surface, Surface::Fairway | Surface::Sand) {
                continue;
            }
            let mut world = fixture(
                clubs,
                |i, _| {
                    if i == 2 || (surface != Surface::SecondCut && i == 3) {
                        ch
                    } else {
                        'F'
                    }
                },
                flat,
                &[],
                1,
            );
            place(&mut world, x, 8.5);
            assert_eq!(world.surface(), surface);
            let carry = flight(&world, &shot).carry_yd;
            let pct = 100.0 * carry / base;
            eprintln!("  {club:10} {surface:?} {carry:.2} / {pct:.1}%");
            lies.push(json!({"club": club, "lie": surface, "carry_yd": carry, "fairway_pct": pct}));
        }
    }

    let mut trees = Vec::new();
    eprintln!("TREES  seed 1–4, retained % / finish distance from contact (yd)");
    for kind in [TreeHit::Trunk, TreeHit::Canopy] {
        for speed in [6.0, 12.0, 18.0] {
            let samples: Vec<_> = (1..=4)
                .map(|seed| {
                    tree_sample(
                        fixture(clubs, |_, _| 'F', flat, &[(5.0, 8.5, "oak")], seed),
                        kind,
                        speed,
                    )
                })
                .collect();
            let values: Vec<_> = samples
                .iter()
                .map(|s| format!("{:.1}%/{:.2}", s.retained_pct, s.finish_from_contact_yd))
                .collect();
            eprintln!("  {kind:?} {speed:2.0} tiles/s  {}", values.join("  "));
            trees.push(
                json!({"kind": kind, "entry_speed_tiles_per_sec": speed, "samples": samples}),
            );
        }
    }

    json!({
        "flight": flights, "shaping": shaping, "wind": {"typical_magnitude": typical_wind, "samples": wind},
        "meter": {"windows": windows, "downhill_grade_deg": stance.slope.along_deg, "misses": misses},
        "putting": {"green_speed": 10, "grid_steps_per_axis": GRID_STEPS * 2 + 1,
            "max_aim_error_deg": PUTT_AIM_ERROR_DEG, "max_power_error": PUTT_POWER_ERROR,
            "distances": putting, "side_grade_pct": side_grade * 100.0,
            "break_5yd": break_yd, "lip_out_threshold_yd": lip_out_yd},
        "lies": lies, "trees": trees,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stock_bag_stays_in_the_calibrated_ranges() {
        let clubs =
            golf_sim::parse_clubs("clubs.json", include_str!("../../../content/clubs.json"))
                .unwrap();
        let report = measure(&clubs);
        let number = |value: &serde_json::Value| value.as_f64().unwrap();
        let range = |label: &str, value: &serde_json::Value, lo: f64, hi: f64| {
            let value = number(value);
            assert!(
                (lo..=hi).contains(&value),
                "{label}: {value:.3} outside {lo}–{hi}"
            );
        };

        let flights = report["flight"].as_array().unwrap();
        for club in clubs.iter().filter(|club| club.launch_deg > 0.0) {
            let flight = |condition| {
                &flights
                    .iter()
                    .find(|row| {
                        row["club"] == club.id
                            && row["shot"] == "normal"
                            && row["condition"] == condition
                    })
                    .unwrap()["metrics"]
            };
            let (lo, hi) = match club.id.as_str() {
                "driver" | "3_wood" => (18.0, 28.0),
                "iron" | "mid_iron" => (12.0, 20.0),
                _ => (5.0, 12.0),
            };
            range(&club.id, &flight("fairway")["roll_pct"], lo, hi);
            let added_roll = number(&flight("fairway_topspin")["roll_yd"])
                - number(&flight("fairway")["roll_yd"]);
            assert!(
                (0.2..=6.0).contains(&added_roll),
                "{} added {added_roll} yd",
                club.id
            );
            if club.launch_deg >= 40.0 {
                range(&club.id, &flight("green_backspin")["roll_yd"], -3.0, 0.0);
            }
            if club.id == "mid_iron" {
                range("8-iron on green", &flight("green")["roll_yd"], 3.0, 6.0);
            }
        }

        let wind = report["wind"]["samples"].as_array().unwrap();
        for (club, lo, hi) in [("mid_iron", 2.0, 5.0), ("driver", 5.0, 10.0)] {
            let sample = |direction: &str| {
                wind.iter()
                    .find(|row| row["club"] == club && row["direction"] == direction)
                    .unwrap()
            };
            range(club, &sample("cross")["lateral_yd"], lo, hi);
            let head = number(&sample("head")["carry_change_yd"]);
            let tail = number(&sample("tail")["carry_change_yd"]);
            assert!(
                -head > tail && tail > 0.0,
                "{club}: head {head} yd, tail {tail} yd"
            );
        }

        for row in report["meter"]["windows"].as_array().unwrap() {
            let lie = row["lie"].as_str().unwrap();
            let (lo, hi) = match lie {
                "standard" => (90.0, 110.0),
                "rough" => (70.0, 85.0),
                "thick_rough" => (55.0, 70.0),
                _ => continue,
            };
            range(lie, &row["pure_ms"], lo, hi);
        }
        let misses = report["meter"]["misses"].as_array().unwrap();
        let miss = |club, accuracy| {
            &misses
                .iter()
                .find(|row| row["club"] == club && row["accuracy"] == accuracy)
                .unwrap()["finish_yd"]
        };
        range("8-iron near miss", miss("mid_iron", 0.25), 1.0, 5.0);
        range("driver full miss", miss("driver", 1.0), 12.0, 25.0);

        let shaping = report["shaping"].as_array().unwrap();
        for (row, (lo, hi)) in shaping.iter().zip([(4.0, 10.0), (5.0, 11.0), (7.0, 13.0), (13.0, 22.0)]) {
            range("full side spin at rest", &row["rest_yd"], lo, hi);
        }
        assert!(number(&shaping[3]["landing_yd"]) > number(&shaping[0]["landing_yd"]));

        let putting = &report["putting"];
        let mut previous = 100.0;
        for (row, (lo, hi)) in putting["distances"].as_array().unwrap().iter().zip([
            (95.0, 100.0),
            (88.0, 100.0),
            (65.0, 88.0),
            (35.0, 58.0),
            (15.0, 35.0),
        ]) {
            range("putting make %", &row["make_pct"], lo, hi);
            let makes = number(&row["make_pct"]);
            assert!(makes <= previous);
            previous = makes;
            range("putting pace", &row["finish_past_cup_yd"], 0.3, 0.5);
        }
        range("break at 5 yd", &putting["break_5yd"], 0.1, 0.4);
        range(
            "lip-out threshold",
            &putting["lip_out_threshold_yd"],
            1.0,
            2.5,
        );

        let mut green = fixture(&clubs, |_, _| 'G', |_, _| '0', &[], 1);
        let origin = green.ball.pos;
        green.hole.cup = green.hole.on_ground(origin.x + 0.5, origin.y);
        let mut putt = swing("putter");
        putt.power = green.power_for(&putt.club, 0.0, 0.5, Spin::NONE, ShotType::Normal);
        assert_eq!(green.simulate(&putt).end.phase, Phase::Holed);
        putt.power = green.power_for(&putt.club, 0.0, 0.72, Spin::NONE, ShotType::Normal);
        let fast = green.simulate(&putt).end;
        assert_eq!(fast.phase, Phase::Aiming);
        assert!(fast.ball.pos.x > green.hole.cup.x);

        for row in report["lies"].as_array().unwrap() {
            let lie = row["lie"].as_str().unwrap();
            let (lo, hi) = match (lie, row["club"].as_str().unwrap()) {
                ("rough", _) => (82.0, 88.0),
                ("thick_rough", _) => (67.0, 73.0),
                ("sand", "sand_wedge") => (80.0, 90.0),
                ("sand", _) => (40.0, 65.0),
                _ => continue,
            };
            range(lie, &row["fairway_pct"], lo, hi);
        }

        for row in report["trees"].as_array().unwrap() {
            let kind = row["kind"].as_str().unwrap();
            let hi = if kind == "trunk" { 3.0 } else { 7.0 };
            for sample in row["samples"].as_array().unwrap() {
                range(kind, &sample["finish_from_contact_yd"], 0.0, hi);
            }
        }
    }
}
