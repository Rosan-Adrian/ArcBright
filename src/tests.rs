// Built-in checks that never change the display, for development and for bug reports:
//   --self-test <report>                        file formats, profiles, the gamma curve, NVIDIA levels
//   --ui-test run1|run2|run3 --data <folder> --report <file>
//                                               the real window, never shown, driven like a person would,
//                                               across three starts (run2 ends like a crash)
//   --render-test <file.bmp> --data <folder>    a picture of the window, drawn far off screen

use std::cell::RefCell;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use windows_sys::Win32::Foundation::{HWND, RECT};
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::Storage::Xps::{PRINT_WINDOW_FLAGS, PrintWindow};
use windows_sys::Win32::UI::Controls::TBM_SETPOS;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::IsWindowEnabled;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

use crate::engine::Engine;
use crate::gamma::{self, Ramp};
use crate::namedlg;
use crate::nvidia::{Levels, Nvidia};
use crate::profiles::{self, Profiles};
use crate::recovery::{self, Recovery};
use crate::settings::{self, Colours, Settings};
use crate::ui::{self, TBM_GETPOS, ID_BAR, ID_DELETE, ID_PRESET, ID_PROFILES, ID_PROFILES_LABEL, ID_RENAME, ID_SAVE, Mode, get_text, item, send, with_app};
use crate::util;

#[derive(Default)]
struct Report {
    text: String,
    failures: i32,
}

impl Report {
    fn check(&mut self, ok: bool, what: &str) {
        let _ = writeln!(self.text, "{} {}", if ok { "OK  " } else { "FAIL" }, what);
        if !ok {
            self.failures += 1;
        }
    }

    fn note(&mut self, what: &str) {
        let _ = writeln!(self.text, "     {}", what);
    }

    fn save(&self, path: &Path) -> i32 {
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let _ = std::fs::write(path, util::text_bytes(&self.text.replace('\n', "\r\n")));
        self.failures
    }
}

fn c(b: i32, ct: i32, g: i32, s: i32) -> Colours {
    Colours::new(b, ct, g, s)
}

fn fnv(ramp: &Ramp) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325;
    for v in ramp.iter() {
        for b in v.to_le_bytes() {
            h ^= b as u64;
            h = h.wrapping_mul(0x100000001b3);
        }
    }
    h
}

// ---- --self-test ----

