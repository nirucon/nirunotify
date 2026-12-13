//! The notification centre (`nirunotify --center`): one window with what
//! NIRUNOTIFY showed this session, newest first and grouped by app, with
//! do not disturb, Clear all, and per notification Open and Dismiss.
//!
//! It is a process of its own that exists only while it is open, so the
//! closed centre costs nothing. While open it holds a `watch` connection to
//! the daemon's control socket and sleeps on it: the daemon writes a line
//! when the history or do not disturb changes, and only then is the history
//! read again (no polling). A second `nirunotify --center` closes it.
use crate::history::{self, Entry};
use nirukit::canvas::Rect;
use nirukit::shell::{self, App, Frame, KeyEv, Mouse, Redraw};
use nirukit::text::{Size, Text};
use nirukit::theme::{Palette, Theme};
use nirukit::x::{Kind, Pointer, X};
use std::io::{Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::net::UnixStream;
use std::time::Instant;

/// The selection that marks the open centre (and that a second start uses
/// to close it).
const CLAIM: &str = "_NIRUNOTIFY_CENTER";

/// One line of the list: an app's heading, or a notification (by its index
/// in `entries`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Row {
    App(usize),
    Note(usize),
}

/// The rows for `entries` (oldest first, as the daemon keeps them): apps in
/// the order of their newest notification, each app's notifications newest
/// first under its heading.
pub fn rows(entries: &[Entry]) -> Vec<Row> {
    let mut apps: Vec<&str> = Vec::new();
    for e in entries.iter().rev() {
        if !apps.contains(&e.app.as_str()) {
            apps.push(&e.app);
        }
    }
    let mut out = Vec::new();
    for app in apps {
        let mut first = true;
        for (i, e) in entries.iter().enumerate().rev() {
            if e.app != app {
                continue;
            }
            if first {
                out.push(Row::App(i));
                first = false;
            }
            out.push(Row::Note(i));
        }
    }
    out
}

/// A clickable part of the window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Hit {
    Note(usize),
    Open(usize),
    Dismiss(usize),
    Clear,
    Dnd,
}

struct Center {
    entries: Vec<Entry>,
    rows: Vec<Row>,
    /// The selected notification, by index in `entries`.
    sel: Option<usize>,
    scroll: i32,
    /// The daemon's DND status line (`dnd off`, `dnd hold until 10:00`).
    dnd: Option<String>,
    /// The daemon's answer was missing (not running).
    offline: bool,
    watch: Option<UnixStream>,
    note: String,
    w: i32,
    h: i32,
    body: Size,
    small: Size,
    pal: Palette,
    hits: Vec<(Rect, Hit)>,
    /// The list's room, from the last paint (for paging and scrolling).
    list: Rect,
    row_tops: Vec<(i32, i32, usize)>,
    hover: Option<Hit>,
    quit: bool,
}

fn ask(cmd: &str) -> Option<String> {
    crate::control(cmd).ok()
}

impl Center {
    fn new() -> Self {
        let mut c = Center {
            entries: Vec::new(),
            rows: Vec::new(),
            sel: None,
            scroll: 0,
            dnd: None,
            offline: false,
            watch: None,
            note: String::new(),
            w: 0,
            h: 0,
            body: Size {
                px: 14.0,
                ascent: 11,
                height: 15,
            },
            small: Size {
                px: 12.0,
                ascent: 10,
                height: 13,
            },
            pal: nirukit::theme::load(None).palette,
            hits: Vec::new(),
            list: Rect::new(0, 0, 0, 0),
            row_tops: Vec::new(),
            hover: None,
            quit: false,
        };
        c.connect_watch();
        c.reload();
        c
    }

    fn connect_watch(&mut self) {
        let Ok(mut s) = UnixStream::connect(crate::socket_path()) else {
            return;
        };
        if s.write_all(b"watch\n").is_err() {
            return;
        }
        let mut ok = [0u8; 3];
        if s.read_exact(&mut ok).is_err() || &ok != b"ok\n" {
            return;
        }
        let _ = s.set_nonblocking(true);
        self.watch = Some(s);
    }

