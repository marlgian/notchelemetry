# Contributing to NOTCHelemetry

Thank you for your interest in contributing to **NOTCHelemetry**!

## Development Setup (Windows)

- **Rust (stable)** via [rustup](https://rustup.rs/) with the `x86_64-pc-windows-msvc` toolchain
- **Microsoft C++ Build Tools** (Visual Studio Build Tools with *Desktop development with C++*)
- **Optional:** [WiX Toolset v3.14](https://github.com/wixtoolset/wix3/releases) if you want to build the `.msi` installer locally

## Common Commands

```powershell
# Format code
cargo fmt

# Lint (CI enforces zero warnings)
cargo clippy --all-targets -- -D warnings

# Run unit tests
cargo test

# Release build
cargo build --release

# Launch in safe demo mode (does not touch your %APPDATA%\NOTCHelemetry\config.json)
cargo run -- --demo --demo-fixed
```

## Design & Performance Guardrails

- **Windows-only, lean dependencies:** Prefer native Win32 / PDH APIs over heavy crates.
- **Zero resting repaints:** Keep animations strictly interaction-driven; do not add ambient/idle timers or unconditional `request_repaint()` calls.
- **Backward-compatible `config.json`:** Every new field in `AppConfig` must use `#[serde(default)]`.
- **No personal or machine-specific paths:** Always resolve system paths via environment variables (`%SystemRoot%`, `%APPDATA%`, `std::env::temp_dir()`) and keep tests self-contained.

## Pull Request Checklist

- [ ] `cargo fmt --check` passes
- [ ] `cargo clippy --all-targets -- -D warnings` passes with zero warnings
- [ ] `cargo test` passes
- [ ] `cargo build --release` succeeds with zero warnings
- [ ] Changes keep resting CPU near 0% and preserve all 4 dock edges and Dark / Light / Custom themes
- [ ] Updated `CHANGELOG.md` under `[Unreleased]` for user-visible changes

## Reporting Bugs

Please open a [Bug Report](https://github.com/marlgian/notchelemetry/issues/new?template=bug_report.md) with your Windows version, display DPI scaling, hardware details, and steps to reproduce.
