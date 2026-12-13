//! NIRUNOTIFY configuration and suite theme colours.

use std::path::PathBuf;

pub type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Position {
    TopRight,
    TopLeft,
    BottomRight,
    BottomLeft,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Config {
    pub width: u16,
    pub margin: i16,
    pub max_visible: usize,
    pub default_timeout_ms: u64,
    pub max_timeout_ms: u64,
    pub critical_timeout_ms: u64,
    pub critical_ignore_dnd: bool,
    /// Apps whose notifications still pop up during `--dnd meeting`.
    pub dnd_allow: Vec<String>,
    /// After a lock of at least `away_after_minutes`, what arrived meanwhile
    /// is shown as one "While you were away" card instead of a pile.
    pub away_summary: bool,
    pub away_after_minutes: u64,
    /// Empty or "focused" follows the NIRUWM focused screen; "pointer" uses
    /// the screen under the pointer; "primary" uses RandR's primary output;
    /// anything else is matched against an output name.
    pub monitor: String,
    pub font_path: Option<String>,
    pub font_size: f32,
    pub theme: String,
    pub position: Position,
    pub palette: Palette,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Palette {
    pub background: u32,
    pub surface: u32,
    pub foreground: u32,
    pub muted: u32,
    pub border: u32,
    pub accent: u32,
    pub warning: u32,
    pub error: u32,
}

impl Palette {
    /// The theme accent, lifted towards the text colour when it would barely
    /// show on the surface (dim accents such as the default grey). The OSD
    /// bar and icon use it, so a level is always readable.
    pub fn accent_text(&self) -> u32 {
        if (luminance(self.accent) - luminance(self.surface)).abs() < 0.18 {
            mix(self.accent, self.foreground, 0.5)
        } else {
            self.accent
        }
    }

    /// The empty part of a level bar: a faint step up from the surface.
    pub fn track(&self) -> u32 {
        mix(self.surface, self.foreground, 0.14)
    }
}

/// Relative luminance (0..1) of an RGB colour, sRGB weights, no gamma.
fn luminance(colour: u32) -> f32 {
    let r = ((colour >> 16) & 255) as f32 / 255.0;
    let g = ((colour >> 8) & 255) as f32 / 255.0;
    let b = (colour & 255) as f32 / 255.0;
    0.2126 * r + 0.7152 * g + 0.0722 * b
}

/// Blend `a` towards `b` by `t` (0 = a, 1 = b).
pub fn mix(a: u32, b: u32, t: f32) -> u32 {
    let ch = |shift: u32| {
        let x = ((a >> shift) & 255) as f32;
        let y = ((b >> shift) & 255) as f32;
        ((x + (y - x) * t).round() as u32).min(255) << shift
    };
    ch(16) | ch(8) | ch(0)
}

impl Default for Palette {
    fn default() -> Self {
        Self {
            background: 0x0f0f10,
            surface: 0x161618,
            foreground: 0xe5e5e5,
            muted: 0xa8a8a8,
            border: 0x2a2a2d,
            accent: 0x5a5a60,
            warning: 0xd7b36a,
            error: 0xd77a7a,
        }
    }
}

impl Default for Config {
    fn default() -> Self {
        Self {
            width: 360,
            margin: 12,
            max_visible: 5,
            default_timeout_ms: 6000,
            max_timeout_ms: 60_000,
            critical_timeout_ms: 30_000,
            critical_ignore_dnd: false,
            dnd_allow: crate::dnd::default_allow(),
            away_summary: true,
            away_after_minutes: 10,
            monitor: String::new(),
            font_path: None,
            font_size: 14.0,
            theme: "niru-noir".into(),
            position: Position::TopRight,
            palette: Palette::default(),
        }
    }
}

fn config_home() -> PathBuf {
    std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(".config")
        })
}

pub fn path() -> PathBuf {
    config_home().join("nirunotify/config.toml")
}

fn parse_hex(s: &str) -> Option<u32> {
    let s = s.trim();
    (s.len() == 6 && s.bytes().all(|b| b.is_ascii_hexdigit()))
        .then(|| u32::from_str_radix(s, 16).ok())
        .flatten()
}

fn builtin_theme(name: &str) -> Option<Palette> {
    // NIRUKIT's palettes, the same table as NIRUWM's.
    let [background, foreground, muted, border, focus] = nirukit::theme::builtin_colors(name)?;
    Some(Palette {
        background,
        surface: blend(background, foreground, 0.08),
        foreground,
        muted,
        border,
        accent: focus,
        warning: 0xd7b36a,
        error: 0xd77a7a,
    })
}

