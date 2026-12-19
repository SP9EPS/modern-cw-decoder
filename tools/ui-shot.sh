#!/bin/bash
# Screenshot of the cw-app window in demo mode, without a display (T15.2).
# Usage: tools/ui-shot.sh <demo|-> <stream-seconds> <out.png> [extra cw-app args, e.g. --size 900x600]
#   `-` instead of a demo name: no `--demo`; give `--open <file.wav> [--my-call <CALL>]` in the extra arguments to play a file
# The virtual screen is 1920x1080 (a window of 1366 points is not cut to 1280); `SHOT_SCREEN=WxH` sets another (RU-19).
# Needs: xvfb libxkbcommon-x11-0 libgl1-mesa-dri libegl1 (and `convert` or `pnmtopng` for PNG).
# Not part of CI. Run from the repository root after `cargo build -p cw-app --release`.
set -euo pipefail
if [ $# -lt 3 ]; then
  echo "usage: $0 <ragchew|contest|dx|weak|rtty|-> <seconds> <out.png> [cw-app args]" >&2
  exit 2
fi
demo=$1; secs=$2; out=$3; shift 3
bin=${CW_APP:-target/release/cw-app}
[ -x "$bin" ] || bin=target/debug/cw-app
ppm="${out%.png}.ppm"
mkdir -p "$(dirname "$out")"
scene=(--demo "$demo")
[ "$demo" = "-" ] && scene=()
LIBGL_ALWAYS_SOFTWARE=1 xvfb-run -a -s "-screen 0 ${SHOT_SCREEN:-1920x1080}x24" \
  "$bin" "${scene[@]}" --demo-seconds "$secs" --shot "$ppm" "$@"
if command -v convert >/dev/null 2>&1; then
  convert "$ppm" "$out" && rm -f "$ppm"
elif command -v pnmtopng >/dev/null 2>&1; then
  pnmtopng "$ppm" > "$out" && rm -f "$ppm"
else
  echo "no convert/pnmtopng: left $ppm" >&2
fi
