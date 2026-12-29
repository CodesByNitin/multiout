//! Real-time WASAPI audio capture worker.
//!
//! Primary path (Windows 10 build 20348+ / Windows 11):
//!   Uses `ActivateAudioInterfaceAsync` with `VIRTUAL_AUDIO_DEVICE_PROCESS_LOOPBACK`
//!   and `PROCESS_LOOPBACK_MODE_EXCLUDE_TARGET_PROCESS_TREE` targeting our own PID.
//!   This captures audio *pre-endpoint-volume* (independent of primary speaker
//!   volume/mute) and mathematically prevents feedback loops.
//!
//! Fallback path (older Windows 10 builds or activation failure):
//!   Uses shared-mode event-driven endpoint loopback (`AUDCLNT_STREAMFLAGS_LOOPBACK`)
//!   on the current Windows default playback endpoint.
//!
//! Real-time rules upheld inside `capture_loop`:
//!   - No blocking mutexes (producer commands arrive via `try_recv()`).
//!   - No heap allocations per packet (preallocated decode/conversion buffers).
//!   - No synchronous logging or IPC.
//!   - Bounded waits (50 ms) so silence stalls never hang capture or shutdown.

use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::sync::mpsc::{Receiver, Sender};

use tracing::{info, warn};

use crate::audio::buffer::FrameProducer;
use crate::audio::mixer::{compute_peak, makeup_gain_from_db, soft_limit};
use crate::audio::resampler::{SampleEncoding, decode_to_f32};
use crate::audio::{CanonicalFormat, CaptureMode, SessionShared};
use crate::errors::{AppResult, MultiOutError};

/// Commands sent off-thread from the supervisor to update active fan-out rings.
pub enum ProducerCommand {
    Add {
        device_id: String,
        producer: FrameProducer,
    },
    Remove {
        device_id: String,
    },
}

/// Callback invoked once capture has initialized with the chosen mode/format,
/// or on fatal capture failure.
pub struct CaptureReadyInfo {
    pub mode: CaptureMode,
    pub format: CanonicalFormat,
    pub fallback_warning: Option<String>,
}

/// Compute `SampleEncoding` and channels/rate from a raw `WAVEFORMATEX`.
///
/// # Safety
/// `fmt`, if non-null, must point to a valid, properly aligned `WAVEFORMATEX`
/// (or `WAVEFORMATEXTENSIBLE` when `wFormatTag == WAVE_FORMAT_EXTENSIBLE`).
#[cfg(windows)]
pub unsafe fn parse_waveformat(
    fmt: *const windows::Win32::Media::Audio::WAVEFORMATEX,
) -> AppResult<(CanonicalFormat, SampleEncoding, usize)> {
    use windows::Win32::Media::Audio::{WAVE_FORMAT_PCM, WAVEFORMATEX, WAVEFORMATEXTENSIBLE};
    use windows::Win32::Media::KernelStreaming::{
        KSDATAFORMAT_SUBTYPE_PCM, WAVE_FORMAT_EXTENSIBLE,
    };
    use windows::Win32::Media::Multimedia::{
        KSDATAFORMAT_SUBTYPE_IEEE_FLOAT, WAVE_FORMAT_IEEE_FLOAT,
    };

    if fmt.is_null() {
        return Err(MultiOutError::Capture("Null WAVEFORMATEX returned".into()));
    }
    let wf: &WAVEFORMATEX = unsafe { &*fmt };
    let rate = wf.nSamplesPerSec;
    let channels = wf.nChannels;
    let bits = wf.wBitsPerSample;
    let tag = wf.wFormatTag as u32;
    let block_align = wf.nBlockAlign as usize;

    let encoding = match (bits, tag) {
        (8, WAVE_FORMAT_PCM) => SampleEncoding::U8,
        (16, WAVE_FORMAT_PCM) => SampleEncoding::I16,
        (24, WAVE_FORMAT_PCM) => SampleEncoding::I24Packed,
        (32, WAVE_FORMAT_PCM) => SampleEncoding::I32,
        (32, WAVE_FORMAT_IEEE_FLOAT) => SampleEncoding::F32,
        (64, WAVE_FORMAT_IEEE_FLOAT) => SampleEncoding::F64,
        (n, WAVE_FORMAT_EXTENSIBLE) => {
            let ext: &WAVEFORMATEXTENSIBLE = unsafe { &*(fmt as *const WAVEFORMATEXTENSIBLE) };
            let sub = ext.SubFormat;
            let valid = unsafe { ext.Samples.wValidBitsPerSample };
            if sub == KSDATAFORMAT_SUBTYPE_PCM {
                match n {
                    8 => SampleEncoding::U8,
                    16 => SampleEncoding::I16,
                    24 => SampleEncoding::I24Packed,
                    32 if valid == 24 => SampleEncoding::I24InI32,
                    32 => SampleEncoding::I32,
                    _ => {
                        return Err(MultiOutError::UnsupportedFormat {
                            device: "Capture".into(),
                            detail: format!("Unsupported PCM bit depth {n}"),
                        });
                    }
                }
            } else if sub == KSDATAFORMAT_SUBTYPE_IEEE_FLOAT {
                match n {
                    32 => SampleEncoding::F32,
                    64 => SampleEncoding::F64,
                    _ => {
                        return Err(MultiOutError::UnsupportedFormat {
                            device: "Capture".into(),
                            detail: format!("Unsupported float bit depth {n}"),
                        });
                    }
                }
            } else {
                return Err(MultiOutError::UnsupportedFormat {
                    device: "Capture".into(),
                    detail: "Unsupported extensible audio subtype".into(),
                });
            }
        }
        _ => {
            return Err(MultiOutError::UnsupportedFormat {
                device: "Capture".into(),
                detail: format!("Unsupported format tag {tag} / {bits}-bit"),
            });
        }
    };

    Ok((
        CanonicalFormat {
            sample_rate: rate,
            channels,
        },
        encoding,
        block_align,
    ))
}

