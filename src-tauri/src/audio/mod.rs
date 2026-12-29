//! Real-time WASAPI audio engine modules and shared lock-free control blocks.

pub mod buffer;
pub mod capture;
pub mod engine;
pub mod mixer;
pub mod output;
pub mod resampler;
pub mod synchronization;

use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, AtomicU64, Ordering};

use serde::{Deserialize, Serialize};

use crate::config::DeviceConfig;
use crate::errors::{AppResult, MultiOutError};

/// High-level lifecycle state of the audio engine.
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum EngineStatus {
    #[default]
    Idle,
    Starting,
    Running,
    Stopping,
    Error,
}

/// Active loopback capture strategy.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum CaptureMode {
    /// Windows 10 20348+ / Windows 11 pre-volume process loopback excluding MultiOut.
    ProcessLoopbackExcludeSelf,
    /// Legacy shared-mode endpoint loopback on the default playback device.
    EndpointLoopbackFallback,
}

/// Future-extensible audio source descriptor.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CaptureSource {
    /// Capture all system playback audio except MultiOut's own output streams.
    SystemAllExcludeSelf { default_device_id: String },
    /// Fallback: tap the current default playback endpoint directly.
    DefaultEndpointLoopback { default_device_id: String },
    /// Reserved extension point for future per-application audio routing.
    #[allow(dead_code)]
    ApplicationProcess { pid: u32 },
}

/// Per-output runtime state reported via lock-free atomics.
#[repr(u8)]
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum OutputRunState {
    #[default]
    Starting = 0,
    Active = 1,
    Reconnecting = 2,
    Disconnected = 3,
    Failed = 4,
    Stopped = 5,
}

impl OutputRunState {
    pub fn from_u8(v: u8) -> Self {
        match v {
            1 => Self::Active,
            2 => Self::Reconnecting,
            3 => Self::Disconnected,
            4 => Self::Failed,
            5 => Self::Stopped,
            _ => Self::Starting,
        }
    }
}

/// Canonical captured stream format shared between capture and render workers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CanonicalFormat {
    pub sample_rate: u32,
    pub channels: u16,
}

/// Lock-free telemetry snapshot for one secondary output.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OutputTelemetry {
    pub device_id: String,
    pub state: OutputRunState,
    pub peak: f32,
    pub buffer_fill_ms: f32,
    pub target_delay_ms: u32,
    pub stream_latency_ms: f32,
    pub drift_ppm: f32,
    pub underrun_frames: u64,
    pub overrun_frames: u64,
    pub device_sample_rate: u32,
    pub device_channels: u16,
    pub last_error: Option<String>,
}

/// Lock-free control and metrics block shared between UI/supervisor and one output thread.
pub struct OutputShared {
    pub device_id: String,
    /// User volume `[0.0, 1.0]` stored as `f32::to_bits`.
    volume_bits: AtomicU32,
    /// Stereo balance `[-1.0, 1.0]` stored as `f32::to_bits`.
    balance_bits: AtomicU32,
    /// Independent mute toggle.
    muted: AtomicBool,
    /// Per-device extra delay in milliseconds (`0..=MAX_DELAY_MS`).
    delay_ms: AtomicU32,
    /// Set to true to stop just this output thread.
    stop_flag: AtomicBool,
    /// Set to true if the device became active again and should wake retry backoff.
    reconnect_wake: AtomicBool,

    // --- Telemetry written only by the output thread (or supervisor on error) ---
    pub run_state: AtomicU8,
    peak_bits: AtomicU32,
    fill_ms_bits: AtomicU32,
    stream_latency_ms_bits: AtomicU32,
    drift_ppm_bits: AtomicU32,
    device_sample_rate: AtomicU32,
    device_channels: AtomicU32,
    last_error: std::sync::Mutex<Option<String>>,
}

impl OutputShared {
    pub fn new(device_id: String, cfg: &DeviceConfig) -> Self {
        Self {
            device_id,
            volume_bits: AtomicU32::new(cfg.volume.clamp(0.0, 1.0).to_bits()),
            balance_bits: AtomicU32::new(cfg.balance.clamp(-1.0, 1.0).to_bits()),
            muted: AtomicBool::new(cfg.muted),
            delay_ms: AtomicU32::new(cfg.delay_ms),
            stop_flag: AtomicBool::new(false),
            reconnect_wake: AtomicBool::new(false),
            run_state: AtomicU8::new(OutputRunState::Starting as u8),
            peak_bits: AtomicU32::new(0.0f32.to_bits()),
            fill_ms_bits: AtomicU32::new(0.0f32.to_bits()),
            stream_latency_ms_bits: AtomicU32::new(0.0f32.to_bits()),
            drift_ppm_bits: AtomicU32::new(0.0f32.to_bits()),
            device_sample_rate: AtomicU32::new(0),
            device_channels: AtomicU32::new(0),
            last_error: std::sync::Mutex::new(None),
        }
    }

    pub fn set_volume(&self, v: f32) {
        self.volume_bits
            .store(v.clamp(0.0, 1.0).to_bits(), Ordering::Relaxed);
    }
    pub fn volume(&self) -> f32 {
        f32::from_bits(self.volume_bits.load(Ordering::Relaxed))
    }

