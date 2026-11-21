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
        let sim = w.simulate(&Swing { club: "driver".into(), aim_deg: aim, power: 0.8 });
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
            let s = Swing { club: club.into(), aim_deg: k as f32 * 30.0, power: 1.0 };
            let end = w.simulate(&s).end;
            assert_ne!(end.phase, Phase::Moving, "{club} at {}° never settled", s.aim_deg);
        }
    }
}

#[test]
fn unknown_club_is_rejected_not_panicking() {
    let mut w = World::new(hole("02_meadow.json"), clubs(), 1);
    let ev = w.step(Some(&Swing { club: "spoon".into(), aim_deg: 0.0, power: 1.0 }));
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