    /// Read the history and do not disturb again, keeping the selection on
    /// the same notification when it is still there.
    fn reload(&mut self) {
        let keep = self.sel.and_then(|i| self.entries.get(i)).map(|e| e.id);
        match ask("history2") {
            Some(text) => {
                self.offline = false;
                self.entries = history::decode_all(&text);
            }
            None => {
                self.offline = true;
                self.entries.clear();
            }
        }
        self.dnd = ask("dnd status").map(|s| s.trim().to_string());
        self.rows = rows(&self.entries);
        let first = self.rows.iter().find_map(|r| match r {
            Row::Note(i) => Some(*i),
            _ => None,
        });
        self.sel = keep
            .and_then(|id| self.entries.iter().position(|e| e.id == id))
            .or(first);
    }

    fn notes(&self) -> Vec<usize> {
        self.rows
            .iter()
            .filter_map(|r| match r {
                Row::Note(i) => Some(*i),
                _ => None,
            })
            .collect()
    }

    fn step(&mut self, by: i32) {
        let notes = self.notes();
        if notes.is_empty() {
            return;
        }
        let at = self
            .sel
            .and_then(|s| notes.iter().position(|&n| n == s))
            .unwrap_or(0) as i32;
        let to = (at + by).clamp(0, notes.len() as i32 - 1) as usize;
        self.sel = Some(notes[to]);
        self.keep_visible();
    }

    fn keep_visible(&mut self) {
        let Some(sel) = self.sel else { return };
        if let Some(&(top, h, _)) = self.row_tops.iter().find(|r| r.2 == sel) {
            if top < self.scroll {
                self.scroll = top;
            } else if top + h > self.scroll + self.list.h {
                self.scroll = top + h - self.list.h;
            }
        }
    }

    fn open(&mut self, i: usize) {
        let Some(e) = self.entries.get(i) else { return };
        if e.open_key().is_none() {
            self.note = "Nothing to open: the app that sent it is gone or offers nothing.".into();
            return;
        }
        match ask(&format!("open {}", e.id)) {
            Some(r) if r.starts_with("opened") => self.quit = true,
            Some(r) => self.note = r.trim().to_string(),
            None => self.note = "NIRUNOTIFY is not running.".into(),
        }
    }

    fn dismiss(&mut self, i: usize) {
        if let Some(e) = self.entries.get(i) {
            let _ = ask(&format!("forget {}", e.id));
            // The watch line follows; read now so the row goes at once.
            self.reload();
        }
    }

    fn clear(&mut self) {
        let _ = ask("clear");
        self.reload();
    }

    fn toggle_dnd(&mut self) {
        let _ = ask("dnd toggle");
        self.reload();
    }

    fn hit_at(&self, x: i32, y: i32) -> Option<Hit> {
        // Buttons are pushed after the rows they sit on: the last match wins.
        self.hits
            .iter()
            .rev()
            .find(|(r, _)| r.contains(x, y))
            .map(|(_, h)| *h)
    }

    fn activate(&mut self, hit: Hit) {
        self.note.clear();
        match hit {
            Hit::Note(i) => {
                if self.sel == Some(i) {
                    self.open(i);
                } else {
                    self.sel = Some(i);
                }
            }
            Hit::Open(i) => self.open(i),
            Hit::Dismiss(i) => self.dismiss(i),
            Hit::Clear => self.clear(),
            Hit::Dnd => self.toggle_dnd(),
        }
    }

    fn px(v: i32) -> i32 {
        nirukit::look::px(v)
    }

    /// A small text button; returns its rectangle.
    fn button(
        f: &mut Frame,
        pal: &Palette,
        x: i32,
        y: i32,
        label: &str,
        size: Size,
        on: bool,
    ) -> Rect {
        let pad = Self::px(8);
        let w = f.text.width(label, size) + pad * 2;
        let h = size.height + Self::px(6);
        let r = Rect::new(x, y, w, h);
        f.cv.round_fill(r, Self::px(4), if on { pal.accent } else { pal.panel });
        f.cv.round_frame(r, Self::px(4), pal.border, 1);
        // On the accent, whichever of the text and background colours
        // stands out more (a dark accent in a light theme takes light text).
        let fg = if on {
            let lum = nirukit::theme::luminance;
            let a = lum(pal.accent);
            if (lum(pal.background) - a).abs() > (lum(pal.foreground) - a).abs() {
                pal.background
            } else {
                pal.foreground
            }
        } else {
            pal.foreground
        };
        f.text.draw(f.cv, x + pad, y + Self::px(3), label, size, fg);
        r
    }
}