    pub fn set_balance(&self, b: f32) {
        self.balance_bits
            .store(b.clamp(-1.0, 1.0).to_bits(), Ordering::Relaxed);
    }
    pub fn balance(&self) -> f32 {
        f32::from_bits(self.balance_bits.load(Ordering::Relaxed))
    }

    pub fn set_muted(&self, m: bool) {
        self.muted.store(m, Ordering::Relaxed);
    }
    pub fn is_muted(&self) -> bool {
        self.muted.load(Ordering::Relaxed)
    }

    pub fn set_delay_ms(&self, ms: u32) {
        self.delay_ms.store(ms, Ordering::Relaxed);
    }
    pub fn delay_ms(&self) -> u32 {
        self.delay_ms.load(Ordering::Relaxed)
    }

    pub fn request_stop(&self) {
        self.stop_flag.store(true, Ordering::Release);
    }
    pub fn should_stop(&self) -> bool {
        self.stop_flag.load(Ordering::Acquire)
    }

    pub fn trigger_reconnect_wake(&self) {
        self.reconnect_wake.store(true, Ordering::Release);
    }
    pub fn take_reconnect_wake(&self) -> bool {
        self.reconnect_wake.swap(false, Ordering::AcqRel)
    }

    pub fn set_state(&self, state: OutputRunState) {
        self.run_state.store(state as u8, Ordering::Release);
    }
    pub fn state(&self) -> OutputRunState {
        OutputRunState::from_u8(self.run_state.load(Ordering::Acquire))
    }

    pub fn set_peak(&self, p: f32) {
        self.peak_bits.store(p.to_bits(), Ordering::Relaxed);
    }
    pub fn set_fill_ms(&self, ms: f32) {
        self.fill_ms_bits.store(ms.to_bits(), Ordering::Relaxed);
    }
    pub fn set_stream_latency_ms(&self, ms: f32) {
        self.stream_latency_ms_bits
            .store(ms.to_bits(), Ordering::Relaxed);
    }
    pub fn set_drift_ppm(&self, ppm: f32) {
        self.drift_ppm_bits.store(ppm.to_bits(), Ordering::Relaxed);
    }
    pub fn set_device_format(&self, sample_rate: u32, channels: u16) {
        self.device_sample_rate
            .store(sample_rate, Ordering::Relaxed);
        self.device_channels
            .store(channels as u32, Ordering::Relaxed);
    }

    pub fn set_error(&self, err: Option<String>) {
        if let Ok(mut guard) = self.last_error.try_lock() {
            *guard = err;
        }
    }

    pub fn set_error_blocking(&self, err: Option<String>) {
        let mut guard = self.last_error.lock().unwrap_or_else(|e| e.into_inner());
        *guard = err;
    }

    pub fn snapshot(&self, observer: &buffer::RingObserver) -> OutputTelemetry {
        let last_error = self.last_error.try_lock().ok().and_then(|g| g.clone());
        OutputTelemetry {
            device_id: self.device_id.clone(),
            state: self.state(),
            peak: f32::from_bits(self.peak_bits.load(Ordering::Relaxed)),
            buffer_fill_ms: f32::from_bits(self.fill_ms_bits.load(Ordering::Relaxed)),
            target_delay_ms: self.delay_ms(),
            stream_latency_ms: f32::from_bits(self.stream_latency_ms_bits.load(Ordering::Relaxed)),
            drift_ppm: f32::from_bits(self.drift_ppm_bits.load(Ordering::Relaxed)),
            underrun_frames: observer.underrun_frames(),
            overrun_frames: observer.overrun_frames(),
            device_sample_rate: self.device_sample_rate.load(Ordering::Relaxed),
            device_channels: self.device_channels.load(Ordering::Relaxed) as u16,
            last_error,
        }
    }
}

/// Global session-wide lock-free state shared by capture and all render workers.
pub struct SessionShared {
    pub shutdown: AtomicBool,
    pub format: CanonicalFormat,
    master_volume_bits: AtomicU32,
    master_muted: AtomicBool,
    base_cushion_ms: AtomicU32,
    drift_enabled: AtomicBool,
    fallback_makeup_enabled: AtomicBool,
    auto_reconnect: AtomicBool,
    /// Peak amplitude measured at capture (before output trims).
    source_peak_bits: AtomicU32,
    /// Epoch-relative timestamp (ms since engine start) when non-silent audio was last captured.
    last_audio_ms: AtomicU64,
    pub started_at: std::time::Instant,
}

