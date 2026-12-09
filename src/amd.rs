// Colour saturation through the AMD display library (atiadlxx.dll, installed with every Radeon driver).
// It is the same setting as Saturation under Custom Color in AMD Software: Adrenalin Edition.

use std::collections::{HashMap, HashSet};
use std::ffi::c_void;
use std::ptr::null_mut;

use windows_sys::Win32::Foundation::{FreeLibrary, HMODULE, LocalFree};
use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW};
use windows_sys::Win32::System::Memory::{LMEM_FIXED, LMEM_ZEROINIT, LocalAlloc};

use crate::recovery::Recovery;
use crate::util::{from_ansi, same_text, wide};

const ADL_OK: i32 = 0;
const ADL_DISPLAY_COLOR_SATURATION: i32 = 1 << 2;
const DISPLAY_CONNECTED: i32 = 0x1;
const DISPLAY_MAPPED: i32 = 0x2;

#[repr(C)]
struct AdapterInfo {
    size: i32,
    adapter_index: i32,
    udid: [u8; 256],
    bus_number: i32,
    device_number: i32,
    function_number: i32,
    vendor_id: i32,
    adapter_name: [u8; 256],
    display_name: [u8; 256],
    present: i32,
    exist: i32,
    driver_path: [u8; 256],
    driver_path_ext: [u8; 256],
    pnp_string: [u8; 256],
    os_display_index: i32,
}

#[repr(C)]
struct DisplayInfo {
    logical_index: i32,
    physical_index: i32,
    logical_adapter_index: i32,
    physical_adapter_index: i32,
    controller_index: i32,
    display_name: [u8; 256],
    manufacturer_name: [u8; 256],
    display_type: i32,
    output_type: i32,
    connector: i32,
    info_mask: i32,
    info_value: i32,
}

type MallocCallback = unsafe extern "system" fn(i32) -> *mut c_void;
type CreateFn = unsafe extern "C" fn(MallocCallback, i32, *mut *mut c_void) -> i32;
type DestroyFn = unsafe extern "C" fn(*mut c_void) -> i32;
type NumberOfAdaptersFn = unsafe extern "C" fn(*mut c_void, *mut i32) -> i32;
type AdapterInfoFn = unsafe extern "C" fn(*mut c_void, *mut AdapterInfo, i32) -> i32;
type DisplayInfoFn = unsafe extern "C" fn(*mut c_void, i32, *mut i32, *mut *mut DisplayInfo, i32) -> i32;
type ColorGetFn = unsafe extern "C" fn(*mut c_void, i32, i32, i32, *mut i32, *mut i32, *mut i32, *mut i32, *mut i32) -> i32;
type ColorSetFn = unsafe extern "C" fn(*mut c_void, i32, i32, i32, i32) -> i32;

/// ADL allocates the lists it returns through this; they are freed with LocalFree.
unsafe extern "system" fn adl_malloc(size: i32) -> *mut c_void {
    unsafe { LocalAlloc(LMEM_FIXED | LMEM_ZEROINIT, size.max(0) as usize) as *mut c_void }
}

struct Fns {
    destroy: DestroyFn,
    number_of_adapters: NumberOfAdaptersFn,
    adapter_info: AdapterInfoFn,
    display_info: DisplayInfoFn,
    color_get: ColorGetFn,
    color_set: ColorSetFn,
}

#[derive(Clone)]
pub struct Adapter {
    pub index: i32,
    pub name: String,
    pub display_name: String,
    pub vendor_id: i32,
    pub os_display_index: i32,
}

#[derive(Clone, Debug)]
pub struct Target {
    pub adapter: i32,
    pub display: i32,
    pub name: String,
}

#[derive(Clone, Copy)]
struct Saved {
    original: i32,
    min: i32,
    max: i32,
}

pub struct Levels {
    pub current: i32,
    pub default: i32,
    pub min: i32,
    pub max: i32,
}

