# MultiOut — Audio Engine Specification

## 1. Signal Flow

```text
Applications (Chrome, Spotify, Games, etc.)
   │
   ▼
Windows Audio Engine (Shared Mode)
   ├──► Default Output Device (plays directly via Windows — primary, untouched)
   │
   └──► MultiOut Capture Thread [MMCSS: Pro Audio]
          • Primary: Process Loopback (EXCLUDE_TARGET_PROCESS_TREE = current PID)
            → Pre-endpoint-volume, immune to default-device feedback loops
          • Fallback: Endpoint Loopback on default render device
            → Optional dB make-up gain + soft limiter; default device excluded
          • Convert incoming format → canonical interleaved f32 (capture rate & channels)
          • Compute source peak level (atomic)
          • Fan-out whole frames into N independent SPSC FrameRingBuffers
          │
          ▼  (Per selected secondary device, isolated thread [MMCSS: Pro Audio])
        MultiOut Render Thread [Output #i]
          • Observe backlog = WASAPI_padding + ring_frames + resampler_delay
          • DriftCorrector (PI controller, ±1000 ppm) + large-delay mute-splice state machine
          • Channel map matrix (mono ↔ stereo ↔ multichannel fold-down/fan-out)
          • Anti-aliased 4-point Catmull-Rom cubic resampler (nominal ratio × drift factor)
          • Smooth gain ramp (10 ms): master_gain × device_curve(volume) × mute_gate × balance_L/R
          • Peak level metering (atomic, pre-mute or post-gain selectable)
          • Write to WASAPI IAudioRenderClient (AUDCLNT_BUFFERFLAGS_SILENT when dry)
```

## 2. Format & Channel Handling

- **Canonical internal representation**: Interleaved `f32` in `[-1.0, 1.0]`.
- **Capture format**:
  - Process loopback mode: Queries default render device's `GetMixFormat()` to adopt its native sample rate (typically 48 kHz or 44.1 kHz) and channel count (clamped to 1..=8), then initializes the virtual client with IEEE float32 (since `GetMixFormat`/`IsFormatSupported` return `E_NOTIMPL` on `VAD\Process_Loopback`). Falls back to 48 kHz stereo float32 if the default mix format query fails.
  - Endpoint loopback fallback: Reads `GetMixFormat()` directly and converts PCM 8/16/24/32-bit, float32, or float64 (`WAVE_FORMAT_EXTENSIBLE`) into `f32` without allocation.
- **Output format**:
  - Queries each target device's `GetMixFormat()`.
  - Requests IEEE float32 at the device's native rate and channel count with `AUDCLNT_STREAMFLAGS_EVENTCALLBACK | AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY`, falling back to plain `EVENTCALLBACK` at the exact mix format if conversion flags are rejected, converting `f32` samples to the endpoint's native PCM/float representation before `ReleaseBuffer`.
- **Channel mapping (`resampler.rs`)**:
  - Equal channel counts: zero-overhead pass-through.
  - Stereo → Mono: `0.5 * (L + R)`.
  - Mono → Stereo: duplicate `M → (M, M)`.
  - Multichannel → Stereo: ITU-style fold-down (`L/R` direct, `C` at `-3 dB` (`0.7071`) to both, surrounds at `-3 dB` to respective side, LFE attenuated or ignored gracefully for clean headroom) with fallback modulo averaging for arbitrary layouts.
  - Stereo/Mono → Multichannel: maps source channels cleanly onto front L/R (and mirrors onto remaining pairs with `-3 dB` or clean distribution so no speaker sits silent).

## 3. Per-Device Ring Buffer (`buffer.rs`)

- Power-of-2 capacity in frames (minimum 2.5 s at capture sample rate, supporting live delays up to `2000 ms` + `40 ms` cushion + `460 ms` headroom without runtime reallocation).
- Cache-line padded (`#[repr(align(64))]`) atomic `read_idx` and `write_idx` (monotonically wrapping `usize` frame counters).
- Memory ordering:
  - Producer loads `read_idx` (`Acquire`), `write_idx` (`Relaxed`), writes full frames only (rejects partial frames, increments atomic `overrun_count` and advances drop policy cleanly), stores `write_idx` (`Release`).
  - Consumer loads `write_idx` (`Acquire`), `read_idx` (`Relaxed`), peeks/reads/skips whole frames, stores `read_idx` (`Release`).
- Consumer-only `skip_frames(n)` lets the render thread discard buffered audio safely on large delay reductions without breaking SPSC invariants.

## 4. Volume, Balance, Mute & Smooth Transitions (`mixer.rs`)