impl SessionShared {
    pub fn new(
        format: CanonicalFormat,
        master_volume: f32,
        master_muted: bool,
        base_cushion_ms: u32,
        drift_enabled: bool,
        fallback_makeup_enabled: bool,
        auto_reconnect: bool,
    ) -> Self {
        Self {
            shutdown: AtomicBool::new(false),
            format,
            master_volume_bits: AtomicU32::new(master_volume.clamp(0.0, 1.0).to_bits()),
            master_muted: AtomicBool::new(master_muted),
            base_cushion_ms: AtomicU32::new(base_cushion_ms.clamp(20, 200)),
            drift_enabled: AtomicBool::new(drift_enabled),
            fallback_makeup_enabled: AtomicBool::new(fallback_makeup_enabled),
            auto_reconnect: AtomicBool::new(auto_reconnect),
            source_peak_bits: AtomicU32::new(0.0f32.to_bits()),
            last_audio_ms: AtomicU64::new(0),
            started_at: std::time::Instant::now(),
        }
    }

    pub fn set_master_volume(&self, v: f32) {
        self.master_volume_bits
            .store(v.clamp(0.0, 1.0).to_bits(), Ordering::Relaxed);
    }
    pub fn master_volume(&self) -> f32 {
        f32::from_bits(self.master_volume_bits.load(Ordering::Relaxed))
    }

    pub fn set_master_muted(&self, m: bool) {
        self.master_muted.store(m, Ordering::Relaxed);
    }
    pub fn master_muted(&self) -> bool {
        self.master_muted.load(Ordering::Relaxed)
    }

    pub fn set_base_cushion_ms(&self, ms: u32) {
        self.base_cushion_ms
            .store(ms.clamp(20, 200), Ordering::Relaxed);
    }
    pub fn base_cushion_ms(&self) -> u32 {
        self.base_cushion_ms.load(Ordering::Relaxed)
    }

    pub fn set_drift_enabled(&self, enabled: bool) {
        self.drift_enabled.store(enabled, Ordering::Relaxed);
    }
    pub fn drift_enabled(&self) -> bool {
        self.drift_enabled.load(Ordering::Relaxed)
    }

    pub fn set_fallback_makeup_enabled(&self, enabled: bool) {
        self.fallback_makeup_enabled
            .store(enabled, Ordering::Relaxed);
    }
    pub fn fallback_makeup_enabled(&self) -> bool {
        self.fallback_makeup_enabled.load(Ordering::Relaxed)
    }

    pub fn set_auto_reconnect(&self, enabled: bool) {
        self.auto_reconnect.store(enabled, Ordering::Relaxed);
    }
    pub fn auto_reconnect(&self) -> bool {
        self.auto_reconnect.load(Ordering::Relaxed)
    }

    pub fn set_source_peak(&self, peak: f32) {
        self.source_peak_bits
            .store(peak.to_bits(), Ordering::Relaxed);
    }
    pub fn source_peak(&self) -> f32 {
        f32::from_bits(self.source_peak_bits.load(Ordering::Relaxed))
    }

    pub fn mark_audio_active(&self) {
        let elapsed = self.started_at.elapsed().as_millis() as u64;
        self.last_audio_ms.store(elapsed, Ordering::Relaxed);
    }

    pub fn is_source_silent(&self, threshold_ms: u64) -> bool {
        let last = self.last_audio_ms.load(Ordering::Relaxed);
        let now = self.started_at.elapsed().as_millis() as u64;
        now.saturating_sub(last) > threshold_ms
    }
}

/// RAII wrapper ensuring `CoInitializeEx(COINIT_MULTITHREADED)` is balanced safely.
#[cfg(windows)]
pub struct ComGuard {
    should_uninit: bool,
}

#[cfg(windows)]
impl ComGuard {
    pub fn init_mta() -> AppResult<Self> {
        use windows::Win32::Foundation::RPC_E_CHANGED_MODE;
        use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx};
        let hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        if hr.is_ok() {
            Ok(Self {
                should_uninit: true,
            })
        } else if hr == RPC_E_CHANGED_MODE {
            // Thread already initialized with STA; reuse without calling CoUninitialize.
            Ok(Self {
                should_uninit: false,
            })
        } else {
            Err(MultiOutError::WasapiInit(format!(
                "COM initialization failed (HRESULT 0x{:08X})",
                hr.0 as u32
            )))
        }
    }
}

#[cfg(windows)]
impl Drop for ComGuard {
    fn drop(&mut self) {
        if self.should_uninit {
            unsafe { windows::Win32::System::Com::CoUninitialize() };
        }
    }
}

/// RAII guard registering the current audio thread with Windows MMCSS `"Pro Audio"`.
#[cfg(windows)]
pub struct MmcssGuard {
    handle: windows::Win32::Foundation::HANDLE,
}

#[cfg(windows)]
impl MmcssGuard {
    pub fn enter_pro_audio() -> Option<Self> {
        use windows::Win32::System::Threading::AvSetMmThreadCharacteristicsW;
        use windows_core::w;
        let mut task_index = 0u32;
        let handle =
            unsafe { AvSetMmThreadCharacteristicsW(w!("Pro Audio"), &mut task_index) }.ok()?;
        Some(Self { handle })
    }
}

#[cfg(windows)]
impl Drop for MmcssGuard {
    fn drop(&mut self) {
        use windows::Win32::System::Threading::AvRevertMmThreadCharacteristics;
        unsafe {
            let _ = AvRevertMmThreadCharacteristics(self.handle);
        }
    }
}
