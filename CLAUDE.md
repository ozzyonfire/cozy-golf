# Cozy Golf: agent guide

Cozy top-down pixel-art golf (roguelike direction), built for phones in
portrait first. Rust + macroquad. Built
"agent-native": every behaviour can be run, seen and verified headlessly
through one deterministic driver. The reasoning behind the rules below is
in `docs/ENGINE.md`; read it before changing architecture.

## Layout

| crate | role | may depend on |
|---|---|---|
| `crates/sim` (`golf-sim`) | rules + physics: `World::step(Option<&Swing>) -> Vec<Event>` at a fixed 60 Hz | serde, libm only |
| `crates/view` (`golf-view`) | `Scene` → pixels, all software at the native size (phone portrait 195×422 reference, adapts per device): cached terrain layer (per-pixel materials, animated water + cloud shadows), depth-sorted sprites, fx, in-canvas HUD | sim, serde |
| `crates/app` (`golf-app`) | everything the player interacts with, headless: `App::input(Input)`, `App::tick(dt)`, `App::render()`/`ui()`; target, AUTO club, spin, shot type, meter taps, pointer/pinch/key gestures, relief panel, menus, preview cache, camera; queues sound cues and file `Request`s for the host | sim, view, serde |
| `crates/driver` (`golf-driver`) | headless CLI: validate / run / play / best / autoplay, JSON out, PNG screenshots; stages every screen through `App` | sim, view, app |
| `crates/game` (`golf`) | thin macroquad host: maps window/touch/mouse/keys to `golf_app::Input`, ticks the app, uploads its canvases, plays sounds, reads and writes records, replays, stamp books and daily bests | sim, view, app, macroquad |
| `content/` | holes (`holes/*.json`), clubs, hand-drawn sprites (`art/sprites.txt`), example shot scripts | n/a |

## Hard rules

1. **The sim is pure.** No macroquad, no clock, no filesystem, no global or
   time-seeded RNG in `crates/sim`. All randomness comes from `rng::Rng` seeded
   by the world seed. Use `math::{sin,cos,sqrt,atan2}` (libm), never `f32::sin`,
   so native and wasm produce identical results and replays stay valid.
   `crates/app` follows the same rules: the host passes `dt`, the Acorn Trail
   seed, UTC date and file contents in, and serves the app's `Request`s. Interaction
   logic goes in `golf-app`, never in `crates/game`, so the driver runs it.
2. **Only `Swing` goes into hole physics.** The round wraps swings in
   `RoundInput::Swing` and takes an explicit `RoundInput::Advance` between
   holes. `RoundInput::DeclareUnplayable` and `RoundInput::Relief` (and their
   run equivalents) carry relief decisions. `RunInput::ChooseCaddie`,
   `RunInput::Choose` and `RunInput::ChooseNode` record caddie, upgrade and trail choices. `Buy`, `Rest`, and
   `Leave` record clubhouse actions. `RunInput::ChooseEvent` records a
   meadow choice. All gameplay decisions must be
   reproducible by the driver.
3. **One renderer.** Everything on screen, HUD included, is drawn by
   `golf_view::Scene` into canvases. Never draw with macroquad, or driver
   screenshots stop matching what players see. Effects (`fx.rs`) are driven only
   by sim events, accepted trail choices and app ticks with a seeded RNG,
   so they're deterministic too.
4. **Content errors are diagnostics, not panics.** Extend `content.rs` checks
   with a location and a hint.
5. **Palette discipline.** Colours come from `view/src/palette.rs` ramps. Flat
   ground sits on whole ramp steps; dithering is for slopes, patterns, patches.
6. **Frame budget.** `cargo drive bench` must stay "ok" (< 4 ms native).

## The loop (use this to verify every change)

`scripts/verify.sh` runs every check below that gates a merge (tests,
validate, casual autoplay on every hole, golden images, bench, ten seeded runs) and prints
one line each; `scripts/verify.sh quick` runs tests and validate only.
`cargo drive` uses the `drive` profile (release without LTO, ~1 s rebuilds).
CI (`.github/workflows/ci.yml`) runs `scripts/verify.sh` with
`VERIFY_BENCH=report` (bench reported, not gated) and the wasm build on
every pull request.
`docs/WORKFLOW.md` lists known gaps in the loop and the plan to close them.

