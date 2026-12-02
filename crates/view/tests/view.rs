use golf_view::art::Art;

#[test]
fn art_parses_and_has_every_sprite_the_renderer_uses() {
    let art = Art::load().unwrap_or_else(|e| panic!("{}", e.join("\n")));
    let names = Art::get().names();
    for needed in ["ball", "peg", "tee_marker", "golfer_address", "golfer_back", "golfer_follow", "golfer_cheer", "flag_a", "flag_b"] {
        assert!(names.contains(&needed), "missing sprite {needed}");
    }
    drop(art);
}

use golf_sim::{Hole, World, parse_clubs};
use golf_view::{Camera, Scene, native_size};

fn world() -> World {
    hole_world("01_willow_bend")
}

fn hole_world(id: &str) -> World {
    let root = concat!(env!("CARGO_MANIFEST_DIR"), "/../../content");
    let hole = Hole::parse("h", &std::fs::read_to_string(format!("{root}/holes/{id}.json")).unwrap()).unwrap();
    let clubs = parse_clubs("c", &std::fs::read_to_string(format!("{root}/clubs.json")).unwrap()).unwrap();
    World::new(hole, clubs, 1)
}

#[test]
fn desktop_preview_frames_the_landing_between_the_top_cards() {
    use golf_sim::{ShotType, Spin, Swing};
    use golf_view::{Canvas, Ui, palette};

    let world = hole_world("05_foxglove_ridge");
    let swing = Swing {
        club: "3_wood".into(),
        power: 0.7,
        aim_deg: world.aim_to_cup_deg(),
        accuracy: 0.0,
        spin: Spin::NONE,
        shot_type: ShotType::Normal,
    };
    let landing = world.simulate(&swing).aim_point().unwrap();
    let mut ui = Ui::idle(&world);
    ui.club = "3-Wood".into();
    ui.landing = Some(landing);
    let mut scene = Scene::new();
    scene.set_viewport(480, 270);
    scene.rig.snap(&world);

    let mut canvas = Canvas::new(480, 270, palette::INK);
    scene.render_world(&world, &ui, &mut canvas);
    let (_, y) = scene.world_to_screen(landing);
    assert!((7.0..37.0).contains(&y), "{y}");
    let camera = scene.rig.camera();
    scene.render_world(&world, &ui, &mut canvas);
    assert_eq!(scene.rig.camera(), camera);
    scene.rig.pan(&world, 0.0, 50.0);
    let manual = scene.rig.camera();
    scene.render_world(&world, &ui, &mut canvas);
    assert_eq!(scene.rig.camera(), manual);
}

#[test]
fn tap_unprojects_back_to_the_ground_point() {
    let w = world();
    let cam = Camera { ox: 200.0, oy: 60.0, detail: 1.0 };
    for p in [w.hole.cup, w.hole.tee, w.hole.on_ground(8.3, 6.1)] {
        let (sx, sy) = cam.project(p);
        let back = cam.unproject(&w.hole, sx, sy);
        assert!(back.dist_xy(p) < 0.05, "{p:?} -> {back:?}");
    }
}

#[test]
fn native_size_picks_integer_scale_per_device() {
    // Inputs are physical pixels (CSS px x devicePixelRatio on the web).
    assert_eq!(native_size(960.0, 540.0), (480, 270, 2));
    assert_eq!(native_size(1920.0, 1080.0), (384, 216, 5));
    assert_eq!(native_size(1170.0, 2532.0), (195, 422, 6));
    assert_eq!(native_size(2532.0, 1170.0), (422, 195, 6));
    assert_eq!(native_size(1080.0, 2400.0), (216, 480, 5));
    assert_eq!(native_size(300.0, 200.0), (300, 200, 1));
    // Pinch range on an iPhone: from ~390 px wide (3x) to ~146 px wide (8x).
    assert_eq!(golf_view::scale_range(1170.0, 2532.0), (3, 9));
}

#[test]
fn camera_never_leaves_the_map_when_panning() {
    let w = world();
    let mut scene = Scene::new();
    scene.set_viewport(golf_view::W, golf_view::H);
    scene.rig.snap(&w);
    let start = scene.rig.camera();
    scene.rig.pan(&w, 10_000.0, 0.0);
    let far = scene.rig.camera();
    scene.rig.pan(&w, -20_000.0, 0.0);
    let other = scene.rig.camera();
    assert!(far.ox > start.ox && other.ox < start.ox, "{start:?} {far:?} {other:?}");
    scene.rig.pan(&w, 0.0, 10_000.0);
    let top = scene.rig.camera();
    scene.rig.pan(&w, 0.0, 10_000.0);
    assert_eq!(scene.rig.camera().oy, top.oy, "clamped at the top edge");
    // Wider than the map: horizontal is locked to centre.
    scene.set_viewport(600, 300);
    scene.rig.snap(&w);
    let c = scene.rig.camera();
    scene.rig.pan(&w, 300.0, 0.0);
    assert_eq!(scene.rig.camera().ox, c.ox);
}

