// The window, tray icon, hotkey and settings. Plain Win32 controls, laid out by hand for the screen's DPI.

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::ptr::{null, null_mut};

use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Registry::*;
use windows_sys::Win32::System::Threading::{GetCurrentProcessId, WaitForSingleObject};
use windows_sys::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook, UnhookWinEvent};
use windows_sys::Win32::System::SystemServices::{SS_CENTERIMAGE, SS_LEFT, SS_NOPREFIX, SS_NOTIFY, SS_RIGHT};
use windows_sys::Win32::UI::Controls::*;
use windows_sys::Win32::UI::HiDpi::{AdjustWindowRectExForDpi, GetDpiForWindow, GetSystemMetricsForDpi, SystemParametersInfoForDpi};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{EnableWindow, MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, RegisterHotKey, UnregisterHotKey};
use windows_sys::Win32::UI::Shell::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

use crate::engine::{self, Engine, State};
use crate::namedlg;
use crate::profiles::{self, Profile, Profiles};
use crate::settings::{self, Colours, Settings};
use crate::util::{self, t, wide};

pub const WM_APP_TRAY: u32 = WM_APP + 1;
pub const TBM_GETPOS: u32 = WM_USER; // missing from windows-sys
const HOTKEY_ID: i32 = 0xA7B;
const TIMER_TICK: usize = 1;
const TIMER_PICK: usize = 2;
const TIMER_SAVE: usize = 3;
const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const RUN_VALUE: &str = "ArcBright";
const REPO_URL: &str = "https://github.com/Rosan-Adrian/ArcBright";
const ICM_KEY: &str = r"SOFTWARE\Microsoft\Windows NT\CurrentVersion\ICM";

const GREEN: u32 = rgb(26, 127, 55);
const BLUE: u32 = rgb(9, 105, 218);
const GRAY: u32 = rgb(89, 99, 110);
const AMBER: u32 = rgb(154, 103, 0);
pub const RED: u32 = rgb(207, 34, 46);

pub const fn rgb(r: u8, g: u8, b: u8) -> u32 {
    r as u32 | (g as u32) << 8 | (b as u32) << 16
}

// Control ids.
pub const ID_TITLE: i32 = 100;
pub const ID_SUBTITLE: i32 = 101;
pub const ID_STATUS: i32 = 102;
pub const ID_DETAIL: i32 = 103;
pub const ID_ENABLED: i32 = 104;
pub const ID_PREVIEW: i32 = 105;
pub const ID_CAPTION: i32 = 110; // +0..3
pub const ID_BAR: i32 = 120; // +0..3
pub const ID_VALUE: i32 = 130; // +0..3
pub const ID_COLOUR_NOTE: i32 = 140;
pub const ID_PRESETS_LABEL: i32 = 141;
pub const ID_PRESET: i32 = 150; // +0..3
pub const ID_PROFILES_LABEL: i32 = 160;
pub const ID_PROFILES: i32 = 161;
pub const ID_SAVE: i32 = 162;
pub const ID_RENAME: i32 = 163;
pub const ID_DELETE: i32 = 164;
pub const ID_GAME_LABEL: i32 = 170;
pub const ID_TARGETS: i32 = 171;
pub const ID_PICK: i32 = 172;
pub const ID_RANGE: i32 = 180;
pub const ID_UNLOCK: i32 = 181;
pub const ID_AUTOSTART: i32 = 190;
pub const ID_LANGUAGE: i32 = 191;
pub const ID_REPO: i32 = 192;

const CMD_SHOW: usize = 1;
const CMD_ENABLED: usize = 2;
const CMD_EXIT: usize = 3;

// Lower contrast keeps the bright parts from burning out while gamma lifts the shadows.
const PRESETS: [Colours; 4] = [
    Colours { brightness: 0, contrast: 100, gamma: 100, saturation: 100 },
    Colours { brightness: 5, contrast: 90, gamma: 160, saturation: 120 },
    Colours { brightness: 0, contrast: 85, gamma: 200, saturation: 130 },
    Colours { brightness: 5, contrast: 85, gamma: 200, saturation: 150 },
];

const SLIDER_RANGES: [(i32, i32); 4] = [
    (settings::BRIGHTNESS_MIN, settings::BRIGHTNESS_MAX),
    (settings::CONTRAST_MIN, settings::CONTRAST_MAX),
    (settings::GAMMA_MIN, settings::GAMMA_MAX),
    (settings::SATURATION_MIN, settings::SATURATION_MAX),
];

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// The real program.
    Normal { start_hidden: bool },
    /// Tests: never shown, no tray icon, hotkey, foreground hook or autostart change.
    Hidden,
    /// Pictures for the README: shown far off screen, never activated.
    Offscreen,
}

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
    static STATUS_COLOR: Cell<u32> = const { Cell::new(GRAY) };
    static TASKBAR_CREATED: Cell<u32> = const { Cell::new(0) };
    /// Tests answer the yes/no questions and collect the messages instead of showing them.
    pub static TEST_ANSWERS: RefCell<Option<VecDeque<bool>>> = const { RefCell::new(None) };
    pub static TEST_MESSAGES: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
}

pub fn with_app<R>(f: impl FnOnce(&mut App) -> R) -> Option<R> {
    APP.with(|a| match a.try_borrow_mut() {
        Ok(mut g) => g.as_mut().map(f),
        Err(_) => None,
    })
}

pub fn take_app() -> Option<App> {
    APP.with(|a| a.borrow_mut().take())
}

pub struct App {
    pub hwnd: HWND,
    pub settings: Settings,
    pub engine: Engine,
    pub profiles: Profiles,
    pub mode: Mode,
    dpi: u32,
    font: HFONT,
    title_font: HFONT,
    status_font: HFONT,
    tips: HWND,
    hotkey_ok: bool,
    hook: HWINEVENTHOOK,
    pick_countdown: i32,
    pub last_profile_name: String,
    status_text: String,
    detail_text: String,
    detail_height: i32,
    tray_added: bool,
    tray_tip: String,
    exiting: bool,
    shown_once: bool,
}

// ---- Small Win32 helpers ----

fn k(v: i32, dpi: u32) -> i32 {
    (v as f32 * dpi as f32 / 96.0).round() as i32
}

pub fn item(hwnd: HWND, id: i32) -> HWND {
    unsafe { GetDlgItem(hwnd, id) }
}

pub fn send(h: HWND, msg: u32, wp: usize, lp: isize) -> isize {
    unsafe { SendMessageW(h, msg, wp, lp) }
}

pub fn set_text(h: HWND, text: &str) {
    let w = wide(text);
    unsafe {
        SetWindowTextW(h, w.as_ptr());
    }
}

pub fn get_text(h: HWND) -> String {
    unsafe {
        let n = GetWindowTextLengthW(h);
        let mut buf = vec![0u16; n as usize + 1];
        let got = GetWindowTextW(h, buf.as_mut_ptr(), buf.len() as i32);
        String::from_utf16_lossy(&buf[..got.max(0) as usize])
    }
}

fn place(h: HWND, x: i32, y: i32, w: i32, height: i32) {
    unsafe {
        MoveWindow(h, x, y, w, height, 1);
    }
}

fn show(h: HWND, visible: bool) {
    unsafe {
        ShowWindow(h, if visible { SW_SHOWNA } else { SW_HIDE });
    }
}

fn enable(h: HWND, on: bool) {
    unsafe {
        EnableWindow(h, on as i32);
    }
}

pub fn measure(hwnd: HWND, font: HFONT, text: &str, wrap: i32) -> (i32, i32) {
    let mut w: Vec<u16> = text.encode_utf16().collect();
    if w.is_empty() {
        w.push(' ' as u16);
    }
    unsafe {
        let dc = GetDC(hwnd);
        let old = SelectObject(dc, font as _);
        let mut r = RECT { left: 0, top: 0, right: wrap.max(0), bottom: 0 };
        let flags = DT_CALCRECT | DT_NOPREFIX | if wrap > 0 { DT_WORDBREAK } else { DT_SINGLELINE };
        DrawTextW(dc, w.as_mut_ptr(), w.len() as i32, &mut r, flags);
        SelectObject(dc, old);
        ReleaseDC(hwnd, dc);
        (r.right - r.left, r.bottom - r.top)
    }
}