fn blend(a: u32, b: u32, amount: f32) -> u32 {
    let mix = |x: u32, y: u32| {
        let x = (x & 0xff) as f32;
        let y = (y & 0xff) as f32;
        (x + (y - x) * amount).round() as u32
    };
    (mix(a >> 16, b >> 16) << 16)
        | (mix((a >> 8) & 0xff, (b >> 8) & 0xff) << 8)
        | mix(a & 0xff, b & 0xff)
}

/// Versioned appearance contract. Invalid input is ignored; the last working
/// theme (built-in or user file) stays in effect.
fn appearance_value(base: &std::path::Path) -> Option<toml::Value> {
    let path = base.join("niruwm/appearance.toml");
    let text = match std::fs::read_to_string(&path) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return None,
        Err(e) => {
            eprintln!("nirunotify: {}: {e}", path.display());
            return None;
        }
    };
    let value: toml::Value = match text.parse() {
        Ok(value) => value,
        Err(e) => {
            eprintln!("nirunotify: {}: {e}", path.display());
            return None;
        }
    };
    if value.get("schema").and_then(|v| v.as_integer()) != Some(1) {
        eprintln!(
            "nirunotify: {}: unsupported appearance schema",
            path.display()
        );
        return None;
    }
    if let Some(colors) = value.get("colors") {
        let Some(colors) = colors.as_table() else {
            eprintln!("nirunotify: {}: colors must be a table", path.display());
            return None;
        };
        for colour in colors.values() {
            let Some(text) = colour.as_str() else {
                eprintln!("nirunotify: {}: colours must be strings", path.display());
                return None;
            };
            if parse_hex(text).is_none() {
                eprintln!("nirunotify: {}: invalid colour {text:?}", path.display());
                return None;
            }
        }
    }
    if let Some(size) = value.get("font").and_then(|font| font.get("size")) {
        if !size
            .as_float()
            .is_some_and(|size| size.is_finite() && size > 0.0)
        {
            eprintln!("nirunotify: {}: font.size must be positive", path.display());
            return None;
        }
    }
    Some(value)
}

fn appearance_colour(appearance: &toml::Value, key: &str) -> Option<u32> {
    appearance
        .get("colors")?
        .get(key)?
        .as_str()
        .and_then(parse_hex)
}

fn appearance_size(appearance: &toml::Value) -> Option<f32> {
    appearance
        .get("font")?
        .get("size")?
        .as_float()
        .map(|v| v as f32)
}

fn appearance_path(appearance: &toml::Value) -> Option<String> {
    appearance
        .get("font")?
        .get("path")?
        .as_str()
        .map(str::to_string)
}

fn appearance_spacing(appearance: &toml::Value, key: &str) -> Option<i16> {
    appearance
        .get("spacing")?
        .get(key)?
        .as_integer()
        .and_then(|n| i16::try_from(n).ok())
}

fn suite_theme_from(base: &std::path::Path) -> String {
    let Ok(config) = std::fs::read_to_string(base.join("niruwm/config.toml")) else {
        return "niru-noir".into();
    };
    let Ok(value) = config.parse::<toml::Value>() else {
        return "niru-noir".into();
    };
    value
        .get("theme")
        .and_then(|v| v.as_str())
        .filter(|name| {
            !name.is_empty()
                && name
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
        })
        .unwrap_or("niru-noir")
        .to_string()
}

fn suite_palette_from(base: &std::path::Path) -> Palette {
    let name = suite_theme_from(base);
    let mut palette = builtin_theme(&name).unwrap_or_default();
    let theme_file = base.join("niruwm/themes").join(format!("{name}.toml"));
    if !theme_file.exists() {
        if let Some(appearance) = appearance_value(base) {
            for (field, key) in [
                (&mut palette.background, "background"),
                (&mut palette.surface, "surface"),
                (&mut palette.foreground, "foreground"),
                (&mut palette.muted, "muted"),
                (&mut palette.border, "border"),
                (&mut palette.accent, "focus"),
                (&mut palette.warning, "warning"),
                (&mut palette.error, "error"),
            ] {
                if let Some(colour) = appearance_colour(&appearance, key) {
                    *field = colour;
                }
            }
            if appearance_colour(&appearance, "surface").is_none() {
                palette.surface = blend(palette.background, palette.foreground, 0.08);
            }
        }
    }
    let Ok(text) = std::fs::read_to_string(&theme_file) else {
        return palette;
    };
    let Ok(theme) = text.parse::<toml::Value>() else {
        return palette;
    };
    let get = |field: &str, fallback: u32| {
        theme
            .get(field)
            .and_then(|v| v.as_str())
            .and_then(parse_hex)
            .unwrap_or(fallback)
    };
    palette.background = get("background", palette.background);
    palette.foreground = get("foreground", palette.foreground);
    palette.surface = get(
        "surface",
        blend(palette.background, palette.foreground, 0.08),
    );
    palette.muted = get("muted", palette.muted);
    palette.border = get("border", palette.border);
    palette.accent = get("accent", get("focus", palette.accent));
    palette.warning = get("warning", palette.warning);
    palette.error = get("error", palette.error);
    palette
}