#[test]
fn putting_closeup_fits_ball_and_cup_and_yields_to_manual_pan() {
    use golf_sim::{Phase, Surface};
    use golf_view::{Rig, camera::PUTT_DETAIL, display::Display};

    let mut world = world();
    world.ball.pos = world.hole.on_ground(9.55, 4.55);
    assert_eq!(world.surface(), Surface::Green);
    assert!(Rig::putting_framing(&world, true));
    assert!(!Rig::putting_framing(&world, false));
    for (w, h) in [(1170, 2532), (960, 540)] {
        let base = Display::new(w, h, 0);
        let min_scale = base.world.scale.div_ceil(PUTT_DETAIL as u32);
        let zoom = Rig::putting_zoom(&world, &base, min_scale);
        let display = Display::new(w, h, zoom);
        // The close-up green is never smaller on screen than the regular view.
        assert!(display.world.scale as f32 * PUTT_DETAIL >= base.world.scale as f32, "{display:?}");
        let mut scene = Scene::new();
        scene.set_display(&display);
        scene.rig.set_putting(&world, true, true);
        assert_eq!(scene.rig.camera().detail, PUTT_DETAIL);
        for point in [world.ball.pos, world.hole.cup] {
            let (x, y) = scene.world_to_screen(point);
            let scale = display.world.scale as f32;
            let (x, y) = display.ui.native(
                display.world.x as f32 + x * scale,
                display.world.y as f32 + y * scale,
            );
            assert!(x >= 36.0 && x <= base.ui.w as f32 - 36.0, "{x}");
            assert!(y >= 64.0 && y <= base.ui.h as f32 - 76.0, "{y}");
        }
        let automatic = scene.rig.camera();
        scene.rig.pan(&world, 100.0, 0.0);
        let manual = scene.rig.camera();
        assert_ne!(manual, automatic);
        scene.rig.on_step(&world, &[]);
        assert_eq!(scene.rig.camera(), manual);
        scene.rig.recenter();
        for _ in 0..10 {
            scene.rig.on_step(&world, &[]);
        }
        let partway = scene.rig.camera();
        assert!(partway.ox < manual.ox && partway.ox > automatic.ox, "recentring eases back: {partway:?}");
        for _ in 0..120 {
            scene.rig.on_step(&world, &[]);
        }
        assert_eq!(scene.rig.camera(), automatic);

        scene.rig.pan(&world, 100.0, 0.0);
        world.phase = Phase::Holed;
        assert!(!Rig::putting_framing(&world, true));
        scene.set_display(&base);
        scene.rig.set_putting(&world, false, true);
        let mut normal = Scene::new();
        normal.set_display(&base);
        normal.rig.snap(&world);
        assert_eq!(scene.rig.camera(), normal.rig.camera());
        assert_eq!(scene.rig.camera().detail, 1.0);
        assert!(!scene.rig.manual);
        world.phase = Phase::Aiming;
    }
    world.ball.pos = world.hole.tee;
    assert!(!Rig::putting_framing(&world, true));
}

#[test]
fn putt_dots_follow_the_initial_fraction_of_a_bending_path() {
    use golf_sim::{PathPoint, V3};

    let path = [(0.0, 0.0), (1.0, 0.0), (1.0, 3.0)]
        .map(|(x, y)| PathPoint { pos: V3::new(x, y, 0.0), airborne: false });
    let dots = golf_view::putt_preview(&path);
    assert!(dots.iter().any(|p| p.pos.x < 1.0 && p.pos.y == 0.0));
    let last = dots.last().unwrap().pos;
    assert_eq!(last.x, 1.0);
    assert!(last.y > 0.4 && last.y <= 0.6);
}

#[test]
fn laser_line_keeps_the_full_putt_roll_for_rendering() {
    use golf_sim::{PathPoint, V3, content::ItemEffect};

    let mut world = world();
    let path = [0.0, 1.0, 3.0].map(|x| PathPoint {
        pos: V3::new(x, 0.0, 0.0),
        airborne: false,
    });
    let ordinary = golf_view::preview_path(&world, true, path.to_vec());
    assert!(ordinary.last().unwrap().pos.x <= 1.2);
    world.use_item(ItemEffect::LaserLine).unwrap();
    let full = golf_view::preview_path(&world, true, path.to_vec());
    assert_eq!(full.last().unwrap().pos, path[2].pos);
}

