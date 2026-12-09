// Brightness, contrast and gamma through the Windows GDI gamma ramp.
// Works on every GPU (AMD, NVIDIA, Intel), in fullscreen and borderless.

use std::collections::HashMap;
use std::ptr::null;

use windows_sys::Win32::Graphics::Gdi::{CreateDCW, DeleteDC};
use windows_sys::Win32::UI::ColorSystem::{GetDeviceGammaRamp, SetDeviceGammaRamp};

use crate::recovery::Recovery;
use crate::util::wide;

pub type Ramp = [u16; 768];

pub struct Gamma {
    originals: HashMap<String, Box<Ramp>>,
    applied: HashMap<String, Box<Ramp>>,
    recovery: Recovery,
}

fn key(device: &str) -> String {
    device.to_ascii_uppercase()
}

impl Gamma {
    pub fn new(recovery: Recovery) -> Gamma {
        Gamma { originals: HashMap::new(), applied: HashMap::new(), recovery }
    }

    /// Applies the curve on top of the display's own ramp. Returns the share of the requested change
    /// Windows accepted (100 = all of it), or -1 if it refused all of it.
    pub fn apply(&mut self, device: &str, brightness: f64, contrast: f64, gamma: f64) -> i32 {
        let identity = brightness.abs() < 1e-9 && (contrast - 1.0).abs() < 1e-9 && (gamma - 1.0).abs() < 1e-9;
        if identity {
            self.restore(device);
            return 100;
        }
        let k = key(device);
        if !self.originals.contains_key(&k) {
            let Some(original) = get_ramp(device) else { return -1 };
            self.originals.insert(k.clone(), original);
        }
        let original = self.originals[&k].clone();
        self.recovery.save_gamma(device, &original);

        // Without the GdiIcmGammaRange registry value Windows refuses strong curves, so step back until it takes one.
        let mut strength = 100;
        while strength > 0 {
            let ramp = compose(&original, brightness, contrast, gamma, strength as f64 / 100.0);
            if set_ramp(device, &ramp) {
                self.applied.insert(k, ramp);
                return strength;
            }
            strength -= 10;
        }
        self.restore(device);
        -1
    }

    /// True when nothing of ours should be on this display, or ours is still on it.
    /// Some games and Windows itself reset the ramp, for example after a mode change.
    pub fn is_still_applied(&self, device: &str) -> bool {
        let Some(mine) = self.applied.get(&key(device)) else { return true };
        let Some(now) = get_ramp(device) else { return true };
        now.iter().zip(mine.iter()).all(|(a, b)| (*a as i32 - *b as i32).abs() <= 256)
    }

    pub fn restore(&mut self, device: &str) {
        let k = key(device);
        if self.applied.contains_key(&k) {
            if let Some(original) = self.originals.get(&k) {
                set_ramp(device, original);
            }
        }
        self.applied.remove(&k);
        self.originals.remove(&k);
        self.recovery.clear_gamma(device);
    }

    pub fn restore_all(&mut self) {
        let devices: Vec<String> = self.applied.keys().cloned().collect();
        for d in devices {
            self.restore(&d);
        }
    }
}

/// .NET Math.Round: halves go to the even number.
fn round_even(v: f64) -> f64 {
    v.round_ties_even()
}

pub fn compose(original: &Ramp, brightness: f64, contrast: f64, gamma: f64, strength: f64) -> Box<Ramp> {
    let mut ramp = Box::new([0u16; 768]);
    for i in 0..256 {
        let x = i as f64 / 255.0;
        let mut y = x.powf(1.0 / gamma);
        y = (y - 0.5) * contrast + 0.5 + brightness;
        y = y.clamp(0.0, 1.0);
        y = x + (y - x) * strength;

        // Run the new curve through the display's own ramp, so a calibration stays.
        let pos = y * 255.0;
        let lo = (pos.floor() as i32).min(254) as usize;
        let t = pos - lo as f64;
        for ch in 0..3 {
            let v = original[ch * 256 + lo] as f64 * (1.0 - t) + original[ch * 256 + lo + 1] as f64 * t;
            ramp[ch * 256 + i] = round_even(v).clamp(0.0, 65535.0) as u16;
        }
    }
    ramp
}

pub fn get_ramp(device: &str) -> Option<Box<Ramp>> {
    let name = wide(device);
    unsafe {
        let dc = CreateDCW(name.as_ptr(), null(), null(), null());
        if dc.is_null() {
            return None;
        }
        let mut ramp = Box::new([0u16; 768]);
        let ok = GetDeviceGammaRamp(dc, ramp.as_mut_ptr() as _) != 0;
        DeleteDC(dc);
        if ok { Some(ramp) } else { None }
    }
}

pub fn set_ramp(device: &str, ramp: &Ramp) -> bool {
    let name = wide(device);
    unsafe {
        let dc = CreateDCW(name.as_ptr(), null(), null(), null());
        if dc.is_null() {
            return false;
        }
        let ok = SetDeviceGammaRamp(dc, ramp.as_ptr() as _) != 0;
        DeleteDC(dc);
        ok
    }
}
