use crate::config::DockEdge;
use eframe::egui::{Color32, Painter, Pos2, Stroke};
use std::f32::consts::TAU;
use std::sync::{
    atomic::AtomicU64,
    mpsc::{self, Receiver, Sender},
    Arc,
};

#[cfg(target_os = "windows")]
mod windows;

#[cfg(target_os = "linux")]
mod linux;

#[cfg(all(target_os = "windows", test))]
pub use windows::extract_icon_rgba;

#[cfg(all(target_os = "linux", test))]
pub use linux::extract_icon_rgba;

const ICON_STROKE: f32 = 1.5;

/// Crisp 1.5px stroke cog wheel (Settings) icon — zero icon fonts, zero bloat
pub fn draw_cog(painter: &Painter, center: Pos2, radius: f32, color: Color32) {
    let stroke = Stroke::new(ICON_STROKE, color);
    painter.circle_stroke(center, radius * 0.36, stroke);
    painter.circle_stroke(center, radius * 0.72, stroke);
    for i in 0..8 {
        let angle = (i as f32) * (TAU / 8.0);
        let dir = Pos2::new(angle.cos(), angle.sin());
        let p0 = Pos2::new(
            center.x + dir.x * radius * 0.70,
            center.y + dir.y * radius * 0.70,
        );
        let p1 = Pos2::new(
            center.x + dir.x * radius * 1.04,
            center.y + dir.y * radius * 1.04,
        );
        painter.line_segment([p0, p1], stroke);
    }
}

/// Crisp angled push-pin icon (filled head when pinned)
pub fn draw_pushpin(painter: &Painter, center: Pos2, size: f32, color: Color32, pinned: bool) {
    let s = size * 0.5;
    let stroke = Stroke::new(ICON_STROKE, color);
    let head_a = Pos2::new(center.x + s * 0.15, center.y - s * 0.85);
    let head_b = Pos2::new(center.x + s * 0.85, center.y - s * 0.15);
    let collar_a = Pos2::new(center.x - s * 0.35, center.y - s * 0.15);
    let collar_b = Pos2::new(center.x + s * 0.15, center.y + s * 0.35);
    let mid_collar = Pos2::new(
        (collar_a.x + collar_b.x) * 0.5,
        (collar_a.y + collar_b.y) * 0.5,
    );
    let tip = Pos2::new(center.x - s * 0.82, center.y + s * 0.82);

    if pinned {
        painter.add(eframe::egui::Shape::convex_polygon(
            vec![head_a, head_b, collar_b, collar_a],
            Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), 70),
            stroke,
        ));
    } else {
        painter.line_segment([head_a, head_b], stroke);
        painter.line_segment([head_a, collar_a], stroke);
        painter.line_segment([head_b, collar_b], stroke);
        painter.line_segment([collar_a, collar_b], stroke);
    }
    painter.line_segment([mid_collar, tip], stroke);
}

/// Crisp close 'X' vector icon
pub fn draw_close(painter: &Painter, center: Pos2, size: f32, color: Color32) {
    let r = size * 0.36;
    let stroke = Stroke::new(ICON_STROKE, color);
    painter.line_segment(
        [
            Pos2::new(center.x - r, center.y - r),
            Pos2::new(center.x + r, center.y + r),
        ],
        stroke,
    );
    painter.line_segment(
        [
            Pos2::new(center.x + r, center.y - r),
            Pos2::new(center.x - r, center.y + r),
        ],
        stroke,
    );
}

/// Crisp left-pointing back arrow vector icon
pub fn draw_back_arrow(painter: &Painter, center: Pos2, size: f32, color: Color32) {
    let r = size * 0.40;
    let stroke = Stroke::new(ICON_STROKE, color);
    let left = Pos2::new(center.x - r, center.y);
    let right = Pos2::new(center.x + r, center.y);
    painter.line_segment([left, right], stroke);
    painter.line_segment(
        [left, Pos2::new(center.x - r * 0.1, center.y - r * 0.72)],
        stroke,
    );
    painter.line_segment(
        [left, Pos2::new(center.x - r * 0.1, center.y + r * 0.72)],
        stroke,
    );
}