/// Entry point of the dedicated capture thread.
#[cfg(windows)]
#[allow(clippy::too_many_arguments)]
pub fn run_capture_thread(
    shared: Arc<SessionShared>,
    prefer_process_loopback: bool,
    default_device_id: Option<String>,
    cmd_rx: Receiver<ProducerCommand>,
    recycle_tx: Sender<FrameProducer>,
    ready_tx: std::sync::mpsc::SyncSender<AppResult<CaptureReadyInfo>>,
    on_fatal: Box<dyn FnOnce(MultiOutError) + Send>,
) {
    let _com = match crate::audio::ComGuard::init_mta() {
        Ok(g) => g,
        Err(err) => {
            let _ = ready_tx.send(Err(err));
            return;
        }
    };
    let _mmcss = crate::audio::MmcssGuard::enter_pro_audio();

    let result = capture_session(
        &shared,
        prefer_process_loopback,
        default_device_id.as_deref(),
        &cmd_rx,
        &recycle_tx,
        ready_tx,
    );

    if let Err(err) = result {
        if !shared.shutdown.load(Ordering::Acquire) {
            warn!("Capture thread exited with error: {err}");
            on_fatal(err);
        }
    } else {
        info!("Capture thread exited cleanly");
    }
}

#[cfg(windows)]
fn capture_session(
    shared: &Arc<SessionShared>,
    prefer_process_loopback: bool,
    default_device_id: Option<&str>,
    cmd_rx: &Receiver<ProducerCommand>,
    recycle_tx: &Sender<FrameProducer>,
    ready_tx: std::sync::mpsc::SyncSender<AppResult<CaptureReadyInfo>>,
) -> AppResult<()> {
    use windows::Win32::Foundation::{CloseHandle, WAIT_TIMEOUT};
    use windows::Win32::Media::Audio::{
        AUDCLNT_BUFFERFLAGS_SILENT, AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_EVENTCALLBACK,
        AUDCLNT_STREAMFLAGS_LOOPBACK, IAudioCaptureClient, WAVEFORMATEX,
    };
    use windows::Win32::System::Com::CoTaskMemFree;
    use windows::Win32::System::Threading::{CreateEventW, WaitForSingleObject};

    struct EventGuard(windows::Win32::Foundation::HANDLE);
    impl Drop for EventGuard {
        fn drop(&mut self) {
            unsafe {
                let _ = CloseHandle(self.0);
            }
        }
    }

    let mut fallback_warning: Option<String> = None;
    let (client, mode, format, encoding, block_align, endpoint_vol) = if prefer_process_loopback {
        match activate_process_loopback_exclude_self(shared.format) {
            Ok((c, fmt)) => (
                c,
                CaptureMode::ProcessLoopbackExcludeSelf,
                fmt,
                SampleEncoding::F32,
                fmt.channels as usize * 4,
                None,
            ),
            Err(err) => {
                warn!("Process loopback unavailable ({err}); falling back to endpoint loopback");
                fallback_warning = Some(
                    "Pre-volume capture is unavailable on this Windows build; using endpoint loopback fallback."
                        .to_string(),
                );
                let (c, fmt, enc, ba, vol) = open_default_endpoint_loopback(default_device_id)?;
                (c, CaptureMode::EndpointLoopbackFallback, fmt, enc, ba, vol)
            }
        }
    } else {
        let (c, fmt, enc, ba, vol) = open_default_endpoint_loopback(default_device_id)?;
        (c, CaptureMode::EndpointLoopbackFallback, fmt, enc, ba, vol)
    };

    // Build WAVEFORMATEX for process loopback; endpoint loopback already holds MixFormat.
    let init_res = match mode {
        CaptureMode::ProcessLoopbackExcludeSelf => {
            let wf = WAVEFORMATEX {
                wFormatTag: 3, // WAVE_FORMAT_IEEE_FLOAT
                nChannels: format.channels,
                nSamplesPerSec: format.sample_rate,
                nAvgBytesPerSec: format.sample_rate * (format.channels as u32 * 4),
                nBlockAlign: format.channels * 4,
                wBitsPerSample: 32,
                cbSize: 0,
            };
            // Buffer duration 0 lets the virtual device choose its optimal default.
            unsafe {
                client.Initialize(
                    AUDCLNT_SHAREMODE_SHARED,
                    AUDCLNT_STREAMFLAGS_LOOPBACK | AUDCLNT_STREAMFLAGS_EVENTCALLBACK,
                    0,
                    0,
                    &wf,
                    None,
                )
            }
        }
        CaptureMode::EndpointLoopbackFallback => unsafe {
            let mix = client.GetMixFormat().map_err(|e| {
                MultiOutError::from_hresult("Default device", e.code().0, "GetMixFormat")
            })?;
            let hr = client.Initialize(
                AUDCLNT_SHAREMODE_SHARED,
                AUDCLNT_STREAMFLAGS_LOOPBACK | AUDCLNT_STREAMFLAGS_EVENTCALLBACK,
                400_000, // 40 ms shared ring
                0,
                mix,
                None,
            );
            CoTaskMemFree(Some(mix as *const _));
            hr
        },
    };
    if let Err(e) = init_res {
        let err = MultiOutError::from_hresult("Capture", e.code().0, "Initialize");
        let _ = ready_tx.send(Err(MultiOutError::Capture(err.to_string())));
        return Err(err);
    }

    let event = unsafe { CreateEventW(None, false, false, None) }
        .map_err(|e| MultiOutError::Capture(format!("CreateEventW failed: {e}")))?;
    let event_guard = EventGuard(event);

    unsafe { client.SetEventHandle(event_guard.0) }
        .map_err(|e| MultiOutError::from_hresult("Capture", e.code().0, "SetEventHandle"))?;

    let capture_client: IAudioCaptureClient = unsafe { client.GetService() }
        .map_err(|e| MultiOutError::from_hresult("Capture", e.code().0, "GetService"))?;

    unsafe { client.Start() }
        .map_err(|e| MultiOutError::from_hresult("Capture", e.code().0, "Start"))?;

    // Inform supervisor we are live before entering real-time loop.
    let _ = ready_tx.send(Ok(CaptureReadyInfo {
        mode,
        format,
        fallback_warning,
    }));

    info!(
        "Capture started: mode={mode:?}, rate={}Hz, ch={}",
        format.sample_rate, format.channels
    );

    // Preallocate producer list and decode buffer (zero allocations in hot loop).
    let mut producers: Vec<(String, FrameProducer)> = Vec::with_capacity(32);
    let max_scratch_samples = (format.sample_rate as usize / 2) * format.channels as usize;
    let mut scratch_f32: Vec<f32> = vec![0.0; max_scratch_samples.max(8192)];

    let mut last_makeup_check = std::time::Instant::now();
    let mut cached_makeup_gain = 1.0f32;
    let mut pending_stop = false;

    while !shared.shutdown.load(Ordering::Acquire) {
        // Non-blocking drain of fan-out updates from supervisor.
        while let Ok(cmd) = cmd_rx.try_recv() {
            match cmd {
                ProducerCommand::Add {
                    device_id,
                    producer,
                } => {
                    if !producers.iter().any(|(id, _)| id == &device_id) {
                        producers.push((device_id, producer));
                    } else {
                        let _ = recycle_tx.send(producer);
                    }
                }
                ProducerCommand::Remove { device_id } => {
                    if let Some(pos) = producers.iter().position(|(id, _)| id == &device_id) {
                        let (_, removed) = producers.swap_remove(pos);
                        // Send back to supervisor so heap deallocation happens off the RT thread.
                        let _ = recycle_tx.send(removed);
                    }
                }
            }
        }

        // Bounded 50 ms wait prevents hanging when system audio pauses completely.
        let wait_res = unsafe { WaitForSingleObject(event_guard.0, 50) };
        if shared.shutdown.load(Ordering::Acquire) {
            pending_stop = true;
            break;
        }
        if wait_res == WAIT_TIMEOUT {
            shared.set_source_peak(0.0);
            continue;
        }

        // Refresh fallback make-up gain every ~200 ms if running endpoint loopback.
        if mode == CaptureMode::EndpointLoopbackFallback
            && last_makeup_check.elapsed().as_millis() >= 200
        {
            last_makeup_check = std::time::Instant::now();
            if shared.fallback_makeup_enabled() {
                if let Some(ref vol) = endpoint_vol {
                    let db = unsafe { vol.GetMasterVolumeLevel() }.unwrap_or(0.0);
                    let muted = unsafe { vol.GetMute() }
                        .map(|b| b.as_bool())
                        .unwrap_or(false);
                    cached_makeup_gain = makeup_gain_from_db(db, muted);
                } else {
                    cached_makeup_gain = 1.0;
                }
            } else {
                cached_makeup_gain = 1.0;
            }
        }

        // Drain every ready packet in this wakeup.
        loop {
            let mut data_ptr: *mut u8 = std::ptr::null_mut();
            let mut frames: u32 = 0;
            let mut flags: u32 = 0;
            let mut dev_pos: u64 = 0;
            let mut qpc_pos: u64 = 0;

            let hr = unsafe {
                capture_client.GetBuffer(
                    &mut data_ptr,
                    &mut frames,
                    &mut flags,
                    Some(&mut dev_pos),
                    Some(&mut qpc_pos),
                )
            };
            if let Err(e) = hr {
                let code = e.code().0 as u32;
                // AUDCLNT_S_BUFFER_EMPTY (0x08890001) or transient empty packet
                if code == 0x0889_0001 {
                    break;
                }
                unsafe {
                    let _ = client.Stop();
                }
                return Err(MultiOutError::from_hresult(
                    "Capture",
                    e.code().0,
                    "GetBuffer",
                ));
            }

            if frames == 0 {
                let _ = unsafe { capture_client.ReleaseBuffer(0) };
                break;
            }

            let sample_count = (frames as usize) * (format.channels as usize);
            let process_len = sample_count.min(scratch_f32.len());
            let is_silent =
                (flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32) != 0 || data_ptr.is_null();

            if is_silent {
                scratch_f32[..process_len].fill(0.0);
            } else {
                let byte_len = (frames as usize) * block_align;
                let raw = unsafe { std::slice::from_raw_parts(data_ptr, byte_len) };
                decode_to_f32(raw, encoding, &mut scratch_f32[..process_len]);
            }

            let release_res = unsafe { capture_client.ReleaseBuffer(frames) };
            if let Err(e) = release_res {
                unsafe {
                    let _ = client.Stop();
                }
                return Err(MultiOutError::from_hresult(
                    "Capture",
                    e.code().0,
                    "ReleaseBuffer",
                ));
            }

            // Apply make-up gain + soft limiter only in endpoint-loopback fallback mode.
            if !is_silent
                && mode == CaptureMode::EndpointLoopbackFallback
                && cached_makeup_gain > 1.001
            {
                for s in &mut scratch_f32[..process_len] {
                    *s = soft_limit(*s * cached_makeup_gain);
                }
            }

            let peak = if is_silent {
                0.0
            } else {
                compute_peak(&scratch_f32[..process_len])
            };
            shared.set_source_peak(peak);
            if peak > 1e-4 {
                shared.mark_audio_active();
            }

            // Fan out whole frames independently into every active secondary ring buffer.
            let samples = &scratch_f32[..process_len];
            for (_, producer) in &mut producers {
                let _ = producer.push_frames(samples);
            }
        }
    }

    let _ = pending_stop;
    unsafe {
        let _ = client.Stop();
    }
    // Recycle producers cleanly off the RT thread.
    for (_, p) in producers.drain(..) {
        let _ = recycle_tx.send(p);
    }
    Ok(())
}