pub struct Amd {
    lib: HMODULE,
    context: *mut c_void,
    fns: Option<Fns>,
    adapters: Vec<Adapter>,
    saved: HashMap<(i32, i32), Saved>,
    applied: HashMap<(i32, i32), Target>,
    recovery: Recovery,
    pub available: bool,
    pub error: String,
}

unsafe fn function<T>(lib: HMODULE, name: &str) -> Option<T> {
    let cname: Vec<u8> = name.bytes().chain(std::iter::once(0)).collect();
    let p = unsafe { GetProcAddress(lib, cname.as_ptr()) }?;
    Some(unsafe { std::mem::transmute_copy::<_, T>(&p) })
}

impl Amd {
    pub fn unavailable(recovery: Recovery, error: &str) -> Amd {
        Amd {
            lib: null_mut(),
            context: null_mut(),
            fns: None,
            adapters: Vec::new(),
            saved: HashMap::new(),
            applied: HashMap::new(),
            recovery,
            available: false,
            error: error.to_string(),
        }
    }

    pub fn new(recovery: Recovery) -> Amd {
        let mut amd = Amd::unavailable(recovery, "");
        unsafe {
            let name = wide("atiadlxx.dll");
            let lib = LoadLibraryExW(name.as_ptr(), null_mut(), LOAD_LIBRARY_SEARCH_SYSTEM32);
            if lib.is_null() {
                amd.error = "no AMD driver".into();
                return amd;
            }
            amd.lib = lib;
            let create: Option<CreateFn> = function(lib, "ADL2_Main_Control_Create");
            let fns = (|| {
                Some(Fns {
                    destroy: function(lib, "ADL2_Main_Control_Destroy")?,
                    number_of_adapters: function(lib, "ADL2_Adapter_NumberOfAdapters_Get")?,
                    adapter_info: function(lib, "ADL2_Adapter_AdapterInfo_Get")?,
                    display_info: function(lib, "ADL2_Display_DisplayInfo_Get")?,
                    color_get: function(lib, "ADL2_Display_Color_Get")?,
                    color_set: function(lib, "ADL2_Display_Color_Set")?,
                })
            })();
            let (Some(create), Some(fns)) = (create, fns) else {
                amd.error = "AMD driver too old".into();
                return amd;
            };
            let rc = create(adl_malloc, 1, &mut amd.context);
            if rc != ADL_OK {
                amd.error = format!("ADL error {}", rc);
                amd.context = null_mut();
                return amd;
            }
            amd.fns = Some(fns);
        }
        amd.load_adapters();
        amd.available = !amd.adapters.is_empty();
        if !amd.available {
            amd.error = "no AMD display".into();
        }
        amd
    }

    fn load_adapters(&mut self) {
        self.adapters.clear();
        let Some(f) = &self.fns else { return };
        unsafe {
            let mut count = 0;
            if (f.number_of_adapters)(self.context, &mut count) != ADL_OK || count <= 0 {
                return;
            }
            let size = std::mem::size_of::<AdapterInfo>();
            let mut buffer: Vec<u8> = vec![0; size * count as usize];
            if (f.adapter_info)(self.context, buffer.as_mut_ptr() as *mut AdapterInfo, (size * count as usize) as i32) != ADL_OK {
                return;
            }
            for i in 0..count as usize {
                let info = &*(buffer.as_ptr().add(i * size) as *const AdapterInfo);
                if info.present != 0 {
                    self.adapters.push(Adapter {
                        index: info.adapter_index,
                        name: from_ansi(&info.adapter_name),
                        display_name: from_ansi(&info.display_name),
                        vendor_id: info.vendor_id,
                        os_display_index: info.os_display_index,
                    });
                }
            }
        }
    }

    /// The AMD displays that show the given Windows screen, such as \\.\DISPLAY1.
    pub fn find_targets(&mut self, device: &str) -> Vec<Target> {
        let mut result = self.find_targets_once(device);
        if result.is_empty() && self.available {
            // Screens come and go; read the adapters again before giving up.
            self.load_adapters();
            result = self.find_targets_once(device);
        }
        result
    }

