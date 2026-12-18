# What the film shows: the check, the question about updates, the problems with what each
# fix would change, and the typed word that every change asks for. It is cancelled in the end:
# the demo machine is a container and has nothing to apply it to. The wait for the check is cut.
# The check is over when the yellow frame of "in progress" is gone; on a busy machine that
# takes from half a minute to several.
sleep 20
for _ in $(seq 1 150); do
  px=$(import -window root -crop 1x1+19+300 +repage -depth 8 txt:- | tail -1 | sed 's/.*srgb(\([0-9]*\),\([0-9]*\),\([0-9]*\)).*/\1 \2 \3/')
  set -- $px
  [ "${1:-0}" -gt 180 ] && [ "${2:-0}" -gt 140 ] && [ "${3:-255}" -lt 80 ] || break
  sleep 3
done
sleep 1
T_MODAL=$(now)
shot 1-updates
key Escape
shot 2-task
key f
shot 3-problems
key Down
sleep 1.5
shot 3b-second
key Up
PAUSE=0.8 key Return
shot 4-confirm
xdotool type --delay 160 APPLY; sleep 2
shot 4b-typed
key Escape
sleep 2
T_END=$(now)