```sh
cargo drive validate                                   # content check, compiler-style errors
cargo drive feel                                       # deterministic calibration JSON and table
cargo test -p golf-sim                                 # determinism, settling, diagnostics
cargo drive run --hole content/holes/01_willow_bend.json \
  --shot '{"club":"driver","power":0.9}' --png out/a.png      # JSON report + screenshot
cargo drive run --hole ... --shots content/shots/03_example.json --frames out/f --every 6
cargo drive run --replay replays/01_willow_bend.json --png out/r.png   # replay a hole
cargo drive round --replay replays/latest-round.json --png out/round.png
cargo drive play --script content/scripts/01_meter_swing.json --touch true  # taps, keys, waits, PNGs
cargo drive play --hole content/holes/01_willow_bend.json --script s.json --png out/s.png
cargo drive play --script content/scripts/01_meter_swing.json --dump-state out/rest.json
cargo drive play --script content/scripts/01_meter_swing.json --contact out/s.png \
  [--every 30] [--cols 8] [--crop x,y,w,h]             # whole session as one labelled sheet
cargo drive run --state out/rest.json --png out/restored.png
cargo drive play --state out/rest.json --script s.json --dump-state out/next.json
cargo drive run --hole content/holes/01_willow_bend.json --wind -0.5,1 --png out/wind.png
cargo drive run --screen title --png out/title.png      # also intro, holed, scorecard, summary
cargo drive run --screen offer --screen-size 1170x2532 --zoom max --png out/offer.png
cargo drive run --screen map --seed 1 --size 195x422 --touch true --png out/trail.png
cargo drive run --screen clubhouse --seed 1 --png out/clubhouse.png
cargo drive run --screen meadow --seed 1 --event meadow_fox --png out/meadow.png
cargo drive run --screen runintro --seed 1 --png out/runintro.png
cargo drive run --screen runintro --seed 1 --hole-index 8 --png out/grove.png
cargo drive run --screen runstatus --seed 2 --hole-index 8 --strokes 2 --png out/grove-approach.png
cargo drive run --screen runend --seed 1 --hole-index 8 --png out/grove-finish.png
cargo drive run --screen stamps --stamps birdie,trail,chip_in --size 146x316 --png out/stamps.png
cargo drive run --screen runend --seed 5 --png out/run-end.png
cargo drive runsim --seed 1 --skill casual --picks first --out out/trail.json
cargo drive runsim --seed 5 --stamps shot_sampler,clean_trail,golden_hour --out out/unlocked.json
cargo drive runsim --seed 2 --skill casual --picks item --out out/items.json
cargo drive runsim --seeds 1..50 --skill casual --picks first # inclusive range, one aggregate JSON line
cargo drive runsim --seeds 1..50 --skill casual --picks random # random routes and upgrade pick rates
cargo drive runsim --seeds 1..50 --skill casual --picks item   # prefer consumables
cargo drive run --screen runstatus --seed 2 --items still_air,sand_rake \
  --pouch-focus 0 --touch true --png out/pouch.png
cargo drive runsim --replay out/trail.json              # replay the exact swings and choices
cargo drive best --hole ... [--shots prefix.json] [--club iron]  # search for the best next shot
cargo drive autoplay --hole ... --skill casual --trials 30  # seeded scores and casual par verdict
cargo drive run --hole ... --shot ... --contact out/s.png --every 5 --settle 40 \
  [--crop x,y,w,h]                                     # motion as one sheet; crop zooms ×3
cargo drive run --hole ... --png out/a.png --preview '{"club":"driver","power":0.8}' \
  --meter '{"cursor":0.05,"power":0.7}' --toast "Birdie!" [--crop ...] [--hud false]   # stage any UI state
cargo drive run --hole content/holes/01_willow_bend.json --ball 7.5,11.5 \
  --preview '{"club":"iron","power":0.7}' --png out/lie.png   # stage thick rough
cargo drive run --hole content/holes/01_willow_bend.json --ball 9.55,4.55 \
  --preview '{"club":"putter","power":0.7}' --size 195x422 --scale 1 --touch true \
  --png out/putt.png                                   # stage a putting close-up
cargo drive art                                        # every sprite on a labelled sheet
cargo drive bench --hole ...                           # ms per frame vs budget
cargo drive golden [--scene tee_aim,putt]              # pixel regression vs content/golden
cargo drive golden --bless                             # accept intended visual changes
```

Golden images: `cargo drive golden` renders every scene in
`content/golden/scenes.json` (ordinary `run`/`play` command lines: round and
run screens, aim, meter, flight, lies, putting, relief, a `--state` snapshot,
five device sizes) at `--scale 1` and compares hashes with
`content/golden/hashes.json`. A mismatch writes expected | actual | diff
sheets to `out/golden/` and fails. When a visual change is intended, run
`cargo drive golden --bless` and review the sheets (or the updated PNGs in
`content/golden/`) before committing. Add a scene for any new screen or HUD state.

Art review loop: change art/palette/terrain → `cargo drive art` and a `--png`
(plus `--crop` on the detail) → look at it → iterate. For motion use `--contact`.

Shots: `{"club"?, "power" 0..1, "aim_deg"?, "accuracy"?, "spin"?, "shot"?}` (aim absolute, world
space, 0° = +x) or `"aim_offset_deg"` relative to the cup; default aims at the
cup. Use `"spin":{"top":-1,"side":0.25}` for full backspin and a little
right spin. Both axes run from -1 to 1 and default to 0. Positive `top` is
topspin and positive `side` curves right of travel. Omit `club` to use the
automatic choice for the pin distance and shot type. `"shot"` accepts
`"normal"` (the default), `"punch"`, and `"flop"`. The same field works with
`--preview`, for example `--preview '{"club":"lob_wedge","power":0.7,"shot":"flop"}'`.
Each `run` shot report includes the effective `shot`.
The swing meter sets `accuracy` to 0
for a pure strike, -1 for a full hook, or +1 for a full slice. Check the
rendered PNGs. After tuning physics or editing a hole, run
`autoplay` on every hole and read the top-level `verdict`. Autoplay writes
one JSON object on one line, with the selected skill's distribution, the
casual distribution when needed, and the first trial's shots.

## Club bag

`content/clubs.json` lists the nine starter clubs in ascending flat-ground
carry order. Use these IDs in shots, previews, and `cargo drive best --club ID`.

| ID | Club | Approx. pure full-power carry |
| --- | --- | ---: |
| `putter` | Putter | 0.0 yd |
| `lob_wedge` | Lob Wedge | 22.0 yd |
| `sand_wedge` | Sand Wedge | 40.8 yd |
| `gap_wedge` | Gap Wedge | 61.4 yd |
| `wedge` | Pitching Wedge | 81.8 yd |
| `mid_iron` | 8-Iron | 100.0 yd |
| `iron` | 5-Iron | 117.0 yd |
| `3_wood` | 3-Wood | 134.0 yd |
| `driver` | Driver | 154.6 yd |

