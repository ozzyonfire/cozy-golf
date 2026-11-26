use golf_sim::{
    Club, Event, Hole, Phase, Round, RoundInput, RoundReplay, RoundTotal, Swing, parse_clubs,
};

fn course(seed: u64) -> Round {
    let make_hole = |name, par| {
        let src = serde_json::json!({
            "name": name, "par": par, "tee": [1, 1], "cup": [2, 1],
            "surface": ["#####", "#TG##", "#####"], "height": ["00000", "00000", "00000"],
        });
        Hole::parse("fixture.json", &src.to_string()).unwrap()
    };
    let clubs: Vec<Club> =
        parse_clubs("clubs.json", include_str!("../../../content/clubs.json")).unwrap();
    Round::new(
        vec![make_hole("First", 3), make_hole("Second", 4)],
        clubs,
        seed,
    )
    .unwrap()
}

fn settle(round: &mut Round, input: RoundInput) -> Vec<Event> {
    let mut events = round.step(Some(input));
    while round.world().phase == Phase::Moving {
        events.extend(round.step(None));
    }
    events
}

fn putt(aim_deg: f32, power: f32) -> RoundInput {
    RoundInput::Swing(Swing {
        club: "putter".into(),
        aim_deg,
        power,
        accuracy: 0.0,
        spin: golf_sim::Spin::NONE,
        shot_type: golf_sim::ShotType::Normal,
    })
}

fn hole_out(round: &mut Round) {
    let world = round.world();
    let aim = world.aim_to_cup_deg();
    let input = (1..=20)
        .map(|p| putt(aim, p as f32 / 20.0))
        .find(|input| match input {
            RoundInput::Swing(swing) => world.simulate(swing).end.phase == Phase::Holed,
            _ => false,
        })
        .expect("fixture admits a single putt");
    let events = settle(round, input);
    assert!(
        matches!(events.last(), Some(Event::Holed { .. })),
        "{events:?}"
    );
}

#[test]
fn round_progression_counts_finished_holes_and_penalties_once() {
    let mut round = course(17);
    assert_eq!(round.total(), RoundTotal::default());
    assert!(matches!(
        round.step(Some(RoundInput::Advance)).as_slice(),
        [Event::Rejected { .. }]
    ));
    assert!(round.inputs().is_empty());

    let events = settle(&mut round, putt(180.0, 1.0));
    assert!(events.iter().any(|e| matches!(e, Event::Penalty { .. })));
    assert_eq!(round.world().strokes, 2);
    assert_eq!(round.total(), RoundTotal::default());

    hole_out(&mut round);
    assert_eq!(round.total(), RoundTotal { strokes: 3, par: 3 });
    assert_eq!(round.total().vs_par(), 0);
    assert_eq!(round.scores()[1].strokes, None);
    assert!(!round.is_complete());
    round.step(None);
    assert_eq!(round.total().strokes, 3);

    assert!(round.step(Some(RoundInput::Advance)).is_empty());
    assert_eq!(round.index(), 1);
    assert_eq!(round.world().tick, 0);
    assert_eq!(round.world().strokes, 0);
    assert_eq!(round.total().strokes, 3);

    hole_out(&mut round);
    assert!(round.is_complete());
    assert_eq!(round.total(), RoundTotal { strokes: 4, par: 7 });
    assert_eq!(round.total().vs_par(), -3);
    assert_eq!(
        round.scores().iter().map(|s| s.strokes).collect::<Vec<_>>(),
        [Some(3), Some(1)]
    );
    assert!(matches!(
        round.step(Some(RoundInput::Advance)).as_slice(),
        [Event::Rejected { .. }]
    ));
    assert_eq!(round.index(), 1);
}

#[test]
fn serialized_inputs_replay_a_complete_round() {
    let mut played = course(17);
    hole_out(&mut played);
    played.step(Some(RoundInput::Advance));
    hole_out(&mut played);
    let saved = RoundReplay {
        version: RoundReplay::VERSION,
        holes: vec!["first.json".into(), "second.json".into()],
        seed: played.world().seed,
        inputs: played.inputs().to_vec(),
    };
    let json = serde_json::to_string(&saved).unwrap();
    let replay: RoundReplay = serde_json::from_str(&json).unwrap();
    assert_eq!(replay, saved);

    let mut actual = course(replay.seed);
    for input in replay.inputs {
        let events = settle(&mut actual, input);
        assert!(!events.iter().any(|e| matches!(e, Event::Rejected { .. })));
    }
    assert!(actual.is_complete());
    assert_eq!(actual.total(), played.total());
    assert_eq!(actual.scores(), played.scores());
    assert_eq!(
        serde_json::to_value(actual.world().snapshot()).unwrap(),
        serde_json::to_value(played.world().snapshot()).unwrap()
    );
}

fn water_round() -> Round {
    let src = r#"{
        "name": "Pond", "par": 3, "tee": [1, 1], "cup": [8, 1],
        "surface": ["FTFWWFFFG", "FTFWWFFFG", "FTFWWFFFG"],
        "height": ["000000000", "000000000", "000000000"],
        "wind": [0, 0]
    }"#;
    let hole = Hole::parse("pond.json", src).unwrap();
    let clubs = parse_clubs("clubs.json", include_str!("../../../content/clubs.json")).unwrap();
    Round::new(vec![hole], clubs, 1).unwrap()
}

#[test]
fn choice_and_legacy_replays_keep_their_recorded_penalty_rules() {
    use golf_sim::ReliefChoice;
    let shot = putt(0.0, 1.0);
    let mut explicit = water_round();
    settle(&mut explicit, shot.clone());
    assert_eq!(explicit.world().phase, Phase::Relief);
    assert!(matches!(
        explicit.step(Some(shot.clone())).as_slice(),
        [Event::Rejected { .. }]
    ));
    for _ in 0..30 {
        explicit.step(None);
    }
    assert_eq!(explicit.world().phase, Phase::Relief);
    let choice = RoundInput::Relief(ReliefChoice::BackOnLine { distance: 0.7 });
    assert!(matches!(
        explicit.step(Some(choice.clone())).as_slice(),
        [Event::Relief(_)]
    ));
    let saved = serde_json::to_string(explicit.inputs()).unwrap();
    assert_eq!(explicit.inputs(), &[shot.clone(), choice]);
    let mut replayed = water_round();
    for input in serde_json::from_str::<Vec<RoundInput>>(&saved).unwrap() {
        let events = settle(&mut replayed, input);
        assert!(!events.iter().any(|e| matches!(e, Event::Rejected { .. })));
    }
    assert_eq!(explicit.world().strokes, replayed.world().strokes);
    assert_eq!(explicit.world().ball.pos, replayed.world().ball.pos);

    let saved = RoundReplay {
        version: 1,
        holes: vec!["pond.json".into()],
        seed: 1,
        inputs: vec![shot.clone(), shot],
    };
    let decoded: RoundReplay = serde_json::from_str(&serde_json::to_string(&saved).unwrap()).unwrap();
    let mut legacy = water_round().with_legacy_penalties(decoded.version == RoundReplay::LEGACY_VERSION);
    for input in decoded.inputs {
        let events = settle(&mut legacy, input);
        assert!(matches!(events.last(), Some(Event::Penalty { .. })));
        assert_eq!(legacy.world().phase, Phase::Aiming);
        assert_eq!(legacy.world().ball.pos, legacy.world().hole.tee);
    }
    assert_eq!(legacy.world().strokes, 4);
}
