# Changelog

All notable changes to **MultiOut** will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [1.0.0] - 2026-12-29

Initial open-source release of **MultiOut** for Windows 10/11 (x64).

### Added
- Native Rust + Tauri 2 Windows desktop application with compact Fluent-inspired UI (dark default, light, and system themes).
- Real-time WASAPI system audio capture preferring pre-volume Process Loopback (`PROCESS_LOOPBACK_MODE_EXCLUDE_TARGET_PROCESS_TREE` excluding MultiOut's PID on Windows 10 build 20348+ / Windows 11) with automatic endpoint-loopback fallback.
- Simultaneous fan-out to multiple secondary playback devices via per-device lock-free, cache-line-aligned, frame-atomic SPSC ring buffers.
- Dedicated MMCSS `Pro Audio` render worker per output endpoint with isolated fault handling and automatic reconnection backoff.
- Independent per-device controls: 0–100% perceptual volume curve with 10 ms click-free smoothing, mute/unmute, stereo balance (`L — C — R`), and compensation delay (`0–2000 ms`) with click-free splice transitions for large adjustments.
- Global mirrored-output master volume and mute controls.
- Format conversion (`u8`, `i16`, `i24`, `i32`, `f32`, `f64`), mono/stereo/ITU multichannel channel mapping, Butterworth anti-aliasing low-pass filter, and streaming 4-point Catmull-Rom cubic fractional resampler.
- Adaptive PI clock-drift controller (`±1000 ppm`, ±3 ms smooth band, 2-cycle jitter guard).
- Event-driven `IMMNotificationClient` device watcher on a dedicated MTA thread with stable Windows endpoint ID tracking, device-type classification, and safe handling of default-device transitions.
- Saved output profiles, atomic JSON configuration persistence (`%APPDATA%\com.multiout.app\config.json`) with debounced slider writes and corruption backup, system tray integration, single-instance guard, optional autostart, and configurable global shortcuts (`Ctrl+Alt+M`, `Ctrl+Alt+Shift+M`).
- Unit tests (22) covering ring buffer integrity, mixer math, format/channel conversion, resampling, 30-minute simulated drift soaks, device classification/management, config persistence, and HRESULT error mapping; plus integration tests (3) for config persistence, live Windows `IMMDeviceEnumerator` enumeration, and engine lifecycle.
- Per-user NSIS Windows x64 installer packaging (`MultiOut_1.0.0_x64-setup.exe`, `1.48 MiB`) and standalone release binary (`multiout.exe`, `4.25 MiB`).
- Repository documentation, research study, architecture/audio-engine specs, testing checklist, dependency/license inventory, issue/PR templates, CI workflow, and Dependabot configuration.

### Security
- Minimal Tauri 2 capability file (`src-tauri/capabilities/default.json`) with no shell execution or unrestricted filesystem access.
- Strict backend validation and clamping of all IPC inputs.
