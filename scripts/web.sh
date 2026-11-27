#!/usr/bin/env bash
# Build the web preview into web/dist (HTML, JS loaders and golf.wasm).
#   scripts/web.sh          build
#   scripts/web.sh serve    build, then serve on http://localhost:8000
#   scripts/web.sh zip      build, then pack web/golf-web.zip (upload to itch.io as HTML5)
#   scripts/web.sh watch    rebuild whenever code or content changes; also
#                           serves on :8000 unless something already does
set -euo pipefail
cd "$(dirname "$0")/.."

build() {
# `set -e` is off inside `build || ...`, so fail explicitly.
cargo build -p golf --release --target wasm32-unknown-unknown || return 1

# Match the JS loader and audio plugin to the versions in Cargo.lock.
crate_version() {
  sed -n "/^name = \"$1\"$/{n;s/^version = \"\(.*\)\"$/\1/p;}" Cargo.lock
}
ver=$(crate_version miniquad)
audio_ver=$(crate_version quad-snd)
registry="${CARGO_HOME:-$HOME/.cargo}/registry/src"
gl_js=$(ls -d "$registry"/*/miniquad-"$ver"/js/gl.js | head -1)
audio_js=$(ls -d "$registry"/*/quad-snd-"$audio_ver"/js/audio.js | head -1)

# Assemble beside web/dist and swap it in, so a running server never
# serves a half-copied build.
rm -rf web/dist.next && mkdir -p web/dist.next
cp web/index.html "$gl_js" "$audio_js" web/dist.next/
cp target/wasm32-unknown-unknown/release/golf.wasm web/dist.next/
if command -v wasm-opt >/dev/null; then
  wasm-opt -Os web/dist.next/golf.wasm -o web/dist.next/golf.wasm || return 1
fi
rm -rf web/dist && mv web/dist.next web/dist
echo "web/dist ready ($(du -h web/dist/golf.wasm | cut -f1) wasm, miniquad $ver)"
}

# no-store: phones otherwise keep serving a stale golf.wasm after rebuilds.
serve() {
python3 -c '
import functools, http.server
class H(http.server.SimpleHTTPRequestHandler):
    def end_headers(self):
        self.send_header("Cache-Control", "no-store")
        super().end_headers()
http.server.ThreadingHTTPServer(("", 8000), functools.partial(H, directory="web/dist")).serve_forever()
'
}

# Everything that ends up in golf.wasm: code, embedded content, the page.
# Files can vanish mid-scan (a branch switch, an editor's temp file); that
# only means another change, so a partial listing must not stop the watch.
fingerprint() {
  { find crates content web/index.html Cargo.toml Cargo.lock -type f -printf '%T@ %s %p\n' 2>/dev/null || true; } | sort | md5sum
}

if [ "${1:-}" = watch ]; then
  # Keep watching through any failure; `build` reports its own.
  set +e
  if ! python3 -c 'import socket; socket.create_connection(("localhost", 8000), 1)' 2>/dev/null; then
    serve & trap 'kill $!' EXIT
  fi
  last=""
  while true; do
    now=$(fingerprint)
    if [ "$now" != "$last" ]; then
      last=$now
      echo "[$(date +%T)] change seen, building"
      # A broken build keeps the previous web/dist.
      build || echo "[$(date +%T)] build failed, still serving the last good build"
    fi
    sleep 1
  done
fi

build
case "${1:-}" in
  serve) serve ;;
  zip)   (cd web/dist && python3 -m zipfile -c ../golf-web.zip index.html gl.js audio.js golf.wasm) && echo "web/golf-web.zip" ;;
esac