- Per-device perceptual volume curve: `gain(v) = v^2` for `v ∈ [0.0, 1.0]` (maps 0.5 → −12 dB, 0.707 → −6 dB, 1.0 → 0 dB, 0.0 → exact silence; natural feel compared to linear amplitude!). Wait: configurable/documented cleanly so unit tests verify exact curve properties (monotonic, 0→0, 1→1, smooth).
- Equal-power/linear-safe stereo balance `b ∈ [-1.0, 1.0]`:
  - `b <= 0`: `left = 1.0`, `right = 1.0 + b` (no boost above unity, avoids clipping!).
  - `b > 0`: `left = 1.0 - b`, `right = 1.0`.
- Per-sample linear ramp (`GainSmoother`) over 10 ms (`sample_rate * 0.010` frames) for volume, master gain, mute toggle, and discrete delay splice fade-out/fade-in (5 ms each), completely eliminating zipper noise and clicks.
- Soft limiter (knee at `0.85`, smooth asymptotic curve toward `1.0`) applied only in endpoint-loopback fallback when make-up gain > 1.0 is active.

## 5. Synchronization, Delay Compensation & Drift Correction (`synchronization.rs` + `resampler.rs`)

### Backlog Definition

```text
target_frames = frames(BASE_CUSHION_MS + device_delay_ms)
backlog_frames = wasapi_padding_frames_in_src_rate + ring_buffered_frames + resampler_fractional_carry
error_frames = backlog_frames - target_frames
```

### Continuous Drift Control (PI Controller)

- Band: `±3.0 ms` around `target_frames`.
- Inside the band (or small delay change `≤ 10 ms`):
  - `error_ms = error_frames * 1000 / src_rate`
  - `integral_ppm = clamp(integral_ppm + Ki * error_ms * dt_s, -1000, +1000)` (`Ki = 35.0 ppm/(ms·s)`)
  - `rate_ppm = clamp(Kp * error_ms + integral_ppm, -1000, +1000)` (`Kp = 90.0 ppm/ms`)
  - Resampler step per output frame = `(src_rate / dst_rate) * (1.0 + rate_ppm / 1_000_000.0)`.
- `dt_s` is clamped to `[0.0, 0.25]` so thread stalls or wake-from-sleep never wind up the integral.
- Reset clock timestamp after silence idle periods so paused playback never winds up the integral.

### Discrete Settle (Large Delay Changes & Recovery)

- **Trigger**:
  - User moves delay by `> 10 ms` (target changed -> immediate), OR
  - Error remains outside `±max(3.0 ms, packet_jitter)` for **2 consecutive** render cycles (prevents packet-boundary phase jitter from triggering spurious splices), OR
  - Sustained error exceeds `±15 ms` (immediate recovery from severe stall/wake).
- **Action**:
  - Excess audio (`error_frames > 0`): Fade gain to 0 over a short 5 ms ramp (if currently audible), consumer calls `skip_frames(excess)`, resets resampler phase, fades gain back up over 5 ms.
  - Shortfall (`error_frames < 0`): Hold / prepend silent frames ahead of incoming audio so the raised delay takes effect immediately without playing stale audio early.
- **Keep integral**: Learned crystal offset survives delay slider moves so devices stay locked immediately after re-centering.

### Resampling (`resampler.rs`)

- 4-point **Catmull-Rom cubic Hermite interpolation** with a 4-frame history ring maintained across render cycles (zero heap allocation, seamless across period boundaries).
- When downsampling (`src_rate / dst_rate > 1.05`), applies a preallocated per-channel one-pole/2-pole Butterworth low-pass anti-aliasing filter at `0.45 * dst_rate` prior to interpolation.
- Handles arbitrary dynamic output frame counts requested by `IAudioClient::GetCurrentPadding()` each wakeup with `< 2` frames inherent filter look-ahead latency.

## 6. Silence, Recovery, and Shutdown

- Capture waits with a 50 ms timeout (`WaitForSingleObject`). On silence timeout, capture stays responsive to `shutdown` and does not block.
- When a render thread observes an empty ring buffer (`available == 0`), it submits `AUDCLNT_BUFFERFLAGS_SILENT`, increments `underrun_count` only if the source was recently active (not idle silence), and resets the drift clock timestamp.
- On `AUDCLNT_E_DEVICE_INVALIDATED` or `AUDCLNT_E_RESOURCES_INVALIDATED` or `AUDCLNT_E_SERVICE_NOT_RUNNING`, the output worker closes COM interfaces cleanly, sets status to `Reconnecting`, and notifies the supervisor. The supervisor retries opening that device automatically (exponential backoff up to 5 s, or immediately when `IMMNotificationClient` signals the device became `ACTIVE` again).
- On shutdown, `shutdown` atomic is set to `true`, all event handles are signaled immediately, capture and render threads exit promptly (typically `< 20 ms`), COM interfaces are released in reverse creation order on their owning threads, and handles are closed cleanly.