/// Activate `IAudioClient` for system-wide process loopback excluding MultiOut's PID.
#[cfg(windows)]
fn activate_process_loopback_exclude_self(
    target_format: CanonicalFormat,
) -> AppResult<(windows::Win32::Media::Audio::IAudioClient, CanonicalFormat)> {
    use std::sync::{Condvar, Mutex};
    use std::time::Duration;
    use windows::Win32::Media::Audio::{
        AUDIOCLIENT_ACTIVATION_PARAMS, AUDIOCLIENT_ACTIVATION_PARAMS_0,
        AUDIOCLIENT_ACTIVATION_TYPE_PROCESS_LOOPBACK, AUDIOCLIENT_PROCESS_LOOPBACK_PARAMS,
        ActivateAudioInterfaceAsync, IActivateAudioInterfaceAsyncOperation,
        IActivateAudioInterfaceCompletionHandler, IActivateAudioInterfaceCompletionHandler_Impl,
        IAudioClient, PROCESS_LOOPBACK_MODE_EXCLUDE_TARGET_PROCESS_TREE,
        VIRTUAL_AUDIO_DEVICE_PROCESS_LOOPBACK,
    };
    use windows::Win32::System::Com::StructuredStorage::{PROPVARIANT, PropVariantClear};
    use windows::Win32::System::Com::{CoTaskMemAlloc, CoTaskMemFree};
    use windows_core::{HRESULT, IUnknown, Interface, implement};

    #[derive(Default)]
    struct ActivationSignal {
        done: Mutex<bool>,
        cv: Condvar,
    }

    #[implement(IActivateAudioInterfaceCompletionHandler)]
    struct CompletionHandler {
        signal: Arc<ActivationSignal>,
    }

    impl IActivateAudioInterfaceCompletionHandler_Impl for CompletionHandler_Impl {
        fn ActivateCompleted(
            &self,
            _op: windows_core::InRef<'_, IActivateAudioInterfaceAsyncOperation>,
        ) -> windows_core::Result<()> {
            let mut done = self.signal.done.lock().unwrap_or_else(|e| e.into_inner());
            *done = true;
            self.signal.cv.notify_all();
            Ok(())
        }
    }

    // RAII guard for PROPVARIANT (windows-rs 0.61+/0.101 no longer clears on Drop).
    struct PropVarGuard(PROPVARIANT);
    impl Drop for PropVarGuard {
        fn drop(&mut self) {
            unsafe {
                let _ = PropVariantClear(&mut self.0);
            }
        }
    }

    let params = AUDIOCLIENT_ACTIVATION_PARAMS {
        ActivationType: AUDIOCLIENT_ACTIVATION_TYPE_PROCESS_LOOPBACK,
        Anonymous: AUDIOCLIENT_ACTIVATION_PARAMS_0 {
            ProcessLoopbackParams: AUDIOCLIENT_PROCESS_LOOPBACK_PARAMS {
                TargetProcessId: std::process::id(),
                ProcessLoopbackMode: PROCESS_LOOPBACK_MODE_EXCLUDE_TARGET_PROCESS_TREE,
            },
        },
    };

    let blob_len = core::mem::size_of::<AUDIOCLIENT_ACTIVATION_PARAMS>();
    let blob_ptr = unsafe { CoTaskMemAlloc(blob_len) };
    if blob_ptr.is_null() {
        return Err(MultiOutError::Capture("CoTaskMemAlloc failed".into()));
    }
    unsafe {
        core::ptr::copy_nonoverlapping(
            (&params as *const AUDIOCLIENT_ACTIVATION_PARAMS).cast::<u8>(),
            blob_ptr.cast::<u8>(),
            blob_len,
        );
    }

    // Wrap blob in VT_BLOB PROPVARIANT (vt = 65).
    // On x64: vt at offset 0 (u16), cbSize at offset 8 (u32), pBlobData at offset 16 (*mut u8).
    let mut raw_pv: [u8; 24] = [0; 24];
    unsafe {
        let p = raw_pv.as_mut_ptr();
        core::ptr::write_unaligned(p as *mut u16, 65u16); // VT_BLOB
        core::ptr::write_unaligned(p.add(8) as *mut u32, blob_len as u32);
        core::ptr::write_unaligned(p.add(16) as *mut *mut u8, blob_ptr.cast::<u8>());
    }
    let propvar = unsafe {
        let pv: PROPVARIANT = core::ptr::read_unaligned(raw_pv.as_ptr() as *const PROPVARIANT);
        PropVarGuard(pv)
    };
    let _ = CoTaskMemFree; // Freed automatically by PropVariantClear on Drop.

    let signal = Arc::new(ActivationSignal::default());
    let handler: IActivateAudioInterfaceCompletionHandler = CompletionHandler {
        signal: Arc::clone(&signal),
    }
    .into();

    let op = unsafe {
        ActivateAudioInterfaceAsync(
            VIRTUAL_AUDIO_DEVICE_PROCESS_LOOPBACK,
            &IAudioClient::IID,
            Some(&propvar.0),
            &handler,
        )
    }
    .map_err(|e| MultiOutError::Capture(format!("ActivateAudioInterfaceAsync failed: {e}")))?;

    {
        let guard = signal.done.lock().unwrap_or_else(|e| e.into_inner());
        let (_guard, timeout) = signal
            .cv
            .wait_timeout_while(guard, Duration::from_secs(5), |done| !*done)
            .unwrap_or_else(|e| e.into_inner());
        if timeout.timed_out() {
            return Err(MultiOutError::Capture(
                "Process loopback activation timed out".into(),
            ));
        }
    }

    let mut hr = HRESULT(0);
    let mut unk: Option<IUnknown> = None;
    unsafe { op.GetActivateResult(&mut hr, &mut unk) }
        .map_err(|e| MultiOutError::Capture(format!("GetActivateResult failed: {e}")))?;
    drop(op); // Release operation promptly so subsequent activations succeed.

    if hr.is_err() {
        return Err(MultiOutError::from_hresult(
            "ProcessLoopback",
            hr.0,
            "ActivateAudioInterfaceAsync",
        ));
    }

    let client = unk
        .ok_or_else(|| MultiOutError::Capture("Activation returned null interface".into()))?
        .cast::<IAudioClient>()
        .map_err(|e| MultiOutError::Capture(format!("Cast to IAudioClient failed: {e}")))?;

    // Clamp to reasonable canonical format (stereo default if weird)
    let fmt = CanonicalFormat {
        sample_rate: if target_format.sample_rate >= 8_000 {
            target_format.sample_rate
        } else {
            48_000
        },
        channels: target_format.channels.clamp(1, 8),
    };
    Ok((client, fmt))
}

