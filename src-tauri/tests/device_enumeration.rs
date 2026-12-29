use multiout_lib::devices::enumeration::enumerate_playback_devices;
use multiout_lib::devices::manager::DeviceManager;
use std::collections::HashSet;

#[test]
fn enumerates_unique_playback_devices_without_panicking() {
    let result = enumerate_playback_devices();
    let devices = match result {
        Ok(list) => list,
        Err(err) => {
            eprintln!("Skipping hardware enumeration assertion: {err}");
            return;
        }
    };

    let mut seen_ids = HashSet::new();
    let mut default_count = 0usize;
    for dev in &devices {
        assert!(!dev.id.trim().is_empty(), "device ID must not be empty");
        assert!(
            seen_ids.insert(dev.id.clone()),
            "duplicate device ID returned: {}",
            dev.id
        );
        assert!(
            !dev.name.trim().is_empty(),
            "friendly name must not be empty"
        );
        if dev.is_default {
            default_count += 1;
        }
    }
    assert!(
        default_count <= 1,
        "expected at most 1 default render endpoint, got {default_count}"
    );

    let manager = DeviceManager::new();
    manager.replace_snapshot(devices.clone());
    assert_eq!(manager.list().len(), devices.len());
}