pub fn self_test(report_path: &Path) -> i32 {
    let mut r = Report::default();
    let dir = std::path::absolute(report_path).unwrap_or(report_path.to_path_buf()).parent().map(|p| p.join("self-test-data")).unwrap_or(PathBuf::from("self-test-data"));
    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::create_dir_all(&dir);
    let _ = writeln!(r.text, "ArcBright {} self-test", env!("CARGO_PKG_VERSION"));

    // Profiles: save, read back as a new start would, edit, and the awkward cases.
    let path = dir.join("profiles.ini");
    let mut p = Profiles::load_from(&path);
    r.check(p.error.is_none() && p.items().is_empty(), "missing profiles.ini loads empty");
    p.put("Noapte", c(5, 85, 200, 150));
    p.put("  Zi   ", c(0, 100, 100, 100));
    p.put("Pădure [ceață] = 1", c(-10, 120, 140, 0));
    p.put("temp", c(1, 60, 70, 4));
    r.check(p.save_to(&path).is_ok(), "saved");
    p.put("NOAPTE", c(6, 86, 201, 151));
    r.check(p.items().len() == 4, "same name in other case replaces");
    r.check(p.rename("zi", "Ziua"), "rename Zi -> Ziua");
    r.check(!p.rename("Ziua", "noapte"), "rename onto another profile's name is refused");
    r.check(p.remove("temp") && !p.remove("missing"), "delete");
    r.check(p.save_to(&path).is_ok() && !dir.join("profiles.ini.tmp").exists(), "saved again, no .tmp left");
    let q = Profiles::load_from(&path);
    let names: Vec<&str> = q.items().iter().map(|p| p.name.as_str()).collect();
    r.check(names == ["NOAPTE", "Pădure [ceață] = 1", "Ziua"], &format!("read back in order: {:?}", names));
    r.check(q.find("noapte").map(|p| p.colours) == Some(c(6, 86, 201, 151)), "NOAPTE values");
    r.check(q.find("Pădure [ceață] = 1").map(|p| p.colours) == Some(c(-10, 120, 140, 0)), "diacritics, brackets and = in a name");
    r.check(q.find_match(c(0, 100, 100, 100)).map(|p| p.name.as_str()) == Some("Ziua"), "find by slider values");
    r.check(profiles::clean_name(" a\tb\r\nc ") == "a b  c", "control characters become spaces");
    r.check(profiles::clean_name(&"x".repeat(60)).encode_utf16().count() == profiles::MAX_NAME_LENGTH, "long names cut to 40");
    let bytes = std::fs::read(&path).unwrap_or_default();
    r.check(bytes.starts_with(&[0xEF, 0xBB, 0xBF]) && String::from_utf8_lossy(&bytes).contains("[NOAPTE]\r\nBrightness=6\r\nContrast=86\r\nGamma=201\r\nSaturation=151\r\n"), "file format = C# version's (BOM, CRLF)");

    let junk = dir.join("junk.ini");
    let _ = std::fs::write(&junk, "garbage\n[Bad]\nBrightness=999\nContrast=abc\nGamma=-5\n[]\n[Bad]\nSaturation=50\n[Ok]\nSaturation=180\n");
    let j = Profiles::load_from(&junk);
    r.check(j.items().len() == 2 && j.find("Bad").map(|p| p.colours) == Some(c(50, 100, 50, 100)), "hand-edited junk: clamped, defaults, duplicate ignored");
    {
        use std::os::windows::fs::OpenOptionsExt;
        let lock = std::fs::OpenOptions::new().read(true).share_mode(0).open(&path);
        let l = Profiles::load_from(&path);
        r.check(lock.is_ok() && l.error.is_some(), "locked file reports an error");
        r.check(l.save_to(&path).is_err(), "and is never written over");
    }
    r.check(Profiles::load_from(&path).items().len() == 3, "file still has 3 profiles");

    // settings.ini written by the C# version.
    let cs = "\u{FEFF}Brightness=5\r\nContrast=95\r\nGamma=160\r\nSaturation=120\r\nTargets=PioneerGame\r\nEnabled=1\r\nTrayHintShown=1\r\nLanguage=\r\n";
    let values = settings::parse_values(cs.trim_start_matches('\u{FEFF}'));
    r.check(values.get("gamma").map(|s| s.as_str()) == Some("160") && values.get("targets").map(|s| s.as_str()) == Some("PioneerGame"), "reads the C# settings.ini");
    let mut s = Settings::default();
    s.colours = c(5, 95, 160, 120);
    s.tray_hint_shown = true;
    r.check(s.text() == cs.trim_start_matches('\u{FEFF}'), "writes the same settings.ini text");
    r.check(s.is_target_name("pioneergame") && Settings { targets: "a.exe; PioneerGame.EXE".into(), ..Settings::default() }.is_target_name("PIONEERGAME"), "game names ignore case and .exe");
    r.check(settings::read_int("999", 0, -50, 50) == 50 && settings::read_int("x", 7, 0, 9) == 7, "numbers are clamped");

    // Recovery files: same bytes as .NET BinaryWriter.
    let mut ramp: Box<Ramp> = Box::new([0u16; 768]);
    for (i, v) in ramp.iter_mut().enumerate() {
        *v = ((i % 256) * 257) as u16;
    }
    let enc = recovery::encode_gamma(r"\\.\DISPLAY2", &ramp);
    r.check(enc.len() == 1549 && enc[0] == 12 && &enc[1..13] == br"\\.\DISPLAY2", "gamma file: 1549 bytes, .NET string prefix");
    r.check(recovery::decode_gamma(&enc).map(|(d, x)| d == r"\\.\DISPLAY2" && x == ramp).unwrap_or(false), "gamma file reads back");
    let rec = Recovery::at(dir.join("restore"));
    rec.save_vibrance(r"\\.\DISPLAY1", 0, true);
    rec.save_vibrance(r"\\.\DISPLAY1", 33, false);
    let vib = std::fs::read_to_string(dir.join("restore").join("vibrance_____DISPLAY1.txt")).unwrap_or_default();
    r.check(vib == "\\\\.\\DISPLAY1\r\n0\r\nextended\r\n", "vibrance file: C# name and lines, first original kept");
    rec.save_saturation(0, 1, 100);
    r.check(std::fs::read_to_string(dir.join("restore").join("sat_0_1.txt")).unwrap_or_default() == "0 1 100", "AMD saturation file");
    rec.clear_vibrance(r"\\.\DISPLAY1");
    rec.clear_saturation(0, 1);
    r.check(std::fs::read_dir(dir.join("restore")).map(|d| d.count()).unwrap_or(9) == 0, "files deleted after restore");

    // A restore file the C# version left on this PC, read only.
    let real = std::env::var_os("APPDATA").map(|a| PathBuf::from(a).join("ArcBright").join("restore"));
    if let Some(Ok(entries)) = real.map(std::fs::read_dir) {
        for e in entries.flatten() {
            let name = e.file_name().to_string_lossy().to_string();
            if name.starts_with("gamma_") {
                match std::fs::read(e.path()).ok().and_then(|b| recovery::decode_gamma(&b)) {
                    Some((d, x)) => r.check(true, &format!("reads the C# file {}: {} ramp {}..{}..{}", name, d, x[0], x[128], x[255])),
                    None => r.check(false, &format!("reads the C# file {}", name)),
                }
            }
        }
    }

    // The gamma curve: checksums to compare with the C# version's Compose.
    let mut calibrated: Box<Ramp> = Box::new([0u16; 768]);
    for ch in 0..3 {
        for i in 0..256 {
            let x = i as f64 / 255.0;
            calibrated[ch * 256 + i] = ((x.powf(1.0 + ch as f64 * 0.05) * 65535.0).round()) as u16;
        }
    }
    let cases: [(i32, i32, i32, f64); 5] = [(5, 90, 160, 1.0), (0, 85, 200, 1.0), (5, 85, 200, 0.7), (50, 150, 250, 1.0), (-50, 50, 50, 0.3)];
    let mut sums = String::new();
    for (name, base) in [("identity", &ramp), ("calibrated", &calibrated)] {
        for (b, ct, g, st) in cases {
            let out = gamma::compose(base, b as f64 / 200.0, ct as f64 / 100.0, g as f64 / 100.0, st);
            let _ = write!(sums, "{} {} {} {} {} {:016x}\n", name, b, ct, g, st, fnv(&out));
        }
    }
    r.note("compose checksums:");
    for line in sums.lines() {
        r.note(line);
    }
    let same = gamma::compose(&calibrated, 0.3, 1.4, 2.0, 0.0);
    r.check(*same == *calibrated, "strength 0 leaves the display's own ramp");

    // NVIDIA levels, with .NET's rounding (halves to even).
    let ext = Levels { current: 50, default: 50, min: 0, max: 100, extended: true };
    let std_ = Levels { current: 0, default: 0, min: 0, max: 63, extended: false };
    let got: Vec<i32> = [0, 50, 100, 150, 200].iter().map(|&v| Nvidia::to_level(v, ext)).collect();
    r.check(got == [0, 25, 50, 75, 100], &format!("extended levels {:?}", got));
    let got: Vec<i32> = [0, 100, 101, 150, 199, 200].iter().map(|&v| Nvidia::to_level(v, std_)).collect();
    r.check(got == [0, 0, 1, 32, 62, 63], &format!("standard levels {:?}", got));

    let _ = std::fs::remove_dir_all(&dir);
    let _ = writeln!(r.text, "{} failure(s)", r.failures);
    r.save(report_path)
}

