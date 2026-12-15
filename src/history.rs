//! The notification history as the control socket hands it out
//! (`history2`), and what the notification centre reads back. One line per
//! notification, oldest first, tab separated; tabs, new lines and
//! backslashes inside a field are escaped, so a body keeps its lines.
//!
//! Fields: id, time (Unix seconds), urgency (0 to 2), live (1 while the
//! sender can still get an action), app, summary, body, actions
//! (`key=label` pairs separated by the unit separator, U+001F), opens
//! (1 when NIRUNOTIFY can open what it is about itself, `x-nirux-open`).

/// The hint a NIRUX program sets to say what opens the thing a notice is
/// about: a command line, run by NIRUNOTIFY itself when the notice's
/// action is used, also after the sender has gone.
pub const OPEN_HINT: &str = "x-nirux-open";
/// The label of that action (default "Settings…").
pub const OPEN_LABEL_HINT: &str = "x-nirux-open-label";
/// The action key the open hint becomes.
pub const OPEN_KEY: &str = "x-nirux-open";
/// More commands NIRUNOTIFY runs itself (NIRUNOTIFY 0.16): hints
/// `x-nirux-open-2` and `x-nirux-open-3`, with `...-label`; the action keys
/// are the hint names. NIRUX tips use them for "Next tip" and "Turn off tips".
pub const MORE_OPEN_HINTS: [&str; 2] = ["x-nirux-open-2", "x-nirux-open-3"];

/// Whether an action key is one of NIRUNOTIFY's own (a sender may not use
/// them for its actions).
pub fn own_key(key: &str) -> bool {
    key == OPEN_KEY || MORE_OPEN_HINTS.contains(&key)
}

/// The programs an `x-nirux-open` command line may start: only NIRUX's own
/// settings, launcher and manual, and `niructl tip next|off` (the tips'
/// "Next tip" and "Turn off tips"). Anything else is ignored, so a
/// notification cannot make NIRUNOTIFY run an arbitrary program.
pub fn open_argv(line: &str) -> Option<Vec<String>> {
    let argv: Vec<String> = line.split_whitespace().map(str::to_string).collect();
    let first = argv.first()?.as_str();
    let ok = match first {
        "nirusettings" | "nirulauncher" => true,
        "nirux" => argv.get(1).map(String::as_str) == Some("manual"),
        "niructl" => {
            argv.len() == 3 && argv[1] == "tip" && matches!(argv[2].as_str(), "next" | "off")
        }
        _ => false,
    };
    let safe = argv.iter().all(|a| {
        a.len() <= 128
            && a.chars()
                .all(|c| c.is_ascii_alphanumeric() || "-_.:=/+@#".contains(c))
    });
    (ok && safe && argv.len() <= 6).then_some(argv)
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Entry {
    pub id: u32,
    pub time: u64,
    pub urgency: u8,
    pub live: bool,
    pub app: String,
    pub summary: String,
    pub body: String,
    pub actions: Vec<(String, String)>,
    pub opens: bool,
}

fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '\t' => out.push_str("\\t"),
            '\n' => out.push_str("\\n"),
            '\r' => {}
            '\u{1f}' => out.push(' '),
            c => out.push(c),
        }
    }
    out
}

fn unescape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(ch) = chars.next() {
        if ch != '\\' {
            out.push(ch);
            continue;
        }
        match chars.next() {
            Some('t') => out.push('\t'),
            Some('n') => out.push('\n'),
            Some(c) => out.push(c),
            None => {}
        }
    }
    out
}

impl Entry {
    pub fn encode(&self) -> String {
        let actions: Vec<String> = self
            .actions
            .iter()
            .map(|(k, l)| format!("{}={}", escape(k).replace('=', " "), escape(l)))
            .collect();
        format!(
            "{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\n",
            self.id,
            self.time,
            self.urgency,
            u8::from(self.live),
            escape(&self.app),
            escape(&self.summary),
            escape(&self.body),
            actions.join("\u{1f}"),
            u8::from(self.opens)
        )
    }

    pub fn decode(line: &str) -> Option<Entry> {
        let f: Vec<&str> = line.trim_end_matches('\n').split('\t').collect();
        if f.len() < 9 {
            return None;
        }
        let actions = f[7]
            .split('\u{1f}')
            .filter(|a| !a.is_empty())
            .filter_map(|a| a.split_once('='))
            .map(|(k, l)| (unescape(k), unescape(l)))
            .collect();
        Some(Entry {
            id: f[0].parse().ok()?,
            time: f[1].parse().ok()?,
            urgency: f[2].parse::<u8>().ok()?.min(2),
            live: f[3] == "1",
            app: unescape(f[4]),
            summary: unescape(f[5]),
            body: unescape(f[6]),
            actions,
            opens: f[8] == "1",
        })
    }

