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