// ---- --ui-test ----

fn click(hwnd: HWND, id: i32) {
    send(hwnd, WM_COMMAND, (id as usize) | ((BN_CLICKED as usize) << 16), item(hwnd, id) as isize);
}

fn items(hwnd: HWND) -> String {
    let combo = item(hwnd, ID_PROFILES);
    let n = send(combo, CB_GETCOUNT, 0, 0).max(0) as usize;
    let mut names = Vec::new();
    for i in 0..n {
        let len = send(combo, CB_GETLBTEXTLEN, i, 0).max(0) as usize;
        let mut buf = vec![0u16; len + 1];
        send(combo, CB_GETLBTEXT, i, buf.as_mut_ptr() as isize);
        names.push(util::from_wide(&buf));
    }
    names.join(" | ")
}

fn selected(hwnd: HWND) -> String {
    let combo = item(hwnd, ID_PROFILES);
    if send(combo, CB_GETCURSEL, 0, 0) < 0 { "(none)".into() } else { get_text(combo) }
}

fn choose(hwnd: HWND, name: &str) {
    let combo = item(hwnd, ID_PROFILES);
    let w = util::wide(name);
    let i = send(combo, CB_FINDSTRINGEXACT, usize::MAX, w.as_ptr() as isize);
    send(combo, CB_SETCURSEL, i as usize, 0);
    send(hwnd, WM_COMMAND, (ID_PROFILES as usize) | ((CBN_SELCHANGE as usize) << 16), combo as isize);
}

