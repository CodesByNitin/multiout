<div align="center">

<img src="assets/branding/logo.svg" alt="MultiOut logo" width="84" height="84">

# MultiOut

**One audio source. Multiple devices. Complete control.**

Lightweight Windows desktop utility that mirrors system audio to multiple wired, USB, HDMI, DisplayPort, and Bluetooth playback devices simultaneously — with independent volume, mute, balance, and delay controls, and **no virtual audio driver required**.

<p>
  <a href="LICENSE"><img alt="License: MIT" src="https://img.shields.io/badge/license-MIT-3B82F6?style=flat-square&amp;labelColor=181B22"></a>
  <img alt="Windows 10 and 11 x64" src="https://img.shields.io/badge/Windows-10%20%2F%2011%20x64-3B82F6?style=flat-square&amp;labelColor=181B22&amp;logo=windows11&amp;logoColor=white">
  <img alt="Rust 1.92+" src="https://img.shields.io/badge/Rust-1.92%2B-60A5FA?style=flat-square&amp;labelColor=181B22&amp;logo=rust&amp;logoColor=white">
  <img alt="Tauri 2.13" src="https://img.shields.io/badge/Tauri-2.13-34D399?style=flat-square&amp;labelColor=181B22&amp;logo=tauri&amp;logoColor=white">
  <a href="https://github.com/CodesByNitin/multiout/actions/workflows/ci.yml"><img alt="CI" src="https://github.com/CodesByNitin/multiout/actions/workflows/ci.yml/badge.svg"></a>
  <a href="https://github.com/CodesByNitin/multiout/issues"><img alt="Issues" src="https://img.shields.io/github/issues/CodesByNitin/multiout?style=flat-square&amp;labelColor=181B22&amp;color=3B82F6"></a>
</p>

<p>
  <a href="#highlights">Highlights</a> ·
  <a href="#screenshots">Screenshots</a> ·
  <a href="#features">Features</a> ·
  <a href="#how-it-works">How it works</a> ·
  <a href="#installation">Install</a> ·
  <a href="#build-from-source">Build</a> ·
  <a href="#troubleshooting">Troubleshooting</a> ·
  <a href="#roadmap">Roadmap</a>
</p>

</div>

<p align="center">
  <img src="assets/banners/github-banner.png" alt="MultiOut: lightweight multi-device audio router for Windows with Rust and Tauri 2" width="100%">
</p>

<table align="center">
  <tr>
    <td align="center" width="25%"><h3>4.25 MiB</h3>standalone release binary<br><sub>LTO · stripped · x64</sub></td>
    <td align="center" width="25%"><h3>1.48 MiB</h3>per-user NSIS installer<br><sub>no admin rights required</sub></td>
    <td align="center" width="25%"><h3>0</h3>virtual audio drivers<br><sub>native Windows WASAPI</sub></td>
    <td align="center" width="25%"><h3>25 / 25</h3>automated tests passing<br><sub>22 unit · 3 integration</sub></td>
  </tr>
</table>

<sub>Binary sizes and test counts were measured on Windows 11 25H2 (build 26200) with <code>rustc 1.101.0</code>. See <a href="docs/TESTING.md">TESTING.md</a> for full verification details.</sub>

---

## About MultiOut

Windows sends audio to a single default playback device at a time. When two people want to listen to the same movie or YouTube video on wired headphones and a Bluetooth headset, or when you want sound on both laptop speakers and external USB speakers, Windows offers no simple built-in multi-output mixer.

**MultiOut** solves that directly in user space using Windows Core Audio (WASAPI):

- Your **default Windows playback device** keeps playing normally with zero extra delay.
- MultiOut captures system audio in real time (excluding its own process to prevent feedback loops) and mirrors it to any combination of **secondary playback devices**.
- Each secondary output gets its own thread, lock-free ring buffer, sample-rate converter, clock-drift corrector, volume slider, mute toggle, balance control, and delay compensation.

No virtual cables to install, no background driver services, no accounts, and no telemetry.

## Highlights

