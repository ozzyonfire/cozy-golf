# Engine philosophy

Why Cozy Golf is built the way it is. `CLAUDE.md` holds the rules and the
commands. This file explains the reasoning behind them, so that new code can
follow the intent and not only the letter.

## The one idea: if it can't be run headlessly, it isn't done

The game is developed mostly by an agent, which can't hold a phone. Anything
that can only be checked by playing on a device is a blind spot. So the engine
is designed so that every behaviour (physics, framing, HUD states, art, input
outcomes) can be reproduced from the command line, as JSON plus a PNG, and
gives the same result every time.

This follows the approach of tools like Expo and Exact: build the
inspection loop first and make it cheap. Then iterating becomes "change → run →
look", not "change → deploy → poke at it → guess".

Everything below follows from that.

## Principles

### 1. Determinism is a feature, not an accident

The sim (`crates/sim`) is a pure function of `(hole, seed, inputs)`:

- It steps at a fixed 60 Hz. Wall-clock time never enters; the host turns real
  time into a whole number of ticks.
- All randomness comes from `rng::Rng`, seeded by the world seed.
- Trig and square roots go through `libm` (`math::*`), because `f32::sin` can
  differ between platforms. Native and wasm must agree bit for bit, or a
  replay recorded on a phone won't replay on a desktop.

**Why:** determinism is what makes replays, the `best` shot search,
`autoplay` verdicts and golden screenshots possible. Without it, every check
is "probably fine". It is also the foundation for the roguelike: seeded runs,
daily challenges and shareable seeds all come free.

**Cost:** no `std` float shortcuts in the sim, and no "just use the frame
delta". Accepted.

### 2. A narrow input boundary

The only input to hole physics is a `Swing` (`club, power, aim, accuracy, spin, shot type`).
`Round` owns the ordered course and scores a hole once it receives the
`Holed` event. It accepts an explicit `Advance` input between holes.
Declaring an unplayable lie and taking relief are explicit round and run
inputs. The sim tracks water entry, validates drop locations, and resolves
the chosen rule. Touch gestures, swing meter timing, zoom and camera pans
live in `golf-app`, outside the sim but still headless.

**Why:** if a player action can't be written as sim input, the driver can't
reproduce it, and bugs in it can't be pinned down. A narrow boundary also
makes replays compact and keeps the physics testable without any UI. Round
replays identify the ordered holes and seed, then apply accepted commands,
settling each shot before the next command. Idle presentation time is omitted.

When a mechanic needs more state (the three-tap meter, say), the *logic* still
goes in the sim as a pure, clock-free state machine (`sim::meter`), and the host
only feeds it `dt` and taps. Its *result* crosses the boundary as plain data
(`accuracy`).

### 3. One renderer, and it's software

`golf_view::Scene` draws terrain, sprites and effects into the world canvas
and draws the HUD and round screens into a transparent UI canvas. The
Macroquad host uploads both RGBA textures and composites them at independent
integer scales. The driver uses the same layer placement for screenshots.

**Why:**

- **Screenshots are the truth.** The driver's PNG is the exact frame a player
  sees, HUD included. If the HUD were drawn by Macroquad, every UI check would
  need a real window.
- **Pixel art wants it.** At a native size around 195×422, drawing per pixel
  gives exact control over palette, dithering and outlines, with none of the
  GPU filtering or sub-pixel blending to fight.
- **The engine is replaceable.** The host is a thin shell. Moving off Macroquad
  (to a native mobile shell, say) means rewriting the host, not the game.

**Cost:** CPU rendering has to fit the frame budget (`cargo drive bench`
< 4 ms). It stays fast through caching: the terrain is built once per hole,
only the animated parts are redrawn, and the native resolution stays small.

### 4. Effects are driven by the sim

Effects such as splashes, dust, confetti and toasts are triggered by sim
`Event`s and advanced by ticks, with their own seeded RNG. They never read
wall-clock time or host state.

**Why:** a contact sheet of a shot (`--contact`) then shows the same puffs in
the same places every run, so visual changes can be reviewed like code changes.

### 5. What you see is what the ball hits

Rendering and physics read the same functions. `Hole::surface_at` (smoothed,
noise-warped borders) decides both the colour of a pixel and the friction under
the ball. The shot preview runs the real sim forward, not an estimate.

**Why:** a cozy game must feel fair. If the ball stops at the sand's visible
edge, the player trusts the course. Having one source of truth also means there
is no second model to keep in sync.

### 6. Content is data, and errors are diagnostics

Holes are JSON with ASCII-art surface and height grids, and sprites are text.
Invalid content produces compiler-style messages with a location and a hint
(`cargo drive validate`). It never panics.

**Why:** content will be authored and mutated by agents and by procedural
generation (roguelike). The fastest way to fix bad content is an error that
says exactly where it is and what to do. Text formats also diff cleanly in git
and are easy for an agent to read and write.

### 7. Constraints that keep it cozy and cheap

- **Palette discipline**: colours come from fixed ramps (`palette.rs`), which
  keeps the look cohesive however much content gets added.
- **Integer scaling**: native size and zoom levels are whole-number scales of
  the device's physical pixels, so pixels stay crisp.
- **Phone portrait first**: the reference frame is an iPhone in portrait, with
  thumb controls at the bottom. Desktop is the adaptation, not the other way
  round.

## Crate boundaries enforce the principles

```
sim      pure rules + physics          (serde, libm only)
 └ view  pixels from (world, ui)       (sim)
    └ app   input, gestures, menus, Ui  (sim, view)
       ├ driver  headless CLI: run, play, screenshot, search, autoplay, bench
       └ game    macroquad host: map input, upload frame, sound, files
```

The dependency rules are the principles made mechanical. The sim *can't* touch
a clock or a window because it doesn't depend on anything that has one. The
view can't read input because input is resolved in `app`, which has no
window either: hosts translate their events into `golf_app::Input`. The
driver and the game are two hosts on the same `App`, so anything the game can
show or do, the driver can show and do.

## How this scales to the roguelike

The roguelike layer (runs, upgrades, course generation) should follow the same
pattern:

- A run is `(seed, list of choices + swings)`, and the whole run can be
  replayed.
- Upgrades change sim parameters or add sim rules. They don't go in the host.
- Generated holes go through the same `validate` and `autoplay` checks as
  hand-made ones. `autoplay`'s par and finishability verdict becomes the
  generator's quality gate.
- New UI is drawn by `Scene`, so new screens still come out of the driver as
  PNGs.

## When to bend a rule

These rules exist to keep the agent-run feedback loop honest. If one blocks
something important, change the rule here and in `CLAUDE.md` together, say
why, and make sure the driver can still reproduce the result. Quietly working
around a rule leaves a blind spot.