/// The system's message font (Segoe UI 9 pt) at this DPI, optionally bigger and semibold.
pub fn make_font(dpi: u32, points: Option<i32>, weight: i32) -> HFONT {
    unsafe {
        let mut ncm: NONCLIENTMETRICSW = std::mem::zeroed();
        ncm.cbSize = std::mem::size_of::<NONCLIENTMETRICSW>() as u32;
        SystemParametersInfoForDpi(SPI_GETNONCLIENTMETRICS, ncm.cbSize, &mut ncm as *mut _ as *mut _, 0, dpi);
        let mut lf = ncm.lfMessageFont;
        if let Some(p) = points {
            lf.lfHeight = -((p as f32 * dpi as f32 / 72.0).round() as i32);
        }
        lf.lfWeight = weight;
        CreateFontIndirectW(&lf)
    }
}

pub fn message(hwnd: HWND, text: &str, icon: MESSAGEBOX_STYLE) {
    if TEST_ANSWERS.with(|a| a.borrow().is_some()) {
        TEST_MESSAGES.with(|m| m.borrow_mut().push(text.to_string()));
        return;
    }
    let w = wide(text);
    let title = wide("ArcBright");
    unsafe {
        MessageBoxW(hwnd, w.as_ptr(), title.as_ptr(), MB_OK | icon);
    }
}

pub fn ask(hwnd: HWND, text: &str) -> bool {
    if let Some(answer) = TEST_ANSWERS.with(|a| a.borrow_mut().as_mut().map(|q| q.pop_front().unwrap_or(false))) {
        TEST_MESSAGES.with(|m| m.borrow_mut().push(text.to_string()));
        return answer;
    }
    let w = wide(text);
    let title = wide("ArcBright");
    unsafe { MessageBoxW(hwnd, w.as_ptr(), title.as_ptr(), MB_YESNO | MB_ICONQUESTION) == IDYES }
}

/// "{0}" in a translated text, filled in.
pub fn fill(template: &str, value: &str) -> String {
    template.replace("{0}", value)
}

fn format_value(index: usize, v: i32) -> String {
    match index {
        0 => if v > 0 { format!("+{}", v) } else { v.to_string() },
        2 => format!("{:.2}", v as f64 / 100.0),
        _ => format!("{} %", v),
    }
}

fn colours_get(c: &Colours, index: usize) -> i32 {
    [c.brightness, c.contrast, c.gamma, c.saturation][index]
}

fn colours_set(c: &mut Colours, index: usize, v: i32) {
    match index {
        0 => c.brightness = v,
        1 => c.contrast = v,
        2 => c.gamma = v,
        _ => c.saturation = v,
    }
}

// ---- Registry: autostart and the full gamma range ----

fn reg_string(root: HKEY, key: &str, value: &str) -> Option<String> {
    let (key, value) = (wide(key), wide(value));
    unsafe {
        let mut size = 0u32;
        if RegGetValueW(root, key.as_ptr(), value.as_ptr(), RRF_RT_REG_SZ, null_mut(), null_mut(), &mut size) != 0 {
            return None;
        }
        let mut buf = vec![0u16; size as usize / 2 + 1];
        let mut size2 = (buf.len() * 2) as u32;
        if RegGetValueW(root, key.as_ptr(), value.as_ptr(), RRF_RT_REG_SZ, null_mut(), buf.as_mut_ptr() as _, &mut size2) != 0 {
            return None;
        }
        Some(util::from_wide(&buf))
    }
}

pub fn is_autostart() -> bool {
    reg_string(HKEY_CURRENT_USER, RUN_KEY, RUN_VALUE).is_some()
}

pub fn set_autostart(on: bool) -> Result<(), String> {
    let (key, value) = (wide(RUN_KEY), wide(RUN_VALUE));
    let r = unsafe {
        if on {
            let data = wide(&format!("\"{}\" --tray", util::exe_path()));
            RegSetKeyValueW(HKEY_CURRENT_USER, key.as_ptr(), value.as_ptr(), REG_SZ, data.as_ptr() as *const _, (data.len() * 2) as u32)
        } else {
            RegDeleteKeyValueW(HKEY_CURRENT_USER, key.as_ptr(), value.as_ptr())
        }
    };
    if r == 0 || (!on && r == ERROR_FILE_NOT_FOUND) { Ok(()) } else { Err(format!("Registry error {}", r)) }
}

/// GdiIcmGammaRange under HKLM: "256" when the full range is unlocked.
pub fn gamma_range_value() -> String {
    let (key, value) = (wide(ICM_KEY), wide("GdiIcmGammaRange"));
    unsafe {
        let mut dword = 0u32;
        let mut size = 4u32;
        let r = RegGetValueW(HKEY_LOCAL_MACHINE, key.as_ptr(), value.as_ptr(), RRF_RT_REG_DWORD, null_mut(), &mut dword as *mut u32 as _, &mut size);
        if r == 0 {
            return dword.to_string();
        }
        if r == ERROR_FILE_NOT_FOUND {
            return "not set".to_string();
        }
        if let Some(s) = reg_string(HKEY_LOCAL_MACHINE, ICM_KEY, "GdiIcmGammaRange") {
            return s;
        }
        format!("unreadable (error {})", r)
    }
}

// ---- Creating the window ----

/// The sun icon from the EXE (put there by stamp), at the size Windows uses for this DPI.
fn load_icon(small: bool) -> HICON {
    unsafe {
        let dpi = windows_sys::Win32::UI::HiDpi::GetDpiForSystem();
        let (cx, cy) = if small { (SM_CXSMICON, SM_CYSMICON) } else { (SM_CXICON, SM_CYICON) };
        let icon = LoadImageW(GetModuleHandleW(null()), 1 as _, IMAGE_ICON, GetSystemMetricsForDpi(cx, dpi), GetSystemMetricsForDpi(cy, dpi), LR_DEFAULTCOLOR);
        if icon.is_null() { LoadIconW(null_mut(), IDI_APPLICATION) } else { icon as HICON }
    }
}