impl App for Center {
    fn paint(&mut self, f: &mut Frame) {
        let pal = f.theme.palette.clone();
        self.pal = pal.clone();
        self.hits.clear();
        self.row_tops.clear();
        let (w, h) = (self.w, self.h);
        let pad = Self::px(14);
        f.cv.fill(Rect::new(0, 0, w, h), pal.background);
        // Header: the title, how many, do not disturb and Clear all.
        let mut y = pad;
        let title = match self.entries.len() {
            0 => "NOTIFICATIONS".to_string(),
            n => format!("NOTIFICATIONS · {n}"),
        };
        let mut tx = pad;
        let bell = nirukit::icons::NOTIFICATION_CENTRE;
        if f.text.has(bell) {
            let s = bell.to_string();
            f.text.draw(f.cv, tx, y, &s, self.body, pal.accent);
            tx += f.text.width(&s, self.body) + Self::px(6);
        }
        f.text.draw(f.cv, tx, y, &title, self.body, pal.foreground);
        let bh = self.small.height + Self::px(6);
        // The level (off, on, meeting, holding all) and its end, if timed.
        let dnd_on = self.dnd.as_deref().is_some_and(crate::dnd::status_is_on);
        let dnd_text = crate::dnd::centre_label(self.dnd.as_deref());
        let dnd_text = dnd_text.as_str();
        // The Do not disturb icon (Solid while it is on), when the font has it.
        let dnd_icon = if dnd_on {
            nirukit::icons::solid(nirukit::icons::DND)
        } else {
            nirukit::icons::DND
        };
        let dnd_label = if f.text.has(dnd_icon) {
            format!("{dnd_icon} {dnd_text}")
        } else {
            dnd_text.to_string()
        };
        let dnd_label = dnd_label.as_str();
        let clear_w = f.text.width("Clear all", self.small) + Self::px(16);
        let dnd_w = f.text.width(dnd_label, self.small) + Self::px(16);
        let bx = w - pad - clear_w;
        let r = Self::button(f, &pal, bx, y - Self::px(3), "Clear all", self.small, false);
        self.hits.push((r, Hit::Clear));
        let r = Self::button(
            f,
            &pal,
            bx - Self::px(8) - dnd_w,
            y - Self::px(3),
            dnd_label,
            self.small,
            dnd_on,
        );
        self.hits.push((r, Hit::Dnd));
        y += self.body.height.max(bh) + Self::px(10);
        f.cv.fill(Rect::new(pad, y - Self::px(4), w - pad * 2, 1), pal.border);
        // Footer: the keys, or what just happened.
        let foot_h = self.small.height + Self::px(12);
        let foot_y = h - foot_h;
        let list = Rect::new(0, y, w, (foot_y - y).max(0));
        self.list = list;
        if self.entries.is_empty() {
            let line = if self.offline {
                "NIRUNOTIFY is not running"
            } else {
                "No notifications"
            };
            let hint = if self.offline {
                "Start it with: nirunotify &"
            } else {
                "What NIRUNOTIFY shows while you are logged in is listed here."
            };
            nirukit::look::empty_state(f, list, line, Some(hint));
        } else {
            let inner = w - pad * 2;
            let line = self.body.height + Self::px(3);
            let sline = self.small.height + Self::px(3);
            let now = history::now_secs();
            // Lay out every row (top, height) in list coordinates.
            let mut top = 0;
            let mut laid = Vec::new();
            for row in self.rows.clone() {
                match row {
                    Row::App(_) => {
                        laid.push((row, top, sline + Self::px(6), Vec::new()));
                        top += sline + Self::px(6);
                    }
                    Row::Note(i) => {
                        let e = &self.entries[i];
                        let mut body: Vec<String> = Vec::new();
                        for para in e.body.lines() {
                            body.extend(f.text.wrap(para, self.small, inner - Self::px(16)));
                            if body.len() >= 3 {
                                break;
                            }
                        }
                        if body.len() > 3 {
                            body.truncate(3);
                            if let Some(last) = body.last_mut() {
                                last.push('…');
                            }
                        }
                        let selected = self.sel == Some(i);
                        let buttons = if selected { bh + Self::px(6) } else { 0 };
                        let rh = line + body.len() as i32 * sline + buttons + Self::px(10);
                        self.row_tops.push((top, rh, i));
                        laid.push((row, top, rh, body));
                        top += rh + Self::px(4);
                    }
                }
            }
            let total = top;
            self.scroll = self.scroll.clamp(0, (total - list.h).max(0));
            f.cv.set_clip(list);
            for (row, rtop, rh, body) in laid {
                let ry = list.y + rtop - self.scroll;
                if ry + rh < list.y || ry > list.y + list.h {
                    continue;
                }
                match row {
                    Row::App(i) => {
                        let app = if self.entries[i].app.is_empty() {
                            "Unknown app".to_string()
                        } else {
                            self.entries[i].app.to_uppercase()
                        };
                        f.text
                            .draw(f.cv, pad, ry + Self::px(6), &app, self.small, pal.muted);
                    }
                    Row::Note(i) => {
                        let e = self.entries[i].clone();
                        let r = Rect::new(pad - Self::px(6), ry, inner + Self::px(12), rh);
                        let selected = self.sel == Some(i);
                        let hovered = self.hover == Some(Hit::Note(i));
                        let bg = if selected || hovered {
                            pal.panel
                        } else {
                            pal.surface
                        };
                        f.cv.round_fill(r, Self::px(6), bg);
                        if selected {
                            nirukit::look::focus_ring(f.cv, r, &pal);
                        }
                        if e.urgency == 2 {
                            f.cv.fill(
                                Rect::new(r.x, r.y + Self::px(4), Self::px(3), r.h - Self::px(8)),
                                pal.error,
                            );
                        }
                        self.hits.push((r, Hit::Note(i)));
                        let when = history::when(e.time, now);
                        let ww = f.text.width(&when, self.small);
                        f.text.draw(
                            f.cv,
                            r.x + r.w - Self::px(8) - ww,
                            ry + Self::px(6),
                            &when,
                            self.small,
                            pal.muted,
                        );
                        // The urgency icon before the summary, in the urgency's
                        // colour (Solid for critical), when the font has it.
                        let mut sx = pad + Self::px(4);
                        let icon = crate::osd::urgency_icon(e.urgency);
                        if f.text.has(icon) {
                            let s = icon.to_string();
                            let colour = match e.urgency {
                                0 => pal.muted,
                                2 => pal.error,
                                _ => pal.accent,
                            };
                            f.text
                                .draw(f.cv, sx, ry + Self::px(5), &s, self.body, colour);
                            sx += f.text.width(&s, self.body) + Self::px(6);
                        }
                        let room = inner - ww - Self::px(16) - (sx - pad - Self::px(4));
                        let summary = f.text.ellipsize(&e.summary, self.body, room);
                        f.text.draw(
                            f.cv,
                            sx,
                            ry + Self::px(5),
                            &summary,
                            self.body,
                            pal.foreground,
                        );
                        let mut ly = ry + Self::px(5) + line;
                        for l in &body {
                            f.text
                                .draw(f.cv, pad + Self::px(4), ly, l, self.small, pal.muted);
                            ly += sline;
                        }
                        if selected {
                            let mut bx = pad + Self::px(4);
                            if e.open_key().is_some() {
                                let label = e
                                    .actions
                                    .iter()
                                    .find(|(k, _)| Some(k.as_str()) == e.open_key())
                                    .map(|(_, l)| l.as_str())
                                    .filter(|l| !l.is_empty())
                                    .unwrap_or("Open");
                                let label = format!("{label}  Enter");
                                let b = Self::button(
                                    f,
                                    &pal,
                                    bx,
                                    ly + Self::px(4),
                                    &label,
                                    self.small,
                                    false,
                                );
                                self.hits.push((b, Hit::Open(i)));
                                bx += b.w + Self::px(8);
                            }
                            let b = Self::button(
                                f,
                                &pal,
                                bx,
                                ly + Self::px(4),
                                "Dismiss  Delete",
                                self.small,
                                false,
                            );
                            self.hits.push((b, Hit::Dismiss(i)));
                        }
                    }
                }
            }
            f.cv.unclip();
            // Keep the hit rectangles of rows inside the list's room.
            let lr = list;
            self.hits
                .retain(|(r, h)| matches!(h, Hit::Clear | Hit::Dnd) || r.overlaps(&lr));
        }
        f.cv.fill(Rect::new(0, foot_y, w, foot_h), pal.surface);
        let foot = if self.note.is_empty() {
            "Enter open · Delete dismiss · Ctrl+L clear all · D do not disturb · Esc close"
        } else {
            self.note.as_str()
        };
        let foot = f.text.ellipsize(foot, self.small, w - pad * 2);
        f.text.draw(
            f.cv,
            pad,
            foot_y + Self::px(6),
            &foot,
            self.small,
            pal.muted,
        );
    }