#[cfg(windows)]
fn open_default_endpoint_loopback(
    default_device_id: Option<&str>,
) -> AppResult<(
    windows::Win32::Media::Audio::IAudioClient,
    CanonicalFormat,
    SampleEncoding,
    usize,
    Option<windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume>,
)> {
    use windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume;
    use windows::Win32::Media::Audio::{
        IAudioClient, IMMDeviceEnumerator, MMDeviceEnumerator, eMultimedia, eRender,
    };
    use windows::Win32::System::Com::{CLSCTX_ALL, CoCreateInstance, CoTaskMemFree};
    use windows_core::HSTRING;

    let enumerator: IMMDeviceEnumerator = unsafe {
        CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)
    }
    .map_err(|e| MultiOutError::from_hresult("System", e.code().0, "Create MMDeviceEnumerator"))?;

    let device = match default_device_id {
        Some(id) => {
            let wide = HSTRING::from(id);
            unsafe { enumerator.GetDevice(&wide) }
                .or_else(|_| unsafe { enumerator.GetDefaultAudioEndpoint(eRender, eMultimedia) })
        }
        None => unsafe { enumerator.GetDefaultAudioEndpoint(eRender, eMultimedia) },
    }
    .map_err(|e| {
        MultiOutError::from_hresult("Default device", e.code().0, "GetDefaultAudioEndpoint")
    })?;

    let client: IAudioClient = unsafe { device.Activate(CLSCTX_ALL, None) }.map_err(|e| {
        MultiOutError::from_hresult("Default device", e.code().0, "Activate IAudioClient")
    })?;

    let mix = unsafe { client.GetMixFormat() }
        .map_err(|e| MultiOutError::from_hresult("Default device", e.code().0, "GetMixFormat"))?;
    let parsed = unsafe { parse_waveformat(mix) };
    unsafe { CoTaskMemFree(Some(mix as *const _)) };
    let (fmt, enc, block_align) = parsed?;

    let vol: Option<IAudioEndpointVolume> = unsafe { device.Activate(CLSCTX_ALL, None) }.ok();
    Ok((client, fmt, enc, block_align, vol))
}
