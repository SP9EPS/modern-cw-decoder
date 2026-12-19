#!/bin/bash
# Window screenshots of cw-app for the cases a reviewer looks at: the bar in several languages and widths, the compact bar,
# night palette, RTTY, settings. One call = one set of PNG files.
# Usage: tools/ui-scenes.sh [out-dir]            (default data/ui-probes/scenes)
#   SCENE_WAV=<file.wav> tools/ui-scenes.sh      plays that file (`--open`) instead of the contest demo scene
#   MY_CALL=<CALL>                               the operator's callsign of the windows (default: the demo's)
# Needs: the packages of tools/ui-shot.sh and `cargo build -p cw-app --release`. Uses a private HOME so that the settings of the
# user are not read or written. Not part of any test run.
set -u
cd "$(dirname "$0")/.."
out=${1:-data/ui-probes/scenes}
mkdir -p "$out"
export HOME
HOME=$(mktemp -d)
trap 'rm -rf "$HOME"' EXIT
extra=()
[ -n "${MY_CALL:-}" ] && extra=(--my-call "$MY_CALL")
# a file is played with `--open` (the same WAV the page opens); `-` tells ui-shot.sh not to add `--demo`
demo=contest
open=()
if [ -n "${SCENE_WAV:-}" ]; then demo=-; open=(--open "$SCENE_WAV"); fi
shot() {
  local name=$1 secs=$2; shift 2
  tools/ui-shot.sh "$demo" "$secs" "$out/$name" "${open[@]}" "${extra[@]}" "$@" >/dev/null 2>>"$out/errors.log" || echo "FAIL $name" >>"$out/errors.log"
  echo "done $name"
}
shot contest-en-800.png 75 --size 800x600 --lang en --workspace contest
shot contest-en-1000.png 75 --size 1000x700 --lang en --workspace contest
shot contest-en-1366.png 75 --size 1366x768 --lang en --workspace contest
shot compact-en.png 75 --size 1000x700 --lang en --workspace contest --compact
for l in it pt pt-BR ru uk de cs ja; do shot bar-$l-1000.png 40 --size 1000x700 --lang $l --workspace contest; done
for l in en ru it; do shot bar-$l-800.png 40 --size 800x600 --lang $l --workspace contest; done
shot contest-ru-1000-night.png 75 --size 1000x700 --lang ru --workspace contest --theme night
shot contest-en-800-night.png 75 --size 800x600 --lang en --workspace contest --theme night
shot settings-ru-mycall.png 20 --size 1000x700 --lang ru --open-settings mycall
echo "ALLDONE (errors, if any: $out/errors.log)"
