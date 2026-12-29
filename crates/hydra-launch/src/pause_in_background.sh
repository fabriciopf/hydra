# Suspends every Windows game (Wine) while it is not the frontmost app and
# resumes it when it is. Wine keeps reporting the mouse to a window in the
# background, so games there still react to it.
#
# Runs outside Hydra so a game is never left suspended when Hydra quits. Ends,
# resuming everything, on TERM or after the games are gone.

pattern='\.exe'
# Never suspended: Windows components, stores (downloads) and installers.
ignore='windows.system32|explorer\.exe|steam\.exe|steamwebhelper|steamservice|EpicGamesLauncher|GalaxyClient|Battle\.net|setup[^\\/]*\.exe|unins[^\\/]*\.exe'
paused=" "
# Games that have been frontmost: one still loading is never suspended.
armed=" "

has() { case "$1" in *" $2 "*) return 0;; *) return 1;; esac; }
resume_all() { for p in $paused; do kill -CONT "$p" 2>/dev/null; done; }
trap resume_all EXIT
trap 'exit 0' INT TERM HUP

# A game: an .exe process macOS sees as an app with windows.
games() {
  for p in $(pgrep -fi "$pattern"); do
    ps -o command= -p "$p" | grep -qiE "$ignore" && continue
    lsappinfo info -only ApplicationType "$(lsappinfo find pid="$p")" 2>/dev/null |
      grep -q '"Foreground"' && echo "$p"
  done
}

seen=0
idle=0
while :; do
  front=$(lsappinfo info -only pid "$(lsappinfo front)" | tr -dc '0-9')
  current=" $(games | tr '\n' ' ') "
  if [ -n "${current// /}" ]; then seen=1; idle=0; else idle=$((idle + 1)); fi
  if [ -n "$front" ]; then
    for p in $current; do
      if [ "$p" = "$front" ]; then
        has "$armed" "$p" || armed="$armed$p "
        has "$paused" "$p" && { kill -CONT "$p" 2>/dev/null; paused=${paused/ $p / }; }
      elif has "$armed" "$p"; then
        has "$paused" "$p" || { kill -STOP "$p" 2>/dev/null && paused="$paused$p "; }
      fi
    done
    for p in $paused; do
      has "$current" "$p" || { kill -CONT "$p" 2>/dev/null; paused=${paused/ $p / }; }
    done
  fi
  # about 30 s after the game closed, or 15 min without it ever showing up
  if { [ "$seen" = 1 ] && [ "$idle" -gt 60 ]; } || [ "$idle" -gt 1800 ]; then exit 0; fi
  sleep 0.5
done
