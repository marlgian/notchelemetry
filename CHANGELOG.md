# Changelog

All notable changes to **NOTCHelemetry** are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/).

## [Unreleased]

## [0.7.0] - 2026-12-18

### Added
- **Native Linux support (`src/platform/linux.rs`, `src/monitor/linux.rs`, `src/telemetry/linux.rs`, `src/config/linux.rs`, `src/config/desktop.rs`, `src/icons/linux.rs`):**
  - **Telemetry (rootless):** CPU utilization via `/proc/stat`, CPU frequency via sysfs `cpufreq` / `/proc/cpuinfo`, memory via `/proc/meminfo`, root filesystem `/` storage via `statvfs`, network throughput via `/proc/net/dev` (skipping `lo` and `down` interfaces), battery via `/sys/class/power_supply/` (skipping peripheral `Device`-scoped batteries), temperatures via `/sys/class/hwmon/` and `/sys/class/thermal/` (separating GPU drivers from CPU/system sensors), GPU utilization & VRAM via DRM sysfs (`amdgpu`/`radeon`/Intel) plus optional `nvidia-smi` fallback when `/dev/nvidiactl` is present, and uptime via `/proc/uptime`.
  - **Desktop & monitor integration:** Pure-Rust `x11rb` backend (when `DISPLAY` is set) for XRandR multi-monitor detection, `_NET_WORKAREA` exclusion, `Xft.dpi` / `GDK_SCALE` / `QT_SCALE_FACTOR` scaling, blocking RandR/`_NET_WORKAREA` change watcher, global pointer/button/Escape tracking, and `_NET_WM_STATE_FULLSCREEN` detection. Pure Wayland sessions safely fall back to `/sys/class/drm` connector detection and respect compositor input/positioning restrictions (see README/release notes for XWayland usage via `WINIT_UNIX_BACKEND=x11`).
  - **XDG config & application launcher:** Stores config in `$XDG_CONFIG_HOME/notchelemetry/config.json`, autostart in `~/.config/autostart/notchelemetry.desktop`, and optional desktop shortcut in `~/Desktop/notchelemetry.desktop`. Discovers and parses `.desktop` entries (including Flatpak and Snap export paths), strips field codes from `Exec`, supports `zenity` and `kdialog` file pickers, resolves and decodes XDG theme `.png` icons (with first-letter badge fallback for SVG/missing icons), and respects GTK/KDE reduce-motion settings.
  - **Build configuration:** Conditionalized `windows` and `winresource` for Windows targets; enabled `eframe` `x11` and `wayland` features plus `libc`, `png`, and `x11rb` (`randr`) for Linux targets.

### Changed
- **Modular codebase architecture (`src/main.rs`, `src/app/`, `src/ui/`, `src/window/`, `src/platform/`, `src/config/`, `src/icons/`, `src/monitor/`, `src/telemetry/`):**
  - Refactored `src/main.rs` from 6,205 lines into a lightweight 112-line entry point with zero intended behavioral changes on Windows.
  - Split application state, lifecycle/watcher threads, window sync, animation, dragging, diagnostics/demo drivers, and frame updates into `src/app/`; decoupled UI rendering, themes, metrics, chart, pill, drag guides, launcher, and settings into `src/ui/`; extracted sizing/docking geometry into `src/window/`; and organized OS-specific backends behind `#[cfg(target_os = ...)]` modules.

## [0.6.4] - 2026-12-18

### Added
- **System tray icon while hidden for fullscreen (`src/monitor.rs`, `src/main.rs`):** Added a native Win32 `Shell_NotifyIconW` tray icon (zero extra crates, reusing the existing 0%-CPU `GetMessageW` watcher thread and the embedded `assets/icon.ico`) that appears whenever **Auto-hide on fullscreen** hides the notch. Left-clicking opens the dashboard immediately even during a fullscreen app/game (and tucks it back into the tray once collapsed if still in fullscreen); right-clicking opens a menu with **Open NOTCHelemetry** and **Quit**.

