//! Platform-neutral device models and hardware endpoint classification.

pub mod enumeration;
pub mod manager;
pub mod notifications;

use serde::{Deserialize, Serialize};

/// Detected physical or transport category of a playback endpoint.
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum DeviceType {
    Speakers,
    Headphones,
    Headset,
    Bluetooth,
    Usb,
    Hdmi,
    DisplayPort,
    Spdif,
    LineOut,
    #[default]
    Unknown,
}

/// Live connection/availability status of a playback device.
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum DeviceState {
    #[default]
    Active,
    Disabled,
    Unplugged,
    NotPresent,
}

/// Snapshot of a Windows playback endpoint exposed to the UI and audio engine.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct AudioDevice {
    /// Stable Windows endpoint ID (`IMMDevice::GetId()`), never an index.
    pub id: String,
    /// Human-readable friendly name from `PKEY_Device_FriendlyName`.
    pub name: String,
    /// Hardware adapter/interface description if available.
    pub interface_name: String,
    /// Classified icon/transport type.
    pub device_type: DeviceType,
    /// Current Windows endpoint state.
    pub state: DeviceState,
    /// True if this is the current Windows default multimedia render endpoint.
    pub is_default: bool,
    /// True if the device appears to be a Bluetooth endpoint (for latency hints).
    pub is_bluetooth: bool,
    /// Native shared-mode mix sample rate in Hz (0 if unavailable).
    pub sample_rate: u32,
    /// Native shared-mode channel count (0 if unavailable).
    pub channels: u16,
    /// Native shared-mode bits per sample (0 if unavailable).
    pub bits_per_sample: u16,
}

/// Windows `EndpointFormFactor` numeric values from `mmdeviceapi.h`.
pub mod form_factor {
    pub const SPEAKERS: u32 = 1;
    pub const LINE_LEVEL: u32 = 2;
    pub const HEADPHONES: u32 = 3;
    pub const HEADSET: u32 = 5;
    pub const SPDIF: u32 = 8;
    pub const DIGITAL_AUDIO_DISPLAY: u32 = 9;
}

/// Classify a playback endpoint using Windows property metadata with safe heuristics.
///
/// Prefers explicit `JackSubType` KS GUIDs and `PKEY_Device_EnumeratorName` over
/// display-name substring checks.
pub fn classify_device_type(
    form_factor_value: Option<u32>,
    jack_subtype_guid: Option<&str>,
    enumerator_name: Option<&str>,
    friendly_name: &str,
    interface_name: &str,
) -> (DeviceType, bool) {
    let lower_name = friendly_name.to_ascii_lowercase();
    let lower_iface = interface_name.to_ascii_lowercase();
    let lower_enum = enumerator_name.unwrap_or("").to_ascii_lowercase();

    let is_bluetooth = lower_enum.contains("bthenum")
        || lower_enum.contains("bthle")
        || lower_enum.contains("bluetooth")
        || lower_name.contains("bluetooth")
        || lower_name.contains("airpods")
        || lower_name.contains("hands-free")
        || lower_iface.contains("bluetooth");

    if is_bluetooth {
        let dtype = match form_factor_value {
            Some(form_factor::HEADSET) => DeviceType::Headset,
            Some(form_factor::HEADPHONES) => DeviceType::Headphones,
            _ => DeviceType::Bluetooth,
        };
        return (dtype, true);
    }

    if let Some(guid) = jack_subtype_guid {
        let upper = guid.to_ascii_uppercase();
        if upper == "{D9E55EA0-0C89-4692-84FF-EB3C4B0D172F}" {
            return (DeviceType::Hdmi, false);
        }
        if upper == "{E47E4031-3EA6-418D-8F9B-B73843CCB2AD}" {
            return (DeviceType::DisplayPort, false);
        }
        if upper == "{DFF21CE1-F70F-11D0-B917-00A0C9223196}" {
            return (DeviceType::Spdif, false);
        }
    }

    if lower_name.contains("hdmi") || lower_iface.contains("hdmi") {
        return (DeviceType::Hdmi, false);
    }
    if lower_name.contains("displayport") || lower_iface.contains("displayport") {
        return (DeviceType::DisplayPort, false);
    }

    let is_usb = lower_enum == "usb"
        || lower_enum.starts_with("usb\\")
        || lower_iface.contains("usb audio")
        || lower_name.contains("usb");

    let dtype = match form_factor_value {
        Some(form_factor::HEADPHONES) => DeviceType::Headphones,
        Some(form_factor::HEADSET) => DeviceType::Headset,
        Some(form_factor::DIGITAL_AUDIO_DISPLAY) => DeviceType::Hdmi,
        Some(form_factor::SPDIF) => DeviceType::Spdif,
        Some(form_factor::LINE_LEVEL) => DeviceType::LineOut,
        Some(form_factor::SPEAKERS) if is_usb => DeviceType::Usb,
        Some(form_factor::SPEAKERS) => DeviceType::Speakers,
        _ if is_usb => DeviceType::Usb,
        _ if lower_name.contains("headphone") => DeviceType::Headphones,
        _ if lower_name.contains("headset") => DeviceType::Headset,
        _ if lower_name.contains("speaker") => DeviceType::Speakers,
        _ => DeviceType::Unknown,
    };

    (dtype, false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_bluetooth_headphones_and_speakers() {
        let (dt, bt) = classify_device_type(
            Some(form_factor::HEADPHONES),
            None,
            Some("BTHENUM"),
            "WH-1000XM5",
            "Bluetooth Audio",
        );
        assert_eq!(dt, DeviceType::Headphones);
        assert!(bt);

        let (dt2, bt2) = classify_device_type(
            Some(form_factor::SPEAKERS),
            None,
            Some("BTHENUM"),
            "JBL Flip 6",
            "Bluetooth",
        );
        assert_eq!(dt2, DeviceType::Bluetooth);
        assert!(bt2);
    }

    #[test]
    fn classifies_hdmi_dp_usb_and_speakers() {
        let (hdmi, bt) = classify_device_type(
            Some(form_factor::DIGITAL_AUDIO_DISPLAY),
            Some("{D9E55EA0-0C89-4692-84FF-EB3C4B0D172F}"),
            Some("HDAUDIO"),
            "DELL U2723QE",
            "NVIDIA High Definition Audio",
        );
        assert_eq!(hdmi, DeviceType::Hdmi);
        assert!(!bt);

        let (dp, _) = classify_device_type(
            None,
            Some("{E47E4031-3EA6-418D-8F9B-B73843CCB2AD}"),
            Some("HDAUDIO"),
            "Monitor Audio",
            "AMD High Definition Audio",
        );
        assert_eq!(dp, DeviceType::DisplayPort);

        let (usb, _) = classify_device_type(
            Some(form_factor::SPEAKERS),
            None,
            Some("USB"),
            "Audioengine A2+",
            "USB Audio Device",
        );
        assert_eq!(usb, DeviceType::Usb);

        let (spk, _) = classify_device_type(
            Some(form_factor::SPEAKERS),
            None,
            Some("HDAUDIO"),
            "Realtek Speakers",
            "Realtek(R) Audio",
        );
        assert_eq!(spk, DeviceType::Speakers);
    }
}
