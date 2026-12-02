//! Golden input scripts: drive the app the way a player does.

use golf_sim::aim::{Target, auto_club};
use golf_sim::{Hole, Phase, RoundInput, ShotType, Spin, Swing, World, parse_clubs};

use crate::script::Step;
use crate::{App, Content, DailyDate, DT, Request, RunScreen};

fn clubs() -> Vec<golf_sim::Club> {
    parse_clubs("clubs.json", include_str!("../../../content/clubs.json")).unwrap()
}

fn hole(name: &str, src: &str) -> App {
    let hole = Hole::parse(name, src).unwrap();
    let mut app = App::for_hole(World::new(hole, clubs(), 1), Vec::new());
    app.render();
    app
}

fn willow() -> App {
    hole("01_willow_bend.json", include_str!("../../../content/holes/01_willow_bend.json"))
}

fn script(app: &mut App, json: &str) {
    let steps: Vec<Step> = serde_json::from_str(json).unwrap();
    for step in &steps {
        app.run_step(step, &mut |_, _| Ok(())).unwrap();
    }
}

#[test]
fn tapping_the_course_moves_the_target_and_keeps_the_club() {
    let mut app = willow();
    let club = app.club().id.clone();
    assert!(app.is_auto_club());
    let before = app.target();
    let ball = app.world().ball.pos;
    // A short target a few tiles up the fairway, where AUTO would pick a wedge.
    let (x, y) = (ball.x, ball.y - 3.0);
    script(&mut app, &format!(r#"[{{"tap": {{"world": [{x}, {y}]}}}}]"#));
    let after = app.target();
    assert_ne!(before, after, "tap should move the target");
    assert!((after.distance - 3.0).abs() < 0.3, "target distance {}", after.distance);
    assert_eq!(app.club().id, club, "moving the target keeps the club");
    assert!(app.is_auto_club(), "the AUTO label stays until the club changes");
    let fresh = auto_club(app.world(), after, Spin::NONE, ShotType::Normal).unwrap();
    assert_ne!(app.world().clubs[fresh].id, club, "AUTO would pick another club for this target");
}

fn club_index(app: &App) -> usize {
    app.world().clubs.iter().position(|c| c.id == app.club().id).unwrap()
}

#[test]
fn tapping_the_club_card_halves_clubs_up_and_down_and_clears_auto() {
    let mut app = willow();
    let index = club_index(&app);
    assert!(index >= 2, "AUTO starts on a long club from the tee");
    script(&mut app, r#"[{"tap": "club_down"}, {"tap": "club_down"}]"#);
    assert_eq!(club_index(&app), index - 2, "lower half: next weaker club");
    assert!(!app.is_auto_club());
    script(&mut app, r#"[{"tap": "club_up"}]"#);
    assert_eq!(club_index(&app), index - 1, "upper half: next stronger club");
}

#[test]
fn club_card_stops_at_the_ends_of_the_bag() {
    let mut app = willow();
    let n = app.world().clubs.len();
    for _ in 0..n + 2 {
        script(&mut app, r#"[{"tap": "club_up"}]"#);
    }
    assert_eq!(club_index(&app), n - 1, "the strongest club stays selected");
    for _ in 0..n + 2 {
        script(&mut app, r#"[{"tap": "club_down"}]"#);
    }
    assert_eq!(club_index(&app), 0, "the weakest club stays selected");
    assert_eq!(app.club().id, "putter");
}

#[test]
fn three_meter_taps_swing_and_the_ball_moves() {
    let mut app = willow();
    let start = app.world().ball.pos;
    script(&mut app, r#"[{"tap": "swing"}, {"wait": 0.8}, {"tap": "swing"}]"#);
    let meter = app.meter().expect("power locked, waiting for accuracy");
    assert!(meter.power().is_some_and(|p| p > 0.6), "{meter:?}");
    script(&mut app, r#"[{"wait": 0.55}, {"tap": "swing"}, {"wait": 0.1}]"#);
    assert_eq!(app.toast_text(), Some("Pure!"), "the third tap lands on the sweet line");
    assert!(app.meter().is_none());
    assert_eq!(app.world().strokes, 1);
    assert_ne!(app.world().ball.pos, start, "the ball should be moving");
    assert!(app.snapshot().is_err(), "a moving ball cannot be saved");
    script(&mut app, r#"[{"wait": 12}]"#);
    assert_eq!(app.world().phase, Phase::Aiming, "the ball comes to rest");
    assert!(app.world().ball.pos.dist_xy(start) > 5.0);
}

#[test]
fn a_swing_waits_for_the_camera_to_return_to_the_golfer() {
    let mut app = willow();
    // Pan the golfer off screen, then swing.
    script(&mut app, r#"[{"drag": {"from": [100, 80], "to": [100, 330]}}, {"wait": 0.1}]"#);
    assert!(app.scene().rig.manual);
    assert!(!app.scene().rig.watching_golfer(app.world()));
    script(&mut app, r#"[{"tap": "swing"}, {"wait": 0.8}, {"tap": "swing"}, {"wait": 0.55}, {"tap": "swing"}]"#);
    assert!(app.meter().is_none(), "the meter is done");
    assert!(app.ui().windup, "the swing waits at the top of the backswing");
    assert_eq!(app.world().strokes, 0);
    assert!(!app.scene().rig.manual, "the camera heads back to the golfer");
    script(&mut app, r#"[{"tap": "swing"}, {"wait": 0.1}]"#);
    assert!(app.meter().is_none(), "taps during the windup start no new swing");
    script(&mut app, r#"[{"wait": 1.0}]"#);
    assert!(!app.ui().windup);
    assert_eq!(app.world().strokes, 1, "the ball leaves once the golfer is framed");
    assert_eq!(app.world().phase, Phase::Moving);
}

#[test]
fn a_swing_with_the_golfer_in_view_strikes_at_once() {
    let mut app = willow();
    script(&mut app, r#"[{"wait": 1.0}]"#);
    assert!(app.scene().rig.watching_golfer(app.world()));
    script(&mut app, r#"[{"tap": "swing"}, {"wait": 0.8}, {"tap": "swing"}, {"wait": 0.55}, {"tap": "swing"}, {"wait": 0.05}]"#);
    assert!(!app.ui().windup);
    assert_eq!(app.world().strokes, 1);
}

#[test]
fn a_putt_shows_no_strike_toast() {
    let mut app = willow();
    app.stage_ball(9.55, 4.55).unwrap();
    app.render();
    assert_eq!(app.club().id, "putter");
    script(&mut app, r#"[{"tap": "swing"}, {"wait": 0.3}, {"tap": "swing"}, {"wait": 0.1}]"#);
    assert_eq!(app.world().strokes, 1, "the putt was struck");
    assert_eq!(app.toast_text(), None, "putts are always pure: no strike toast");
}

#[test]
fn relief_panel_opens_and_a_choice_is_confirmed() {
    let mut app = hole("03_lily_pond.json", include_str!("../../../content/holes/03_lily_pond.json"));
    let swing = Swing { club: "driver".into(), aim_deg: -61.0, power: 0.55, accuracy: 0.0, spin: Spin::NONE, shot_type: ShotType::Normal };
    app.submit(RoundInput::Swing(swing));
    app.wait(15.0);
    assert_eq!(app.world().phase, Phase::Relief, "the shot finds the pond");
    assert!(app.named_target("drop_beside").is_some(), "the relief panel is open");
    let strokes = app.world().strokes;
    script(&mut app, r#"[{"tap": "drop_beside"}, {"wait": 0.1}]"#);
    assert_eq!(app.world().phase, Phase::Aiming);
    assert_eq!(app.world().strokes, strokes, "the penalty was already counted");
    assert!(!app.world().hole.surface_at(app.world().ball.pos.x, app.world().ball.pos.y).params().hazard);
}

#[test]
fn title_menu_starts_the_round_by_tap() {
    let holes = vec![(
        "01_willow_bend.json".to_string(),
        include_str!("../../../content/holes/01_willow_bend.json").to_string(),
    )];
    let content = Content::parse(&holes, include_str!("../../../content/clubs.json"), include_str!("../../../content/run.json")).unwrap();
    let mut app = App::new(content);
    app.render();
    script(&mut app, r#"[{"tap": "action"}, {"key": "enter"}]"#);
    assert!(app.round_screen().is_none());
    let target = Target::cup(app.world());
    assert_eq!(app.target(), target);
}

fn trail_content() -> Content {
    let holes = vec![(
        "01_willow_bend.json".to_string(),
        include_str!("../../../content/holes/01_willow_bend.json").to_string(),
    )];
    Content::parse(&holes, include_str!("../../../content/clubs.json"), include_str!("../../../content/run.json")).unwrap()
}

fn finish_seed_five_opening(app: &mut App) {
    for (club, aim_deg, power) in [
        ("driver", -84.2894, 0.9496523),
        ("putter", -99.176216, 0.7613049),
        ("putter", -49.720097, 0.19255295),
    ] {
        app.submit(RoundInput::Swing(Swing {
            club: club.into(), aim_deg, power, accuracy: 0.0, spin: Spin::NONE, shot_type: ShotType::Normal,
        }));
        app.tick(DT);
        while app.world().phase == Phase::Moving {
            app.tick(DT);
        }
    }
}

#[test]
fn stamp_book_opens_from_title_and_saves_earned_stamps() {
    use crate::{Request, RoundScreen};
    use golf_sim::stamps::{Stamp, StampBook};

    let content = trail_content();
    let mut app = App::new(content);
    assert!(matches!(app.drain_requests().as_slice(), [Request::LoadStampBook]));
    let book = StampBook { earned: [Stamp::ChipIn].into_iter().collect(), ..StampBook::default() };
    app.merge_stamp_book(book.clone());

    script(&mut app, r#"[{"tap":"stamps"}]"#);
    assert_eq!(app.round_screen(), Some(RoundScreen::Stamps));
    script(&mut app, r#"[{"tap":"action"}]"#);
    assert_eq!(app.round_screen(), Some(RoundScreen::Title));
    script(&mut app, r#"[{"key":"b"}]"#);
    assert_eq!(app.round_screen(), Some(RoundScreen::Stamps));
    script(&mut app, r#"[{"key":"escape"}]"#);
    assert_eq!(app.round_screen(), Some(RoundScreen::Title));

    app.set_run_seed(5);
    script(&mut app, r#"[{"key":"g"},{"key":"2"},{"key":"enter"}]"#);
    finish_seed_five_opening(&mut app);
    let updated = StampBook { earned: [Stamp::ChipIn, Stamp::GoldenHour].into_iter().collect(), ..StampBook::default() };
    assert!(matches!(app.drain_requests().as_slice(), [Request::SaveStampBook(saved)] if saved == &updated));
    assert_eq!(app.stamp_book(), &updated);
    assert_eq!(app.run().unwrap().replay().starting_stamps, book);
}

#[test]
fn caddie_picker_accepts_only_unlocked_rungs_and_daily_stays_on_zero() {
    use golf_sim::stamps::{Stamp, StampBook};

    let mut app = App::new(trail_content());
    app.set_run_seed(5);
    script(&mut app, r#"[{"key":"g"},{"tap":"rung_right"},{"key":"right"}]"#);
    assert_eq!(app.run().unwrap().rung(), 0);

    script(&mut app, r#"[{"key":"escape"}]"#);
    app.merge_stamp_book(StampBook {
        earned: [Stamp::Trail].into_iter().collect(),
        ..StampBook::default()
    });
    script(&mut app, r#"[{"key":"g"},{"tap":"rung_right"},{"key":"right"}]"#);
    assert_eq!(app.run().unwrap().rung(), 1);
    script(&mut app, r#"[{"key":"left"}]"#);
    assert_eq!(app.run().unwrap().rung(), 0);
    script(&mut app, r#"[{"tap":"rung_right"},{"key":"1"}]"#);
    assert_eq!(app.run().unwrap().acorns(), 6);
    assert_eq!(app.run().unwrap().replay().rung, 1);

    let mut daily = App::new(trail_content());
    daily.merge_stamp_book(app.stamp_book().clone());
    daily.set_daily_date("2026-12-02".parse().unwrap());
    script(&mut daily, r#"[{"key":"d"},{"key":"right"}]"#);
    assert!(daily.run().unwrap().replay().daily);
    assert_eq!(daily.run().unwrap().rung(), 0);
    assert!(daily.run_layout(RunScreen::Caddie).rung_buttons.is_none());
}

#[test]
fn finishing_a_rung_saves_progress_even_without_a_new_stamp() {
    use crate::Play;
    use golf_sim::run::{Run, RunInput, RunReplay};
    use golf_sim::stamps::{Stamp, StampBook};

    // The v17 fixture's route and swings also finish rung 1, which changes
    // the opening balance but keeps the map and shot physics.
    let mut replay: RunReplay = serde_json::from_str(include_str!(
        "../../sim/tests/fixtures/goal-run-v17.json"
    )).unwrap();
    replay.version = RunReplay::VERSION;
    replay.rung = 1;
    replay.starting_stamps.earned.insert(Stamp::Trail);
    let content = trail_content();
    let run_content = content.run.clone().unwrap();
    let mut run = Run::from_replay_start(&replay, &content.clubs, run_content.clone()).unwrap();
    let (last, opening) = replay.inputs.split_last().unwrap();
    for input in opening {
        run.apply(input.clone()).unwrap();
    }
    let RunInput::Swing(swing) = last else { panic!("expected a finishing putt") };
    let mut app = App::with_play(content, Play::Run(Box::new(run)));
    let book = StampBook {
        earned: Stamp::ALL.into_iter().collect(),
        ..StampBook::default()
    };
    app.merge_stamp_book(book.clone());
    app.submit(RoundInput::Swing(swing.clone()));
    app.tick(DT);
    while app.world().phase == Phase::Moving {
        app.tick(DT);
    }
    let saved = StampBook { highest_rung_finished: 1, ..book };
    assert_eq!(app.stamp_book(), &saved);
    assert_eq!(saved.unlocked_rung(run_content.max_rung()), 2);
    assert!(app.drain_requests().iter().any(|request| {
        matches!(request, Request::SaveStampBook(book) if book == &saved)
    }));

    let played = app.run().unwrap();
    let recorded = serde_json::to_string(&played.replay()).unwrap();
    let replay: RunReplay = serde_json::from_str(&recorded).unwrap();
    let mut rebuilt = Run::from_replay_start(&replay, &app.content().clubs, run_content).unwrap();
    for input in &replay.inputs {
        rebuilt.apply(input.clone()).unwrap();
    }
    assert_eq!(rebuilt.finished_rung(), Some(1));
    assert_eq!(rebuilt.replay(), replay);
    assert_eq!(rebuilt.total(), played.total());
    assert_eq!(rebuilt.acorns(), played.acorns());
    assert_eq!(rebuilt.goals(), played.goals());
}

#[test]
fn daily_run_uses_its_start_date_and_saves_the_result_with_the_replay() {
    use golf_sim::stamps::{Stamp, StampBook};

    let mut app = App::new(trail_content());
    let date: DailyDate = "2026-12-02".parse().unwrap();
    let next: DailyDate = "2026-12-03".parse().unwrap();
    let book = StampBook { earned: [Stamp::ChipIn].into_iter().collect(), ..StampBook::default() };
    app.merge_stamp_book(book.clone());
    app.set_daily_date(date);
    app.set_daily_date(date);
    assert!(matches!(app.drain_requests().as_slice(), [Request::LoadStampBook, Request::LoadDailyBest(day)] if *day == date));

    script(&mut app, r#"[{"tap":"daily"},{"key":"3"},{"key":"enter"}]"#);
    let replay = app.run().unwrap().replay();
    assert_eq!(replay.seed, date.seed());
    assert!(replay.daily);
    assert_eq!(app.run().unwrap().caddie().unwrap().id, "rabbit");
    assert!(replay.starting_stamps.is_empty());
    assert_eq!(app.stamp_book(), &book);
    app.set_daily_date(next);
    assert!(matches!(app.drain_requests().as_slice(), [Request::LoadDailyBest(day)] if *day == next));
    app = round_trip(&mut app);

    for shot_type in ShotType::ALL.into_iter().chain(std::iter::repeat_n(ShotType::Normal, 20)) {
        if app.run_screen().is_some() {
            break;
        }
        app.submit(RoundInput::Swing(Swing {
            club: "wedge".into(), aim_deg: 0.0, power: 0.0, accuracy: 0.0,
            spin: Spin::NONE, shot_type,
        }));
        app.tick(DT);
        while app.world().phase == Phase::Moving {
            app.tick(DT);
        }
    }
    assert_eq!(app.run_screen(), Some(RunScreen::End));
    let best = app.daily_bests[&date];
    assert_eq!(best.holes_reached, 1);
    let requests = app.drain_requests();
    assert!(requests.iter().any(|req| matches!(req, Request::SaveDailyBest(day, result) if *day == date && *result == best)));
    assert!(requests.iter().any(|req| matches!(req, Request::SaveRunReplay(replay) if replay.seed == date.seed())));
    assert!(requests.iter().any(|req| matches!(req, Request::SaveStampBook(book) if book.earned.contains(&Stamp::ShotSampler))));
    round_trip(&mut app);

    script(&mut app, r#"[{"key":"enter"},{"key":"d"}]"#);
    assert_eq!(app.run().unwrap().replay().seed, next.seed());
}

fn round_trip(app: &mut App) -> App {
    // Compare the composited pixels directly, including the HUD and effects.
    let frame = app.frame();
    let json = serde_json::to_vec_pretty(&app.snapshot().unwrap()).unwrap();
    let state = serde_json::from_slice(&json).unwrap();
    let mut loaded = App::from_state(state, app.content().clone()).unwrap();
    assert_eq!(json, serde_json::to_vec_pretty(&loaded.snapshot().unwrap()).unwrap());

    let restored_frame = loaded.frame();
    assert_eq!((frame.w, frame.h), (restored_frame.w, restored_frame.h));
    assert!(frame.px == restored_frame.px, "the saved and restored frames differ");
    loaded
}

#[test]
fn snapshot_restores_hole_play_and_the_hotkey_requests_a_file() {
    let mut app = willow();
    app.stage_wind(golf_sim::V3::new(-0.5, 1.0, 0.0));
    script(&mut app, r#"[{"tap":"club_down"},{"key":"t"},{"key":"b"},{"hold":"left","secs":0.25}]"#);
    app.stage_touch(true);
    let loaded = round_trip(&mut app);
    assert_eq!(loaded.club().id, app.club().id);
    assert!(!loaded.is_auto_club());
    assert_eq!(loaded.target(), app.target());
    assert_eq!(loaded.spin(), app.spin());
    assert_eq!(loaded.shot_type(), ShotType::Punch);
    assert_eq!(loaded.world().wind, app.world().wind);

    script(&mut app, r#"[{"key":"f6"},{"key":"f6"}]"#);
    let requests = app.drain_requests();
    for (i, request) in requests.iter().enumerate() {
        let crate::Request::SaveState { path, state } = request else {
            panic!("expected a file request");
        };
        assert_eq!(path, &format!("out/state-{}.json", i + 1));
        assert_eq!(serde_json::to_vec(&**state).unwrap(), serde_json::to_vec(&app.snapshot().unwrap()).unwrap());
    }
    assert_eq!(requests.len(), 2);

    let target = app.target();
    for id in 0..3 {
        app.input(crate::Input::PointerDown { id, x: 70.0 + id as f32 * 10.0, y: 180.0 });
    }
    for id in 0..3 {
        app.input(crate::Input::PointerUp { id, x: 70.0 + id as f32 * 10.0, y: 180.0 });
    }
    assert_eq!(app.target(), target, "releasing the gesture leaves the aim alone");
    assert!(matches!(app.drain_requests().as_slice(),
        [crate::Request::SaveState { path, .. }] if path == "out/state-3.json"));
}

#[test]
fn snapshot_restores_pending_relief_and_replays_the_same_drop() {
    let mut app = willow();
    app.stage_ball(7.5, 11.5).unwrap();
    script(&mut app, r#"[{"tap":"unplayable"},{"wait":0.05}]"#);
    assert_eq!(app.world().phase, Phase::Relief);
    let mut loaded = round_trip(&mut app);
    let drop = r#"[{"tap":"drop_beside"},{"wait":0.1}]"#;
    script(&mut app, drop);
    script(&mut loaded, drop);
    assert_eq!(app.world().ball.pos, loaded.world().ball.pos);
    assert_eq!(app.world().phase, Phase::Aiming);
    assert_eq!(app.world().strokes, loaded.world().strokes);
}

#[test]
fn snapshot_restores_acorn_trail_with_an_earned_pouch_item() {
    use golf_sim::run::{Run, RunInput};

    let mut content = willow().content().clone();
    content.run = Some(golf_sim::content::parse_run_content(
        "run.json", include_str!("../../../content/run.json"), &content.clubs,
    ).unwrap());
    let mut run = Run::with_version(1, &content.clubs, content.run.clone().unwrap(), golf_sim::run::RunReplay::BALANCE_VERSION).unwrap();
    // Seed 1's opening hole. Take the consumable in the third slot, then the
    // right-hand trail node so the snapshot also needs the alternate seed.
    for (club, aim_deg, power) in [
        ("driver", -87.0, 0.95),
        ("mid_iron", -86.80602, 0.9),
        ("putter", -39.702904, 0.24),
    ] {
        run.apply(RunInput::Swing(Swing {
            club: club.into(), aim_deg, power, accuracy: 0.0, spin: Spin::NONE, shot_type: ShotType::Normal,
        })).unwrap();
    }
    run.apply(RunInput::Choose { index: 2 }).unwrap();
    let mut app = App::with_play(content, crate::Play::Run(Box::new(run)));
    app.show_run(golf_view::run::Screen::Route);
    let mut loaded_map = round_trip(&mut app);
    for (w, h) in [(195, 422), (146, 316), (480, 270), (422, 195)] {
        app.set_viewport(crate::Viewport::native(w, h));
        let targets = app.run_layout(golf_view::run::Screen::Route);
        let [left, right] = targets.cards() else {
            panic!("seed 1 should offer two routes after the opening hole");
        };
        for r in [left, right] {
            assert!(r.w >= 22 && r.h >= 22);
            assert!(r.x >= 0 && r.x + r.w <= w as i32);
            assert!(r.y >= 0 && r.y + r.h <= h as i32);
        }
        assert!(left.x + left.w <= right.x);
    }
    app.set_viewport(crate::Viewport::native(146, 316));
    app.stage_touch(true);
    let targets = app.run_layout(golf_view::run::Screen::Route);
    let right = targets.cards()[1];
    // Touch the label side of the highlighted stop, away from its flag badge.
    let (x, y) = (right.x + right.w - 2, right.y + right.h / 2);
    script(&mut app, &format!(r#"[{{"tap":[{x},{y}]}}]"#));
    script(&mut loaded_map, r#"[{"key":"2"}]"#);
    let run = app.run().unwrap();
    assert_eq!(run.index(), 1);
    assert_eq!(run.current_node(), 1);
    assert_eq!(run.pouch().len(), 1);
    assert_eq!(loaded_map.run().unwrap().replay(), run.replay());
    app.close_menus();

    app.stage_pouch_focus(Some(0));
    app.set_viewport(crate::Viewport::screen(390, 844, Some(2.0)));
    script(&mut app, r#"[{"wait":0.5},{"hold":"right","secs":0.25}]"#);
    let mut loaded = round_trip(&mut app);
    assert_eq!(loaded.run().unwrap().index(), 1);
    assert_eq!(loaded.ui().pouch.len(), 1);
    assert_eq!(loaded.use_item(0).unwrap(), app.use_item(0).unwrap());
    assert_eq!(serde_json::to_vec(&loaded.snapshot().unwrap()).unwrap(), serde_json::to_vec(&app.snapshot().unwrap()).unwrap());
}

mod touch_targets;


#[test]
fn trail_walk_tap_reveals_intro_without_recording_another_input() {
    use golf_view::run::Screen;
    use golf_sim::run::RunInput;

    let mut app = App::new(trail_content());
    app.set_run_seed(5);
    script(&mut app, r#"[{"tap":"play_run"},{"tap":"card2"},{"tap":"action"}]"#);
    app.drain_sounds();
    finish_seed_five_opening(&mut app);
    let effects = app.run_fx.frame();
    let acorns = effects.acorns.expect("opening acorn reward");
    assert!(acorns.gain);
    assert!(acorns.count < app.run().unwrap().acorns());
    assert_eq!(effects.stamp.map(|(stamp, _)| stamp), Some(golf_sim::stamps::Stamp::GoldenHour));
    assert!(app.drain_sounds().contains(&golf_view::sfx::Cue::AcornsChanged { gain: true }));
    assert_eq!(app.run_screen(), Some(Screen::Offer));
    script(&mut app, r#"[{"tap":"card1"}]"#);
    assert_eq!(app.run_screen(), Some(Screen::Route));
    let mut timed = App::from_state(app.snapshot().unwrap(), app.content().clone()).unwrap();
    script(&mut app, r#"[{"tap":"card1"},{"wait":0.15}]"#);
    assert!(app.run_fx.frame().walk.is_some());
    let replay = app.run().unwrap().replay();
    assert!(matches!(replay.inputs.last(), Some(RunInput::ChooseNode { .. })));
    script(&mut timed, r#"[{"tap":"card1"},{"wait":0.5}]"#);
    assert!(timed.run_fx.frame().walk.is_none());
    assert_eq!(timed.run_screen(), Some(Screen::Intro));
    assert_eq!(serde_json::to_vec(&timed.run().unwrap().replay()).unwrap(), serde_json::to_vec(&replay).unwrap());

    script(&mut app, r#"[{"tap":"action"}]"#);
    assert!(app.run_fx.frame().walk.is_none());
    assert_eq!(app.run_screen(), Some(Screen::Intro));
    assert_eq!(app.run().unwrap().replay(), replay);

    script(&mut app, r#"[{"tap":"action"}]"#);
    assert_eq!(app.run_screen(), None);
    assert_eq!(app.run().unwrap().replay(), replay);
}
