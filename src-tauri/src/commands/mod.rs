//! Validated Tauri IPC command handlers.
//!
//! Every value coming from the WebView is validated and clamped before touching
//! the audio engine or persistent configuration.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use serde::Serialize;
use tauri::{AppHandle, State};
use tauri_plugin_autostart::ManagerExt as AutostartExt;
use tauri_plugin_global_shortcut::GlobalShortcutExt;
use tracing::{info, warn};

use crate::audio::engine::{AudioEngine, EngineEventCallback, SessionSnapshot};
use crate::audio::output::StatusCallback;
use crate::audio::{CaptureMode, EngineStatus, OutputRunState};
use crate::config::{
    AppConfig, DeviceConfig, EngineSettings, MAX_DELAY_MS, MAX_PROFILES, OutputProfile, ThemeMode,
};
use crate::devices::AudioDevice;
use crate::devices::manager::DeviceManager;
use crate::errors::{ErrorPayload, MultiOutError};
use crate::events::{
    DevicesChangedEvent, SessionStateEvent, emit_devices_changed, emit_error, emit_session_state,
};

/// Shared backend state injected into Tauri commands.
pub struct AppState {
    pub config: Arc<Mutex<AppConfig>>,
    pub config_path: PathBuf,
    pub persist_dirty: Arc<std::sync::atomic::AtomicBool>,
    pub devices: DeviceManager,
    pub engine: AudioEngine,
    pub output_status_cb: StatusCallback,
    pub engine_event_cb: EngineEventCallback,
}

impl AppState {
    /// Save configuration immediately (used for discrete actions & shutdown).
    pub fn persist_config(&self) {
        self.persist_dirty
            .store(false, std::sync::atomic::Ordering::Release);
        let cfg = self
            .config
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        if let Err(err) = cfg.save_to_path(&self.config_path) {
            warn!("Failed to persist config: {err}");
        }
    }

    /// Coalesce rapid slider updates (written to disk by the debounced background task).
    pub fn mark_config_dirty(&self) {
        self.persist_dirty
            .store(true, std::sync::atomic::Ordering::Release);
    }

    pub fn emit_current_session(&self, app: &AppHandle) {
        let snap = self.engine.snapshot();
        emit_session_state(
            app,
            SessionStateEvent {
                status: snap.status,
                capture_mode: snap.capture_mode,
                capture_sample_rate: snap.capture_sample_rate,
                capture_channels: snap.capture_channels,
                default_device_id: snap
                    .default_device_id
                    .or_else(|| self.devices.default_device_id()),
                active_output_count: snap.active_output_count,
                warning: snap.warning,
            },
        );
    }
}

/// Complete bootstrap payload returned on initial frontend load.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BootstrapState {
    pub devices: Vec<AudioDevice>,
    pub default_device_id: Option<String>,
    pub config: AppConfig,
    pub status: EngineStatus,
    pub capture_mode: Option<CaptureMode>,
    pub capture_sample_rate: u32,
    pub capture_channels: u16,
    pub active_output_count: usize,
    pub warning: Option<String>,
    pub app_version: String,
    pub os_build: u32,
}

fn snap_to_event(snap: SessionSnapshot, default_fallback: Option<String>) -> SessionStateEvent {
    SessionStateEvent {
        status: snap.status,
        capture_mode: snap.capture_mode,
        capture_sample_rate: snap.capture_sample_rate,
        capture_channels: snap.capture_channels,
        default_device_id: snap.default_device_id.or(default_fallback),
        active_output_count: snap.active_output_count,
        warning: snap.warning,
    }
}

fn map_err(err: MultiOutError) -> ErrorPayload {
    err.to_payload()
}

#[cfg(windows)]
fn detect_os_build() -> u32 {
    // Query CurrentBuildNumber safely from Registry? Avoid extra registry feature;
    // detect via RtlGetVersion or return 0 gracefully if unavailable.
    // We can use windows::Win32::System::SystemInformation::GetVersionExW?
    // Even cleaner: check RtlGetVersion in ntdll directly with no manifest quirks.
    #[repr(C)]
    struct OsVersionInfoW {
        dw_os_version_info_size: u32,
        dw_major_version: u32,
        dw_minor_version: u32,
        dw_build_number: u32,
        dw_platform_id: u32,
        sz_csd_version: [u16; 128],
    }
    unsafe extern "system" {
        fn RtlGetVersion(lp_version_info: *mut OsVersionInfoW) -> i32;
    }
    let mut info = OsVersionInfoW {
        dw_os_version_info_size: core::mem::size_of::<OsVersionInfoW>() as u32,
        dw_major_version: 0,
        dw_minor_version: 0,
        dw_build_number: 0,
        dw_platform_id: 0,
        sz_csd_version: [0; 128],
    };
    let status = unsafe { RtlGetVersion(&mut info) };
    if status == 0 { info.dw_build_number } else { 0 }
}