The table measures the first bounce on level fairway without wind or spin.
Acorn Trail starts with the whole bag and appends earned variants. Steady Iron
still upgrades `iron` and Spin Wedge still upgrades `wedge`.

Recordings replay their saved swings with the current physics and content.
Changes to rollout, lies, wind, trees, or cup capture can move a later shot's
starting position or change when a run reaches an offer. Use `--content` to
point the driver at the original clubs and run content, and use the original
hole JSON where applicable. To reproduce the old physics as well, run the
driver from the original revision.

`run` and `play` both accept `--wind x,y`, `--state FILE`, and
`--dump-state FILE`. The state supplies the starting position, and explicit
staging options such as `--wind` and `--preview` apply to it. Use the same
content when loading, including the original hole file for a single-hole state.
Save after the ball has settled. A snapshot includes pending relief and starts
with the swing meter idle. In the native game, F6 writes `out/state-<n>.json`.
In the browser, F6 or touching the course with three fingers logs the JSON
to the developer console.

## Content format (holes)

`surface` rows: `T` tee, `F` fairway, `R` rough, `H` thick rough,
`G` green, `S` sand, `W` water, `#` out of bounds (trees).
`height` rows use digits 0-9 (¼ tile each) and have the same shape. Corners average neighbouring tiles, so terrain is smooth slopes;
ponds are water tiles set lower than their banks (depth shading uses this).
`tee`/`cup` are `[column, row]`. Optional `wind: [x, y]`, otherwise it's rolled
from the seed. Row 0 is the top of the screen, +x runs right, +y runs down.
Holes are tall (portrait): tee near the bottom, cup near the top.

Optional `green_speed` is a stimp-like number from 8 to 12. The default of 10
preserves the original roll. Multiply green and fringe rolling friction by
`10 / green_speed`, so a higher setting increases roll distance. The driver's
`run` JSON reports the effective value. Authored holes use speeds from 9 to
11.5. Replays resolve the hole from its content path, so use the
original hole JSON to reproduce a recording made before those settings changed.

Optional `fairway_friction` multiplies fairway rolling friction. Use a value
from 1 to 2. The default of 1 preserves normal rollout.

Optional `trees: [[7.35, 11.6, "oak"], ...]` places trunks at continuous
world coordinates. The centre of tile `[7, 11]` is `[7.5, 11.5]`.
Species are `oak`, `pine`, `blossom` and `bush`. Place them on playable
land outside the tee and green. The sim also fills `#` tiles with woods
from the terrain fingerprint. Generated holes place trees along the playing
route's shoulders.

The sim derives fringe along green edges that meet grass and second cut on the
rough side of fairway edges. Both follow the smoothed surface boundary and
use the original surface characters. Fringe rolls slower than green and offers
an automatic putter within 35 yards, or a lofted chip from farther away.
Second cut takes 5% off nominal distance and tightens the strike window slightly.

The authored round loads `content/holes/*.json` in filename order. Its last
three holes give the player different choices around hazards.

- Kingfisher Pool is a short par 3. Backspin checks a tee shot on the fast,
  sloped green. A flop can stop quickly from the apron between the pond and
  the cup.
- Oak Switchback is a par 4 with a broad left fairway and an inside landing
  area behind the oak stand. A high 8-iron can clear the first crown. A
  punch can return to the left fairway from under the branches.
- Otter Creek is a par 5. A long drive opens a 3-wood carry to the green.
  A shorter drive leaves room to lay up on the near bank. The fairway's
  second cut and thick rough affect the carry, and the green falls to the
  right and toward the creek.

## Screen, camera, input

- Projection (`camera::top`): top-down with a slight oblique tilt. Ground x/y
  map straight to screen (`TILE` = 24 px per world unit), height lifts things up
  the screen (`Z_PX` = 14 px per unit). Hills read through hill-shading; a flying
  ball rises off its shadow and swaps to bigger sprites (`ball_m`, `ball_l`).
  Sprites sort back to front by world y. The front (bottom) edge shows a cliff.
- Native resolution adapts to the device (`view::native_size`, input in
  *physical* pixels: largest integer scale keeping the short side ≥
  `NATIVE_SHORT` = 190 px). iPhone portrait (1170×2532) → 195×422 @6 is the
  reference (`view::W/H`, driver default); desktop 960×540 → 480×270. Lay out
  the HUD relative to the canvas size and keep thumb controls at the bottom.
- Zoom changes the course canvas's integer scale (`native_size_at`, limits
  `scale_range`). Pinch, mouse wheel, and +/- anchor the course on the
  fingers/cursor via `Rig::put`. The HUD and round screens use a separate
  canvas at the device's default `native_size`, so controls retain their size
  and position. The HUD and course each use their own coordinates for input.
  The HUD scale is capped at `UI_MAX_CSS_SCALE` (3) CSS px per native px
  (`Display::for_screen` with the dpi), so big desktop/browser windows don't
  get a giant HUD; phones are under the cap. Driver: `--screen-size 2560x1440 --dpi 1`.
- Units gotcha (macroquad on the web): `touches()` are physical pixels, but
  `screen_width()` and `mouse_position()` are logical (CSS) pixels. The game
  converts everything to physical (`Screen`), and draws in logical
  (divides by `dpi`). Mixing them breaks taps on high-DPI phones.
