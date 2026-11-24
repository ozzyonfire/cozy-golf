#!/usr/bin/env bash
# Build the web preview into web/dist (static files: index.html, gl.js, golf.wasm).
#   scripts/web.sh          build
#   scripts/web.sh serve    build, then serve on http://localhost:8000
#   scripts/web.sh zip      build, then pack web/golf-web.zip (upload to itch.io as HTML5)
set -euo pipefail
cd "$(dirname "$0")/.."

cargo build -p golf --release --target wasm32-unknown-unknown

# miniquad's JS loader must match the crate version in Cargo.lock.
ver=$(grep -A1 'name = "miniquad"' Cargo.lock | sed -n 's/version = "\(.*\)"/\1/p')
gl_js=$(ls -d "${CARGO_HOME:-$HOME/.cargo}"/registry/src/*/miniquad-"$ver"/js/gl.js | head -1)

rm -rf web/dist && mkdir -p web/dist
cp web/index.html "$gl_js" web/dist/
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
  zip)   (cd web/dist && python3 -m zipfile -c ../golf-web.zip index.html gl.js golf.wasm) && echo "web/golf-web.zip" ;;
esac
