use eframe::egui::Pos2;
use std::path::PathBuf;
use windows::Win32::Foundation::{FILETIME, POINT};
use windows::Win32::System::Threading::{GetCurrentProcess, GetProcessTimes};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_ESCAPE, VK_LBUTTON};
use windows::Win32::UI::WindowsAndMessaging::{GetCursorPos, SetCursorPos};

pub(crate) fn current_process_cpu_us() -> u64 {
    unsafe {
        let mut c = FILETIME::default();
        let mut e = FILETIME::default();
        let mut k = FILETIME::default();
        let mut u = FILETIME::default();
        if GetProcessTimes(GetCurrentProcess(), &mut c, &mut e, &mut k, &mut u).is_ok() {
            let kt = ((k.dwHighDateTime as u64) << 32) | (k.dwLowDateTime as u64);
            let ut = ((u.dwHighDateTime as u64) << 32) | (u.dwLowDateTime as u64);
            (kt + ut) / 10
        } else {
            0
        }
    }
}

pub(crate) fn windows_root_dir() -> PathBuf {
    std::env::var("SystemRoot")
        .or_else(|_| std::env::var("WINDIR"))
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from(r"C:\Windows"))
}

pub(crate) fn get_cursor_physical() -> Option<(i32, i32)> {
    unsafe {
        let mut pt = POINT::default();
        if GetCursorPos(&mut pt).is_ok() {
            Some((pt.x, pt.y))
        } else {
            None
        }
    }
}

pub(crate) fn get_cursor_logical(ppp: f32) -> Option<Pos2> {
    let (x, y) = get_cursor_physical()?;
    Some(Pos2::new(x as f32 / ppp, y as f32 / ppp))
}

pub(crate) fn set_cursor_physical(x: i32, y: i32) {
    unsafe {
        let _ = SetCursorPos(x, y);
    }
}

pub(crate) fn is_left_mouse_down() -> bool {
    unsafe { (GetAsyncKeyState(VK_LBUTTON.0 as i32) as u16 & 0x8000) != 0 }
}

pub(crate) fn is_escape_down() -> bool {
    unsafe { (GetAsyncKeyState(VK_ESCAPE.0 as i32) as u16 & 0x8000) != 0 }
}