    fn dirty(&mut self, _out: &mut Vec<Rect>) {}

    fn resize(&mut self, w: i32, h: i32) {
        self.w = w;
        self.h = h;
    }

    fn prepare(&mut self, text: &mut Text, theme: &Theme) {
        let s = nirukit::look::scale();
        let px = theme.font_px.round().clamp(11.0, 22.0);
        self.body = text.size((px * s).round());
        self.small = text.size(((px - 2.0).max(10.0) * s).round());
    }

    fn key(&mut self, k: &KeyEv) -> Redraw {
        self.note.clear();
        let page = (self.list.h / (self.body.height * 3).max(1)).max(1);
        match k.sym {
            0xff1b => self.quit = true,
            0x71 | 0x77 if k.ctrl => self.quit = true,
            0x6c if k.ctrl => self.clear(),
            0xff54 | 0x6a => self.step(1),
            0xff52 | 0x6b => self.step(-1),
            0xff56 => self.step(page),
            0xff55 => self.step(-page),
            0xff50 => self.step(-100_000),
            0xff57 => self.step(100_000),
            0xff0d | 0xff8d => {
                if let Some(i) = self.sel {
                    self.open(i);
                }
            }
            0xffff | 0xff08 => {
                if let Some(i) = self.sel {
                    self.dismiss(i);
                }
            }
            0x64 | 0x44 if !k.ctrl => self.toggle_dnd(),
            _ => return Redraw::None,
        }
        Redraw::Full
    }

