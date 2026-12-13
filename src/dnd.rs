//! Do not disturb levels, timers and the filter that decides what pops up.
//!
//! Levels (`nirunotify --dnd LEVEL`):
//! - `off`: everything shows, as without DND.
//! - `on`: nothing pops up and notification sounds are held; with
//!   `critical_ignore_dnd = true` urgent notifications still show.
//! - `meeting`: only calls, reminders, urgent notifications and the apps in
//!   `dnd_allow` pop up.
//! - `hold`: nothing pops up and no sounds play, only urgent (critical)
//!   notifications break through. What was held is counted, and leaving hold
//!   for `off` shows one summary card that opens the notification centre.
//!
//! While the screen is presented or shared (the window manager's root
//! property `_NIRUWM_PRESENTING`, set by NIRUPRES and `niructl present on`),
//! nothing pops up at any DND level other than `off`, urgent ones included,
//! so nothing private lands on a shared screen. Everything still goes into
//! the history.
//!
//! `--minutes N` or `--until HH:MM` ends a level by itself. The level, its
//! end and the held count live in a small state file
//! (`$XDG_STATE_HOME/nirunotify/dnd`), so a timed level survives a restart
//! of NIRUNOTIFY and a reboot; an untimed level survives a restart within the
//! same boot only (the window manager applies its persisted mode again at
//! login).

use std::path::PathBuf;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Level {
    #[default]
    Off,
    On,
    Meeting,
    Hold,
}

impl Level {
    pub fn word(self) -> &'static str {
        match self {
            Level::Off => "off",
            Level::On => "on",
            Level::Meeting => "meeting",
            Level::Hold => "hold",
        }
    }

    pub fn parse(word: &str) -> Option<Self> {
        match word {
            "off" => Some(Level::Off),
            "on" => Some(Level::On),
            "meeting" => Some(Level::Meeting),
            "hold" => Some(Level::Hold),
            _ => None,
        }
    }
}

/// The DND state the daemon keeps.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct State {
    pub level: Level,
    /// When the level ends by itself (Unix seconds).
    pub until: Option<u64>,
    /// Notifications held back during `hold`.
    pub held: u32,
}

impl State {
    /// `dnd off`, `dnd on`, `dnd meeting`, `dnd hold`, with ` until HH:MM`
    /// while timed.
    pub fn status(&self) -> String {
        match (self.level, self.until) {
            (Level::Off, _) | (_, None) => format!("dnd {}", self.level.word()),
            (level, Some(t)) => format!("dnd {} until {}", level.word(), clock(t)),
        }
    }

    /// Whether the timed level has run out at `now`.
    pub fn expired(&self, now: u64) -> bool {
        self.level != Level::Off && self.until.is_some_and(|t| t <= now)
    }

    /// Switch to `level` (with its end). Returns how many notifications were
    /// held when this leaves `hold` for `off`, which earns the summary card.
    pub fn set(&mut self, level: Level, until: Option<u64>) -> Option<u32> {
        let summary = (self.level == Level::Hold && level == Level::Off && self.held > 0)
            .then_some(self.held);
        if level != Level::Hold || self.level != Level::Hold {
            self.held = 0;
        }
        self.level = level;
        self.until = if level == Level::Off { None } else { until };
        summary
    }
}

/// What a control command asks for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Command {
    Status,
    Set(Level, Option<u64>),
    Toggle(Option<u64>),
}

pub const USAGE: &str =
    "dnd needs on, off, toggle, meeting, hold or status [--minutes N | --until HH:MM]";

