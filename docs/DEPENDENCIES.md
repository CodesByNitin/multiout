# Dependency & License Inventory

All direct dependencies used by MultiOut carry permissive open-source licenses compatible with MIT distribution. No GPL/LGPL/AGPL code and no unlicensed source code (such as `FulminataXII/MultiRoute`) is included in this repository.

## Rust Backend (`src-tauri/Cargo.toml`)

| Crate | Version | License | Purpose |
| --- | --- | --- | --- |
| `tauri` | `2.13` | MIT / Apache-2.0 | Desktop window shell, IPC, system tray |
| `tauri-build` | `2.8` | MIT / Apache-2.0 | Build-time Tauri resource embedding |
| `tauri-plugin-autostart` | `2.7` | MIT / Apache-2.0 | Launch at Windows sign-in |
| `tauri-plugin-global-shortcut` | `2.4` | MIT / Apache-2.0 | Global hotkeys (toggle mirroring, mute all) |
| `tauri-plugin-single-instance` | `2.5` | MIT / Apache-2.0 | Prevent duplicate running instances |
| `wasapi` | `0.29` | MIT | Safe Rust `IMMNotificationClient` device notifications |
| `windows` | `0.101` | MIT / Apache-2.0 | Core Audio, WASAPI, process loopback, MMCSS, property store |
| `windows-core` | `0.101` | MIT / Apache-2.0 | COM interfaces and `#[implement]` macro |
| `serde` / `serde_json` | `1.0` | MIT / Apache-2.0 | Config & IPC serialization |
| `thiserror` | `2.0` | MIT / Apache-2.0 | Structured error hierarchy |
| `tokio` | `1.55` | MIT | Non-real-time event debouncing & telemetry publishing |
| `tracing` / `tracing-subscriber` | `0.1` / `0.3` | MIT | Structured logging |
| `dirs` | `6.0` | MIT / Apache-2.0 | Per-user OS configuration directory lookup |
| `tempfile` (dev) | `3.19` | MIT / Apache-2.0 | Isolated config persistence tests |

## Frontend (`package.json`)

| Package | Version | License | Purpose |
| --- | --- | --- | --- |
| `react` / `react-dom` | `^19.0.0` | MIT | UI rendering |
| `@tauri-apps/api` | `^2.13.0` | MIT / Apache-2.0 | Tauri IPC client |
| `@tauri-apps/plugin-autostart` | `^2.7.0` | MIT / Apache-2.0 | Autostart plugin bindings |
| `@tauri-apps/plugin-global-shortcut` | `^2.4.1` | MIT / Apache-2.0 | Global shortcut plugin bindings |
| `lucide-react` | `^1.0.0` | ISC | Crisp vector icons |
| `tailwindcss` (dev) | `^3.4.17` | MIT | Utility CSS styling |
| `vite` / `@vitejs/plugin-react` (dev) | `^6.3.5` / `^4.4.1` | MIT | Dev server & bundler |
| `typescript` (dev) | `^5.8.3` | Apache-2.0 | Strict static typing |

## Architectural References (No Copied Code)

- `Eververdants/AppAudioRouter` (MIT) — process-loopback activation pattern, PI drift-correction concept, MMCSS usage.
- `sugumar247/SoundSync` (MIT) — empirical discovery of pre-volume process loopback (`EXCLUDE_TARGET_PROCESS_TREE`) and background MTA notification thread hygiene.
- `FulminataXII/MultiRoute` (no license / all rights reserved) — **concepts and pitfalls only** (event-driven loopback silence stall, consumer-side ring skip, split smooth vs. splice delay). Zero source code copied or translated.