    fn mouse(&mut self, m: Mouse) -> Redraw {
        match m {
            Mouse::Press { x, y, button } => match button {
                1 => {
                    if let Some(h) = self.hit_at(x, y) {
                        self.activate(h);
                        return Redraw::Full;
                    }
                }
                // A right click dismisses the notification under it.
                3 => {
                    if let Some(Hit::Note(i) | Hit::Open(i) | Hit::Dismiss(i)) = self.hit_at(x, y) {
                        self.dismiss(i);
                        return Redraw::Full;
                    }
                }
                4 => {
                    self.scroll = (self.scroll - Self::px(40)).max(0);
                    return Redraw::Full;
                }
                5 => {
                    self.scroll += Self::px(40);
                    return Redraw::Full;
                }
                _ => {}
            },
            Mouse::Motion { x, y } => {
                let h = self.hit_at(x, y);
                if h != self.hover {
                    self.hover = h;
                    return Redraw::Full;
                }
            }
            Mouse::Leave => {
                if self.hover.take().is_some() {
                    return Redraw::Full;
                }
            }
        }
        Redraw::None
    }

    fn poll(&mut self) -> Redraw {
        Redraw::None
    }

    fn next_tick(&self) -> Option<Instant> {
        None
    }

    fn tick(&mut self) -> Redraw {
        Redraw::None
    }

    fn visible(&mut self, _v: bool) {}

    fn title(&self) -> &str {
        "Notifications"
    }

    fn pointer(&self) -> Pointer {
        Pointer::Arrow
    }

    fn wants_quit(&self) -> bool {
        self.quit
    }

    fn request(&mut self, what: &str) -> Redraw {
        // A second `nirunotify --center` toggles: it closes this one.
        if what == "close" {
            self.quit = true;
        }
        Redraw::None
    }

