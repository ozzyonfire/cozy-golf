use golf_sim::*;
use std::path::Path;

fn content_dir() -> &'static Path {
    Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../../content"))
}

fn clubs() -> Vec<Club> {
    let src = std::fs::read_to_string(content_dir().join("clubs.json")).unwrap();
    parse_clubs("clubs.json", &src).unwrap()
}

fn hole(name: &str) -> Hole {
    let src = std::fs::read_to_string(content_dir().join("holes").join(name)).unwrap();
    Hole::parse(name, &src).unwrap_or_else(|d| panic!("{d:#?}"))
}

#[test]
fn all_content_validates() {
    clubs();
    for entry in std::fs::read_dir(content_dir().join("holes")).unwrap() {
        let path = entry.unwrap().path();
        let src = std::fs::read_to_string(&path).unwrap();
        if let Err(diags) = Hole::parse(&path.display().to_string(), &src) {
            panic!("{}", diags.iter().map(|d| d.to_string()).collect::<Vec<_>>().join("\n"));
        }
    }
}

#[test]
fn same_seed_same_inputs_same_result() {
    let run = || {
        let mut w = World::new(hole("02_meadow.json"), clubs(), 7);
        let aim = w.aim_to_cup_deg();
        let sim = w.simulate(&Swing { club: "driver".into(), aim_deg: aim, power: 0.8, accuracy: 0.0, spin: Spin::NONE, shot_type: ShotType::Normal });
        w = sim.end;
        (w.ball.pos, w.strokes, w.tick)
    };
    assert_eq!(run(), run());
}

fn flat_putting_world(speed: Option<f32>) -> Result<World, Vec<Diagnostic>> {
    let mut src = serde_json::json!({
        "name": "Putting practice",
        "par": 3,
        "tee": [0, 0],
        "cup": [9, 1],
        "surface": ["TGGGGGGGGG", "GGGGGGGGGG", "GGGGGGGGGG"],
        "height": ["0000000000", "0000000000", "0000000000"],
        "wind": [0, 0]
    });
    if let Some(speed) = speed {
        src["green_speed"] = serde_json::json!(speed);
    }
    let hole = Hole::parse("putting.json", &src.to_string())?;
    let mut world = World::new(hole, clubs(), 42);
    world.ball.pos = world.hole.on_ground(2.5, 2.0);
    Ok(world)
}

#[test]
fn faster_greens_roll_farther_and_replay_exactly() {
    let putt = Swing {
        club: "putter".into(),
        aim_deg: 0.0,
        power: 0.65,
        accuracy: 0.0,
        spin: Spin::NONE,
        shot_type: ShotType::Normal,
    };
    let roll = |speed| {
        let mut world = flat_putting_world(speed).unwrap();
        let preview = world.simulate(&putt);
        world.step(Some(&putt));
        for point in &preview.path[1..] {
            assert_eq!(world.phase, Phase::Moving);
            world.step(None);
            assert_eq!(world.ball.pos, point.pos);
            assert_eq!(world.surface(), Surface::Green);
        }
        assert_eq!(world.phase, Phase::Aiming);
        assert_eq!(world.tick, preview.end.tick);
        (world.ball.pos, world.tick)
    };
    let slow = roll(Some(8.0));
    let default = roll(None);
    let fast = roll(Some(12.0));
    assert!(slow.0.x < default.0.x && default.0.x < fast.0.x);
    assert_eq!(default, roll(Some(10.0)));
    assert_eq!(fast, roll(Some(12.0)));
}

#[test]
fn invalid_green_speed_has_a_located_diagnostic() {
    for speed in [7.9, 12.1] {
        let diags = flat_putting_world(Some(speed)).unwrap_err();
        let message = diags[0].to_string();
        assert!(message.contains("putting.json:green_speed: error"), "{message}");
        assert!(message.contains("use a value from 8 to 12"), "{message}");
    }
}

#[test]
fn every_shot_settles() {
    let w = World::new(hole("02_meadow.json"), clubs(), 1);
    for club in ["driver", "iron", "wedge", "putter"] {
        for k in 0..12 {
            let s = Swing { club: club.into(), aim_deg: k as f32 * 30.0, power: 1.0, accuracy: 0.0, spin: Spin::NONE, shot_type: ShotType::Normal };
            let end = w.simulate(&s).end;
            assert_ne!(end.phase, Phase::Moving, "{club} at {}° never settled", s.aim_deg);
        }
    }
}

#[test]
fn unknown_club_is_rejected_not_panicking() {
    let mut w = World::new(hole("02_meadow.json"), clubs(), 1);
    let ev = w.step(Some(&Swing { club: "spoon".into(), aim_deg: 0.0, power: 1.0, accuracy: 0.0, spin: Spin::NONE, shot_type: ShotType::Normal }));
    assert!(matches!(ev.as_slice(), [Event::Rejected { .. }]));
    assert_eq!(w.phase, Phase::Aiming);
}

#[test]
fn bad_hole_reports_located_diagnostics() {
    let src = r#"{ "name": "bad", "par": 9, "tee": [0,0], "cup": [5,0],
        "surface": ["TXG", "RR"], "height": ["000", "00"] }"#;
    let diags = Hole::parse("bad.json", src).unwrap_err();
    let text: Vec<String> = diags.iter().map(|d| d.to_string()).collect();
    let all = text.join("\n");
    assert!(all.contains("surface[row 0, col 1]: error: unknown surface 'X'"), "{all}");
    assert!(all.contains("H thick rough"), "{all}");
    assert!(all.contains("surface[row 1]"), "{all}");
    assert!(all.contains("par"), "{all}");
    assert!(all.contains("cup"), "{all}");
}

fn meadow() -> World {
    World::new(hole("02_meadow.json"), clubs(), 7)
}

