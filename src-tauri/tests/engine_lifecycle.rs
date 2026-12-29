use std::sync::Arc;

use multiout_lib::audio::EngineStatus;
use multiout_lib::audio::engine::AudioEngine;
use multiout_lib::config::AppConfig;
use multiout_lib::errors::ErrorCode;

#[test]
fn rejects_start_without_secondary_devices_and_stops_cleanly() {
    let engine = AudioEngine::new();
    assert_eq!(engine.snapshot().status, EngineStatus::Idle);
    assert!(!engine.is_running());

    let cfg = AppConfig::default();
    let res = engine.start(
        &cfg,
        Some("default-id".to_string()),
        Arc::new(|_, _, _| {}),
        Arc::new(|_, _| {}),
    );
    assert!(res.is_err());
    if let Err(err) = res {
        assert_eq!(err.code(), ErrorCode::NoSecondaryDevices);
    }

    // Calling stop repeatedly on idle engine must be safe and idempotent.
    let snap = engine.stop();
    assert_eq!(snap.status, EngineStatus::Idle);
    assert_eq!(snap.active_output_count, 0);
}
