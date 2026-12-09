// Small helpers used everywhere: UTF-16 strings, the data folder, text files, comparisons and the two languages.

use std::cmp::Ordering;
use std::ffi::OsString;
use std::os::windows::ffi::OsStringExt;
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering as AtomicOrdering};

use windows_sys::Win32::Globalization::{CompareStringEx, CompareStringOrdinal, GetUserDefaultLocaleName, GetUserDefaultUILanguage, NORM_IGNORECASE};
use windows_sys::Win32::System::Com::CoTaskMemFree;
use windows_sys::Win32::System::LibraryLoader::GetModuleFileNameW;
use windows_sys::Win32::UI::Shell::{FOLDERID_RoamingAppData, SHGetKnownFolderPath};

/// NUL-terminated UTF-16 for Win32 calls.
pub fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Text from a UTF-16 buffer, up to the first NUL.
pub fn from_wide(buf: &[u16]) -> String {
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..end])
}

/// Text from an ANSI buffer (driver strings), up to the first NUL.
pub fn from_ansi(buf: &[u8]) -> String {
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf8_lossy(&buf[..end]).into_owned()
}

pub fn exe_path() -> String {
    let mut buf = [0u16; 1024];
    let n = unsafe { GetModuleFileNameW(null_mut(), buf.as_mut_ptr(), buf.len() as u32) } as usize;
    String::from_utf16_lossy(&buf[..n])
}

// ---- Data folder: %APPDATA%\ArcBright, or the --data folder (tests) ----

static FOLDER: OnceLock<PathBuf> = OnceLock::new();

pub fn use_folder(folder: &Path) {
    let full = std::path::absolute(folder).unwrap_or_else(|_| folder.to_path_buf());
    let _ = FOLDER.set(full);
}

fn roaming_appdata() -> PathBuf {
    unsafe {
        let mut p: *mut u16 = null_mut();
        let hr = SHGetKnownFolderPath(&FOLDERID_RoamingAppData, 0, null_mut(), &mut p);
        let path = if hr >= 0 && !p.is_null() {
            let mut n = 0;
            while *p.add(n) != 0 {
                n += 1;
            }
            PathBuf::from(OsString::from_wide(std::slice::from_raw_parts(p, n)))
        } else {
            PathBuf::from(std::env::var_os("APPDATA").unwrap_or_default())
        };
        if !p.is_null() {
            CoTaskMemFree(p as _);
        }
        path
    }
}

pub fn folder() -> PathBuf {
    FOLDER.get_or_init(|| roaming_appdata().join("ArcBright")).clone()
}

// ---- Text files: UTF-8 with a BOM and CRLF, like the C# version wrote them ----

pub fn read_text(path: &Path) -> std::io::Result<String> {
    let bytes = std::fs::read(path)?;
    let body = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF][..]).unwrap_or(&bytes);
    Ok(String::from_utf8_lossy(body).into_owned())
}

pub fn text_bytes(text: &str) -> Vec<u8> {
    let mut bytes = vec![0xEF, 0xBB, 0xBF];
    bytes.extend_from_slice(text.as_bytes());
    bytes
}

// ---- Comparisons the way Windows (and .NET) does them ----

/// Same text, ignoring case, character by character (.NET OrdinalIgnoreCase).
pub fn same_text(a: &str, b: &str) -> bool {
    let (wa, wb): (Vec<u16>, Vec<u16>) = (a.encode_utf16().collect(), b.encode_utf16().collect());
    if wa.len() != wb.len() {
        return false;
    }
    if wa.is_empty() {
        return true;
    }
    unsafe { CompareStringOrdinal(wa.as_ptr(), wa.len() as i32, wb.as_ptr(), wb.len() as i32, 1) == 2 }
}

/// Order for lists people read: the user's language, case ignored.
pub fn compare_for_people(a: &str, b: &str) -> Ordering {
    let (wa, wb): (Vec<u16>, Vec<u16>) = (a.encode_utf16().collect(), b.encode_utf16().collect());
    let r = unsafe { CompareStringEx(null(), NORM_IGNORECASE, wa.as_ptr(), wa.len() as i32, wb.as_ptr(), wb.len() as i32, null(), null(), 0) };
    match r {
        1 => Ordering::Less,
        3 => Ordering::Greater,
        2 => Ordering::Equal,
        _ => a.to_lowercase().cmp(&b.to_lowercase()),
    }
}

// ---- Language: Romanian when Windows is Romanian, else English; the setting wins ----

static ROMANIAN: AtomicBool = AtomicBool::new(false);

pub fn init_lang(setting: &str) {
    let ro = match setting {
        "ro" => true,
        "en" => false,
        _ => windows_is_romanian(),
    };
    ROMANIAN.store(ro, AtomicOrdering::Relaxed);
}

pub fn romanian() -> bool {
    ROMANIAN.load(AtomicOrdering::Relaxed)
}

pub fn set_romanian(on: bool) {
    ROMANIAN.store(on, AtomicOrdering::Relaxed);
}

/// English or Romanian text, by the current language.
pub fn t(english: &'static str, romanian_text: &'static str) -> &'static str {
    if romanian() { romanian_text } else { english }
}

fn windows_is_romanian() -> bool {
    const LANG_ROMANIAN: u16 = 0x18;
    unsafe {
        if GetUserDefaultUILanguage() & 0x3ff == LANG_ROMANIAN {
            return true;
        }
        let mut buf = [0u16; 85];
        GetUserDefaultLocaleName(buf.as_mut_ptr(), buf.len() as i32) > 0 && from_wide(&buf).to_ascii_lowercase().starts_with("ro")
    }
}