#[test]
fn power_for_lands_the_preview_on_the_target_distance() {
    let w = meadow();
    let aim = w.aim_to_cup_deg();
    for (club, dist) in [("driver", 10.0), ("3_wood", 8.0), ("iron", 7.0), ("wedge", 4.0), ("putter", 2.0)] {
        let power = w.power_for(club, aim, dist, Spin::NONE, ShotType::Normal);
        let got = w.reach(&Swing { club: club.into(), aim_deg: aim, power, accuracy: 0.0, spin: Spin::NONE, shot_type: ShotType::Normal });
        assert!((got - dist).abs() < 0.1, "{club}: wanted {dist}, reached {got} at power {power}");
    }
    // Out of range clamps to full power.
    assert_eq!(w.power_for("putter", aim, 500.0, Spin::NONE, ShotType::Normal), 1.0);
}

#[test]
fn mis_hits_curve_the_right_way_and_lose_distance() {
    let w = meadow();
    // Aim straight up the screen (-y): right of travel is +x.
    let shot = |accuracy: f32| {
        let sim = w.simulate(&Swing { club: "iron".into(), aim_deg: -90.0, power: 0.7, accuracy, spin: Spin::NONE, shot_type: ShotType::Normal });
        sim.contact().unwrap()
    };
    let (pure, hook, slice) = (shot(0.0), shot(-1.0), shot(1.0));
    assert!(hook.x < pure.x - 0.5, "hook goes left: {hook:?} vs {pure:?}");
    assert!(slice.x > pure.x + 0.5, "slice goes right: {slice:?} vs {pure:?}");
    let d = |p: V3| p.dist_xy(w.ball.pos);
    assert!(d(slice) < d(pure) && d(hook) < d(pure));
}

#[test]
fn swing_meter_three_taps() {
    use golf_sim::meter::*;
    // Tap 2 at ~half power, tap 3 on the line: pure strike.
    let mut m = Meter::start();
    for _ in 0..33 {
        assert_eq!(m.advance(1.0 / 60.0), None);
    }
    assert_eq!(m.tap(), None);
    let power = m.power().unwrap();
    assert!((power - 0.5).abs() < 0.02, "{power}");
    while m.cursor > 0.01 {
        assert_eq!(m.advance(1.0 / 60.0), None);
    }
    assert_eq!(m.tap(), Some(Outcome::Hit { power, accuracy: 0.0 }));

    // Never setting power: the cursor comes back down and the swing cancels.
    let mut m = Meter::start();
    let out = (0..600).find_map(|_| m.advance(1.0 / 60.0));
    assert_eq!(out, Some(Outcome::Cancelled));

    // Never tapping accuracy: a full slice once the cursor leaves the zone.
    let mut m = Meter::start();
    m.advance(0.3);
    m.tap();
    let out = (0..600).find_map(|_| m.advance(1.0 / 60.0));
    assert!(matches!(out, Some(Outcome::Hit { accuracy, .. }) if accuracy == 1.0));

    // Early accuracy tap hooks.
    let window = Window::STANDARD;
    assert!(window.accuracy_at(0.1) < 0.0 && window.accuracy_at(-0.1) > 0.0 && window.accuracy_at(0.02) == 0.0);
}

#[test]
fn putting_meter_strikes_on_the_power_tap() {
    use golf_sim::meter::*;
    let mut m = Meter::putt();
    for _ in 0..54 {
        assert_eq!(m.advance(1.0 / 60.0), None);
    }
    let Some(Outcome::Hit { power, accuracy }) = m.tap() else { panic!("putt should strike on tap 2") };
    assert!((power - 0.5).abs() < 0.02 && accuracy == 0.0, "{power} {accuracy}");

    // Still cancels if the cursor comes all the way back.
    let mut m = Meter::putt();
    assert_eq!((0..600).find_map(|_| m.advance(1.0 / 60.0)), Some(Outcome::Cancelled));
}

