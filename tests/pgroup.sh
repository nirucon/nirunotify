# shellcheck shell=sh
# Sourced first by a test script: the test runs in a process group of its
# own (setsid), and when it ends, fails or is interrupted, every process
# still in that group is ended: Xvfb, dbus-daemon, dbus-monitor and whatever
# else the test started, also when the test's own clean-up missed one. Only
# that group is signalled, never other processes on the machine.
#
#   . "$(dirname "$0")/pgroup.sh"
#
# The test itself runs as a child of this wrapper with the same arguments,
# working folder, standard input and output, and its exit status is the
# wrapper's. A test started by another test that already did this stays in
# the caller's group. Without setsid the test runs as before.
if [ -z "${NIRU_TEST_PGROUP:-}" ] && command -v setsid >/dev/null 2>&1; then
  NIRU_TEST_PGROUP=1
  export NIRU_TEST_PGROUP
  # The script's own interpreter, from its first line (sh without one).
  pg_shell=$(sed -n '1s/^#![[:space:]]*//p' "$0")
  # Standard input survives the background start (it would be /dev/null).
  exec 3<&0
  # shellcheck disable=SC2086 # pg_shell may be "/usr/bin/env bash"
  setsid ${pg_shell:-sh} "$0" "$@" <&3 3<&- &
  pg=$!
  exec 3<&-
  # A child of a non-interactive shell is never a group leader, so setsid
  # does not fork: the test's pid is its session's and process group's id.
  # A helper may move to a process group of its own (a daemon's
  # process_group(0)) but stays in the session, so both are ended.
  pg_left() {
    ps -o pid= -s "$pg" 2>/dev/null || :
  }
  pg_signal() {
    kill "-$1" "-$pg" 2>/dev/null
    pg_rc=$?
    for pg_p in $(pg_left); do kill "-$1" "$pg_p" 2>/dev/null && pg_rc=0; done
    return "$pg_rc"
  }
  pg_end() {
    pg_signal TERM || return 0
    pg_i=0
    while { kill -0 "-$pg" 2>/dev/null || [ -n "$(pg_left)" ]; } && [ "$pg_i" -lt 40 ]; do
      sleep 0.05
      pg_i=$((pg_i + 1))
    done
    pg_signal KILL || :
  }
  trap 'pg_end; exit 130' INT
  trap 'pg_end; exit 143' TERM
  trap 'pg_end; exit 129' HUP
  set +e
  wait "$pg"
  pg_status=$?
  pg_end
  exit "$pg_status"
fi
