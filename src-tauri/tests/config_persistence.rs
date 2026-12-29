use multiout_lib::config::{AppConfig, DeviceConfig, OutputProfile};

#[test]
fn config_persists_profiles_and_handles_missing_file() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("nested").join("config.json");

    // Missing file returns clean defaults.
    let initial = AppConfig::load_from_path(&path);
    assert_eq!(initial.schema_version, 1);
    assert!(initial.profiles.is_empty());

    let mut cfg = initial;
    cfg.devices.insert(
        "{0.0.0.00000000}.{usb-headset}".into(),
        DeviceConfig {
            selected: true,
            volume: 0.8,
            muted: false,
            balance: 0.1,
            delay_ms: 45,
        },
    );
    cfg.profiles.push(OutputProfile {
        id: "work".into(),
        name: "Work".into(),
        devices: cfg.devices.clone(),
    });
    cfg.active_profile_id = Some("work".into());
    cfg.save_to_path(&path).unwrap();

    let reloaded = AppConfig::load_from_path(&path);
    assert_eq!(reloaded.profiles.len(), 1);
    assert_eq!(reloaded.active_profile_id.as_deref(), Some("work"));
    assert_eq!(
        reloaded.devices["{0.0.0.00000000}.{usb-headset}"].delay_ms,
        45
    );
}
