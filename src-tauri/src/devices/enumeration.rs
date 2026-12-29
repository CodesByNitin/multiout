//! Windows Core Audio playback endpoint enumeration and metadata inspection.

use crate::devices::{AudioDevice, DeviceState, classify_device_type};
use crate::errors::{AppResult, MultiOutError};

/// Enumerate Windows render (playback) endpoints using `IMMDeviceEnumerator`.
///
/// Queries active, unplugged, and disabled endpoints (excluding `NOTPRESENT`)
/// so users can see connected status changes and reconnect previously paired devices.
#[cfg(windows)]
pub fn enumerate_playback_devices() -> AppResult<Vec<AudioDevice>> {
    use windows::Win32::Foundation::PROPERTYKEY;
    use windows::Win32::Media::Audio::{
        DEVICE_STATE, DEVICE_STATE_ACTIVE, DEVICE_STATE_DISABLED, DEVICE_STATE_UNPLUGGED,
        IMMDevice, IMMDeviceEnumerator, MMDeviceEnumerator, eMultimedia, eRender,
    };
    use windows::Win32::System::Com::StructuredStorage::{PROPVARIANT, PropVariantClear};
    use windows::Win32::System::Com::{CLSCTX_ALL, CoCreateInstance, CoTaskMemFree, STGM_READ};
    use windows::Win32::UI::Shell::PropertiesSystem::IPropertyStore;
    use windows_core::GUID;

    // Standard Windows SDK property keys defined explicitly to remain decoupled
    // from optional windows-rs feature namespaces.
    const PKEY_DEVICE_FRIENDLY_NAME: PROPERTYKEY = PROPERTYKEY {
        fmtid: GUID::from_u128(0xa45c254e_df1c_4efd_8020_67d146a850e0),
        pid: 14,
    };
    const PKEY_DEVICE_ENUMERATOR_NAME: PROPERTYKEY = PROPERTYKEY {
        fmtid: GUID::from_u128(0xa45c254e_df1c_4efd_8020_67d146a850e0),
        pid: 24,
    };
    const PKEY_DEVICE_INTERFACE_FRIENDLY_NAME: PROPERTYKEY = PROPERTYKEY {
        fmtid: GUID::from_u128(0x026e516e_b814_414b_83cd_856d6fef4822),
        pid: 2,
    };
    const PKEY_AUDIO_ENDPOINT_FORM_FACTOR: PROPERTYKEY = PROPERTYKEY {
        fmtid: GUID::from_u128(0x1da5d803_d492_4edd_8c23_e0c0ffee7f0e),
        pid: 0,
    };
    const PKEY_AUDIO_ENDPOINT_JACK_SUB_TYPE: PROPERTYKEY = PROPERTYKEY {
        fmtid: GUID::from_u128(0x1da5d803_d492_4edd_8c23_e0c0ffee7f0e),
        pid: 8,
    };

    struct PropVarGuard(PROPVARIANT);
    impl Drop for PropVarGuard {
        fn drop(&mut self) {
            unsafe {
                let _ = PropVariantClear(&mut self.0);
            }
        }
    }

    fn read_string_prop(store: &IPropertyStore, key: &PROPERTYKEY) -> Option<String> {
        let pv = unsafe { store.GetValue(key) }.ok()?;
        let guard = PropVarGuard(pv);
        let text = unsafe {
            let s =
                windows::Win32::System::Com::StructuredStorage::PropVariantToStringAlloc(&guard.0)
                    .ok()?;
            let out = s.to_string().ok();
            CoTaskMemFree(Some(s.0 as *const _));
            out
        }?;
        let trimmed = text.trim();
        if trimmed.is_empty() {
            None
        } else {
            Some(trimmed.to_string())
        }
    }

    fn read_u32_prop(store: &IPropertyStore, key: &PROPERTYKEY) -> Option<u32> {
        let pv = unsafe { store.GetValue(key) }.ok()?;
        let guard = PropVarGuard(pv);
        let raw_ptr = (&guard.0 as *const PROPVARIANT).cast::<u8>();
        let vt = unsafe { core::ptr::read_unaligned(raw_ptr as *const u16) };
        // VT_UI4 = 19, VT_INT = 22, VT_I4 = 3
        if vt == 19 || vt == 22 || vt == 3 {
            let val = unsafe { core::ptr::read_unaligned(raw_ptr.add(8) as *const u32) };
            Some(val)
        } else {
            None
        }
    }

    fn map_state(raw: DEVICE_STATE) -> DeviceState {
        if raw == DEVICE_STATE_ACTIVE {
            DeviceState::Active
        } else if raw == DEVICE_STATE_UNPLUGGED {
            DeviceState::Unplugged
        } else if raw == DEVICE_STATE_DISABLED {
            DeviceState::Disabled
        } else {
            DeviceState::NotPresent
        }
    }

    let _com = crate::audio::ComGuard::init_mta()?;

    let enumerator: IMMDeviceEnumerator = unsafe {
        CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)
    }
    .map_err(|e| MultiOutError::from_hresult("System", e.code().0, "Create MMDeviceEnumerator"))?;

    let default_id = unsafe { enumerator.GetDefaultAudioEndpoint(eRender, eMultimedia) }
        .ok()
        .and_then(|dev| {
            let id_pwstr = unsafe { dev.GetId() }.ok()?;
            let id = unsafe { id_pwstr.to_string() }.ok();
            unsafe { CoTaskMemFree(Some(id_pwstr.0 as *const _)) };
            id
        });

    let mask =
        DEVICE_STATE(DEVICE_STATE_ACTIVE.0 | DEVICE_STATE_UNPLUGGED.0 | DEVICE_STATE_DISABLED.0);
    let collection = unsafe { enumerator.EnumAudioEndpoints(eRender, mask) }
        .map_err(|e| MultiOutError::from_hresult("System", e.code().0, "EnumAudioEndpoints"))?;
    let count = unsafe { collection.GetCount() }
        .map_err(|e| MultiOutError::from_hresult("System", e.code().0, "GetCount"))?;

    let mut devices = Vec::with_capacity(count as usize);

    for idx in 0..count {
        let device: IMMDevice = match unsafe { collection.Item(idx) } {
            Ok(d) => d,
            Err(_) => continue,
        };

        let id_pwstr = match unsafe { device.GetId() } {
            Ok(p) => p,
            Err(_) => continue,
        };
        let id = match unsafe { id_pwstr.to_string() } {
            Ok(s) => s,
            Err(_) => {
                unsafe { CoTaskMemFree(Some(id_pwstr.0 as *const _)) };
                continue;
            }
        };
        unsafe { CoTaskMemFree(Some(id_pwstr.0 as *const _)) };

        let state = unsafe { device.GetState() }
            .map(map_state)
            .unwrap_or(DeviceState::NotPresent);

        let store = unsafe { device.OpenPropertyStore(STGM_READ) }.ok();
        let name = store
            .as_ref()
            .and_then(|s| read_string_prop(s, &PKEY_DEVICE_FRIENDLY_NAME))
            .unwrap_or_else(|| "Audio Output".to_string());
        let interface_name = store
            .as_ref()
            .and_then(|s| read_string_prop(s, &PKEY_DEVICE_INTERFACE_FRIENDLY_NAME))
            .unwrap_or_default();
        let enumerator_name = store
            .as_ref()
            .and_then(|s| read_string_prop(s, &PKEY_DEVICE_ENUMERATOR_NAME));
        let form_factor_val = store
            .as_ref()
            .and_then(|s| read_u32_prop(s, &PKEY_AUDIO_ENDPOINT_FORM_FACTOR));
        let jack_subtype = store
            .as_ref()
            .and_then(|s| read_string_prop(s, &PKEY_AUDIO_ENDPOINT_JACK_SUB_TYPE));

        let (device_type, is_bluetooth) = classify_device_type(
            form_factor_val,
            jack_subtype.as_deref(),
            enumerator_name.as_deref(),
            &name,
            &interface_name,
        );

        let (sample_rate, channels, bits_per_sample) = if state == DeviceState::Active {
            query_mix_format(&device).unwrap_or((0, 0, 0))
        } else {
            (0, 0, 0)
        };

        let is_default = default_id.as_deref() == Some(id.as_str());

        devices.push(AudioDevice {
            id,
            name,
            interface_name,
            device_type,
            state,
            is_default,
            is_bluetooth,
            sample_rate,
            channels,
            bits_per_sample,
        });
    }

    Ok(devices)
}