/// Parse `on|off|toggle|meeting|hold|status [--minutes N | --until HH:MM]`.
/// `minutes` and `until` may also be written without the dashes.
pub fn parse_command(words: &[&str], now: u64) -> Result<Command, String> {
    let Some((&action, rest)) = words.split_first() else {
        return Ok(Command::Status);
    };
    let mut until = None;
    let mut i = 0;
    while i < rest.len() {
        let value = rest.get(i + 1).copied();
        match rest[i].trim_start_matches('-') {
            "minutes" | "for" => {
                let n: u64 = value
                    .and_then(|v| v.parse().ok())
                    .filter(|n| (1..=24 * 60).contains(n))
                    .ok_or("--minutes needs a number from 1 to 1440")?;
                until = Some(now + n * 60);
            }
            "until" => {
                let (h, m) = value
                    .and_then(parse_hhmm)
                    .ok_or("--until needs a time as HH:MM")?;
                until = Some(next_local(now, h, m));
            }
            _ => return Err(USAGE.into()),
        }
        i += 2;
    }
    match action {
        "status" if until.is_none() => Ok(Command::Status),
        "toggle" => Ok(Command::Toggle(until)),
        "off" if until.is_none() => Ok(Command::Set(Level::Off, None)),
        word => match Level::parse(word) {
            Some(level) if level != Level::Off => Ok(Command::Set(level, until)),
            _ => Err(USAGE.into()),
        },
    }
}

fn parse_hhmm(text: &str) -> Option<(u32, u32)> {
    let (h, m) = text.split_once(':')?;
    let (h, m): (u32, u32) = (h.parse().ok()?, m.parse().ok()?);
    (h < 24 && m < 60 && text.len() <= 5).then_some((h, m))
}

fn local_tm(t: u64) -> Option<libc::tm> {
    let t = t as libc::time_t;
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    let ok = unsafe { !libc::localtime_r(&t, &mut tm).is_null() };
    ok.then_some(tm)
}

/// `HH:MM` of a time, in local time.
pub fn clock(t: u64) -> String {
    local_tm(t)
        .map(|tm| format!("{:02}:{:02}", tm.tm_hour, tm.tm_min))
        .unwrap_or_default()
}

/// The next local `h:m` after `now` (today, or tomorrow when it has passed).
pub fn next_local(now: u64, h: u32, m: u32) -> u64 {
    let Some(mut tm) = local_tm(now) else {
        return now + 60;
    };
    for _ in 0..2 {
        tm.tm_hour = h as i32;
        tm.tm_min = m as i32;
        tm.tm_sec = 0;
        tm.tm_isdst = -1;
        let t = unsafe { libc::mktime(&mut tm) };
        if t > now as libc::time_t {
            return t as u64;
        }
        tm.tm_mday += 1;
    }
    now + 24 * 3600
}

/// What the filter knows about one notification.
#[derive(Clone, Debug, Default)]
pub struct Incoming<'a> {
    pub app: &'a str,
    pub summary: &'a str,
    pub body: &'a str,
    pub urgency: u8,
    pub category: &'a str,
    /// The `x-nirux-call` hint: the sender says this is a call.
    pub call_hint: bool,
}

/// The configured parts of the decision.
#[derive(Clone, Copy, Debug)]
pub struct Policy<'a> {
    pub critical_ignore_dnd: bool,
    pub allow: &'a [String],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Decision {
    /// Pop up (and play the notification sound unless it is suppressed).
    Show,
    /// Keep in the history only.
    Silent,
}

/// Apps whose notifications pop up during `meeting` by default: reminders
/// and the calendar. Calls are recognised by their category or text.
pub fn default_allow() -> Vec<String> {
    ["Calendar", "nirureminder", "NIRU Reminder", "Reminders"]
        .iter()
        .map(|s| s.to_string())
        .collect()
}

/// A call: the freedesktop `call.*` categories (not a call that ended), the
/// `x-nirux-call` hint, or a message that says a call is coming in (Teams,
/// Zoom and similar send calls as ordinary messages).
pub fn is_call(n: &Incoming) -> bool {
    if n.call_hint {
        return true;
    }
    let category = n.category.to_ascii_lowercase();
    if category == "call" || category == "call.incoming" {
        return true;
    }
    let text = format!("{}\n{}", n.summary, n.body).to_lowercase();
    [
        "incoming call",
        "is calling",
        "calling you",
        "incoming video call",
    ]
    .iter()
    .any(|w| text.contains(w))
}

/// A reminder or calendar alarm, by category.
pub fn is_reminder(n: &Incoming) -> bool {
    let category = n.category.to_ascii_lowercase();
    category == "x-nirux.calendar" || category == "x-nirux.reminder" || category == "reminder"
}