    fn opened(&mut self, x: &mut X) {
        // A dialog: NIRUWM floats it instead of tiling it.
        use x11rb::protocol::xproto::{AtomEnum, ConnectionExt as _, PropMode};
        use x11rb::wrapper::ConnectionExt as _;
        let atom = |n: &str| {
            x.c.intern_atom(false, n.as_bytes())
                .ok()
                .and_then(|c| c.reply().ok())
                .map(|r| r.atom)
        };
        if let (Some(t), Some(d)) = (
            atom("_NET_WM_WINDOW_TYPE"),
            atom("_NET_WM_WINDOW_TYPE_DIALOG"),
        ) {
            let _ =
                x.c.change_property32(PropMode::REPLACE, x.win, t, AtomEnum::ATOM, &[d]);
        }
    }

    fn wake_fd(&self) -> Option<i32> {
        self.watch.as_ref().map(|s| s.as_raw_fd())
    }

    fn fd_ready(&mut self) -> Redraw {
        let mut buf = [0u8; 256];
        let mut gone = false;
        if let Some(s) = self.watch.as_mut() {
            loop {
                match s.read(&mut buf) {
                    Ok(0) => {
                        gone = true;
                        break;
                    }
                    Ok(_) => continue,
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => break,
                    Err(_) => {
                        gone = true;
                        break;
                    }
                }
            }
        }
        if gone {
            // The daemon ended: stop waiting on it.
            self.watch = None;
        }
        self.reload();
        Redraw::Full
    }
}

/// ARGB window icons: a bell.
fn icons(p: &Palette) -> shell::Icons {
    [16u32, 32, 48]
        .iter()
        .map(|&s| {
            let si = s as i32;
            let mut cv = nirukit::canvas::Canvas::new(si, si);
            cv.fill(Rect::new(0, 0, si, si), p.background);
            let u = (si / 8).max(1);
            cv.round_fill(Rect::new(2 * u, 2 * u, 4 * u, 4 * u), 2 * u, p.accent);
            cv.fill(Rect::new(u, 5 * u, 6 * u, u), p.accent);
            cv.fill(Rect::new(3 * u + u / 2, 6 * u, u, u), p.foreground);
            let argb = cv.pixels().iter().map(|v| 0xff00_0000 | v).collect();
            (s, s, argb)
        })
        .collect()
}

/// `nirunotify --center`: open the centre, or close the one that is open.
pub fn run() -> crate::Result<()> {
    let started = Instant::now();
    let (c, screen_no) = x11rb::connect(None)?;
    if nirukit::x::raise_running(&c, screen_no, CLAIM, shell::request_prop(), "close") {
        return Ok(());
    }
    let (sw, _) = {
        let s = &x11rb::connection::Connection::setup(&c).roots[screen_no];
        (i32::from(s.width_in_pixels), i32::from(s.height_in_pixels))
    };
    let scale = nirukit::look::detect_scale(&c, screen_no);
    let mut app = Center::new();
    let (w, h) = ((460.0 * scale) as u16, (600.0 * scale) as u16);
    let opts = shell::Opts {
        title: "Notifications",
        class: "niru-notifications\0NIRU-Notifications",
        size: (w, h),
        pos: ((sw - i32::from(w) - 16).max(0), 44),
        min: (320, 260),
        kind: Kind::Normal,
        icon: icons,
        watch: Vec::new(),
        claim: Some(CLAIM),
        conn: Some((c, screen_no)),
    };
    shell::run(&mut app, opts, started).map_err(|e| e.to_string().into())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn e(id: u32, app: &str) -> Entry {
        Entry {
            id,
            app: app.into(),
            ..Entry::default()
        }
    }

    #[test]
    fn apps_come_by_their_newest_notification_newest_first() {
        // Oldest first, as the daemon keeps them.
        let list = vec![e(1, "Mail"), e(2, "NIRUX"), e(3, "Mail"), e(4, "Chat")];
        assert_eq!(
            rows(&list),
            [
                Row::App(3),
                Row::Note(3),
                Row::App(2),
                Row::Note(2),
                Row::Note(0),
                Row::App(1),
                Row::Note(1)
            ]
        );
        assert!(rows(&[]).is_empty());
    }
}
