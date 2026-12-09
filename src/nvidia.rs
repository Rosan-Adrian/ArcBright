// Colour saturation on NVIDIA cards through NVAPI (nvapi64.dll, installed with every GeForce driver).
// It is the same setting as Digital vibrance under Adjust desktop colour settings in the NVIDIA Control Panel.

use std::collections::{HashMap, HashSet};
use std::ffi::c_void;
use std::ptr::null_mut;

use windows_sys::Win32::Foundation::{FreeLibrary, HMODULE};
use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW};

use crate::recovery::Recovery;
use crate::util::{from_ansi, wide};

const NVAPI_OK: i32 = 0;
const NVAPI_NVIDIA_DEVICE_NOT_FOUND: i32 = -6;

// NVAPI hands out its functions by id, through nvapi_QueryInterface.
const ID_INITIALIZE: u32 = 0x0150_E828;
const ID_UNLOAD: u32 = 0xD22B_DD7E;
const ID_ENUM_NVIDIA_DISPLAY_HANDLE: u32 = 0x9ABD_D40D;
const ID_GET_ASSOCIATED_NVIDIA_DISPLAY_NAME: u32 = 0x22A7_8B05;
const ID_GET_DVC_INFO: u32 = 0x4085_DE45;
const ID_SET_DVC_LEVEL: u32 = 0x1724_09B4;
const ID_GET_DVC_INFO_EX: u32 = 0x0E45_002D;
const ID_SET_DVC_LEVEL_EX: u32 = 0x4A82_C2B1;

#[repr(C)]
#[derive(Default)]
struct DvcInfo {
    version: u32,
    current: i32,
    min: i32,
    max: i32,
}

#[repr(C)]
#[derive(Default)]
struct DvcInfoEx {
    version: u32,
    current: i32,
    min: i32,
    max: i32,
    default: i32,
}

const DVC_INFO_VERSION: u32 = std::mem::size_of::<DvcInfo>() as u32 | 0x10000;
const DVC_INFO_EX_VERSION: u32 = std::mem::size_of::<DvcInfoEx>() as u32 | 0x10000;

type QueryInterfaceFn = unsafe extern "C" fn(u32) -> *mut c_void;
type InitializeFn = unsafe extern "C" fn() -> i32;
type UnloadFn = unsafe extern "C" fn() -> i32;
type EnumDisplayFn = unsafe extern "C" fn(u32, *mut *mut c_void) -> i32;
type DisplayNameFn = unsafe extern "C" fn(*mut c_void, *mut u8) -> i32;
type GetDvcFn = unsafe extern "C" fn(*mut c_void, u32, *mut DvcInfo) -> i32;
type SetDvcFn = unsafe extern "C" fn(*mut c_void, u32, i32) -> i32;
type GetDvcExFn = unsafe extern "C" fn(*mut c_void, u32, *mut DvcInfoEx) -> i32;
type SetDvcExFn = unsafe extern "C" fn(*mut c_void, u32, *mut DvcInfoEx) -> i32;

/// What the driver reports for one screen. Extended is the newer call: it also gives the driver's normal
/// level and allows less colour than normal.
#[derive(Clone, Copy, Default, Debug)]
pub struct Levels {
    pub current: i32,
    pub default: i32,
    pub min: i32,
    pub max: i32,
    pub extended: bool,
}

pub struct Nvidia {
    lib: HMODULE,
    initialized: bool,
    unload: Option<UnloadFn>,
    enum_display: Option<EnumDisplayFn>,
    display_name: Option<DisplayNameFn>,
    get_dvc: Option<GetDvcFn>,
    set_dvc: Option<SetDvcFn>,
    get_dvc_ex: Option<GetDvcExFn>,
    set_dvc_ex: Option<SetDvcExFn>,
    saved: HashMap<String, Levels>,
    applied: HashSet<String>,
    recovery: Recovery,
    pub available: bool,
    pub error: String,
}

fn key(device: &str) -> String {
    device.to_ascii_uppercase()
}

impl Nvidia {
    pub fn unavailable(recovery: Recovery, error: &str) -> Nvidia {
        Nvidia {
            lib: null_mut(),
            initialized: false,
            unload: None,
            enum_display: None,
            display_name: None,
            get_dvc: None,
            set_dvc: None,
            get_dvc_ex: None,
            set_dvc_ex: None,
            saved: HashMap::new(),
            applied: HashSet::new(),
            recovery,
            available: false,
            error: error.to_string(),
        }
    }

