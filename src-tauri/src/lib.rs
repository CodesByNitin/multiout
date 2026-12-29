//! MultiOut library root: wires audio engine, device manager, config, events,
//! system tray, global shortcuts, and Tauri 2 IPC commands.

pub mod audio;
pub mod commands;
pub mod config;
pub mod devices;
pub mod errors;
pub mod events;

use std::sync::{Arc, Mutex};
use std::time::Duration;

use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, Manager, WindowEvent};
use tauri_plugin_global_shortcut::{GlobalShortcutExt, ShortcutState};
use tokio::sync::mpsc;
use tracing::{info, warn};

use crate::audio::engine::{AudioEngine, EngineEventCallback};
use crate::audio::output::StatusCallback;
use crate::audio::{EngineStatus, OutputRunState};
use crate::commands::AppState;
use crate::config::AppConfig;
use crate::devices::manager::DeviceManager;
use crate::devices::notifications::{DeviceEvent, NotificationWatcher};
use crate::events::{
    DevicesChangedEvent, SessionStateEvent, TelemetryEvent, emit_devices_changed,
    emit_session_state, emit_shortcut_action, emit_telemetry,
};

pub fn run() {
    init_tracing();

    let config_path = AppConfig::default_path().unwrap_or_else(|_| "config.json".into());
    let loaded_cfg = AppConfig::load_from_path(&config_path);
    let config = Arc::new(Mutex::new(loaded_cfg.clone()));
    let devices = DeviceManager::new();
    let engine = AudioEngine::new();

    if let Ok(initial) = devices::enumeration::enumerate_playback_devices() {
        devices.replace_snapshot(initial);
    }

    let toggle_sc = loaded_cfg.toggle_shortcut.clone();
    let mute_sc = loaded_cfg.mute_shortcut.clone();

    let builder = tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            show_main_window(app);
        }))
        .plugin(tauri_plugin_autostart::init(
            tauri_plugin_autostart::MacosLauncher::LaunchAgent,
            None,
        ))
        .plugin(
            tauri_plugin_global_shortcut::Builder::new()
                .with_handler(move |app, shortcut, event| {
                    if event.state() != ShortcutState::Pressed {
                        return;
                    }
                    let pressed = shortcut.to_string().to_lowercase();
                    let state = app.state::<AppState>();
                    let (t_sc, m_sc) = {
                        let g = state.config.lock().unwrap_or_else(|e| e.into_inner());
                        (
                            g.toggle_shortcut.clone().map(|s| s.to_lowercase()),
                            g.mute_shortcut.clone().map(|s| s.to_lowercase()),
                        )
                    };
                    if t_sc.as_deref() == Some(pressed.as_str()) {
                        emit_shortcut_action(app, "toggle_mirroring");
                    } else if m_sc.as_deref() == Some(pressed.as_str()) {
                        let next_muted = {
                            let mut g = state.config.lock().unwrap_or_else(|e| e.into_inner());
                            g.master_muted = !g.master_muted;
                            g.master_muted
                        };
                        state.engine.set_master_muted(next_muted);
                        state.persist_config();
                        emit_shortcut_action(app, "toggle_mute");
                    }
                })
                .build(),
        )
        .on_window_event(|window, event| {
            if let WindowEvent::CloseRequested { api, .. } = event {
                let minimize = {
                    let state = window.state::<AppState>();
                    let g = state.config.lock().unwrap_or_else(|e| e.into_inner());
                    g.minimize_to_tray
                };
                if minimize {
                    api.prevent_close();
                    let _ = window.hide();
                } else {
                    let state = window.state::<AppState>();
                    state.persist_config();
                    let _ = state.engine.stop();
                }
            }
        })
        .invoke_handler(tauri::generate_handler![
            commands::get_bootstrap_state,
            commands::refresh_devices,
            commands::start_mirroring,
            commands::stop_mirroring,
            commands::set_device_selected,
            commands::set_device_volume,
            commands::set_device_muted,
            commands::set_device_balance,
            commands::set_device_delay,
            commands::set_master_volume,
            commands::set_master_muted,
            commands::set_theme,
            commands::update_preferences,
            commands::save_profile,
            commands::load_profile,
            commands::delete_profile,
        ]);

    let app_handle_holder: Arc<Mutex<Option<AppHandle>>> = Arc::new(Mutex::new(None));
    let status_holder = Arc::clone(&app_handle_holder);
    let output_status_cb: StatusCallback = Arc::new(move |device_id, state, error| {
        if let Some(app) = status_holder
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
        {
            #[derive(Clone, serde::Serialize)]
            #[serde(rename_all = "camelCase")]
            struct OutputStatusPayload {
                device_id: String,
                state: OutputRunState,
                error: Option<String>,
            }
            let _ = app.emit(
                "multiout://output-status",
                OutputStatusPayload {
                    device_id: device_id.to_string(),
                    state,
                    error,
                },
            );
        }
    });

    let event_holder = Arc::clone(&app_handle_holder);
    let engine_event_cb: EngineEventCallback = Arc::new(move |status, warning| {
        if let Some(app) = event_holder
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
        {
            let st = app.state::<AppState>();
            let snap = st.engine.snapshot();
            emit_session_state(
                app,
                SessionStateEvent {
                    status,
                    capture_mode: snap.capture_mode,
                    capture_sample_rate: snap.capture_sample_rate,
                    capture_channels: snap.capture_channels,
                    default_device_id: snap
                        .default_device_id
                        .or_else(|| st.devices.default_device_id()),
                    active_output_count: snap.active_output_count,
                    warning: warning.or(snap.warning),
                },
            );
        }
    });

    builder
        .setup(move |app| {
            let handle = app.handle().clone();
            *app_handle_holder.lock().unwrap_or_else(|e| e.into_inner()) = Some(handle.clone());

            let persist_dirty = Arc::new(std::sync::atomic::AtomicBool::new(false));
            app.manage(AppState {
                config: Arc::clone(&config),
                config_path,
                persist_dirty: Arc::clone(&persist_dirty),
                devices: devices.clone(),
                engine: engine.clone(),
                output_status_cb: Arc::clone(&output_status_cb),
                engine_event_cb: Arc::clone(&engine_event_cb),
            });

            if let Err(err) = setup_tray(&handle) {
                warn!("System tray setup failed: {err}");
            }

            // Register saved global shortcuts best-effort.
            if let Some(ref sc) = toggle_sc
                && let Err(err) = handle.global_shortcut().register(sc.as_str())
            {
                warn!("Could not register toggle shortcut '{sc}': {err}");
            }
            if let Some(ref sc) = mute_sc
                && let Err(err) = handle.global_shortcut().register(sc.as_str())
            {
                warn!("Could not register mute shortcut '{sc}': {err}");
            }

            // Start event-driven Windows Core Audio notification watcher.
            let (ev_tx, ev_rx) = mpsc::unbounded_channel::<DeviceEvent>();
            let _watcher = NotificationWatcher::start(ev_tx);
            // Keep watcher alive for the app lifetime.
            app.manage(Mutex::new(Some(_watcher)));

            spawn_device_event_loop(handle.clone(), ev_rx);
            spawn_telemetry_loop(handle.clone());
            spawn_config_flush_loop(handle.clone(), persist_dirty);

            // Auto-resume last session if user opted in.
            if loaded_cfg.resume_last_session && loaded_cfg.was_mirroring_on_exit {
                let default_id = devices.default_device_id();
                if let Err(err) = engine.start(
                    &loaded_cfg,
                    default_id,
                    Arc::clone(&output_status_cb),
                    Arc::clone(&engine_event_cb),
                ) {
                    warn!("Auto-resume mirroring skipped: {err}");
                }
            }

            info!("MultiOut v{} initialized", env!("CARGO_PKG_VERSION"));
            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("Failed to run MultiOut desktop application");
}

fn init_tracing() {
    let filter = tracing_subscriber::EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("multiout=info,warn"));
    let _ = tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_target(false)
        .try_init();
}

