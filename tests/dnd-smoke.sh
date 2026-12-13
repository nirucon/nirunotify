#!/bin/sh
# Do not disturb levels with real D-Bus and X11 in a private Xvfb: meeting
# lets only calls, reminders and listed apps pop up, presenting hides every
# popup, hold keeps everything but urgent ones and shows one summary card
# when it ends, and a timed level survives a restart and ends by itself.
# Display: $DND_DISPLAY (default :712).
#
#   tests/dnd-smoke.sh BIN [SCREENSHOT.png]
# Its own process group: whatever it starts ends with it (tests/pgroup.sh).
# shellcheck disable=SC1091
. "$(dirname "$0")/pgroup.sh"
set -eu
BIN=${1:?usage: dnd-smoke.sh BIN [SCREENSHOT]}
BIN=$(CDPATH='' cd -- "$(dirname "$BIN")" && pwd)/$(basename "$BIN")
SHOT=${2:-}
DISP=${DND_DISPLAY:-:712}
T=$(mktemp -d)
XVFB_PID=""
cleanup() {
  [ -z "$XVFB_PID" ] || kill "$XVFB_PID" 2>/dev/null || :
  rm -rf "$T"
}
trap cleanup EXIT INT TERM
mkdir -p "$T/home" "$T/runtime" "$T/state"
chmod 700 "$T/runtime"
export T SHOT
Xvfb "$DISP" -screen 0 1280x800x24 -nolisten tcp -noreset >"$T/xvfb.log" 2>&1 &
XVFB_PID=$!
i=0
while [ ! -S "/tmp/.X11-unix/X${DISP#:}" ]; do
  i=$((i + 1)); [ "$i" -gt 100 ] && { cat "$T/xvfb.log"; exit 1; }
  sleep 0.05
done
export DISPLAY="$DISP" HOME="$T/home" XDG_CONFIG_HOME="$T/home/.config" \
  XDG_RUNTIME_DIR="$T/runtime" XDG_CACHE_HOME="$T/home/.cache" XDG_STATE_HOME="$T/state"
cat > "$T/body.sh" <<'BODY'
#!/bin/sh
set -eu
BIN="$1"
mkdir -p "$XDG_CONFIG_HOME/nirunotify" "$XDG_CONFIG_HOME/niruwm"
printf 'default_timeout_ms = 1500\ncritical_timeout_ms = 1500\nmax_visible = 8\n' \
  > "$XDG_CONFIG_HOME/nirunotify/config.toml"
printf 'theme = "niru-noir"\n' > "$XDG_CONFIG_HOME/niruwm/config.toml"
fail() { echo "FAIL $*"; cat "$T/daemon.log" 2>/dev/null; exit 1; }
count() { xdotool search --class NIRUNOTIFY 2>/dev/null | wc -l | tr -d ' '; }
wait_count() { # N: wait until N popups show
  n=0
  while [ "$(count)" != "$1" ]; do
    n=$((n + 1)); [ "$n" -gt 120 ] && fail "expected $1 popups, have $(count) ($2)"
    sleep 0.05
  done
}
DAEMON=""
start() {
  "$BIN" >>"$T/daemon.log" 2>&1 &
  DAEMON=$!
  n=0
  until "$BIN" --dnd status >/dev/null 2>&1; do
    n=$((n + 1)); [ "$n" -gt 100 ] && fail "daemon did not start"
    sleep 0.05
  done
}
stop() { kill "$DAEMON" 2>/dev/null || :; wait "$DAEMON" 2>/dev/null || :; DAEMON=""; }
trap 'stop' EXIT INT TERM
start
[ "$("$BIN" --dnd status)" = "dnd off" ] || fail "starts off"

# Meeting: chat stays quiet, reminders, calls and urgent ones pop up.
[ "$("$BIN" --dnd meeting)" = "dnd meeting" ] || fail "meeting reply"
notify-send -a Discord "Anna" "lunch?"
sleep 0.4
[ "$(count)" = 0 ] || fail "a chat popped up during a meeting"
notify-send -a Calendar "Standup" "in 5 minutes"
wait_count 1 "reminder in a meeting"
notify-send -a teams-for-linux "Incoming call from Anna" ""
wait_count 2 "call in a meeting"
wait_count 0 "popups time out"

# Presenting: nothing pops up, not even urgent ones.
xprop -root -f _NIRUWM_PRESENTING 32c -set _NIRUWM_PRESENTING 1
sleep 0.3
notify-send -a Calendar "Standup" "now"
notify-send -u critical -a Battery "Battery low" "5 %"
sleep 0.5
[ "$(count)" = 0 ] || fail "a popup showed while presenting"
xprop -root -f _NIRUWM_PRESENTING 32c -set _NIRUWM_PRESENTING 0
sleep 0.3
notify-send -a Calendar "Standup" "really now"
wait_count 1 "reminder after presenting"
wait_count 0 "popups time out"

# Hold: everything waits, urgent ones break through, one card at the end.
[ "$("$BIN" --dnd hold)" = "dnd hold" ] || fail "hold reply"
notify-send -a Discord "One" ""
notify-send -a Calendar "Two" ""
notify-send -a teams "Incoming call" ""
sleep 0.5
[ "$(count)" = 0 ] || fail "hold let a popup through"
notify-send -u critical -a Battery "Battery low" "4 %"
wait_count 1 "urgent breaks through hold"
wait_count 0 "popups time out"
[ "$("$BIN" --dnd off)" = "dnd off" ] || fail "off reply"
wait_count 1 "the summary card"
[ -z "$SHOT" ] || import -window root "$SHOT"
"$BIN" --dnd on >/dev/null
"$BIN" --dnd off >/dev/null
sleep 0.4
[ "$(count)" = 1 ] || fail "on and off without hold showed another card"
[ "$("$BIN" --history | wc -l | tr -d ' ')" -eq 10 ] || fail "the history lost held notifications"

# Timers: the status names the end, it survives a restart, ends by itself.
case "$("$BIN" --dnd on --minutes 30)" in
  "dnd on until "[0-2][0-9]:[0-5][0-9]) ;;
  *) fail "timed status words" ;;
esac
before=$("$BIN" --dnd status)
stop
start
[ "$("$BIN" --dnd status)" = "$before" ] || fail "a timed level did not survive a restart"
case "$("$BIN" --dnd meeting --until 23:59)" in
  "dnd meeting until 23:59") ;;
  *) fail "--until" ;;
esac
"$BIN" --dnd bogus >/dev/null 2>&1 && fail "a bad level was accepted"
"$BIN" --dnd on --minutes 0 >/dev/null 2>&1 && fail "zero minutes were accepted"
stop
wait_count 0 "popups gone with the daemon"
# A hold that ends two seconds after the restart owes its card.
now=$(date +%s)
printf 'level=hold\nheld=2\nboot=x\nuntil=%s\n' "$((now + 2))" > "$XDG_STATE_HOME/nirunotify/dnd"
start
[ "$("$BIN" --dnd status | cut -d' ' -f1-3)" = "dnd hold until" ] || fail "saved hold"
n=0
until [ "$("$BIN" --dnd status)" = "dnd off" ]; do
  n=$((n + 1)); [ "$n" -gt 100 ] && fail "the timed hold did not end by itself"
  sleep 0.05
done
wait_count 1 "the summary after a timed hold"
[ ! -e "$XDG_STATE_HOME/nirunotify/dnd" ] || fail "off left the state file"
echo "PASS dnd-smoke"
BODY
chmod +x "$T/body.sh"
dbus-run-session -- "$T/body.sh" "$BIN"
