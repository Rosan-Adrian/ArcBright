// "ArcBright.exe --diag [file] [--read-only]" writes what ArcBright can see and change on this PC.
// Useful for bug reports. Without --read-only the screen flashes briefly while it tests.

use std::fmt::Write as _;
use std::path::Path;

use windows_sys::Win32::Foundation::{LPARAM, RECT};
use windows_sys::Win32::Graphics::Gdi::{EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFOEXW};
use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
use windows_sys::Win32::System::SystemInformation::{GetLocalTime, GetVersionExW, OSVERSIONINFOW};
use windows_sys::Win32::UI::WindowsAndMessaging::MONITORINFOF_PRIMARY;
use windows_sys::core::BOOL;

use crate::amd::Amd;
use crate::gamma;
use crate::nvidia::Nvidia;
use crate::recovery::Recovery;
use crate::ui;
use crate::util::{from_wide, wide};

pub struct Screen {
    pub device: String,
    pub bounds: RECT,
    pub primary: bool,
}

/// The Windows screens, like .NET's Screen.AllScreens.
pub fn screens() -> Vec<Screen> {
    unsafe extern "system" fn each(monitor: HMONITOR, _dc: HDC, _r: *mut RECT, data: LPARAM) -> BOOL {
        unsafe {
            let list = &mut *(data as *mut Vec<Screen>);
            let mut info: MONITORINFOEXW = std::mem::zeroed();
            info.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
            if GetMonitorInfoW(monitor, &mut info as *mut MONITORINFOEXW as *mut _) != 0 {
                list.push(Screen {
                    device: from_wide(&info.szDevice),
                    bounds: info.monitorInfo.rcMonitor,
                    primary: info.monitorInfo.dwFlags & MONITORINFOF_PRIMARY != 0,
                });
            }
        }
        1
    }
    let mut list: Vec<Screen> = Vec::new();
    unsafe {
        EnumDisplayMonitors(std::ptr::null_mut(), std::ptr::null(), Some(each), &mut list as *mut Vec<Screen> as LPARAM);
    }
    list
}

fn yes(b: bool) -> &'static str {
    if b { "True" } else { "False" }
}

fn now_text() -> String {
    unsafe {
        let mut t = std::mem::zeroed();
        GetLocalTime(&mut t);
        let t: windows_sys::Win32::Foundation::SYSTEMTIME = t;
        format!("{:04}-{:02}-{:02}T{:02}:{:02}:{:02}", t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond)
    }
}

/// RtlGetVersion tells the real version; GetVersionExW says 6.2 to programs without the right manifest.
fn os_text() -> String {
    unsafe {
        let mut v: OSVERSIONINFOW = std::mem::zeroed();
        v.dwOSVersionInfoSize = std::mem::size_of::<OSVERSIONINFOW>() as u32;
        let ntdll = GetModuleHandleW(wide("ntdll.dll").as_ptr());
        match GetProcAddress(ntdll, c"RtlGetVersion".as_ptr() as *const u8) {
            Some(f) => {
                let f: unsafe extern "system" fn(*mut OSVERSIONINFOW) -> i32 = std::mem::transmute(f);
                f(&mut v);
            }
            None => {
                GetVersionExW(&mut v);
            }
        }
        format!("Microsoft Windows NT {}.{}.{}.0 (64-bit)", v.dwMajorVersion, v.dwMinorVersion, v.dwBuildNumber)
    }
}