### Fixed
- **Notch staying stuck invisible after exiting fullscreen games (`src/main.rs`):** Replaced `ViewportCommand::Visible(false)` during fullscreen auto-hide (which caused Windows to stop dispatching `WM_PAINT` / `RedrawRequested` so the app could not wake up when exiting a game) with an `alpha = 0` transparent, `MousePassthrough(true)` state while keeping `Visible(true)`, `sample_mask = 0`, and the watcher asleep on `Condvar`. Exiting fullscreen now restores the notch immediately on the next 1 Hz tick, and live telemetry continues updating if opened from the tray during fullscreen.

## [0.6.3] - 2026-12-17

### Fixed
- **Invisible / click-through / opaque-black drag overlay regression from v0.6.2 (`src/main.rs`):** Replaced the secondary `eframe` deferred viewport (which suffered from `repaint_delay` latching when hidden, click-through while dragging, and opaque-black WGL backgrounds on Windows in `eframe` 0.31) with a single-window 2-stage transparent clear-before-resize (`pending_win_rect` / `resize_clear_stage`). Before resizing to or from full-screen, the window swaps transparent (`alpha = 0`) frames so DWM stretches only invisible pixels, while preserving full per-pixel transparency, `MousePassthrough(false)` during drag, and `0.00%` idle CPU.

## [0.6.2] - 2026-12-17

### Fixed
- **1-frame drag-start stretch (`src/main.rs`):** Moved Drag Guides, off-screen cursor chevron, gooey neck, ripples, and the moving collapsed pill during drag/landing onto a separate, pre-sized full-screen transparent deferred viewport (`notch_drag_overlay`) that stays `visible: false` at idle (0 repaints / 0 GL swaps, `0.00%` idle CPU). The main compact pill window never resizes to full-screen on drag start, and transitions via a zero-stretch transparent handoff while staying `Visible(true)` so Windows continues dispatching `RedrawRequested`.

## [0.6.1] - 2026-12-17

### Changed
- **Single-frame idle repaints (`src/main.rs`):** Added `request_single_repaint` (`request_repaint_after(1ms)`) for 1 Hz telemetry wakes, display-change notifications, and zero-remainder animation frames to avoid `egui` 0.31's `Duration::ZERO` double-repaint behavior — cutting resting frame rate from `2.0 fps` to `1.0 fps` (−50% idle OpenGL swaps).
- **On-demand telemetry & lazy GPU PDH query (`src/telemetry.rs`):**
  - Moved GPU engine and adapter memory PDH counters onto a separate `gpu_query` that is opened lazily only when the dashboard is open or `GPU %` is enabled on the collapsed pill.
  - Added an `AtomicU8` sample mask (`MASK_GPU`, `MASK_NET`, `MASK_DISK`, `MASK_BATTERY`) with immediate `Condvar` wake when a metric becomes visible, skipping `GetIfTable2` (`1.3–4.2 ms/s`) and GPU/disk/battery polling while collapsed and hidden (dropping collapsed telemetry sample time from `3.5–10.5 ms` to `1.1–1.9 ms`).
  - Throttled `C:\` disk polling to every 10s when open and raised GPU PDH wildcard refresh intervals from 5s → 15s (30s when empty and for adapter memory).
- **Lower monitor-enumeration fallback frequency (`src/main.rs`):** Stretched the fallback `enumerate_monitors()` check in `sync_overlay_window` from 3s to 30s since `DisplayChangeWatcher` already receives `WM_DISPLAYCHANGE` and `SPI_SETWORKAREA` immediately at 0% idle CPU.

## [0.6.0] - 2026-12-17

### Added
- **GPU Usage, VRAM & Temperature (`src/telemetry.rs`, `src/main.rs`):**
  - Reads native Windows PDH `\GPU Engine(*engtype_3D)\Utilization Percentage` on the existing 1 Hz background thread (works across Intel UHD/Arc, AMD, and NVIDIA with zero extra drivers or crates), aggregating per-adapter LUID so multi-GPU systems report the busiest GPU (`0–100%`).
  - Incrementally refreshes dynamic GPU engine instances every 5s (and adapter memory every 15s) using `PdhRemoveCounter` on exited processes so zero counters leak and 1 Hz sample time stays flat.
  - Reads `\GPU Adapter Memory(*)\Dedicated Usage` and `Shared Usage`, plus any GPU-named native ACPI thermal zone when exposed by the platform (gracefully omitted / `—` on iGPUs or VMs without Admin or subprocesses).
  - Added a GPU gradient bar row to the expanded dashboard and synthetic GPU metrics to `--demo-fixed`.
- **Multi-Monitor Support (`src/monitor.rs`):**
  - Replaced single-monitor `SPI_GETWORKAREA` calls with `EnumDisplayMonitors`, `GetMonitorInfoW`, and `GetDpiForMonitor` (per-monitor work area and DPI scaling).
  - Supports seamless dragging across monitors with per-monitor Drag Guides, ghost preview, and `24 px` off-screen clamp.
  - Persists `monitor_id` in `config.json` (`#[serde(default)]`, falling back to primary if disconnected), adds a Display selector and primary Top-center reset in Settings, and listens for `WM_DISPLAYCHANGE` / taskbar `SPI_SETWORKAREA` via a zero-CPU blocking hidden-window `GetMessageW` watcher.