#[cfg(windows)]
fn query_mix_format(device: &windows::Win32::Media::Audio::IMMDevice) -> Option<(u32, u16, u16)> {
    use windows::Win32::Media::Audio::IAudioClient;
    use windows::Win32::System::Com::{CLSCTX_ALL, CoTaskMemFree};

    let client: IAudioClient = unsafe { device.Activate(CLSCTX_ALL, None) }.ok()?;
    let fmt_ptr = unsafe { client.GetMixFormat() }.ok()?;
    let wf = unsafe { &*fmt_ptr };
    let tuple = (wf.nSamplesPerSec, wf.nChannels, wf.wBitsPerSample);
    unsafe { CoTaskMemFree(Some(fmt_ptr as *const _)) };
    Some(tuple)
}

/// Query the native mix format of the current default playback endpoint (or fallback 48 kHz stereo).
#[cfg(windows)]
pub fn default_mix_format() -> crate::audio::CanonicalFormat {
    use windows::Win32::Media::Audio::{
        IMMDeviceEnumerator, MMDeviceEnumerator, eMultimedia, eRender,
    };
    use windows::Win32::System::Com::{CLSCTX_ALL, CoCreateInstance};

    let fallback = crate::audio::CanonicalFormat {
        sample_rate: 48_000,
        channels: 2,
    };
    let Ok(_com) = crate::audio::ComGuard::init_mta() else {
        return fallback;
    };
    let Ok(enumerator): Result<IMMDeviceEnumerator, _> =
        (unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) })
    else {
        return fallback;
    };
    let Ok(device) = (unsafe { enumerator.GetDefaultAudioEndpoint(eRender, eMultimedia) }) else {
        return fallback;
    };
    match query_mix_format(&device) {
        Some((sr, ch, _)) if sr >= 8_000 && ch >= 1 => crate::audio::CanonicalFormat {
            sample_rate: sr,
            channels: ch.clamp(1, 8),
        },
        _ => fallback,
    }
}

#[cfg(not(windows))]
pub fn enumerate_playback_devices() -> AppResult<Vec<AudioDevice>> {
    Ok(Vec::new())
}

#[cfg(not(windows))]
pub fn default_mix_format() -> crate::audio::CanonicalFormat {
    crate::audio::CanonicalFormat {
        sample_rate: 48_000,
        channels: 2,
    }
}
