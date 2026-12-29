# MultiOut — System Architecture

## 1. High-Level Overview

MultiOut separates all real-time Windows Core Audio work from device lifecycle management, UI IPC, configuration persistence, and logging.

```mermaid
flowchart LR
    subgraph UI["Frontend (React + TypeScript + Tailwind)"]
        App["Main Window"]
        Tray["Tray Controls"]
        Store["Zustand-free Typed Store (useReducer / Hooks)"]
    end

    subgraph IPC["Tauri 2 Shell & Commands"]
        Cmd["Validated Commands"]
        Evt["Event Bridge (devices, session, telemetry, errors)"]
        Cfg["Config & Profiles (TOML/JSON)"]
    end

    subgraph DevMgr["Device Manager (MTA Background Thread)"]
        Enum["Endpoint Enumeration (IMMDeviceEnumerator)"]
        Notif["IMMNotificationClient Watcher"]
    end

    subgraph Engine["Real-Time Audio Engine (MMCSS Pro Audio)"]
        Cap["Capture Thread (Process Loopback Exclude-Self / Endpoint Fallback)"]
        RB1["SPSC FrameRingBuffer #1"]
        RB2["SPSC FrameRingBuffer #2"]
        R1["Render Thread #1 (Drift + Resample + Mix + Gain)"]
        R2["Render Thread #2 (Drift + Resample + Mix + Gain)"]
    end

    App <-->|invoke / listen| Cmd
    Evt --> App
    Cmd --> Cfg
    Cmd --> Engine
    Cmd --> DevMgr
    Notif -->|debounced events| Evt
    Notif -->|hot-plug / default change| Engine
    Enum --> Notif
    Cap -->|f32 frames| RB1
    Cap -->|f32 frames| RB2
    RB1 --> R1
    RB2 --> R2
    Engine -.->|atomic snapshots| Evt
```

## 2. Module Layout

```text
multiout/
├── src/                        # React + TypeScript strict + Vite + Tailwind CSS
│   ├── components/             # Shared UI primitives (IconButton, Slider, Toggle, Badge, Modal)
│   ├── features/
│   │   ├── audio/              # Session transport bar, meters, global master control
│   │   ├── devices/            # DeviceCard, device type icons, delay popover, diagnostics
│   │   ├── mixer/              # Profile selector, save/load/delete profiles
│   │   └── settings/           # Settings panel (theme, autostart, tray, shortcuts, engine opts)
│   ├── hooks/                  # Tauri event subscriptions & keyboard shortcut hooks
│   ├── services/               # Typed Tauri invoke wrappers (sole boundary to backend)
│   ├── stores/                 # Centralized application state & reducer
│   ├── types/                  # Mirror of Rust serde IPC types
│   └── App.tsx
├── src-tauri/
│   ├── src/
│   │   ├── main.rs             # Binary entry point
│   │   ├── lib.rs              # Tauri builder, plugin setup, tray, lifecycle
│   │   ├── commands/           # Strictly validated IPC command handlers
│   │   ├── audio/
│   │   │   ├── mod.rs          # Audio types, MMCSS/COM RAII guards, shared control blocks
│   │   │   ├── buffer.rs       # Lock-free cache-line-aligned SPSC FrameRingBuffer
│   │   │   ├── capture.rs      # Process-loopback + endpoint-loopback capture worker
│   │   │   ├── engine.rs       # Engine supervisor, lifecycle, hot-plug & default tracking
│   │   │   ├── mixer.rs        # Volume curve, smooth gain ramp, balance, mute, soft limiter
│   │   │   ├── output.rs       # Per-device WASAPI render worker & auto-reconnect state
│   │   │   ├── resampler.rs    # Preallocated Catmull-Rom cubic + anti-alias filter + channel map
│   │   │   └── synchronization.rs # DriftCorrector PI controller, delay splice state machine
│   │   ├── devices/
│   │   │   ├── mod.rs          # AudioDevice model & DeviceType classifier
│   │   │   ├── enumeration.rs  # Endpoint discovery, friendly names, form-factor/jack props
│   │   │   ├── manager.rs      # Thread-safe device registry keyed by endpoint ID
│   │   │   └── notifications.rs # Dedicated MTA IMMNotificationClient listener
│   │   ├── config/             # Persistent JSON config, atomic write, saved profiles
│   │   ├── events/             # Typed event payloads & throttled telemetry publisher
│   │   └── errors/             # Structured thiserror hierarchy & user-friendly formatting
│   ├── capabilities/           # Minimal Tauri 2 capability grants (no shell/fs exposure)
│   ├── icons/                  # Generated MultiOut app icons
│   └── tests/                  # Integration tests (enumeration, engine lifecycle, config)
└── docs/
    ├── RESEARCH.md
    ├── ARCHITECTURE.md
    ├── AUDIO_ENGINE.md
    └── TESTING.md
```

## 3. Core Design Decisions

1. **Zero Windows Types Outside Backend Audio/Device Modules**: The frontend, config, and error layers deal strictly in platform-neutral typed DTOs keyed by opaque Windows endpoint ID strings.
2. **Thread Ownership & Lock-Free Hot Path**:
   - **Audio threads** (`multiout-capture`, `multiout-render-<short-id>`): Zero heap allocations, zero blocking mutexes, zero file I/O, zero synchronous logging, zero IPC calls. All control values (`volume`, `muted`, `balance`, `delay_ms`, `shutdown`, `reconnect`) flow through `AtomicU32`/`AtomicBool`/`AtomicU64`. All telemetry (`peak`, `buffer_fill_ms`, `rate_ppm`, `underruns`, `overruns`, `state`) flows back through atomics.
   - **Notification thread** (`multiout-dev-notify`): Dedicated MTA COM apartment owning `IMMDeviceEnumerator` and `IMMNotificationClient`. Pushes change messages onto an unbounded/bounded std mpsc channel consumed by a Tokio debounce task (100 ms coalesce window).
   - **Telemetry task**: Tokio interval (50 ms while mirroring *and* meter view active; paused when idle or minimized to tray!) reads atomic snapshots and emits `audio://telemetry`.
   - **Config writer**: Atomic write-to-temp-and-rename under `%APPDATA%/com.multiout.app/config.json` (debounced 250 ms for slider drags).
3. **Fault Isolation**: A secondary device failing to open, disconnecting, or hitting `AUDCLNT_E_DEVICE_INVALIDATED` transitions only that output slot to `Reconnecting` / `Error`, notifies the frontend with a clear message, and leaves the capture stream and all healthy outputs running uninterrupted.
4. **Future Extensibility**:
   - `CaptureSource` enum supports `SystemPreVolume` (current process-exclude loopback), `EndpointLoopback` (fallback), and leaves a clean extension seam for future `ApplicationLoopback { pid: u32 }`.
   - Output worker pipeline accepts a modular processor stage sequence between resampling and gain ramp, ready for future EQ/effects or local file/multi-source routing without restructuring ring buffers or Tauri IPC.
5. **Security Posture**:
   - Tauri 2 capability file grants only `core:default`, window controls, and app-specific commands (no `shell`, no unrestricted `fs`, no `http`).
   - All IPC inputs are validated in Rust (`device_id` non-empty and length-bounded, `volume` clamped/finite in `[0.0, 1.0]`, `balance` in `[-1.0, 1.0]`, `delay_ms` in `[0, 2000]`, profile names sanitized and count-bounded).
   - Single-instance enforcement prevents two MultiOut processes from competing or exhausting audio endpoints.
