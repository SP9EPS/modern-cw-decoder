#!/bin/bash
# Keyboard walk through the cw-app window under Xvfb: opens the demo, clicks into the text, opens and closes Settings with the
# keyboard, walks the Tab order of the bar, clears the callsign field and takes a crop of the screen after each step.
# Usage: tools/ui-keys.sh [out-dir] [lang] [theme] [width] [height]    (default data/ui-probes/keys en dark 1000 700)
#   SCENE_WAV=<file.wav> plays that file (`--open`) instead of the contest demo scene.
# Needs: xvfb, xdotool, imagemagick (`import`), `cargo build -p cw-app --release`. Private HOME; nothing of the user is touched.
set -u
cd "$(dirname "$0")/.."
out=${1:-data/ui-probes/keys}; lang=${2:-en}; theme=${3:-dark}; W=${4:-1000}; H=${5:-700}
mkdir -p "$out"
export HOME
HOME=$(mktemp -d)
bin=${CW_APP:-target/release/cw-app}
disp=${DISPLAY_NUM:-78}
Xvfb ":$disp" -screen 0 1400x800x24 >/dev/null 2>&1 &
xp=$!
trap 'kill "$xp" 2>/dev/null; rm -rf "$HOME"' EXIT
sleep 1
export DISPLAY=":$disp" LIBGL_ALWAYS_SOFTWARE=1
scene=(--demo contest)
[ -n "${SCENE_WAV:-}" ] && scene=(--open "$SCENE_WAV")
"$bin" "${scene[@]}" --size "${W}x${H}" --lang "$lang" --theme "$theme" --workspace contest >/dev/null 2>&1 &
ap=$!
sleep 10
win=$(xdotool search --pid "$ap" 2>/dev/null | tail -1)
xdotool windowmove "$win" 0 0
xdotool windowactivate "$win" 2>/dev/null
xdotool windowfocus "$win"
sleep 1
snap() { import -window root -crop "${W}x${H}+0+0" "$out/$lang-$W-$1.png"; echo "snap $1"; }
bar() { import -window root -crop "${W}x70+0+0" "$out/$lang-$W-$1.png"; echo "bar $1"; }
key() { xdotool key "$@"; sleep 0.8; }
xdotool mousemove 300 500 click 1; sleep 0.5; snap a0
key ctrl+comma; sleep 0.5; snap a1-settings
key Escape; sleep 0.5; snap a2-esc
for i in $(seq 1 12); do key Tab; bar "tab$i"; done
key Escape; sleep 0.3
# the callsign field of the bar: click, clear, confirm, then Esc
xdotool mousemove $((W - 170)) 16 click 1; sleep 1; snap c1-callclick
key ctrl+a; key BackSpace; key Return; sleep 0.5; snap c2-cleared
key Escape; sleep 1; snap c3-after-esc
sleep 40; snap c4-scene-end
kill "$ap"