- The terrain is cached for the whole map (`camera::Bounds`); `camera::Rig`
  picks the viewport per sim tick (deterministic): frame ball+cup while aiming,
  follow the ball in flight, and allow manual pan until the next swing.
  The view eases toward each framing with a critically damped spring
  (`camera::smooth`), so it eases in and out rather than jumping. A `run`
  screenshot after shots shows the settled framing unless `--settle` is set.
  If the golfer is out of view when the meter's last tap lands (manual pan
  or zoom), the swing holds at the top of the backswing while the camera
  hurries back (`Rig::return_to_golfer`), then strikes once the golfer is
  framed or after 1 s (`Ui::windup`). The swing values are fixed at the tap.
  With the putter selected on the green, the course switches to a close-up
  drawn at `camera::PUTT_DETAIL` (2× map pixels per tile, 48 px per tile)
  from a second terrain layer built on the first putt of a hole, with a
  bigger ball and grain streaks. The rig picks the largest integer zoom that
  fits ball and cup between the HUD controls, never smaller on screen than
  the regular view. Manual pan and zoom still work. Leaving the green or
  holing restores the regular view.
  The view stays within the map bounds unless aim framing needs extra space
  to clear the fixed HUD.
- Input lives in `golf-app` (`crates/app/src/input.rs`); the game only maps
  macroquad events to `golf_app::Input` (physical pixels, app-level `Key`s).
  `cargo drive play --script FILE` feeds the same `App` a JSON list of steps:
  `{"tap":[x,y]}` (UI native px), `{"tap":{"world":[x,y]}}`, named targets
  such as `{"tap":"swing"}`, `"club_up"`, `"club_down"`, `"spin"`, `"flop"`,
  `"drop_beside"`, `"action"`, `"card1"`, `"ball"` or `"ring"`, `{"drag":{"from":P,"to":P}}`,
  `{"pinch":{"at":P,"from":40,"to":80}}`, `{"key":"space"}`,
  `{"hold":"left","secs":0.5}`, `{"wait":SECS}` (60 Hz ticks) and
  `{"png":"out/x.png"}` and `{"mark":"label"}` (a `--contact` frame, no PNG). It prints the state after every step. Golden
  input tests are in `crates/app/src/tests.rs`.
  One pointer for touch + mouse (mouse ignored once a touch is
  seen); a second finger turns it into a pinch. Drag = pan, tap course = set
  the target (aim + distance, `Scene::screen_to_ground`), drag starting on the
  ring = move the target, SWING = three-tap meter (below; while it runs a tap
  anywhere counts), club card: upper half (▲) = next stronger club, lower
  half (▼) = next weaker club, stopping at the ends of the bag
  (`hud::Layout::club_up` / `club_down`), double-tap or C = recenter. Keys:
  arrows L/R aim, W/S distance, Up/Down club, Space = meter, Esc cancels.
  AUTO picks the club once, when a shot starts (`aim::auto_club`). It tries
  clubs from weakest to strongest by nominal strength (speed² · sin 2·loft)
  and takes the first whose full swing reaches the target with the current
  lie, spin and shot type. If a tree, water or out of bounds cuts the full
  swing short, the club still fits when an easier swing lands on the target
  cleanly. When nothing reaches, it takes the strongest club. For normal
  shots, it uses the putter on the green and on fringe within 35 yards.
  Moving the target or changing spin keeps the current club; the ring is
  capped at that club's reach. Choosing a club by hand clears the AUTO label
  until the next shot. A shot type the club can't play (FLOP below 40° loft)
  picks again.
  The spin ball sits in a patch of the current lie (tee peg, cut grass,
  rough blades, sunk in sand), tilted with the stance cross slope.
  Tap or drag the ball beside the club card to set the strike point. Up adds
  topspin and down adds backspin. As in real golf, striking right of centre
  draws the ball left (negative `side`) and left of centre fades it right.
  Tap the center or press X to clear it. Q/E move the strike point left/right
  and T/F adjust top/backspin. Spin resets
  each shot. Putts have no spin control.
  Tap NORMAL, PUNCH, or FLOP above the club card, or press B to cycle them.
  The selector is hidden for putts and resets to NORMAL each shot.
  Hit areas come from `hud::layout`, the same shapes that are drawn.

## Swing

- The ring is the *target*. The game solves the power whose pure strike
  reaches it (`World::power_for`, bisection with additional power samples when blocked) and caches the
  preview keyed on club, shot type, aim, distance, ball, hole fingerprint,
  wind, green speed, stance and spin. The ring is drawn at `ShotSim::aim_point()`, with
  distance in yards (`YARDS_PER_UNIT` = 10), or TRUNK/CANOPY at an obstacle.
  Normal and flop shots aim for first contact. Punches and putts aim for the
  end of the roll unless they encounter a hazard or tree. The hole card
  shows the pin distance.
- Punch starts low, carries less, rolls farther after touchdown, and reduces
  crosswind drift. A lofted punch plays as a chip-and-run from fringe and
  second cut. For a chip from the fringe, select a lofted club when AUTO
  starts on the putter.
- Flop flies steeply with short carry and a soft bounce. A full flop carries
  about 60% of the club's normal carry (sand wedge about 26 yd) and stops
  within a yard. Thick rough and sand
  further shorten it and tighten its strike window. It requires a club with
  at least 40° of loft. The lob wedge gives the steepest flop for short
  targets. Selecting FLOP in the HUD picks an eligible club if needed.
  An explicit flop with a lower-loft club plays as normal. A putter always
  rolls as normal.
