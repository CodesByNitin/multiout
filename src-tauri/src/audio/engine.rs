//! Audio engine supervisor coordinating capture, fan-out rings, per-device
//! render threads, live parameter updates, hot-plug recovery, and telemetry.

use std::collections::HashMap;
use std::sync::atomic::Ordering;
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use tracing::{info, warn};

use crate::audio::buffer::{FrameProducer, RingObserver, frame_ring};
use crate::audio::capture::ProducerCommand;
use crate::audio::output::StatusCallback;
use crate::audio::{
    CanonicalFormat, CaptureMode, EngineStatus, OutputRunState, OutputShared, OutputTelemetry,
    SessionShared,
};
use crate::config::{AppConfig, DeviceConfig, MAX_DELAY_MS};
use crate::errors::{AppResult, MultiOutError};

/// Ring buffer capacity per secondary output (supports up to 2000 ms delay + headroom).
const RING_DURATION_MS: u64 = 2_600;

struct OutputSlot {
    shared: Arc<OutputShared>,
    observer: RingObserver,
    thread: Option<JoinHandle<()>>,
}

struct RunningSession {
    shared: Arc<SessionShared>,
    mode: CaptureMode,
    format: CanonicalFormat,
    default_device_id: Option<String>,
    cmd_tx: Sender<ProducerCommand>,
    capture_thread: Option<JoinHandle<()>>,
    recycle_thread: Option<JoinHandle<()>>,
    outputs: HashMap<String, OutputSlot>,
    warning: Option<String>,
}

/// Callback invoked when session status or errors change unexpectedly.
pub type EngineEventCallback = Arc<dyn Fn(EngineStatus, Option<String>) + Send + Sync>;

/// Top-level real-time audio routing controller.
#[derive(Clone)]
pub struct AudioEngine {
    inner: Arc<Mutex<EngineInner>>,
}

struct EngineInner {
    status: EngineStatus,
    session: Option<RunningSession>,
}

/// Read-only snapshot of engine state for UI/IPC queries.
#[derive(Debug, Clone)]
pub struct SessionSnapshot {
    pub status: EngineStatus,
    pub capture_mode: Option<CaptureMode>,
    pub capture_sample_rate: u32,
    pub capture_channels: u16,
    pub default_device_id: Option<String>,
    pub active_output_count: usize,
    pub warning: Option<String>,
}

impl Default for AudioEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl AudioEngine {
    pub fn new() -> Self {
        Self {
            inner: Arc::new(Mutex::new(EngineInner {
                status: EngineStatus::Idle,
                session: None,
            })),
        }
    }

    pub fn snapshot(&self) -> SessionSnapshot {
        let guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        match &guard.session {
            Some(s) => SessionSnapshot {
                status: guard.status,
                capture_mode: Some(s.mode),
                capture_sample_rate: s.format.sample_rate,
                capture_channels: s.format.channels,
                default_device_id: s.default_device_id.clone(),
                active_output_count: s.outputs.len(),
                warning: s.warning.clone(),
            },
            None => SessionSnapshot {
                status: guard.status,
                capture_mode: None,
                capture_sample_rate: 0,
                capture_channels: 0,
                default_device_id: None,
                active_output_count: 0,
                warning: None,
            },
        }
    }

    pub fn is_running(&self) -> bool {
        let guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        guard.status == EngineStatus::Running
    }

    /// Collect lock-free telemetry snapshots for all active outputs.
    pub fn telemetry(&self) -> Option<(f32, bool, Vec<OutputTelemetry>)> {
        let guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let session = guard.session.as_ref()?;
        let source_peak = session.shared.source_peak();
        let silent = session.shared.is_source_silent(250);
        let outputs = session
            .outputs
            .values()
            .map(|slot| slot.shared.snapshot(&slot.observer))
            .collect();
        Some((source_peak, silent, outputs))
    }

