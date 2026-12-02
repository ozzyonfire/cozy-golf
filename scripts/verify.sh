#!/usr/bin/env bash
# One-shot verification for a change. Prints a compact summary and exits
# non-zero if any check fails. Run it from any worktree.
#   scripts/verify.sh            everything
#   scripts/verify.sh quick      tests + validate only
# VERIFY_BENCH=report reports the frame-time bench without failing on it
# (CI runners are slower than the dev box; keep it strict locally).
set -uo pipefail
cd "$(dirname "$0")/.."

fail=0
step() { printf '%-10s %s\n' "$1" "$2"; }

cargo build -q --profile drive -p golf-driver || { step build FAIL; exit 1; }
D=target/drive/golf-driver

if out=$(cargo test -q --workspace 2>&1); then
  passed=$(grep -oE '[0-9]+ passed' <<<"$out" | awk '{s+=$1} END {print s}')
  step tests "ok ($passed passed)"
else
  step tests FAIL; grep -E 'FAILED|panicked|error' <<<"$out" | head -20; fail=1
fi

if out=$($D validate 2>&1); then step validate ok
else step validate FAIL; grep -v '^ok' <<<"$out" | head -20; fail=1; fi

[ "${1:-}" = quick ] && exit $fail

for hole in content/holes/*.json; do
  line=$($D autoplay --hole "$hole" --skill casual --trials 30)
  summary=$(python3 -c 'import json,sys
d=json.loads(sys.stdin.read()); t=d["distribution"]
print(d["verdict"], "par", d["par"], "mean %.2f" % t["mean"], "p90 %g" % t["p90"], "unfinished %.0f%%" % t["unfinished_pct"])' <<<"$line")
  step autoplay "$(basename "$hole" .json): $summary"
  [[ $summary == ok* ]] || fail=1
done

# Pixel regression: staged scenes vs content/golden/hashes.json.
if out=$($D golden 2>&1); then
  step golden "ok ($(grep -oE '"scenes": [0-9]+' <<<"$out" | grep -oE '[0-9]+') scenes)"
else
  step golden FAIL; grep -E '^error|^  sheets' <<<"$out"; fail=1
fi

# The longest hole has the largest terrain cache, so it is the worst case.
bench=$($D bench --hole content/holes/05_foxglove_ridge.json | python3 -c 'import json,sys; d=json.load(sys.stdin); print(d["verdict"], "%.2f ms/frame, preview %.2f ms" % (d["frame_ms"], d["preview_sim_ms"]))')
if [ "${VERIFY_BENCH:-}" = report ]; then step bench "$bench (report only)"
else step bench "$bench"; [[ $bench == ok* ]] || fail=1; fi

if out=$($D runsim --seeds 1..10 --skill casual --picks first 2>&1) &&
   summary=$(python3 -c 'import json,sys
d=json.load(sys.stdin)
ends=",".join(f"{hole}:{count}" for hole,count in d["end_holes"].items())
print(f"{d['"'"'completed'"'"']}/{d['"'"'runs'"'"']} complete, ends {{{ends}}}, "
      f"score {d['"'"'score_vs_par'"'"']['"'"'mean'"'"']:+.1f} vs par, acorns {d['"'"'mean_acorns'"'"']:.1f}")
if any(int(hole) <= 3 and count for hole, count in d["end_holes"].items()):
    sys.exit("a casual run ended in the opening three holes")' <<<"$out"); then
  step runsim "$summary"
else
  step runsim FAIL
  head -20 <<<"$out"
  fail=1
fi

exit $fail
