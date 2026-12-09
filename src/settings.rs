// settings.ini in the data folder: the same keys and format the C# version used, so both read each other's file.

use std::collections::HashMap;
use std::path::PathBuf;

use crate::util;

pub const BRIGHTNESS_MIN: i32 = -50;
pub const BRIGHTNESS_MAX: i32 = 50;
pub const BRIGHTNESS_DEFAULT: i32 = 0;
pub const CONTRAST_MIN: i32 = 50;
pub const CONTRAST_MAX: i32 = 150;
pub const CONTRAST_DEFAULT: i32 = 100;
pub const GAMMA_MIN: i32 = 50;
pub const GAMMA_MAX: i32 = 250;
pub const GAMMA_DEFAULT: i32 = 100;
pub const SATURATION_MIN: i32 = 0;
pub const SATURATION_MAX: i32 = 200;
pub const SATURATION_DEFAULT: i32 = 100;
pub const DEFAULT_TARGETS: &str = "PioneerGame";

/// The four sliders. Brightness -50..50 is added to the output (x / 200); contrast is a percent;
/// gamma x100, above 100 lifts the shadows; saturation 100 = normal, AMD driver units, mapped onto NVIDIA digital vibrance.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Colours {
    pub brightness: i32,
    pub contrast: i32,
    pub gamma: i32,
    pub saturation: i32,
}

impl Default for Colours {
    fn default() -> Self {
        Colours { brightness: BRIGHTNESS_DEFAULT, contrast: CONTRAST_DEFAULT, gamma: GAMMA_DEFAULT, saturation: SATURATION_DEFAULT }
    }
}

impl Colours {
    pub fn new(brightness: i32, contrast: i32, gamma: i32, saturation: i32) -> Colours {
        Colours { brightness, contrast, gamma, saturation }
    }
}

#[derive(Clone, Debug)]
pub struct Settings {
    pub colours: Colours,
    pub targets: String, // process names, comma separated
    pub enabled: bool,
    pub tray_hint_shown: bool,
    pub language: String, // "", "en" or "ro"
}

impl Default for Settings {
    fn default() -> Self {
        Settings { colours: Colours::default(), targets: DEFAULT_TARGETS.to_string(), enabled: true, tray_hint_shown: false, language: String::new() }
    }
}

pub fn path() -> PathBuf {
    util::folder().join("settings.ini")
}

/// key=value lines; keys ignore case, a later line wins.
pub fn parse_values(text: &str) -> HashMap<String, String> {
    let mut values = HashMap::new();
    for line in text.lines() {
        if let Some(eq) = line.find('=') {
            if eq > 0 {
                values.insert(line[..eq].trim().to_ascii_lowercase(), line[eq + 1..].trim().to_string());
            }
        }
    }
    values
}

/// "PioneerGame.exe" -> "PioneerGame".
pub fn strip_exe(name: &str) -> &str {
    match name.len().checked_sub(4).and_then(|i| name.get(i..).map(|end| (i, end))) {
        Some((i, end)) if end.eq_ignore_ascii_case(".exe") => &name[..i],
        _ => name,
    }
}

pub fn read_int(text: &str, fallback: i32, min: i32, max: i32) -> i32 {
    match text.trim().parse::<i64>() {
        Ok(v) => v.clamp(min as i64, max as i64) as i32,
        Err(_) => fallback,
    }
}

impl Settings {
    pub fn load() -> Settings {
        let mut s = Settings::default();
        // A missing or damaged file falls back to the defaults.
        let Ok(text) = util::read_text(&path()) else { return s };
        let values = parse_values(&text);
        let int = |key: &str, fallback: i32, min: i32, max: i32| values.get(key).map(|v| read_int(v, fallback, min, max)).unwrap_or(fallback);
        s.colours.brightness = int("brightness", s.colours.brightness, BRIGHTNESS_MIN, BRIGHTNESS_MAX);
        s.colours.contrast = int("contrast", s.colours.contrast, CONTRAST_MIN, CONTRAST_MAX);
        s.colours.gamma = int("gamma", s.colours.gamma, GAMMA_MIN, GAMMA_MAX);
        s.colours.saturation = int("saturation", s.colours.saturation, SATURATION_MIN, SATURATION_MAX);
        if let Some(v) = values.get("targets").filter(|v| !v.is_empty()) {
            s.targets = v.clone();
        }
        if let Some(v) = values.get("enabled") {
            s.enabled = v != "0";
        }
        if let Some(v) = values.get("trayhintshown") {
            s.tray_hint_shown = v == "1";
        }
        if let Some(v) = values.get("language") {
            s.language = v.clone();
        }
        s
    }

    pub fn text(&self) -> String {
        let c = &self.colours;
        format!(
            "Brightness={}\r\nContrast={}\r\nGamma={}\r\nSaturation={}\r\nTargets={}\r\nEnabled={}\r\nTrayHintShown={}\r\nLanguage={}\r\n",
            c.brightness,
            c.contrast,
            c.gamma,
            c.saturation,
            self.targets,
            if self.enabled { "1" } else { "0" },
            if self.tray_hint_shown { "1" } else { "0" },
            self.language
        )
    }

    /// Not being able to save is not worth interrupting a game for.
    pub fn save(&self) {
        let _ = std::fs::create_dir_all(util::folder());
        let _ = std::fs::write(path(), util::text_bytes(&self.text()));
    }

    fn target_names(&self) -> impl Iterator<Item = &str> {
        self.targets.split([',', ';']).map(|raw| strip_exe(raw.trim())).filter(|n| !n.is_empty())
    }

    pub fn is_target_name(&self, process_name: &str) -> bool {
        !process_name.is_empty() && self.target_names().any(|n| util::same_text(n, process_name))
    }

    /// "PioneerGame.exe", for the hint under the status.
    pub fn first_target(&self) -> String {
        for raw in self.targets.split([',', ';']) {
            let name = raw.trim();
            if !name.is_empty() {
                return if name.to_ascii_lowercase().ends_with(".exe") { name.to_string() } else { format!("{}.exe", name) };
            }
        }
        "?".to_string()
    }
}
