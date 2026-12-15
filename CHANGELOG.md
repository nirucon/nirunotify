# Changelog

Earlier releases are described in their release notes and commit messages.

## 0.16.0 (2026-12-15)

### Added

- `x-nirux-open-2` and `x-nirux-open-3` (each with a `-label`): up to two
  more actions that NIRUNOTIFY runs itself, also after the sender has gone,
  from the popup or with `--open ID KEY`. Senders cannot use these keys for
  anything else.
- `niructl tip next` and `niructl tip off` are allowed actions (NIRUX
  tips), and manual topics may carry an `#anchor`.

## 0.15.0 (2026-12-13)

### Added

- **Do not disturb levels.** `--dnd meeting` lets only calls, reminders,
  urgent notifications and the apps in the new `dnd_allow` list pop up;
  `--dnd hold` keeps everything back (no popups, no notification, device,
  network or power sounds) except urgent notifications, and going back to
  `off` shows one card, "N notifications while you focused", that opens the
  notification centre. While the screen is presented or shared
  (`_NIRUWM_PRESENTING`), nothing pops up at any level.
- **Timed do not disturb.** `--dnd on|meeting|hold --minutes N` or
  `--until HH:MM` ends by itself; the level and its end live in
  `~/.local/state/nirunotify/dnd`, so a timed level survives a restart and a
  reboot. One deadline, no polling.
- `--dnd status` prints `dnd off`, `dnd on`, `dnd meeting` or `dnd hold`,
  with ` until HH:MM` while timed; the control socket mirrors the CLI.
- The notification centre's header shows the level and its end.
- `tests/dnd-smoke.sh` (CI): meeting, presenting, hold and its card, timers
  across a restart.

### Changed

- `--dnd` with an unknown word exits with status 1 and the usage.
- The centre's active buttons pick the text colour that stands out on the
  accent, so a dark accent in a light theme stays readable.

## 0.14.0 (2026-12-12)

### Changed

- **Nirufont Mono is the default font** through NIRUKIT 0.11.0's monospace
  pattern (Nirufont Mono, then JetBrainsMono Nerd Font, JetBrains Mono,
  DejaVu Sans Mono), so the old fonts remain the fallback; `font_path` still
  wins. The popups, the OSD and the notification centre keep their
  monospaced design.
- **OSD icons from Nirufont**: volume (off, low, medium, high, Solid mute),
  brightness (low, medium, high), microphone (Solid when muted), keyboard
  light and a new `night-light` channel icon. The OSD draws the first icon
  the font has: Nirufont, then the Nerd Font glyph of before, then none.
- **Urgency icons**: popups and the notification centre show
  urgency-low, urgency-normal or urgency-critical (Solid, in the error
  colour) before the summary when the font has them. The centre's title has
  the notification-centre icon and Do not disturb its own icon (Solid while
  on). Without Nirufont everything is drawn as before.
- NIRUKIT 0.11.0 (was 0.6.0).

## 0.13.0 (2026-12-08)

### Added

- **Notification centre**, `nirunotify --center` (a toggle): the session's
  notifications newest first, grouped by app, with the time, do not
  disturb, Clear all, and Open and Dismiss per notification. A window of its
  own, only while it is open; it sleeps on a `watch` connection to the
  daemon and reads the history again only when it changes.
- The `x-nirux-open` hint (and `x-nirux-open-label`): a NIRUX notice names
  what opens its subject, for example `nirusettings --show
  niruwm:battery.frugal`. NIRUNOTIFY offers it as an action and runs it
  itself, also after the sender has gone. Only NIRUSETTINGS, NIRULAUNCHER
  and `nirux manual` are allowed, with plain arguments.
- Control socket: `history2`, `open ID [KEY]`, `forget ID`, `watch`,
  `center`; CLI `--center`, `--open ID [KEY]`, `--forget ID`.
- `tests/center-smoke.sh`: the centre in Xvfb and a private D-Bus.

## 0.12.1 (2026-12-08)

Internal cleanup and test hygiene, no change in behaviour. Needs nirux-ipc
0.3.0.

- The device event socket for power and device sounds comes from
  `nirux_ipc::uevent` instead of a copied file.
- Tests: every test that starts helpers (Xvfb, dbus-daemon, dbus-monitor,
  fixtures) runs in a process group of its own (`tests/pgroup.sh`, with
  setsid). When the test ends, fails or is interrupted, whatever is still
  in that group is ended, so a run leaves no orphans behind. Only that
  group is signalled.

