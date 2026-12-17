# NOTCHelemetry

A lightweight, native **Windows** desktop notch hardware monitor and quick app launcher with interaction-driven spring physics and magnetic 4-edge docking — built in Rust (`eframe`/`egui` + Win32/PDH APIs) for **< 0.1% resting CPU**.

> **Windows-only:** Supports **Windows 10 (1903+)** and **Windows 11** (`x86_64`).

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
  - Toggleable **Click & drag physics** in Settings, and automatically respects Windows **Reduce Motion** (`SPI_GETCLIENTAREAANIMATION`).
- **Free Drag, Multi-Monitor 4-Edge Docking & Drag Guides:**
  - Drag the pill (or drag the expanded header, which collapses smoothly first) seamlessly across monitors and snap to any of the 4 edges of the active monitor (`EnumDisplayMonitors` + per-monitor DPI + `WM_DISPLAYCHANGE` / taskbar hotplug tracking).
  - Lightweight alignment guides fade in while dragging (`0%` resting cost): contrasting dashed center crosshair + center marker + `25%`/`75%` edge ticks, non-overlapping `96 px` edge snap zones with winning-edge highlights (`TOP` / `BOTTOM` / `LEFT` / `RIGHT`), sliding translucent ghost preview with `CENTER` snap detent, and a live tabular-monospace position readout chip.
  - Off-screen safety: keeps at least `24 px` visible inside the active work area, draws an edge chevron pointing toward an off-screen cursor, `Esc` cancels drag and springs back, and **double-clicking the pill** (or **Reset position** in Settings) returns to the primary monitor's Top-center.
- **Customizable Collapsed Pill & Auto-Hide on Fullscreen:**
  - Toggle which compact metrics appear on the collapsed pill (**CPU %**, **Temp °C**, **GHz**, **RAM**, **GPU %**, **Net**, **Battery** — minimum 1 active); the pill resizes dynamically for both horizontal and vertical edges.
  - **Auto-hide on fullscreen** (on by default, toggleable in Settings) hides the notch automatically while a fullscreen app, game, or presentation is active (`SHQueryUserNotificationState`) and restores it on exit.
- **Native 1 Hz Hardware Telemetry:**
  - Background `Condvar`-timed thread reading native Win32/PDH APIs: **CPU load %** & **dynamic clock (GHz)**, **thermal zone °C** with color-coded status chip, **60-second Catmull-Rom gradient CPU chart** with `Peak` badge and hover crosshair tooltip, **GPU 3D load %**, **VRAM usage** (dedicated/shared) & native GPU temperature when exposed, **Memory**, **Storage `C:`**, auto-hiding **Battery**, **Network Down/Up**, and **System Uptime**.
- **Quick Launch with Real Windows Icons:**
  - `44×44` tiles displaying lazily cached Windows Shell icons (`.exe`, `.lnk` target resolution without shortcut arrows, and letter fallback), hover lift, left-click launch, right-click remove.
- **Modern Fluent / Dynamic Island UI & Themes:**
  - Built-in **Dark**, **Light**, and **Custom** themes (color pickers + 5 presets) with tonal borderless cards and runtime Windows system typography (`Segoe UI Variable` / `Segoe UI` + `Cascadia Mono` / `Consolas`, falling back gracefully if missing).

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

### Option 3: Build from Source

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
- `--demo` (or `NOTCH_DEMO=1`): Uses a temporary config folder (leaves your real `config.json` untouched) and populates Quick Launch with built-in Windows apps only.
- `--demo-fixed`: Combines `--demo` with deterministic synthetic telemetry values for reproducible screenshots/demos.
- `--perf` (or `NOTCH_PERF=1`): Logs 1 Hz FPS, `update()` timings, repaint/ViewportCommand counts, and per-thread `GetThreadTimes` CPU stats to `%TEMP%\notchelemetry_perf.log`.
- `--debug-anim`: Logs per-frame close-animation diagnostics to `%TEMP%\notchelemetry_debug_anim.log`.

---

## Privacy & Data

- **100% local:** NOTCHelemetry makes **no network connections**, sends **zero telemetry** anywhere, and requires **no Administrator privileges**.
- **What it reads locally:** Standard Windows Performance Data Helper (PDH) CPU, GPU engine/adapter memory, and thermal zone counters, `GlobalMemoryStatusEx`, `GetDiskFreeSpaceExW` (`C:`), `GetSystemPowerStatus`, `GetIfTable2` (aggregate network byte counters), `GetTickCount64` (uptime), display topology (`EnumDisplayMonitors` / `GetDpiForMonitor`), and foreground fullscreen state (`SHQueryUserNotificationState`).
- **Where it stores data:** User preferences and Quick Launch shortcut paths are saved locally in `%APPDATA%\NOTCHelemetry\config.json`.
- **Uninstalling & deleting data:**
  1. Uninstall **NOTCHelemetry** from Windows **Settings → Apps → Installed apps**.
  2. To remove saved settings as well, delete `%APPDATA%\NOTCHelemetry`.

---

## Known Limitations

- **Thermal sensor availability varies by hardware:** Windows exposes ACPI thermal zones via PDH (`\Thermal Zone Information(*)\Temperature`). Some desktop motherboards, iGPUs, dGPUs (which require vendor SDKs or Administrator access for core temperature), or VMs do not publish ACPI thermal zones; in those cases CPU temperature shows `—` (`No sensor`) and GPU temperature is gracefully omitted without affecting other metrics.
- **Windows-only:** Built directly on Win32 / PDH / Shell COM APIs.

---

## Contributing, Security & License

- **Contributing:** See [CONTRIBUTING.md](CONTRIBUTING.md) and our [Code of Conduct](CODE_OF_CONDUCT.md).
- **Security:** Report vulnerabilities privately via [SECURITY.md](SECURITY.md) (GitHub Private Vulnerability Reporting).
- **License:** [MIT License](LICENSE) — Copyright © 2026 **MarlGian**.
- **Third-Party Notices & Credits:** See [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md). UI design direction adapted from [unslop](https://heydamir.design/unslop) by Damir Sokolovsky (`@heydamir`), [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/).
