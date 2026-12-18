#!/usr/bin/env bash
# Runs inside the container made for the screens: pictures and a short film of the terminal
# program `ht`, in an xterm on the virtual screen. Output goes to /shots.
set -euo pipefail
mkdir -p /shots
Xvfb :9 -screen 0 1000x620x24 >/dev/null 2>&1 &
sleep 1
export DISPLAY=:9 TERM=xterm-256color LANG=C.UTF-8 TW_ICONS=plain
HT=/tmp/ht
cp /src/target/x86_64-unknown-linux-musl/release/ht "$HT"
START=$(date +%s.%N)
now() { awk -v a="$(date +%s.%N)" -v b="$START" 'BEGIN { printf "%.2f", a - b }'; }
ffmpeg -loglevel error -y -f x11grab -framerate 5 -video_size 1000x590 -i :9 -t 200 /tmp/rec.mkv >/dev/null 2>&1 &
FF=$!
sleep 1
xterm -xrm 'XTerm*allowSendEvents: true' -geometry 124x34+0+0 -fa 'DejaVu Sans Mono' -fs 10 \
  -bg '#1c1f26' -fg '#d9dde6' -b 6 +sb -e "$HT" >/dev/null 2>&1 &
sleep 3
key() { xdotool key --delay 80 "$@"; sleep "${PAUSE:-1.6}"; }
shot() { import -window root -crop 1000x590+0+0 +repage "/shots/tui-$1.png"; echo "shot $1"; }
source /src/packaging/screens/tui-script.sh
kill -INT "$FF" 2>/dev/null || true
wait "$FF" 2>/dev/null || true
# The wait for the check is cut out of the film.
echo "modal=${T_MODAL} end=${T_END}"
cut() { awk -v t="$1" -v d="$2" 'BEGIN { printf "%.2f", t + d }'; }
ffmpeg -loglevel error -y -i /tmp/rec.mkv -filter_complex \
  "[0:v]trim=start=3:end=8,setpts=PTS-STARTPTS[a];\
[0:v]trim=start=$(cut "$T_MODAL" -1):end=$(cut "$T_END" 1),setpts=PTS-STARTPTS[b];\
[a][b]concat=n=2:v=1:a=0,fps=5,scale=860:-1:flags=lanczos,split[x][y];[x]palettegen=max_colors=96[p];[y][p]paletteuse=dither=bayer:bayer_scale=4" \
  /shots/demo.gif
echo done