## 0.12.0 (2026-12-07)

Needs NIRUKIT 0.6.0.

### Changed

- **Idle wakeups: 2.2 per second down to about 0.1.** The D-Bus stack
  (zbus) reads the session bus cookie on a `blocking` pool thread, and
  blocking 1.7 kept that thread alive after its work and woke it every
  500 ms for as long as the daemon ran. The lock file pins blocking 1.6.1,
  whose idle threads exit after half a second. Nothing else changes.
- **Device events are filtered in the kernel.** Where udev runs, the
  device event socket reads udev's broadcast with a classic BPF filter
  (libudev's own encoding) that passes only the subsystems needed
  (power_supply, usb, sound, drm, bluetooth), so a noisy device (a thermal
  zone reporting every second) no longer wakes the process. Without udev,
  or when the filter is refused, the kernel's broadcast is read unfiltered
  as before. `NIRU_UEVENT_KERNEL=1` forces that. The code is
  `src/uevent.rs`, the same file in NIRUBAR, NIRUNOTIFY and NIRUWM.
- **HiDPI.** The notifications and the OSD grow with the suite's scale
  (`nirukit::look`): `NIRU_UI_SCALE` (0.75 to 2.5, `1` turns it off), else
  `ui_scale` at the top of `~/.config/niruwm/appearance.toml` (a number, or
  `"auto"` for the monitor's physical size), else `Xft.dpi` / 96. The font
  size, the width and the margin are scaled; at scale 1 nothing changes.
- The font is found with the suite's one monospace pattern
  (`nirukit::look::MONO_PATTERN`, which also tries JetBrains Mono before
  DejaVu Sans Mono), and a missing font is reported as "Could not find a
  monospaced font: REASON. Install a font ... or set font_path in the
  config."

## 0.11.0

Needs nirux-ipc 0.2.0.

### Changed

- **The lock state, configuration serial, theme and monitor table come from
  the NIRUX registry (`nirux-ipc`).** `_NIRU_LOCK_READY`,
  `_NIRU_CONFIG_SERIAL`, `_NIRUWM_THEME` and `_NIRUWM_MONITORS` are interned
  once at start; the monitor table is no longer interned again for every
  popup placement. Names, formats and behaviour are unchanged (a lock counts
  only while its window is viewable, as before), so this release works with
  older and newer NIRULOCK and NIRUWM.

## 0.10.0

- Built on NIRUKIT's theme and text layers (roadmap phase 2, step 7). The
  D-Bus service, windows, OSD, sounds, device events and the control
  socket are unchanged.
- Text: the font and its glyph masks come from NIRUKIT and are shared by
  every popup and the OSD. Before, each notification ran `fc-match` and
  read the whole font file twice (once to measure, once to draw) and
  rasterised its glyphs again; now the font is mapped once, the `fc-match`
  answer is cached between starts (asked again after a config reload or
  when fontconfig's caches change, so a font installed later is found)
  and each glyph is rasterised once. Still one font only: a character it
  lacks is its missing-glyph box, as before.
- Theme: the built-in palettes come from NIRUKIT (the same table as
  NIRUWM's). User theme files, `appearance.toml` and the live reload on
  `_NIRU_CONFIG_SERIAL` and `_NIRUWM_THEME` work as before.
- Same look: the 15 golden images of NIRUKIT's `golden/nirunotify.sh` (a
  stack of five notifications, characters the font lacks, the volume and
  brightness OSD and a theme changed while the service runs, in three
  themes) are identical, pixel for pixel, to 0.9.1.
- Numbers (othala, JetBrainsMono Nerd Font, two rounds): a notification on
  screen 22/20 ms -> 5/9 ms after the call (medians of 10); memory after
  10 notifications 8.0 MB -> 6.2 MB (anonymous 3.1 MB -> 0.7 MB); memory
  at rest and the time to own the bus name unchanged (5.4 to 5.6 MB,
  3 ms); idle wakeups unchanged (65 and 67 -> 89 and 66 context switches
  over 30 s, no CPU ticks; the 89 was a one-off); binary 5,488,920 ->
  5,547,832 bytes (+1.1 %).
- `install.sh` VERSION follows (`tests/installer_version.rs`).