    fn find_targets_once(&self, device: &str) -> Vec<Target> {
        let mut result = Vec::new();
        let Some(f) = &self.fns else { return result };
        let mut seen = HashSet::new();
        for adapter in &self.adapters {
            if !same_text(&adapter.display_name, device) {
                continue;
            }
            unsafe {
                let mut count = 0;
                let mut buffer: *mut DisplayInfo = null_mut();
                if (f.display_info)(self.context, adapter.index, &mut count, &mut buffer, 0) != ADL_OK {
                    continue;
                }
                for i in 0..count.max(0) as usize {
                    if buffer.is_null() {
                        break;
                    }
                    let info = &*buffer.add(i);
                    let live = info.info_value & (DISPLAY_CONNECTED | DISPLAY_MAPPED) == DISPLAY_CONNECTED | DISPLAY_MAPPED;
                    if !live || info.logical_adapter_index != adapter.index {
                        continue;
                    }
                    if seen.insert((info.logical_adapter_index, info.logical_index)) {
                        result.push(Target { adapter: info.logical_adapter_index, display: info.logical_index, name: from_ansi(&info.display_name) });
                    }
                }
                if !buffer.is_null() {
                    LocalFree(buffer as _);
                }
            }
        }
        result
    }

    pub fn get(&self, adapter: i32, display: i32) -> Option<Levels> {
        let f = self.fns.as_ref()?;
        let (mut current, mut default, mut min, mut max, mut step) = (0, 0, 0, 0, 0);
        let rc = unsafe {
            (f.color_get)(self.context, adapter, display, ADL_DISPLAY_COLOR_SATURATION, &mut current, &mut default, &mut min, &mut max, &mut step)
        };
        (rc == ADL_OK).then_some(Levels { current, default, min, max })
    }

    pub fn set_raw(&self, adapter: i32, display: i32, value: i32) -> bool {
        let Some(f) = &self.fns else { return false };
        unsafe { (f.color_set)(self.context, adapter, display, ADL_DISPLAY_COLOR_SATURATION, value) == ADL_OK }
    }

    /// Sets the saturation on every AMD display that shows this screen.
    pub fn apply(&mut self, device: &str, value: i32) -> bool {
        if !self.available {
            return false;
        }
        let mut any = false;
        for t in self.find_targets(device) {
            let key = (t.adapter, t.display);
            let s = match self.saved.get(&key) {
                Some(s) => *s,
                None => {
                    let Some(l) = self.get(t.adapter, t.display) else { continue };
                    let s = Saved { original: l.current, min: l.min, max: l.max };
                    self.saved.insert(key, s);
                    s
                }
            };
            let wanted = value.min(s.max).max(s.min);
            if wanted == s.original && !self.applied.contains_key(&key) {
                any = true;
                continue;
            }
            self.recovery.save_saturation(t.adapter, t.display, s.original);
            if self.set_raw(t.adapter, t.display, wanted) {
                self.applied.insert(key, t);
                any = true;
            }
        }
        any
    }

    pub fn restore_all(&mut self) {
        let applied: Vec<((i32, i32), Target)> = self.applied.drain().collect();
        for (key, t) in applied {
            if let Some(s) = self.saved.get(&key) {
                self.set_raw(t.adapter, t.display, s.original);
            }
            self.recovery.clear_saturation(t.adapter, t.display);
        }
        self.saved.clear();
    }

    pub fn adapters(&self) -> &[Adapter] {
        &self.adapters
    }
}

impl Drop for Amd {
    fn drop(&mut self) {
        unsafe {
            if let (Some(f), false) = (&self.fns, self.context.is_null()) {
                (f.destroy)(self.context);
            }
            self.context = null_mut();
            if !self.lib.is_null() {
                FreeLibrary(self.lib);
            }
        }
    }
}
