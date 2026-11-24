# Cozy Golf

A cozy top-down pixel-art golf game, phone-first (roguelike to come). Rust + macroquad,
with a deterministic, headless-first core.

```sh
cargo play                 # play natively
scripts/web.sh serve       # web preview at http://localhost:8000
cargo drive help           # headless driver: run / screenshot / search / autoplay
```

Controls: Left/Right to aim (hold Shift for fine aim), Up/Down to change club,
hold and release Space to swing, R to restart the hole, Tab to skip to the next hole.

See `CLAUDE.md` for architecture, rules and the dev loop.
