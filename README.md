# Cozy Golf

A cozy top-down pixel-art golf game, phone-first (roguelike to come). Rust + macroquad,
with a deterministic, headless-first core.

```sh
cargo play                 # play natively
scripts/web.sh serve       # web preview at http://localhost:8000
cargo drive help           # headless driver: run / screenshot / search / autoplay
```

Touch: tap the course (or drag the ring) to set the target, tap the club card
to change club, then tap SWING and use the three-tap meter: start, tap at the
notch for power, tap on the white line for accuracy (early hooks, late slices).
Drag to pan, pinch to zoom, double-tap to recenter.

Keyboard: Left/Right aim, W/S distance (Shift for fine), Up/Down club, Space for
each meter tap, Esc cancels, C recenters, +/- or the wheel zoom, and R
restarts the round during play. Tap the on-screen buttons or press Enter or
Space to continue through the title, hole intros and scorecards.

On native builds, personal bests save to `cozy-golf/records.json` under your
platform's user data directory. Web builds keep bests for the current session.
A finished native round also writes `replays/latest-round.json`.

```sh
cargo drive round --replay replays/latest-round.json --png out/round.png
cargo drive run --screen scorecard --png out/scorecard.png --size 195x422
```

Toggle sound with M or the speaker button. The game remembers the setting.
Use `cargo drive run --hole content/holes/01_willow_bend.json --shot '{"club":"driver","power":0.9}' --sfx`
to see the shot's audio cue timeline with sim ticks.

## Builds

Native Linux builds and workspace-wide tests link the game's audio backend
against ALSA. Install `libasound2-dev` on Debian or Ubuntu, or
`alsa-lib-devel` on Fedora. These packages provide the `libasound.so` linker
symlink needed even when the `libasound.so.2` runtime is already installed.

Run the headless tests without the ALSA development package:

```sh
cargo test -p golf-sim -p golf-view -p golf-driver
```

See `docs/ENGINE.md` for the engine philosophy and `CLAUDE.md` for the rules
and the dev loop.