    /// The action "Open" uses: NIRUX's own open command first, then the
    /// sender's default action, then its only action. None when there is
    /// nothing to do but read it.
    pub fn open_key(&self) -> Option<&str> {
        if self.opens {
            return Some(OPEN_KEY);
        }
        if !self.live {
            return None;
        }
        if self.actions.iter().any(|(k, _)| k == "default") {
            return Some("default");
        }
        match self.actions.as_slice() {
            [(k, _)] => Some(k.as_str()),
            _ => None,
        }
    }
}

pub fn decode_all(text: &str) -> Vec<Entry> {
    text.lines().filter_map(Entry::decode).collect()
}

/// "14:05" today, "yesterday 14:05", else "3 Dec 14:05", in local time.
pub fn when(time: u64, now: u64) -> String {
    let local = |t: u64| -> Option<(i32, i32, i32, i32, i32)> {
        let t = t as libc::time_t;
        let mut tm: libc::tm = unsafe { std::mem::zeroed() };
        let ok = unsafe { !libc::localtime_r(&t, &mut tm).is_null() };
        ok.then_some((
            tm.tm_year,
            tm.tm_yday,
            tm.tm_mon,
            tm.tm_mday,
            tm.tm_hour * 60 + tm.tm_min,
        ))
    };
    let (Some(t), Some(n)) = (local(time), local(now)) else {
        return String::new();
    };
    let clock = format!("{:02}:{:02}", t.4 / 60, t.4 % 60);
    if (t.0, t.1) == (n.0, n.1) {
        clock
    } else if (t.0 == n.0 && t.1 + 1 == n.1)
        || (t.0 + 1 == n.0 && n.1 == 0 && t.2 == 11 && t.3 == 31)
    {
        format!("yesterday {clock}")
    } else {
        const MONTHS: [&str; 12] = [
            "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
        ];
        format!("{} {} {clock}", t.3, MONTHS[t.2.clamp(0, 11) as usize])
    }
}

pub fn now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn entries_survive_the_wire_with_tabs_and_lines() {
        let e = Entry {
            id: 7,
            time: 1_700_000_000,
            urgency: 2,
            live: true,
            app: "Mail\tapp".into(),
            summary: "Anna \\ Bo".into(),
            body: "Lunch\non Friday?".into(),
            actions: vec![
                ("default".into(), "Open".into()),
                ("x".into(), "A=B".into()),
            ],
            opens: false,
        };
        let line = e.encode();
        assert_eq!(line.matches('\t').count(), 8);
        assert_eq!(line.matches('\n').count(), 1);
        assert_eq!(Entry::decode(&line), Some(e.clone()));
        assert_eq!(decode_all(&(line.clone() + "garbage\n" + &line)).len(), 2);
    }

    #[test]
    fn open_uses_nirux_then_default_then_a_single_action() {
        let mut e = Entry {
            live: true,
            ..Entry::default()
        };
        assert_eq!(e.open_key(), None);
        e.actions = vec![("reply".into(), "Reply".into())];
        assert_eq!(e.open_key(), Some("reply"));
        e.actions.push(("default".into(), "".into()));
        assert_eq!(e.open_key(), Some("default"));
        e.live = false;
        assert_eq!(e.open_key(), None, "a gone sender gets no action");
        e.opens = true;
        assert_eq!(e.open_key(), Some(OPEN_KEY));
    }

    #[test]
    fn only_nirux_programs_may_be_opened() {
        assert_eq!(
            open_argv("nirusettings --show niruwm:battery.frugal"),
            Some(vec![
                "nirusettings".into(),
                "--show".into(),
                "niruwm:battery.frugal".into()
            ])
        );
        assert!(open_argv("nirux manual updates").is_some());
        assert!(open_argv("nirux manual 02-windows-and-layouts.md#marks").is_some());
        assert!(open_argv("niructl tip next").is_some());
        assert!(open_argv("niructl tip off").is_some());
        assert!(open_argv("niructl tip on").is_none());
        assert!(open_argv("niructl quit").is_none());
        assert!(open_argv("niructl tip next now").is_none());
        assert!(own_key("x-nirux-open-3") && !own_key("x-nirux-open-4"));
        assert!(open_argv("nirux update").is_none());
        assert!(open_argv("sh -c reboot").is_none());
        assert!(open_argv("nirusettings $(reboot)").is_none());
        assert!(open_argv("nirusettings ;reboot").is_none());
        assert!(open_argv("").is_none());
    }

    #[test]
    fn times_read_as_today_yesterday_or_a_date() {
        let now = now_secs();
        let today = when(now, now);
        assert_eq!(today.len(), 5, "{today}");
        assert!(when(now - 86_400, now).starts_with("yesterday "));
        assert!(when(now - 10 * 86_400, now).contains(':'));
    }
}