fn show_main_window(app: &AppHandle) {
    if let Some(win) = app.get_webview_window("main") {
        let _ = win.show();
        let _ = win.unminimize();
        let _ = win.set_focus();
    }
}

fn setup_tray(app: &AppHandle) -> tauri::Result<()> {
    let show_item = MenuItem::with_id(app, "show", "Open MultiOut", true, None::<&str>)?;
    let toggle_item =
        MenuItem::with_id(app, "toggle", "Start / Stop Mirroring", true, None::<&str>)?;
    let mute_item = MenuItem::with_id(app, "mute", "Mute / Unmute All", true, None::<&str>)?;
    let sep = PredefinedMenuItem::separator(app)?;
    let quit_item = MenuItem::with_id(app, "quit", "Quit MultiOut", true, None::<&str>)?;

    let menu = Menu::with_items(
        app,
        &[&show_item, &toggle_item, &mute_item, &sep, &quit_item],
    )?;

    let mut builder = TrayIconBuilder::new()
        .menu(&menu)
        .tooltip("MultiOut — Multi-Device Audio Router")
        .on_menu_event(|app, event| match event.id().as_ref() {
            "show" => show_main_window(app),
            "toggle" => emit_shortcut_action(app, "toggle_mirroring"),
            "mute" => {
                let state = app.state::<AppState>();
                let next_muted = {
                    let mut g = state.config.lock().unwrap_or_else(|e| e.into_inner());
                    g.master_muted = !g.master_muted;
                    g.master_muted
                };
                state.engine.set_master_muted(next_muted);
                state.persist_config();
                emit_shortcut_action(app, "toggle_mute");
            }
            "quit" => {
                let state = app.state::<AppState>();
                state.persist_config();
                let _ = state.engine.stop();
                if let Some(w_lock) = app.try_state::<Mutex<Option<NotificationWatcher>>>()
                    && let Ok(mut w) = w_lock.lock()
                    && let Some(mut watcher) = w.take()
                {
                    watcher.stop();
                }
                app.exit(0);
            }
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                show_main_window(tray.app_handle());
            }
        });

    if let Some(icon) = app.default_window_icon() {
        builder = builder.icon(icon.clone());
    }
    builder.build(app)?;
    Ok(())
}