fn slide(hwnd: HWND, index: i32, value: i32) {
    let bar = item(hwnd, ID_BAR + index);
    send(bar, TBM_SETPOS, 1, value as isize);
    send(hwnd, WM_HSCROLL, (SB_THUMBPOSITION as usize) | ((value as usize & 0xffff) << 16), bar as isize);
}

fn bars(hwnd: HWND) -> String {
    (0..4).map(|i| send(item(hwnd, ID_BAR + i), TBM_GETPOS, 0, 0).to_string()).collect::<Vec<_>>().join("/")
}

fn values() -> String {
    with_app(|a| {
        let c = a.settings.colours;
        format!("{}/{}/{}/{}", c.brightness, c.contrast, c.gamma, c.saturation)
    })
    .unwrap_or_default()
}

fn on(hwnd: HWND, id: i32) -> bool {
    unsafe { IsWindowEnabled(item(hwnd, id)) != 0 }
}

/// Queues what the person does in the next name dialog: the steps are (text, OK expected, remark should contain).
fn dialog(r: &Rc<RefCell<Report>>, expect_start: &'static str, steps: Vec<(&'static str, bool, &'static str)>, accept: bool) {
    let r = r.clone();
    namedlg::SCRIPT.with(|s| {
        s.borrow_mut().push_back(Box::new(move |d: &mut namedlg::Driver| {
            let mut r = r.borrow_mut();
            let start = d.text();
            r.check(start == expect_start, &format!("dialog “{}” starts with “{}”", d.title(), start));
            let mut ok = false;
            for (text, ok_expected, remark_has) in steps {
                let (can, remark) = d.type_name(text);
                ok = can;
                let remark_ok = if remark_has.is_empty() { remark.is_empty() } else { remark.contains(remark_has) };
                r.check(can == ok_expected && remark_ok, &format!("  typed “{}”: OK {}, remark “{}”", text, if can { "on" } else { "off" }, remark));
            }
            accept && ok
        }))
    });
}

