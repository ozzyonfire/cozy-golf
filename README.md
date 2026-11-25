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
each meter tap, Esc cancels, C recenters, +/- or the wheel zoom, R restarts the
hole, Tab skips to the next hole.

See `docs/ENGINE.md` for the engine philosophy and `CLAUDE.md` for the rules
and the dev loop.