- **Customizable Collapsed Pill Metrics (`src/config.rs`, `src/main.rs`):**
  - Added `pill_metrics` toggles in Settings (`CPU %`, `Temp °C`, `GHz`, `RAM`, `GPU %`, `Net`, `Battery`), saved with `#[serde(default)]` and defaulting to the existing CPU / Temp / GHz / RAM set (minimum 1 active; battery-only safely falls back to CPU % when no battery is present).
  - Dynamically sizes horizontal pill width and vertical pill height from enabled metrics while preserving the `144 px` `MIN_WIN_W` floor for Right-edge docking, and filters the 1 Hz wake key to enabled metrics only.
  - Wrapped Settings in a vertical scroll area capped to the active monitor work area height so it never clips on compact or high-DPI screens.
- **Auto-Hide on Fullscreen:**
  - Added `auto_hide_fullscreen` (`#[serde(default)]`, **default ON**) with a Settings toggle, checking `SHQueryUserNotificationState` once per second on the existing telemetry callback to hide the notch during fullscreen apps, games, or presentations and restore it on exit with zero extra idle CPU.
- **WinGet & Scoop Packaging + Automated Release Workflow:**
  - Added WinGet manifests (`packaging/winget/MarlGian.NOTCHelemetry*.yaml`, schema `1.6.0`) and Scoop manifest (`packaging/scoop/notchelemetry.json` with `checkver` and `autoupdate`).
  - Updated `scripts/release.ps1` to emit `dist\SHA256SUMS.txt` and support `-UpdateManifests` to stamp version, release date, and SHA-256 hashes.
  - Added `.github/workflows/release.yml` triggered on `v*` tags to verify tag/version parity, build EXE + MSI with path remapping and `/DEBUG:NONE`, verify 0 `.pdb` files, and publish assets + checksums to GitHub Releases.
- **Open-source release preparation:** Added MIT `LICENSE`, `THIRD_PARTY_NOTICES.md`, `CONTRIBUTING.md`, `CODE_OF_CONDUCT.md`, `SECURITY.md`, GitHub issue/PR templates, Windows CI workflow (`cargo fmt`, `cargo clippy --all-targets -- -D warnings`, `cargo build --release`, `cargo test`), Dependabot config, and `scripts/release.ps1` with runtime `--remap-path-prefix` and SHA-256 output.
- **Demo & clean capture support:** Added `--demo` (`NOTCH_DEMO=1`) isolated config mode using built-in Windows apps via `%SystemRoot%`, `--demo-fixed` synthetic telemetry mode, and clean privacy-verified README screenshots & GIFs under `docs/images/`.