    /// Start mirroring system audio to every selected non-default endpoint.
    #[cfg(windows)]
    pub fn start(
        &self,
        config: &AppConfig,
        default_device_id: Option<String>,
        on_output_status: StatusCallback,
        on_engine_event: EngineEventCallback,
    ) -> AppResult<SessionSnapshot> {
        let secondary_targets: Vec<(String, DeviceConfig)> = config
            .devices
            .iter()
            .filter(|(id, cfg)| cfg.selected && Some(id.as_str()) != default_device_id.as_deref())
            .map(|(id, cfg)| (id.clone(), cfg.clone().sanitized()))
            .collect();

        if secondary_targets.is_empty() {
            return Err(MultiOutError::NoSecondaryDevices);
        }

        // Reject starting on top of an existing running session cleanly.
        {
            let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            if matches!(guard.status, EngineStatus::Starting | EngineStatus::Running) {
                return Err(MultiOutError::EngineBusy(
                    "Audio mirroring is already running.".into(),
                ));
            }
            guard.status = EngineStatus::Starting;
        }

        let preferred_fmt = crate::devices::enumeration::default_mix_format();
        let shared = Arc::new(SessionShared::new(
            preferred_fmt,
            config.master_volume,
            config.master_muted,
            config.engine.base_cushion_ms,
            config.engine.drift_correction_enabled,
            config.engine.fallback_makeup_gain,
            config.engine.auto_reconnect,
        ));

        let (cmd_tx, cmd_rx) = mpsc::channel::<ProducerCommand>();
        let (recycle_tx, recycle_rx) = mpsc::channel::<FrameProducer>();
        let (ready_tx, ready_rx) = mpsc::sync_channel(1);

        // Background thread dropping retired producers so capture thread never calls free().
        let recycle_thread = thread::Builder::new()
            .name("multiout-recycle".to_string())
            .spawn(move || {
                while let Ok(producer) = recycle_rx.recv() {
                    drop(producer);
                }
            })
            .ok();

        let cap_shared = Arc::clone(&shared);
        let cap_default = default_device_id.clone();
        let prefer_proc = config.engine.prefer_process_loopback;
        let engine_for_fatal = self.clone();
        let event_for_fatal = Arc::clone(&on_engine_event);

        let capture_thread = thread::Builder::new()
            .name("multiout-capture".to_string())
            .spawn(move || {
                crate::audio::capture::run_capture_thread(
                    cap_shared,
                    prefer_proc,
                    cap_default,
                    cmd_rx,
                    recycle_tx,
                    ready_tx,
                    Box::new(move |err| {
                        warn!("Fatal capture error reported to supervisor: {err}");
                        engine_for_fatal.stop();
                        event_for_fatal(EngineStatus::Error, Some(err.to_string()));
                    }),
                );
            })
            .map_err(|e| {
                self.set_idle();
                MultiOutError::Internal(format!("Failed to spawn capture thread: {e}"))
            })?;

        let ready_info = match ready_rx.recv_timeout(Duration::from_secs(7)) {
            Ok(Ok(info)) => info,
            Ok(Err(err)) => {
                shared.shutdown.store(true, Ordering::Release);
                let _ = capture_thread.join();
                self.set_idle();
                return Err(err);
            }
            Err(_) => {
                shared.shutdown.store(true, Ordering::Release);
                let _ = capture_thread.join();
                self.set_idle();
                return Err(MultiOutError::Capture(
                    "Timed out waiting for WASAPI capture to start.".into(),
                ));
            }
        };

        let mut outputs = HashMap::with_capacity(secondary_targets.len());
        let ring_frames =
            ((ready_info.format.sample_rate as u64 * RING_DURATION_MS) / 1000) as usize;

        for (device_id, dev_cfg) in secondary_targets {
            match spawn_output_slot(
                Arc::clone(&shared),
                ready_info.format,
                ring_frames,
                &device_id,
                &dev_cfg,
                &cmd_tx,
                Arc::clone(&on_output_status),
            ) {
                Ok(slot) => {
                    outputs.insert(device_id, slot);
                }
                Err(err) => {
                    warn!("Failed to spawn output {device_id}: {err}");
                }
            }
        }

        let snap = {
            let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            guard.status = EngineStatus::Running;
            guard.session = Some(RunningSession {
                shared,
                mode: ready_info.mode,
                format: ready_info.format,
                default_device_id,
                cmd_tx,
                capture_thread: Some(capture_thread),
                recycle_thread,
                outputs,
                warning: ready_info.fallback_warning,
            });
            SessionSnapshot {
                status: guard.status,
                capture_mode: Some(ready_info.mode),
                capture_sample_rate: ready_info.format.sample_rate,
                capture_channels: ready_info.format.channels,
                default_device_id: guard
                    .session
                    .as_ref()
                    .and_then(|s| s.default_device_id.clone()),
                active_output_count: guard.session.as_ref().map_or(0, |s| s.outputs.len()),
                warning: guard.session.as_ref().and_then(|s| s.warning.clone()),
            }
        };

        on_engine_event(EngineStatus::Running, snap.warning.clone());
        info!(
            "AudioEngine running with {} secondary outputs",
            snap.active_output_count
        );
        Ok(snap)
    }

