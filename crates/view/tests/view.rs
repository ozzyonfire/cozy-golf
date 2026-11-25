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
    let root = concat!(env!("CARGO_MANIFEST_DIR"), "/../../content");
    let hole = Hole::parse("h", &std::fs::read_to_string(format!("{root}/holes/01_willow_bend.json")).unwrap()).unwrap();
    let clubs = parse_clubs("c", &std::fs::read_to_string(format!("{root}/clubs.json")).unwrap()).unwrap();
    World::new(hole, clubs, 1)
}

#[test]
fn tap_unprojects_back_to_the_ground_point() {
    let w = world();
    let cam = Camera { ox: 200.0, oy: 60.0 };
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
            let layout = golf_view::hud::layout(base.ui.w, base.ui.h, &ui);
            assert!(hud_y < layout.meter.y as f32, "{w}x{h} zoom {zoom}");
        }

        ui.muted = !ui.muted;
        assert!(scene.render_ui(&world, &ui, base.ui));
        assert_ne!(scene.ui_canvas().px, pixels);
    }
}