#[cfg(not(windows))]
fn detect_os_build() -> u32 {
    0
}

#[tauri::command]
pub fn get_bootstrap_state(state: State<'_, AppState>) -> Result<BootstrapState, ErrorPayload> {
    if let Ok(list) = crate::devices::enumeration::enumerate_playback_devices() {
        state.devices.replace_snapshot(list);
    }
    let devices = state.devices.list();
    let default_device_id = state.devices.default_device_id();
    let config = state
        .config
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone();
    let snap = state.engine.snapshot();

    Ok(BootstrapState {
        devices,
        default_device_id: snap.default_device_id.or(default_device_id),
        config,
        status: snap.status,
        capture_mode: snap.capture_mode,
        capture_sample_rate: snap.capture_sample_rate,
        capture_channels: snap.capture_channels,
        active_output_count: snap.active_output_count,
        warning: snap.warning,
        app_version: env!("CARGO_PKG_VERSION").to_string(),
        os_build: detect_os_build(),
    })
}

#[tauri::command]
pub fn refresh_devices(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<Vec<AudioDevice>, ErrorPayload> {
    let list = crate::devices::enumeration::enumerate_playback_devices().map_err(map_err)?;
    state.devices.replace_snapshot(list);
    let devices = state.devices.list();
    emit_devices_changed(
        &app,
        DevicesChangedEvent {
            devices: devices.clone(),
            default_device_id: state.devices.default_device_id(),
        },
    );
    Ok(devices)
}

#[tauri::command]
pub fn start_mirroring(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<SessionStateEvent, ErrorPayload> {
    // Refresh device list immediately so default endpoint & availability are current.
    if let Ok(list) = crate::devices::enumeration::enumerate_playback_devices() {
        state.devices.replace_snapshot(list);
    }
    let default_id = state.devices.default_device_id();
    let cfg_snapshot = {
        let mut guard = state.config.lock().unwrap_or_else(|e| e.into_inner());
        guard.was_mirroring_on_exit = true;
        guard.clone()
    };
    let snap = state
        .engine
        .start(
            &cfg_snapshot,
            default_id.clone(),
            Arc::clone(&state.output_status_cb),
            Arc::clone(&state.engine_event_cb),
        )
        .map_err(|e| {
            let mut guard = state.config.lock().unwrap_or_else(|e| e.into_inner());
            guard.was_mirroring_on_exit = false;
            let payload = e.to_payload();
            emit_error(&app, payload.clone());
            payload
        })?;
    state.persist_config();

    let ev = snap_to_event(snap, default_id);
    emit_session_state(&app, ev.clone());
    Ok(ev)
}

#[tauri::command]
pub fn stop_mirroring(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<SessionStateEvent, ErrorPayload> {
    let snap = state.engine.stop();
    {
        let mut guard = state.config.lock().unwrap_or_else(|e| e.into_inner());
        guard.was_mirroring_on_exit = false;
    }
    state.persist_config();
    let ev = snap_to_event(snap, state.devices.default_device_id());
    emit_session_state(&app, ev.clone());
    Ok(ev)
}

#[tauri::command]
pub fn set_device_selected(
    app: AppHandle,
    state: State<'_, AppState>,
    device_id: String,
    selected: bool,
) -> Result<(), ErrorPayload> {
    AppConfig::validate_device_id(&device_id).map_err(map_err)?;
    let dev_cfg = {
        let mut guard = state.config.lock().unwrap_or_else(|e| e.into_inner());
        let cloned = {
            let entry = guard.devices.entry(device_id.clone()).or_default();
            entry.selected = selected;
            entry.clone()
        };
        guard.active_profile_id = None;
        cloned
    };
    state.persist_config();

    if state.engine.is_running() {
        state
            .engine
            .set_device_selected(
                &device_id,
                selected,
                &dev_cfg,
                Arc::clone(&state.output_status_cb),
            )
            .map_err(map_err)?;
        state.emit_current_session(&app);
    }
    Ok(())
}

#[tauri::command]
pub fn set_device_volume(
    state: State<'_, AppState>,
    device_id: String,
    volume: f32,
) -> Result<(), ErrorPayload> {
    AppConfig::validate_device_id(&device_id).map_err(map_err)?;
    if !volume.is_finite() {
        return Err(MultiOutError::Validation("Volume must be a finite number.".into()).into());
    }
    let clamped = volume.clamp(0.0, 1.0);
    state.engine.set_device_volume(&device_id, clamped);
    {
        let mut guard = state.config.lock().unwrap_or_else(|e| e.into_inner());
        guard.devices.entry(device_id).or_default().volume = clamped;
    }
    state.mark_config_dirty();
    Ok(())
}

#[tauri::command]
pub fn set_device_muted(
    state: State<'_, AppState>,
    device_id: String,
    muted: bool,
) -> Result<(), ErrorPayload> {
    AppConfig::validate_device_id(&device_id).map_err(map_err)?;
    state.engine.set_device_muted(&device_id, muted);
    {
        let mut guard = state.config.lock().unwrap_or_else(|e| e.into_inner());
        guard.devices.entry(device_id).or_default().muted = muted;
    }
    state.persist_config();
    Ok(())
}

#[tauri::command]
pub fn set_device_balance(
    state: State<'_, AppState>,
    device_id: String,
    balance: f32,
) -> Result<(), ErrorPayload> {
    AppConfig::validate_device_id(&device_id).map_err(map_err)?;
    if !balance.is_finite() {
        return Err(MultiOutError::Validation("Balance must be a finite number.".into()).into());
    }
    let clamped = balance.clamp(-1.0, 1.0);
    state.engine.set_device_balance(&device_id, clamped);
    {
        let mut guard = state.config.lock().unwrap_or_else(|e| e.into_inner());
        guard.devices.entry(device_id).or_default().balance = clamped;
    }
    state.mark_config_dirty();
    Ok(())
}

#[tauri::command]
pub fn set_device_delay(
    state: State<'_, AppState>,
    device_id: String,
    delay_ms: u32,
) -> Result<(), ErrorPayload> {
    AppConfig::validate_device_id(&device_id).map_err(map_err)?;
    let clamped = delay_ms.min(MAX_DELAY_MS);
    state.engine.set_device_delay(&device_id, clamped);
    {
        let mut guard = state.config.lock().unwrap_or_else(|e| e.into_inner());
        guard.devices.entry(device_id).or_default().delay_ms = clamped;
    }
    state.mark_config_dirty();
    Ok(())
}

#[tauri::command]
pub fn set_master_volume(state: State<'_, AppState>, volume: f32) -> Result<(), ErrorPayload> {
    if !volume.is_finite() {
        return Err(MultiOutError::Validation("Master volume must be finite.".into()).into());
    }
    let clamped = volume.clamp(0.0, 1.0);
    state.engine.set_master_volume(clamped);
    {
        let mut guard = state.config.lock().unwrap_or_else(|e| e.into_inner());
        guard.master_volume = clamped;
    }
    state.mark_config_dirty();
    Ok(())
}

#[tauri::command]
pub fn set_master_muted(state: State<'_, AppState>, muted: bool) -> Result<(), ErrorPayload> {
    state.engine.set_master_muted(muted);
    {
        let mut guard = state.config.lock().unwrap_or_else(|e| e.into_inner());
        guard.master_muted = muted;
    }
    state.persist_config();
    Ok(())
}

#[tauri::command]
pub fn set_theme(state: State<'_, AppState>, theme: ThemeMode) -> Result<(), ErrorPayload> {
    {
        let mut guard = state.config.lock().unwrap_or_else(|e| e.into_inner());
        guard.theme = theme;
    }
    state.persist_config();
    Ok(())
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub fn update_preferences(
    app: AppHandle,
    state: State<'_, AppState>,
    start_with_windows: bool,
    minimize_to_tray: bool,
    resume_last_session: bool,
    toggle_shortcut: Option<String>,
    mute_shortcut: Option<String>,
    engine: EngineSettings,
) -> Result<AppConfig, ErrorPayload> {
    let clean_engine = engine.sanitized();

    // Update autostart plugin cleanly.
    let autostart = app.autolaunch();
    let autostart_res = if start_with_windows {
        autostart.enable()
    } else {
        autostart.disable()
    };
    if let Err(err) = autostart_res {
        warn!("Autostart update failed: {err}");
    }

    // Re-register global shortcuts cleanly.
    let clean_toggle = toggle_shortcut.and_then(|s| {
        let t = s.trim().to_string();
        if t.is_empty() { None } else { Some(t) }
    });
    let clean_mute = mute_shortcut.and_then(|s| {
        let t = s.trim().to_string();
        if t.is_empty() { None } else { Some(t) }
    });
    if let Err(err) = app.global_shortcut().unregister_all() {
        warn!("Failed to unregister old shortcuts: {err}");
    }
    if let Some(ref sc) = clean_toggle
        && let Err(err) = app.global_shortcut().register(sc.as_str())
    {
        return Err(MultiOutError::Validation(format!(
            "Could not register toggle shortcut '{sc}': {err}"
        ))
        .into());
    }
    if let Some(ref sc) = clean_mute
        && let Err(err) = app.global_shortcut().register(sc.as_str())
    {
        return Err(MultiOutError::Validation(format!(
            "Could not register mute shortcut '{sc}': {err}"
        ))
        .into());
    }

    state.engine.apply_engine_settings(&clean_engine);

    let updated = {
        let mut guard = state.config.lock().unwrap_or_else(|e| e.into_inner());
        guard.start_with_windows = start_with_windows;
        guard.minimize_to_tray = minimize_to_tray;
        guard.resume_last_session = resume_last_session;
        guard.toggle_shortcut = clean_toggle;
        guard.mute_shortcut = clean_mute;
        guard.engine = clean_engine;
        guard.clone()
    };
    state.persist_config();
    info!("Preferences updated");
    Ok(updated)
}

#[tauri::command]
pub fn save_profile(
    state: State<'_, AppState>,
    name: String,
) -> Result<Vec<OutputProfile>, ErrorPayload> {
    let valid_name = AppConfig::validate_profile_name(&name).map_err(map_err)?;
    let profiles = {
        let mut guard = state.config.lock().unwrap_or_else(|e| e.into_inner());
        let id = valid_name
            .to_lowercase()
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
            .collect::<String>()
            .trim_matches('-')
            .to_string();
        let profile_id = if id.is_empty() {
            format!("profile-{}", guard.profiles.len() + 1)
        } else {
            id
        };
        let snapshot: HashMap<String, DeviceConfig> = guard.devices.clone();
        if let Some(existing) = guard.profiles.iter_mut().find(|p| p.id == profile_id) {
            existing.name = valid_name;
            existing.devices = snapshot;
        } else {
            if guard.profiles.len() >= MAX_PROFILES {
                return Err(MultiOutError::Validation(format!(
                    "Maximum of {MAX_PROFILES} profiles reached."
                ))
                .into());
            }
            guard.profiles.push(OutputProfile {
                id: profile_id.clone(),
                name: valid_name,
                devices: snapshot,
            });
        }
        guard.active_profile_id = Some(profile_id);
        guard.profiles.clone()
    };
    state.persist_config();
    Ok(profiles)
}

#[tauri::command]
pub fn load_profile(
    app: AppHandle,
    state: State<'_, AppState>,
    profile_id: String,
) -> Result<AppConfig, ErrorPayload> {
    let (updated_cfg, device_changes) = {
        let mut guard = state.config.lock().unwrap_or_else(|e| e.into_inner());
        let profile = guard
            .profiles
            .iter()
            .find(|p| p.id == profile_id)
            .cloned()
            .ok_or_else(|| MultiOutError::Validation("Profile not found.".into()))?;

        // Apply profile settings to every known device in config.
        let mut changes = Vec::new();
        for (id, dev_cfg) in &mut guard.devices {
            let next = profile
                .devices
                .get(id)
                .cloned()
                .unwrap_or_else(|| DeviceConfig {
                    selected: false,
                    ..dev_cfg.clone()
                });
            *dev_cfg = next.clone().sanitized();
            changes.push((id.clone(), dev_cfg.clone()));
        }
        for (id, p_cfg) in &profile.devices {
            if !guard.devices.contains_key(id) {
                let clean = p_cfg.clone().sanitized();
                guard.devices.insert(id.clone(), clean.clone());
                changes.push((id.clone(), clean));
            }
        }
        guard.active_profile_id = Some(profile_id);
        (guard.clone(), changes)
    };
    state.persist_config();

    if state.engine.is_running() {
        for (id, dev_cfg) in device_changes {
            state.engine.set_device_volume(&id, dev_cfg.volume);
            state.engine.set_device_muted(&id, dev_cfg.muted);
            state.engine.set_device_balance(&id, dev_cfg.balance);
            state.engine.set_device_delay(&id, dev_cfg.delay_ms);
            let _ = state.engine.set_device_selected(
                &id,
                dev_cfg.selected,
                &dev_cfg,
                Arc::clone(&state.output_status_cb),
            );
        }
        state.emit_current_session(&app);
    }
    Ok(updated_cfg)
}

#[tauri::command]
pub fn delete_profile(
    state: State<'_, AppState>,
    profile_id: String,
) -> Result<Vec<OutputProfile>, ErrorPayload> {
    let profiles = {
        let mut guard = state.config.lock().unwrap_or_else(|e| e.into_inner());
        guard.profiles.retain(|p| p.id != profile_id);
        if guard.active_profile_id.as_deref() == Some(profile_id.as_str()) {
            guard.active_profile_id = None;
        }
        guard.profiles.clone()
    };
    state.persist_config();
    Ok(profiles)
}

#[allow(dead_code)]
fn _use_output_state(_: OutputRunState) {}
