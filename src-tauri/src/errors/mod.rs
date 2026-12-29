//! Structured error types for MultiOut.
//!
//! Keeps internal Windows/IO diagnostics separate from user-facing messages
//! while allowing clean serialization across the Tauri IPC boundary.

use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Machine-readable error categories returned to the frontend.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ErrorCode {
    ValidationError,
    DeviceNotFound,
    DeviceDisconnected,
    UnsupportedFormat,
    AccessDenied,
    AudioServiceError,
    WasapiInitFailed,
    StreamFailed,
    CaptureFailed,
    NoSecondaryDevices,
    ResampleError,
    ConfigError,
    EngineBusy,
    InternalError,
}

/// Top-level error type used throughout the MultiOut backend.
#[derive(Debug, Error)]
pub enum MultiOutError {
    #[error("Invalid input: {0}")]
    Validation(String),

    #[error("Audio device not found: {0}")]
    DeviceNotFound(String),

    #[error("Audio device disconnected: {0}")]
    DeviceDisconnected(String),

    #[error("Unsupported audio format on {device}: {detail}")]
    UnsupportedFormat { device: String, detail: String },

    #[error("Access denied for audio device: {0}")]
    AccessDenied(String),

    #[error("Windows audio service is unavailable: {0}")]
    AudioService(String),

    #[error("Failed to initialize WASAPI: {0}")]
    WasapiInit(String),

    #[error("Audio stream error on {device}: {detail}")]
    Stream { device: String, detail: String },

    #[error("Audio capture error: {0}")]
    Capture(String),

    #[error("Select at least one output device other than the default playback device.")]
    NoSecondaryDevices,

    #[error("Sample-rate conversion error: {0}")]
    Resample(String),

    #[error("Configuration error: {0}")]
    Config(String),

    #[error("Audio engine is busy: {0}")]
    EngineBusy(String),

    #[error("Unexpected error: {0}")]
    Internal(String),
}

impl MultiOutError {
    /// Classify this error for frontend display and recovery handling.
    pub fn code(&self) -> ErrorCode {
        match self {
            Self::Validation(_) => ErrorCode::ValidationError,
            Self::DeviceNotFound(_) => ErrorCode::DeviceNotFound,
            Self::DeviceDisconnected(_) => ErrorCode::DeviceDisconnected,
            Self::UnsupportedFormat { .. } => ErrorCode::UnsupportedFormat,
            Self::AccessDenied(_) => ErrorCode::AccessDenied,
            Self::AudioService(_) => ErrorCode::AudioServiceError,
            Self::WasapiInit(_) => ErrorCode::WasapiInitFailed,
            Self::Stream { .. } => ErrorCode::StreamFailed,
            Self::Capture(_) => ErrorCode::CaptureFailed,
            Self::NoSecondaryDevices => ErrorCode::NoSecondaryDevices,
            Self::Resample(_) => ErrorCode::ResampleError,
            Self::Config(_) => ErrorCode::ConfigError,
            Self::EngineBusy(_) => ErrorCode::EngineBusy,
            Self::Internal(_) => ErrorCode::InternalError,
        }
    }

    /// Convert to a plain-language IPC payload safe for the UI.
    pub fn to_payload(&self) -> ErrorPayload {
        ErrorPayload {
            code: self.code(),
            message: self.to_string(),
        }
    }

    /// Map a raw Win32 HRESULT code into a structured, human-readable error.
    pub fn from_hresult(device: &str, hresult: i32, operation: &str) -> Self {
        let code_u32 = hresult as u32;
        match code_u32 {
            // E_ACCESSDENIED
            0x8007_0005 => Self::AccessDenied(format!("{device} ({operation})")),
            // AUDCLNT_E_DEVICE_INVALIDATED | AUDCLNT_E_RESOURCES_INVALIDATED
            0x8889_0004 | 0x8889_0026 => Self::DeviceDisconnected(format!(
                "{device} was disconnected or reconfigured during {operation}"
            )),
            // AUDCLNT_E_DEVICE_IN_USE
            0x8889_000A => Self::Stream {
                device: device.to_string(),
                detail: "Device is currently in use exclusively by another application."
                    .to_string(),
            },
            // AUDCLNT_E_UNSUPPORTED_FORMAT
            0x8889_0008 => Self::UnsupportedFormat {
                device: device.to_string(),
                detail: format!("Format rejected during {operation}."),
            },
            // AUDCLNT_E_SERVICE_NOT_RUNNING
            0x8889_0010 => Self::AudioService(format!(
                "Windows Audio service stopped during {operation} (0x{code_u32:08X})."
            )),
            // AUDCLNT_E_ENDPOINT_CREATE_FAILED
            0x8889_000F => Self::WasapiInit(format!(
                "Windows could not open endpoint {device} (0x{code_u32:08X})."
            )),
            _ => Self::Stream {
                device: device.to_string(),
                detail: format!("{operation} failed (HRESULT 0x{code_u32:08X})."),
            },
        }
    }
}

/// Serializable error payload sent across Tauri commands/events.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ErrorPayload {
    pub code: ErrorCode,
    pub message: String,
}

impl From<MultiOutError> for ErrorPayload {
    fn from(err: MultiOutError) -> Self {
        err.to_payload()
    }
}

impl From<MultiOutError> for String {
    fn from(err: MultiOutError) -> Self {
        err.to_string()
    }
}

pub type AppResult<T> = Result<T, MultiOutError>;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_common_wasapi_hresults() {
        let inv = MultiOutError::from_hresult("USB Headset", 0x8889_0004_u32 as i32, "GetBuffer");
        assert_eq!(inv.code(), ErrorCode::DeviceDisconnected);

        let fmt = MultiOutError::from_hresult("HDMI", 0x8889_0008_u32 as i32, "Initialize");
        assert_eq!(fmt.code(), ErrorCode::UnsupportedFormat);

        let svc = MultiOutError::from_hresult("System", 0x8889_0010_u32 as i32, "Start");
        assert_eq!(svc.code(), ErrorCode::AudioServiceError);

        let denied = MultiOutError::from_hresult("Mic", 0x8007_0005_u32 as i32, "Activate");
        assert_eq!(denied.code(), ErrorCode::AccessDenied);
    }
}
