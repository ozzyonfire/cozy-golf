//! Golden input scripts: drive the app the way a player does.

use golf_sim::aim::{Target, auto_club};
use golf_sim::{Hole, Phase, RoundInput, ShotType, Spin, Swing, World, parse_clubs};

use crate::script::Step;
use crate::{App, Content};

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
    script(&mut app, r#"[{"wait": 12}]"#);
    assert_eq!(app.world().phase, Phase::Aiming, "the ball comes to rest");
    assert!(app.world().ball.pos.dist_xy(start) > 5.0);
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