#[test]
fn zoom_keeps_the_hud_in_place_and_reuses_its_pixels() {
    use golf_view::{Ui, display::Display};

    let world = world();
    let mut ui = Ui::idle(&world);
    ui.touch = true;
    ui.toast = Some("Birdie!".into());
    let mut scene = Scene::new();

    for (w, h) in [(1170, 2532), (960, 540), (2532, 1170)] {
        let base = Display::new(w, h, 0);
        assert!(scene.render_ui(&world, &ui, base.ui));
        let pixels = scene.ui_canvas().px.clone();

        for zoom in [i32::MIN, 0, i32::MAX] {
            let display = Display::new(w, h, zoom);
            assert_eq!(display.ui, base.ui);
            scene.set_display(&display);
            scene.rig.snap(&world);
            assert!(!scene.render_ui(&world, &ui, display.ui));
            assert_eq!(scene.ui_canvas().px, pixels);

            let (_, ball_y) = scene.world_to_screen(world.ball.pos);
            let physical_y = display.world.y as f32 + ball_y * display.world.scale as f32;
            let (_, hud_y) = display.ui.native(0.0, physical_y);
            let layout = golf_view::hud::layout(base.ui.w, base.ui.h, &ui.club, true, ui.touch);
            assert!(hud_y < layout.meter.y as f32, "{w}x{h} zoom {zoom}");
        }

        ui.muted = !ui.muted;
        assert!(scene.render_ui(&world, &ui, base.ui));
        assert_ne!(scene.ui_canvas().px, pixels);
    }
}

#[test]
fn zoom_keeps_run_overlay_pixels_and_hit_targets_fixed() {
    use golf_sim::{content::parse_run_content, run::Run};
    use golf_view::{Canvas, Rgba, Ui, display::Display, run::{Screen, layout}};

    let clubs = world().clubs;
    let content = parse_run_content("run.json", include_str!("../../../content/run.json"), &clubs).unwrap();
    let run = Run::new(1, &clubs, content).unwrap();
    let ui = Ui::idle(run.world());
    let mut scene = Scene::new();

    for (w, h) in [(1170, 2532), (960, 540)] {
        let min = Display::new(w, h, i32::MIN);
        let max = Display::new(w, h, i32::MAX);
        assert_ne!(min.world.scale, max.world.scale);
        assert_eq!(min.ui, max.ui);

        for screen in [Some(Screen::Start), None] {
            let mut render = |display: Display| {
                scene.set_display(&display);
                let mut course = Canvas::new(display.world.w, display.world.h, Rgba(0, 0, 0, 255));
                let changed = match screen {
                    Some(screen) => scene.render_run(&run, screen, false, None, false, Default::default(), &mut course, display.ui),
                    None => scene.render_run_play(&run, &ui, Default::default(), &mut course, display.ui),
                };
                (changed, scene.ui_canvas().px.clone())
            };
            let (changed, pixels) = render(min);
            assert!(changed);
            assert_eq!(render(max), (false, pixels));
        }

        let start = layout(min.ui.w, min.ui.h, Screen::Start, 0).action.unwrap();
        let physical_x = min.ui.x + (start.x + start.w / 2) * min.ui.scale as i32;
        let physical_y = min.ui.y + (start.y + start.h / 2) * min.ui.scale as i32;
        let (x, y) = max.ui.native(physical_x as f32, physical_y as f32);
        assert!(start.contains(x, y));
    }
}

#[test]
fn spin_control_maps_the_ball_face_and_clears_at_center() {
    use golf_sim::Spin;
    use golf_view::hud::{layout, spin_at};

    let ball = layout(146, 316, "Driver", true, true).spin.unwrap();
    let (x, y, r) = (ball.cx, ball.cy, ball.r);
    assert_eq!(spin_at(ball, x, y), Spin::NONE);
    assert_eq!(spin_at(ball, x, y - r).top, 1.0);
    assert_eq!(spin_at(ball, x, y + r).top, -1.0);
    // Real golf: strike left of centre fades right, right of centre draws left.
    assert_eq!(spin_at(ball, x - r, y).side, 1.0);
    assert_eq!(spin_at(ball, x + r, y).side, -1.0);
    assert!(layout(146, 316, "Putter", false, true).spin.is_none());
}
