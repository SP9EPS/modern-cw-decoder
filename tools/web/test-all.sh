#!/usr/bin/env bash
# Runs every browser and Node test of the web page (not the benchmark). Run tools/web/build.sh first.
#   tools/web/test-all.sh            as many tests at once as the computer has cores
#   tools/web/test-all.sh --jobs N   up to N tests at once; --jobs 1 is one test after the other
# Each test starts its own server on a free port and its own browser. test-long-read, test-film-save, test-replay and test-film-file (they measure times) always run alone, after the others.
# A test that opens a page for every size or state works on several pages at once (`each` in harness.mjs): WEB_TEST_PAGES of them, by default one per
# core and at most four; at N tests at once the cores are divided between them, so that the computer has the same load either way.
# The result lines come in the order of the test files, whatever the order of the runs, each with its number of checks and its seconds; the exit status
# is 1 when any test fails.
# A test that prints a line starting with `SKIP` (e.g. the bridge tests without a `cw-cli` that has `bridge --sdr`) is reported as `SKIP`
# and counted at the end: it did NOT run. Before a full run build the bridge: `cargo build --release -p cw-cli` (tools/web/build.sh does not).
set -u
cd "$(dirname "$0")/../.."
cores=$(node -p "require('os').availableParallelism()")
jobs=$cores
while [ $# -gt 0 ]; do
  case "$1" in
    --jobs) jobs="${2:-}"; shift $(($# > 1 ? 2 : 1)) ;; # without a number: the usage below (a `shift 2` would shift nothing, for ever)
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
    *test-long-read.mjs|*test-film-save.mjs|*test-replay.mjs|*test-film-file.mjs) ser+=("node $t") ;;
    *) par+=("node $t") ;;
  esac
done

if [ "$jobs" -gt 1 ] && [ -z "${WEB_TEST_PAGES:-}" ]; then
  pages=$((cores / jobs))
  export WEB_TEST_PAGES=$((pages > 1 ? pages : 1))
fi

# the order of the start: that of the files; at N tests at once the longest first, so that the run does not end with one long test on its own
# (a test missing here is only started later: the list needs no upkeep to be right)
longest="loop8 learn-layout bar-vectors loop6 lang-switch m66-langs loop7 i18n"
order=()
if [ "$jobs" -gt 1 ]; then
  for t in $longest; do
    for i in "${!par[@]}"; do case "${par[$i]}" in *"/test-$t.mjs"*) order+=("$i") ;; esac; done
  done
fi
for i in "${!par[@]}"; do case " ${order[*]:-} " in *" $i "*) ;; *) order+=("$i") ;; esac; done

tmp=$(mktemp -d); trap 'rm -rf "$tmp"' EXIT
run() { # run <index> <command>: the output, the verdict and the seconds go to files, so that parallel runs do not mix
  local from=$SECONDS
  # into the file at once, not through a pipe: a process that a failed test leaves behind would keep the pipe open, and this script would wait for ever
  if eval "$2" > "$tmp/$1.out" 2>&1; then echo ok > "$tmp/$1.rc"; else echo FAIL > "$tmp/$1.rc"; fi
  echo $((SECONDS - from)) > "$tmp/$1.s"
}
for i in "${order[@]}"; do
  while [ "$(jobs -rp | wc -l)" -ge "$jobs" ]; do wait -n; done
  run "$i" "${par[$i]}" &
done
wait
n=${#par[@]}
for c in "${ser[@]}"; do run "$n" "$c"; n=$((n + 1)); done

fail=0; n=0; checks=0; skipped=()
for c in "${par[@]}" "${ser[@]}"; do
  passed=$(grep -c '^PASS' "$tmp/$n.out"); checks=$((checks + passed)); s=$(cat "$tmp/$n.s")
  if [ "$(cat "$tmp/$n.rc")" = ok ]; then
    if grep -q '^SKIP' "$tmp/$n.out"; then
      echo "SKIP  $c ($(grep -m1 '^SKIP' "$tmp/$n.out"))"; skipped+=("$c")
    else
      echo "ok    $c ($passed checks, $s s)"
    fi
  else
    echo "FAIL  $c ($s s)"; grep -E "FAIL|Error" "$tmp/$n.out" | head -8; fail=1
  fi
  n=$((n + 1))
done
echo "$n runs, $checks checks passed, $SECONDS s"
if [ "${#skipped[@]}" -gt 0 ]; then
  echo "NOTE: ${#skipped[@]} test(s) SKIPPED (not run): build the bridge first with: cargo build --release -p cw-cli" >&2
fi
# the checks of the layout are written for Noto Sans: with a wider font a few of them fail although the page works
if [ "$fail" -ne 0 ] && command -v fc-match > /dev/null; then
  font=$(fc-match -f '%{family[0]}' system-ui)
  if [ "$font" != "Noto Sans" ]; then
    echo "NOTE: the checks of the layout are written for Noto Sans (package fonts-noto-core); the page is drawn in $font here, and a few of them fail for the width of its words alone" >&2
  fi
fi
exit $fail
