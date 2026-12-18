mod windows;

pub(crate) use windows::{
    current_process_cpu_us, get_cursor_logical, get_cursor_physical, is_escape_down,
    is_left_mouse_down, set_cursor_physical, windows_root_dir,
};
