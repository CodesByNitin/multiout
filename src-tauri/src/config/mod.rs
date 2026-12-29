//! Persistent application configuration, device preferences, and saved profiles.
//!
//! Uses atomic temp-file writes and strict field sanitization so a corrupt file
//! or out-of-range IPC payload never destabilizes the audio engine.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use tracing::warn;

use crate::errors::{AppResult, MultiOutError};

/// Maximum per-device software compensation delay in milliseconds.
pub const MAX_DELAY_MS: u32 = 2000;
/// Maximum number of saved output profiles.
pub const MAX_PROFILES: usize = 32;
/// Maximum length for a profile name or device ID.
pub const MAX_NAME_LEN: usize = 64;
pub const MAX_DEVICE_ID_LEN: usize = 512;

/// Visual theme preference.
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum ThemeMode {
    #[default]
    Dark,
    Light,
    System,
}

/// Per-device persistent configuration keyed by Windows endpoint ID.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct DeviceConfig {
    /// Whether this device should be mirrored when a session runs.
    pub selected: bool,
    /// User-controlled volume in `[0.0, 1.0]`.
    pub volume: f32,
    /// Independent mute state.
    pub muted: bool,
    /// Stereo balance in `[-1.0, 1.0]` (`-1` = full left, `0` = center, `+1` = full right).
    pub balance: f32,
    /// Additional compensation delay in milliseconds (`0..=MAX_DELAY_MS`).
    pub delay_ms: u32,
}

impl Default for DeviceConfig {
    fn default() -> Self {
        Self {
            selected: false,
            volume: 1.0,
            muted: false,
            balance: 0.0,
            delay_ms: 0,
        }
    }
}

impl DeviceConfig {
    /// Clamp every field to its valid numerical domain.
    pub fn sanitized(mut self) -> Self {
        self.volume = if self.volume.is_finite() {
            self.volume.clamp(0.0, 1.0)
        } else {
            1.0
        };
        self.balance = if self.balance.is_finite() {
            self.balance.clamp(-1.0, 1.0)
        } else {
            0.0
        };
        self.delay_ms = self.delay_ms.min(MAX_DELAY_MS);
        self
    }
}

/// Named snapshot of device selections and mixer settings.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct OutputProfile {
    pub id: String,
    pub name: String,
    pub devices: HashMap<String, DeviceConfig>,
}

/// Audio engine tuning preferences.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct EngineSettings {
    /// Base safety ring cushion in milliseconds before playback starts.
    pub base_cushion_ms: u32,
    /// Prefer pre-volume process loopback excluding MultiOut (Win10 20348+ / Win11).
    pub prefer_process_loopback: bool,
    /// In endpoint-loopback fallback mode, compensate for Windows master volume.
    pub fallback_makeup_gain: bool,
    /// Automatically enable drift compensation via fractional resampling.
    pub drift_correction_enabled: bool,
    /// Automatically attempt to reconnect previously selected devices when they appear.
    pub auto_reconnect: bool,
    /// Show optional live level meters in the UI while mirroring.
    pub show_meters: bool,
}

impl Default for EngineSettings {
    fn default() -> Self {
        Self {
            base_cushion_ms: 40,
            prefer_process_loopback: true,
            fallback_makeup_gain: true,
            drift_correction_enabled: true,
            auto_reconnect: true,
            show_meters: true,
        }
    }
}

impl EngineSettings {
    pub fn sanitized(mut self) -> Self {
        self.base_cushion_ms = self.base_cushion_ms.clamp(20, 200);
        self
    }
}

/// Global user preferences persisted to JSON.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct AppConfig {
    pub schema_version: u32,
    pub theme: ThemeMode,
    pub master_volume: f32,
    pub master_muted: bool,
    pub start_with_windows: bool,
    pub minimize_to_tray: bool,
    pub resume_last_session: bool,
    pub was_mirroring_on_exit: bool,
    pub toggle_shortcut: Option<String>,
    pub mute_shortcut: Option<String>,
    pub active_profile_id: Option<String>,
    pub engine: EngineSettings,
    /// Device settings indexed by stable Windows endpoint ID.
    pub devices: HashMap<String, DeviceConfig>,
    pub profiles: Vec<OutputProfile>,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            schema_version: 1,
            theme: ThemeMode::Dark,
            master_volume: 1.0,
            master_muted: false,
            start_with_windows: false,
            minimize_to_tray: true,
            resume_last_session: false,
            was_mirroring_on_exit: false,
            toggle_shortcut: Some("Ctrl+Alt+M".to_string()),
            mute_shortcut: Some("Ctrl+Alt+Shift+M".to_string()),
            active_profile_id: None,
            engine: EngineSettings::default(),
            devices: HashMap::new(),
            profiles: Vec::new(),
        }
    }
}

impl AppConfig {
    /// Normalize any loaded or deserialized configuration into safe ranges.
    pub fn sanitized(mut self) -> Self {
        self.schema_version = 1;
        self.master_volume = if self.master_volume.is_finite() {
            self.master_volume.clamp(0.0, 1.0)
        } else {
            1.0
        };
        self.engine = self.engine.sanitized();
        self.devices = self
            .devices
            .into_iter()
            .filter(|(id, _)| !id.trim().is_empty() && id.len() <= MAX_DEVICE_ID_LEN)
            .map(|(id, cfg)| (id, cfg.sanitized()))
            .collect();
        self.profiles.truncate(MAX_PROFILES);
        for profile in &mut self.profiles {
            profile.name = profile.name.trim().chars().take(MAX_NAME_LEN).collect();
            profile.devices = profile
                .devices
                .clone()
                .into_iter()
                .filter(|(id, _)| !id.trim().is_empty() && id.len() <= MAX_DEVICE_ID_LEN)
                .map(|(id, cfg)| (id, cfg.sanitized()))
                .collect();
        }
        self.profiles
            .retain(|p| !p.id.is_empty() && !p.name.is_empty());
        if let Some(ref active) = self.active_profile_id
            && !self.profiles.iter().any(|p| &p.id == active)
        {
            self.active_profile_id = None;
        }
        self
    }