pub fn run(path: &Path, test_changes: bool) {
    let mut out = String::new();
    let _ = writeln!(out, "ArcBright {} diagnostics {}", env!("CARGO_PKG_VERSION"), now_text());
    let _ = writeln!(out, "OS: {}", os_text());
    let _ = writeln!(out, "GdiIcmGammaRange: {}", ui::gamma_range_value());

    let all = screens();
    for s in &all {
        let b = s.bounds;
        let ramp = gamma::get_ramp(&s.device);
        let ramp_text = match &ramp {
            Some(r) => format!("{}..{}..{}", r[0], r[128], r[255]),
            None => "unreadable".to_string(),
        };
        let _ = writeln!(
            out,
            "screen {} {{X={},Y={},Width={},Height={}}} primary={} ramp={}",
            s.device,
            b.left,
            b.top,
            b.right - b.left,
            b.bottom - b.top,
            yes(s.primary),
            ramp_text
        );
        if let (Some(ramp), true) = (ramp, test_changes) {
            let _ = writeln!(out, "  set same ramp: {}", yes(gamma::set_ramp(&s.device, &ramp)));
            for t in [[0, 110, 150], [10, 110, 200], [50, 150, 250]] {
                let mut accepted = -1;
                let mut strength = 100;
                while strength > 0 {
                    let c = gamma::compose(&ramp, t[0] as f64 / 200.0, t[1] as f64 / 100.0, t[2] as f64 / 100.0, strength as f64 / 100.0);
                    if gamma::set_ramp(&s.device, &c) {
                        accepted = strength;
                        break;
                    }
                    strength -= 10;
                }
                gamma::set_ramp(&s.device, &ramp);
                let _ = writeln!(out, "  brightness {} contrast {} gamma {}: accepted {}%", t[0], t[1], t[2], accepted);
            }
        }
    }

    let recovery = Recovery::new();
    {
        let mut amd = Amd::new(recovery.clone());
        let _ = writeln!(out, "AMD: {}", if amd.available { "available".to_string() } else { format!("not available ({})", amd.error) });
        if amd.available {
            for a in amd.adapters() {
                let _ = writeln!(out, "  adapter {}: {} -> {} (vendor {:X}, os index {})", a.index, a.name, a.display_name, a.vendor_id, a.os_display_index);
            }
            for s in &all {
                for t in amd.find_targets(&s.device) {
                    let got = amd.get(t.adapter, t.display);
                    let (cur, def, min, max) = got.as_ref().map(|l| (l.current, l.default, l.min, l.max)).unwrap_or((0, 0, 0, 0));
                    let _ = writeln!(
                        out,
                        "  {} -> adapter {} display {} '{}': saturation get={} current={} default={} range={}..{}",
                        s.device, t.adapter, t.display, t.name, yes(got.is_some()), cur, def, min, max
                    );
                    if got.is_some() && test_changes {
                        let test = if cur + 20 <= max { cur + 20 } else { cur - 20 };
                        let set = amd.set_raw(t.adapter, t.display, test);
                        std::thread::sleep(std::time::Duration::from_millis(300));
                        let after = amd.get(t.adapter, t.display).map(|l| l.current).unwrap_or(0);
                        let back = amd.set_raw(t.adapter, t.display, cur);
                        let now = amd.get(t.adapter, t.display).map(|l| l.current).unwrap_or(0);
                        let _ = writeln!(out, "    set {}: {}, read back {}; restore: {}, now {}", test, yes(set), after, yes(back), now);
                    }
                }
            }
        }
    }
    {
        let mut nvidia = Nvidia::new(recovery);
        let _ = writeln!(out, "NVIDIA: {}", if nvidia.available { "available".to_string() } else { format!("not available ({})", nvidia.error) });
        if nvidia.available {
            for line in nvidia.describe() {
                let _ = writeln!(out, "  {}", line);
            }
            for s in &all {
                let levels = nvidia.read(&s.device);
                let l = levels.unwrap_or_default();
                let _ = writeln!(
                    out,
                    "  {}: vibrance get={} current={} normal={} range={}..{} ({})",
                    s.device,
                    yes(levels.is_some()),
                    l.current,
                    l.default,
                    l.min,
                    l.max,
                    if l.extended { "extended" } else { "standard" }
                );
                if levels.is_some() && test_changes {
                    // Through the same path the game uses: colour 150 %, then back.
                    let set = nvidia.apply(&s.device, 150);
                    std::thread::sleep(std::time::Duration::from_millis(300));
                    let after = nvidia.read(&s.device).unwrap_or_default();
                    nvidia.restore_all();
                    let now = nvidia.read(&s.device).unwrap_or_default();
                    let _ = writeln!(
                        out,
                        "    colour 150 % = level {}: {}, read back {}; restored, now {}",
                        Nvidia::to_level(150, l),
                        yes(set),
                        after.current,
                        now.current
                    );
                }
            }
        }
    }

    let full = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
    if let Some(dir) = full.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let _ = std::fs::write(&full, crate::util::text_bytes(&out.replace('\n', "\r\n")));
}
