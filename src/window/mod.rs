pub(crate) mod docking;

pub(crate) use docking::{
    collapsed_size, compact_dock_window_rect, compute_expanded_height, edge_inward_dir,
    quick_launch_rows, EXPANDED_W, SLOT_W_BAT, SLOT_W_CPU, SLOT_W_GHZ, SLOT_W_GPU, SLOT_W_NET,
    SLOT_W_RAM, SLOT_W_TEMP,
};