    #[cfg(not(windows))]
    pub fn start(
        &self,
        _config: &AppConfig,
        _default_device_id: Option<String>,
        _on_output_status: StatusCallback,
        _on_engine_event: EngineEventCallback,
    ) -> AppResult<SessionSnapshot> {
        Err(MultiOutError::WasapiInit(
            "WASAPI audio mirroring is only supported on Windows.".into(),
        ))
    }

    /// Stop capture and all output threads cleanly with bounded joins.
    pub fn stop(&self) -> SessionSnapshot {
        let taken = {
            let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            if guard.session.is_none() {
                guard.status = EngineStatus::Idle;
                return SessionSnapshot {
                    status: EngineStatus::Idle,
                    capture_mode: None,
                    capture_sample_rate: 0,
                    capture_channels: 0,
                    default_device_id: None,
                    active_output_count: 0,
                    warning: None,
                };
            }
            guard.status = EngineStatus::Stopping;
            guard.session.take()
        };

        if let Some(mut session) = taken {
            session.shared.shutdown.store(true, Ordering::Release);
            for slot in session.outputs.values() {
                slot.shared.request_stop();
            }
            if let Some(cap) = session.capture_thread.take() {
                let _ = cap.join();
            }
            for (_, mut slot) in session.outputs.drain() {
                if let Some(th) = slot.thread.take() {
                    let _ = th.join();
                }
            }
            drop(session.cmd_tx);
            if let Some(rec) = session.recycle_thread.take() {
                let _ = rec.join();
            }
        }

        self.set_idle();
        info!("AudioEngine stopped cleanly");
        self.snapshot()
    }

    /// Dynamically add or remove a secondary device while mirroring is active.
    #[cfg(windows)]
    pub fn set_device_selected(
        &self,
        device_id: &str,
        selected: bool,
        cfg: &DeviceConfig,
        on_output_status: StatusCallback,
    ) -> AppResult<()> {
        let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let Some(session) = guard.session.as_mut() else {
            return Ok(());
        };

        if selected {
            // Never double-play onto the current default output device.
            if session.default_device_id.as_deref() == Some(device_id) {
                return Ok(());
            }
            if session.outputs.contains_key(device_id) {
                return Ok(());
            }
            let ring_frames =
                ((session.format.sample_rate as u64 * RING_DURATION_MS) / 1000) as usize;
            let slot = spawn_output_slot(
                Arc::clone(&session.shared),
                session.format,
                ring_frames,
                device_id,
                cfg,
                &session.cmd_tx,
                on_output_status,
            )?;
            session.outputs.insert(device_id.to_string(), slot);
        } else if let Some(mut slot) = session.outputs.remove(device_id) {
            let _ = session.cmd_tx.send(ProducerCommand::Remove {
                device_id: device_id.to_string(),
            });
            slot.shared.request_stop();
            // Detach join off the lock to avoid delaying IPC caller.
            if let Some(handle) = slot.thread.take() {
                let _ = thread::Builder::new()
                    .name("multiout-join".to_string())
                    .spawn(move || {
                        let _ = handle.join();
                    });
            }
        }
        Ok(())
    }

    #[cfg(not(windows))]
    pub fn set_device_selected(
        &self,
        _device_id: &str,
        _selected: bool,
        _cfg: &DeviceConfig,
        _on_output_status: StatusCallback,
    ) -> AppResult<()> {
        Ok(())
    }

    /// Wake a reconnecting output slot immediately when Windows reports it became active.
    pub fn notify_device_active(&self, device_id: &str) {
        let guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(session) = &guard.session
            && let Some(slot) = session.outputs.get(device_id)
        {
            slot.shared.trigger_reconnect_wake();
        }
    }

