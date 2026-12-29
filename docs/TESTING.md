# MultiOut — Testing Strategy & Manual Hardware Checklist

## 1. Automated Unit Tests (`cargo test --lib`)

| Module | What Is Verified |
| --- | --- |
| `audio::mixer` | Perceptual volume curve endpoints & monotonicity; stereo balance unity ceiling (no clipping); smooth linear gain ramp convergence & zero discontinuity; mute gate fade-out/fade-in; soft limiter pass-through below knee and asymptotic ceiling above knee. |
| `audio::buffer` | Push/pop exact frame atomicity; wrap-around across ring boundary; rejection of oversized partial writes (overrun counter increments); consumer `skip_frames`; empty/full edge cases; multi-threaded SPSC stress test with zero torn frames. |
| `audio::resampler` | Exact 48 kHz → 48 kHz unity passthrough; 44.1 kHz → 48 kHz and 48 kHz → 44.1 kHz sine frequency & frame-count accuracy; 96 kHz → 48 kHz downsampling with anti-aliasing filter stability; continuous phase continuity across variable chunk sizes; mono → stereo, stereo → mono, and 5.1/7.1 → stereo channel conversion. |
| `audio::synchronization` | PI controller convergence on simulated ±50 ppm, ±200 ppm, and +500 ppm clock drift over a simulated 30-minute soak (zero underruns/overruns, bounded steady-state error < 1 ms); deadband/2-cycle jitter guard rejecting single-packet phase spikes; immediate discrete settle on >10 ms delay change; smooth convergence on ≤10 ms delay change; `reset_clock` preventing windup after idle gap. |
| `config` | Serialization/deserialization round-trip (JSON); atomic save/load; schema defaults; profile add/update/delete; input sanitization (clamping out-of-range volume/delay/balance, rejecting invalid IDs). |
| `devices` | Device type classification heuristic tests (wired headphones, speakers, Bluetooth, USB, HDMI, DisplayPort, SPDIF); selection state reconciliation across plug/unplug and default-device transitions. |

## 2. Automated Integration Tests (`cargo test --tests`)

- `tests/device_enumeration.rs`: Calls the real Windows `IMMDeviceEnumerator` (gracefully skips with clear notice on headless machines with zero active endpoints), validates non-empty unique endpoint IDs, friendly names, default endpoint identification, and notification registration/unregistration without panics or leaks.
- `tests/engine_lifecycle.rs`: Tests engine state transitions (`Idle → Running → Stopping → Idle`), invalid input rejection, clean shutdown with no orphaned threads, and real loopback initialization probe where audio endpoints exist.
- `tests/config_persistence.rs`: Round-trips real files in a temporary directory and verifies recovery from corrupt JSON config files.

## 3. Manual Hardware Testing Checklist

> Hardware acoustic verification requires physical playback devices and ears/loopback microphones. Mark items verified **only** after actually executing them on the target device combination.

### Environment Setup
- [ ] Windows 10 (build 20348+ for process loopback; also test fallback on older Win10 if available) or Windows 11 x64.
- [ ] Verify exact build version in Settings → Diagnostics panel (`Process Loopback` vs `Endpoint Loopback Fallback`).

### Device Matrix
- [ ] **Laptop built-in speakers (primary) + Wired 3.5 mm headphones (secondary)**: Start mirroring, play YouTube in Chrome; confirm simultaneous audio with no echo on primary.
- [ ] **Laptop speakers (primary) + USB headset/speakers (secondary)**: Confirm simultaneous audio; verify sample-rate mismatch handling (e.g., set USB to 44.1 kHz, laptop to 48 kHz in Windows Sound settings).
- [ ] **Laptop speakers (primary) + Bluetooth headphones (secondary)**: Confirm simultaneous audio; confirm Bluetooth latency hint appears; adjust delay or note offset.
- [ ] **Wired headphones (primary) + 2× Bluetooth devices (secondaries)** (if hardware available): Verify independent volume, independent mute, and independent delay adjustment.
- [ ] **HDMI / DisplayPort monitor audio + Wired/USB output**: Confirm mirroring and format conversion.
- [ ] **Mixed wired + USB + Bluetooth simultaneously (3+ outputs)**: Run 30-minute playback soak; monitor drift (ppm), buffer fill (ms), underruns, and overruns in Diagnostics.

