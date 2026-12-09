// Asks for a profile name. problem() says why a name cannot be used; note() is a remark that still lets it through.

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::ptr::{null, null_mut};

use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::SystemServices::{SS_LEFT, SS_NOPREFIX};
use windows_sys::Win32::UI::Controls::{EM_LIMITTEXT, EM_SETSEL};
use windows_sys::Win32::UI::HiDpi::{AdjustWindowRectExForDpi, GetDpiForWindow};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{EnableWindow, SetFocus};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

use crate::profiles::{self, MAX_NAME_LENGTH};
use crate::ui::{self, RED, get_text, item, make_font, measure, set_text};
use crate::util::{t, wide};

const ID_LABEL: i32 = 200;
const ID_NAME: i32 = 201;
const ID_REMARK: i32 = 202;
const AMBER: u32 = ui::rgb(154, 103, 0);

/// Tests: drives a dialog that is never shown.
pub struct Driver<'a> {
    hwnd: HWND,
    problem: &'a dyn Fn(&str) -> Option<String>,
    note: &'a dyn Fn(&str) -> Option<String>,
}

impl Driver<'_> {
    pub fn title(&self) -> String {
        get_text(self.hwnd)
    }

    pub fn text(&self) -> String {
        get_text(item(self.hwnd, ID_NAME))
    }

    /// Types a name like a person would; returns whether OK can be pressed, and the remark under the box.
    pub fn type_name(&mut self, text: &str) -> (bool, String) {
        set_text(item(self.hwnd, ID_NAME), text);
        let ok = update_state(self.hwnd, self.problem, self.note);
        (ok, get_text(item(self.hwnd, ID_REMARK)))
    }
}

type Script = Box<dyn for<'a> FnOnce(&mut Driver<'a>) -> bool>;

thread_local! {
    static REMARK_COLOR: Cell<u32> = const { Cell::new(AMBER) };
    static CHANGED: Cell<bool> = const { Cell::new(false) };
    static RESULT: Cell<Option<bool>> = const { Cell::new(None) };
    /// Tests queue what the "person" does in the next dialogs; true = OK, false = Cancel.
    pub static SCRIPT: RefCell<VecDeque<Script>> = RefCell::new(VecDeque::new());
}

fn update_state(hwnd: HWND, problem: &dyn Fn(&str) -> Option<String>, note: &dyn Fn(&str) -> Option<String>) -> bool {
    let name = profiles::clean_name(&get_text(item(hwnd, ID_NAME)));
    let stop = if name.is_empty() { None } else { problem(&name) };
    let remark = stop.clone().or_else(|| if name.is_empty() { None } else { note(&name) });
    REMARK_COLOR.with(|c| c.set(if stop.is_some() { RED } else { AMBER }));
    let remark_box = item(hwnd, ID_REMARK);
    set_text(remark_box, remark.as_deref().unwrap_or(""));
    unsafe {
        InvalidateRect(remark_box, null(), 1);
    }
    let ok = !name.is_empty() && stop.is_none();
    unsafe {
        EnableWindow(item(hwnd, IDOK), ok as i32);
    }
    ok
}

