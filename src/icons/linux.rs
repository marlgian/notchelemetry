use super::ExtractedIcon;
use crate::config::desktop::{load_desktop_entry, resolve_icon_png};
use std::fs::File;
use std::io::BufReader;
use std::path::Path;
use std::sync::{
    atomic::{AtomicU64, Ordering},
    mpsc::{Receiver, Sender},
    Arc,
};

pub(super) fn run_loader_loop<F>(
    req_rx: Receiver<String>,
    res_tx: Sender<(String, Option<ExtractedIcon>)>,
    cpu_ref: Arc<AtomicU64>,
    on_ready: F,
) where
    F: Fn() + Send + 'static,
{
    cpu_ref.store(crate::telemetry::current_thread_cpu_us(), Ordering::Relaxed);
    while let Ok(path) = req_rx.recv() {
        let icon = extract_icon_rgba(&path);
        let _ = res_tx.send((path, icon));
        cpu_ref.store(crate::telemetry::current_thread_cpu_us(), Ordering::Relaxed);
        on_ready();
    }
}

/// Resolve and decode a `.desktop` entry's PNG icon (or a direct `.png` path) into RGBA bytes.
/// Returns `None` if missing or non-PNG (e.g. SVG), allowing the UI to render a letter badge.
pub fn extract_icon_rgba(path: &str) -> Option<ExtractedIcon> {
    let trimmed = path.trim();
    if trimmed.is_empty() {
        return None;
    }
    let p = Path::new(trimmed);
    let png_path = if p.extension().and_then(|e| e.to_str()) == Some("desktop") {
        let entry = load_desktop_entry(p)?;
        let icon_name = entry.icon?;
        resolve_icon_png(&icon_name)?
    } else if p
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.eq_ignore_ascii_case("png"))
        .unwrap_or(false)
        && p.exists()
    {
        p.to_path_buf()
    } else {
        return None;
    };

    decode_png_rgba(&png_path)
}

fn decode_png_rgba(path: &Path) -> Option<ExtractedIcon> {
    let file = File::open(path).ok()?;
    let mut decoder = png::Decoder::new(BufReader::new(file));
    decoder.set_transformations(
        png::Transformations::EXPAND | png::Transformations::STRIP_16 | png::Transformations::ALPHA,
    );
    let mut reader = decoder.read_info().ok()?;
    let buf_size = reader.output_buffer_size()?;
    let mut buf = vec![0u8; buf_size];
    let info = reader.next_frame(&mut buf).ok()?;
    let bytes = &buf[..info.buffer_size()];

    let rgba = match info.color_type {
        png::ColorType::Rgba => bytes.to_vec(),
        png::ColorType::Rgb => {
            let mut out = Vec::with_capacity((info.width * info.height * 4) as usize);
            for chunk in bytes.as_chunks::<3>().0 {
                out.extend_from_slice(&[chunk[0], chunk[1], chunk[2], 255]);
            }
            out
        }
        png::ColorType::GrayscaleAlpha => {
            let mut out = Vec::with_capacity((info.width * info.height * 4) as usize);
            for chunk in bytes.as_chunks::<2>().0 {
                out.extend_from_slice(&[chunk[0], chunk[0], chunk[0], chunk[1]]);
            }
            out
        }
        png::ColorType::Grayscale => {
            let mut out = Vec::with_capacity((info.width * info.height * 4) as usize);
            for &g in bytes {
                out.extend_from_slice(&[g, g, g, 255]);
            }
            out
        }
        png::ColorType::Indexed => return None,
    };

    if info.width == 0 || info.height == 0 {
        return None;
    }

    Some(ExtractedIcon {
        width: info.width,
        height: info.height,
        rgba,
    })
}