    pub fn new(recovery: Recovery) -> Nvidia {
        let mut n = Nvidia::unavailable(recovery, "");
        unsafe {
            let name = wide("nvapi64.dll");
            let lib = LoadLibraryExW(name.as_ptr(), null_mut(), LOAD_LIBRARY_SEARCH_SYSTEM32);
            if lib.is_null() {
                n.error = "no NVIDIA driver".into();
                return n;
            }
            n.lib = lib;
            let Some(query) = GetProcAddress(lib, c"nvapi_QueryInterface".as_ptr() as *const u8) else {
                n.error = "NVIDIA driver too old".into();
                return n;
            };
            let query: QueryInterfaceFn = std::mem::transmute(query);
            fn get<T>(query: QueryInterfaceFn, id: u32) -> Option<T> {
                let p = unsafe { query(id) };
                if p.is_null() { None } else { Some(unsafe { std::mem::transmute_copy::<*mut c_void, T>(&p) }) }
            }
            let Some(initialize) = get::<InitializeFn>(query, ID_INITIALIZE) else {
                n.error = "NVIDIA driver too old".into();
                return n;
            };
            let rc = initialize();
            if rc == NVAPI_NVIDIA_DEVICE_NOT_FOUND {
                n.error = "no NVIDIA card".into();
                return n;
            }
            if rc != NVAPI_OK {
                n.error = format!("NVAPI error {}", rc);
                return n;
            }
            n.initialized = true;
            n.unload = get(query, ID_UNLOAD);
            n.enum_display = get(query, ID_ENUM_NVIDIA_DISPLAY_HANDLE);
            n.display_name = get(query, ID_GET_ASSOCIATED_NVIDIA_DISPLAY_NAME);
            n.get_dvc = get(query, ID_GET_DVC_INFO);
            n.set_dvc = get(query, ID_SET_DVC_LEVEL);
            n.get_dvc_ex = get(query, ID_GET_DVC_INFO_EX);
            n.set_dvc_ex = get(query, ID_SET_DVC_LEVEL_EX);
        }
        let can_standard = n.get_dvc.is_some() && n.set_dvc.is_some();
        let can_extended = n.get_dvc_ex.is_some() && n.set_dvc_ex.is_some();
        if n.enum_display.is_none() || n.display_name.is_none() || (!can_standard && !can_extended) {
            n.error = "NVIDIA driver too old".into();
            return n;
        }
        n.available = !n.displays().is_empty();
        if !n.available {
            n.error = "no screen on the NVIDIA card".into();
        }
        n
    }

    /// The NVIDIA displays by their Windows screen name, such as \\.\DISPLAY1, in the driver's order.
    /// Read fresh every time, because the handles change when screens come and go.
    pub fn displays(&self) -> Vec<(String, *mut c_void)> {
        let mut result: Vec<(String, *mut c_void)> = Vec::new();
        let (Some(enum_display), Some(display_name)) = (self.enum_display, self.display_name) else { return result };
        for i in 0..64u32 {
            let mut handle: *mut c_void = null_mut();
            if unsafe { enum_display(i, &mut handle) } != NVAPI_OK {
                break;
            }
            let mut buffer = [0u8; 64];
            if unsafe { display_name(handle, buffer.as_mut_ptr()) } != NVAPI_OK {
                continue;
            }
            let name = from_ansi(&buffer);
            if !name.is_empty() && !result.iter().any(|(n, _)| n.eq_ignore_ascii_case(&name)) {
                result.push((name, handle));
            }
        }
        result
    }

    fn find_handle(&self, device: &str) -> Option<*mut c_void> {
        self.displays().into_iter().find(|(n, _)| n.eq_ignore_ascii_case(device)).map(|(_, h)| h)
    }

    fn read_handle(&self, handle: *mut c_void) -> Option<Levels> {
        if let (Some(get_ex), Some(_)) = (self.get_dvc_ex, self.set_dvc_ex) {
            let mut ex = DvcInfoEx { version: DVC_INFO_EX_VERSION, ..Default::default() };
            if unsafe { get_ex(handle, 0, &mut ex) } == NVAPI_OK && ex.min < ex.max && ex.min <= ex.default && ex.default <= ex.max {
                return Some(Levels { current: ex.current, default: ex.default, min: ex.min, max: ex.max, extended: true });
            }
        }
        if let (Some(get), Some(_)) = (self.get_dvc, self.set_dvc) {
            let mut info = DvcInfo { version: DVC_INFO_VERSION, ..Default::default() };
            if unsafe { get(handle, 0, &mut info) } == NVAPI_OK && info.min < info.max {
                // The older call gives no normal level: its lowest is the driver's normal (50 % in the NVIDIA
                // Control Panel), so it can add colour but not take it away.
                return Some(Levels { current: info.current, default: info.min, min: info.min, max: info.max, extended: false });
            }
        }
        None
    }