<table>
  <tr>
    <td width="33%" valign="top">
      <b>Pre-volume capture</b><br>
      Uses WASAPI Process Loopback (excluding MultiOut's own PID) on Windows 10 build 20348+ and Windows 11, so lowering or muting the primary speaker never silences your mirrored headphones. Falls back to endpoint loopback on older builds.
    </td>
    <td width="33%" valign="top">
      <b>Independent per-device mixer</b><br>
      Every secondary output has its own 0–100% perceptual volume curve, 10 ms click-free gain smoothing, mute toggle, stereo balance, and 0–2000 ms delay compensation applied inside its own render pipeline.
    </td>
    <td width="33%" valign="top">
      <b>Adaptive clock-drift sync</b><br>
      Independent hardware clocks slowly drift apart over time. Each output runs a PI drift controller (±1000 ppm) driving a streaming 4-point Catmull-Rom cubic resampler to keep buffers aligned without clicks or jumps.
    </td>
  </tr>
</table>

## Features

Verified against the current `v1.0.0` implementation:

**Audio engine**
- Simultaneous mirroring from system playback to multiple secondary outputs (wired, USB, HDMI, DisplayPort, Bluetooth, S/PDIF, line-out).
- Pre-volume Process Loopback capture (`PROCESS_LOOPBACK_MODE_EXCLUDE_TARGET_PROCESS_TREE`) preventing feedback loops and double playback on the default device.
- Automatic runtime fallback to shared-mode endpoint loopback on older Windows 10 builds (with optional master-volume dB compensation and soft limiting).
- Per-device lock-free SPSC ring buffers, MMCSS `Pro Audio` thread priority, and zero heap allocations in real-time audio loops.
- Format decoding/encoding (`u8`, `i16`, `i24`, `i32`, `f32`, `f64`), mono/stereo/ITU multichannel fold-down & fan-out, and anti-aliased resampling across mismatched sample rates (e.g., 44.1 / 48 / 96 kHz).
- Independent 0–100% volume (quadratic perceptual curve with 10 ms linear ramping), mute/unmute, stereo balance (`L — C — R`), and global mirror volume/mute.
- Per-device compensation delay (`0–2000 ms`) with click-free splice transitions for large changes (`> 10 ms`) and live diagnostics (WASAPI latency, buffer fill, drift ppm, underruns/overruns).

**Device management**
- Real-time endpoint enumeration via `IMMDeviceEnumerator` with stable Windows endpoint ID tracking (never list indices).
- Device classification using `PKEY_AudioEndpoint_FormFactor`, `JackSubType`, and enumerator metadata (Speakers, Headphones, Headset, Bluetooth, USB, HDMI, DisplayPort, S/PDIF, Line Out).
- Event-driven `IMMNotificationClient` watcher on a dedicated MTA background thread (coalescing burst plug/unplug and Bluetooth events).
- Fault isolation: a failing or unplugged secondary device enters `Reconnecting` with bounded backoff while healthy outputs keep playing uninterrupted.
- Safe handling of default-device switches during playback (automatically removes any mirror pointing at the new default device to prevent echo/double-playback).

**Desktop experience**
- Compact Windows 11-inspired utility (`520×680`, resizable down to `420×500`) with Dark (default), Light, and System themes.
- Saved output profiles (save, load, delete device selections, volumes, balances, and delays).
- Atomic JSON config persistence with debounced slider writes and corruption recovery under `%APPDATA%\com.multiout.app\config.json`.
- Minimize to system tray with quick Open, Start/Stop Mirroring, Mute All, and Quit actions.
- Optional Start with Windows (autostart), Remember last session, configurable global shortcuts (`Ctrl+Alt+M` toggle mirroring, `Ctrl+Alt+Shift+M` mute all), and single-instance enforcement.

## Screenshots

<table>
  <tr>
    <td align="center" width="33%" valign="top">
      <img src="assets/screenshots/main-window.png" alt="MultiOut main window mirroring system audio to two playback devices in pre-volume mode" width="100%"><br>
      <sub><b>Live multi-device mirroring</b><br>Primary stays untouched while audio mirrors to selected outputs with <code>Pre-vol</code> capture.</sub>
    </td>
    <td align="center" width="33%" valign="top">
      <img src="assets/screenshots/device-controls.png" alt="MultiOut expanded device card showing balance, delay compensation, and live drift diagnostics" width="100%"><br>
      <sub><b>Per-device tuning &amp; telemetry</b><br>Balance, delay presets (<code>0 / 120 / 180 ms</code>), buffer fill, drift trim, and drop counters.</sub>
    </td>
    <td align="center" width="33%" valign="top">
      <img src="assets/screenshots/settings.png" alt="MultiOut settings modal showing theme selector and audio engine options" width="100%"><br>
      <sub><b>Engine &amp; system settings</b><br>Dark/Light/System theme, buffer cushion, process loopback, drift sync, and auto-reconnect.</sub>
    </td>
  </tr>
</table>

<sub>Real captures from Windows (dark theme). Light-theme captures and a short demo clip are planned.</sub>

## How it works

```text
Apps (Chrome, Spotify, Games, Video...)
          │
          ▼
 Windows Audio Engine (Shared Mode)
   ├──► Default Output Device (plays directly via Windows — primary, untouched)
   │
   └──► Capture Thread [MMCSS: Pro Audio]
          • Process Loopback excluding MultiOut's PID (fallback: endpoint loopback)
          • Decode to canonical interleaved f32
          • Non-blocking fan-out to N lock-free SPSC ring buffers
               │
               ├──► Render Thread #1 [MMCSS: Pro Audio] ──► Wired / USB / HDMI
               │      PI drift trim → channel map → cubic resampler → gain ramp
               │
               └──► Render Thread #2 [MMCSS: Pro Audio] ──► Bluetooth Headphones
                      PI drift trim → channel map → cubic resampler → gain ramp
```

Every output thread owns its COM apartment (`COINIT_MULTITHREADED`), `IAudioClient`, and DSP state. UI controls communicate strictly via atomics; telemetry snapshots are only emitted while mirroring is active, the window is visible, and meters are enabled.

Deep technical references:
- [docs/RESEARCH.md](docs/RESEARCH.md) — prior-art analysis, WASAPI findings, library comparison, and license review.
- [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) — thread topology, IPC boundary, security posture, and module layout.
- [docs/AUDIO_ENGINE.md](docs/AUDIO_ENGINE.md) — ring buffers, channel mapping, resampling, gain smoothing, and drift math.

## Installation

> [!NOTE]
> **This repository is currently private** — the `v1.0.0` release binaries are attached on the [Releases page](https://github.com/CodesByNitin/multiout/releases) for authorized users, or you can build locally using [Build from source](#build-from-source) below.

Two Windows x64 bundle types are produced by the build:

| Package | File | Notes |
| --- | --- | --- |
| **Installer (recommended)** | `MultiOut_1.0.0_x64-setup.exe` | Per-user NSIS installer (`1.48 MiB`). Adds Start Menu entry and clean uninstall. No administrator rights required. |
| **Portable executable** | `multiout.exe` | Standalone release binary (`4.25 MiB`). Run directly from any folder. |

> [!NOTE]
> Windows builds are currently **unsigned**. Windows SmartScreen may display *"Windows protected your PC"* on first launch; verify the file came from the official repository/build, then click **More info → Run anyway**.

**Requirements:** Windows 10 (build 20348+ recommended for pre-volume capture; older Win10 uses endpoint loopback fallback) or Windows 11, x64, and Microsoft Edge WebView2 Runtime (built into Windows 11 and modern Windows 10).

## Build from source

### Prerequisites

- **Windows 10 or Windows 11 (x64)**
- **Rust stable** — `1.92+` (`rust-version = "1.92"`, required by `tauri 2.13.1`, `tao 0.38.0`, and `wry 0.58.2`)
- **Visual Studio 2022 Build Tools** with the **Desktop development with C++** workload and Windows 10/11 SDK
- **Node.js 20+** (`npm` — on PowerShell with script execution restricted, use `npm.cmd`)

### Commands

```powershell
git clone https://github.com/CodesByNitin/multiout.git
cd multiout
npm.cmd install

# Frontend type-check & production build
npm.cmd run typecheck
npm.cmd run build

# Rust checks & automated tests
cd src-tauri
cargo fmt -- --check
cargo clippy --all-targets -- -D warnings
cargo test

# Run desktop app in development mode
cd ..
npm.cmd run tauri -- dev

# Build optimized release binary and NSIS installer
npm.cmd run tauri -- build --bundles nsis
```

Build outputs:
- Release executable: `src-tauri/target/release/multiout.exe`
- NSIS installer: `src-tauri/target/release/bundle/nsis/MultiOut_1.0.0_x64-setup.exe`

*(Optional MSI bundle: run `npm.cmd run tauri -- build --bundles msi`.)*

## Usage guide

1. Launch **MultiOut**. Your current Windows default playback device appears at the top as **Primary**.
2. Check one or more devices under **Mirror outputs** (for example, wired headphones, USB speakers, or Bluetooth headphones).
3. Click **Start Mirroring**. Audio continues playing normally on the primary device and mirrors to every selected secondary device.
4. Adjust each device's **volume slider** or **mute button** independently.
5. Click the **tune icon** (`SlidersHorizontal`) on any device card to adjust **stereo balance**, **delay compensation (`0–2000 ms`)**, or inspect live latency/buffer/drift diagnostics.
6. Use the **bookmark icon** in the header to save or switch output profiles, and the **gear icon** for themes, buffer cushion, autostart, tray behavior, and global shortcuts.

## Troubleshooting

<details>
<summary><b>Common issues & fixes</b></summary>

| Problem | Likely cause & fix |
| --- | --- |
| **No secondary output devices listed** | Only the default playback endpoint is active. Connect wired/USB headphones, pair and connect a Bluetooth output, or attach an HDMI/DP monitor, then click **Refresh**. |
| **"Select at least one output device other than the default"** | The Windows default device is played directly by Windows and cannot be selected as a mirror target. Select at least one additional device. |
| **Bluetooth headset disconnects or audio drops** | Healthy outputs keep playing. The affected card shows `Reconnecting` and retries automatically when Windows reports the device active again. If it stays offline, reconnect in Windows Bluetooth settings. |
| **No audio reaches mirrored devices** | Some games/DAWs hold **WASAPI Exclusive Mode** and DRM-protected video streams (PlayReady/HDCP) block loopback capture. Test with standard browser audio (e.g., YouTube in Chrome) and confirm the secondary output is not muted. |
| **Bluetooth lags behind wired/laptop speakers** | Windows Core Audio cannot delay the primary default device without a virtual driver, and Bluetooth codec buffering (~100–300 ms) is hidden from Windows APIs. For best alignment, add delay (`120–180 ms` quick presets or custom ms) to faster **secondary** outputs, or set your slowest device as the Windows default. |
| **Crackling or dropouts on Bluetooth** | Open **Settings → Audio Engine** and raise **Base buffer cushion** (e.g., `60–100 ms`), and confirm **Adaptive clock-drift correction** is enabled. |
| **Access denied / device in use** | Another application has exclusive control of the endpoint. Disable exclusive mode temporarily in Windows Sound properties (*Advanced → Allow applications to take exclusive control*) or close the other app. |
| **Global shortcut failed to register** | Another program already owns that hotkey combination. Change **Toggle shortcut** or **Mute all shortcut** in **Settings**. |
| **SmartScreen warns on launch** | Current release builds are unsigned. Click **More info → Run anyway** only for files built from or downloaded from the official repository. |

</details>

<details>
<summary><b>Shortcuts & local data</b></summary>

| Setting | Default |
| --- | --- |
| Toggle Start / Stop Mirroring | `Ctrl+Alt+M` |
| Mute / Unmute All Mirrors | `Ctrl+Alt+Shift+M` |
| Configuration file | `%APPDATA%\com.multiout.app\config.json` |
| Corrupt-config backup | `%APPDATA%\com.multiout.app\config.json.corrupt` |

Shortcuts can be customized or cleared in **Settings → System & Shortcuts**.

</details>

## Technology stack

- **Backend**: Rust (edition 2024), [Tauri 2](https://tauri.app/) (`2.13`), [`wasapi`](https://crates.io/crates/wasapi) (`0.29`), [`windows`](https://crates.io/crates/windows) (`0.101`), `tokio`, `serde`, `thiserror`, `tracing`.
- **Frontend**: React 19, TypeScript (strict mode), Vite 6, Tailwind CSS 3, [Lucide](https://lucide.dev/) icons.
- **Packaging**: Tauri NSIS bundler (optional MSI).

See [docs/DEPENDENCIES.md](docs/DEPENDENCIES.md) for the complete direct dependency and license inventory.

## Project structure

```text
multiout/
├── assets/
│   ├── banners/            # GitHub social preview / README banner
│   ├── branding/           # Vector SVG and raster PNG app logos
│   └── screenshots/        # Optimized UI screenshots shown in README
├── docs/                   # Research, architecture, audio engine, testing, deps
├── src/                    # React + TypeScript strict frontend
│   ├── components/         # Shared UI primitives (icons, slider, toggle)
│   ├── features/           # DeviceCard, ProfilesPopover, SettingsModal
│   ├── hooks/              # Tauri event bridge & state hook
│   ├── services/           # Typed IPC invoke wrappers
│   └── types/              # Shared TypeScript DTO definitions
├── src-tauri/              # Rust + Tauri 2 backend
│   ├── capabilities/       # Minimal Tauri permission grants (no shell/fs)
│   ├── icons/              # Multi-resolution PNG/ICO app icons
│   ├── src/
│   │   ├── audio/          # buffer, capture, engine, mixer, output, resampler, sync
│   │   ├── commands/       # Validated IPC command handlers
│   │   ├── config/         # Atomic JSON persistence & profiles
│   │   ├── devices/        # Enumeration, classification, MTA notifications, manager
│   │   ├── errors/         # Structured error mapping (HRESULT → user messages)
│   │   └── events/         # Typed event emission
│   └── tests/              # Config, enumeration, and engine lifecycle integration tests
├── .github/                # Issue/PR templates, CI workflow, Dependabot
├── CONTRIBUTING.md
├── CODE_OF_CONDUCT.md
├── SECURITY.md
├── CHANGELOG.md
└── LICENSE
```

## Privacy

MultiOut has **no accounts, no analytics, and no telemetry**. It makes no outbound network requests during normal operation. Settings and saved profiles remain strictly on your computer at `%APPDATA%\com.multiout.app\config.json`.

## Roadmap

**Completed (`v1.0.0`)**
- [x] Real-time WASAPI capture (pre-volume process loopback exclude-self + endpoint fallback)
- [x] Simultaneous multi-output fan-out with per-device lock-free SPSC ring buffers
- [x] Independent volume, mute, stereo balance, smooth gain ramping, and delay compensation (`0–2000 ms`)
- [x] Format/channel conversion, cubic resampling, and PI clock-drift correction (`±1000 ppm`)
- [x] Event-driven device hot-plug notifications, auto-reconnect, and default-device switch protection
- [x] Saved profiles, dark/light/system themes, system tray, autostart, and global shortcuts
- [x] Unit & integration test suite (25 / 25 passing), zero-warning Clippy, and Windows NSIS installer

**Planned**
- [ ] Physical hardware acoustic verification & published idle CPU/RAM measurements across wired, USB, HDMI, and Bluetooth devices
- [ ] Real application screenshots and short demo clip in `assets/`
- [ ] Switch repository to public & add light-theme screenshot / demo clip in `assets/`

**Potential future extensions**
- [ ] Per-application audio routing (architecture reserves `CaptureSource::ApplicationProcess { pid }`)
- [ ] Per-device EQ / audio effects stage
- [ ] Code signing for Windows releases

## Contributing

Contributions, bug reports, and hardware test reports are welcome. Read [CONTRIBUTING.md](CONTRIBUTING.md) and our [Code of Conduct](CODE_OF_CONDUCT.md) before opening a pull request. For security issues, see [SECURITY.md](SECURITY.md).

## License

Licensed under the [MIT License](LICENSE). All direct dependencies are permissively licensed (MIT / Apache-2.0 / ISC); see [docs/DEPENDENCIES.md](docs/DEPENDENCIES.md).

## Acknowledgements

MultiOut is built on [Rust](https://www.rust-lang.org/), [Tauri](https://tauri.app/), [windows-rs](https://github.com/microsoft/windows-rs), [wasapi-rs](https://github.com/HEnquist/wasapi-rs), [React](https://react.dev/), [Tailwind CSS](https://tailwindcss.com/), and [Lucide](https://lucide.dev/).

Prior-art architectural research drew on public documentation and source inspection of [Eververdants/AppAudioRouter](https://github.com/Eververdants/AppAudioRouter) (MIT), [sugumar247/SoundSync](https://github.com/sugumar247/SoundSync) (MIT), and [RustAudio/cpal](https://github.com/RustAudio/cpal) (Apache-2.0), as well as conceptual WASAPI pitfall notes from `FulminataXII/MultiRoute` (no license — zero code copied). No third-party project endorses MultiOut.

## Support & community

- **Bug reports**: [Open a bug report](https://github.com/CodesByNitin/multiout/issues/new?template=bug_report.yml)
- **Feature requests**: [Suggest a feature](https://github.com/CodesByNitin/multiout/issues/new?template=feature_request.yml)
- **All issues**: [github.com/CodesByNitin/multiout/issues](https://github.com/CodesByNitin/multiout/issues)

---

<p align="center"><strong>MultiOut</strong> — Lightweight multi-device audio routing for Windows.</p>
