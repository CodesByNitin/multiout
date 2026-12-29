# MultiOut — Research & Feasibility Study

> Completed prior to implementation. Every referenced project was inspected at the source-code level and checked for license obligations before designing MultiOut.

## 1. Existing Project Comparison

| Project | Language & Stack | License | Capture Mechanism | Distribution & Buffering | Volume Control | Clock Drift & Sync | Device Hot-Plug / Recovery |
| --- | --- | --- | --- | --- | --- | --- | --- |
| [Eververdants/AppAudioRouter](https://github.com/Eververdants/AppAudioRouter) | Rust + TypeScript, Tauri 2, `windows` `0.58` | **MIT** | `ActivateAudioInterfaceAsync` with `VIRTUAL_AUDIO_DEVICE_PROCESS_LOOPBACK` + `INCLUDE_TARGET_PROCESS_TREE` (per-app PID) | Capture thread fans out `f32` chunks to per-mirror ring buffers; one render thread per mirror; MMCSS `Pro Audio` | Branch trim + source gain (session compensation) | Per-mirror PI controller (`±1000 ppm`, `Kp=100 ppm/ms`, `Ki=40 ppm/(ms·s)`) driving fractional linear interpolation; ±2 ms settle band with 2-cycle jitter guard | `IMMNotificationClient` + `duplication-mirror-failed` event isolation; failed mirror stops itself without killing primary |
| [FulminataXII/MultiRoute](https://github.com/FulminataXII/MultiRoute) (MultiMux) | C++17, Dear ImGui, WASAPI | **None (All Rights Reserved)** | Endpoint `AUDCLNT_STREAMFLAGS_LOOPBACK` on default render device | Per-device cache-line-aligned lock-free SPSC ring buffer; consumer-side `skip()` for delay drops | Native `IAudioStreamVolume` per render stream | EMA deadband controller driving `IAudioClockAdjustment::SetSampleRate` (`±2500 ppm`, 0.5 Hz hysteresis); split smooth vs mute-splice live delay | No hot-plug recovery; no default-device-change following; configurable fault isolation flag |
| [sugumar247/SoundSync](https://github.com/sugumar247/SoundSync) | C#, WPF, NAudio | **MIT** | Prefers `ProcessLoopbackCapture` (`VAD\Process_Loopback`, `EXCLUDE_TARGET_PROCESS_TREE` on self PID); falls back to `WasapiLoopbackCapture` | `BufferedWaveProvider` (100 ms, discard on overflow) per output; per-output `WasapiOut` (event sync, 30 ms) | `VolumeSampleProvider` per output; make-up gain `10^(-dB/20)` + soft limiter in fallback mode | Static `DelaySampleProvider` queue + hard discard/pad around 30 ms target ±10 ms (no adaptive rate matching) | `IMMNotificationClient` on background pool thread + WTS `SessionSwitch` (RDP) listener; stops session on capture loss |
| [RustAudio/cpal](https://github.com/RustAudio/cpal) | Rust (`windows`) | **Apache-2.0** | `AUDCLNT_STREAMFLAGS_LOOPBACK` injected when `build_input_stream` targets an `eRender` endpoint | Single callback stream; no built-in fan-out, resampling, or channel mapping | None (app responsibility) | None | Error callback only |
| [HEnquist/wasapi-rs](https://github.com/HEnquist/wasapi-rs) | Rust 2024 (`windows-core` `0.101`) | **MIT** | Shared/exclusive capture and render clients; `examples/loopback.rs` uses separate capture/render threads | Thin safe WASAPI wrapper; app provides ring buffers | Exposes `AudioSessionControl` / `SimpleAudioVolume` | Exposes `AudioClock` / `GetCurrentPadding` | `DeviceEventCallbacks` wrapping `IMMNotificationClient` |

### License Compliance Note

- **No code was copied or translated from `FulminataXII/MultiRoute`**, as that repository ships without a license grant (defaulting to all rights reserved). Only high-level architectural tradeoffs and documented Windows WASAPI pitfalls were studied.
- Ideas and hardware observations from MIT-licensed projects (`AppAudioRouter`, `SoundSync`) informed MultiOut's original Rust design.
- Dependencies chosen for MultiOut (`wasapi`, `windows`, `rubato`, `tauri`, `serde`, `tracing`, `thiserror`, `tokio`, etc.) are all permissively licensed (**MIT** and/or **Apache-2.0**).

## 2. Detailed Architecture Findings from Source Inspection

### 2.1 Pre-Volume Process Loopback vs. Endpoint Loopback

Reading `SoundSync/Services/ProcessLoopbackCapture.cs` and `AppAudioRouter/src-tauri/src/audio/duplication/activation.rs` highlights a decisive architectural advantage for Windows 10/11:

- **Endpoint loopback (`AUDCLNT_STREAMFLAGS_LOOPBACK` on an `IMMDevice`)**:
  - Whether master endpoint volume is applied *before* the loopback tap varies by audio driver (e.g., HDMI often scales with the Windows volume slider while some USB headsets do not).
  - If the user mutes or lowers the laptop speakers to 10%, mirrored Bluetooth headphones lose signal or drop to silence unless fragile dB make-up gain (`10^(-dB/20)`) is applied.
  - Captures audio rendered by *our own process* if the Windows default endpoint changes onto one of our mirrored outputs, risking an instant feedback loop.
- **Process loopback (`ActivateAudioInterfaceAsync` with `VIRTUAL_AUDIO_DEVICE_PROCESS_LOOPBACK`)**:
  - Supported on Windows 10 build 20348+ (documented minimum; `SoundSync` empirically observed it working from 19041) and all Windows 11 builds.
  - With `PROCESS_LOOPBACK_MODE_EXCLUDE_TARGET_PROCESS_TREE` targeting `std::process::id()`, one virtual capture stream receives **all other applications' audio** pre-endpoint-volume, regardless of the primary speaker's volume/mute state, and **mathematically excludes MultiOut's own mirrored output streams** from capture (eliminating feedback loops).
  - **Quirk verified in source**: `GetMixFormat` and `IsFormatSupported` return `E_NOTIMPL` on the process-loopback `IAudioClient`. The caller must pass an explicit `WAVEFORMATEX` (IEEE float32, matching the default render device's sample rate/channels, falling back to 48 kHz stereo).
  - **Fallback requirement**: Older Windows 10 builds or environments where process loopback activation fails must fall back cleanly to endpoint loopback on the default render device (while refusing to mirror back onto the default device ID and optionally exposing master-volume make-up gain).
  - **Important note on the primary device**: Even under process loopback exclude-self, MultiOut MUST NOT open a secondary render stream on the current Windows default playback device, because Windows is already playing that stream directly on the default device — mirroring onto it would double-play with comb filtering and +6 dB gain.

### 2.2 Event-Driven Loopback Silence Stall

Both `MultiRoute` and `SoundSync` (and `AppAudioRouter`'s `park_mirror`) document the same WASAPI trap:

- Event-driven loopback capture (`AUDCLNT_STREAMFLAGS_EVENTCALLBACK | AUDCLNT_STREAMFLAGS_LOOPBACK`) **stops signaling its Win32 event handle** when the captured audio source goes completely silent or pauses.
- Calling `WaitForSingleObject(event, INFINITE)` hangs the capture thread forever and prevents clean shutdown.
- **Solution**: Always use bounded waits (e.g., 50–100 ms on capture, 50 ms on render), check the shutdown flag on every timeout, never integrate idle wait duration into the drift PI controller, and output zero-filled frames via `AUDCLNT_BUFFERFLAGS_SILENT` when a device ring runs dry.

### 2.3 Clock Drift Correction Tradeoffs

Three strategies were compared:

1. **Hard drop/pad (`SoundSync`)**: Drops or inserts silence when buffer deviates by ±10 ms. Simple, but produces audible clicks/glitches and allows ±10–20 ms sawtooth wander between speakers.
2. **`IAudioClockAdjustment::SetSampleRate` (`MultiRoute`)**: Adjusts WASAPI's internal mixer clock rate directly. Zero extra CPU interpolation cost, **but** requires acquiring an extra COM interface on a matching apartment, returns undocumented `E_INVALIDARG` beyond device-specific limits, and is not uniformly supported across Bluetooth/USB/virtual endpoints.
3. **Software fractional rate matching (`AppAudioRouter`)**: A per-output PI controller observes total pipeline backlog (`device_padding + ring_frames - target_frames`) and smoothly steers a software resampling factor within `±1000 ppm` (0.1% — ~1.7 cents pitch shift, far below human detection across separate speakers). Works identically on **every** audio endpoint (wired, USB, HDMI, Bluetooth, virtual).

MultiOut chooses **Strategy 3 (PI controller + software fractional resampling)** combined with:
- Band-limited/cubic Hermite interpolation for nominal sample-rate conversion (e.g., 44.1 kHz ↔ 48 kHz ↔ 96 kHz) AND dynamic `±1000 ppm` drift tracking in a single allocation-free pass.
- A discrete **mute-ramp → buffer-splice → unmute-ramp** path for large live delay changes (> 10 ms) and sustained out-of-band recovery (confirmed over 2+ consecutive cycles so single-packet phase jitter never triggers false splices).

### 2.4 Real-Time Safety & Thread Topology

- **MMCSS `"Pro Audio"`**: `AvSetMmThreadCharacteristicsW` elevates capture and render threads so Windows scheduler preemption does not starve ring buffers.
- **Per-device SPSC ring buffers**: One lock-free, cache-line-padded, power-of-2 frame-aligned SPSC ring buffer per secondary output. A stalled or disconnected Bluetooth headset only affects its own ring buffer; healthy wired/USB devices never block.
- **Consumer-only head advancement**: Only the render thread calls `pop` / `skip_frames` / `discard_to_target`. UI/control threads only write atomic parameters (`target_delay_ms`, `volume_bits`, `balance_bits`, `muted`, `shutdown`).
- **COM apartment hygiene**: Register `IMMNotificationClient` on a dedicated MTA thread, never the UI thread, so UI blocking cannot stall Windows' audio service (`audiosrv`). Each audio thread initializes its own MTA apartment and owns its `IAudioClient` for its full lifetime.

### 2.5 Device Enumeration, Types, and Notifications

- Persistent device identity uses the Windows endpoint ID string (`IMMDevice::GetId()`), never list indices.
- Friendly name comes from `PKEY_Device_FriendlyName`.
- Device type icon classification uses `PKEY_AudioEndpoint_FormFactor` (Speakers, Headphones, Headset, LineLevel, HDMI, DisplayPort, SPDIF, DigitalAudioDisplayDevice) plus `PKEY_AudioEndpoint_JackSubType` KS GUIDs (as seen in `cpal/src/host/wasapi/device.rs`) and enumerator/name heuristics for Bluetooth (`BTHENUM` / `BTHLE` / `Bluetooth`) and USB (`USB`).
- Windows Remote Desktop / console session switches (`WM_WTSSESSION_CHANGE` / environment watcher) can swap active endpoints without regular plug/unplug notifications — worth handling cleanly alongside `IMMNotificationClient`.

### 2.6 Bluetooth Latency Reality

- `IAudioClient::GetStreamLatency()` reports only the Windows/driver buffer queue latency (typically 5–40 ms).
- Bluetooth A2DP codec encoding, RF packetization, and headphone-side jitter buffering (often 100–300 ms for SBC/AAC, 40–80 ms for aptX LL) occur **outside** Windows Core Audio's visibility and are **not reported** accurately by `GetStreamLatency()`.
- Software **cannot** make a Bluetooth device play earlier; it can only add positive delay to faster wired/USB/HDMI outputs to align them to the slowest device (note: the Windows default playback device itself cannot be delayed in software without virtual drivers, so for best sync users should either make the slowest device primary or pair multiple secondary outputs).
- MultiOut exposes per-device **measured WASAPI stream latency**, **measured ring occupancy**, **current drift correction (ppm)**, and a **configurable compensation delay (0–2000 ms)** with a quick Bluetooth preset hint.

## 3. Rust Library Comparison

| Crate | Version (2026) | License | Role & Verdict |
| --- | --- | --- | --- |
| [`wasapi`](https://crates.io/crates/wasapi) | `0.29.0` | MIT | Safe Rust wrapper over `windows-core` `0.101` for enumeration, `DeviceEventCallbacks`, `WaveFormat`, `AudioClient` helpers. **Selected** where suitable (device helpers/metadata), avoiding redundant raw COM boilerplate. |
| [`windows`](https://crates.io/crates/windows) | `0.101.0` | MIT / Apache-2.0 | Official Microsoft Rust projections matching `wasapi`'s `windows-core` `0.101` line. **Selected** for `ActivateAudioInterfaceAsync` process loopback, MMCSS `AvSetMmThreadCharacteristicsW`, `IAudioClient` real-time buffer pointers, `GetStreamLatency`, `IMMDeviceEnumerator` / `IPropertyStore` (`FormFactor`, `JackSubType`, `EnumeratorName`). |
| [`cpal`](https://crates.io/crates/cpal) | latest | Apache-2.0 | Evaluated; **not selected**. Hides process loopback, `GetCurrentPadding`, `AUDCLNT_BUFFERFLAGS_SILENT`, `GetStreamLatency`, and MMCSS control. |
| [`rubato`](https://crates.io/crates/rubato) | `5.2.0` | MIT / Apache-2.0 | Excellent offline/streaming sinc resampler, requires `audioadapter` buffers and chunk-aligned sizing. **Alternative**: For MultiOut's real-time variable-frame WASAPI render loop (where `allowed` varies every wakeup!), a **dedicated zero-allocation Catmull-Rom 4-point cubic + optional linear fallback resampler** handles arbitrary output frame counts *and* continuous `±1000 ppm` ratio adjustment directly from the ring buffer with zero intermediate chunk buffering and <1 frame added latency! (If ultra-high-ratio downsampling like 192 kHz → 44.1 kHz is needed, a preallocated 1-pole/biquad anti-aliasing low-pass filter prevents aliasing cleanly.) |
| [`ringbuf`](https://crates.io/crates/ringbuf) | `0.6.1` | MIT / Apache-2.0 | Evaluated; MultiOut implements a small, audited, frame-atomic cache-line-aligned SPSC `FrameRingBuffer` in `src/audio/buffer.rs` so partial-frame writes across channels are structurally impossible and `skip_frames` / `read_peek` semantics stay exact and unit-testable. |
| [`tauri`](https://crates.io/crates/tauri) | `2.13.1` | MIT / Apache-2.0 | Desktop shell, IPC, tray icon, autostart & global shortcut plugins. **Selected**. |
| [`tokio`](https://crates.io/crates/tokio) | `1.55.1` | MIT | Strictly for non-real-time async orchestration (debounced device refresh, telemetry emission, config saving). Never touched on audio threads. **Selected**. |
| [`tracing`](https://crates.io/crates/tracing) / `tracing-subscriber` | `0.1.45` / `0.3.24` | MIT | Structured logging with async/non-RT emission; audio threads emit atomic counters/event slots drained off-thread. **Selected**. |
| `serde`, `serde_json`, `toml`, `thiserror` | `1.x` / `2.x` | MIT / Apache-2.0 | Typed configuration persistence and structured error types. **Selected**. |

## 4. Windows API Requirements

- `mmdevapi.dll`: `IMMDeviceEnumerator`, `IMMDeviceCollection`, `IMMDevice`, `IMMNotificationClient`, `ActivateAudioInterfaceAsync`, `IActivateAudioInterfaceAsyncOperation`, `IActivateAudioInterfaceCompletionHandler`.
- `audioclient.h`: `IAudioClient`, `IAudioCaptureClient`, `IAudioRenderClient`, `IAudioClock`, `AUDCLNT_STREAMFLAGS_LOOPBACK`, `AUDCLNT_STREAMFLAGS_EVENTCALLBACK`, `AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM`, `AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY`, `AUDCLNT_BUFFERFLAGS_SILENT`.
- `audioclientactivationparams.h`: `AUDIOCLIENT_ACTIVATION_PARAMS`, `AUDIOCLIENT_PROCESS_LOOPBACK_PARAMS`, `PROCESS_LOOPBACK_MODE_EXCLUDE_TARGET_PROCESS_TREE`, `VIRTUAL_AUDIO_DEVICE_PROCESS_LOOPBACK` (Win10 20348+ / Win11; runtime fallback to endpoint loopback on older builds).
- `avrt.dll`: `AvSetMmThreadCharacteristicsW`, `AvRevertMmThreadCharacteristics` (MMCSS `"Pro Audio"`).
- `propsys.h` / `functiondiscoverykeys_devpkey.h`: `IPropertyStore`, `PKEY_Device_FriendlyName`, `PKEY_Device_EnumeratorName`, `PKEY_AudioEndpoint_FormFactor`, `PKEY_AudioEndpoint_JackSubType`.
- `ole32.dll`: `CoInitializeEx(COINIT_MULTITHREADED)`, `CoTaskMemAlloc`, `CoTaskMemFree`, `PropVariantClear`.
- `kernel32.dll`: `CreateEventW`, `SetEvent`, `WaitForSingleObject`, `CloseHandle`, `GetCurrentProcessId`.

## 5. Technical Limitations & Mitigations

| Limitation | Impact | MultiOut Mitigation |
| --- | --- | --- |
| Default playback device cannot be delayed by software without a virtual audio driver | If a fast wired speaker is the Windows default and a Bluetooth speaker is mirrored, Bluetooth will lag behind the default | Clearly indicate "Primary (Default)" in UI; recommend setting the slowest device as default or using two secondary outputs for tightest sync; allow 0–2000 ms delay on every secondary output |
| Bluetooth A2DP internal latency is invisible to Windows APIs | `GetStreamLatency()` underreports real acoustic Bluetooth latency | Expose manual compensation delay slider + Bluetooth device detection hint + live drift/latency diagnostics |
| Exclusive-mode apps bypass the Windows shared audio engine | Games/DAWs in WASAPI Exclusive mode are absent from loopback | Document clearly; surface friendly notice when no audio arrives |
| DRM-protected streams (PlayReady / HDCP) | Windows blocks loopback capture of protected content | Document clearly; no bypass attempted |
| Pre-volume process loopback unavailable on Windows 10 < 19041/20348 | Older OS builds must use endpoint loopback | Automatic runtime fallback to endpoint loopback with optional master-volume compensation notice and strict default-device exclusion |
| Sleep/resume & driver restarts invalidate `IAudioClient` | `AUDCLNT_E_DEVICE_INVALIDATED` / `AUDCLNT_E_RESOURCES_INVALIDATED` | Catch per-output error cleanly, mark output `Reconnecting`, and automatically retry on device-active notification or bounded backoff without crashing other outputs |
| Capturing all apps vs. per-app routing | MVP mirrors system audio (all other apps via exclude-self) | Engine abstracts `CaptureSource` (`SystemProcessLoopback`, `EndpointLoopback`, future `ProcessLoopback { pid }`) so per-app routing can plug in cleanly later |

## 6. Recommended Implementation Approach

1. **System audio capture**: Primary path = `ActivateAudioInterfaceAsync` (`PROCESS_LOOPBACK_MODE_EXCLUDE_TARGET_PROCESS_TREE` for `std::process::id()`) at the default render device's sample rate/channels (float32 IEEE). Automatic fallback = shared-mode event-driven endpoint loopback on the default render device.
2. **Real-time fan-out**: Capture thread (MMCSS `Pro Audio`, bounded event wait 50 ms) converts packets to canonical `f32` interleaved frames, computes source peak meter atomically, and pushes whole frames into each active secondary output's preallocated lock-free SPSC `FrameRingBuffer` (2.5 s capacity to accommodate up to 2000 ms delay live without reallocation).
3. **Independent output threads**: One MMCSS `Pro Audio` render thread per secondary output endpoint. Owns its `IAudioClient` and `IAudioRenderClient`, runs:
   - `DriftCorrector` (PI controller, `±1000 ppm`, ±3 ms band, 2-cycle jitter guard, discrete mute-ramp splice for >10 ms delay changes or recovery).
   - Preallocated **anti-aliased Catmull-Rom 4-point cubic resampler** (base ratio `src_rate / dst_rate` × drift factor `1 + ppm / 1e6`) — handles sample-rate mismatch and continuous drift in one zero-alloc step!
   - Precomputed channel-mapping matrix (mono ↔ stereo ↔ multichannel fold-down/fan-out).
   - Smoothed per-sample volume ramp (10 ms transition, perceptual curve), mute ramp, and stereo balance.
   - Lock-free peak level metering (published via `AtomicU32` only when UI polling is active).
4. **Device management**: Dedicated MTA thread registers `IMMNotificationClient`, debounces burst notifications on Tokio, emits typed Tauri events, handles device disconnect/reconnect, Bluetooth wakeups, and default-device transitions (preventing double-playback onto the new default device).
5. **UI & Config**: Compact Windows 11 Fluent-inspired Tauri 2 + React + TypeScript strict + Tailwind utility with dark (default) & light themes, saved profiles, system tray, autostart, global mute/toggle shortcut, and live diagnostics popover.

## 7. References

- Microsoft Learn — [Loopback Recording (WASAPI)](https://learn.microsoft.com/en-us/windows/win32/coreaudio/loopback-recording)
- Microsoft Learn — [AUDIOCLIENT_PROCESS_LOOPBACK_PARAMS](https://learn.microsoft.com/en-us/windows/win32/api/audioclientactivationparams/ns-audioclientactivationparams-audioclient_process_loopback_params)
- Microsoft Learn — [ActivateAudioInterfaceAsync](https://learn.microsoft.com/en-us/windows/win32/api/mmdeviceapi/nf-mmdeviceapi-activateaudiointerfaceasync)
- Microsoft Learn — [IMMNotificationClient](https://learn.microsoft.com/en-us/windows/win32/api/mmdeviceapi/nn-mmdeviceapi-immnotificationclient)
- Microsoft Learn — [IAudioClock & GetPosition](https://learn.microsoft.com/en-us/windows/win32/api/audioclient/nn-audioclient-iaudioclock)
- Microsoft Learn — [Multimedia Class Scheduler Service (MMCSS)](https://learn.microsoft.com/en-us/windows/win32/procthread/multimedia-class-scheduler-service)
- [Eververdants/AppAudioRouter](https://github.com/Eververdants/AppAudioRouter) (MIT)
- [FulminataXII/MultiRoute](https://github.com/FulminataXII/MultiRoute) (No license — conceptual reference only)
- [sugumar247/SoundSync](https://github.com/sugumar247/SoundSync) (MIT)
- [HEnquist/wasapi-rs](https://github.com/HEnquist/wasapi-rs) (MIT)
- [RustAudio/cpal](https://github.com/RustAudio/cpal) (Apache-2.0)
