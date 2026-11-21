# Cozy Golf: agent guide

Cozy isometric pixel-art golf (roguelike direction). Rust + macroquad. Built
"agent-native": every behaviour can be run, seen and verified headlessly
through one deterministic driver.

## Layout

| crate | role | may depend on |
|---|---|---|
| `crates/sim` (`golf-sim`) | rules + physics: `World::step(Option<&Swing>) -> Vec<Event>` at a fixed 60 Hz | serde, libm only |
| `crates/view` (`golf-view`) | `Scene::render(world, ui)` → pixels, all software at 480×270: cached terrain layer (per-pixel materials, animated water + cloud shadows), depth-sorted sprites, fx, in-canvas HUD | sim |
| `crates/driver` (`golf-driver`) | headless CLI: validate / run / best / autoplay, JSON out, PNG screenshots | sim, view |
| `crates/game` (`golf`) | macroquad host only: window, input, builds `Ui`, uploads the software frame as a texture | sim, view, macroquad |
| `content/` | holes (`holes/*.json`), clubs, hand-drawn sprites (`art/sprites.txt`), example shot scripts | n/a |

## Hard rules

1. **The sim is pure.** No macroquad, no clock, no filesystem, no global or
   time-seeded RNG in `crates/sim`. All randomness comes from `rng::Rng` seeded
   by the world seed. Use `math::{sin,cos,sqrt,atan2}` (libm), never `f32::sin`,
   so native and wasm produce identical results and replays stay valid.
2. **Only `Swing` goes in.** Anything the player can do must be expressible
   as sim input, or the driver can't reproduce it.
3. **One renderer.** Everything on screen, HUD included, is drawn by
   `golf_view::Scene` into a `Canvas`. Never draw with macroquad, or driver
   screenshots stop matching what players see. Effects (`fx.rs`) are driven only
   by sim events + ticks with a seeded RNG, so they're deterministic too.
4. **Content errors are diagnostics, not panics.** Extend `content.rs` checks
   with a location and a hint.
5. **Palette discipline.** Colours come from `view/src/palette.rs` ramps. Flat
   ground sits on whole ramp steps; dithering is for slopes, patterns, patches.
6. **Frame budget.** `cargo drive bench` must stay "ok" (< 4 ms native).

## The loop (use this to verify every change)

```sh
cargo drive validate                                   # content check, compiler-style errors
cargo test -p golf-sim                                 # determinism, settling, diagnostics
cargo drive run --hole content/holes/01_willow_bend.json \
  --shot '{"club":"driver","power":0.9}' --png out/a.png      # JSON report + screenshot
cargo drive run --hole ... --shots content/shots/03_example.json --frames out/f --every 6
cargo drive run --replay replays/01_willow_bend.json --png out/r.png   # replay a game round
cargo drive best --hole ... [--shots prefix.json] [--club iron]  # search for the best next shot
cargo drive autoplay --hole ...                        # bot plays it; verdict on par/finishability
cargo drive run --hole ... --shot ... --contact out/s.png --every 5 --settle 40 \
  [--crop x,y,w,h]                                     # motion as one sheet; crop zooms ×3
cargo drive run --hole ... --png out/a.png --preview '{"club":"driver","power":0.8}' \
  --charging true --toast "Birdie!" [--crop ...] [--hud false]   # stage any UI state
cargo drive art                                        # every sprite on a labelled sheet
cargo drive bench --hole ...                           # ms per frame vs budget
```

Art review loop: change art/palette/terrain → `cargo drive art` and a `--png`
(plus `--crop` on the detail) → look at it → iterate. For motion use `--contact`.

Shots: `{"club", "power" 0..1, "aim_deg"?}` (absolute, world space, 0° = +x)
or `"aim_offset_deg"` relative to the cup; default aims at the cup. Look at the
PNGs (Read tool) to check visuals. After tuning physics or editing a hole, run
`autoplay` on every hole and read the `verdict`.

## Content format (holes)

`surface` rows: `T` tee, `F` fairway, `R` rough, `G` green, `S` sand,
`W` water, `#` out of bounds (trees). `height` rows: digits 0-9 (¼ tile each),
same shape. Corners average neighbouring tiles, so terrain is smooth slopes;
ponds are water tiles set lower than their banks (depth shading uses this).
`tee`/`cup` are `[column, row]`. Optional `wind: [x, y]`, otherwise it's rolled
from the seed. Row 0 / column 0 is the back (top) corner on screen; +x runs
down-right, +y runs down-left.

## Art

- Hand-drawn sprites: `content/art/sprites.txt`, one palette char per pixel
  (chars defined in `palette::sprite_color`), `outline` adds an ink border.
- Procedural sprites (`view/src/art.rs`): oaks, blossom, pines, bushes, rocks
  as sphere-shaded blobs dithered onto palette ramps.
- Decor placement is deterministic from the hole fingerprint (`terrain.rs`).
- Surface borders are smoothed + noise-warped in `Hole::surface_at`. Physics
  uses the same function, so what you see is what the ball hits.

## Builds

- Native: `cargo play` (F5 reloads content from disk; finishing a hole writes `replays/<hole>.json`).
- Web preview: `scripts/web.sh [serve|zip]` → `web/dist/` (index.html + gl.js + golf.wasm).
  The zip uploads to itch.io as an HTML5 game.