### Behavioral Checks
- [ ] **Independent volume**: Drag Device A from 100% → 0% → 100% rapidly; confirm zero clicks/pops and Device B volume is unaffected.
- [ ] **Independent mute**: Toggle Mute on Device A; confirm instant smooth fade with zero impact on Device B.
- [ ] **Balance**: Pan Device A full left / full right; confirm only Device A pans.
- [ ] **Pre-volume independence (Win10 20348+ / Win11)**: Lower Windows master volume to 15% and mute primary; confirm secondary mirrored outputs stay at full independent loudness.
- [ ] **Feedback-loop protection**: While mirroring from Device A → Device B, switch Windows default playback device to Device B; confirm zero screeching feedback and UI updates cleanly.
- [ ] **Hot-plug disconnect**: Unplug USB headphones during mirroring; confirm other outputs continue seamlessly and UI marks USB device disconnected/reconnecting.
- [ ] **Hot-plug reconnect / Bluetooth sleep-wake**: Reconnect USB / turn Bluetooth headphones off then back on; confirm automatic recovery and resumed audio.
- [ ] **Silence / pause / resume**: Pause audio for 60 seconds, then press play; confirm app remains responsive, audio resumes cleanly, and drift ppm does not spike.
- [ ] **Live delay adjustment**: Move secondary output delay 0 → 200 ms → 50 ms → 0 ms during music playback; confirm smooth transition (no hang, no crash, other devices unaffected).
- [ ] **System sleep / resume**: Put PC to sleep while mirroring, wake up; confirm graceful recovery or clean restart.
- [ ] **Profiles & persistence**: Save a profile, close MultiOut completely, relaunch; confirm theme, devices, volumes, delays, and profiles persist.
- [ ] **Tray & autostart**: Minimize to system tray, verify low idle CPU, test global mute shortcut, toggle Start with Windows.
- [ ] **Clean install & uninstall**: Install via generated NSIS `.exe` / MSI installer, launch from Start Menu, verify zero extra background daemons or virtual drivers installed, uninstall cleanly.

## 4. Automated Verification & Build Measurements (Measured 2026-12-29)

- **Environment**: Windows 11 25H2 (build `26200.9974`, x64), `rustc 1.101.0` / `cargo 1.101.0` (`stable-x86_64-pc-windows-msvc`), VS 2022 Build Tools `17.14.47`, Windows 11 SDK `10.0.26100.0`, Node `26.15.1`.
- **Checks passed**:
  - `npm.cmd run build` (`tsc --noEmit` strict mode + `vite build`): exit `0` (`dist/assets/index-eFPxzp4D.js` = `270,414` bytes / `82.52 kB` gzip; `dist/assets/index-C8mROC3s.css` = `20,123` bytes / `4.66 kB` gzip).
  - `cargo fmt -- --check`: exit `0`.
  - `cargo clippy --all-targets -- -D warnings`: exit `0` (zero warnings).
  - `cargo test`:
    - Unit tests (`multiout_lib`): **22 passed, 0 failed** (`0.39s`), including simulated 30-minute clock-drift soaks at `+50 ppm`, `-200 ppm`, and `+500 ppm` with zero discrete jumps.
    - `tests/config_persistence.rs`: **1 passed, 0 failed** (`0.11s`).
    - `tests/device_enumeration.rs` (real Windows `IMMDeviceEnumerator`): **1 passed, 0 failed** (`3.07s`).
    - `tests/engine_lifecycle.rs`: **1 passed, 0 failed** (`0.00s`).
- **Release packaging (`tauri build --bundles nsis`)**:
  - `src-tauri/target/release/multiout.exe`: **4.25 MiB** (`4,451,840` bytes; `lto = true`, `codegen-units = 1`, `opt-level = "s"`, `strip = true`, `panic = "abort"`).
  - `src-tauri/target/release/bundle/nsis/MultiOut_1.0.0_x64-setup.exe`: **1.48 MiB** (`1,555,614` bytes; per-user NSIS installer, zero extra drivers or background services).
- **Non-blocking warning noted**:
  - Tauri CLI warns that bundle identifier `com.multiout.app` ends with `.app` (harmless on Windows; rename to e.g. `com.multiout.router` if macOS packaging is ever added).

## 5. Known Testing Limitations in Automated Sandbox

- Physical Bluetooth A2DP headsets, HDMI sinks, and USB DACs were not acoustically tested inside the automated environment. Follow Section 3 on real playback hardware before shipping broadly.
- Runtime idle CPU/RAM and clean install/uninstall should be verified interactively when running `MultiOut_1.0.0_x64-setup.exe` outside the sandbox.
- Simulated 30-minute clock-drift soak tests validate the mathematical stability of `DriftCorrector`, but cannot replace acoustic listening checks across real radio/DAC hardware.