#[test]
fn old_shot_json_without_accuracy_still_parses() {
    let s: Swing = serde_json::from_str(r#"{"club":"iron","aim_deg":10,"power":0.5}"#).unwrap();
    assert_eq!(s.accuracy, 0.0);
}

#[test]
fn putter_rolls_on_the_green_while_a_driver_pops_up() {
    let mut w = meadow();
    w.ball.pos = w.hole.on_ground(8.4, 2.9);
    assert_eq!(w.snapshot().surface, Surface::Green);
    let putt = Swing { club: "putter".into(), aim_deg: 0.0, power: 0.3, accuracy: 0.0, spin: Spin::NONE, shot_type: ShotType::Normal };
    let roll = w.simulate(&putt);
    assert!(roll.path.iter().all(|p| !p.airborne));
    assert!(matches!(roll.events.last(), Some(Event::Rest { surface: Surface::Green, .. })));
    assert!((roll.end.ball.pos.y - w.ball.pos.y).abs() > 0.015, "the cross-slope should bend the putt");

    let chip = w.simulate(&Swing { club: "driver".into(), ..putt });
    assert!(chip.path.iter().any(|p| p.pos.z - w.hole.ground(p.pos.x, p.pos.y) > 0.1));
    assert!(chip.events.iter().any(|e| matches!(e, Event::Bounce { .. })));
}

#[test]
fn a_fast_vertical_landing_at_the_cup_bounces() {
    let mut w = meadow();
    w.phase = Phase::Moving;
    w.ball.pos = w.hole.cup + V3::new(0.0, 0.0, 0.02);
    w.ball.vel = V3::new(0.0, 0.0, -5.0);
    w.ball.airborne = true;
    assert!(matches!(w.step(None).as_slice(), [Event::Bounce { surface: Surface::Green, .. }]));
    assert_eq!(w.phase, Phase::Moving);
}

fn flat_lie(surface: char) -> World {
    let width = 32;
    let mut rows = vec!["F".repeat(width); 5];
    rows[0].replace_range(29..30, "G");
    rows[1].replace_range(1..2, "T");
    rows[2].replace_range(1..2, &surface.to_string());
    let src = serde_json::json!({
        "name": "Flat lies", "par": 3, "tee": [1, 1], "cup": [29, 0],
        "surface": rows, "height": vec!["0".repeat(width); 5], "wind": [0, 0],
    });
    let mut w = World::new(Hole::parse("lies.json", &src.to_string()).unwrap(), clubs(), 1);
    w.ball.pos = w.hole.on_ground(1.5, 2.5);
    w.last_rest = w.ball.pos;
    assert_eq!(w.surface(), Surface::from_char(surface).unwrap());
    w
}

fn level_swing(club: &str) -> Swing {
    Swing { club: club.into(), aim_deg: 0.0, power: 1.0, accuracy: 0.0, spin: Spin::NONE, shot_type: ShotType::Normal }
}

#[test]
fn starter_bag_carry_increases_in_order_and_replays_exactly() {
    let world = flat_lie('F');
    assert_eq!(world.clubs.last().unwrap().id, "driver");
    let mut previous = None;
    for club in &world.clubs {
        let swing = level_swing(&club.id);
        let shot = world.simulate(&swing);
        let carry = if club.launch_deg == 0.0 {
            assert!(shot.path.iter().all(|point| !point.airborne));
            0.0
        } else {
            shot.contact().unwrap().dist_xy(world.ball.pos)
        };
        assert!(previous.is_none_or(|last| carry > last), "{} carried {carry} tiles after {previous:?}", club.id);
        previous = Some(carry);

        let encoded = serde_json::to_string(&swing).unwrap();
        let replay = world.simulate(&serde_json::from_str(&encoded).unwrap());
        assert_eq!(replay.end.ball.pos, shot.end.ball.pos);
        assert_eq!(replay.end.tick, shot.end.tick);
        assert_eq!(
            serde_json::to_value((&replay.path, &replay.events)).unwrap(),
            serde_json::to_value((&shot.path, &shot.events)).unwrap(),
        );
    }
}

#[test]
fn sand_wedge_is_the_most_forgiving_bunker_club() {
    let world = flat_lie('S');
    let sand = world.club("sand_wedge").unwrap();
    let sand_lie = world.stance(sand.launch_deg, 0.0, ShotType::Normal).lie;
    for club in world.clubs.iter().filter(|club| club.id != sand.id) {
        let lie = world.stance(club.launch_deg, 0.0, ShotType::Normal).lie;
        assert!(sand_lie.window.sweet > lie.window.sweet, "{}", club.id);
        assert!(sand_lie.distance > lie.distance, "{}", club.id);
    }
}

#[test]
fn shot_types_trade_carry_for_rollout_or_height() {
    let world = flat_lie('F');
    let wedge = Swing { power: 0.9, ..level_swing("wedge") };
    let [normal, punch, flop] = ShotType::ALL.map(|shot_type| {
        world.simulate(&Swing { shot_type, ..wedge.clone() })
    });
    let backspin = world.simulate(&Swing { spin: Spin { top: -1.0, side: 0.0 }, ..wedge });
    let apex = |shot: &ShotSim| shot.path.iter().map(|p| p.pos.z).fold(0.0, f32::max);
    let carry = |shot: &ShotSim| shot.contact().unwrap().dist_xy(world.ball.pos);
    let rollout = |shot: &ShotSim| shot.contact().unwrap().dist_xy(shot.end.ball.pos);

    assert!(apex(&punch) < apex(&normal) * 0.2);
    assert!(apex(&flop) > apex(&normal) * 1.3);
    assert!(carry(&punch) < carry(&normal) * 0.4);
    assert!(carry(&flop) < carry(&normal) * 0.7);
    assert!(rollout(&punch) > rollout(&normal) * 2.0);
    assert!(rollout(&flop) < rollout(&backspin));
}

#[test]
fn punch_reduces_crosswind_drift() {
    let mut world = flat_lie('F');
    world.wind = V3::new(0.0, 1.5, 0.0);
    let normal = level_swing("iron");
    let punch = Swing { shot_type: ShotType::Punch, ..normal.clone() };
    let drift = |swing| world.simulate(swing).contact().unwrap().y - world.ball.pos.y;
    assert!(drift(&punch) > 0.0);
    assert!(drift(&punch) < drift(&normal) * 0.20);
}

#[test]
fn auto_club_and_power_use_the_selected_shots_target_point() {
    let hole = tree_practice(serde_json::json!([])).unwrap();
    let mut world = World::new(hole, clubs(), 1);
    let x = (900..1100).map(|i| i as f32 * 0.01)
        .find(|&x| world.hole.surface_at(x, 3.5) == Surface::Fringe).unwrap();
    world.ball.pos = world.hole.on_ground(x, 3.5);
    let pick = |world: &World, target, shot_type| {
        world.clubs[aim::auto_club(world, target, Spin::NONE, shot_type).unwrap()].id.clone()
    };
    let target = aim::Target { aim_deg: 180.0, distance: 1.8 };
    assert_eq!(pick(&world, target, ShotType::Normal), "putter");
    for shot_type in [ShotType::Punch, ShotType::Flop] {
        let club = pick(&world, target, shot_type);
        assert_eq!(shot_type.for_loft(world.club(&club).unwrap().launch_deg), shot_type);
        let power = world.power_for(&club, target.aim_deg, target.distance, Spin::NONE, shot_type);
        let swing = Swing { shot_type, aim_deg: target.aim_deg, power, ..level_swing(&club) };
        let preview = world.simulate(&swing);
        let at = preview.aim_point().unwrap();
        assert_eq!(world.reach(&swing), at.dist_xy(world.ball.pos));
        assert!((world.reach(&swing) - target.distance).abs() < 0.12, "{shot_type:?} at {at:?}");
        assert!(aim::dispersion(&world, &swing, at).is_some());
        if shot_type == ShotType::Punch {
            assert_eq!(at, preview.end.ball.pos);
            assert!(preview.contact().unwrap().dist_xy(world.ball.pos) < target.distance * 0.5);
        } else {
            assert_eq!(Some(at), preview.contact());
        }
    }

    let far = aim::Target { distance: 20.0, ..target };
    assert_eq!(pick(&world, far, ShotType::Flop), "wedge");
    assert_eq!(pick(&world, aim::Target { distance: 0.4, ..target }, ShotType::Flop), "lob_wedge");
}

#[test]
fn bad_lies_shorten_flops_and_tighten_the_meter() {
    let fairway = flat_lie('F');
    let shot_type = ShotType::Flop;
    let swing = Swing { shot_type, ..level_swing("wedge") };
    for tile in ['H', 'S'] {
        let world = flat_lie(tile);
        let club = world.club(&swing.club).unwrap();
        let normal = world.stance(club.launch_deg, swing.aim_deg, ShotType::Normal);
        let flop = world.stance(club.launch_deg, swing.aim_deg, shot_type);
        assert!(world.reach(&swing) < fairway.reach(&swing));
        assert!(flop.lie.window.zone < normal.lie.window.zone);
        assert_eq!(world.swing_meter(club, swing.aim_deg, shot_type).window, flop.lie.window);
    }
}

#[test]
fn long_club_flops_and_putter_shot_types_play_as_normal() {
    let world = flat_lie('F');
    for (club, shot_type) in [
        ("driver", ShotType::Flop),
        ("iron", ShotType::Flop),
        ("putter", ShotType::Punch),
        ("putter", ShotType::Flop),
    ] {
        let swing = level_swing(club);
        let normal = world.simulate(&swing);
        let fallback = world.simulate(&Swing { shot_type, ..swing });
        let trace = |shot: &ShotSim| serde_json::to_vec(&(&shot.path, &shot.events)).unwrap();
        assert_eq!(trace(&normal), trace(&fallback));
    }
}

#[test]
fn lies_change_launch_and_wedges_escape_sand_with_less_loss() {
    for (tile, club, distance) in [
        ('T', "iron", 1.0),
        ('F', "iron", 1.0),
        ('R', "iron", 0.85),
        ('H', "iron", 0.70),
        ('S', "driver", 0.45),
        ('S', "iron", 0.45),
        ('S', "wedge", 0.72),
        ('G', "driver", 0.65 * 0.65),
        ('G', "putter", 1.0),
    ] {
        let mut w = flat_lie(tile);
        let base_speed = w.club(club).unwrap().speed;
        let events = w.step(Some(&level_swing(club)));
        let [Event::Swing { speed, .. }] = events.as_slice() else { panic!("{events:?}") };
        assert!(((speed / base_speed).powi(2) - distance).abs() < 0.0001, "{tile} {club}: {speed}");
    }
}

#[test]
fn meter_uses_the_lie_for_accuracy_and_timeout() {
    use golf_sim::meter::{FALL_SECS, Outcome, Stage};
    for (tile, sweet, zone) in [
        ('T', 0.0625, 0.16),
        ('F', 0.0625, 0.16),
        ('R', 0.049, 0.14),
        ('H', 0.039, 0.10),
        ('S', 0.040, 0.13),
        ('G', 0.0625, 0.16),
    ] {
        let w = flat_lie(tile);
        let mut m = w.swing_meter(w.club("iron").unwrap(), 0.0, ShotType::Normal);
        assert!(!m.putt);
        assert_eq!((m.window.sweet, m.window.zone), (sweet, zone));
        m.stage = Stage::Locked { power: 0.5 };
        m.cursor = sweet - 0.001;
        assert_eq!(m.tap(), Some(Outcome::Hit { power: 0.5, accuracy: 0.0 }));
        m.cursor = sweet + 0.001;
        assert!(matches!(m.tap(), Some(Outcome::Hit { accuracy, .. }) if accuracy < 0.0));
        m.cursor = -zone + 0.001;
        assert_eq!(m.advance(0.002 * FALL_SECS), Some(Outcome::Hit { power: 0.5, accuracy: 1.0 }));

        let mut putt = w.swing_meter(w.club("putter").unwrap(), 0.0, ShotType::Normal);
        putt.cursor = 0.5;
        assert_eq!(putt.tap(), Some(Outcome::Hit { power: 0.5, accuracy: 0.0 }));
    }
}

#[test]
fn preview_solves_and_clamps_power_for_the_lie() {
    let fairway = flat_lie('F');
    let thick = flat_lie('H');
    let swing = level_swing("iron");
    let max_thick = thick.reach(&swing);
    let max_fairway = fairway.reach(&swing);
    assert!(max_thick < max_fairway);
    assert_eq!(thick.power_for("iron", 0.0, (max_thick + max_fairway) / 2.0, Spin::NONE, ShotType::Normal), 1.0);

    let target = max_thick * 0.7;
    let power = thick.power_for("iron", 0.0, target, Spin::NONE, ShotType::Normal);
    assert!(power > fairway.power_for("iron", 0.0, target, Spin::NONE, ShotType::Normal));
    let swing = Swing { power, ..swing };
    let preview = thick.simulate(&swing).contact().unwrap();
    assert!((thick.ball.pos.dist_xy(preview) - target).abs() < 0.1);
    let mut played = thick;
    played.step(Some(&swing));
    let first_contact = loop {
        if let Some(Event::Bounce { at, .. }) = played.step(None).first() {
            break *at;
        }
        assert_eq!(played.phase, Phase::Moving);
    };
    assert_eq!(first_contact, preview);
}

#[test]
fn thick_rough_adds_miss_curve_and_replays_deterministically() {
    let swing = Swing { accuracy: 0.6, ..level_swing("iron") };
    let thick = flat_lie('H');
    let rough = flat_lie('R');
    let first = thick.simulate(&swing);
    let repeat = thick.simulate(&swing);
    assert!(first.end.curve > rough.simulate(&swing).end.curve);
    assert_eq!(first.end.tick, repeat.end.tick);
    assert_eq!(first.end.ball.pos, repeat.end.ball.pos);
    assert_eq!(serde_json::to_string(&first.path).unwrap(), serde_json::to_string(&repeat.path).unwrap());
    assert_eq!(serde_json::to_string(&first.events).unwrap(), serde_json::to_string(&repeat.events).unwrap());
}

fn stance_world(along: i32, across: i32) -> World {
    let (width, height) = (32, 18);
    let mut surfaces = vec!["F".repeat(width); height];
    surfaces[5].replace_range(4..5, "T");
    surfaces[5].replace_range(29..30, "G");
    let ramp = |tile, center| match tile - center {
        -1 => -1,
        1 => 1,
        _ => 0,
    };
    let heights: Vec<String> = (0..height as i32).map(|y| {
        (0..width as i32).map(|x| {
            let level = 4 + along * ramp(x, 4) + across * ramp(y, 5);
            char::from(b'0' + level as u8)
        }).collect()
    }).collect();
    let src = serde_json::json!({
        "name": "Stance", "par": 3, "tee": [4, 5], "cup": [29, 5],
        "surface": surfaces, "height": heights, "wind": [0, 0],
    });
    World::new(Hole::parse("stance.json", &src.to_string()).unwrap(), clubs(), 1)
}

#[test]
fn stance_changes_loft_carry_and_roll_in_the_expected_direction() {
    let flat = stance_world(0, 0);
    let uphill = stance_world(1, 0);
    let downhill = stance_world(-1, 0);
    let iron = flat.club("iron").unwrap();
    let stance = |world: &World| world.stance(iron.launch_deg, 0.0, ShotType::Normal);
    let level = stance(&flat);
    assert_eq!(level.slope.along_deg, 0.0);
    assert_eq!(level.slope.across_deg, 0.0);
    assert_eq!(level.lie, Surface::Tee.lie(iron.launch_deg));

    let up = stance(&uphill);
    let down = stance(&downhill);
    assert!(up.slope.along_deg > 0.0 && down.slope.along_deg < 0.0);
    assert!(up.lie.launch_angle(iron.launch_deg) > iron.launch_deg);
    assert!(down.lie.launch_angle(iron.launch_deg) < iron.launch_deg);
    assert_eq!(up.lie.window, level.lie.window);
    assert!(downhill.swing_meter(iron, 0.0, ShotType::Normal).window.sweet < level.lie.window.sweet);
    assert!(downhill.swing_meter(iron, 0.0, ShotType::Normal).window.zone < level.lie.window.zone);

    let swing = level_swing("iron");
    assert!(uphill.reach(&swing) < flat.reach(&swing));
    let rollout = |world: &World| {
        let shot = world.simulate(&swing);
        shot.contact().unwrap().dist_xy(shot.end.ball.pos)
    };
    assert!(rollout(&downhill) > rollout(&flat));

    let reverse = downhill.stance(iron.launch_deg, 180.0, ShotType::Normal);
    assert!(reverse.slope.along_deg > 0.0);
    assert_eq!(reverse.lie.slope_effect.aim_delta_deg, 0.0);
    assert_eq!(downhill.stance(0.0, 0.0, ShotType::Normal).lie, Surface::Tee.lie(0.0));
    let putt = level_swing("putter");
    assert_ne!(downhill.reach(&putt), flat.reach(&putt));
}

#[test]
fn sidehill_preview_matches_the_pure_strike_and_replays() {
    for across in [-1, 1] {
        let world = stance_world(0, across);
        let iron = world.club("iron").unwrap();
        let stance = world.stance(iron.launch_deg, 0.0, ShotType::Normal);
        assert_eq!(stance.slope.across_deg.signum(), across as f32);
        assert_eq!(stance.lie.slope_effect.aim_delta_deg.signum(), -across as f32);
        let target = 6.0;
        let swing = Swing { power: world.power_for("iron", 0.0, target, Spin::NONE, ShotType::Normal), ..level_swing("iron") };
        let preview = world.simulate(&swing);
        let contact = preview.contact().unwrap();
        assert!((world.reach(&swing) - target).abs() < 0.12);
        assert!((contact.y - world.ball.pos.y) * (across as f32) < -0.25);

        let mut played = world.clone();
        played.step(Some(&swing));
        assert!((played.ball.vel.y * across as f32) < 0.0);
        let mut first_contact = None;
        while played.phase == Phase::Moving {
            for event in played.step(None) {
                if let Event::Bounce { at, .. } = event {
                    first_contact.get_or_insert(at);
                }
            }
        }
        assert_eq!(first_contact, Some(contact));
        assert_eq!(played.ball.pos, preview.end.ball.pos);
        let replay = world.simulate(&swing);
        let report = |shot: &ShotSim| serde_json::to_string(&(&shot.path, &shot.events)).unwrap();
        assert_eq!(report(&preview), report(&replay));
    }
}

#[test]
fn auto_club_selects_for_distance_and_lie() {
    use golf_sim::aim::{Target, auto_club};
    let pick = |world: &World, distance| {
        let target = Target { aim_deg: 0.0, distance };
        world.clubs[auto_club(world, target, Spin::NONE, ShotType::Normal).unwrap()].id.clone()
    };
    assert_eq!(pick(&flat_lie('G'), 11.0), "putter");
    let sand = flat_lie('S');
    assert_eq!(pick(&sand, sand.reach(&level_swing("sand_wedge")) - 0.01), "sand_wedge");
    assert_eq!(pick(&sand, 4.0), "gap_wedge");
    let fairway = flat_lie('F');
    for club in fairway.clubs.iter().filter(|club| club.launch_deg > 0.0) {
        let target = fairway.reach(&level_swing(&club.id)) - 0.01;
        assert_eq!(pick(&fairway, target), club.id);
    }
}

#[test]
fn auto_club_uses_the_players_bag_and_variant_reach() {
    use golf_sim::aim::{Target, auto_club};
    let mut world = flat_lie('F');
    let run = content::parse_run_content(
        "run.json", include_str!("../../../content/run.json"), &world.clubs,
    ).unwrap();
    let upgrade = run.upgrades().iter().find(|u| u.id == "long_driver").unwrap();
    let content::Reward::Club { base, speed_scale, .. } = &upgrade.reward else { panic!() };
    let mut variant = world.club(base).unwrap().clone();
    variant.id = upgrade.id.clone();
    variant.speed *= speed_scale;

    let normal_reach = world.reach(&level_swing("driver"));
    let far = Target { aim_deg: 0.0, distance: normal_reach + 0.6 };
    assert_eq!(world.clubs[auto_club(&world, far, Spin::NONE, ShotType::Normal).unwrap()].id, "driver");
    world.clubs.push(variant);
    world.clubs.reverse();
    assert_eq!(world.clubs[auto_club(&world, far, Spin::NONE, ShotType::Normal).unwrap()].id, "long_driver");
    let nearer = Target { distance: normal_reach - 0.01, ..far };
    assert_eq!(world.clubs[auto_club(&world, nearer, Spin::NONE, ShotType::Normal).unwrap()].id, "driver");
}

#[test]
fn club_is_auto_once_per_shot_and_moving_the_target_keeps_it() {
    use golf_sim::aim::{ClubSelection, Target};
    let world = flat_lie('F');
    let target = Target { aim_deg: 359.0, distance: 4.0 };
    let driver = world.clubs.iter().position(|club| club.id == "driver").unwrap();
    let mut selection = ClubSelection::default();
    selection.reset(&world, target, Spin::NONE, ShotType::Normal);
    assert_eq!(world.clubs[selection.index()].id, "sand_wedge");
    assert!(selection.is_auto());
    selection.override_with(driver);
    assert!(!selection.is_auto());
    assert_eq!(world.clubs[selection.index()].id, "driver");
    selection.reset(&world, target, Spin::NONE, ShotType::Normal);
    assert!(selection.is_auto());
    assert_eq!(world.clubs[selection.index()].id, "sand_wedge");
}

#[test]
fn auto_club_steps_through_the_bag_in_order_on_every_authored_hole() {
    use golf_sim::aim::{Target, auto_club};
    // Obstacles along the line to the cup used to reorder the bag, so a
    // 10-yard target could pick a 5-iron. Picks must never get weaker as
    // the target gets longer.
    let strength = |c: &Club| c.speed * c.speed * (2.0 * c.launch_deg.to_radians()).sin();
    for entry in std::fs::read_dir(content_dir().join("holes")).unwrap() {
        let name = entry.unwrap().file_name().into_string().unwrap();
        let world = World::new(hole(&name), clubs(), 7);
        let aim = world.aim_to_cup_deg();
        let mut last = 0.0_f32;
        for yards in (10..=200).step_by(5) {
            let target = Target { aim_deg: aim, distance: yards as f32 / 10.0 };
            let club = &world.clubs[auto_club(&world, target, Spin::NONE, ShotType::Normal).unwrap()];
            let s = strength(club);
            assert!(s >= last - 1e-3, "{name}: {yards} yd picked {} after a stronger club", club.id);
            last = s;
        }
    }
}

#[test]
fn dispersion_grows_with_miss_prone_lies_and_longer_shots() {
    use golf_sim::aim::dispersion;
    let fairway = flat_lie('F');
    let rough = flat_lie('R');
    let thick = flat_lie('H');
    let sample = |world: &World, swing: &Swing| {
        dispersion(world, swing, world.simulate(swing).contact().unwrap())
    };
    let iron = |world: &World| Swing {
        power: world.power_for("iron", 0.0, 5.8, Spin::NONE, ShotType::Normal),
        ..level_swing("iron")
    };
    let fair = sample(&fairway, &iron(&fairway)).unwrap();
    let rougher = sample(&rough, &iron(&rough)).unwrap();
    let thickest = sample(&thick, &iron(&thick)).unwrap();
    assert!(fair.width < rougher.width && rougher.width < thickest.width,
        "{fair:?}, {rougher:?}, {thickest:?}");
    let wedge = sample(&fairway, &level_swing("wedge")).unwrap();
    let driver = sample(&fairway, &level_swing("driver")).unwrap();
    assert!(driver.width > wedge.width && driver.depth > wedge.depth, "{driver:?}, {wedge:?}");
    assert_eq!(driver, sample(&fairway, &level_swing("driver")).unwrap());
    assert!(sample(&fairway, &level_swing("putter")).is_none());
}

#[test]
fn wind_and_sidehill_shift_the_dispersion_outline() {
    use golf_sim::aim::dispersion;
    let level = stance_world(0, 0);
    let sidehill = stance_world(0, 1);
    let mut crosswind = level.clone();
    crosswind.wind.y = -1.5;
    let swing = Swing { power: 0.8, ..level_swing("iron") };
    let centre_y = |world: &World| {
        let pure = world.simulate(&swing).contact().unwrap();
        let outline = dispersion(world, &swing, pure).unwrap().outline;
        let min = outline.iter().map(|v| v.y).fold(f32::INFINITY, f32::min);
        let max = outline.iter().map(|v| v.y).fold(f32::NEG_INFINITY, f32::max);
        (min + max) / 2.0
    };
    assert!(centre_y(&sidehill) < centre_y(&level) - 0.2);
    assert!(centre_y(&crosswind) < centre_y(&level) - 0.2);
}

#[test]
fn driver_swing_with_legacy_fields_matches_the_retuned_trace() {
    let world = World::new(hole("01_willow_bend.json"), clubs(), 1);
    let old = r#"{"club":"driver","aim_deg":-67.61986,"power":0.9,"accuracy":0.34}"#;
    let swing: Swing = serde_json::from_str(old).unwrap();
    assert_eq!(swing.spin, Spin::NONE);
    assert_eq!(swing.shot_type, ShotType::Normal);
    assert!(serde_json::to_value(&swing).unwrap().get("spin").is_none());
    assert!(serde_json::to_value(&swing).unwrap().get("shot").is_none());

    // Recorded with cargo drive run --trace on Willow Bend after calibration.
    let shot = world.simulate(&swing);
    assert_eq!(shot.contact(), Some(V3::new(8.246196, 10.034743, 0.5)));
    assert_eq!(shot.end.ball.pos, V3::new(9.134003, 8.137564, 0.5));
    assert_eq!(shot.end.tick, 125);
    assert_eq!(shot.end.strokes, 1);
}

#[test]
fn wedge_spin_changes_flight_and_rollout_on_a_green() {
    let row = "FTFFGGGGGGGGGGGG";
    let heights = vec!["0".repeat(row.len()); 3];
    let src = serde_json::json!({
        "name": "Approach", "par": 3, "tee": [1, 1], "cup": [14, 1],
        "surface": [row, row, row], "height": heights, "wind": [0, 0],
    });
    let world = World::new(Hole::parse("approach.json", &src.to_string()).unwrap(), clubs(), 1);
    let shot = |top| world.simulate(&Swing {
        power: 0.84,
        spin: Spin { top, side: 0.0 },
        ..level_swing("wedge")
    });
    let [back, none, top] = [-1.0, 0.0, 1.0].map(shot);
    let rollout = |shot: &ShotSim| {
        assert!(matches!(shot.events.get(1), Some(Event::Bounce { surface: Surface::Green, .. })));
        shot.end.ball.pos.x - shot.contact().unwrap().x
    };
    assert!((-0.3..0.0).contains(&rollout(&back)));
    assert!(rollout(&none) > 0.0 && rollout(&none) < rollout(&top));
    let apex = |shot: &ShotSim| shot.path.iter().map(|p| p.pos.z).fold(0.0, f32::max);
    assert!(apex(&back) > apex(&none) && apex(&none) > apex(&top));
}

#[test]
fn side_spin_curves_right_and_left_and_repeats_exactly() {
    let world = flat_lie('F');
    let shot = |side| world.simulate(&Swing {
        power: 0.75,
        spin: Spin { top: 0.0, side },
        ..level_swing("wedge")
    });
    let [left, none, right] = [-1.0, 0.0, 1.0].map(shot);
    let y = |shot: &ShotSim| shot.contact().unwrap().y;
    assert!(y(&left) < y(&none) && y(&none) < y(&right));
    assert!(right.end.ball.pos.y > y(&right));
    let trace = |shot: &ShotSim| serde_json::to_vec(&(&shot.path, &shot.events, shot.end.snapshot())).unwrap();
    assert_eq!(trace(&right), trace(&shot(1.0)));
}

#[test]
fn clean_lies_impart_more_spin_and_long_clubs_shape_more() {
    let curve = |surface, club| {
        let mut world = flat_lie(surface);
        world.step(Some(&Swing { spin: Spin { top: 0.0, side: 1.0 }, ..level_swing(club) }));
        world.curve
    };
    let wedge = curve('F', "wedge");
    for surface in ['R', 'H', 'S'] {
        let reduced = curve(surface, "wedge");
        assert!(0.0 < reduced && reduced < wedge);
    }
    // Side spin shapes faster clubs more over their longer flights.
    assert!(curve('F', "driver") > wedge);
    assert_eq!(curve('F', "putter"), 0.0);
}

#[test]
fn spin_changes_power_solution_club_choice_and_dispersion() {
    use golf_sim::aim::{Target, auto_club, dispersion};
    let world = flat_lie('F');
    let spin = Spin { top: 1.0, side: 0.0 };
    let wedge = level_swing("wedge");
    let threshold = |swing: &Swing| (world.reach(swing) + world.reach(&Swing { spin, ..swing.clone() })) / 2.0;
    let distance = threshold(&wedge);
    let target = Target { aim_deg: 0.0, distance };
    let auto = |spin| world.clubs[auto_club(&world, target, spin, ShotType::Normal).unwrap()].id.as_str();
    assert_eq!(auto(Spin::NONE), "wedge");
    assert_eq!(auto(spin), "mid_iron");
    let distance = threshold(&Swing { power: 0.95, ..wedge.clone() });
    let solve = |spin| {
        let power = world.power_for("wedge", 0.0, distance, spin, ShotType::Normal);
        let swing = Swing { power, spin, ..wedge.clone() };
        assert!((world.reach(&swing) - distance).abs() < 0.15);
        let at = world.simulate(&swing).contact().unwrap();
        (power, dispersion(&world, &swing, at).unwrap())
    };
    let (pure_power, pure_dispersion) = solve(Spin::NONE);
    let (spin_power, spin_dispersion) = solve(spin);
    assert!(spin_power > pure_power);
    assert_ne!(spin_dispersion, pure_dispersion);
}

fn tree_practice(trees: serde_json::Value) -> Result<Hole, Vec<Diagnostic>> {
    let data = serde_json::json!({
        "name": "Tree practice", "par": 3, "tee": [1, 3], "cup": [10, 3],
        "wind": [0.0, 0.0], "trees": trees,
        "surface": ["FFFFFFFFFFFF", "FFFFFFFFFFFF", "FFFFFFFFFFFF", "FTFFFFFFFFGF",
                    "FFFFFFFFFFFF", "RRRRRRRRRRRR", "RRRRRRRRRRRR"],
        "height": vec!["000000000000"; 7],
    });
    Hole::parse("trees.json", &data.to_string())
}

#[test]
fn bad_trees_have_indexed_diagnostics_and_hints() {
    let errors = tree_practice(serde_json::json!([
        [3.0, 2.0, "birch"], [13.0, 2.0, "oak"], [10.5, 3.5, "pine"],
        [5.0, 3.5, "oak"], [5.05, 3.5, "bush"]
    ])).unwrap_err();
    let indices: Vec<_> = errors.iter().map(|d| d.at.as_str()).collect();
    assert_eq!(indices, ["trees[0]", "trees[1]", "trees[2]", "trees[4]"]);
    assert!(errors.iter().all(|d| d.file == "trees.json" && d.hint.is_some()));
}

#[test]
fn fringe_and_second_cut_share_the_warped_surface_and_lie_rules() {
    let hole = tree_practice(serde_json::json!([])).unwrap();
    let mut w = World::new(hole, clubs(), 1);
    let at = |surface, y| (0..200).map(|i| 9.0 + i as f32 * 0.01)
        .find(|&x| w.hole.surface_at(x, y) == surface).unwrap();
    let fringe = at(Surface::Fringe, 3.5);
    let second = (470..540).map(|i| i as f32 * 0.01)
        .find(|&y| w.hole.surface_at(4.5, y) == Surface::SecondCut).unwrap();
    w.ball.pos = w.hole.on_ground(fringe, 3.5);
    let target = aim::Target::cup(&w);
    let auto = |w: &World, target| w.clubs[aim::auto_club(w, target, Spin::NONE, ShotType::Normal).unwrap()].id.as_str().to_owned();
    assert_eq!(auto(&w, target), "putter");
    assert_ne!(auto(&w, aim::Target { distance: 5.0, ..target }), "putter");
    assert!(Surface::Fringe.params().roll_friction > Surface::Green.params().roll_friction);
    assert_eq!(w.stance(0.0, 0.0, ShotType::Normal).lie.distance, 1.0);
    w.ball.pos = w.hole.on_ground(4.5, second);
    let cut = w.stance(24.0, 0.0, ShotType::Normal).lie;
    assert_eq!(cut.distance, 0.95);
    assert!(cut.window.sweet < Surface::Fairway.lie(24.0).window.sweet);
    assert!(cut.window.sweet > Surface::Rough.lie(24.0).window.sweet);
}

#[test]
fn a_tree_shot_preview_matches_play_and_is_seeded() {
    let make = || tree_practice(serde_json::json!([[5.0, 3.5, "oak"]])).unwrap();
    let mut world = World::new(make(), clubs(), 19);
    world.ball.pos = world.hole.on_ground(1.5, 3.22);
    assert_eq!(world.hole.trees(), make().trees());
    assert_ne!(world.hole.fingerprint(), tree_practice(serde_json::json!([])).unwrap().fingerprint());
    let iron = Swing { power: 0.80, ..level_swing("iron") };
    assert_eq!(world.simulate(&iron).tree_contact(), Some(trees::TreeHit::Canopy));
    let punch = world.simulate(&Swing { shot_type: ShotType::Punch, ..iron });
    assert!(!punch.events.iter().any(|e| matches!(e, Event::Tree { .. })));
    assert!(punch.path.iter().any(|p| p.pos.x > 5.0));

    for shot_type in ShotType::ALL {
        let swing = Swing { power: 0.80, shot_type, ..level_swing("wedge") };
        let encoded = serde_json::to_string(&swing).unwrap();
        let replayed: Swing = serde_json::from_str(&encoded).unwrap();
        assert_eq!(swing, replayed);
        let preview = world.simulate(&swing);
        assert_eq!(world.reach(&swing), preview.aim_point().unwrap().dist_xy(world.ball.pos));
        let mut actual = World::new(make(), clubs(), world.seed);
        actual.ball.pos = world.ball.pos;
        let mut events = actual.step(Some(&replayed));
        let mut i = 1;
        while actual.phase == Phase::Moving {
            events.extend(actual.step(None));
            assert_eq!(preview.path[i].pos, actual.ball.pos);
            assert_eq!(preview.path[i].airborne, actual.ball.airborne);
            i += 1;
        }
        assert_eq!(i, preview.path.len());
        assert_eq!(serde_json::to_value(&events).unwrap(), serde_json::to_value(&preview.events).unwrap());
        assert_eq!(preview.end.ball.pos, actual.ball.pos);
    }
}

#[test]
fn tree_blocked_power_finds_the_short_side_of_a_trunk() {
    let mut w = World::new(tree_practice(serde_json::json!([[5.0, 3.5, "oak"]])).unwrap(), clubs(), 1);
    w.ball.pos = w.hole.on_ground(2.0, 3.5);
    let mut swing = Swing { club: "putter".into(), aim_deg: 0.0, power: 1.0, accuracy: 0.0, spin: Spin::NONE, shot_type: ShotType::Normal };
    assert_eq!(w.simulate(&swing).tree_contact(), Some(trees::TreeHit::Trunk));
    swing.power = w.power_for("putter", 0.0, 2.6, Spin::NONE, ShotType::Normal);
    assert!(swing.power < 1.0);
    assert!((w.reach(&swing) - 2.6).abs() < 0.02);
    assert_eq!(w.simulate(&swing).tree_contact(), None);
}
