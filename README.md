# NOTCHelemetry

A lightweight, native **Windows** and **Linux** desktop notch hardware monitor and quick app launcher with interaction-driven spring physics and magnetic 4-edge docking — built in Rust (`eframe`/`egui` + native OS APIs) for **< 0.1% resting CPU** on Windows.

> **Supported platforms:**
> - **Windows 10 (1903+) & Windows 11** (`x86_64`) — primary, full support (`.msi` installer & portable `.exe`).
> - **Linux** (`experimental`, added in `v0.7.0`) — build from source. Full docking, drag guides, and fullscreen auto-hide on **X11** (or XWayland via `WINIT_UNIX_BACKEND=x11`); limited window positioning/global input on pure **Wayland** due to compositor restrictions (see [Known Limitations](#known-limitations)).

<p align="center">
  <img src="docs/images/hero.gif" alt="NOTCHelemetry opening from the top collapsed pill into the hardware telemetry dashboard and closing back to the pill" width="380" />
</p>
<p align="center"><em>Click the notch to expand into the live hardware dashboard and click again (or outside) to close back into the pill. Screenshots and demos below use synthetic telemetry (<code>--demo --demo-fixed</code>) and built-in Windows apps only.</em></p>

---

## Features

- **Interaction-Driven Spring & Soft-Body Physics:**
  - Frame-rate-independent fixed-`1/240s` spring integrator driving width, height, corner radius, position, scale, hover lean, and cross-fade progress.
  - Liquid under-damped open morph, crisp "quick gulp" spring close across every close path (pill/header click, collapse chevron, Close `X`, outside-click dismiss, drag-while-expanded), press squash, release bounce, and accent ripple rings.
  - Zero ambient/idle motion: once springs settle (`0.05 px` / `0.05 px/s`), the panel and pill snap to an exact rigid rounded rectangle and schedule **zero repaints** beyond the 1 Hz telemetry update.
  - Toggleable **Click & drag physics** in Settings, and automatically respects **Reduce Motion** (Windows `SPI_GETCLIENTAREAANIMATION`; Linux `GTK_ENABLE_ANIMATIONS`, `gtk-3.0/settings.ini`, and `kwinrc`).
- **Free Drag, Multi-Monitor 4-Edge Docking & Drag Guides:**
  - Drag the pill (or drag the expanded header, which collapses smoothly first) seamlessly across monitors and snap to any of the 4 edges of the active monitor (Windows `EnumDisplayMonitors` + per-monitor DPI + `WM_DISPLAYCHANGE` / taskbar hotplug tracking; Linux X11 XRandR + `_NET_WORKAREA` + `Xft.dpi` via pure-Rust `x11rb`).
  - Lightweight alignment guides fade in while dragging (`0%` resting cost): contrasting dashed center crosshair + center marker + `25%`/`75%` edge ticks, non-overlapping `96 px` edge snap zones with winning-edge highlights (`TOP` / `BOTTOM` / `LEFT` / `RIGHT`), sliding translucent ghost preview with `CENTER` snap detent, and a live tabular-monospace position readout chip.
  - Off-screen safety: keeps at least `24 px` visible inside the active work area, draws an edge chevron pointing toward an off-screen cursor, `Esc` cancels drag and springs back, and **double-clicking the pill** (or **Reset position** in Settings) returns to the primary monitor's Top-center.
- **Customizable Collapsed Pill & Auto-Hide on Fullscreen:**
  - Toggle which compact metrics appear on the collapsed pill (**CPU %**, **Temp °C**, **GHz**, **RAM**, **GPU %**, **Net**, **Battery** — minimum 1 active); the pill resizes dynamically for both horizontal and vertical edges.
  - **Auto-hide on fullscreen** (on by default, toggleable in Settings) hides the notch automatically while a fullscreen app, game, or presentation is active (Windows `SHQueryUserNotificationState`; Linux X11 `_NET_ACTIVE_WINDOW` / `_NET_WM_STATE_FULLSCREEN`) and restores it immediately on exit.
  - **System tray icon on Windows:** While hidden for fullscreen, a native `Shell_NotifyIconW` tray icon appears so you can left-click to open the dashboard mid-game (tucking back into the tray on collapse) or right-click to open/quit.
- **Native 1 Hz Hardware Telemetry:**
  - Background `Condvar`-timed thread reading native OS interfaces with **on-demand polling** (GPU, network, disk, and battery are polled only when visible):
    - **Windows (Win32 / PDH):** CPU load % & dynamic clock (GHz), thermal zones °C, GPU 3D load %, VRAM usage (dedicated/shared) & native GPU temperature, Memory, Storage `C:`, Battery, Network Down/Up, and Uptime.
    - **Linux (`/proc` & `/sys`, rootless):** CPU load % (`/proc/stat`) & frequency (`cpufreq` / `/proc/cpuinfo`), temperatures (`hwmon` / `thermal`), GPU utilization & VRAM via DRM sysfs (`amdgpu`/`radeon`/Intel) plus optional `nvidia-smi` fallback when `/dev/nvidiactl` is present, Memory (`/proc/meminfo`), Storage `/` (`statvfs`), Battery (`/sys/class/power_supply/`), Network Down/Up (`/proc/net/dev`), and Uptime (`/proc/uptime`). Unavailable sensors are shown as `—` and never faked as zero.
  - Includes a **60-second Catmull-Rom gradient CPU chart** with `Peak` badge and hover crosshair tooltip.
- **Quick Launch with Real App Icons:**
  - `44×44` tiles with hover lift, left-click launch, right-click remove, and a `+` tile to add shortcuts (up to 12).
  - **Windows:** Lazily cached Shell icons (`.exe`, `.lnk` target resolution without shortcut arrows, and letter fallback).
  - **Linux:** XDG `.desktop` entry discovery and parsing (including Flatpak and Snap export paths), `zenity`/`kdialog` file picker, and XDG theme `.png` icon decoding (with letter fallback for SVG/missing icons).
- **Modern Fluent / Dynamic Island UI & Themes:**
  - Built-in **Dark**, **Light**, and **Custom** themes (color pickers + 5 presets) with tonal borderless cards and runtime system typography (Windows: `Segoe UI Variable` / `Segoe UI` + `Cascadia Mono` / `Consolas`; Linux: `Inter`, `Cantarell`, `Noto Sans`, `Ubuntu`, `Liberation`, `DejaVu`, `JetBrains Mono`, `Fira Code`), falling back gracefully to `egui`'s bundled fonts if missing.

---

## Gallery

*All screenshots and animations below were captured with `--demo --demo-fixed` using synthetic telemetry and built-in Windows apps.*

### Themes & Dashboard
| Dark | Light | Custom (Warm Ink) |
| :---: | :---: | :---: |
| <img src="docs/images/panel-dark.png" alt="NOTCHelemetry expanded dashboard in Dark theme" width="260" /> | <img src="docs/images/panel-light.png" alt="NOTCHelemetry expanded dashboard in Light theme" width="260" /> | <img src="docs/images/panel-custom.png" alt="NOTCHelemetry expanded dashboard in Custom Warm Ink theme" width="260" /> |

### Docked Pills (All 4 Edges)
| Top | Bottom | Left | Right |
| :---: | :---: | :---: | :---: |
| <img src="docs/images/pill-top.png" alt="Collapsed pill docked to top edge" width="220" /> | <img src="docs/images/pill-bottom.png" alt="Collapsed pill docked to bottom edge" width="220" /> | <img src="docs/images/pill-left.png" alt="Vertical pill docked to left edge" height="140" /> | <img src="docs/images/pill-right.png" alt="Vertical pill docked to right edge" height="140" /> |

### Free Drag, Magnetic Docking & Drag Guides
<p align="center">
  <img src="docs/images/drag.gif" alt="Dragging NOTCHelemetry from the top edge to the right edge with drag guides, magnetic snap preview, and landing ripple" width="680" />
</p>
<p align="center"><em>Dragging from Top-center to Right-center with velocity jelly stretch, magnetic edge snap zones, and landing ripple.</em></p>

<p align="center">
  <img src="docs/images/drag-guides.png" alt="NOTCHelemetry Drag Guides overlay showing center crosshair, snap zones, translucent ghost preview, gooey neck, and live position readout chip" width="680" />
</p>
<p align="center"><em>Drag Guides alignment overlay ("Never Get Lost"): center crosshair, 25%/75% edge ticks, Voronoi snap zones, translucent ghost preview, and live position readout.</em></p>

### Settings & Quick Launch
| Settings | Quick Launch (Real Shell Icons) |
| :---: | :---: |
| <img src="docs/images/settings.png" alt="NOTCHelemetry Settings panel showing Appearance, Physics, Drag Guides, and System options" width="280" /> | <img src="docs/images/quicklaunch.png" alt="Close-up of Quick Launch tiles showing real Windows Shell icons for Notepad, Calculator, Command Prompt, Task Manager, and File Explorer" width="320" /> |

---

## Install

### Option 1: Windows Installer (`.msi`) — Recommended
1. Download `NOTCHelemetry-<version>-x64.msi` from [GitHub Releases](https://github.com/marlgian/notchelemetry/releases).
2. Verify the SHA-256 checksum against the release notes:
   ```powershell
   Get-FileHash -Algorithm SHA256 .\NOTCHelemetry-<version>-x64.msi
   ```
3. Run the `.msi` (per-user install, **no Administrator privileges required**). Only the core app is selected by default; **Run on Windows startup** and **Add Desktop icon** are optional and off by default.

### Option 2: WinGet / Scoop (Package Manifests)
Ready-to-submit manifests are maintained in [`packaging/`](packaging/):
- **WinGet (`microsoft/winget-pkgs`):** [`packaging/winget/`](packaging/winget/) (`MarlGian.NOTCHelemetry`, schema `1.6.0`, installs the per-user `.msi`).
  ```powershell
  # Once published to winget-pkgs:
  winget install MarlGian.NOTCHelemetry
  winget upgrade MarlGian.NOTCHelemetry
  ```
- **Scoop:** [`packaging/scoop/notchelemetry.json`](packaging/scoop/notchelemetry.json) (portable `NOTCHelemetry.exe` with `checkver` and `autoupdate`).
  ```powershell
  scoop install .\packaging\scoop\notchelemetry.json
  ```
- **Maintainers:** Run `.\scripts\release.ps1 -DownloadWix -UpdateManifests` to build the EXE + MSI, generate `dist\SHA256SUMS.txt`, and stamp the version and SHA-256 hashes into both manifests. Pushing a `v*` tag triggers [`.github/workflows/release.yml`](.github/workflows/release.yml) to build and publish the GitHub Release automatically.

### Option 3: Linux (Build from Source)

Prebuilt Linux binaries are not yet published on GitHub Releases.

**Prerequisites (example for Debian/Ubuntu):**
```bash
sudo apt install build-essential pkg-config libxcb-render0-dev libxcb-shape0-dev libxcb-xfixes0-dev libxkbcommon-dev libssl-dev libgl1-mesa-dev zenity
```
*(Install [Rust (stable)](https://rustup.rs/) if not already present; on KDE, `kdialog` is also supported instead of `zenity`.)*

```bash
git clone https://github.com/marlgian/notchelemetry.git
cd notchelemetry

# Build optimized release binary
cargo build --release

# Run unit tests
cargo test

# Launch
./target/release/NOTCHelemetry

# Optional: run under XWayland on a Wayland session for X11 docking, drag guides & fullscreen detection
WINIT_UNIX_BACKEND=x11 ./target/release/NOTCHelemetry
```

### Option 4: Windows (Build from Source)

**Prerequisites:**
- [Rust (stable)](https://rustup.rs/) with the `x86_64-pc-windows-msvc` target
- Microsoft C++ Build Tools (Visual Studio Build Tools with *Desktop development with C++*)
- Optional: [WiX Toolset v3.14](https://github.com/wixtoolset/wix3/releases) to build the `.msi` installer

```powershell
git clone https://github.com/marlgian/notchelemetry.git
cd notchelemetry

# Build optimized release binary
cargo build --release

# Run unit tests
cargo test

# Optional: build reproducible release binary + .msi installer with SHA-256 checksums
.\scripts\release.ps1 -DownloadWix
```

### Safe Demo & Diagnostic Flags
- `--demo` (or `NOTCH_DEMO=1`): Uses a temporary config folder (leaves your real `config.json` untouched) and populates Quick Launch with built-in Windows apps (on Windows) or discovered XDG `.desktop` apps (on Linux).
- `--demo-fixed`: Combines `--demo` with deterministic synthetic telemetry values for reproducible screenshots/demos.
- `--perf` (or `NOTCH_PERF=1`): Logs 1 Hz FPS, `update()` timings, repaint/ViewportCommand counts, and per-thread CPU stats to `notchelemetry_perf.log` in the OS temp directory (`%TEMP%` on Windows, `/tmp` on Linux).
- `--debug-anim`: Logs per-frame close-animation diagnostics to `notchelemetry_debug_anim.log` in the OS temp directory.

---

## Privacy & Data

- **100% local:** NOTCHelemetry makes **no network connections**, sends **zero telemetry** anywhere, and requires **no Administrator or root privileges**.
- **What it reads locally:**
  - **Windows:** Standard PDH CPU, GPU engine/adapter memory, and thermal zone counters, `GlobalMemoryStatusEx`, `GetDiskFreeSpaceExW` (`C:`), `GetSystemPowerStatus`, `GetIfTable2` (aggregate network byte counters), `GetTickCount64` (uptime), display topology (`EnumDisplayMonitors` / `GetDpiForMonitor`), and foreground fullscreen state (`SHQueryUserNotificationState`).
  - **Linux:** `/proc/stat`, `/proc/cpuinfo`, `/proc/meminfo`, `/proc/net/dev`, `/proc/uptime`, `/sys/devices/system/cpu/*/cpufreq`, `/sys/class/hwmon`, `/sys/class/thermal`, `/sys/class/power_supply`, `/sys/class/drm`, `statvfs("/")`, optional `nvidia-smi` (only when `/dev/nvidiactl` exists), XDG `.desktop` files, and (on X11) XRandR / EWMH root & active-window properties.
- **Where it stores data:**
  - **Windows:** `%APPDATA%\NOTCHelemetry\config.json` (plus optional HKCU `Run` entry and `Desktop\NOTCHelemetry.lnk`).
  - **Linux:** `$XDG_CONFIG_HOME/notchelemetry/config.json` (default `~/.config/notchelemetry/config.json`), plus optional `~/.config/autostart/notchelemetry.desktop` and `~/Desktop/notchelemetry.desktop`.
- **Uninstalling & deleting data:**
  - **Windows:** Uninstall **NOTCHelemetry** from **Settings → Apps → Installed apps**, then delete `%APPDATA%\NOTCHelemetry`.
  - **Linux:** Remove the built binary, delete `~/.config/notchelemetry`, and remove `~/.config/autostart/notchelemetry.desktop` / `~/Desktop/notchelemetry.desktop` if created.

---

## Known Limitations

- **Thermal sensor availability varies by hardware:** On Windows, NOTCHelemetry reads ACPI thermal zones via PDH (`\Thermal Zone Information(*)\Temperature`). Some desktop motherboards, iGPUs, dGPUs, or VMs do not publish ACPI thermal zones; in those cases CPU temperature shows `—` (`No sensor`) and GPU temperature is gracefully omitted. On Linux, sensor exposure depends on loaded kernel `hwmon` drivers (e.g. `coretemp`, `k10temp`, `amdgpu`).
- **Linux Wayland restrictions:** Pure Wayland compositors disallow unprivileged clients from querying global cursor position/button state, positioning windows arbitrarily across edges (without `wlr-layer-shell`, which GNOME does not implement), and inspecting global fullscreen state. Full drag-docking, click-through passthrough, and fullscreen auto-hide currently require **X11** (or XWayland via `WINIT_UNIX_BACKEND=x11`).
- **Linux XFCE (`xfwm4`) dock shadow:** NOTCHelemetry uses `_NET_WM_WINDOW_TYPE_DOCK` on X11. With `xfwm4`'s compositor enabled, `xfwm4` draws a rectangular drop shadow around dock windows when **Show shadows under dock windows** is enabled, and does not provide a per-window atom (such as `_GTK_FRAME_EXTENTS` or `_KDE_NET_WM_SHADOW`) to suppress it. To remove the faint rectangular shadow on XFCE, disable it in **Settings → Window Manager Tweaks → Compositor → Show shadows under dock windows**, or run `xfconf-query -c xfwm4 -p /general/show_dock_shadow -s false`.
- **Linux system tray:** Not yet implemented (`StatusNotifierItem` is not yet wired). On X11, fullscreen auto-hide still restores automatically when exiting a fullscreen window.
- **Linux icons & file picker:** Only raster `.png` icons are decoded (SVG-only `.desktop` icons display the built-in letter badge). Clicking `+` in Quick Launch requires `zenity` or `kdialog`.
- **Linux Intel GPU utilization:** Some Intel `i915`/`xe` kernels do not expose `gpu_busy_percent` in sysfs; GPU % remains `—` when unavailable.

---

## Contributing, Security & License

- **Changelog:** See [CHANGELOG.md](CHANGELOG.md) for full release history.
- **Contributing:** See [CONTRIBUTING.md](CONTRIBUTING.md) and our [Code of Conduct](CODE_OF_CONDUCT.md).
- **Security:** Report vulnerabilities privately via [SECURITY.md](SECURITY.md) (GitHub Private Vulnerability Reporting).
- **License:** [MIT License](LICENSE) — Copyright © 2026 **MarlGian**.
- **Third-Party Notices & Credits:** See [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md). UI design direction adapted from [unslop](https://heydamir.design/unslop) by Damir Sokolovsky (`@heydamir`), [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/).
