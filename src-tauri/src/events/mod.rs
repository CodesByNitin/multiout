//! Typed event payloads pushed from the Rust backend to the React frontend.

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter};

use crate::audio::{CaptureMode, EngineStatus, OutputTelemetry};
use crate::devices::AudioDevice;
use crate::errors::ErrorPayload;

pub const EVENT_DEVICES_CHANGED: &str = "multiout://devices-changed";
pub const EVENT_SESSION_STATE: &str = "multiout://session-state";
pub const EVENT_TELEMETRY: &str = "multiout://telemetry";
pub const EVENT_ERROR: &str = "multiout://error";
pub const EVENT_SHORTCUT_ACTION: &str = "multiout://shortcut-action";

/// Complete device list snapshot emitted on connect/disconnect/default change.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DevicesChangedEvent {
    pub devices: Vec<AudioDevice>,
    pub default_device_id: Option<String>,
}

/// Mirroring lifecycle and capture mode update.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionStateEvent {
    pub status: EngineStatus,
    pub capture_mode: Option<CaptureMode>,
    pub capture_sample_rate: u32,
    pub capture_channels: u16,
    pub default_device_id: Option<String>,
    pub active_output_count: usize,
    pub warning: Option<String>,
}

/// Periodic non-blocking telemetry snapshot while mirroring is active.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TelemetryEvent {
    pub source_peak: f32,
    pub capture_silent: bool,
    pub outputs: Vec<OutputTelemetry>,
}

pub fn emit_devices_changed(app: &AppHandle, payload: DevicesChangedEvent) {
    let _ = app.emit(EVENT_DEVICES_CHANGED, payload);
}

pub fn emit_session_state(app: &AppHandle, payload: SessionStateEvent) {
    let _ = app.emit(EVENT_SESSION_STATE, payload);
}

pub fn emit_telemetry(app: &AppHandle, payload: TelemetryEvent) {
    let _ = app.emit(EVENT_TELEMETRY, payload);
}

pub fn emit_error(app: &AppHandle, payload: ErrorPayload) {
    let _ = app.emit(EVENT_ERROR, payload);
}

pub fn emit_shortcut_action(app: &AppHandle, action: &'static str) {
    let _ = app.emit(EVENT_SHORTCUT_ACTION, action);
}