### Changed
- **Dynamic Settings version footer:** Replaced the hardcoded version label in the Settings footer with `env!("CARGO_PKG_VERSION")` so it stays in sync with `Cargo.toml`.
- **Windows MSI installer polish:** Replaced the installer license text with the MIT License (`Copyright (c) 2026 MarlGian`) plus the unslop CC BY 4.0 attribution, replaced the default WiX dialog/banner graphics with custom NOTCHelemetry notch icon bitmaps (`installer/banner.bmp`, `installer/dialog.bmp`), and made **Run on Windows startup** and **Add Desktop icon** optional features off by default (`Level="1000"`).
- **CPU chart startup:** Stopped pre-filling 60 zero samples at startup; the CPU load chart now begins at the first real telemetry sample with a soft left-edge fade-in so there is no hard vertical cliff on the left.

### Fixed
- **Right-edge vertical pill alignment & high-DPI startup:** Accounted for Windows' `SM_CXMINTRACK` minimum top-level window width (`144px` floor) so narrow Right-docked pills sit flush against the right screen edge, and synchronized DPI-scaled work-area coordinates on frame 1.
- **Font fallback & Settings footer:** Enabled `eframe` `default_fonts` fallback behind runtime `%SystemRoot%\Fonts` loading, added `8px` breathing room to Settings footer height, and resolved all Clippy warnings.

## [0.5.1] - 2026-12-17

