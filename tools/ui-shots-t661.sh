#!/bin/bash
# T66.1: baseline screenshots of the cards of cw-app before the redesign of M66 (Contest, DX, Learn; "One" = single and "Many" = multi; 5 sizes;
# dark and light; RTTY demo). Demo scenes of the program (synthetic), not recordings. The phone size exists only for the page.
# usage: tools/ui-shots-t661.sh [out-dir]   (after cargo build --release -p cw-app; needs xvfb, convert)
set -uo pipefail
out=${1:-docs/results/t661-baza-shots}
secs=${SHOT_SECONDS:-24}
mkdir -p "$out"
sizes=(1920x1080 1366x768 1280x720 1024x600 800x600)
shoot() { # name demo extra...
  local name=$1 demo=$2; shift 2
  for theme in dark light; do
    for size in "${sizes[@]}"; do
      f="$out/program-$name-$theme-$size.png"
      [ -f "$f" ] && continue
      SHOT_SCREEN=1920x1080 tools/ui-shot.sh "$demo" "$secs" "$f" --size "$size" --theme "$theme" --lang pl "$@" >/dev/null 2>&1 || echo "FAILED $f"
    done
  done
}
shoot contest-one contest --workspace contest --mode single
shoot contest-many contest --workspace contest --mode multi
shoot dx-one dx --workspace dx --mode single
shoot dx-many dx --workspace dx --mode multi
shoot learn ragchew --workspace learn
shoot rtty rtty --workspace contest