    fn write(&self, handle: *mut c_void, levels: Levels, level: i32) -> bool {
        unsafe {
            if levels.extended {
                let Some(set_ex) = self.set_dvc_ex else { return false };
                let mut ex = DvcInfoEx { version: DVC_INFO_EX_VERSION, current: level, min: levels.min, max: levels.max, default: levels.default };
                return set_ex(handle, 0, &mut ex) == NVAPI_OK;
            }
            let Some(set) = self.set_dvc else { return false };
            set(handle, 0, level) == NVAPI_OK
        }
    }

    pub fn read(&self, device: &str) -> Option<Levels> {
        if !self.available {
            return None;
        }
        self.read_handle(self.find_handle(device)?)
    }

    /// Puts a level back, for example one an earlier run left changed.
    pub fn set_level(&self, device: &str, level: i32, extended: bool) -> bool {
        if !self.available {
            return false;
        }
        let Some(handle) = self.find_handle(device) else { return false };
        match self.read_handle(handle) {
            Some(levels) if levels.extended == extended => self.write(handle, levels, level.clamp(levels.min, levels.max)),
            _ => false,
        }
    }

    /// ArcBright's colour setting to the driver's level: 100 = normal, 0 = grey, 200 = the most the driver allows.
    pub fn to_level(value: i32, levels: Levels) -> i32 {
        let (d, min, max) = (levels.default as f64, levels.min as f64, levels.max as f64);
        let level = if value >= 100 {
            d + (value - 100) as f64 / 100.0 * (max - d)
        } else {
            d - (100 - value) as f64 / 100.0 * (d - min)
        };
        (level.round_ties_even() as i32).clamp(levels.min, levels.max)
    }

    /// Sets the digital vibrance of the NVIDIA display that shows this screen.
    pub fn apply(&mut self, device: &str, value: i32) -> bool {
        if !self.available {
            return false;
        }
        let Some(handle) = self.find_handle(device) else { return false };
        let k = key(device);
        let original = match self.saved.get(&k) {
            Some(l) => *l,
            None => {
                let Some(l) = self.read_handle(handle) else { return false };
                self.saved.insert(k.clone(), l);
                l
            }
        };
        let wanted = Nvidia::to_level(value, original);
        if wanted == original.current && !self.applied.contains(&k) {
            return true;
        }
        self.recovery.save_vibrance(device, original.current, original.extended);
        if self.write(handle, original, wanted) {
            self.applied.insert(k);
            return true;
        }
        false
    }

    pub fn restore_all(&mut self) {
        if !self.applied.is_empty() {
            let displays = self.displays();
            for device in self.applied.iter() {
                let original = self.saved.get(device).copied();
                let handle = displays.iter().find(|(n, _)| n.eq_ignore_ascii_case(device)).map(|(_, h)| *h);
                if let (Some(original), Some(handle)) = (original, handle) {
                    if self.write(handle, original, original.current) {
                        self.recovery.clear_vibrance(device);
                    }
                }
                // If it could not be put back, the file stays and the next start restores it.
            }
        }
        self.applied.clear();
        self.saved.clear();
    }

    /// One line per NVIDIA display, for --diag.
    pub fn describe(&self) -> Vec<String> {
        let mut lines = Vec::new();
        for (name, handle) in self.displays() {
            let mut line = name.clone();
            if let Some(get) = self.get_dvc {
                let mut info = DvcInfo { version: DVC_INFO_VERSION, ..Default::default() };
                let rc = unsafe { get(handle, 0, &mut info) };
                line.push_str(&format!(" | standard rc={} current={} range={}..{}", rc, info.current, info.min, info.max));
            }
            if let Some(get_ex) = self.get_dvc_ex {
                let mut ex = DvcInfoEx { version: DVC_INFO_EX_VERSION, ..Default::default() };
                let rc = unsafe { get_ex(handle, 0, &mut ex) };
                line.push_str(&format!(" | extended rc={} current={} default={} range={}..{}", rc, ex.current, ex.default, ex.min, ex.max));
            }
            lines.push(line);
        }
        lines
    }
}

impl Drop for Nvidia {
    fn drop(&mut self) {
        unsafe {
            if self.initialized {
                if let Some(unload) = self.unload {
                    unload();
                }
                self.initialized = false;
                self.available = false;
            }
            if !self.lib.is_null() {
                FreeLibrary(self.lib);
            }
        }
    }
}