- The dotted outline rounds the corners of the sampled target-point spread
  for small power and swing-meter timing errors. It uses the same sim as the ring, including the
  current lie, slope, wind, spin and bag upgrades. It is cached with the pure shot
  preview and hidden for putts and while the ball moves. Driver `run` reports
  the rounded outline and the full sampled width and depth in tiles.
- Putts show evenly spaced dots along the first 40% of the simulated pure
  roll, measured along the path. The larger white dots are cached with the
  preview. On the green, tapered trails of green dots show downhill grain
  using the same height gradient as rolling physics. The hole card shows
  the green speed.
- Three-tap meter (`sim/src/meter.rs`, pure, host passes dt). The meter track
  sits in its own row above the shot selector (just above SWING for putts)
  and shows while aiming too: idle, with a faint fill up to the target's
  power, so the player sees where the cursor needs to stop. Tap 1 starts,
  the cursor rises 0→1 and bounces back (back at 0 = cancelled); tap 2 locks power
  (the ink notch marks the target's power); the cursor falls toward the white
  sweet line; tap 3 sets `accuracy` (early = hook, late = slice, inside
  the sweet band = pure; leaving the zone = full slice). The pure band lasts
  100 ms on flat fairway, 78 ms in rough, and 62 ms in thick rough. Putts
  have a 1.8-second power sweep and strike on the power tap.
- Lie: the hole card shows the surface under the ball. Rough and thick rough reduce
  nominal distance (15% and 30%) and narrow the meter window. Thick rough also
  increases miss curve. The sand wedge has the widest bunker strike window
  and loses the least carry in sand. Lie effects are tuned
  together in `crates/sim/src/lie.rs` and run through the same launch for actual shots
  and previews. Putts still use the two-tap meter. Driver `run` reports the
  starting `lie` and ending `surface` of each shot.
- Stance slope: the ground gradient at the ball is split along and across the
  aim. Noticeable grades change full-swing loft, carry, rollout, strike window
  or direction through the same lie used by the preview. The hole card's lie line shows
  the active grade for a right-handed stance. Putts keep their usual slope
  physics. Driver `run` reports `stance_slope` (degrees) and `slope_effect`
  per shot. Stage positions with `--ball x,y`.
- In the sim a miss turns the launch by `MISS_AIM_DEG`, curves the flight
  sideways (`World::curve`, `MISS_CURVE`) and loses `MISS_SPEED_LOSS` speed.
- Backspin raises the flight and checks the bounce. A clean lofted shot
  with strong backspin can pull back on the green. Topspin lowers the flight
  and increases rollout. Side spin bends the flight and adds a small kick
  on the first bounce, then the roll runs straight. Rough, thick rough and
  sand reduce spin. Wedges impart more backspin, but faster clubs shape more:
  full side spin moves a wedge about 8 yd and the driver about 17 yd at rest
  (`cargo drive feel` SHAPE). The Swallow Feather relic multiplies the bend
  by 1.7. Reach and automatic club selection use the chosen spin.
  Stage the ball icon and its curved aim path with
  `--preview '{"power":0.7,"spin":{"top":-0.5,"side":0.5}}'`.
- Check layouts headlessly: default size is portrait (`--touch true` for touch
  hints); `--size 480x270` for desktop, `422x195` for landscape phones,
  `293x633` / `146x316` for zoomed out / in.
- Aim framing converts HUD margins to world canvas pixels at the current
  zoom. It keeps the ball clear and gives the target ring and its label room
  below or between the top cards. An arrow with the target label points
  toward a landing point outside the clear view.

## Penalty relief

- Water costs one stroke. The reference is the last horizontal crossing of
  the water boundary, including crossings while airborne. Drop beside uses
  the nearest legal drop on a ⅛-tile grid within two tiles (20 yards).
  Back on line starts about 1¼ tiles past the reference or drop beside,
  whichever is farther along the ray from the cup. The panel finds a
  playable spot and uses a closer drop when the ray runs out of room. Move along
  the ray to choose any playable distance. Requests over hazards snap to
  nearby playable ground on the same line.
- Lateral and line drops keep the ball at least as far from the cup as the
  reference point and clear of water, woods, and trunks. Replay uses the
  previous shot's exact starting lie. Out of bounds always uses replay
  with one penalty stroke.
- In a bunker, thick rough or under a canopy, the UNPLAYABLE button and U
  open the same panel before starting a swing. The reference is the current
  ball position. Drop beside prefers a clear lie within ¾ tile. Both drop
  choices move the ball at least ¼ tile. Confirming any choice costs one
  stroke.
- Tap a choice or press 1 (drop beside), 2 (back on line), or 3 (replay).
  Drag marker 2 or use W/S to move it along the ray, then confirm with the
  button or 2. Pan to see distant drops. A numbered arrow points toward a
  drop outside the visible course area.
- Skipping Stone still skips the first water touchdown each hole. Four
  Leaf immediately refunds the first hazard shot and returns to the old
  lie. Declaring unplayable leaves both relics available.
- Round replay v1, run replay v2 and unversioned hole replays keep immediate
  stroke and distance, even if the recording ends on a water shot.
  Round v2, run v3 and later, and hole v2 replays store the relief inputs. Relief has
  no timer. For a bare legacy shot script, a swing after an unresolved
  water shot uses replay before taking the swing.
- A `cargo drive run --shots` JSON array can mix shots with
  `{"type":"declare_unplayable"}` and
  `{"type":"relief","choice":"drop_beside"}`. Other choices are
  `{"type":"relief","choice":"back_on_line","distance":1.5}` and
  `{"type":"relief","choice":"replay"}`. Distance is in tiles behind the
  reference. A scripted choice without a distance still uses the first
  playable drop. Reports include the
  relief reason, choice, placement and total strokes. Autoplay chooses
  drop beside when available, then the first playable line drop, then replay.
- To stage the panel, end a shot script with water or an unplayable
  declaration. `--screen relief` checks that the panel is open.
  `--relief-distance` moves marker 2 in the screenshot.

```sh
cargo drive run --hole content/holes/03_lily_pond.json \
  --shot '{"club":"driver","aim_deg":-61,"power":0.55}' \
  --screen relief --touch true --png out/relief.png
```

## Trees

- `sim/src/trees.rs` places and indexes trunks and crowns. The renderer draws
  those same trees using the existing species sprites. Balls below the crown
  sort by world y and balls above it draw over the tree.
- A trunk stops forward travel and drops the ball near the point of impact
  with a small recoil. A canopy deflects the ball with shot-seeded randomness
  and drops it under or just beyond the crown. A shot above the crown or
  below its branches clears the foliage.
- High-loft swings from under branches lose speed and have their apex capped.
  A low-loft shot can get out under the branches. The shot preview and actual
  shot share tree contacts, and the driver reports each `tree` event.

## Acorn Trail

- After each completed hole with another hole ahead and acorns left, pick a
  reward, then tap a highlighted stop on the trail map or press its displayed
  number. The golfer marks the current stop, and stamped badges mark the
  route already taken. The board runs from the start at the bottom to the
  Grove at the top. Each hole shows par, tee-to-cup distance, bonus acorns and
  a modifier icon. The key below the map names the modifiers. The next hole
  intro and the in-play hole card also show the modifier.
- The run seed sets all nine hole rows and paths at the start, with separate
  seeded draws for upgrades. The opening hole is a single node with a gentle
  modifier. Intermediate hole rows hold two or three holes, and each preceding hole
  leads to one or two of them. The left node in each row uses the original
  hole seed and a gentler modifier. Other nodes use alternate seeds.
- Fast Greens sets green speed to 11.5 and Soggy sets fairway rolling friction
  to 1.35 times normal. Each awards one bonus acorn. Golden Hour awards two.
  Breezy strengthens wind, Narrow Fairway narrows the fairway and widens its
  thick-rough shoulders, and Wooded plants extra trees. Each awards three.
  The bonus stacks with the usual under-par acorn up to the 13-acorn cap.
- One or two seeded clubhouse stops sit between the middle holes. Paths
  converge at each stop and branch again when you return to the map. The
  trail has nine playable holes.
- The clubhouse draws a relic, a club variant and a pouch item from their own
  seeded stream. Tap a card or press 1/2/3 to spend 4/3/2 acorns. Keep at least
  one acorn, and make room in the pouch before buying an item. Rest once per
  visit for up to two acorns (R), and tap Leave or press Esc/Enter to go back
  to the map.
- Run replay v7 and v9 onward store map picks as `{"type":"choose_node","node":0}`, where
  `node` is the zero-based column in the next row. v11 and later have clubhouse stops
  and `buy` with a zero-based `slot`, plus `rest` and `leave`. v4–v6 and v8
  use their original route cards and `{"type":"choose_route","index":0}`.
  v2 and v3 play the original unmodified holes through their recorded
  `advance` commands. v2 also keeps its original penalty rules.
- `runsim --picks random` picks both upgrades and routes with a seeded RNG.
  `first`, `relic`, `club`, and `item` take the leftmost connected node. The
  JSON includes selected routes in `routes` and the modifier on each reached
  hole. Random and first shop with six or more acorns. The relic, club,
  and item policies buy their preferred category at 11, 10, and 7 acorns
  respectively. After hole two, all policies keep at least six acorns in
  reserve when buying, and the club policy buys only at the cap.
  Random can choose to rest, and any policy rests when
  it skips a purchase and has room. The item policy skips Laser Line because
  the bot already uses full shot previews. The JSON reports purchases and
  rest gains separately from hole scoring. Use `--screen clubhouse` to stage
  the first shop or `--screen map` to stage a route choice. Add
  `--replay content/golden/scripts/map_mid_run.json` to stage the map after
  hole four. The fixture is a seed 1 casual `runsim --picks first` v13
  replay stopped before the fifth `choose_node` input.
- `runsim` reports the ending hole (one-based), reason and acorns in `end`.
  An in-progress replay has `end: null`. Each reached hole reports its score
  vs par and actual acorns credited or deducted, including the balance cap.
  `total_vs_par` includes the strokes and par of a reached, unfinished hole.
  Batch mode summarizes that score across all seeds with mean and linearly
  interpolated p10, p50, and p90. Upgrade pick rates divide picks by offers
  and are null for cards never offered.

### Meadow events

- One or two flower-marked stops sit in the middle of the trail, between
  regular hole rows. The seed determines placement and encounters on a
  separate stream. Each event has a vignette and two or three choices.
  Tap a choice or press 1/2/3. Walk On returns to the map without a reward.
- The fox trades the first pouch item for a seeded, eligible relic. The picnic
  restores up to two acorns. The passing shower makes every path in the next
  hole row Soggy and pays two bonus acorns at par or better. The lost golfer
  gives up to two acorns in exchange for skipping the next clubhouse rest.
  The groundskeeper rolls fresh modifiers for the next row while keeping
  the hole seeds and connections.
- Encounters and choices are in `content/run.json`, with matching sprite IDs
  in `content/art/sprites.txt`. Replay v16 adds the meadow rows and stores
  `{"type":"choose_event","choice":0}` with a zero-based choice index.
  Replays v2–v15 keep their original trail layouts. `runsim` records each
  encounter choice in `events` and counts choices by event and index in
  the batch summary. Random picks from available choices on its own stream.
- Use `cargo drive run --screen meadow --seed 1 --png out/meadow.png` to
  stage the first encounter. Add `--event ID` to stage a particular vignette.
  Use the seeded encounter when saving a snapshot or staging a replay.

### Caddies

- Tap a portrait or press 1/2/3 at the start of Acorn Trail or Daily Trail.
  Heron halves wind and starts with 8 acorns. Badger uses a rough stance in
  sand and thick rough, and adds one acorn to clubhouse prices. Rabbit gives
  the first putt of each hole Moss Marble's grip and reduces driver carry by
  5%. Earn the Birdie stamp to recruit Rabbit on Acorn Trail. Daily Trail
  offers all three with its shared starting upgrade pool.
- Caddie cards, effects and stamp requirements are in `content/run.json`.
  Their portraits and HUD icons are in `content/art/sprites.txt`. Replay v15
  opens with `{"type":"choose_caddie","index":0}` using the zero-based card
  order, and records whether the run is daily. Replays v2–v14 start on the
  first tee without a caddie.
- Use `cargo drive run --screen caddie --seed 1 --png out/caddie.png` to stage
  the picker. Use `--caddie ID` in `runsim` or when staging a later screen.
  To stage Rabbit on Acorn Trail, also pass `--stamps birdie`. Batch
  `runsim` reports completion per caddie, and random picks use a separate
  seeded draw from the available cards.

### Hole goals

- Roughly every other hole after the opening tee has a seeded goal. Check
  the numbered route details, tee-off intro or in-play hole card. A tick
  and toast mark achievement. The tee target wants a green finish on
  par threes and a fairway finish on longer holes. Tee carry measures
  first touchdown on a shot that stays in play. Clean par requires par
  or better without a penalty. The putting goal requires holing out with
  at most one putt started on the green. A mulligan rewinds the goal
  progress for the undone shot.
- Finish the hole to collect one acorn, up to 13, or earn one acorn off
  a purchase at the next clubhouse. Apply one discount per purchase.
  Unused discounts expire on leaving that shop. The goals and rewards are in the `goals`
  list in `content/run.json`. Replay v17 deals goals from the seed and
  evaluates them from the existing shot inputs. That version keeps the
  original goal of at most two putter swings from any lie. Replays
  v2–v16 retain their original economy.
- `runsim` reports `goals_offered` and `goals_met` per run and
  `goal_met_rates` in batch mode. To stage a card, run
  `cargo drive run --screen runstatus --seed 4 --hole-index 1 --png out/goal.png`.
  To play through achievement and stage the toast, use
  `cargo drive run --screen runstatus --seed 3 --hole-index 1 --goal-toast true --png out/goal-met.png`.

### Trail rungs

- Acorn Trail starts on rung 0. Finish a rung to unlock the next one, then
  use the caddie screen arrows or the Left and Right keys to choose it before
  picking a caddie. Daily Trail always plays rung 0.
- Each rung adds a twist from the ordered `rungs` list in `content/run.json`.
  Rungs 1 and 2 take away two starting acorns and add two to shop prices.
  Rung 3 deals more hard modifiers after the opening hole and caps ordinary
  route bonuses at one acorn. Rung 4 reduces clubhouse rests to one acorn.
  Rung 5 caps the acorn balance at nine.
- The caddie screen lists the active twists, and the end card shows the rung
  played. The stamp book saves the highest rung finished. An older book
  defaults to rung 0, and an existing Trail stamp unlocks rung 1.
- Replay v18 records the rung in the run header. Versions 2–17 play their
  original rules. Use `cargo drive runsim --seeds 1..100 --skill casual
  --picks random --rung 3` to measure a rung. Use `cargo drive run --screen
  caddie --seed 1 --rung 3 --png out/rung.png` to stage the picker, or
  `--screen stamps --rung 3` to stage the stamp book with rung 3 finished.

### Signature finale

- Every path converges on a single par-five Grove. Its seed picks a split
  fairway, a creek carry, or a terraced amphitheatre green. The intro describes
  the twist, and completing the Grove earns a featured Trail Complete banner.
  The Grove carries the Golden Hour bonus of two acorns at par or better.
- Replay v13 introduces the Grove. Versions 2–12 keep their original courses
  and route choices. The driver tests the Grove generator with the same
  content validator and casual autoplay as other generated holes.
- Use `--hole-index 8` on `runintro`, `runstatus`, or `runend` to stage the
  final hole, play up to `--strokes N` in the status scene, or stage the finish.

### Synergy relics

- Robin Badge adds one acorn for finishing under par. It stacks with the
  route bonus up to the usual 13-acorn cap.
- River Pebble halves wind and increases full-shot rolling friction by 35%.
  Its wind reduction stacks with Wind Ribbon, and Still Air clears both.
- Pine Runner cuts PUNCH rolling friction by 45%. Moss Cushion makes FLOP
  shots stop when they land on playable ground.
- Raincap makes backspin 35% stronger on Soggy routes and on authored holes
  with above-normal fairway friction. Run replay v14 also gives it a 25%
  boost on dry turf. Backspin caps at 1.15. In `runsim`, the bot can preview
  backspin approaches with Raincap, flops with Moss Cushion, and punches
  from under branches with Pine Runner. After two shots return the bot to
  the same off-green lie, it looks for a short punch clear of hazards.
- Maple Seed gives lofted clubs 15% more nominal carry and makes the green
  speed 25% faster. The green speed bonus stacks with Fast Greens.
- Run replay v8 adds the six synergy relics to route cards, and v9
  combines them with the trail map. Versions 2–7 deal their original pools.

### Trail animation

- A half-second map transition hops the golfer to the chosen hole and opens
  an iris onto the intro. A tap skips to the intro, and the route choice is
  recorded as soon as the node is selected.
- The visible acorn balance counts up or down after a change. Earned stamps
  slide in alongside the hole-goal toast, and the Grove finish has drifting
  petals and a bouncing banner. App ticks advance the effects, and the Grove
  seed determines the petals. Replay v17 keeps its existing inputs.
- Use `cargo drive play --screen map --seed 5 --script content/scripts/trail_walk.json
  --contact out/walk.png --every 5 --size 195x422 --scale 1` to inspect the
  hop. A `play` script can submit an exact shot as `{"swing": {"club":
  "putter", "aim_deg": 0, "power": 0.2}}` and waits for the shot to settle
  through app ticks. The other `trail_*.json` scripts and the golden scene
  arguments stage the acorn, stamp and Grove effects.

### Stamp book

- Tap **Stamp Book** or press B on the title screen. The book shows hints for
  the eight stamps still to earn, and the run end card shows stamps first earned
  during that run. A clean trail requires finishing all nine holes without
  receiving a penalty stroke.
- Shots, penalties, hole scores and completion are tracked in the sim. The app
  requests a save when a stamp is earned. The host stores the book as
  `stamps.json` beside native records, or as JSON in browser local storage.
  A missing or corrupt book starts empty.
- Shot Sampler unlocks Swallow Feather, Clean Trail unlocks River Pebble, and
  Golden Hour unlocks Maple Seed. Eligibility comes from `starting_stamps` in
  run replay v10 and v12 onward. Stamps earned during play affect later runs. Replays v2–v9 and v11
  deal their original pools.
- `runsim` reports `stamps_earned` for each seed. Use `--stamps ID,ID` or
  `--stamp-book FILE` to start with a collection, or to stage the book screen.
  A replay supplies its own starting collection.

### Daily Trail

- Tap **Daily Trail** or press D on the title screen. The host takes today's
  UTC date from Miniquad's clock (system time on native, JavaScript
  `Date.now()` on web). The run keeps its start date across midnight.
