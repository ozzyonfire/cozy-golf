#!/usr/bin/env bash
# Build the web preview into web/dist (HTML, JS loaders and golf.wasm).
#   scripts/web.sh          build
#   scripts/web.sh serve    build, then serve on http://localhost:8000
#   scripts/web.sh zip      build, then pack web/golf-web.zip (upload to itch.io as HTML5)
set -euo pipefail
cd "$(dirname "$0")/.."

cargo build -p golf --release --target wasm32-unknown-unknown

# Match the JS loader and audio plugin to the versions in Cargo.lock.
crate_version() {
  sed -n "/^name = \"$1\"$/{n;s/^version = \"\(.*\)\"$/\1/p;}" Cargo.lock
}
ver=$(crate_version miniquad)
audio_ver=$(crate_version quad-snd)
registry="${CARGO_HOME:-$HOME/.cargo}/registry/src"
gl_js=$(ls -d "$registry"/*/miniquad-"$ver"/js/gl.js | head -1)
audio_js=$(ls -d "$registry"/*/quad-snd-"$audio_ver"/js/audio.js | head -1)

rm -rf web/dist && mkdir -p web/dist
cp web/index.html "$gl_js" "$audio_js" web/dist/
cp target/wasm32-unknown-unknown/release/golf.wasm web/dist/
if command -v wasm-opt >/dev/null; then
  wasm-opt -Os web/dist/golf.wasm -o web/dist/golf.wasm
fi
echo "web/dist ready ($(du -h web/dist/golf.wasm | cut -f1) wasm, miniquad $ver)"

case "${1:-}" in
  # no-store: phones otherwise keep serving a stale golf.wasm after rebuilds.
  serve) python3 -c '
import functools, http.server
class H(http.server.SimpleHTTPRequestHandler):
    def end_headers(self):
        self.send_header("Cache-Control", "no-store")
        super().end_headers()
http.server.ThreadingHTTPServer(("", 8000), functools.partial(H, directory="web/dist")).serve_forever()
' ;;
  zip)   (cd web/dist && python3 -m zipfile -c ../golf-web.zip index.html gl.js audio.js golf.wasm) && echo "web/golf-web.zip" ;;
esac
