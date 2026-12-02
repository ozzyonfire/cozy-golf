//! Run with `cargo test -p golf-app phone_touch_targets -- --nocapture`.
use std::borrow::Cow;

use golf_sim::content::{Reward, parse_run_content};
use golf_sim::{HoleScore, RoundInput, RoundTotal, ShotType, Spin, Swing};
use golf_view::{
    hud::{self, Circle, Rect},
    round, run,
};

use super::{club_index, clubs, hole, script, willow};
use crate::{App, Input};

const W: usize = 195;
const H: usize = 422;
// At 6 physical pixels per native pixel and DPR 3, 22 native px is 44 pt.
const MIN: f32 = 22.0;

#[derive(Clone, Copy)]
enum Shape {
    Rect(Rect),
    Circle(Circle),
}

impl Shape {
    fn short_side(self) -> f32 {
        match self {
            Shape::Rect(r) => r.w.min(r.h) as f32,
            Shape::Circle(c) => 2.0 * c.r,
        }
    }

    fn overlaps(self, other: Self) -> bool {
        match (self, other) {
            (Shape::Rect(a), Shape::Rect(b)) => {
                a.x < b.x + b.w && b.x < a.x + a.w && a.y < b.y + b.h && b.y < a.y + a.h
            }
            (Shape::Circle(a), Shape::Circle(b)) => a.dist(b.cx, b.cy) <= a.r + b.r,
            (Shape::Circle(c), Shape::Rect(r)) | (Shape::Rect(r), Shape::Circle(c)) => {
                let x = c.cx.clamp(r.x as f32, (r.x + r.w) as f32);
                let y = c.cy.clamp(r.y as f32, (r.y + r.h) as f32);
                let d = c.dist(x, y);
                d < c.r || (d == c.r && r.contains(x, y))
            }
        }
    }

    fn fits(self, w: usize, h: usize) -> bool {
        match self {
            Shape::Rect(r) => {
                r.x >= 0 && r.y >= 0 && r.x + r.w <= w as i32 && r.y + r.h <= h as i32
            }
            Shape::Circle(c) => {
                c.cx - c.r >= 0.0
                    && c.cy - c.r >= 0.0
                    && c.cx + c.r <= w as f32
                    && c.cy + c.r <= h as f32
            }
        }
    }
}

type Target<'a> = (&'a str, Shape);

