// ArcBright: brightness, contrast, gamma and colour for Arc Raiders, only while the game is in front.
// It changes the display (gamma ramp, AMD saturation, NVIDIA digital vibrance); it never touches the game.
#![windows_subsystem = "windows"]

mod amd;
mod diag;
mod engine;
mod gamma;
mod namedlg;
mod nvidia;
mod profiles;
mod recovery;
mod settings;
mod tests;
mod ui;
mod util;

use std::path::PathBuf;
use std::ptr::null;

use windows_sys::Win32::Foundation::{ERROR_ALREADY_EXISTS, GetLastError};
use windows_sys::Win32::System::Threading::CreateMutexW;
use windows_sys::Win32::UI::HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext};
use windows_sys::Win32::UI::WindowsAndMessaging::MB_ICONINFORMATION;

use settings::Settings;
use util::{t, wide};

fn has(args: &[String], name: &str) -> bool {
    args.iter().any(|a| a == name)
}

fn arg<'a>(args: &'a [String], name: &str) -> Option<&'a str> {
    let i = args.iter().position(|a| a == name)?;
    args.get(i + 1).filter(|v| !v.starts_with("--")).map(|v| v.as_str())
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    unsafe {
        // The manifest says so too; this covers a build without it.
        SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
    if let Some(d) = arg(&args, "--data") {
        util::use_folder(&PathBuf::from(d));
    }

    if args.get(1).map(|a| a == "--diag").unwrap_or(false) {
        let path = args.get(2).filter(|a| !a.starts_with("--")).map(PathBuf::from).unwrap_or_else(|| util::folder().join("diag.txt"));
        diag::run(&path, !has(&args, "--read-only"));
        return;
    }
    if has(&args, "--self-test") {
        std::process::exit(tests::self_test(&PathBuf::from(arg(&args, "--self-test").unwrap_or("self-test.txt"))));
    }
    // The window tests write settings.ini and profiles.ini: only ever in a folder given for them.
    if (has(&args, "--ui-test") || has(&args, "--render-test")) && arg(&args, "--data").is_none() {
        std::process::exit(2);
    }
    if has(&args, "--ui-test") {
        std::process::exit(tests::ui_test(arg(&args, "--ui-test").unwrap_or(""), &PathBuf::from(arg(&args, "--report").unwrap_or("ui-test.txt"))));
    }
    if has(&args, "--render-test") {
        std::process::exit(tests::render(&PathBuf::from(arg(&args, "--render-test").unwrap_or("arcbright.bmp")), arg(&args, "--select")));
    }

    let name = wide(r"Local\ArcBright.SingleInstance");
    let _mutex = unsafe { CreateMutexW(null(), 1, name.as_ptr()) };
    if unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
        util::init_lang(&Settings::load().language);
        ui::message(
            std::ptr::null_mut(),
            t("ArcBright is already running. Look for the sun icon next to the clock.", "ArcBright rulează deja. Caută iconița cu soare lângă ceas."),
            MB_ICONINFORMATION,
        );
        std::process::exit(1);
    }

    // Whatever happens, the screen goes back to normal: every change was written to the restore folder
    // before it was made, so a panic puts those values back before the process ends.
    std::panic::set_hook(Box::new(|_| {
        let r = recovery::Recovery::new();
        let mut amd = amd::Amd::new(r.clone());
        let mut nvidia = nvidia::Nvidia::new(r.clone());
        r.restore_leftovers(Some(&mut amd), Some(&mut nvidia));
    }));

    let settings = Settings::load();
    util::init_lang(&settings.language);
    ui::run(settings, has(&args, "--tray"));
}
