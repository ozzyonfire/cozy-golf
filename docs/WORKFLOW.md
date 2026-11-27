# Workflow: how we iterate, and how to make it faster

`docs/ENGINE.md` explains why the engine is headless-first. This file records
how well that works in practice, what slows us down, and the plan to fix it.
Update the findings when something changes. Numbers were measured on the dev
box (4 cores) on 2026-11-26.

## The loop today

| Step | Command | Time |
|---|---|---|
| Rebuild the driver after a sim edit | `cargo drive …` (`drive` profile) | ~1 s (was ~12 s with release + LTO) |
| Stage a state and save a PNG | `cargo drive run --ball … --preview … --png` | 0.04 s |
| Play a scripted tap/meter session | `cargo drive play --script content/scripts/01_meter_swing.json` | ~1 s |
| One shot as a contact sheet | `run --shot … --contact --every 5` | 0.1 s |
| A scripted session as a contact sheet | `play --script … --contact out/s.png` | ~1.5 s |
| Mid-run pouch screen | `run --screen runstatus --items …` | 0.26 s |
| 30 seeded casual rounds of a hole | `autoplay --trials 30` | 0.18 s |
| Golden image check (25 scenes) | `cargo drive golden` | ~1.8 s |
| Every check at once | `scripts/verify.sh` | ~26 s warm, `quick` mode tests + validate only |
| Workspace tests | `cargo test --workspace` | ~4.3 s warm (was ~9.4 s; ~14 s before `golf-app` got opt-level 3) |
| CI on a pull request | `.github/workflows/ci.yml` | ~3 min `verify.sh`, ~40 s wasm build (cold cache) |

`scripts/verify.sh` runs the tests, content validation, casual autoplay on
every authored hole, the frame-time bench on the largest hole, and ten
seeded casual runs. It prints one line per check and exits non-zero on a
failure, so an agent can verify a branch without reading pages of JSON.
CI runs the same script on every pull request and push to `main`, with
`VERIFY_BENCH=report` so the frame-time bench is reported but can't fail
on a slower hosted runner (it stays strict locally), plus `scripts/web.sh`.

## What works well

- **Determinism.** Replays, seeded autoplay verdicts and `best` searches give
  the same answer every time. The `drive` profile without LTO still produces
  byte-identical runs and PNGs (checked against release on seeds 1–3 and a
  Fern Creek shot).
- **Staging.** Ball position, previews, meter state, toasts, item pouches,
  every round and run screen, device size, DPI, zoom and touch hints are all
  flags. Contact sheets and `--crop` make motion and small details cheap to
  inspect.
- **One renderer.** HUD and course come from `golf_view::Scene`, so a driver
  PNG shows the same pixels a player sees for the same `Ui`.

## Findings, most important first

### 1. Game-flow logic lives in the macroquad host and can't run headlessly

**Status: done.** `crates/app` (`golf-app`) owns the interaction logic;
the game is a thin host and the driver stages every screen through `App`.
The finding is kept below for the record.

`crates/game/src/main.rs` is about 1,100 lines. Besides window and texture
plumbing, it owns the target, AUTO club selection, spin and shot type
choices, meter taps, pointer and pinch handling, the relief panel's
interactions, the preview cache and the construction of `Ui`.

None of that runs in the driver. The driver rebuilds a `Ui` itself
(`driver/src/main.rs` `ui_for`, `driver/src/round.rs`), so a screenshot can
drift from what the game would actually show. Bugs like "tapping the target
switched my club" can only be reasoned about, not reproduced.

**Fix:** move that state into a pure crate (`crates/app`, `golf-app`, depends
on sim and view only): `App::input(Input)`, `App::tick(dt)` and `App::ui()`.
`Input` is a small enum (pointer down, move, up, pinch, key, in physical
pixels). The host becomes a thin adapter from macroquad to `Input`, and the
driver drives the same `App`. Driver `ui_for` and the round `Ui` builders
go away.

### 2. No scripted input

**Status: done.** `cargo drive play --script FILE` drives `App` with taps,
drags, pinches, keys, holds and waits, and saves PNGs at `png` steps.
Golden input tests live in `crates/app/src/tests.rs`. Contact sheets of a
scripted session are done: `play --script FILE --contact out/s.png` tiles
the first frame, one frame every 30 ticks (`--every`), one at each `png`
and `{"mark":"label"}` step and the last, 8 across (`--cols`), each
labelled with its step, kind and tick; `--crop` zooms each frame.

Built on finding 1: `cargo drive play --script input.json` feeds a timed list
of taps, drags, keys and waits (HUD or course coordinates, or named HUD
targets such as `"swing"` or `"club_card"`), and saves PNG frames or a
contact sheet at marked steps. This covers the three-tap meter timing, ring
drags, spin taps, pinch zoom and the relief panel. Add a few golden scripts
as tests, for example "tap the target, the club stays the same".

### 3. No single "load this exact situation" file

**Status: done.** F6 saves the current rested position as a versioned JSON
file in `out/` on native builds and logs it to the console on web builds.
Touch the course with three fingers to save without a keyboard.
`cargo drive run` and `play` accept `--state`, `--dump-state`, and
`--wind x,y`. The snapshot carries the shot setup, relief decision, run
progress and loadout, and the camera and effects for the matching frame.

### 4. Feel can't be measured