    /// Resolve the default per-user configuration path (`%APPDATA%/com.multiout.app/config.json`).
    pub fn default_path() -> AppResult<PathBuf> {
        let base = dirs::config_dir()
            .ok_or_else(|| MultiOutError::Config("Could not resolve OS config directory".into()))?;
        Ok(base.join("com.multiout.app").join("config.json"))
    }

    /// Load config from `path`, gracefully backing up and recovering defaults on parse error.
    pub fn load_from_path(path: &Path) -> Self {
        match fs::read_to_string(path) {
            Ok(raw) => match serde_json::from_str::<AppConfig>(&raw) {
                Ok(cfg) => cfg.sanitized(),
                Err(err) => {
                    warn!(
                        "Config file {} is unreadable ({err}); backing up and using defaults",
                        path.display()
                    );
                    let backup = path.with_extension("json.corrupt");
                    let _ = fs::copy(path, backup);
                    Self::default()
                }
            },
            Err(_) => Self::default(),
        }
    }

    /// Persist config atomically using a temporary file in the same directory.
    pub fn save_to_path(&self, path: &Path) -> AppResult<()> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|e| {
                MultiOutError::Config(format!("Failed to create config directory: {e}"))
            })?;
        }
        let sanitized = self.clone().sanitized();
        let json = serde_json::to_string_pretty(&sanitized)
            .map_err(|e| MultiOutError::Config(format!("Failed to serialize config: {e}")))?;

        let tmp = path.with_extension("json.tmp");
        fs::write(&tmp, json.as_bytes())
            .map_err(|e| MultiOutError::Config(format!("Failed to write temp config file: {e}")))?;
        if path.exists() {
            let _ = fs::remove_file(path);
        }
        fs::rename(&tmp, path)
            .map_err(|e| MultiOutError::Config(format!("Failed to finalize config file: {e}")))?;
        Ok(())
    }

    /// Validate a device ID passed from the frontend.
    pub fn validate_device_id(id: &str) -> AppResult<()> {
        if id.trim().is_empty() || id.len() > MAX_DEVICE_ID_LEN {
            return Err(MultiOutError::Validation(
                "Invalid audio device identifier.".to_string(),
            ));
        }
        Ok(())
    }

    /// Validate and normalize a user-supplied profile name.
    pub fn validate_profile_name(name: &str) -> AppResult<String> {
        let trimmed = name.trim();
        if trimmed.is_empty() {
            return Err(MultiOutError::Validation(
                "Profile name cannot be empty.".to_string(),
            ));
        }
        if trimmed.chars().count() > MAX_NAME_LEN {
            return Err(MultiOutError::Validation(format!(
                "Profile name must be {MAX_NAME_LEN} characters or fewer."
            )));
        }
        Ok(trimmed.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitize_clamps_invalid_values() {
        let mut cfg = AppConfig {
            master_volume: f32::NAN,
            ..Default::default()
        };
        cfg.engine.base_cushion_ms = 5;
        cfg.devices.insert(
            "{0.0.0.00000000}.{abc}".to_string(),
            DeviceConfig {
                selected: true,
                volume: 2.5,
                muted: false,
                balance: -9.0,
                delay_ms: 99_999,
            },
        );
        cfg.devices.insert(String::new(), DeviceConfig::default());

        let clean = cfg.sanitized();
        assert_eq!(clean.master_volume, 1.0);
        assert_eq!(clean.engine.base_cushion_ms, 20);
        assert_eq!(clean.devices.len(), 1);
        let d = &clean.devices["{0.0.0.00000000}.{abc}"];
        assert_eq!(d.volume, 1.0);
        assert_eq!(d.balance, -1.0);
        assert_eq!(d.delay_ms, MAX_DELAY_MS);
    }

    #[test]
    fn atomic_save_and_load_roundtrip() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.json");
        let mut cfg = AppConfig {
            theme: ThemeMode::Light,
            master_volume: 0.72,
            ..Default::default()
        };
        cfg.devices.insert(
            "dev-1".to_string(),
            DeviceConfig {
                selected: true,
                volume: 0.55,
                muted: true,
                balance: -0.25,
                delay_ms: 140,
            },
        );
        cfg.profiles.push(OutputProfile {
            id: "desk".to_string(),
            name: "Desk Setup".to_string(),
            devices: cfg.devices.clone(),
        });
        cfg.active_profile_id = Some("desk".to_string());

        cfg.save_to_path(&path).unwrap();
        let loaded = AppConfig::load_from_path(&path);
        assert_eq!(loaded, cfg);
    }

    #[test]
    fn recovers_gracefully_from_corrupt_json() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.json");
        fs::write(&path, "{ this is not valid json").unwrap();

        let loaded = AppConfig::load_from_path(&path);
        assert_eq!(loaded, AppConfig::default());
        assert!(path.with_extension("json.corrupt").exists());
    }
}