fn allowed_app(app: &str, allow: &[String]) -> bool {
    let app = app.trim();
    !app.is_empty() && allow.iter().any(|a| a.trim().eq_ignore_ascii_case(app))
}

/// Whether a notification pops up at `level`.
pub fn decide(level: Level, n: &Incoming, policy: Policy, presenting: bool) -> Decision {
    let critical = n.urgency >= 2;
    let show = match level {
        Level::Off => return Decision::Show,
        _ if presenting => false,
        Level::On => critical && policy.critical_ignore_dnd,
        Level::Meeting => {
            critical || is_call(n) || is_reminder(n) || allowed_app(n.app, policy.allow)
        }
        Level::Hold => critical,
    };
    if show {
        Decision::Show
    } else {
        Decision::Silent
    }
}

/// Whether a feedback or event sound plays at `level`. Every level holds the
/// notification and reminder sounds; `hold` also holds device, network,
/// power and system notices, but keeps the sounds of what the user does
/// (volume keys, screenshots, a timer they set) and battery warnings.
pub fn sound_held(level: Level, event: &str) -> bool {
    match level {
        Level::Off => false,
        Level::On | Level::Meeting => crate::sounds::held_by_dnd(event),
        Level::Hold => {
            crate::sounds::held_by_dnd(event)
                || matches!(
                    event,
                    "update"
                        | "meet-ready"
                        | "meet-problem"
                        | "power-plug"
                        | "power-unplug"
                        | "battery-full"
                        | "device-connect"
                        | "device-disconnect"
                        | "network-down"
                        | "network-up"
                )
        }
    }
}

/// The card shown when `hold` ends with notifications held.
pub fn summary_text(held: u32) -> (String, String) {
    let title = if held == 1 {
        "1 notification while you focused".to_string()
    } else {
        format!("{held} notifications while you focused")
    };
    (title, "Click to open the notification centre.".into())
}

/// What the notification centre shows for a status line.
pub fn centre_label(status: Option<&str>) -> String {
    let Some(status) = status.map(str::trim) else {
        return "Do not disturb: ?".into();
    };
    let rest = status.strip_prefix("dnd ").unwrap_or(status);
    let (word, until) = match rest.split_once(" until ") {
        Some((w, t)) => (w, Some(t)),
        None => (rest, None),
    };
    let text = match word {
        "off" => "Do not disturb: off",
        "on" => "Do not disturb: on",
        "meeting" => "Do not disturb: meeting",
        "hold" => "Do not disturb: holding all",
        _ => "Do not disturb: ?",
    };
    match until {
        Some(t) => format!("{text} until {t}"),
        None => text.to_string(),
    }
}

/// Whether a status line means some DND level is on.
pub fn status_is_on(status: &str) -> bool {
    let s = status.trim();
    s.starts_with("dnd ") && s != "dnd off"
}

// ── persistence ───────────────────────────────────────────────────────────

pub fn state_path() -> PathBuf {
    let base = std::env::var_os("XDG_STATE_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .unwrap_or_else(|| {
            PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(".local/state")
        });
    base.join("nirunotify/dnd")
}

fn boot_id() -> String {
    std::fs::read_to_string("/proc/sys/kernel/random/boot_id")
        .map(|s| s.trim().to_string())
        .unwrap_or_default()
}

pub fn encode(state: &State, boot: &str) -> String {
    let mut out = format!(
        "level={}\nheld={}\nboot={boot}\n",
        state.level.word(),
        state.held
    );
    if let Some(t) = state.until {
        out.push_str(&format!("until={t}\n"));
    }
    out
}

/// The state a file describes at `now` in boot `boot`. A timed level that
/// has run out comes back as `off` with its held count, so the caller can
/// still show the summary; an untimed level from another boot is dropped.
pub fn decode(text: &str, now: u64, boot: &str) -> State {
    let mut state = State::default();
    let mut file_boot = "";
    for line in text.lines() {
        match line.split_once('=') {
            Some(("level", v)) => state.level = Level::parse(v.trim()).unwrap_or_default(),
            Some(("held", v)) => state.held = v.trim().parse().unwrap_or(0),
            Some(("until", v)) => state.until = v.trim().parse().ok(),
            Some(("boot", v)) => file_boot = v.trim(),
            _ => {}
        }
    }
    let ended = match state.until {
        Some(t) => t <= now,
        None => file_boot.is_empty() || file_boot != boot,
    };
    if state.level == Level::Off || ended {
        let held = if state.level == Level::Hold {
            state.held
        } else {
            0
        };
        return State {
            held,
            ..State::default()
        };
    }
    state
}

