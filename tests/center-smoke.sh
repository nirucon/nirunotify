#!/bin/sh
# The notification centre in a private X server and D-Bus session: it opens
# and toggles, lists the history, follows new notifications without
# polling, dismisses, clears, switches do not disturb, and a NIRUX notice's
# open action runs its (allow-listed) program. Display: $CENTER_DISPLAY
# (default :711).
# Its own process group: whatever it starts ends with it (tests/pgroup.sh).
# shellcheck disable=SC1091
. "$(dirname "$0")/pgroup.sh"
set -eu
BIN=${1:?usage: center-smoke.sh BIN [SCREENSHOT.png]}
BIN=$(CDPATH='' cd -- "$(dirname "$BIN")" && pwd)/$(basename "$BIN")
SHOT=${2:-}
DISP=${CENTER_DISPLAY:-:711}
T=$(mktemp -d)
XVFB_PID=""
cleanup() {
  [ -z "$XVFB_PID" ] || kill "$XVFB_PID" 2>/dev/null || :
  rm -rf "$T"
}
trap cleanup EXIT INT TERM
mkdir -p "$T/home" "$T/runtime" "$T/bin"
chmod 700 "$T/runtime"
export T SHOT
Xvfb "$DISP" -screen 0 1280x800x24 -nolisten tcp >"$T/xvfb.log" 2>&1 &
XVFB_PID=$!
i=0
while [ ! -S "/tmp/.X11-unix/X${DISP#:}" ]; do
  i=$((i + 1)); [ "$i" -gt 100 ] && { cat "$T/xvfb.log"; exit 1; }
  sleep 0.05
done
# A stand-in for NIRUSETTINGS that records how it was started.
cat > "$T/bin/nirusettings" <<'EOF'
#!/bin/sh
printf '%s\n' "$*" > "$T/opened"
EOF
chmod +x "$T/bin/nirusettings"
export DISPLAY="$DISP" HOME="$T/home" XDG_CONFIG_HOME="$T/home/.config" \
  XDG_RUNTIME_DIR="$T/runtime" XDG_CACHE_HOME="$T/home/.cache" PATH="$T/bin:$PATH"
cat > "$T/body.sh" <<'BODY'
#!/bin/sh
set -eu
BIN="$1"
mkdir -p "$XDG_CONFIG_HOME/niruwm"
printf 'theme = "niru-noir"\n' > "$XDG_CONFIG_HOME/niruwm/config.toml"
fail() { echo "FAIL $*"; cat "$T/daemon.log" 2>/dev/null; exit 1; }
centres() { xdotool search --class NIRU-Notifications 2>/dev/null | wc -l | tr -d ' '; }
wait_centres() {
  n=0
  while [ "$(centres)" != "$1" ]; do
    n=$((n + 1)); [ "$n" -gt 100 ] && fail "expected $1 centre windows, have $(centres)"
    sleep 0.05
  done
}
key() { # WIN KEYS...: focus the window, then type with XTEST
  w=$1; shift
  xdotool windowfocus --sync "$w" 2>/dev/null || xdotool windowfocus "$w"
  xdotool key "$@"
}
history_count() { "$BIN" --history | wc -l | tr -d ' '; }
send() { # APP SUMMARY BODY URGENCY HINTS
  gdbus call --session --dest org.freedesktop.Notifications \
    --object-path /org/freedesktop/Notifications \
    --method org.freedesktop.Notifications.Notify \
    "$1" 0 '' "$2" "$3" '[]' "$5" 3000 >/dev/null
}
"$BIN" >"$T/daemon.log" 2>&1 &
DAEMON=$!
trap 'kill "$DAEMON" 2>/dev/null || :' EXIT INT TERM
n=0
until "$BIN" --count >/dev/null 2>&1; do
  n=$((n + 1)); [ "$n" -gt 100 ] && fail "daemon did not start"
  sleep 0.05