Shot reports have the rest position and events but no carry, roll or apex,
and nothing measures meter timing in milliseconds or putt make rates.
The mechanics tuning pass adds `cargo drive feel` and a test that locks the
calibration ranges. Every later physics change should paste the before and
after `feel` tables into its PR.

### 5. No visual regression check

**Status: done.** `cargo drive golden` renders 25 staged scenes from
`content/golden/scenes.json` in ~1.8 s and compares them with
`content/golden/hashes.json`; `verify.sh` prints `golden ok (25 scenes)`.
A mismatch writes `out/golden/<name>.png` (expected | actual | diff) and
fails; `--bless` accepts the new frames. Expected images are indexed PNGs
checked in beside the manifest (~0.5 MB for all 25).

Art and HUD changes are verified by looking at PNGs. Nothing notices when an
unrelated change shifts pixels.

**Fix:** `cargo drive golden` renders a fixed list of staged scenes (one per
screen, a few lies, putting close-up, relief panel, small and large devices)
and compares them to checked-in hashes. On a mismatch it writes a
side-by-side diff sheet. `--bless` accepts the new images.

### 6. No CI

**Status: done.** `.github/workflows/ci.yml` runs `scripts/verify.sh` on
ubuntu-latest (rust-cache, macroquad's X11/GL/ALSA headers) and the wasm
build on every pull request and push to `main`. The bench is report-only
there (`VERIFY_BENCH=report`); it read 0.81 ms/frame on the first run.
Casual autoplay on the runner matched the dev box exactly.

Checks only ran when an agent remembered to. The fix was a GitHub Actions
workflow that runs `scripts/verify.sh` on every pull request (with the
cargo cache), plus the wasm build so web breakage shows up before merge.

### 7. Slow test

**Status: done.** `cargo test --workspace` takes ~4.3 s warm (was ~9.4 s).
By then `runsim_completes_seeded_routes_and_reports_each_modifier` already
ran in 0.47 s (0.30 s now), since `golf-app` got opt-level 3 and the run
code it spawns is optimised. The slow one had become the hole generator
gate (`gen::tests`, 5.1 s for twelve sequential generations). Building the
driver at opt-level 3 didn't help: the hot code is in sim and app. Two
changes did:

- The generator gate and evaluation tests run their independent cases on
  scoped threads (driver binary tests 5.1 s → 1.3 s).
- Overflow checks are off for `golf-sim`, `golf-view` and `golf-app` in dev
  builds, as in release (~6.3 s → ~4.3 s). Debug assertions stay on.

Originally `runsim_completes_seeded_routes_and_reports_each_modifier` took
~10 s of the ~14 s test run because it played three full runs through the
debug-built binary.

### 8. Run balance has no signal

**Status: done.** `runsim` reports where each run ends, its hole scores and
acorn changes, and the upgrades it picked. `scripts/verify.sh` summarizes ten
seeds in one line and fails on simulation errors. Running out of acorns is
a balance result.

`runsim --picks first` completed 5 of 10 seeds before the mechanics tuning
pass and 10 of 10 after it. The wider baseline below uses
`cargo drive runsim --seeds 1..50 --skill casual --picks POLICY` once per
policy on the 4-core dev box (warm `drive` build).

| Policy | Complete | Ending holes (hole: count) | Mean vs par | P10 / P50 / P90 vs par | Mean final acorns | Time |
|---|---:|---|---:|---|---:|---:|
| `first` | 49/50 (98%) | 3: 1, 9: 49 | +7.38 | +4 / +8 / +10.1 | 6.20 | 1.46 s |
| `random` | 48/50 (96%) | 7: 2, 9: 48 | +7.38 | +4 / +7 / +10 | 7.26 | 1.42 s |
| `item` | 44/50 (88%) | 6: 1, 7: 3, 8: 1, 9: 45 | +7.60 | +5 / +8 / +11 | 5.52 | 1.46 s |

The casual bot usually finishes despite averaging more than seven over par.
On the same first routes, the bot ran out of acorns more often when it
prioritized consumables, suggesting the first-slot upgrades better support
this bot's play.

## Agent workflow

- **One implementation thread at a time.** Alternate the two Codex
  accounts. Verify, merge with `--no-ff`, push, then start the next.
- **Brief with targets, not adjectives.** "Pure band 90–110 ms" can be
  checked. "Make the meter feel better" can't. Ask for a before/after table
  in the PR.
- **Verify with one command.** Run `scripts/verify.sh` in a trial worktree
  of the PR branch, then look at the few PNGs the change is about. Use the
  default 195×422 size, or `--crop`, for review. Full 1170×2532 frames cost
  far more to read and rarely show more.
- **Keep findings here.** When a gap slows work down, add it to the list above
  with a measured cost and a proposed fix.

## Roadmap

| # | Work | Status |
|---|---|---|
| — | `drive` build profile, `scripts/verify.sh`, this doc | done |
| 4 | `cargo drive feel` + mechanics tuning | done (#27) |
| 1 | Extract `golf-app` from the host | done (`golf-app`, driver stages through `App`) |
| 2 | Scripted input and golden input tests | done (`play --script`, `crates/app/src/tests.rs`) |
| 3 | State snapshots, `--wind`, copy-state hotkey | done |
| 6 | CI (`verify.sh` + wasm build) | done (`.github/workflows/ci.yml`) |
| 7 | Faster tests | done (~9.4 s → ~4.3 s) |
| 5 | Golden images | done (`cargo drive golden`) |
| 8 | Run-end reporting | done (per-run and batch reports in `runsim`) |
