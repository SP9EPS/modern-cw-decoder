#!/usr/bin/env bash
# Runs every browser and Node test of the web page (not the benchmark). Run tools/web/build.sh first.
#   tools/web/test-all.sh            one test after the other, as before
#   tools/web/test-all.sh --jobs N   up to N tests at once (each test starts its own server on a free port and its own browser);
#                                    test-long-read (it measures times) always runs alone, after the others, and test-loop7
#                                    (the longest) runs as N slices of its languages (LOOP7_SHARD=i/N, see the test)
# The result lines come in the order of the test files, whatever the order of the runs; the exit status is 1 when any test fails.
# A test that prints a line starting with `SKIP` (e.g. the bridge tests without a `cw-cli` that has `bridge --sdr`) is reported as `SKIP`
# and counted at the end: it did NOT run. Before a full run build the bridge: `cargo build --release -p cw-cli` (tools/web/build.sh does not).
set -u
cd "$(dirname "$0")/../.."
jobs=1
while [ $# -gt 0 ]; do
  case "$1" in
    --jobs) jobs="${2:-}"; shift 2 ;;
    --jobs=*) jobs="${1#--jobs=}"; shift ;;
    *) echo "usage: $0 [--jobs N]" >&2; exit 2 ;;
  esac
done
case "$jobs" in ''|*[!0-9]*|0) echo "usage: $0 [--jobs N] (N >= 1)" >&2; exit 2 ;; esac

par=()   # commands that may run at the same time
ser=()   # commands that must run alone (they measure times)
for t in tools/web/test-*.mjs; do
  case "$t" in
    *test-wasm.mjs) par+=("node $t web/dist/pkg" "node $t web/dist/pkg-simd") ;;
    *test-long-read.mjs) ser+=("node $t") ;;
    *test-loop7.mjs)
      if [ "$jobs" -gt 1 ]; then
        for i in $(seq 1 "$jobs"); do par+=("LOOP7_SHARD=$i/$jobs node $t"); done
      else par+=("node $t"); fi ;;
    *) par+=("node $t") ;;
  esac
done

tmp=$(mktemp -d); trap 'rm -rf "$tmp"' EXIT
run() { # run <index> <command>: the output and the verdict go to files, so that parallel runs do not mix
  if out=$(eval "$2" 2>&1); then echo ok > "$tmp/$1.rc"; else echo FAIL > "$tmp/$1.rc"; fi
  printf '%s\n' "$out" > "$tmp/$1.out"
}
n=0
for c in "${par[@]}"; do
  while [ "$(jobs -rp | wc -l)" -ge "$jobs" ]; do wait -n; done
  run "$n" "$c" &
  n=$((n + 1))
done
wait
for c in "${ser[@]}"; do run "$n" "$c"; n=$((n + 1)); done

fail=0; n=0; skipped=()
for c in "${par[@]}" "${ser[@]}"; do
  if [ "$(cat "$tmp/$n.rc")" = ok ]; then
    if grep -q '^SKIP' "$tmp/$n.out"; then
      echo "SKIP  $c ($(grep -m1 '^SKIP' "$tmp/$n.out"))"; skipped+=("$c")
    else
      echo "ok    $c ($(grep -c '^PASS' "$tmp/$n.out") checks)"
    fi
  else
    echo "FAIL  $c"; grep -E "FAIL|Error" "$tmp/$n.out" | head -8; fail=1
  fi
  n=$((n + 1))
done
if [ "${#skipped[@]}" -gt 0 ]; then
  echo "NOTE: ${#skipped[@]} test(s) SKIPPED (not run): build the bridge first with: cargo build --release -p cw-cli" >&2
fi
exit $fail