fn audit(
    w: usize,
    h: usize,
    screen: &str,
    fixed: &[Target<'_>],
    course: &[Target<'_>],
    failures: &mut Vec<String>,
) {
    println!("{w}x{h} touch / {screen}");
    for (i, &(name, shape)) in fixed.iter().enumerate() {
        let overlaps: Vec<_> = fixed
            .iter()
            .enumerate()
            .filter(|&(j, (_, other))| j != i && shape.overlaps(*other))
            .map(|(_, (name, _))| *name)
            .collect();
        let min = shape.short_side();
        println!("  {name:15} {min:4} px   overlaps {overlaps:?}");
        if min < MIN || !shape.fits(w, h) || !overlaps.is_empty() {
            failures.push(format!(
                "{w}x{h} / {screen} / {name}: {min} px, fits={}, overlaps={overlaps:?}",
                shape.fits(w, h)
            ));
        }
    }
    // Camera-relative drag handles can pass behind fixed buttons or off screen
    // during a pan. The input paths give the HUD first refusal. The two relief
    // circles may also intersect since both start the very same marker drag.
    for (i, &(name, shape)) in course.iter().enumerate() {
        let overlaps: Vec<_> = fixed
            .iter()
            .chain(course)
            .enumerate()
            .filter(|&(j, (_, other))| j != fixed.len() + i && shape.overlaps(*other))
            .map(|(_, (name, _))| *name)
            .collect();
        let min = shape.short_side();
        println!("  {name:15} {min:4.1} px   overlaps {overlaps:?} (course drag)");
        if min < MIN {
            failures.push(format!("{screen} / {name}: {min} px"));
        }
    }
}

fn hud_targets(lay: hud::Layout) -> Vec<Target<'static>> {
    let mut targets = vec![
        ("club_up", Shape::Rect(lay.club_up)),
        ("club_down", Shape::Rect(lay.club_down)),
        ("swing", Shape::Circle(lay.swing)),
        ("sound", Shape::Rect(lay.sound)),
        ("pouch1", Shape::Rect(lay.pouch[0])),
        ("pouch2", Shape::Rect(lay.pouch[1])),
        ("unplayable", Shape::Rect(lay.unplayable)),
    ];
    if let Some(ball) = lay.spin {
        targets.push(("spin", Shape::Circle(ball)));
    }
    if let Some(shots) = lay.shots {
        targets.extend(
            ["normal", "punch", "flop"]
                .into_iter()
                .zip(shots.map(Shape::Rect)),
        );
    }
    targets
}

#[test]
fn phone_touch_targets() {
    let mut failures = Vec::new();
    let clubs = clubs();
    let run_content = parse_run_content(
        "run.json",
        include_str!("../../../../content/run.json"),
        &clubs,
    )
    .unwrap();
    let mut bag: Vec<_> = clubs
        .iter()
        .map(|club| (club.name.as_str(), club.launch_deg > 0.0))
        .collect();
    bag.extend(
        run_content
            .upgrades()
            .iter()
            .filter_map(|upgrade| match &upgrade.reward {
                Reward::Club { base, .. } => {
                    let club = clubs.iter().find(|club| &club.id == base).unwrap();
                    Some((upgrade.name.as_str(), club.launch_deg > 0.0))
                }
                _ => None,
            }),
    );
    for (w, h) in [(W, H), (146, 316), (422, 195)] {
        for &(name, spin) in &bag {
            let lay = hud::layout(w, h, name, spin, true);
            audit(w, h, name, &hud_targets(lay), &[], &mut failures);
        }
    }

    let mut app = willow();
    app.input(Input::Resize {
        w: 1170,
        h: 2532,
        dpi: 3.0,
    });
    app.stage_touch(true);
    app.render();
    assert_eq!(
        (app.display.ui.w, app.display.ui.h, app.display.ui.scale),
        (W, H, 6)
    );
    let lay = app.hud_layout();
    // One canvas-wide target while the meter runs, with the sound button
    // subtracted by dispatch order. Other aim controls are inactive.
    audit(
        W,
        H,
        "meter",
        &[("sound", Shape::Rect(lay.sound))],
        &[],
        &mut failures,
    );
    println!("  meter tap     {W:4} px   overlaps [] (canvas minus sound)");
    // In flight the club and swing graphics have no active action.
    audit(
        W,
        H,
        "ball in flight",
        &[("sound", Shape::Rect(lay.sound))],
        &[],
        &mut failures,
    );

    for zoom in [0, -100, 100] {
        app.stage_zoom(Some(zoom));
        app.render();
        let ring = to_ui(&app, app.landing_target().unwrap());
        audit(
            W,
            H,
            "aim with course ring",
            &hud_targets(app.hud_layout()),
            &[("ring", Shape::Circle(ring))],
            &mut failures,
        );
    }

    let mut app = hole(
        "03_lily_pond.json",
        include_str!("../../../../content/holes/03_lily_pond.json"),
    );
    app.input(Input::Resize {
        w: 1170,
        h: 2532,
        dpi: 3.0,
    });
    app.stage_touch(true);
    app.submit(RoundInput::Swing(Swing {
        club: "driver".into(),
        aim_deg: -61.0,
        power: 0.55,
        accuracy: 0.0,
        spin: Spin::NONE,
        shot_type: ShotType::Normal,
    }));
    app.wait(15.0);
    let spot = app
        .world()
        .relief_options(app.relief_distance)
        .unwrap()
        .line
        .unwrap();
    let lay = hud::relief_layout(W, H);
    let relief = [
        ("drop_beside", Shape::Rect(lay.choices[0])),
        ("back_on_line", Shape::Rect(lay.choices[1])),
        ("replay", Shape::Rect(lay.choices[2])),
        ("sound", Shape::Rect(lay.sound)),
    ];
    for zoom in [0, -100, 100] {
        app.stage_zoom(Some(zoom));
        app.render();
        let [spot, badge] = app
            .scene
            .relief_marker_targets(spot, app.course_touch_radius())
            .map(|c| Shape::Circle(to_ui(&app, c)));
        audit(
            W,
            H,
            "relief",
            &relief,
            &[("relief spot", spot), ("relief badge 2", badge)],
            &mut failures,
        );
    }
    // The thin ray is a continuous course drag gesture, like pan or pinch.
    // The badge is the thumb-sized place to start the same move precisely.

    // Also exercise pagination on the reference phone with enough scores to
    // put both arrows on the same page, as custom rounds can be longer.
    let scores = vec![
        HoleScore {
            name: "Willow Bend".into(),
            par: 4,
            strokes: Some(4)
        };
        27
    ];
    for screen in [
        round::Screen::Title,
        round::Screen::Intro,
        round::Screen::Holed,
        round::Screen::Scorecard,
        round::Screen::Summary,
    ] {
        for page in [0, 1, 2] {
            let lay = round::layout(
                W,
                H,
                &round::Ui {
                    screen,
                    index: 0,
                    scores: Cow::Borrowed(&scores),
                    total: RoundTotal::from_scores(&scores),
                    best_round: None,
                    best_holes: Cow::Borrowed(&[]),
                    page,
                    muted: false,
                    daily_date: Some("2026-12-02".into()),
                },
            );
            let mut targets = vec![
                ("action", Shape::Rect(lay.action)),
                ("sound", Shape::Rect(lay.sound)),
            ];
            for (name, rect) in [
                ("play_run", lay.play_run),
                ("stamps", lay.stamps),
                ("daily", lay.daily),
                ("previous", lay.previous),
                ("next", lay.next),
            ] {
                targets.extend(rect.map(|r| (name, Shape::Rect(r))));
            }
            audit(
                W,
                H,
                &format!("round {screen:?} / page {}", lay.page + 1),
                &targets,
                &[],
                &mut failures,
            );
            if !matches!(screen, round::Screen::Scorecard | round::Screen::Summary) {
                break;
            }
        }
    }

    for (w, h) in [(195, 422), (146, 316), (480, 270)] {
        audit(
            w,
            h,
            "stamp book",
            &[("back", Shape::Rect(golf_view::stamps::back_button(w, h)))],
            &[],
            &mut failures,
        );
    }

    for (screen, count) in [
        (run::Screen::Start, 0),
        (run::Screen::Offer, 2),
        (run::Screen::Offer, 3),
        (run::Screen::Route, 2),
        (run::Screen::Route, 3),
        (run::Screen::Clubhouse, 3),
        (run::Screen::Meadow, 2),
        (run::Screen::Meadow, 3),
        (run::Screen::Intro, 0),
        (run::Screen::End, 0),
        (run::Screen::End, 8),
    ] {
        let lay = run::layout(W, H, screen, count);
        let mut targets: Vec<_> = lay
            .action
            .map(|r| ("action", Shape::Rect(r)))
            .into_iter()
            .collect();
        targets.extend(lay.rest.map(|r| ("rest", Shape::Rect(r))));
        targets.extend(
            ["card1", "card2", "card3"]
                .into_iter()
                .zip(lay.cards().iter().copied().map(Shape::Rect)),
        );
        let selectable = if screen == run::Screen::End { 0 } else { count };
        assert_eq!(lay.cards().len(), selectable);
        audit(
            W,
            H,
            &format!("run {screen:?} / {count} cards"),
            &targets,
            &[],
            &mut failures,
        );
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

fn to_ui(app: &App, c: Circle) -> Circle {
    let world = app.display.world;
    let ui = app.display.ui;
    let (cx, cy) = ui.native(
        world.x as f32 + c.cx * world.scale as f32,
        world.y as f32 + c.cy * world.scale as f32,
    );
    Circle {
        cx,
        cy,
        r: c.r * world.scale as f32 / ui.scale as f32,
    }
}

#[test]
fn padded_hud_areas_receive_real_touch_input() {
    let mut app = willow();
    app.stage_touch(true);
    let lay = app.hud_layout();
    let index = club_index(&app);
    let x = lay.club.x + 5;
    let y = lay.club_down.y + lay.club_down.h - 1;
    assert!(!lay.club.contains(x as f32, y as f32));
    script(&mut app, &format!(r#"[{{"tap":[{x},{y}]}}]"#));
    assert_eq!(club_index(&app), index - 1);
    let y = app.hud_layout().club_up.y;
    script(&mut app, &format!(r#"[{{"tap":[{x},{y}]}}]"#));
    assert_eq!(club_index(&app), index);
    let punch = app.hud_layout().shots.unwrap()[1];
    script(
        &mut app,
        &format!(r#"[{{"tap":[{},{}]}}]"#, punch.x + punch.w / 2, punch.y),
    );
    assert_eq!(app.shot_type, ShotType::Punch);
}