impl Config {
    /// The configuration at a HiDPI scale (`nirukit::look::scale`): the
    /// font, the width and the margin grow with it; at 1 nothing changes.
    pub fn scaled(mut self, scale: f32) -> Self {
        if (scale - 1.0).abs() < 0.001 {
            return self;
        }
        self.font_size = (self.font_size * scale).clamp(6.0, 100.0);
        self.width = (f32::from(self.width) * scale).round().clamp(220.0, 2250.0) as u16;
        self.margin = (f32::from(self.margin) * scale).round().clamp(0.0, 250.0) as i16;
        self
    }

    pub fn load() -> Result<Self> {
        let path = path();
        let text = match std::fs::read_to_string(&path) {
            Ok(t) => t,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                let empty = toml::Value::Table(Default::default());
                return Self::from_value(&empty);
            }
            Err(e) => return Err(format!("{}: {e}", path.display()).into()),
        };
        let value: toml::Value = text
            .parse()
            .map_err(|e| format!("{}: {e}", path.display()))?;
        Self::from_value(&value).map_err(|e| format!("{}: {e}", path.display()).into())
    }

    pub fn from_value(v: &toml::Value) -> Result<Self> {
        let mut cfg = Self::default();
        if let Some(n) = v.get("width").and_then(|x| x.as_integer()) {
            cfg.width = n.clamp(220, 900) as u16;
        }
        if let Some(n) = v.get("margin").and_then(|x| x.as_integer()) {
            cfg.margin = n.clamp(0, 100) as i16;
        }
        if let Some(n) = v.get("max_visible").and_then(|x| x.as_integer()) {
            cfg.max_visible = n.clamp(1, 12) as usize;
        }
        if let Some(n) = v.get("default_timeout_ms").and_then(|x| x.as_integer()) {
            cfg.default_timeout_ms = n.clamp(500, 600_000) as u64;
        }
        if let Some(n) = v.get("max_timeout_ms").and_then(|x| x.as_integer()) {
            cfg.max_timeout_ms = n.clamp(1_000, 600_000) as u64;
        }
        if let Some(n) = v.get("critical_timeout_ms").and_then(|x| x.as_integer()) {
            cfg.critical_timeout_ms = n.clamp(1_000, 600_000) as u64;
        }
        if let Some(b) = v.get("critical_ignore_dnd").and_then(|x| x.as_bool()) {
            cfg.critical_ignore_dnd = b;
        }
        if let Some(list) = v.get("dnd_allow") {
            let Some(items) = list.as_array() else {
                return Err("dnd_allow must be a list of app names".into());
            };
            cfg.dnd_allow = items
                .iter()
                .filter_map(|x| x.as_str())
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .take(64)
                .collect();
        }
        if let Some(b) = v.get("away_summary").and_then(|x| x.as_bool()) {
            cfg.away_summary = b;
        }
        if let Some(n) = v.get("away_after_minutes").and_then(|x| x.as_integer()) {
            cfg.away_after_minutes = n.clamp(1, 240) as u64;
        }
        if let Some(s) = v.get("monitor").and_then(|x| x.as_str()) {
            cfg.monitor = s.trim().to_string();
        }
        if let Some(n) = v.get("font_size").and_then(|x| x.as_float()) {
            cfg.font_size = n as f32;
        }
        if let Some(s) = v.get("font_path").and_then(|x| x.as_str()) {
            cfg.font_path = Some(s.to_string());
        }
        if let Some(s) = v.get("position").and_then(|x| x.as_str()) {
            cfg.position = match s {
                "top-right" => Position::TopRight,
                "top-left" => Position::TopLeft,
                "bottom-right" => Position::BottomRight,
                "bottom-left" => Position::BottomLeft,
                _ => {
                    return Err(
                        "position must be top-right, top-left, bottom-right or bottom-left".into(),
                    )
                }
            };
        }
        cfg.theme = suite_theme_from(&config_home());
        cfg.palette = suite_palette_from(&config_home());
        if let Some(appearance) = appearance_value(&config_home()) {
            if v.get("font_size").is_none() {
                if let Some(size) = appearance_size(&appearance) {
                    cfg.font_size = size;
                }
            }
            if v.get("font_path").is_none() {
                if let Some(path) = appearance_path(&appearance) {
                    cfg.font_path = Some(path);
                }
            }
            if v.get("margin").is_none() {
                if let Some(margin) = appearance_spacing(&appearance, "margin") {
                    cfg.margin = margin.clamp(0, 100);
                }
            }
        }
        if !(8.0..=32.0).contains(&cfg.font_size) {
            return Err("font_size must be 8..32".into());
        }
        Ok(cfg)
    }

    pub fn describe(&self) -> String {
        format!(
            "config: {}\ntheme: {}\nwidth: {}\nmargin: {}\nmax visible: {}\ntimeouts: {}..{} ms (critical {})\ncritical ignores DND: {}\nmeeting allows: {}\naway summary: {} (after {} min)\nmonitor: {}\nfont: {} {}\nposition: {:?}\npalette: background={:06x} surface={:06x} foreground={:06x} muted={:06x} border={:06x} accent={:06x} warning={:06x} error={:06x}",
            path().display(),
            self.theme,
            self.width,
            self.margin,
            self.max_visible,
            self.default_timeout_ms,
            self.max_timeout_ms,
            self.critical_timeout_ms,
            self.critical_ignore_dnd,
            if self.dnd_allow.is_empty() {
                "calls and reminders only".to_string()
            } else {
                self.dnd_allow.join(", ")
            },
            if self.away_summary { "on" } else { "off" },
            self.away_after_minutes,
            if self.monitor.is_empty() { "focused" } else { &self.monitor },
            self.font_size,
            self.font_path.as_deref().unwrap_or("auto"),
            self.position,
            self.palette.background,
            self.palette.surface,
            self.palette.foreground,
            self.palette.muted,
            self.palette.border,
            self.palette.accent,
            self.palette.warning,
            self.palette.error
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dnd_allow_defaults_and_overrides() {
        let c = Config::from_value(&toml::Value::Table(Default::default())).unwrap();
        assert!(c.dnd_allow.iter().any(|a| a == "Calendar"));
        let v: toml::Value = "dnd_allow = [\"Slack\", \" \", \"zoom\"]".parse().unwrap();
        let c = Config::from_value(&v).unwrap();
        assert_eq!(c.dnd_allow, vec!["Slack".to_string(), "zoom".to_string()]);
        let v: toml::Value = "dnd_allow = []".parse().unwrap();
        assert!(Config::from_value(&v).unwrap().dnd_allow.is_empty());
        let v: toml::Value = "dnd_allow = \"Slack\"".parse().unwrap();
        assert!(Config::from_value(&v).is_err());
    }

    #[test]
    fn bounds_are_clamped() {
        let v: toml::Value = "width = 10\nmax_visible = 100".parse().unwrap();
        let c = Config::from_value(&v).unwrap();
        assert_eq!(c.width, 220);
        assert_eq!(c.max_visible, 12);
    }

    #[test]
    fn monitor_and_critical_policy_parse() {
        let v: toml::Value =
            "monitor = \"eDP-1\"\ncritical_timeout_ms = 12000\ncritical_ignore_dnd = true"
                .parse()
                .unwrap();
        let c = Config::from_value(&v).unwrap();
        assert_eq!(c.monitor, "eDP-1");
        assert_eq!(c.critical_timeout_ms, 12000);
        assert!(c.critical_ignore_dnd);
    }

    #[test]
    fn position_is_validated() {
        let v: toml::Value = "position = \"sideways\"".parse().unwrap();
        assert!(Config::from_value(&v).is_err());
    }

    #[test]
    fn palette_follows_theme_and_custom_surface() {
        let base = std::env::temp_dir().join(format!(
            "nirunotify-theme-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let wm = base.join("niruwm");
        std::fs::create_dir_all(wm.join("themes")).unwrap();
        std::fs::write(wm.join("config.toml"), "theme = \"niru-nord\"\n").unwrap();
        let nord = suite_palette_from(&base);
        assert_eq!(suite_theme_from(&base), "niru-nord");
        assert_eq!(nord.background, 0x2e3440);
        assert_eq!(nord.foreground, 0xeceff4);
        assert_eq!(nord.accent, 0x88c0d0);

        std::fs::write(wm.join("config.toml"), "theme = \"custom\"\n").unwrap();
        std::fs::write(
            wm.join("themes/custom.toml"),
            "background = \"212121\"\nforeground = \"f0f0f0\"\nfocus = \"ffaa00\"\n",
        )
        .unwrap();
        let custom = suite_palette_from(&base);
        assert_eq!(suite_theme_from(&base), "custom");
        assert_eq!(custom.background, 0x212121);
        assert_eq!(custom.foreground, 0xf0f0f0);
        assert_eq!(custom.accent, 0xffaa00);
        assert_eq!(
            custom.surface,
            blend(custom.background, custom.foreground, 0.08)
        );
        std::fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn hidpi_scale_grows_font_width_and_margin() {
        let c = Config::default();
        assert_eq!(c.clone().scaled(1.0), c);
        let s = c.clone().scaled(1.5);
        assert_eq!(s.font_size, c.font_size * 1.5);
        assert_eq!(s.width, 540);
        assert_eq!(s.margin, 18);
    }
}
