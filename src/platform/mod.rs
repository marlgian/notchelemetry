#[cfg(target_os = "windows")]
mod windows;

#[cfg(target_os = "linux")]
mod linux;

#[cfg(target_os = "windows")]
pub(crate) use windows::{
    current_process_cpu_us, get_cursor_logical, get_cursor_physical, is_escape_down,
    is_left_mouse_down, set_cursor_physical, windows_root_dir,
};

#[cfg(target_os = "linux")]
pub(crate) use linux::{
    configure_x11_overlay_window, current_process_cpu_us, extract_x11_window_id,
    get_cursor_logical, get_cursor_physical, is_escape_down, is_left_mouse_down,
    is_x11_fullscreen_active, set_cursor_physical,
};