    /// Handle a Windows default playback device change during active mirroring.
    ///
    /// Removes any secondary mirror pointing to the new default device to prevent
    /// double-playback/comb-filtering, and updates session metadata cleanly.
    pub fn handle_default_device_changed(&self, new_default_id: Option<String>) {
        let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let Some(session) = guard.session.as_mut() else {
            return;
        };
        session.default_device_id = new_default_id.clone();

        if let Some(ref def_id) = new_default_id
            && let Some(mut slot) = session.outputs.remove(def_id)
        {
            info!(
                "Default device switched to active mirror {def_id}; removing mirror copy to prevent double playback"
            );
            let _ = session.cmd_tx.send(ProducerCommand::Remove {
                device_id: def_id.clone(),
            });
            slot.shared.request_stop();
            if let Some(handle) = slot.thread.take() {
                let _ = thread::Builder::new()
                    .name("multiout-join".to_string())
                    .spawn(move || {
                        let _ = handle.join();
                    });
            }
        }
    }

    pub fn set_device_volume(&self, device_id: &str, volume: f32) {
        let guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(slot) = guard
            .session
            .as_ref()
            .and_then(|s| s.outputs.get(device_id))
        {
            slot.shared.set_volume(volume.clamp(0.0, 1.0));
        }
    }

    pub fn set_device_muted(&self, device_id: &str, muted: bool) {
        let guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(slot) = guard
            .session
            .as_ref()
            .and_then(|s| s.outputs.get(device_id))
        {
            slot.shared.set_muted(muted);
        }
    }

    pub fn set_device_balance(&self, device_id: &str, balance: f32) {
        let guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(slot) = guard
            .session
            .as_ref()
            .and_then(|s| s.outputs.get(device_id))
        {
            slot.shared.set_balance(balance.clamp(-1.0, 1.0));
        }
    }

    pub fn set_device_delay(&self, device_id: &str, delay_ms: u32) {
        let guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(slot) = guard
            .session
            .as_ref()
            .and_then(|s| s.outputs.get(device_id))
        {
            slot.shared.set_delay_ms(delay_ms.min(MAX_DELAY_MS));
        }
    }

    pub fn set_master_volume(&self, volume: f32) {
        let guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(session) = &guard.session {
            session.shared.set_master_volume(volume.clamp(0.0, 1.0));
        }
    }

    pub fn set_master_muted(&self, muted: bool) {
        let guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(session) = &guard.session {
            session.shared.set_master_muted(muted);
        }
    }

    pub fn apply_engine_settings(&self, cfg: &crate::config::EngineSettings) {
        let guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(session) = &guard.session {
            session.shared.set_base_cushion_ms(cfg.base_cushion_ms);
            session
                .shared
                .set_drift_enabled(cfg.drift_correction_enabled);
            session
                .shared
                .set_fallback_makeup_enabled(cfg.fallback_makeup_gain);
            session.shared.set_auto_reconnect(cfg.auto_reconnect);
        }
    }

    fn set_idle(&self) {
        let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        guard.status = EngineStatus::Idle;
    }
}

#[cfg(windows)]
fn spawn_output_slot(
    shared: Arc<SessionShared>,
    format: CanonicalFormat,
    ring_frames: usize,
    device_id: &str,
    cfg: &DeviceConfig,
    cmd_tx: &Sender<ProducerCommand>,
    on_status: StatusCallback,
) -> AppResult<OutputSlot> {
    let (producer, consumer, observer) = frame_ring(ring_frames, format.channels as usize);
    let out_shared = Arc::new(OutputShared::new(device_id.to_string(), cfg));
    let thread_out = Arc::clone(&out_shared);
    let short_name: String = device_id
        .chars()
        .rev()
        .take(8)
        .collect::<String>()
        .chars()
        .rev()
        .collect();

    let handle = thread::Builder::new()
        .name(format!("multiout-out-{short_name}"))
        .spawn(move || {
            crate::audio::output::run_output_thread(shared, thread_out, consumer, on_status);
        })
        .map_err(|e| {
            MultiOutError::Internal(format!(
                "Failed to spawn output thread for {device_id}: {e}"
            ))
        })?;

    cmd_tx
        .send(ProducerCommand::Add {
            device_id: device_id.to_string(),
            producer,
        })
        .map_err(|_| MultiOutError::Internal("Capture command channel closed".into()))?;

    Ok(OutputSlot {
        shared: out_shared,
        observer,
        thread: Some(handle),
    })
}

#[allow(dead_code)]
fn _assert_state_send_sync() {
    fn assert_ss<T: Send + Sync>() {}
    assert_ss::<AudioEngine>();
    assert_ss::<OutputRunState>();
}