pub fn ui_test(step: &str, report_path: &Path) -> i32 {
    let report = Rc::new(RefCell::new(Report::default()));
    let check = |ok: bool, what: &str| report.borrow_mut().check(ok, what);
    ui::TEST_ANSWERS.with(|a| *a.borrow_mut() = Some(Default::default()));

    let settings = Settings::load();
    util::init_lang(&settings.language);
    let loaded = settings.colours;
    let hwnd = ui::create(settings, Engine::new(false, true), Mode::Hidden);
    let _ = writeln!(report.borrow_mut().text, "=== {} (process {}) ===", step, std::process::id());
    check(unsafe { IsWindowVisible(hwnd) } == 0, "the window stays hidden");
    report.borrow_mut().note(&format!("loaded {:?}, list: {}, selected: {}", loaded, items(hwnd), selected(hwnd)));

    match step {
        "run1" => {
            check(get_text(item(hwnd, ID_PROFILES_LABEL)) == "Profilele mele:", "Romanian label");
            check(items(hwnd).is_empty() && !on(hwnd, ID_PROFILES) && !on(hwnd, ID_RENAME) && !on(hwnd, ID_DELETE), "no profiles yet: list, Rename, Delete off");

            dialog(&report, "", vec![("   ", false, ""), ("Noapte târzie", true, "")], true);
            click(hwnd, ID_SAVE);
            check(items(hwnd) == "Noapte târzie" && selected(hwnd) == "Noapte târzie" && on(hwnd, ID_RENAME) && on(hwnd, ID_DELETE), "saved: listed and selected, Rename/Delete on");
            check(Profiles::load().find("Noapte târzie").map(|p| p.colours) == Some(c(5, 95, 160, 120)), "profiles.ini has Noapte târzie = 5/95/160/120");

            slide(hwnd, 0, 10);
            check(values() == "10/95/160/120" && selected(hwnd) == "(none)" && !on(hwnd, ID_RENAME), "slider moved: nothing selected");

            dialog(&report, "Noapte târzie", vec![("Noapte târzie", true, "Înlocuiește"), ("Zi", true, "")], true);
            click(hwnd, ID_SAVE);
            check(items(hwnd) == "Noapte târzie | Zi" && selected(hwnd) == "Zi", "second profile Zi saved and selected");

            slide(hwnd, 1, 100);
            dialog(&report, "Zi", vec![("ZI", true, "Înlocuiește profilul tău „Zi”")], true);
            click(hwnd, ID_SAVE);
            let p = Profiles::load();
            check(items(hwnd) == "Noapte târzie | ZI" && p.find("zi").map(|x| (x.name.clone(), x.colours)) == Some(("ZI".into(), c(10, 100, 160, 120))), "same name in other case replaces Zi (now ZI)");

            click(hwnd, ID_PRESET + 1);
            check(values() == "5/90/160/120" && selected(hwnd) == "(none)", "preset Luminos: 5/90/160/120, no profile selected");

            choose(hwnd, "Noapte târzie");
            check(values() == "5/95/160/120" && bars(hwnd) == "5/95/160/120" && selected(hwnd) == "Noapte târzie", "choosing Noapte târzie sets the sliders");

            dialog(&report, "Noapte târzie", vec![], false);
            click(hwnd, ID_RENAME);
            check(items(hwnd) == "Noapte târzie | ZI", "Cancel in Rename changes nothing");

            ui::exit_app(hwnd); // normal exit: settings.ini is saved
            ui::pump_pending();
            drop(ui::take_app());
        }
        "run2" => {
            check(items(hwnd) == "Noapte târzie | ZI", "after restart both profiles are listed");
            check(selected(hwnd) == "Noapte târzie" && bars(hwnd) == "5/95/160/120", "after restart Noapte târzie is selected, sliders 5/95/160/120");

            choose(hwnd, "ZI");
            check(bars(hwnd) == "10/100/160/120", "choosing ZI sets 10/100/160/120");

            dialog(&report, "ZI", vec![("noapte TÂRZIE", false, "Ai deja un profil numit „Noapte târzie”"), ("Ziua", true, "")], true);
            click(hwnd, ID_RENAME);
            check(items(hwnd) == "Noapte târzie | Ziua" && selected(hwnd) == "Ziua", "renamed ZI to Ziua, still selected");

            choose(hwnd, "Noapte târzie");
            ui::TEST_ANSWERS.with(|a| a.borrow_mut().as_mut().map(|q| q.push_back(true)));
            click(hwnd, ID_DELETE);
            let asked = ui::TEST_MESSAGES.with(|m| m.borrow().last().cloned()).unwrap_or_default();
            check(asked.contains("Ștergi profilul „Noapte târzie”"), "asked before deleting");
            check(items(hwnd) == "Ziua" && selected(hwnd) == "(none)" && bars(hwnd) == "5/95/160/120", "deleted Noapte târzie; sliders stay 5/95/160/120");

            choose(hwnd, "Ziua");
            ui::TEST_ANSWERS.with(|a| a.borrow_mut().as_mut().map(|q| q.push_back(false)));
            click(hwnd, ID_DELETE);
            check(items(hwnd) == "Ziua", "answering No keeps the profile");
            report.borrow_mut().note("ends without saving settings.ini, like a crash");
            let failures = report.borrow().save(report_path);
            std::process::exit(failures);
        }
        "run3" => {
            // Before this run the test added [Manual] to profiles.ini by hand.
            check(items(hwnd) == "Manual | Ziua", "after the crash: Ziua is there, plus the hand-added Manual");
            check(loaded == c(5, 95, 160, 120) && selected(hwnd) == "(none)", "settings.ini kept the last normal save, nothing selected");

            choose(hwnd, "Ziua");
            check(bars(hwnd) == "10/100/160/120", "choosing Ziua sets 10/100/160/120");

            // Something else edits the file while ArcBright runs; saving must keep that edit.
            let mut text = util::read_text(&profiles::path()).unwrap_or_default();
            text.push_str("\r\n[Extern]\r\nGamma=220\r\n");
            let _ = std::fs::write(profiles::path(), util::text_bytes(&text));
            slide(hwnd, 2, 175);
            dialog(&report, "Ziua", vec![("Gamma 1.75", true, "")], true);
            click(hwnd, ID_SAVE);
            check(items(hwnd) == "Extern | Gamma 1.75 | Manual | Ziua" && selected(hwnd) == "Gamma 1.75", "saving reads the file again first: Extern kept");
            ui::exit_app(hwnd);
            ui::pump_pending();
            drop(ui::take_app());
            let s = util::read_text(&settings::path()).unwrap_or_default();
            check(s.contains("Gamma=175"), "settings.ini saved on exit");
        }
        _ => check(false, "unknown step"),
    }
    let _ = writeln!(report.borrow_mut().text, "profiles.ini:\n{}", util::read_text(&profiles::path()).unwrap_or_default().replace("\r\n", "\n"));
    let failures = report.borrow().save(report_path);
    failures
}

