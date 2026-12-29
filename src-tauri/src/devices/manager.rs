//! Thread-safe registry of discovered playback endpoints keyed by stable Windows ID.

use std::collections::HashMap;
use std::sync::{Arc, RwLock};

use crate::devices::{AudioDevice, DeviceState};

/// Central registry of playback devices.
///
/// Always tracks endpoints by opaque Windows endpoint ID (`IMMDevice::GetId()`),
/// never by list index.
#[derive(Clone, Default)]
pub struct DeviceManager {
    inner: Arc<RwLock<RegistryState>>,
}

#[derive(Default)]
struct RegistryState {
    devices: HashMap<String, AudioDevice>,
    default_id: Option<String>,
}

/// Summary of what changed when refreshing the endpoint snapshot.
#[derive(Debug, Clone, Default)]
pub struct DeviceDiff {
    pub added: Vec<String>,
    pub removed: Vec<String>,
    pub state_changed: Vec<(String, DeviceState)>,
    pub default_changed: Option<(Option<String>, Option<String>)>,
}

impl DeviceManager {
    pub fn new() -> Self {
        Self::default()
    }

    /// Replace the registry snapshot with freshly enumerated devices and report diffs.
    pub fn replace_snapshot(&self, list: Vec<AudioDevice>) -> DeviceDiff {
        let mut guard = self.inner.write().unwrap_or_else(|e| e.into_inner());
        let old_default = guard.default_id.clone();
        let mut new_map = HashMap::with_capacity(list.len());
        let mut new_default = None;
        let mut diff = DeviceDiff::default();

        for dev in list {
            if dev.is_default {
                new_default = Some(dev.id.clone());
            }
            match guard.devices.get(&dev.id) {
                None => diff.added.push(dev.id.clone()),
                Some(prev) if prev.state != dev.state => {
                    diff.state_changed.push((dev.id.clone(), dev.state));
                }
                _ => {}
            }
            new_map.insert(dev.id.clone(), dev);
        }

        for old_id in guard.devices.keys() {
            if !new_map.contains_key(old_id) {
                diff.removed.push(old_id.clone());
            }
        }

        if old_default != new_default {
            diff.default_changed = Some((old_default, new_default.clone()));
        }

        guard.devices = new_map;
        guard.default_id = new_default;
        diff
    }

    /// Return all known devices sorted cleanly: default first, active next, then by name.
    pub fn list(&self) -> Vec<AudioDevice> {
        let guard = self.inner.read().unwrap_or_else(|e| e.into_inner());
        let mut items: Vec<AudioDevice> = guard.devices.values().cloned().collect();
        items.sort_by(|a, b| {
            b.is_default
                .cmp(&a.is_default)
                .then_with(|| state_rank(a.state).cmp(&state_rank(b.state)))
                .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
                .then_with(|| a.id.cmp(&b.id))
        });
        items
    }

    /// Look up a single endpoint by its stable Windows ID.
    pub fn get(&self, id: &str) -> Option<AudioDevice> {
        let guard = self.inner.read().unwrap_or_else(|e| e.into_inner());
        guard.devices.get(id).cloned()
    }

    /// Current Windows default multimedia playback endpoint ID.
    pub fn default_device_id(&self) -> Option<String> {
        let guard = self.inner.read().unwrap_or_else(|e| e.into_inner());
        guard.default_id.clone()
    }

    /// Check whether an endpoint currently exists and is `Active`.
    pub fn is_active(&self, id: &str) -> bool {
        let guard = self.inner.read().unwrap_or_else(|e| e.into_inner());
        guard
            .devices
            .get(id)
            .is_some_and(|d| d.state == DeviceState::Active)
    }
}

fn state_rank(state: DeviceState) -> u8 {
    match state {
        DeviceState::Active => 0,
        DeviceState::Unplugged => 1,
        DeviceState::Disabled => 2,
        DeviceState::NotPresent => 3,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::devices::DeviceType;

    fn sample_dev(id: &str, name: &str, is_default: bool, state: DeviceState) -> AudioDevice {
        AudioDevice {
            id: id.to_string(),
            name: name.to_string(),
            interface_name: "Test".to_string(),
            device_type: DeviceType::Speakers,
            state,
            is_default,
            is_bluetooth: false,
            sample_rate: 48_000,
            channels: 2,
            bits_per_sample: 32,
        }
    }

    #[test]
    fn tracks_add_remove_state_and_default_transitions() {
        let mgr = DeviceManager::new();
        let d1 = mgr.replace_snapshot(vec![
            sample_dev("id-b", "Beta", false, DeviceState::Active),
            sample_dev("id-a", "Alpha", true, DeviceState::Active),
        ]);
        assert_eq!(d1.added.len(), 2);
        assert_eq!(d1.default_changed, Some((None, Some("id-a".into()))));
        assert_eq!(mgr.list()[0].id, "id-a");

        let d2 = mgr.replace_snapshot(vec![
            sample_dev("id-b", "Beta", true, DeviceState::Active),
            sample_dev("id-c", "Gamma", false, DeviceState::Unplugged),
        ]);
        assert_eq!(d2.added, vec!["id-c"]);
        assert_eq!(d2.removed, vec!["id-a"]);
        assert_eq!(
            d2.default_changed,
            Some((Some("id-a".into()), Some("id-b".into())))
        );
        assert_eq!(mgr.default_device_id().as_deref(), Some("id-b"));
        assert!(!mgr.is_active("id-c"));
    }
}