/// Read the saved state (see `decode`).
pub fn load(now: u64) -> State {
    load_from(&state_path(), now)
}

fn load_from(path: &std::path::Path, now: u64) -> State {
    std::fs::read_to_string(path)
        .map(|text| decode(&text, now, &boot_id()))
        .unwrap_or_default()
}

/// Write the state; `off` removes the file.
pub fn save(state: &State) {
    save_to(&state_path(), state);
}

fn save_to(path: &std::path::Path, state: &State) {
    if state.level == Level::Off {
        let _ = std::fs::remove_file(path);
        return;
    }
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let tmp = path.with_extension("tmp");
    if std::fs::write(&tmp, encode(state, &boot_id())).is_ok() {
        let _ = std::fs::rename(&tmp, path);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn note<'a>(app: &'a str, summary: &'a str, urgency: u8) -> Incoming<'a> {
        Incoming {
            app,
            summary,
            urgency,
            ..Default::default()
        }
    }

    fn policy(allow: &[String]) -> Policy<'_> {
        Policy {
            critical_ignore_dnd: false,
            allow,
        }
    }

    #[test]
    fn off_shows_everything_even_while_presenting() {
        let allow = default_allow();
        let n = note("Firefox", "hi", 1);
        assert_eq!(decide(Level::Off, &n, policy(&allow), true), Decision::Show);
    }

    #[test]
    fn on_hides_all_but_critical_when_configured() {
        let allow = default_allow();
        let mut p = policy(&allow);
        assert_eq!(
            decide(Level::On, &note("x", "y", 2), p, false),
            Decision::Silent
        );
        p.critical_ignore_dnd = true;
        assert_eq!(
            decide(Level::On, &note("x", "y", 2), p, false),
            Decision::Show
        );
        assert_eq!(
            decide(Level::On, &note("Calendar", "y", 1), p, false),
            Decision::Silent
        );
    }

    #[test]
    fn meeting_allows_calls_reminders_and_listed_apps_only() {
        let allow = default_allow();
        let p = policy(&allow);
        let chat = note("teams-for-linux", "Anna: lunch?", 1);
        assert_eq!(decide(Level::Meeting, &chat, p, false), Decision::Silent);
        let call = note("teams-for-linux", "Incoming call from Anna", 1);
        assert_eq!(decide(Level::Meeting, &call, p, false), Decision::Show);
        let categorised = Incoming {
            category: "call.incoming",
            ..note("phone", "Anna", 1)
        };
        assert_eq!(
            decide(Level::Meeting, &categorised, p, false),
            Decision::Show
        );
        let ended = Incoming {
            category: "call.ended",
            ..note("phone", "Anna", 1)
        };
        assert_eq!(decide(Level::Meeting, &ended, p, false), Decision::Silent);
        let hinted = Incoming {
            call_hint: true,
            ..note("x", "y", 0)
        };
        assert_eq!(decide(Level::Meeting, &hinted, p, false), Decision::Show);
        let reminder = Incoming {
            category: "x-nirux.calendar",
            ..note("Anything", "Standup in 5 min", 1)
        };
        assert_eq!(decide(Level::Meeting, &reminder, p, false), Decision::Show);
        assert_eq!(
            decide(Level::Meeting, &note("calendar", "Standup", 1), p, false),
            Decision::Show,
            "app names match without case"
        );
        assert_eq!(
            decide(Level::Meeting, &note("Mail", "Server down", 2), p, false),
            Decision::Show
        );
    }

    #[test]
    fn meeting_uses_the_configured_list() {
        let allow = vec!["Slack".to_string()];
        let p = policy(&allow);
        assert_eq!(
            decide(Level::Meeting, &note("Slack", "ping", 1), p, false),
            Decision::Show
        );
        assert_eq!(
            decide(Level::Meeting, &note("Calendar", "Standup", 1), p, false),
            Decision::Silent
        );
        assert_eq!(
            decide(
                Level::Meeting,
                &note("", "x", 1),
                policy(&[String::new()]),
                false
            ),
            Decision::Silent
        );
    }

    #[test]
    fn hold_lets_only_critical_through() {
        let allow = default_allow();
        let p = policy(&allow);
        assert_eq!(
            decide(Level::Hold, &note("Calendar", "Standup", 1), p, false),
            Decision::Silent
        );
        assert_eq!(
            decide(Level::Hold, &note("x", "Incoming call", 1), p, false),
            Decision::Silent
        );
        assert_eq!(
            decide(Level::Hold, &note("x", "y", 2), p, false),
            Decision::Show
        );
    }

    #[test]
    fn sharing_the_screen_hides_every_popup() {
        let allow = default_allow();
        let mut p = policy(&allow);
        p.critical_ignore_dnd = true;
        for level in [Level::On, Level::Meeting, Level::Hold] {
            for n in [
                note("x", "y", 2),
                note("Calendar", "Standup", 1),
                note("x", "Incoming call", 1),
            ] {
                assert_eq!(decide(level, &n, p, true), Decision::Silent, "{level:?}");
            }
        }
    }

    #[test]
    fn sounds_held_per_level() {
        assert!(!sound_held(Level::Off, "notification"));
        assert!(sound_held(Level::On, "notification"));
        assert!(!sound_held(Level::On, "device-connect"));
        assert!(sound_held(Level::Meeting, "reminder"));
        assert!(sound_held(Level::Hold, "device-connect"));
        assert!(sound_held(Level::Hold, "network-up"));
        assert!(!sound_held(Level::Hold, "volume-up"));
        assert!(!sound_held(Level::Hold, "timer-done"));
        assert!(!sound_held(Level::Hold, "battery-critical"));
    }

    #[test]
    fn commands_parse_with_and_without_timers() {
        let now = 1_000_000;
        assert_eq!(parse_command(&[], now), Ok(Command::Status));
        assert_eq!(parse_command(&["status"], now), Ok(Command::Status));
        assert_eq!(
            parse_command(&["on"], now),
            Ok(Command::Set(Level::On, None))
        );
        assert_eq!(
            parse_command(&["off"], now),
            Ok(Command::Set(Level::Off, None))
        );
        assert_eq!(
            parse_command(&["meeting"], now),
            Ok(Command::Set(Level::Meeting, None))
        );
        assert_eq!(
            parse_command(&["hold", "--minutes", "25"], now),
            Ok(Command::Set(Level::Hold, Some(now + 25 * 60)))
        );
        assert_eq!(
            parse_command(&["on", "minutes", "90"], now),
            Ok(Command::Set(Level::On, Some(now + 90 * 60)))
        );
        assert_eq!(
            parse_command(&["toggle", "--minutes", "5"], now),
            Ok(Command::Toggle(Some(now + 300)))
        );
        assert!(parse_command(&["on", "--minutes", "0"], now).is_err());
        assert!(parse_command(&["on", "--minutes"], now).is_err());
        assert!(parse_command(&["on", "--until", "25:00"], now).is_err());
        assert!(parse_command(&["off", "--minutes", "5"], now).is_err());
        assert!(parse_command(&["sideways"], now).is_err());
        assert!(parse_command(&["on", "--colour", "red"], now).is_err());
    }

    #[test]
    fn until_is_the_next_such_local_time() {
        let now = history_now();
        for (h, m) in [(0, 0), (6, 30), (12, 0), (23, 59)] {
            let t = next_local(now, h, m);
            assert!(t > now, "{h}:{m}");
            assert!(t - now <= 25 * 3600, "{h}:{m}");
            assert_eq!(clock(t), format!("{h:02}:{m:02}"));
        }
        let Ok(Command::Set(Level::On, Some(t))) = parse_command(&["on", "--until", "7:05"], now)
        else {
            panic!("until did not parse");
        };
        assert_eq!(clock(t), "07:05");
    }

    fn history_now() -> u64 {
        crate::history::now_secs()
    }

    #[test]
    fn status_words_follow_the_contract() {
        let mut s = State::default();
        assert_eq!(s.status(), "dnd off");
        s.set(Level::Meeting, None);
        assert_eq!(s.status(), "dnd meeting");
        let t = next_local(history_now(), 14, 30);
        s.set(Level::Hold, Some(t));
        assert_eq!(s.status(), "dnd hold until 14:30");
        s.set(Level::Off, Some(t));
        assert_eq!(s.status(), "dnd off");
        assert_eq!(s.until, None);
    }

    #[test]
    fn leaving_hold_for_off_reports_what_was_held_once() {
        let mut s = State::default();
        s.set(Level::Hold, None);
        s.held = 3;
        assert_eq!(
            s.set(Level::Hold, Some(10)),
            None,
            "a new timer keeps the count"
        );
        assert_eq!(s.held, 3);
        assert_eq!(s.set(Level::Off, None), Some(3));
        assert_eq!(s.held, 0);
        assert_eq!(s.set(Level::Off, None), None);
        s.set(Level::Hold, None);
        s.held = 2;
        assert_eq!(s.set(Level::On, None), None, "only off shows the card");
        assert_eq!(s.held, 0);
        s.set(Level::Hold, None);
        assert_eq!(s.set(Level::Off, None), None, "nothing held, no card");
    }

    #[test]
    fn timers_expire_by_wall_clock() {
        let mut s = State::default();
        s.set(Level::On, Some(100));
        assert!(!s.expired(99));
        assert!(s.expired(100));
        s.set(Level::On, None);
        assert!(!s.expired(u64::MAX));
    }

    #[test]
    fn the_state_file_round_trips_and_expires() {
        let mut s = State::default();
        s.set(Level::Hold, Some(500));
        s.held = 4;
        let text = encode(&s, "boot-a");
        assert_eq!(decode(&text, 100, "boot-a"), s);
        assert_eq!(decode(&text, 100, "boot-b"), s, "timed survives a reboot");
        let ended = decode(&text, 500, "boot-a");
        assert_eq!(ended.level, Level::Off);
        assert_eq!(ended.held, 4, "the summary is still owed");
        let mut plain = State::default();
        plain.set(Level::Meeting, None);
        let text = encode(&plain, "boot-a");
        assert_eq!(decode(&text, 100, "boot-a"), plain, "same boot keeps it");
        assert_eq!(decode(&text, 100, "boot-b"), State::default());
        assert_eq!(decode("level=sideways\n", 1, "b"), State::default());
        assert_eq!(decode("", 1, "b"), State::default());
    }

    #[test]
    fn save_and_load_use_the_state_dir() {
        let dir = std::env::temp_dir().join(format!("nirunotify-dnd-{}", std::process::id()));
        let path = dir.join("nirunotify/dnd");
        let mut s = State::default();
        s.set(Level::On, Some(history_now() + 600));
        save_to(&path, &s);
        assert_eq!(load_from(&path, history_now()), s);
        s.set(Level::Off, None);
        save_to(&path, &s);
        assert!(!path.exists());
        assert_eq!(load_from(&path, history_now()), State::default());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn centre_labels() {
        assert_eq!(centre_label(Some("dnd off")), "Do not disturb: off");
        assert_eq!(
            centre_label(Some("dnd meeting until 15:00")),
            "Do not disturb: meeting until 15:00"
        );
        assert_eq!(
            centre_label(Some("dnd hold")),
            "Do not disturb: holding all"
        );
        assert_eq!(centre_label(None), "Do not disturb: ?");
        assert!(status_is_on("dnd hold until 10:00"));
        assert!(!status_is_on("dnd off"));
        assert!(!status_is_on("nonsense"));
    }

    #[test]
    fn summary_reads_naturally() {
        assert_eq!(summary_text(1).0, "1 notification while you focused");
        assert_eq!(summary_text(7).0, "7 notifications while you focused");
    }
}