// ---- --render-test ----

/// Saves a picture of the window. The window is shown far off screen and never activated.
pub fn render(path: &Path, select: Option<&str>) -> i32 {
    let settings = Settings::load();
    util::init_lang(&settings.language);
    // Drivers are read (so Colour shows as it would), but the display is never changed.
    let hwnd = ui::create(settings, Engine::new(true, true), Mode::Offscreen);
    if let Some(name) = select {
        choose(hwnd, name);
    }
    // Give the window and the compositor a moment to draw it, or the picture comes out black.
    for _ in 0..10 {
        ui::pump_pending();
        unsafe {
            RedrawWindow(hwnd, std::ptr::null(), std::ptr::null_mut(), RDW_INVALIDATE | RDW_ALLCHILDREN | RDW_UPDATENOW);
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    let ok = unsafe {
        let mut r: RECT = std::mem::zeroed();
        GetWindowRect(hwnd, &mut r);
        let (w, h) = (r.right - r.left, r.bottom - r.top);
        let screen = GetDC(std::ptr::null_mut());
        let mem = CreateCompatibleDC(screen);
        let bmp = CreateCompatibleBitmap(screen, w, h);
        let old = SelectObject(mem, bmp as _);
        PrintWindow(hwnd, mem, 2 as PRINT_WINDOW_FLAGS); // PW_RENDERFULLCONTENT
        SelectObject(mem, old);
        let saved = save_bmp(mem, bmp, w, h, path);
        DeleteObject(bmp as _);
        DeleteDC(mem);
        ReleaseDC(std::ptr::null_mut(), screen);
        saved
    };
    ui::exit_app(hwnd);
    ui::pump_pending();
    drop(ui::take_app());
    if ok { 0 } else { 1 }
}

unsafe fn save_bmp(dc: HDC, bmp: HBITMAP, w: i32, h: i32, path: &Path) -> bool {
    let mut info: BITMAPINFO = unsafe { std::mem::zeroed() };
    info.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
    info.bmiHeader.biWidth = w;
    info.bmiHeader.biHeight = h; // bottom-up, as BMP files store it
    info.bmiHeader.biPlanes = 1;
    info.bmiHeader.biBitCount = 32;
    info.bmiHeader.biCompression = BI_RGB;
    let mut pixels = vec![0u8; (w * h * 4) as usize];
    if unsafe { GetDIBits(dc, bmp, 0, h as u32, pixels.as_mut_ptr() as _, &mut info, DIB_RGB_COLORS) } == 0 {
        return false;
    }
    let mut file = Vec::with_capacity(54 + pixels.len());
    file.extend_from_slice(b"BM");
    file.extend_from_slice(&((54 + pixels.len()) as u32).to_le_bytes());
    file.extend_from_slice(&[0, 0, 0, 0]);
    file.extend_from_slice(&54u32.to_le_bytes());
    file.extend_from_slice(&40u32.to_le_bytes());
    file.extend_from_slice(&w.to_le_bytes());
    file.extend_from_slice(&h.to_le_bytes());
    file.extend_from_slice(&1u16.to_le_bytes());
    file.extend_from_slice(&32u16.to_le_bytes());
    file.extend_from_slice(&[0u8; 24]);
    file.extend_from_slice(&pixels);
    std::fs::write(path, file).is_ok()
}