### Removed
- **All ambient / idle motion:** Removed breathing (scale and corner-radius drift), periodic jiggle bursts (`Calm` / `Playful`), CPU-reactive radial pulses, warm/crit temperature glow pulses, idle burst timers / PRNG scheduler, and the `Idle motion` Settings control and config field (legacy `config.json` files with `"idle_motion"` still load without error via serde's unknown-field ignoring, and `"idle_motion"` is no longer written).
- **Unused OS focus/power guards:** Removed `SHQueryUserNotificationState` (fullscreen/presentation/locked) and `GetSystemPowerStatus` (Battery Saver) idle-suppression guards; kept `SPI_GETCLIENTAREAANIMATION` solely to shorten/skip open/close and drag animations when Windows Reduce Motion is enabled.
- **24-point idle perimeter & adaptive idle overlay margins:** Replaced with a single fixed 48-point corner-weighted perimeter (`sample_rounded_rect_perimeter`) for smooth, round pill corners during interactions, settling cleanly to an exact rigid rounded rect once springs reach rest (`0.05px` / `0.05px/s`).

### Changed
- **Interaction-only animation & zero resting repaints:** Kept open/close springs, press squash, release bounce, ripple rings, hover lean, dragging physics (velocity squash/stretch, magnetic edge docking, ghost preview, landing squash, gooey neck, Drag Guides), and the **Click & drag physics** Settings toggle. Resting windows schedule zero repaints beyond the 1 Hz telemetry refresh when visible.

## [0.5.0] - 2026-12-17

### Added
- **Spring Physics Core (`src/physics.rs`):** Replaced `NotchTween` with a fixed-`1/240s`-substep semi-implicit Euler `Spring` / `Spring2D` integrator driving width, height, corner radius, position, scale, hover lean, and open cross-fade independently.
- **Soft-Body Gooey Blob (`GooeyBlob`):**
  - 48-point perimeter soft-body loop with rest springs, neighbor wave coupling, bezel-side anchoring, Catmull-Rom smoothing, and a `poke()` impulse API.
  - Tactile interaction feedback: press squash (`0.94x` + local dent), release bounce + expanding accent ripple ring, hover lean, velocity squash-and-stretch while dragging, CPU-spike radial pulse, and a stretching metaball-style gooey neck near screen edges.
- **Free Drag & Magnetic Edge Docking:**
  - Drag the notch freely anywhere across the primary monitor's work area (`SNAP_RADIUS = 96px` magnetic snap zones on Top, Bottom, Left, and Right with animated accent edge glow, translucent ghost pill outline, magnetic pull, corner tie-breaking, and elastic landing squash + ripple).
  - Dragging while expanded smoothly collapses with the spring close animation before transitioning into free drag.
  - Added hidden `allow_floating` config flag (`#[serde(default)]`, default `false`).
- **Drag Guides ("Never Get Lost" Overlay):**
  - Lightweight alignment overlay while dragging (`120ms` fade-in / `200ms` fade-out, static under Reduce Motion, zero idle CPU): contrasting `6px/6px` dashed center crosshair + `10px` ring/dot + `25%/75%` edge ticks, non-overlapping `96px` Voronoi edge snap bands with winning-edge highlight & label chips, smoothly sliding translucent ghost pill with `"CENTER"` detent bounce, and a live tabular-monospace position readout chip.
  - Off-screen safety: `24px` minimum visible clamp, edge chevron pointing toward off-screen cursors, `Esc` drag-cancel spring-back with shake, double-click pill / Settings **Reset position** to Top-center.
  - Settings controls (`Show drag guides`, `Guide intensity: Subtle / Normal`, `Reset position`) stored backward-compatibly with `#[serde(default)]`.
- **Performance Profiling & Extreme CPU Optimization (`--perf` / `NOTCH_PERF=1`):**
  - Enabled release profile `opt-level = 3`, `lto = "fat"`, `codegen-units = 1`, `panic = "abort"`, `strip = true`.
  - Removed per-second internal `animate_value_with_time` repaint storms on 1 Hz telemetry, cached CPU chart spline/gradient mesh at 1 Hz, converted telemetry & watcher threads to zero-spin `Condvar` blocking (0% polling when collapsed), exact-pill zero-margin collapsed windowing, and made `IdleMotion` opt-in (`Off` default) — cutting steady-state CPU to **0.06% collapsed idle** and **< 0.5% open static**.
  - Added `--perf` per-second diagnostics logging FPS, `update()` avg/max ms, repaints, `ViewportCommand` count, and per-thread `GetThreadTimes` + PDH/network breakdown.
- **Diagnostics & Unit Tests:** Added `--debug-anim`, `--perf`, and 14 unit tests covering fixed-substep spring integration, soft-body propagation, corner tie-breaking, center snap detent, `24px` off-screen clamp, zero-sliver rounded corners, icon extraction, and config backward compatibility.

### Fixed
- **Top-right corner dark sliver/triangle:** Replaced arc-length resampled/mitered settled contours and overlapping bezel seam strokes with exact circular-arc rounded rects (`build_exact_rounded_rect`), bezel-plane clamping during wobble, and open free-edge contour stroking (`draw_free_contour_stroke`) across all 4 dock edges and light/dark themes.
- **Pill/header click close animation:** Eliminated the accidental 1-frame drag-snap on pill/header clicks by adding a `6px` drag threshold, routing every close trigger (pill/header click, collapse chevron, Close `X`, outside-click dismiss, drag-while-expanded) through one `request_close()` spring path.

## [0.4.0] - 2026-12-17

### Added
- **Modern Fluent / Dynamic Island UI redesign:**
  - Consistent 8px spacing grid (`16px` window padding, `14px` card padding, `10px` gaps, `16px` card radius).
  - Tonal borderless card surfaces with subtle `1px` top inner highlights across `Dark`, `Light`, and `Custom` themes (including high-luminance custom backgrounds).
  - Typography hierarchy using Segoe UI Variable (fallback Segoe UI) + separate semibold family for titles/uppercase labels + tabular monospace for live-updating numbers.
  - Redesigned header with glowing status dot and `28x28` borderless circular icon buttons with soft hover and pressed states.
  - Hero CPU & Temperature tiles with smoothly animated numbers (`0.35s`), a thin CPU circular ring gauge, and a rounded color-coded temperature status chip.
  - Upgraded 60-second CPU chart with Catmull-Rom spline smoothing, vertical accent gradient fill, faint dashed `25% / 50% / 75%` gridlines, glowing live endpoint, top-right `Peak` chip, and hover crosshair tooltip chip (`% · time`).
  - Thick `6px` animated gradient progress bars for Memory, Storage `C:`, and auto-hiding Battery, plus tonal chips with tiny vector icons for Network Down, Network Up, and Uptime.
  - Compact `32px` collapsed pill without dot separators, using value + muted unit pairs on Top/Bottom and a vertical instrument strip on Left/Right.
  - Redesigned Settings screen with a sliding animated segmented theme selector, circular color swatches and presets with accent rings, and animated toggle switches.
- **Quick Launch real app icons:**
  - `44x44` rounded tiles rendering lazily cached `28x28` Windows Shell icons extracted on a COM-initialized background thread via `SHCreateItemFromParsingName` / `IShellItemImageFactory` (64×64 alpha) with `ExtractIconExW` and `SHGetFileInfoW` fallbacks.
  - `.lnk` shortcut resolution via `IShellLinkW` + `IPersistFile` so target icons appear cleanly without shortcut arrow overlays, plus support for UWP/Store app shortcuts and a rounded accent letter fallback.
  - Smooth `1.06x` hover lift, dashed rounded `+` tile, and automatic cache cleanup on shortcut removal.
- **Background telemetry service (`TelemetryService`):** Moved 1 Hz PDH, memory, disk, battery, and network sampling off the UI thread onto a dedicated background thread with non-blocking `try_snapshot()` reads during animations.
- **Unit & acceptance test suite:** Added automated tests covering `.exe`, `.lnk`, UWP/Store, and missing-file icon extraction, backward-compatible `config.json` loading, theme contrast, and 60Hz open/close animation verification across all 4 dock edges.

### Fixed
- **Close animation snap:** Routed all open/close triggers (pill click, collapse chevron, Close `X`, outside-click dismiss) through a single wall-clock `NotchTween` path (`0.42s` open / `0.32s` close) using mirrored curves (`ease_out_quad` + `cubic-bezier(0.33, 0.0, 0.20, 1.0)`), ensuring `15+` smooth frames on close as well as open.
- **Window resize flash/hitch:** Kept the OS window at a fixed expanded size and dynamically toggled `WS_EX_TRANSPARENT` click-through (`ViewportCommand::MousePassthrough`) outside the visible pill/panel rect.
- **Collapsed pill text drift & empty dark box:** Anchored collapsed pill content to a fixed docked-edge rect (`0px` drift) and overlapped the pill fade-out (`0.00–0.35`) with the staggered dashboard reveal (`0.15–0.83`).
- **First-frame animation jump & edge shimmer:** Seeded frame 1 of every animation at `1/120s`, interpolated outer notch corner radii as `f32`, and snapped geometry to physical pixels.
- **Dead space at bottom of expanded panel:** Computed exact content-driven panel heights for Telemetry (with/without battery, 1–2 Quick Launch rows) and Settings.
- **Documentation:** Corrected `README.md` to accurately describe click-to-open behavior (replacing outdated hover-to-open wording) and updated `installer/NOTCHelemetry.wxs` to version `0.4.0.0`.

## [0.3.0] - 2026-12-16

### Added
- Click-to-open notch interaction with pin toggle, collapse chevron, and outside-click dismiss.
- Custom vector icons (`src/icons.rs`) for settings, back arrow, pushpin, collapse chevron, close `X`, and `+`.
- RAM readout in the collapsed notch and 4-edge hold-and-drag docking (`Top`, `Bottom`, `Left`, `Right`) with a vertical side instrument strip.
- Embedded custom transparent notch application icon into `NOTCHelemetry.exe` and the `.msi` installer.

### Fixed
- Eliminated 60fps idle repaint loop so idle CPU stays near 0%.

## [0.2.0] - 2026-12-16

### Added
- Renamed project to **NOTCHelemetry**.
- Smooth open/close fade transitions, Quick Launch shortcuts (`%APPDATA%\NOTCHelemetry\config.json`), `Dark` / `Light` / `Custom` themes with curated presets, and per-user MSI installer options (`Run on Windows startup`, `Add Desktop icon`).

## [0.1.0] - 2026-12-16

### Added
- Initial Windows desktop notch hardware monitor built with `eframe` / `egui` and native Win32/PDH APIs (CPU, frequency, temperature, 60s load chart, RAM, storage, network, uptime, auto-hiding battery) plus WiX `.msi` installer.
