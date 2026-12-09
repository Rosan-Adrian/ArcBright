// Decides, every time the window in front changes, whether the colours are on.

use std::ptr::null_mut;

use windows_sys::Win32::Foundation::{CloseHandle, HWND, INVALID_HANDLE_VALUE};
use windows_sys::Win32::Graphics::Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFOEXW, MonitorFromWindow};
use windows_sys::Win32::System::Diagnostics::ToolHelp::{CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS};
use windows_sys::Win32::System::Threading::GetCurrentProcessId;
use windows_sys::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId};

use crate::amd::Amd;
use crate::gamma::Gamma;
use crate::nvidia::Nvidia;
use crate::recovery::Recovery;
use crate::settings::{self, Settings};
use crate::util::from_wide;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum State {
    Off,
    Waiting,
    Active,
    Preview,
}

pub struct Engine {
    gamma: Gamma,
    pub amd: Amd,
    pub nvidia: Nvidia,
    /// Tests: decide the state, but never touch the display.
    dry: bool,
    own_pid: u32,
    active_device: Option<String>,
    applied_key: Option<String>,
    last_pid: u32,
    last_name: Option<String>,
    pub preview: bool,
    pub preview_window: HWND,
    pub state: State,
    /// 100 = all, 1..99 = limited, -1 = refused.
    pub gamma_strength: i32,
}

impl Engine {
    /// drivers = false: the AMD and NVIDIA libraries are not even loaded (tests).
    /// dry = true: the state is worked out, but the display is never changed (tests, pictures).
    pub fn new(drivers: bool, dry: bool) -> Engine {
        let recovery = Recovery::new();
        let (mut amd, mut nvidia) = if drivers {
            (Amd::new(recovery.clone()), Nvidia::new(recovery.clone()))
        } else {
            (Amd::unavailable(recovery.clone(), "test mode"), Nvidia::unavailable(recovery.clone(), "test mode"))
        };
        if drivers && !dry {
            recovery.restore_leftovers(Some(&mut amd), Some(&mut nvidia));
        }
        Engine {
            gamma: Gamma::new(recovery),
            amd,
            nvidia,
            dry,
            own_pid: unsafe { GetCurrentProcessId() },
            active_device: None,
            applied_key: None,
            last_pid: 0,
            last_name: None,
            preview: false,
            preview_window: null_mut(),
            state: State::Off,
            gamma_strength: 100,
        }
    }

    /// Colour works when the AMD or the NVIDIA driver can change at least one screen.
    pub fn colour_available(&self) -> bool {
        self.amd.available || self.nvidia.available
    }

    pub fn colour_error(&self) -> String {
        format!("AMD: {}, NVIDIA: {}", self.amd.error, self.nvidia.error)
    }

    pub fn evaluate(&mut self, s: &Settings) {
        let front = unsafe { GetForegroundWindow() };
        let mut device = None;
        let state = if s.enabled && !front.is_null() && self.is_target(front, s) {
            device = Some(device_of(front));
            State::Active
        } else if self.preview && !self.preview_window.is_null() {
            device = Some(device_of(self.preview_window));
            State::Preview
        } else if s.enabled {
            State::Waiting
        } else {
            State::Off
        };
        self.state = state;
        let Some(device) = device else {
            self.restore_all();
            return;
        };
        if self.dry {
            return;
        }
        if let Some(active) = &self.active_device {
            if !active.eq_ignore_ascii_case(&device) {
                self.restore_all();
            }
        }
        let c = s.colours;
        let key = format!("{}|{}|{}|{}|{}", device, c.brightness, c.contrast, c.gamma, c.saturation);
        if self.applied_key.as_deref() != Some(key.as_str()) || !self.gamma.is_still_applied(&device) {
            self.gamma_strength = self.gamma.apply(&device, c.brightness as f64 / 200.0, c.contrast as f64 / 100.0, c.gamma as f64 / 100.0);
            if self.amd.available {
                self.amd.apply(&device, c.saturation);
            }
            if self.nvidia.available {
                self.nvidia.apply(&device, c.saturation);
            }
            self.applied_key = Some(key);
        }
        self.active_device = Some(device);
    }

    pub fn restore_all(&mut self) {
        if self.active_device.is_none() && self.applied_key.is_none() {
            return;
        }
        self.gamma.restore_all();
        if self.amd.available {
            self.amd.restore_all();
        }
        if self.nvidia.available {
            self.nvidia.restore_all();
        }
        self.active_device = None;
        self.applied_key = None;
    }

    /// Forget the cached process name, for example after the target list changed.
    pub fn invalidate(&mut self) {
        self.last_pid = 0;
        self.last_name = None;
        self.applied_key = None;
    }

    fn is_target(&mut self, window: HWND, s: &Settings) -> bool {
        let pid = window_pid(window);
        if pid == 0 || pid == self.own_pid {
            return false;
        }
        if pid != self.last_pid || self.last_name.is_none() {
            self.last_name = process_name(pid);
            self.last_pid = if self.last_name.is_some() { pid } else { 0 };
        }
        self.last_name.as_deref().map(|n| s.is_target_name(n)).unwrap_or(false)
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        self.restore_all();
    }
}

pub fn window_pid(window: HWND) -> u32 {
    let mut pid = 0u32;
    unsafe {
        GetWindowThreadProcessId(window, &mut pid);
    }
    pid
}

/// The process name ("PioneerGame") from the system's process list; no handle to the game is opened.
pub fn process_name(pid: u32) -> Option<String> {
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snap == INVALID_HANDLE_VALUE || snap.is_null() {
            return None;
        }
        let mut entry: PROCESSENTRY32W = std::mem::zeroed();
        entry.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
        let mut found = None;
        let mut ok = Process32FirstW(snap, &mut entry) != 0;
        while ok {
            if entry.th32ProcessID == pid {
                found = Some(settings::strip_exe(&from_wide(&entry.szExeFile)).to_string());
                break;
            }
            ok = Process32NextW(snap, &mut entry) != 0;
        }
        CloseHandle(snap);
        found
    }
}

/// The Windows screen a window is on, such as \\.\DISPLAY1.
pub fn device_of(window: HWND) -> String {
    unsafe {
        let monitor = MonitorFromWindow(window, MONITOR_DEFAULTTONEAREST);
        let mut info: MONITORINFOEXW = std::mem::zeroed();
        info.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
        GetMonitorInfoW(monitor, &mut info as *mut MONITORINFOEXW as *mut _);
        from_wide(&info.szDevice)
    }
}
