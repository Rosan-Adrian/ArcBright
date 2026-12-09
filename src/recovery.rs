// Writes the display's original values to disk right before ArcBright changes them, and deletes them once
// they are put back. If ArcBright is killed while a change is on, the next start finds the files and restores
// the screen. The files are the same as the C# version's, so either version cleans up after the other.
//   gamma_<device>.bin     .NET BinaryWriter string (device) + 768 x u16, little endian
//   sat_<adapter>_<display>.txt   "adapter display value"            (AMD saturation)
//   vibrance_<device>.txt  device, level, "extended" | "standard"     (NVIDIA digital vibrance)

use std::path::PathBuf;

use crate::amd::Amd;
use crate::gamma::{self, Ramp};
use crate::nvidia::Nvidia;
use crate::util;

#[derive(Clone)]
pub struct Recovery {
    folder: PathBuf,
}

fn device_file_name(prefix: &str, device: &str, extension: &str) -> String {
    let mut name = String::from(prefix);
    for c in device.chars() {
        name.push(if c.is_alphanumeric() { c } else { '_' });
    }
    name.push_str(extension);
    name
}

/// .NET BinaryWriter.Write(string): the UTF-8 length as a 7-bit varint, then the bytes.
pub fn encode_gamma(device: &str, ramp: &Ramp) -> Vec<u8> {
    let mut out = Vec::with_capacity(8 + device.len() + 1536);
    let mut n = device.len();
    loop {
        let byte = (n & 0x7F) as u8;
        n >>= 7;
        if n == 0 {
            out.push(byte);
            break;
        }
        out.push(byte | 0x80);
    }
    out.extend_from_slice(device.as_bytes());
    for v in ramp.iter() {
        out.extend_from_slice(&v.to_le_bytes());
    }
    out
}

pub fn decode_gamma(bytes: &[u8]) -> Option<(String, Box<Ramp>)> {
    let (mut len, mut shift, mut pos) = (0usize, 0u32, 0usize);
    loop {
        let b = *bytes.get(pos)?;
        pos += 1;
        len |= ((b & 0x7F) as usize) << shift;
        if b & 0x80 == 0 {
            break;
        }
        shift += 7;
        if shift > 28 {
            return None;
        }
    }
    let device = String::from_utf8(bytes.get(pos..pos + len)?.to_vec()).ok()?;
    pos += len;
    let data = bytes.get(pos..pos + 1536)?;
    let mut ramp = Box::new([0u16; 768]);
    for (i, v) in ramp.iter_mut().enumerate() {
        *v = u16::from_le_bytes([data[i * 2], data[i * 2 + 1]]);
    }
    Some((device, ramp))
}

impl Recovery {
    pub fn new() -> Recovery {
        Recovery { folder: util::folder().join("restore") }
    }

    pub fn at(folder: PathBuf) -> Recovery {
        Recovery { folder }
    }

    fn write_once(&self, name: &str, bytes: &[u8]) {
        let file = self.folder.join(name);
        if file.exists() {
            return; // keep the first original: it is the one to go back to
        }
        let _ = std::fs::create_dir_all(&self.folder);
        let _ = std::fs::write(file, bytes);
    }

    fn delete(&self, name: &str) {
        let _ = std::fs::remove_file(self.folder.join(name));
    }

    pub fn save_gamma(&self, device: &str, ramp: &Ramp) {
        self.write_once(&device_file_name("gamma_", device, ".bin"), &encode_gamma(device, ramp));
    }

    pub fn clear_gamma(&self, device: &str) {
        self.delete(&device_file_name("gamma_", device, ".bin"));
    }

    pub fn save_saturation(&self, adapter: i32, display: i32, value: i32) {
        self.write_once(&format!("sat_{}_{}.txt", adapter, display), format!("{} {} {}", adapter, display, value).as_bytes());
    }

    pub fn clear_saturation(&self, adapter: i32, display: i32) {
        self.delete(&format!("sat_{}_{}.txt", adapter, display));
    }

    pub fn save_vibrance(&self, device: &str, level: i32, extended: bool) {
        let text = format!("{}\r\n{}\r\n{}\r\n", device, level, if extended { "extended" } else { "standard" });
        self.write_once(&device_file_name("vibrance_", device, ".txt"), text.as_bytes());
    }

    pub fn clear_vibrance(&self, device: &str) {
        self.delete(&device_file_name("vibrance_", device, ".txt"));
    }

    fn files(&self, prefix: &str, extension: &str) -> Vec<PathBuf> {
        let Ok(dir) = std::fs::read_dir(&self.folder) else { return Vec::new() };
        dir.filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| {
                let name = p.file_name().map(|n| n.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
                name.starts_with(prefix) && name.ends_with(extension)
            })
            .collect()
    }

    /// Puts back whatever an earlier run left changed. Returns how many values were restored.
    pub fn restore_leftovers(&self, amd: Option<&mut Amd>, nvidia: Option<&mut Nvidia>) -> usize {
        let mut restored = 0;
        for file in self.files("gamma_", ".bin") {
            if let Some((device, ramp)) = std::fs::read(&file).ok().and_then(|b| decode_gamma(&b)) {
                if gamma::set_ramp(&device, &ramp) {
                    restored += 1;
                }
            }
            let _ = std::fs::remove_file(&file);
        }
        let mut amd = amd;
        for file in self.files("sat_", ".txt") {
            let text = std::fs::read_to_string(&file).unwrap_or_default();
            let parts: Vec<i32> = text.split_whitespace().filter_map(|p| p.parse().ok()).collect();
            if let (3, Some(a)) = (parts.len(), amd.as_deref_mut()) {
                if a.available && a.set_raw(parts[0], parts[1], parts[2]) {
                    restored += 1;
                }
            }
            let _ = std::fs::remove_file(&file);
        }
        let mut nvidia = nvidia;
        for file in self.files("vibrance_", ".txt") {
            let text = std::fs::read_to_string(&file).unwrap_or_default();
            let lines: Vec<&str> = text.lines().collect();
            if let (true, Some(n)) = (lines.len() >= 3, nvidia.as_deref_mut()) {
                if let Ok(level) = lines[1].trim().parse::<i32>() {
                    if n.available && n.set_level(lines[0].trim(), level, lines[2].trim() == "extended") {
                        restored += 1;
                    }
                }
            }
            let _ = std::fs::remove_file(&file);
        }
        restored
    }
}