pub fn create(settings: Settings, engine: Engine, mode: Mode) -> HWND {
    unsafe {
        let hinst = GetModuleHandleW(null());
        let icc = INITCOMMONCONTROLSEX { dwSize: std::mem::size_of::<INITCOMMONCONTROLSEX>() as u32, dwICC: ICC_WIN95_CLASSES | ICC_BAR_CLASSES | ICC_LINK_CLASS | ICC_STANDARD_CLASSES };
        InitCommonControlsEx(&icc);
        let class = wide("ArcBrightWindow");
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(wndproc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: hinst,
            hIcon: load_icon(false),
            hCursor: LoadCursorW(null_mut(), IDC_ARROW),
            hbrBackground: (COLOR_WINDOW + 1) as usize as HBRUSH,
            lpszMenuName: null(),
            lpszClassName: class.as_ptr(),
            hIconSm: load_icon(true),
        };
        RegisterClassExW(&wc);
        TASKBAR_CREATED.with(|c| c.set(RegisterWindowMessageW(wide("TaskbarCreated").as_ptr())));

        let title = wide("ArcBright");
        // For pictures: owned by a hidden window, so it gets the normal title bar but no taskbar button.
        let owner = if mode == Mode::Offscreen {
            CreateWindowExW(0, wide("STATIC").as_ptr(), null(), WS_POPUP, 0, 0, 0, 0, null_mut(), null_mut(), hinst, null())
        } else {
            null_mut()
        };
        let hwnd = CreateWindowExW(WS_EX_CONTROLPARENT, class.as_ptr(), title.as_ptr(), window_style(), 0, 0, 100, 100, owner, null_mut(), hinst, null());
        if hwnd.is_null() {
            return hwnd;
        }
        let dpi = GetDpiForWindow(hwnd).max(96);

        let add = |class: &str, style: u32, ex: u32, id: i32| -> HWND {
            let c = wide(class);
            let empty = wide("");
            CreateWindowExW(ex, c.as_ptr(), empty.as_ptr(), WS_CHILD | WS_VISIBLE | style, 0, 0, 10, 10, hwnd, id as usize as HMENU, hinst, null())
        };
        let label = SS_LEFT | SS_NOPREFIX;
        let line = SS_LEFT | SS_NOPREFIX | SS_CENTERIMAGE;
        add("STATIC", line, 0, ID_TITLE);
        add("STATIC", line, 0, ID_SUBTITLE);
        add("STATIC", line, 0, ID_STATUS);
        add("STATIC", label, 0, ID_DETAIL);
        add("BUTTON", BS_AUTOCHECKBOX as u32 | WS_TABSTOP | WS_GROUP, 0, ID_ENABLED);
        add("BUTTON", BS_AUTOCHECKBOX as u32 | WS_TABSTOP, 0, ID_PREVIEW);
        for i in 0..4 {
            add("STATIC", line | SS_NOTIFY, 0, ID_CAPTION + i);
            let bar = add("msctls_trackbar32", TBS_HORZ | TBS_NOTICKS | WS_TABSTOP, 0, ID_BAR + i);
            let (min, max) = SLIDER_RANGES[i as usize];
            send(bar, TBM_SETRANGEMIN, 0, min as isize);
            send(bar, TBM_SETRANGEMAX, 1, max as isize);
            send(bar, TBM_SETLINESIZE, 0, 1);
            send(bar, TBM_SETPAGESIZE, 0, 5);
            add("STATIC", SS_RIGHT | SS_NOPREFIX | SS_CENTERIMAGE, 0, ID_VALUE + i);
        }
        add("STATIC", label, 0, ID_COLOUR_NOTE);
        add("STATIC", line, 0, ID_PRESETS_LABEL);
        for i in 0..4 {
            add("BUTTON", BS_PUSHBUTTON as u32 | WS_TABSTOP, 0, ID_PRESET + i);
        }
        add("STATIC", line, 0, ID_PROFILES_LABEL);
        add("COMBOBOX", CBS_DROPDOWNLIST as u32 | WS_VSCROLL | WS_TABSTOP, 0, ID_PROFILES);
        add("BUTTON", BS_PUSHBUTTON as u32 | WS_TABSTOP, 0, ID_SAVE);
        add("BUTTON", BS_PUSHBUTTON as u32 | WS_TABSTOP, 0, ID_RENAME);
        add("BUTTON", BS_PUSHBUTTON as u32 | WS_TABSTOP, 0, ID_DELETE);
        add("STATIC", line, 0, ID_GAME_LABEL);
        let targets = add("EDIT", ES_AUTOHSCROLL as u32 | WS_TABSTOP, WS_EX_CLIENTEDGE, ID_TARGETS);
        add("BUTTON", BS_PUSHBUTTON as u32 | WS_TABSTOP, 0, ID_PICK);
        add("STATIC", line, 0, ID_RANGE);
        add("BUTTON", BS_PUSHBUTTON as u32 | WS_TABSTOP, 0, ID_UNLOCK);
        add("BUTTON", BS_AUTOCHECKBOX as u32 | WS_TABSTOP, 0, ID_AUTOSTART);
        add("SysLink", LWS_TRANSPARENT as u32 | WS_TABSTOP, 0, ID_LANGUAGE);
        add("SysLink", LWS_TRANSPARENT as u32 | WS_TABSTOP, 0, ID_REPO);

        let tips = CreateWindowExW(WS_EX_TOPMOST, wide("tooltips_class32").as_ptr(), null(), WS_POPUP | TTS_ALWAYSTIP | TTS_NOPREFIX, 0, 0, 0, 0, hwnd, null_mut(), hinst, null());

        let mut app = App {
            hwnd,
            settings,
            engine,
            profiles: Profiles::load(),
            mode,
            dpi,
            font: null_mut(),
            title_font: null_mut(),
            status_font: null_mut(),
            tips,
            hotkey_ok: false,
            hook: null_mut(),
            pick_countdown: 0,
            last_profile_name: String::new(),
            status_text: String::new(),
            detail_text: String::new(),
            detail_height: 0,
            tray_added: false,
            tray_tip: String::new(),
            exiting: false,
            shown_once: false,
        };
        app.make_fonts();
        for i in 0..4 {
            let id = ID_CAPTION + i;
            app.add_tip(item(hwnd, id));
        }
        for id in [ID_TARGETS, ID_PICK, ID_PROFILES, ID_SAVE] {
            app.add_tip(item(hwnd, id));
        }
        send(targets, EM_LIMITTEXT, 260, 0);

        // Values from the settings.
        let s = &app.settings;
        send(item(hwnd, ID_ENABLED), BM_SETCHECK, s.enabled as usize, 0);
        set_text(targets, &s.targets);
        for i in 0..4usize {
            send(item(hwnd, ID_BAR + i as i32), TBM_SETPOS, 1, colours_get(&s.colours, i) as isize);
        }
        if !app.engine.colour_available() {
            enable(item(hwnd, ID_BAR + 3), false);
        }
        let autostart = is_autostart();
        send(item(hwnd, ID_AUTOSTART), BM_SETCHECK, autostart as usize, 0);
        if autostart && matches!(mode, Mode::Normal { .. }) {
            let _ = set_autostart(true); // keeps the path right if the EXE was moved
        }

        if matches!(mode, Mode::Normal { .. }) {
            app.hotkey_ok = RegisterHotKey(hwnd, HOTKEY_ID, MOD_CONTROL | MOD_ALT | MOD_NOREPEAT, 'B' as u32) != 0;
            app.hook = SetWinEventHook(EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND, null_mut(), Some(on_foreground), 0, 0, WINEVENT_OUTOFCONTEXT);
            app.add_tray();
        }
        app.fill_profiles(None);
        app.apply_texts();
        SetTimer(hwnd, TIMER_TICK, 1000, None);

        match mode {
            Mode::Normal { start_hidden: false } => app.show_window(),
            Mode::Offscreen => {
                SetWindowPos(hwnd, null_mut(), -32000, -32000, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
                ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            }
            _ => {}
        }
        APP.with(|a| *a.borrow_mut() = Some(app));
        hwnd
    }
}

fn window_style() -> u32 {
    WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX | WS_CLIPCHILDREN
}

impl App {
    fn k(&self, v: i32) -> i32 {
        k(v, self.dpi)
    }

    fn c(&self, id: i32) -> HWND {
        item(self.hwnd, id)
    }

    fn make_fonts(&mut self) {
        for f in [self.font, self.title_font, self.status_font] {
            if !f.is_null() {
                unsafe {
                    DeleteObject(f as _);
                }
            }
        }
        self.font = make_font(self.dpi, None, 400);
        self.title_font = make_font(self.dpi, Some(15), 600);
        self.status_font = make_font(self.dpi, Some(10), 600);
        unsafe {
            let mut child = GetWindow(self.hwnd, GW_CHILD);
            while !child.is_null() {
                let id = GetDlgCtrlID(child);
                let f = match id {
                    ID_TITLE => self.title_font,
                    ID_STATUS => self.status_font,
                    _ => self.font,
                };
                SendMessageW(child, WM_SETFONT, f as usize, 1);
                child = GetWindow(child, GW_HWNDNEXT);
            }
        }
        send(self.tips, TTM_SETMAXTIPWIDTH, 0, self.k(360) as isize);
    }

    fn add_tip(&self, control: HWND) {
        let mut ti: TTTOOLINFOW = unsafe { std::mem::zeroed() };
        ti.cbSize = std::mem::size_of::<TTTOOLINFOW>() as u32;
        ti.uFlags = TTF_IDISHWND | TTF_SUBCLASS;
        ti.hwnd = self.hwnd;
        ti.uId = control as usize;
        let mut empty = wide(" ");
        ti.lpszText = empty.as_mut_ptr();
        send(self.tips, TTM_ADDTOOLW, 0, &ti as *const _ as isize);
    }

    fn set_tip(&self, id: i32, text: &str) {
        let mut ti: TTTOOLINFOW = unsafe { std::mem::zeroed() };
        ti.cbSize = std::mem::size_of::<TTTOOLINFOW>() as u32;
        ti.uFlags = TTF_IDISHWND | TTF_SUBCLASS;
        ti.hwnd = self.hwnd;
        ti.uId = self.c(id) as usize;
        let mut w = wide(text);
        ti.lpszText = w.as_mut_ptr();
        send(self.tips, TTM_UPDATETIPTEXTW, 0, &ti as *const _ as isize);
    }

    fn show_window(&mut self) {
        unsafe {
            if !self.shown_once {
                self.shown_once = true;
                // Centre on the screen under the mouse.
                let mut cursor = POINT { x: 0, y: 0 };
                GetCursorPos(&mut cursor);
                let mon = MonitorFromPoint(cursor, MONITOR_DEFAULTTONEAREST);
                let mut mi: MONITORINFO = std::mem::zeroed();
                mi.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
                GetMonitorInfoW(mon, &mut mi);
                let mut r: RECT = std::mem::zeroed();
                GetWindowRect(self.hwnd, &mut r);
                let (w, h) = (r.right - r.left, r.bottom - r.top);
                let work = mi.rcWork;
                SetWindowPos(self.hwnd, null_mut(), work.left + (work.right - work.left - w) / 2, work.top + (work.bottom - work.top - h) / 2, 0, 0, SWP_NOSIZE | SWP_NOZORDER);
            }
            let first = IsWindowVisible(self.hwnd) == 0;
            ShowWindow(self.hwnd, SW_SHOW);
            if IsIconic(self.hwnd) != 0 {
                ShowWindow(self.hwnd, SW_RESTORE);
            }
            SetForegroundWindow(self.hwnd);
            if first {
                windows_sys::Win32::UI::Input::KeyboardAndMouse::SetFocus(GetNextDlgTabItem(self.hwnd, null_mut(), 0));
            }
        }
    }

    // ---- Texts and layout ----

    pub fn apply_texts(&mut self) {
        let h = self.hwnd;
        set_text(self.c(ID_TITLE), "ArcBright");
        set_text(self.c(ID_SUBTITLE), t("Brighter Arc Raiders, only while the game is in front.", "Arc Raiders mai luminos, doar cât timp jocul e în față."));
        let on = format!("{}{}", t("On", "Pornit"), if self.hotkey_ok || self.mode == Mode::Offscreen { "  (Ctrl+Alt+B)" } else { "" });
        set_text(self.c(ID_ENABLED), &on);
        set_text(self.c(ID_PREVIEW), t("Preview on this screen", "Previzualizează pe ecranul ăsta"));
        let captions = [t("Brightness", "Luminozitate"), t("Contrast", "Contrast"), t("Gamma", "Gamma"), t("Colour", "Culoare")];
        for (i, c) in captions.iter().enumerate() {
            set_text(self.c(ID_CAPTION + i as i32), c);
            set_text(self.c(ID_VALUE + i as i32), &format_value(i, colours_get(&self.settings.colours, i)));
        }
        set_text(self.c(ID_PRESETS_LABEL), t("Presets:", "Rapid:"));
        let presets = [t("Normal", "Normal"), t("Bright", "Luminos"), t("Brighter", "Foarte luminos"), "Cronos Bright"];
        for (i, p) in presets.iter().enumerate() {
            set_text(self.c(ID_PRESET + i as i32), p);
        }
        set_text(self.c(ID_PROFILES_LABEL), t("My profiles:", "Profilele mele:"));
        set_text(self.c(ID_SAVE), t("Save…", "Salvează…"));
        set_text(self.c(ID_RENAME), t("Rename…", "Redenumește…"));
        set_text(self.c(ID_DELETE), t("Delete", "Șterge"));
        let note = fill(t("Colour needs an AMD Radeon or NVIDIA GeForce card ({0}).", "Culoarea merge doar pe plăci AMD Radeon sau NVIDIA GeForce ({0})."), &self.engine.colour_error());
        set_text(self.c(ID_COLOUR_NOTE), &note);
        set_text(self.c(ID_GAME_LABEL), t("Game:", "Joc:"));
        self.update_pick_text();
        set_text(self.c(ID_UNLOCK), t("Unlock (admin)…", "Deblochează (admin)…"));
        set_text(self.c(ID_AUTOSTART), t("Start with Windows", "Pornește cu Windows"));
        set_text(self.c(ID_LANGUAGE), if util::romanian() { "<a>English</a>" } else { "<a>Română</a>" });
        set_text(self.c(ID_REPO), "<a>GitHub</a>");

        self.set_tip(ID_CAPTION, t("Raises everything, black included.", "Ridică tot, inclusiv negrul."));
        self.set_tip(ID_CAPTION + 1, t("Spreads dark and light apart.", "Depărtează întunericul de lumină."));
        self.set_tip(ID_CAPTION + 2, t("Lifts the shadows, so you see into dark corners. Start here.", "Luminează umbrele, ca să vezi în colțurile întunecate. Începe cu asta."));
        self.set_tip(ID_CAPTION + 3, t("Colour saturation through the graphics driver: Saturation on AMD, Digital vibrance on NVIDIA.", "Saturația culorilor, prin driverul plăcii video: Saturation pe AMD, Digital vibrance pe NVIDIA."));
        self.set_tip(ID_TARGETS, t("The game's process name. Arc Raiders is PioneerGame. Several: separate with commas.", "Numele procesului jocului. Arc Raiders este PioneerGame. Mai multe: separă cu virgulă."));
        self.set_tip(ID_PICK, t("Click, then switch to the game within 5 seconds.", "Apasă, apoi treci în joc în 5 secunde."));
        self.set_tip(ID_PROFILES, t("Your own profiles. Choose one to use it.", "Profilele tale. Alege unul ca să-l folosești."));
        self.set_tip(ID_SAVE, t("Saves the four sliders under a name you choose.", "Salvează cele patru glisoare sub un nume ales de tine."));

        let _ = h;
        self.update_range();
        self.status_text.clear();
        self.detail_text.clear();
        self.refresh_state(true);
        self.layout();
    }

    fn update_pick_text(&self) {
        let text = if self.pick_countdown > 0 {
            fill(t("Switch to the game… {0}", "Treci în joc… {0}"), &self.pick_countdown.to_string())
        } else {
            t("Pick window…", "Alege fereastra…").to_string()
        };
        set_text(self.c(ID_PICK), &text);
    }

    fn update_range(&self) {
        let unlocked = gamma_range_value() == "256";
        set_text(
            self.c(ID_RANGE),
            if unlocked { t("Full brightness range: unlocked.", "Interval complet de luminozitate: deblocat.") } else { t("Windows limits strong changes.", "Windows limitează schimbările mari.") },
        );
        show(self.c(ID_UNLOCK), !unlocked);
    }

    fn text_width(&self, id: i32) -> i32 {
        let font = if id == ID_TITLE { self.title_font } else if id == ID_STATUS { self.status_font } else { self.font };
        measure(self.hwnd, font, &get_text(self.c(id)), 0).0
    }

    fn button_width(&self, id: i32) -> i32 {
        (self.text_width(id) + self.k(18)).max(self.k(75))
    }

    fn check_width(&self, id: i32) -> i32 {
        self.text_width(id) + unsafe { GetSystemMetricsForDpi(SM_CXMENUCHECK, self.dpi) } + self.k(8)
    }

    fn link_width(&self, id: i32) -> i32 {
        let text = get_text(self.c(id)).replace("<a>", "").replace("</a>", "");
        measure(self.hwnd, self.font, &text, 0).0 + self.k(4)
    }

    /// Puts every control in place for the current texts and DPI, and sizes the window around them.
    pub fn layout(&mut self) {
        let dpi = self.dpi;
        let k = move |v: i32| k(v, dpi);
        let line = measure(self.hwnd, self.font, "Ag", 0).1;
        let bh = (line + k(9)).max(k(23));
        let left = k(18);
        let wrap = k(400);
        let mut right = left + k(394);
        let mut y = k(14);

        let (tw, th) = measure(self.hwnd, self.title_font, "ArcBright", 0);
        place(self.c(ID_TITLE), left, y, tw + k(4), th);
        y += th;
        let sw = self.text_width(ID_SUBTITLE);
        place(self.c(ID_SUBTITLE), left + k(2), y, sw + k(2), line);
        right = right.max(left + k(4) + sw);
        y += line + k(10);

        let sh = measure(self.hwnd, self.status_font, "Ag", 0).1;
        place(self.c(ID_STATUS), left, y, wrap, sh);
        y += sh + k(2);
        let dh = measure(self.hwnd, self.font, &self.detail_text, wrap).1;
        self.detail_height = dh;
        place(self.c(ID_DETAIL), left + k(2), y, wrap, dh);
        y += dh + k(8);

        let cw = self.check_width(ID_ENABLED);
        place(self.c(ID_ENABLED), left, y, cw, line + k(6));
        let pw = self.check_width(ID_PREVIEW);
        place(self.c(ID_PREVIEW), left + cw + k(18), y, pw, line + k(6));
        right = right.max(left + cw + k(18) + pw);
        y += line + k(6) + k(8);

        for i in 0..4 {
            place(self.c(ID_CAPTION + i), left, y, k(92), k(30));
            place(self.c(ID_BAR + i), left + k(92), y, k(250), k(30));
            place(self.c(ID_VALUE + i), left + k(342), y, k(52), k(30));
            y += k(30);
        }

        let colour_ok = self.engine.colour_available();
        show(self.c(ID_COLOUR_NOTE), !colour_ok);
        if !colour_ok {
            let nh = measure(self.hwnd, self.font, &get_text(self.c(ID_COLOUR_NOTE)), wrap).1;
            place(self.c(ID_COLOUR_NOTE), left + k(2), y, wrap, nh);
            y += nh + k(4);
        }

        // A label, then buttons; the label sits in the middle of the row.
        y += k(4);
        let lw = self.text_width(ID_PRESETS_LABEL);
        place(self.c(ID_PRESETS_LABEL), left + k(2), y, lw, bh);
        let mut x = left + k(2) + lw + k(8);
        for i in 0..4 {
            let w = self.button_width(ID_PRESET + i);
            place(self.c(ID_PRESET + i), x, y, w, bh);
            x += w + k(6);
        }
        right = right.max(x - k(6));
        y += bh + k(6);

        let plw = self.text_width(ID_PROFILES_LABEL);
        let combo_x = left + k(2) + plw + k(8);
        let combo = self.c(ID_PROFILES);
        place(combo, combo_x, y, k(250), k(240));
        let mut cr: RECT = unsafe { std::mem::zeroed() };
        unsafe {
            GetWindowRect(combo, &mut cr);
        }
        let ch = (cr.bottom - cr.top).max(line + k(8));
        place(self.c(ID_PROFILES_LABEL), left + k(2), y, plw, ch);
        right = right.max(combo_x + k(250));
        y += ch + k(4);
        let mut x = combo_x;
        for id in [ID_SAVE, ID_RENAME, ID_DELETE] {
            let w = self.button_width(id);
            place(self.c(id), x, y, w, bh);
            x += w + k(6);
        }
        right = right.max(x - k(6));
        y += bh + k(8);

        let glw = self.text_width(ID_GAME_LABEL);
        let eh = line + k(8);
        let row = bh.max(eh);
        place(self.c(ID_GAME_LABEL), left + k(2), y, glw, row);
        let ex = left + k(2) + glw + k(8);
        place(self.c(ID_TARGETS), ex, y + (row - eh) / 2, k(150), eh);
        let pick_w = self.button_width(ID_PICK).max(measure(self.hwnd, self.font, &fill(t("Switch to the game… {0}", "Treci în joc… {0}"), "5"), 0).0 + k(18));
        place(self.c(ID_PICK), ex + k(150) + k(6), y + (row - bh) / 2, pick_w, bh);
        right = right.max(ex + k(156) + pick_w);
        y += row + k(6);

        let rw = self.text_width(ID_RANGE);
        place(self.c(ID_RANGE), left + k(2), y, rw, bh);
        let uw = self.button_width(ID_UNLOCK);
        place(self.c(ID_UNLOCK), left + k(2) + rw + k(8), y, uw, bh);
        right = right.max(left + k(10) + rw + uw);
        y += bh + k(10);

        let aw = self.check_width(ID_AUTOSTART);
        place(self.c(ID_AUTOSTART), left, y, aw, line + k(6));
        let lx = left + aw + k(18);
        let lw = self.link_width(ID_LANGUAGE);
        place(self.c(ID_LANGUAGE), lx, y + k(3), lw, line + k(2));
        let gx = lx + lw + k(12);
        let gw = self.link_width(ID_REPO);
        place(self.c(ID_REPO), gx, y + k(3), gw, line + k(2));
        right = right.max(gx + gw);
        y += line + k(6);

        let (cw_total, ch_total) = (right + k(18), y + k(14));
        unsafe {
            let mut r = RECT { left: 0, top: 0, right: cw_total, bottom: ch_total };
            AdjustWindowRectExForDpi(&mut r, window_style(), 0, GetWindowLongW(self.hwnd, GWL_EXSTYLE) as u32, self.dpi);
            SetWindowPos(self.hwnd, null_mut(), 0, 0, r.right - r.left, r.bottom - r.top, SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE);
            InvalidateRect(self.hwnd, null(), 1);
        }
    }

    // ---- State ----

    pub fn refresh_state(&mut self, force: bool) {
        self.engine.preview_window = self.hwnd;
        self.engine.evaluate(&self.settings);
        let on = matches!(self.engine.state, State::Active | State::Preview);
        let (status, color) = match self.engine.state {
            State::Active => (t("● Active: the game is in front", "● Activ: jocul e în față"), GREEN),
            State::Preview => (t("● Preview on this screen", "● Previzualizare pe ecranul ăsta"), BLUE),
            State::Waiting => (t("○ Waiting for the game", "○ Aștept jocul"), GRAY),
            State::Off => (t("○ Off", "○ Oprit"), GRAY),
        };
        let detail = if on && self.engine.gamma_strength < 0 {
            t("Windows refused the brightness change. Is HDR on? It works with HDR off.", "Windows a refuzat schimbarea luminozității. Ai HDR pornit? Merge cu HDR oprit.").to_string()
        } else if on && self.engine.gamma_strength < 100 {
            fill(t("Windows allows only {0}% of this change. Unlock the full range below.", "Windows permite doar {0}% din schimbare. Deblochează intervalul complet mai jos."), &self.engine.gamma_strength.to_string())
        } else if self.engine.state == State::Waiting {
            fill(t("Turns on by itself when {0} is in front, off when you Alt-Tab.", "Pornește singur când {0} e în față și se oprește la Alt-Tab."), &self.settings.first_target())
        } else if self.engine.state == State::Off {
            t("Tick On, or press Ctrl+Alt+B.", "Bifează Pornit sau apasă Ctrl+Alt+B.").to_string()
        } else if self.engine.state == State::Preview {
            t("Untick Preview when you are done.", "Debifează previzualizarea când ai terminat.").to_string()
        } else {
            t("Alt-Tab and the screen goes back to normal.", "La Alt-Tab ecranul revine la normal.").to_string()
        };

        if force || self.status_text != status || STATUS_COLOR.with(|c| c.get()) != color {
            self.status_text = status.to_string();
            STATUS_COLOR.with(|c| c.set(color));
            set_text(self.c(ID_STATUS), status);
            unsafe {
                InvalidateRect(self.c(ID_STATUS), null(), 1);
            }
        }
        if force || self.detail_text != detail {
            self.detail_text = detail;
            set_text(self.c(ID_DETAIL), &self.detail_text);
            let dh = measure(self.hwnd, self.font, &self.detail_text, self.k(400)).1;
            if !force && dh != self.detail_height {
                self.layout();
            }
        }
        let tip: String = format!("ArcBright: {}", status.chars().skip(2).collect::<String>());
        if tip != self.tray_tip {
            self.tray_tip = tip;
            self.update_tray();
        }
    }

    fn on_colours_changed(&mut self) {
        self.sync_profile_selection();
        self.refresh_state(false);
        self.schedule_save();
    }

    pub fn schedule_save(&self) {
        unsafe {
            SetTimer(self.hwnd, TIMER_SAVE, 800, None);
        }
    }

    pub fn set_colours(&mut self, c: Colours) {
        self.settings.colours = c;
        for i in 0..4usize {
            let v = colours_get(&c, i);
            send(self.c(ID_BAR + i as i32), TBM_SETPOS, 1, v as isize);
            set_text(self.c(ID_VALUE + i as i32), &format_value(i, v));
        }
        self.on_colours_changed();
    }

    fn on_slider(&mut self, bar: HWND) {
        let id = unsafe { GetDlgCtrlID(bar) };
        if !(ID_BAR..ID_BAR + 4).contains(&id) {
            return;
        }
        let i = (id - ID_BAR) as usize;
        let v = send(bar, TBM_GETPOS, 0, 0) as i32;
        set_text(self.c(ID_VALUE + i as i32), &format_value(i, v));
        if colours_get(&self.settings.colours, i) != v {
            colours_set(&mut self.settings.colours, i, v);
            self.on_colours_changed();
        }
    }

    pub fn set_enabled(&mut self, on: bool) {
        self.settings.enabled = on;
        send(self.c(ID_ENABLED), BM_SETCHECK, on as usize, 0);
        self.refresh_state(false);
        self.schedule_save();
    }

    fn set_preview(&mut self, on: bool) {
        self.engine.preview = on;
        send(self.c(ID_PREVIEW), BM_SETCHECK, on as usize, 0);
        self.refresh_state(false);
    }

    fn on_targets_changed(&mut self) {
        let text = get_text(self.c(ID_TARGETS)).trim().to_string();
        if text != self.settings.targets {
            self.settings.targets = text;
            self.engine.invalidate();
            self.refresh_state(false);
            self.schedule_save();
        }
    }

    fn on_targets_left(&mut self) {
        if get_text(self.c(ID_TARGETS)).trim().is_empty() {
            set_text(self.c(ID_TARGETS), settings::DEFAULT_TARGETS);
            self.on_targets_changed();
        }
    }

    fn start_pick(&mut self) {
        self.pick_countdown = 5;
        self.update_pick_text();
        unsafe {
            SetTimer(self.hwnd, TIMER_PICK, 1000, None);
        }
    }

    fn pick_tick(&mut self) {
        self.pick_countdown -= 1;
        if self.pick_countdown > 0 {
            self.update_pick_text();
            return;
        }
        unsafe {
            KillTimer(self.hwnd, TIMER_PICK);
        }
        self.pick_countdown = 0;
        self.update_pick_text();
        let pid = engine::window_pid(unsafe { GetForegroundWindow() });
        if pid == 0 || pid == unsafe { GetCurrentProcessId() } {
            return;
        }
        let Some(name) = engine::process_name(pid) else { return };
        set_text(self.c(ID_TARGETS), &name);
        self.on_targets_changed();
        self.balloon(&fill(t("Game set to {0}.exe", "Jocul setat: {0}.exe"), &name));
    }

    fn toggle_language(&mut self) {
        util::set_romanian(!util::romanian());
        self.settings.language = if util::romanian() { "ro".into() } else { "en".into() };
        self.apply_texts();
        self.schedule_save();
    }

    fn hide_to_tray(&mut self) {
        self.set_preview(false);
        unsafe {
            ShowWindow(self.hwnd, SW_HIDE);
        }
        if !self.settings.tray_hint_shown && self.tray_added {
            self.balloon(t("Still running here and waiting for the game. Right-click the icon to exit.", "Rulează în continuare aici și așteaptă jocul. Click dreapta pe iconiță pentru ieșire."));
            self.settings.tray_hint_shown = true;
            self.schedule_save();
        }
    }

    // ---- Tray icon ----

    fn tray_data(&self) -> NOTIFYICONDATAW {
        let mut nid: NOTIFYICONDATAW = unsafe { std::mem::zeroed() };
        nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
        nid.hWnd = self.hwnd;
        nid.uID = 1;
        nid
    }

    fn copy_into(dst: &mut [u16], text: &str) {
        let w: Vec<u16> = text.encode_utf16().take(dst.len() - 1).collect();
        dst[..w.len()].copy_from_slice(&w);
        dst[w.len()] = 0;
    }

    fn add_tray(&mut self) {
        let mut nid = self.tray_data();
        nid.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
        nid.uCallbackMessage = WM_APP_TRAY;
        nid.hIcon = load_icon(true);
        App::copy_into(&mut nid.szTip, if self.tray_tip.is_empty() { "ArcBright" } else { &self.tray_tip });
        self.tray_added = unsafe { Shell_NotifyIconW(NIM_ADD, &nid) } != 0;
    }

    fn update_tray(&self) {
        if !self.tray_added {
            return;
        }
        let mut nid = self.tray_data();
        nid.uFlags = NIF_TIP;
        App::copy_into(&mut nid.szTip, &self.tray_tip);
        unsafe {
            Shell_NotifyIconW(NIM_MODIFY, &nid);
        }
    }

    fn balloon(&self, text: &str) {
        if !self.tray_added {
            return;
        }
        let mut nid = self.tray_data();
        nid.uFlags = NIF_INFO;
        nid.dwInfoFlags = NIIF_INFO;
        App::copy_into(&mut nid.szInfo, text);
        App::copy_into(&mut nid.szInfoTitle, "ArcBright");
        unsafe {
            Shell_NotifyIconW(NIM_MODIFY, &nid);
        }
    }

    fn remove_tray(&mut self) {
        if self.tray_added {
            let nid = self.tray_data();
            unsafe {
                Shell_NotifyIconW(NIM_DELETE, &nid);
            }
            self.tray_added = false;
        }
    }

    // ---- Profiles ----

    /// Refills the list from profiles; selects `select`, or else a profile that matches the sliders.
    pub fn fill_profiles(&mut self, select: Option<&str>) {
        let combo = self.c(ID_PROFILES);
        send(combo, CB_RESETCONTENT, 0, 0);
        let mut drop_width = self.k(250);
        for p in self.profiles.items() {
            let w = wide(&p.name);
            send(combo, CB_ADDSTRING, 0, w.as_ptr() as isize);
            drop_width = drop_width.max(measure(self.hwnd, self.font, &p.name, 0).0 + unsafe { GetSystemMetricsForDpi(SM_CXVSCROLL, self.dpi) } + self.k(8));
        }
        send(combo, CB_SETDROPPEDWIDTH, drop_width as usize, 0);
        let colours = self.settings.colours;
        let chosen = select
            .and_then(|n| self.profiles.index_of(n))
            .filter(|&i| self.profiles.items()[i].colours == colours)
            .or_else(|| self.profiles.items().iter().position(|p| p.colours == colours));
        send(combo, CB_SETCURSEL, chosen.map(|i| i as isize).unwrap_or(-1) as usize, 0);
        self.update_profile_buttons();
    }

    pub fn selected_index(&self) -> Option<usize> {
        let i = send(self.c(ID_PROFILES), CB_GETCURSEL, 0, 0);
        (i >= 0 && (i as usize) < self.profiles.items().len()).then_some(i as usize)
    }

    pub fn selected_profile(&self) -> Option<&Profile> {
        self.selected_index().map(|i| &self.profiles.items()[i])
    }

    fn update_profile_buttons(&self) {
        let chosen = self.selected_index().is_some();
        enable(self.c(ID_PROFILES), !self.profiles.items().is_empty());
        enable(self.c(ID_RENAME), chosen);
        enable(self.c(ID_DELETE), chosen);
    }

    /// Once the sliders move away from the chosen profile, the list shows none, so choosing it again puts it back.
    fn sync_profile_selection(&mut self) {
        let Some(p) = self.selected_profile() else { return };
        if p.colours != self.settings.colours {
            send(self.c(ID_PROFILES), CB_SETCURSEL, usize::MAX, 0);
            self.update_profile_buttons();
        }
    }

    fn on_profile_chosen(&mut self) {
        if let Some(p) = self.selected_profile().cloned() {
            self.last_profile_name = p.name.clone();
            self.set_colours(p.colours);
        }
        self.update_profile_buttons();
    }

    /// Reads profiles.ini again (it may have been edited by hand), changes it and writes it at once.
    /// Ok(false) when the change did not apply; Err with the message to show when saving failed.
    pub fn change_profiles(&mut self, change: impl FnOnce(&mut Profiles) -> bool, select: Option<&str>) -> Result<bool, String> {
        let mut fresh = Profiles::load();
        let error = match fresh.error.clone() {
            Some(e) => e,
            None => {
                if !change(&mut fresh) {
                    self.profiles = fresh;
                    self.fill_profiles(None);
                    return Ok(false);
                }
                match fresh.save() {
                    Ok(()) => {
                        self.profiles = fresh;
                        self.fill_profiles(select);
                        return Ok(true);
                    }
                    Err(e) => e,
                }
            }
        };
        Err(format!(
            "{}\n\n{}",
            fill(t("Could not save your profiles in {0}", "Nu am putut salva profilele în {0}"), &profiles::path().display().to_string()),
            error
        ))
    }
}

// ---- Things that open a dialog: they run outside the App borrow, so the window keeps working meanwhile ----

fn on_save_profile(hwnd: HWND) {
    let Some((suggest, known)) = with_app(|a| {
        let suggest = a.selected_profile().map(|p| p.name.clone()).unwrap_or_else(|| a.last_profile_name.clone());
        (suggest, a.profiles.items().to_vec())
    }) else {
        return;
    };
    let note = |n: &str| {
        known.iter().find(|p| util::same_text(&p.name, n)).map(|p| fill(t("Replaces your profile “{0}”.", "Înlocuiește profilul tău „{0}”."), &p.name))
    };
    let Some(name) = namedlg::run(hwnd, t("Save profile", "Salvează profilul"), t("Save", "Salvează"), &suggest, &|_| None, &note) else { return };
    let result = with_app(|a| {
        let colours = a.settings.colours;
        let r = a.change_profiles(|p| p.put(&name, colours), Some(&name));
        if r == Ok(true) {
            a.last_profile_name = profiles::clean_name(&name);
        }
        r
    });
    if let Some(Err(e)) = result {
        message(hwnd, &e, MB_ICONWARNING);
    }
}

fn on_rename_profile(hwnd: HWND) {
    let Some((old, known)) = with_app(|a| a.selected_profile().map(|p| (p.name.clone(), a.profiles.items().to_vec()))).flatten() else { return };
    let problem = |n: &str| {
        known
            .iter()
            .find(|p| util::same_text(&p.name, n) && !util::same_text(&p.name, &old))
            .map(|p| fill(t("You already have a profile called “{0}”.", "Ai deja un profil numit „{0}”."), &p.name))
    };
    let Some(name) = namedlg::run(hwnd, t("Rename profile", "Redenumește profilul"), t("Rename", "Redenumește"), &old, &problem, &|_| None) else { return };
    if name == old {
        return;
    }
    let result = with_app(|a| {
        let r = a.change_profiles(|p| p.rename(&old, &name), Some(&name));
        if r == Ok(true) && util::same_text(&a.last_profile_name, &old) {
            a.last_profile_name = profiles::clean_name(&name);
        }
        r
    });
    if let Some(Err(e)) = result {
        message(hwnd, &e, MB_ICONWARNING);
    }
}

fn on_delete_profile(hwnd: HWND) {
    let Some(name) = with_app(|a| a.selected_profile().map(|p| p.name.clone())).flatten() else { return };
    let question = fill(t("Delete the profile “{0}”? The sliders stay as they are.", "Ștergi profilul „{0}”? Glisoarele rămân cum sunt."), &name);
    if !ask(hwnd, &question) {
        return;
    }
    let result = with_app(|a| {
        let r = a.change_profiles(|p| p.remove(&name), None);
        if r == Ok(true) && util::same_text(&a.last_profile_name, &name) {
            a.last_profile_name.clear();
        }
        r
    });
    if let Some(Err(e)) = result {
        message(hwnd, &e, MB_ICONWARNING);
    }
}

fn on_unlock(hwnd: HWND) {
    let verb = wide("runas");
    let file = wide("reg.exe");
    let params = wide(r#"add "HKLM\SOFTWARE\Microsoft\Windows NT\CurrentVersion\ICM" /v GdiIcmGammaRange /t REG_DWORD /d 256 /f"#);
    unsafe {
        let mut sei: SHELLEXECUTEINFOW = std::mem::zeroed();
        sei.cbSize = std::mem::size_of::<SHELLEXECUTEINFOW>() as u32;
        sei.fMask = SEE_MASK_NOCLOSEPROCESS;
        sei.hwnd = hwnd;
        sei.lpVerb = verb.as_ptr();
        sei.lpFile = file.as_ptr();
        sei.lpParameters = params.as_ptr();
        sei.nShow = SW_HIDE;
        if ShellExecuteExW(&mut sei) == 0 {
            return; // the person said no to the admin prompt
        }
        if !sei.hProcess.is_null() {
            WaitForSingleObject(sei.hProcess, 15000);
            CloseHandle(sei.hProcess);
        }
    }
    with_app(|a| a.update_range());
    if gamma_range_value() == "256" {
        message(hwnd, t("Done. Restart Windows once and the full range works.", "Gata. Repornește Windows o dată și intervalul complet funcționează."), MB_ICONINFORMATION);
    }
}

fn open_url(url: &str) {
    let verb = wide("open");
    let u = wide(url);
    unsafe {
        ShellExecuteW(null_mut(), verb.as_ptr(), u.as_ptr(), null(), null(), SW_SHOWNORMAL);
    }
}

fn show_tray_menu(hwnd: HWND) {
    let Some(enabled) = with_app(|a| a.settings.enabled) else { return };
    let cmd = unsafe {
        let menu = CreatePopupMenu();
        let items = [
            (MF_STRING, CMD_SHOW, t("Show ArcBright", "Arată ArcBright")),
            (MF_STRING | if enabled { MF_CHECKED } else { MF_UNCHECKED }, CMD_ENABLED, t("On", "Pornit")),
            (MF_SEPARATOR, 0, ""),
            (MF_STRING, CMD_EXIT, t("Exit", "Ieșire")),
        ];
        for (flags, id, text) in items {
            let w = wide(text);
            AppendMenuW(menu, flags, id, w.as_ptr());
        }
        let mut p = POINT { x: 0, y: 0 };
        GetCursorPos(&mut p);
        SetForegroundWindow(hwnd);
        let cmd = TrackPopupMenuEx(menu, TPM_RETURNCMD | TPM_RIGHTBUTTON | TPM_NONOTIFY, p.x, p.y, hwnd, null()) as usize;
        PostMessageW(hwnd, WM_NULL, 0, 0);
        DestroyMenu(menu);
        cmd
    };
    match cmd {
        CMD_SHOW => {
            with_app(|a| a.show_window());
        }
        CMD_ENABLED => {
            with_app(|a| a.set_enabled(!a.settings.enabled));
        }
        CMD_EXIT => exit_app(hwnd),
        _ => {}
    }
}

pub fn exit_app(hwnd: HWND) {
    with_app(|a| a.exiting = true);
    unsafe {
        DestroyWindow(hwnd);
    }
}

unsafe extern "system" fn on_foreground(_h: HWINEVENTHOOK, _e: u32, _w: HWND, _o: i32, _c: i32, _t: u32, _time: u32) {
    with_app(|a| a.refresh_state(false));
}

fn on_command(hwnd: HWND, id: i32, code: u32, control: HWND) {
    match id {
        ID_ENABLED if code == BN_CLICKED => {
            with_app(|a| a.set_enabled(send(control, BM_GETCHECK, 0, 0) == BST_CHECKED as isize));
        }
        ID_PREVIEW if code == BN_CLICKED => {
            with_app(|a| a.set_preview(send(control, BM_GETCHECK, 0, 0) == BST_CHECKED as isize));
        }
        x if (ID_PRESET..ID_PRESET + 4).contains(&x) && code == BN_CLICKED => {
            with_app(|a| a.set_colours(PRESETS[(x - ID_PRESET) as usize]));
        }
        ID_PROFILES if code == CBN_SELCHANGE => {
            with_app(|a| a.on_profile_chosen());
        }
        ID_SAVE if code == BN_CLICKED => on_save_profile(hwnd),
        ID_RENAME if code == BN_CLICKED => on_rename_profile(hwnd),
        ID_DELETE if code == BN_CLICKED => on_delete_profile(hwnd),
        ID_TARGETS if code == EN_CHANGE => {
            with_app(|a| a.on_targets_changed());
        }
        ID_TARGETS if code == EN_KILLFOCUS => {
            with_app(|a| a.on_targets_left());
        }
        ID_PICK if code == BN_CLICKED => {
            with_app(|a| a.start_pick());
        }
        ID_UNLOCK if code == BN_CLICKED => on_unlock(hwnd),
        ID_AUTOSTART if code == BN_CLICKED => {
            let on = send(control, BM_GETCHECK, 0, 0) == BST_CHECKED as isize;
            if let Err(e) = set_autostart(on) {
                message(hwnd, &e, MB_ICONWARNING);
            }
        }
        _ => {}
    }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_COMMAND => {
            if lp != 0 {
                on_command(hwnd, (wp & 0xffff) as i32, ((wp >> 16) & 0xffff) as u32, lp as HWND);
            }
            return 0;
        }
        WM_HSCROLL => {
            if lp != 0 {
                with_app(|a| a.on_slider(lp as HWND));
            }
            return 0;
        }
        WM_NOTIFY => {
            let hdr = unsafe { &*(lp as *const NMHDR) };
            if hdr.code == NM_CLICK || hdr.code == NM_RETURN {
                match hdr.idFrom as i32 {
                    ID_LANGUAGE => {
                        with_app(|a| a.toggle_language());
                        return 0;
                    }
                    ID_REPO => {
                        open_url(REPO_URL);
                        return 0;
                    }
                    _ => {}
                }
            }
        }
        WM_CTLCOLORSTATIC | WM_CTLCOLORBTN => {
            let dc = wp as HDC;
            let id = unsafe { GetDlgCtrlID(lp as HWND) };
            let color = match id {
                ID_SUBTITLE | ID_DETAIL | ID_RANGE => GRAY,
                ID_COLOUR_NOTE => AMBER,
                ID_STATUS => STATUS_COLOR.with(|c| c.get()),
                _ => unsafe { GetSysColor(COLOR_WINDOWTEXT) },
            };
            unsafe {
                SetTextColor(dc, color);
                SetBkColor(dc, GetSysColor(COLOR_WINDOW));
                return GetSysColorBrush(COLOR_WINDOW) as LRESULT;
            }
        }
        WM_TIMER => {
            match wp {
                TIMER_TICK => {
                    with_app(|a| a.refresh_state(false));
                }
                TIMER_PICK => {
                    with_app(|a| a.pick_tick());
                }
                TIMER_SAVE => {
                    unsafe {
                        KillTimer(hwnd, TIMER_SAVE);
                    }
                    with_app(|a| a.settings.save());
                }
                _ => {}
            }
            return 0;
        }
        WM_HOTKEY => {
            if wp as i32 == HOTKEY_ID {
                with_app(|a| a.set_enabled(!a.settings.enabled));
            }
            return 0;
        }
        WM_APP_TRAY => {
            match (lp & 0xffff) as u32 {
                WM_RBUTTONUP | WM_CONTEXTMENU => show_tray_menu(hwnd),
                WM_LBUTTONDBLCLK => {
                    with_app(|a| a.show_window());
                }
                _ => {}
            }
            return 0;
        }
        WM_DPICHANGED => {
            let suggested = unsafe { *(lp as *const RECT) };
            with_app(|a| {
                a.dpi = ((wp >> 16) & 0xffff) as u32;
                a.make_fonts();
                a.layout();
                unsafe {
                    SetWindowPos(hwnd, null_mut(), suggested.left, suggested.top, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
                }
            });
            return 0;
        }
        WM_CLOSE => {
            let exiting = with_app(|a| {
                if !a.exiting {
                    a.hide_to_tray();
                }
                a.exiting
            });
            if exiting != Some(true) {
                return 0;
            }
        }
        WM_QUERYENDSESSION => return 1,
        WM_ENDSESSION => {
            if wp != 0 {
                with_app(|a| {
                    a.engine.restore_all();
                    a.settings.save();
                });
            }
            return 0;
        }
        WM_DESTROY => {
            with_app(|a| unsafe {
                KillTimer(hwnd, TIMER_TICK);
                KillTimer(hwnd, TIMER_PICK);
                KillTimer(hwnd, TIMER_SAVE);
                if !a.hook.is_null() {
                    UnhookWinEvent(a.hook);
                    a.hook = null_mut();
                }
                if a.hotkey_ok {
                    UnregisterHotKey(hwnd, HOTKEY_ID);
                }
                a.remove_tray();
                a.engine.restore_all();
                a.settings.save();
            });
            unsafe {
                PostQuitMessage(0);
            }
            return 0;
        }
        _ => {
            let created = TASKBAR_CREATED.with(|c| c.get());
            if created != 0 && msg == created {
                // Explorer restarted: the tray icon has to be added again.
                with_app(|a| {
                    if matches!(a.mode, Mode::Normal { .. }) {
                        a.tray_added = false;
                        a.add_tray();
                    }
                });
            }
        }
    }
    unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
}

impl Drop for App {
    fn drop(&mut self) {
        for f in [self.font, self.title_font, self.status_font] {
            if !f.is_null() {
                unsafe {
                    DeleteObject(f as _);
                }
            }
        }
    }
}

/// Runs the program: the window, then the message loop until Exit.
pub fn run(settings: Settings, start_hidden: bool) {
    let engine = Engine::new(true, false);
    let hwnd = create(settings, engine, Mode::Normal { start_hidden });
    if hwnd.is_null() {
        return;
    }
    pump_until_quit(hwnd);
    drop(take_app()); // puts the screen back (Engine::drop)
}

pub fn pump_until_quit(hwnd: HWND) {
    unsafe {
        let mut msg: MSG = std::mem::zeroed();
        while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
            if IsWindow(hwnd) == 0 || IsDialogMessageW(hwnd, &msg) == 0 {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
    }
}

/// Handles whatever is waiting in the queue, without blocking (tests).
pub fn pump_pending() {
    unsafe {
        let mut msg: MSG = std::mem::zeroed();
        while PeekMessageW(&mut msg, null_mut(), 0, 0, PM_REMOVE) != 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}