/// Coalesce rapid Windows Core Audio notifications and reconcile device/engine state.
fn spawn_device_event_loop(app: AppHandle, mut rx: mpsc::UnboundedReceiver<DeviceEvent>) {
    tauri::async_runtime::spawn(async move {
        while let Some(first) = rx.recv().await {
            let mut batch = vec![first];
            // Coalesce bursts (e.g., Bluetooth reconnect emits 4–8 events within 100 ms).
            tokio::time::sleep(Duration::from_millis(120)).await;
            while let Ok(next) = rx.try_recv() {
                batch.push(next);
            }

            let state = app.state::<AppState>();
            let list = match devices::enumeration::enumerate_playback_devices() {
                Ok(l) => l,
                Err(err) => {
                    warn!("Device re-enumeration failed after notification: {err}");
                    continue;
                }
            };
            let diff = state.devices.replace_snapshot(list);
            let updated_devices = state.devices.list();
            let default_id = state.devices.default_device_id();

            // Wake reconnecting output slots if their endpoint became active again.
            let auto_reconnect = state
                .config
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .engine
                .auto_reconnect;
            for (id, st) in &diff.state_changed {
                if *st == devices::DeviceState::Active {
                    state.engine.notify_device_active(id);
                }
            }
            for ev in &batch {
                if let DeviceEvent::Added(id) | DeviceEvent::StateChanged(id) = ev
                    && auto_reconnect
                    && state.devices.is_active(id)
                {
                    state.engine.notify_device_active(id);
                }
            }

            if let Some((_, new_def)) = diff.default_changed {
                state.engine.handle_default_device_changed(new_def);
                state.emit_current_session(&app);
            }

            emit_devices_changed(
                &app,
                DevicesChangedEvent {
                    devices: updated_devices,
                    default_device_id: default_id,
                },
            );
        }
    });
}

/// Publish lightweight atomic telemetry snapshots only when mirroring is active
/// and the window is visible (zero idle CPU overhead).
fn spawn_telemetry_loop(app: AppHandle) {
    tauri::async_runtime::spawn(async move {
        let mut interval = tokio::time::interval(Duration::from_millis(60));
        loop {
            interval.tick().await;
            let state = app.state::<AppState>();
            if !state.engine.is_running() {
                continue;
            }
            let visible = app
                .get_webview_window("main")
                .and_then(|w| w.is_visible().ok())
                .unwrap_or(false);
            if !visible {
                continue;
            }
            let show_meters = state
                .config
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .engine
                .show_meters;
            if !show_meters {
                continue;
            }
            if let Some((source_peak, capture_silent, outputs)) = state.engine.telemetry() {
                emit_telemetry(
                    &app,
                    TelemetryEvent {
                        source_peak,
                        capture_silent,
                        outputs,
                    },
                );
            }
        }
    });
}

/// Flush debounced slider config edits at most ~4 times per second.
fn spawn_config_flush_loop(app: AppHandle, dirty: Arc<std::sync::atomic::AtomicBool>) {
    tauri::async_runtime::spawn(async move {
        let mut interval = tokio::time::interval(Duration::from_millis(250));
        loop {
            interval.tick().await;
            if dirty.swap(false, std::sync::atomic::Ordering::AcqRel) {
                let state = app.state::<AppState>();
                state.persist_config();
            }
        }
    });
}

#[allow(dead_code)]
fn _keep_enum_linked(_: EngineStatus) {}