done
send Mail "Lunch on Friday?" "Anna: shall we?" 1 '{}'
send Chat "Build finished" "othala: all green" 2 '{"urgency": <byte 2>}'
send NIRUX "Frugal mode on: on battery" "Change it in Settings, Window manager, Battery and power." 0 \
  '{"category": <"x-nirux.auto">, "x-nirux-open": <"nirusettings --show niruwm:battery.frugal">}'
send Evil "Run" "x" 1 '{"x-nirux-open": <"sh -c reboot">}'
[ "$(history_count)" = 4 ] || fail "history has $(history_count) rows, want 4"
# A NIRUX notice gets the open action; a forbidden program gets none.
gdbus call --session --dest org.freedesktop.Notifications \
  --object-path /org/freedesktop/Notifications \
  --method org.freedesktop.Notifications.GetServerInformation >/dev/null
"$BIN" --center &
wait_centres 1
# The toggle: a second start closes it.
"$BIN" --center
wait_centres 0
"$BIN" --center &
wait_centres 1
WIN=$(xdotool search --class NIRU-Notifications | head -1)
# Follows a new notification without being asked (the watch line).
send Mail "Second mail" "Bo: hej" 1 '{}'
[ "$(history_count)" = 5 ] || fail "history has $(history_count) rows, want 5"
sleep 0.3
if [ -n "$SHOT" ] && command -v convert >/dev/null 2>&1; then
  xwd -id "$WIN" -silent | convert xwd:- "$SHOT"
fi
xwd -id "$WIN" -silent > "$T/center.xwd"
colours=$(convert "$T/center.xwd" -format %c histogram:info:- 2>/dev/null | wc -l)
[ "$colours" -gt 5 ] || fail "the centre looks empty ($colours colours)"
# The selection stays where it was; Home goes to the newest (Mail,
# "Second mail"), and Delete dismisses it.
key "$WIN" Home Delete
sleep 0.3
[ "$(history_count)" = 4 ] || fail "Delete left $(history_count) rows, want 4"
"$BIN" --history > "$T/h"; grep -q "Second mail" "$T/h" && fail "the dismissed notification is still in the history"
# D switches do not disturb.
key "$WIN" d
sleep 0.2
[ "$("$BIN" --dnd status)" = "dnd on" ] || fail "D did not switch do not disturb on"
key "$WIN" d
sleep 0.2
[ "$("$BIN" --dnd status)" = "dnd off" ] || fail "D did not switch do not disturb off"
# Groups by their newest: Evil, NIRUX, Chat, Mail. Down reaches the notice.
key "$WIN" Down Return
n=0
until [ -f "$T/opened" ]; do
  n=$((n + 1)); [ "$n" -gt 60 ] && fail "the notice's open action did not run nirusettings"
  sleep 0.05
done
[ "$(cat "$T/opened")" = "--show niruwm:battery.frugal" ] || fail "nirusettings got: $(cat "$T/opened")"
wait_centres 0
# The open action also works from a popup-less socket call, and a
# forbidden program never runs.
ID=$("$BIN" --history | awk -F'\t' '$2 == "Evil" {print $1}')
[ -n "$ID" ] || fail "no Evil row"
"$BIN" --open "$ID" | grep -q "nothing to open" || fail "a forbidden open command was accepted"
# Ctrl+L clears everything.
"$BIN" --center &
wait_centres 1
WIN=$(xdotool search --class NIRU-Notifications | head -1)
key "$WIN" ctrl+l
sleep 0.3
[ "$(history_count)" = 0 ] || fail "Ctrl+L left $(history_count) rows"
key "$WIN" Escape
wait_centres 0
# The daemon spawns the centre too (`center` on the socket, niructl and
# the bar use it).
python3 -c 'import os, socket
s = socket.socket(socket.AF_UNIX)
s.connect("%s/nirunotify-%d.sock" % (os.environ["XDG_RUNTIME_DIR"], os.getuid()))
s.sendall(b"center\n")
assert s.recv(64).startswith(b"ok")'
wait_centres 1
"$BIN" --center
wait_centres 0
echo "PASS center-smoke"
BODY
chmod +x "$T/body.sh"
dbus-run-session -- "$T/body.sh" "$BIN"
