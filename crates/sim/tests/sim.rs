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
        let sim = w.simulate(&Swing { club: "driver".into(), aim_deg: aim, power: 0.8, accuracy: 0.0 });
        w = sim.end;
        (w.ball.pos, w.strokes, w.tick)
    };
    assert_eq!(run(), run());
}

#[test]
fn every_shot_settles() {
    let w = World::new(hole("02_meadow.json"), clubs(), 1);
    for club in ["driver", "iron", "wedge", "putter"] {
        for k in 0..12 {
            let s = Swing { club: club.into(), aim_deg: k as f32 * 30.0, power: 1.0, accuracy: 0.0 };
            let end = w.simulate(&s).end;
            assert_ne!(end.phase, Phase::Moving, "{club} at {}° never settled", s.aim_deg);
        }
    }
}

#[test]
fn unknown_club_is_rejected_not_panicking() {
    let mut w = World::new(hole("02_meadow.json"), clubs(), 1);
    let ev = w.step(Some(&Swing { club: "spoon".into(), aim_deg: 0.0, power: 1.0, accuracy: 0.0 }));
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
    for (club, dist) in [("driver", 9.0), ("iron", 7.0), ("wedge", 4.0), ("putter", 2.0)] {
        let power = w.power_for(club, aim, dist);
        let got = w.reach(&Swing { club: club.into(), aim_deg: aim, power, accuracy: 0.0 });
        assert!((got - dist).abs() < 0.1, "{club}: wanted {dist}, reached {got} at power {power}");
    }
    // Out of range clamps to full power.
    assert_eq!(w.power_for("putter", aim, 500.0), 1.0);
}

#[test]
fn mis_hits_curve_the_right_way_and_lose_distance() {
    let w = meadow();
    // Aim straight up the screen (-y): right of travel is +x.
    let shot = |accuracy: f32| {
        let sim = w.simulate(&Swing { club: "iron".into(), aim_deg: -90.0, power: 0.7, accuracy });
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
    assert!(accuracy_at(0.1) < 0.0 && accuracy_at(-0.1) > 0.0 && accuracy_at(0.02) == 0.0);
}

#[test]
fn putting_meter_strikes_on_the_power_tap() {
    use golf_sim::meter::*;
    let mut m = Meter::putt();
    for _ in 0..33 {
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
    let putt = Swing { club: "putter".into(), aim_deg: 0.0, power: 0.3, accuracy: 0.0 };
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
