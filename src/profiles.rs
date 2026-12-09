// The person's own profiles, in profiles.ini next to settings.ini (same format as the C# version):
//   [Name]
//   Brightness=5
//   Contrast=90
//   Gamma=160
//   Saturation=120
// Saturation is in ArcBright's own units, so the same file works on AMD and NVIDIA.

use std::path::{Path, PathBuf};

use crate::settings::{self, Colours};
use crate::util;

pub const MAX_NAME_LENGTH: usize = 40; // UTF-16 units, like the name box counts them

#[derive(Clone, Debug, PartialEq)]
pub struct Profile {
    pub name: String,
    pub colours: Colours,
}

#[derive(Default)]
pub struct Profiles {
    items: Vec<Profile>,
    /// Set when the file exists but could not be read; then nothing is written over it.
    pub error: Option<String>,
}

pub fn path() -> PathBuf {
    util::folder().join("profiles.ini")
}

/// Trimmed, one line, at most MAX_NAME_LENGTH characters; empty when nothing usable is left.
pub fn clean_name(raw: &str) -> String {
    let one_line: String = raw.chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
    let mut name = one_line.trim().to_string();
    if name.encode_utf16().count() > MAX_NAME_LENGTH {
        let mut cut = String::new();
        let mut units = 0;
        for c in name.chars() {
            units += c.len_utf16();
            if units > MAX_NAME_LENGTH {
                break;
            }
            cut.push(c);
        }
        name = cut.trim_end().to_string();
    }
    name
}

impl Profiles {
    pub fn items(&self) -> &[Profile] {
        &self.items
    }

    pub fn find(&self, name: &str) -> Option<&Profile> {
        self.items.iter().find(|p| util::same_text(&p.name, name))
    }

    pub fn index_of(&self, name: &str) -> Option<usize> {
        self.items.iter().position(|p| util::same_text(&p.name, name))
    }

    pub fn find_match(&self, colours: Colours) -> Option<&Profile> {
        self.items.iter().find(|p| p.colours == colours)
    }

    /// Adds the profile, or replaces the one with the same name. False when the name is empty.
    pub fn put(&mut self, name: &str, colours: Colours) -> bool {
        let name = clean_name(name);
        if name.is_empty() {
            return false;
        }
        match self.index_of(&name) {
            Some(i) => self.items[i] = Profile { name, colours },
            None => self.items.push(Profile { name, colours }),
        }
        self.sort();
        true
    }

    pub fn rename(&mut self, old_name: &str, new_name: &str) -> bool {
        let new_name = clean_name(new_name);
        let (Some(i), false) = (self.index_of(old_name), new_name.is_empty()) else { return false };
        if let Some(other) = self.index_of(&new_name) {
            if other != i {
                return false;
            }
        }
        self.items[i].name = new_name;
        self.sort();
        true
    }

    pub fn remove(&mut self, name: &str) -> bool {
        match self.index_of(name) {
            Some(i) => {
                self.items.remove(i);
                true
            }
            None => false,
        }
    }

    fn sort(&mut self) {
        self.items.sort_by(|a, b| util::compare_for_people(&a.name, &b.name));
    }

    pub fn load() -> Profiles {
        Profiles::load_from(&path())
    }

    pub fn load_from(path: &Path) -> Profiles {
        let mut result = Profiles::default();
        let text = match util::read_text(path) {
            Ok(t) => t,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return result,
            Err(e) => {
                result.error = Some(e.to_string());
                return result;
            }
        };
        let mut current: Option<usize> = None;
        for raw in text.lines() {
            let line = raw.trim();
            if line.len() > 1 && line.starts_with('[') && line.ends_with(']') {
                let name = clean_name(&line[1..line.len() - 1]);
                current = None;
                if !name.is_empty() && result.find(&name).is_none() {
                    result.items.push(Profile { name, colours: Colours::default() });
                    current = Some(result.items.len() - 1);
                }
                continue;
            }
            let (Some(i), Some(eq)) = (current, line.find('=')) else { continue };
            if eq == 0 {
                continue;
            }
            let key = line[..eq].trim();
            let text = &line[eq + 1..];
            let c = &mut result.items[i].colours;
            if key.eq_ignore_ascii_case("Brightness") {
                c.brightness = settings::read_int(text, c.brightness, settings::BRIGHTNESS_MIN, settings::BRIGHTNESS_MAX);
            } else if key.eq_ignore_ascii_case("Contrast") {
                c.contrast = settings::read_int(text, c.contrast, settings::CONTRAST_MIN, settings::CONTRAST_MAX);
            } else if key.eq_ignore_ascii_case("Gamma") {
                c.gamma = settings::read_int(text, c.gamma, settings::GAMMA_MIN, settings::GAMMA_MAX);
            } else if key.eq_ignore_ascii_case("Saturation") {
                c.saturation = settings::read_int(text, c.saturation, settings::SATURATION_MIN, settings::SATURATION_MAX);
            }
        }
        result.sort();
        result
    }

    pub fn text(&self) -> String {
        let mut out = String::new();
        for p in &self.items {
            if !out.is_empty() {
                out.push_str("\r\n");
            }
            let c = p.colours;
            out.push_str(&format!(
                "[{}]\r\nBrightness={}\r\nContrast={}\r\nGamma={}\r\nSaturation={}\r\n",
                p.name, c.brightness, c.contrast, c.gamma, c.saturation
            ));
        }
        out
    }

    pub fn save(&self) -> Result<(), String> {
        self.save_to(&path())
    }

    /// Written next to the file first, so a crash half-way leaves the old profiles whole.
    pub fn save_to(&self, path: &Path) -> Result<(), String> {
        if let Some(e) = &self.error {
            return Err(e.clone());
        }
        if let Some(folder) = path.parent() {
            std::fs::create_dir_all(folder).map_err(|e| e.to_string())?;
        }
        let mut temp = path.as_os_str().to_owned();
        temp.push(".tmp");
        let temp = PathBuf::from(temp);
        std::fs::write(&temp, util::text_bytes(&self.text())).map_err(|e| e.to_string())?;
        std::fs::rename(&temp, path).map_err(|e| {
            let _ = std::fs::remove_file(&temp);
            e.to_string()
        })
    }
}