/// Shows the dialog over `owner` and waits. Some(name) after OK, None after Cancel.
pub fn run(
    owner: HWND,
    title: &str,
    ok_text: &str,
    initial: &str,
    problem: &dyn Fn(&str) -> Option<String>,
    note: &dyn Fn(&str) -> Option<String>,
) -> Option<String> {
    let script = SCRIPT.with(|s| s.borrow_mut().pop_front());
    let (hwnd, font) = create(owner, title, ok_text, initial)?;
    update_state(hwnd, problem, note);
    RESULT.with(|r| r.set(None));

    let accepted = if let Some(script) = script {
        let mut driver = Driver { hwnd, problem, note };
        script(&mut driver) && update_state(hwnd, problem, note)
    } else {
        unsafe {
            EnableWindow(owner, 0);
            ShowWindow(hwnd, SW_SHOW);
            SetForegroundWindow(hwnd);
            let edit = item(hwnd, ID_NAME);
            SetFocus(edit);
            SendMessageW(edit, EM_SETSEL, 0, -1);
            let mut msg: MSG = std::mem::zeroed();
            loop {
                if let Some(r) = RESULT.with(|r| r.get()) {
                    if !r || update_state(hwnd, problem, note) {
                        break r;
                    }
                    RESULT.with(|r| r.set(None)); // OK while the name cannot be used: stay
                }
                let got = GetMessageW(&mut msg, null_mut(), 0, 0);
                if got == 0 {
                    PostQuitMessage(msg.wParam as i32); // keep the quit for the main loop
                    break false;
                }
                if got < 0 {
                    break false;
                }
                if IsDialogMessageW(hwnd, &msg) == 0 {
                    TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
                if CHANGED.with(|c| c.replace(false)) {
                    update_state(hwnd, problem, note);
                }
            }
        }
    };
    let name = profiles::clean_name(&get_text(item(hwnd, ID_NAME)));
    unsafe {
        EnableWindow(owner, 1);
        DestroyWindow(hwnd);
        DeleteObject(font as _);
    }
    (accepted && !name.is_empty()).then_some(name)
}

fn create(owner: HWND, title: &str, ok_text: &str, initial: &str) -> Option<(HWND, HFONT)> {
    unsafe {
        let hinst = GetModuleHandleW(null());
        let class = wide("ArcBrightName");
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(dlgproc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: hinst,
            hIcon: null_mut(),
            hCursor: LoadCursorW(null_mut(), IDC_ARROW),
            hbrBackground: (COLOR_WINDOW + 1) as usize as HBRUSH,
            lpszMenuName: null(),
            lpszClassName: class.as_ptr(),
            hIconSm: null_mut(),
        };
        RegisterClassExW(&wc);
        let style = WS_CAPTION | WS_SYSMENU | WS_CLIPCHILDREN;
        let ex = WS_EX_DLGMODALFRAME | WS_EX_CONTROLPARENT;
        let title_w = wide(title);
        let hwnd = CreateWindowExW(ex, class.as_ptr(), title_w.as_ptr(), style, 0, 0, 100, 100, owner, null_mut(), hinst, null());
        if hwnd.is_null() {
            return None;
        }
        let dpi = if owner.is_null() { GetDpiForWindow(hwnd) } else { GetDpiForWindow(owner) }.max(96);
        let k = |v: i32| (v as f32 * dpi as f32 / 96.0).round() as i32;
        let font = make_font(dpi, None, 400);
        let line = measure(hwnd, font, "Ag", 0).1;

        let add = |class: &str, text: &str, style: u32, ex: u32, x: i32, y: i32, w: i32, h: i32, id: i32| -> HWND {
            let c = wide(class);
            let tx = wide(text);
            let ctl = CreateWindowExW(ex, c.as_ptr(), tx.as_ptr(), WS_CHILD | WS_VISIBLE | style, x, y, w, h, hwnd, id as usize as HMENU, hinst, null());
            SendMessageW(ctl, WM_SETFONT, font as usize, 0);
            ctl
        };
        let (pad_x, width) = (k(16), k(280));
        let mut y = k(12);
        add("STATIC", t("Name:", "Nume:"), SS_LEFT | SS_NOPREFIX, 0, pad_x, y, width, line, ID_LABEL);
        y += line + k(4);
        let eh = line + k(8);
        let edit = add("EDIT", initial, ES_AUTOHSCROLL as u32 | WS_TABSTOP, WS_EX_CLIENTEDGE, pad_x, y, width, eh, ID_NAME);
        SendMessageW(edit, EM_LIMITTEXT, MAX_NAME_LENGTH, 0);
        y += eh + k(4);
        add("STATIC", "", SS_LEFT | SS_NOPREFIX, 0, pad_x, y, width, line * 2, ID_REMARK);
        y += line * 2 + k(10);
        let bh = (line + k(9)).max(k(23));
        let cancel_text = t("Cancel", "Anulează");
        let bw = |text: &str| (measure(hwnd, font, text, 0).0 + k(18)).max(k(75));
        let (okw, cw) = (bw(ok_text), bw(cancel_text));
        let cancel_x = pad_x + width - cw;
        let ok_x = cancel_x - k(6) - okw;
        add("BUTTON", ok_text, BS_DEFPUSHBUTTON as u32 | WS_TABSTOP, 0, ok_x, y, okw, bh, IDOK);
        add("BUTTON", cancel_text, BS_PUSHBUTTON as u32 | WS_TABSTOP, 0, cancel_x, y, cw, bh, IDCANCEL);
        y += bh + k(12);

        let mut r = RECT { left: 0, top: 0, right: pad_x * 2 + width, bottom: y };
        AdjustWindowRectExForDpi(&mut r, style, 0, ex, dpi);
        let (w, h) = (r.right - r.left, r.bottom - r.top);
        // Over the owner when it is on screen, else in the middle of the screen under the mouse.
        let mut area: RECT = std::mem::zeroed();
        if !owner.is_null() && IsWindowVisible(owner) != 0 && IsIconic(owner) == 0 {
            GetWindowRect(owner, &mut area);
        } else {
            let mut cursor = POINT { x: 0, y: 0 };
            GetCursorPos(&mut cursor);
            let mut mi: MONITORINFO = std::mem::zeroed();
            mi.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
            GetMonitorInfoW(MonitorFromPoint(cursor, MONITOR_DEFAULTTONEAREST), &mut mi);
            area = mi.rcWork;
        }
        SetWindowPos(hwnd, null_mut(), area.left + (area.right - area.left - w) / 2, area.top + (area.bottom - area.top - h) / 2, w, h, SWP_NOZORDER | SWP_NOACTIVATE);
        Some((hwnd, font))
    }
}

unsafe extern "system" fn dlgproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_COMMAND => {
            let id = (wp & 0xffff) as i32;
            let code = ((wp >> 16) & 0xffff) as u32;
            match id {
                IDOK => RESULT.with(|r| r.set(Some(true))),
                IDCANCEL => RESULT.with(|r| r.set(Some(false))),
                ID_NAME if code == EN_CHANGE => CHANGED.with(|c| c.set(true)),
                _ => {}
            }
            return 0;
        }
        WM_CTLCOLORSTATIC | WM_CTLCOLORBTN => {
            let dc = wp as HDC;
            let id = unsafe { GetDlgCtrlID(lp as HWND) };
            unsafe {
                SetTextColor(dc, if id == ID_REMARK { REMARK_COLOR.with(|c| c.get()) } else { GetSysColor(COLOR_WINDOWTEXT) });
                SetBkColor(dc, GetSysColor(COLOR_WINDOW));
                return GetSysColorBrush(COLOR_WINDOW) as LRESULT;
            }
        }
        WM_CLOSE => {
            RESULT.with(|r| r.set(Some(false)));
            return 0;
        }
        _ => {}
    }
    unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
}
