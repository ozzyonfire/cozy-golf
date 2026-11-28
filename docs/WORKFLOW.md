# Workflow: how we iterate, and how to make it faster

`docs/ENGINE.md` explains why the engine is headless-first. This file records
how well that works in practice, what slows us down, and the plan to fix it.
Update the findings when something changes. Numbers were measured on the dev
box (4 cores) on 2026-11-26.

## The loop today

Measured warm on the dev box on 2026-11-28.

| Step | Command | Time |
|---|---|---|
| Rebuild the driver after a sim edit | `cargo drive …` (`drive` profile) | ~1 s (was ~12 s with release + LTO) |
| Stage a state and save a PNG | `cargo drive run --ball … --preview … --png` | 0.04 s |
| Reload a saved situation | `cargo drive run --state out/rest.json --png …` | 0.04 s |
| Play a scripted tap/meter session | `cargo drive play --script content/scripts/01_meter_swing.json` | ~1 s |
| A scripted session as one sheet | `play --script … --contact out/s.png` | 0.9 s |
| One shot as a contact sheet | `run --shot … --contact --every 5` | 0.1 s |
| Mid-run pouch screen | `run --screen runstatus --items …` | 0.26 s |
| 30 seeded casual rounds of a hole | `autoplay --trials 30` | 0.18 s |
| Pixel regression on 28 scenes | `cargo drive golden` | 2 s |
| 50 seeded casual runs with balance report | `runsim --seeds 1..50 --skill casual --picks first` | 1.4 s |
| Every check at once | `scripts/verify.sh` | ~14 s warm; `quick` mode runs tests + validate only |
| Workspace tests | `cargo test --workspace` | ~9 s, no test binary over 2.5 s |
| Pull request checks | GitHub Actions (`.github/workflows/ci.yml`) | ~3 min verify, ~40 s wasm |

`scripts/verify.sh` runs the tests, content validation, casual autoplay on
every authored hole, golden images, the frame-time bench on the largest
hole, and ten seeded casual runs. It prints one line per check and exits
non-zero on a failure, so an agent can verify a branch without reading pages
of JSON. CI runs it on every pull request with `VERIFY_BENCH=report` (the
bench is printed but can't fail on shared runners), plus the wasm build.

## What works well

- **Determinism.** Replays, seeded autoplay verdicts and `best` searches give
  the same answer every time. The `drive` profile without LTO still produces
  byte-identical runs and PNGs (checked against release on seeds 1–3 and a
  Fern Creek shot). Casual autoplay on the CI runner matches the dev box.
- **Staging.** Ball position, wind, previews, meter state, toasts, item
  pouches, every round and run screen, device size, DPI, zoom and touch
  hints are all flags, and `--state` loads a whole saved situation.
  Contact sheets and `--crop` make motion and small details cheap to inspect.
- **One renderer, one app.** HUD and course come from `golf_view::Scene`, and
  the interaction logic comes from `golf_app::App`, so a driver PNG shows the
  same pixels a player sees after the same inputs.
- **Bugs become files.** F6 in the game (or three fingers on the web) saves a
  state that `--state` reproduces, and a `play --script` reproduces input.

## Findings

All eight findings from the 2026-11-26 review are closed. The original
problem and fix are kept short below for the record. Add new gaps at the end
with a measured cost and a proposed fix.

### 1. Game-flow logic lived in the macroquad host — done (#30)

`crates/game/src/main.rs` was about 1,100 lines and owned the target, AUTO
club, spin, shot type, meter taps, gestures, relief panel and `Ui`
construction, so the driver rebuilt a `Ui` itself and screenshots could
drift. `crates/app` (`golf-app`) now owns that logic headlessly
(`App::input`, `tick`, `ui`). The game is a thin host and the driver stages
every screen through `App`.

### 2. No scripted input — done (#30, #37)

`cargo drive play --script FILE` drives `App` with taps, drags, pinches,
keys, holds and waits, and saves PNGs at `png` steps. `--contact` tiles the
whole session into one labelled sheet, and `{"mark":…}` adds a frame
without a PNG. Golden input tests live in `crates/app/src/tests.rs`.

### 3. No single "load this exact situation" file — done (#32)

Versioned app snapshots cover the rested ball, relief, Acorn Trail progress
and loadout, shot setup, camera and effects. `run` and `play` load them with
`--state` and write them with `--dump-state`. `--wind x,y` overrides wind.
F6 (native, writes `out/state-<n>.json`) and a three-finger touch (web,
logs to the console) capture the current game.

### 4. Feel couldn't be measured — done (#27)

`cargo drive feel` reports flight, shaping, wind, meter windows, putt make
rates, lies and trees, and a test locks the calibration ranges. Every
physics change should paste the before and after `feel` tables into its PR.

### 5. No visual regression check — done (#35)

`cargo drive golden` renders every scene in `content/golden/scenes.json`
(round and run screens, aim, meter, flight, lies, putting, relief, a
`--state` snapshot, five device sizes) and compares hashes with
`content/golden/hashes.json`. A mismatch writes expected | actual | diff
sheets to `out/golden/`; `--bless` accepts intended changes.

### 6. No CI — done (#31)

`.github/workflows/ci.yml` runs `scripts/verify.sh` and the wasm build on
every pull request and push to `main`, with the cargo cache.

### 7. Slow test — done (#31)

The 10 s runsim test had already dropped to 0.5 s once `golf-app` built
optimised. The real cost had moved to the hole generator gate. Scoped
threads in the test modules and no overflow checks for sim, view and app in
dev builds took the suite from 9.4 s to 4.3 s at the time. It has grown back
to ~9 s warm with more tests (116), with no single binary over 2.5 s.

### 8. Run balance had no signal — done (#36)

`runsim` reports each run's ending hole, reason, acorns, per-hole score and
acorn changes, and upgrade picks. `--seeds 1..50` aggregates completion,
ending holes, score percentiles and pick rates per offer. Baseline at merge
(50 seeds, casual): 49/50 complete with `first`, 48/50 with `random`, 44/50
with `item`.

## Agent workflow

- **One implementation agent at a time.** Brief an `Agent` subagent with
  `isolation: worktree`, verify its branch, merge with `--no-ff`, push, run
  `scripts/web.sh`, then start the next.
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
| 1 | Extract `golf-app` from the host | done (#30) |
| 2 | Scripted input, golden input tests, session contact sheets | done (#30, #37) |
| 6, 7 | CI, faster tests | done (#31) |
| 3 | State snapshots, `--wind`, copy-state hotkey | done (#32) |
| 5 | Golden images | done (#35) |
| 8 | Run-end and balance reporting | done (#36) |

Nothing is open. Record the next gap under Findings when one slows work down.