- The app derives the seed with 64-bit FNV-1a over ASCII
  `cozy-golf/daily/YYYY-MM-DD`. Daily runs start with a shared upgrade pool
  that excludes stamp unlocks and still earn stamps for the stamp book.
  Their replays store the seed and starting pool in the usual run format.
- The end screen shows the best for the run's date. Results rank by holes
  reached, then lower score vs par, then more acorns. The host saves one
  `daily-YYYY-MM-DD.json` per date beside native records or one entry per date
  in browser local storage. Missing or corrupt data starts empty.
- `cargo drive run --screen title --date 2026-12-02 --png out/daily-title.png`
  stages the title with the date. Use `--screen runend` for a daily end
  screen. `cargo drive runsim --date 2026-12-02` runs the same seed.
  A `play` script can start the daily with `{"tap":"daily"}` or `{"key":"d"}`.

### Consumable pouch

- Pick a single-use reward from the third offer slot when the pouch has room.
  The pouch holds two items across holes. After use, the remaining items slide
  left. Tap a slot or press J/K for its tooltip, then repeat to use it. Only
  one next-shot effect can be armed at a time.
- Mulligan Acorn restores the last shot's starting lie and refunds its stroke
  and any hazard penalty after the ball is ready to play again. Still Air
  removes wind for one shot. Laser Line previews the full flight and roll.
  Sand Rake and Lucky Tee give fairway launch from sand and rough respectively
  for one shot. The ground keeps its usual bounce and roll.
