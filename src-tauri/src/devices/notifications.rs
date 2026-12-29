//! Event-driven Windows endpoint notifications via a dedicated MTA thread.
//!
//! Registering `IMMNotificationClient` on a dedicated background thread (never
//! the UI thread) ensures UI stalls cannot block Windows' `audiosrv` process.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::{self, JoinHandle};

use tokio::sync::mpsc::UnboundedSender;
use tracing::{info, warn};

/// Lightweight notification emitted by Windows Core Audio.
#[derive(Debug, Clone)]
pub enum DeviceEvent {
    Added(String),
    Removed(String),
    StateChanged(String),
    DefaultRenderChanged(Option<String>),
}

/// Handle managing the lifetime of the background notification listener thread.
pub struct NotificationWatcher {
    stop_flag: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
}

impl NotificationWatcher {
    /// Spawn the background MTA notification watcher.
    #[cfg(windows)]
    pub fn start(tx: UnboundedSender<DeviceEvent>) -> Self {
        let stop_flag = Arc::new(AtomicBool::new(false));
        let stop_thread = Arc::clone(&stop_flag);

        let handle = thread::Builder::new()
            .name("multiout-dev-notify".to_string())
            .spawn(move || {
                run_watcher_thread(stop_thread, tx);
            })
            .ok();

        if handle.is_none() {
            warn!("Failed to spawn audio device notification thread.");
        }

        Self { stop_flag, handle }
    }

    #[cfg(not(windows))]
    pub fn start(_tx: UnboundedSender<DeviceEvent>) -> Self {
        Self {
            stop_flag: Arc::new(AtomicBool::new(true)),
            handle: None,
        }
    }

    pub fn stop(&mut self) {
        self.stop_flag.store(true, Ordering::Release);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

impl Drop for NotificationWatcher {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(windows)]
fn run_watcher_thread(stop_flag: Arc<AtomicBool>, tx: UnboundedSender<DeviceEvent>) {
    use std::time::Duration;
    use wasapi::{DeviceEnumerator, DeviceEventCallbacks, Direction, Role};

    let _com = match crate::audio::ComGuard::init_mta() {
        Ok(g) => g,
        Err(err) => {
            warn!("Notification thread COM init failed: {err}");
            return;
        }
    };

    let enumerator = match DeviceEnumerator::new() {
        Ok(e) => e,
        Err(err) => {
            warn!("Notification thread DeviceEnumerator failed: {err}");
            return;
        }
    };

    let mut callbacks = DeviceEventCallbacks::new();

    let tx_add = tx.clone();
    callbacks.set_device_added_callback(move |id| {
        let _ = tx_add.send(DeviceEvent::Added(id));
    });

    let tx_rem = tx.clone();
    callbacks.set_device_removed_callback(move |id| {
        let _ = tx_rem.send(DeviceEvent::Removed(id));
    });

    let tx_state = tx.clone();
    callbacks.set_device_state_callback(move |id, _state| {
        let _ = tx_state.send(DeviceEvent::StateChanged(id));
    });

    let tx_default = tx;
    callbacks.set_default_device_callback(move |direction, role, id| {
        if direction == Direction::Render && role == Role::Multimedia {
            let _ = tx_default.send(DeviceEvent::DefaultRenderChanged(id));
        }
    });

    let _registration = match enumerator.register_notification_callback(callbacks) {
        Ok(reg) => {
            info!("Windows audio device notification watcher active");
            reg
        }
        Err(err) => {
            warn!("Failed to register IMMNotificationClient callback: {err}");
            return;
        }
    };

    while !stop_flag.load(Ordering::Acquire) {
        thread::sleep(Duration::from_millis(120));
    }

    info!("Windows audio device notification watcher stopped");
}