/// Crisp collapse chevron pointing toward the docked edge
pub fn draw_collapse_chevron(
    painter: &Painter,
    center: Pos2,
    size: f32,
    edge: DockEdge,
    color: Color32,
) {
    let r = size * 0.34;
    let stroke = Stroke::new(ICON_STROKE, color);
    let (a, mid, b) = match edge {
        DockEdge::Top => (
            Pos2::new(center.x - r, center.y + r * 0.45),
            Pos2::new(center.x, center.y - r * 0.55),
            Pos2::new(center.x + r, center.y + r * 0.45),
        ),
        DockEdge::Bottom => (
            Pos2::new(center.x - r, center.y - r * 0.45),
            Pos2::new(center.x, center.y + r * 0.55),
            Pos2::new(center.x + r, center.y - r * 0.45),
        ),
        DockEdge::Left => (
            Pos2::new(center.x + r * 0.45, center.y - r),
            Pos2::new(center.x - r * 0.55, center.y),
            Pos2::new(center.x + r * 0.45, center.y + r),
        ),
        DockEdge::Right => (
            Pos2::new(center.x - r * 0.45, center.y - r),
            Pos2::new(center.x + r * 0.55, center.y),
            Pos2::new(center.x - r * 0.45, center.y + r),
        ),
    };
    painter.line_segment([a, mid], stroke);
    painter.line_segment([mid, b], stroke);
}

/// Crisp vector '+' icon for Quick Launch
pub fn draw_plus(painter: &Painter, center: Pos2, size: f32, color: Color32) {
    let r = size * 0.38;
    let stroke = Stroke::new(ICON_STROKE, color);
    painter.line_segment(
        [
            Pos2::new(center.x - r, center.y),
            Pos2::new(center.x + r, center.y),
        ],
        stroke,
    );
    painter.line_segment(
        [
            Pos2::new(center.x, center.y - r),
            Pos2::new(center.x, center.y + r),
        ],
        stroke,
    );
}

/// Tiny vector down arrow icon for Network Down chip
pub fn draw_arrow_down(painter: &Painter, center: Pos2, size: f32, color: Color32) {
    let r = size * 0.42;
    let stroke = Stroke::new(1.3_f32, color);
    let top = Pos2::new(center.x, center.y - r);
    let bot = Pos2::new(center.x, center.y + r);
    painter.line_segment([top, bot], stroke);
    painter.line_segment(
        [bot, Pos2::new(center.x - r * 0.65, center.y + r * 0.25)],
        stroke,
    );
    painter.line_segment(
        [bot, Pos2::new(center.x + r * 0.65, center.y + r * 0.25)],
        stroke,
    );
}

/// Tiny vector up arrow icon for Network Up chip
pub fn draw_arrow_up(painter: &Painter, center: Pos2, size: f32, color: Color32) {
    let r = size * 0.42;
    let stroke = Stroke::new(1.3_f32, color);
    let top = Pos2::new(center.x, center.y - r);
    let bot = Pos2::new(center.x, center.y + r);
    painter.line_segment([bot, top], stroke);
    painter.line_segment(
        [top, Pos2::new(center.x - r * 0.65, center.y - r * 0.25)],
        stroke,
    );
    painter.line_segment(
        [top, Pos2::new(center.x + r * 0.65, center.y - r * 0.25)],
        stroke,
    );
}

/// Tiny vector clock icon for Uptime chip
pub fn draw_clock(painter: &Painter, center: Pos2, size: f32, color: Color32) {
    let r = size * 0.45;
    let stroke = Stroke::new(1.25_f32, color);
    painter.circle_stroke(center, r, stroke);
    painter.line_segment([center, Pos2::new(center.x, center.y - r * 0.55)], stroke);
    painter.line_segment(
        [center, Pos2::new(center.x + r * 0.45, center.y + r * 0.15)],
        stroke,
    );
}

#[derive(Clone, Debug)]
pub struct ExtractedIcon {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

/// Background worker thread for non-blocking app icon extraction
pub struct IconLoader {
    req_tx: Sender<String>,
    res_rx: Receiver<(String, Option<ExtractedIcon>)>,
    pub thread_cpu_us: Arc<AtomicU64>,
}

impl IconLoader {
    pub fn spawn<F>(on_ready: F) -> Self
    where
        F: Fn() + Send + 'static,
    {
        let (req_tx, req_rx) = mpsc::channel::<String>();
        let (res_tx, res_rx) = mpsc::channel::<(String, Option<ExtractedIcon>)>();
        let thread_cpu_us = Arc::new(AtomicU64::new(0));
        let cpu_ref = thread_cpu_us.clone();

        std::thread::spawn(move || {
            #[cfg(target_os = "windows")]
            windows::run_loader_loop(req_rx, res_tx, cpu_ref, on_ready);
            #[cfg(target_os = "linux")]
            linux::run_loader_loop(req_rx, res_tx, cpu_ref, on_ready);
        });

        Self {
            req_tx,
            res_rx,
            thread_cpu_us,
        }
    }

    pub fn request(&self, path: String) {
        let _ = self.req_tx.send(path);
    }

    pub fn poll(&self) -> Vec<(String, Option<ExtractedIcon>)> {
        let mut out = Vec::new();
        while let Ok(item) = self.res_rx.try_recv() {
            out.push(item);
        }
        out
    }
}