- Run replay v5 records `{"type":"use_item","slot":0}` (zero-based slots).
  Versions 2–4 keep their original offers and rules. v6 adds Swallow Feather
  to the upgrade pool; v5 and earlier deal their original offers. Item definitions are
  `item` rewards in `content/run.json`. The driver reports `items_gained`,
  `items_used`, and the remaining `pouch`. The `item` policy prefers
  consumables and uses them when applicable. `random` can also pick items.
- For a hole script, pass `--items laser_line,still_air` to supply the opening
  pouch, then mix `{"type":"use_item","slot":0}` into `run --shots`. End the
  script on an item use and pass `--preview` and `--png` to inspect an armed
  shot. For an in-run screenshot use `--screen runstatus` with `--items`
  or a replay that already contains pouch rewards.

## Art

- Hand-drawn sprites: `content/art/sprites.txt`, one palette char per pixel
  (chars defined in `palette::sprite_color`), `outline` adds an ink border.
- Procedural sprites (`view/src/art.rs`): oaks, blossom, pines, bushes, rocks
  as sphere-shaded blobs dithered onto palette ramps.
- Non-tree decor is deterministic from the hole fingerprint (`terrain.rs`).
- Surface borders are smoothed + noise-warped in `Hole::surface_at`. Physics
  uses the same function, so what you see is what the ball hits.

## Builds

- Native: `cargo play` (F5 reloads content from disk; F6 saves a state; finishing a round writes `replays/latest-round.json`).
- Web preview: `scripts/web.sh [serve|zip|watch]` → `web/dist/` (index.html + gl.js + golf.wasm).
  The zip uploads to itch.io as an HTML5 game. `watch` rebuilds whenever
  `crates/`, `content/` or the page change (polling once a second), swaps
  the new build in whole, keeps the last good build when one fails, and
  serves on :8000 if nothing else does.
