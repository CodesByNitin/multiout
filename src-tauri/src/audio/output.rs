//! Per-device independent WASAPI playback worker thread.
//!
//! Each selected secondary endpoint owns:
//! - One isolated MMCSS `"Pro Audio"` thread & MTA COM apartment.
//! - One lock-free SPSC `FrameConsumer` reading canonical source frames.
//! - Its own `DriftCorrector`, `CubicResampler`, `ChannelMapper`, and smoothers.
//! - Its own automatic reconnect loop on disconnect/sleep-resume without
//!   disturbing the capture stream or any sibling output.

use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use tracing::{info, warn};

use crate::audio::buffer::FrameConsumer;
use crate::audio::capture::parse_waveformat;
use crate::audio::mixer::{GainSmoother, balance_gains, process_gain_and_balance, volume_to_gain};
use crate::audio::resampler::{ChannelMapper, CubicResampler, SampleEncoding, encode_from_f32};
use crate::audio::synchronization::{DriftCorrector, SyncAction, frames_to_ms, ms_to_frames};
use crate::audio::{OutputRunState, OutputShared, SessionShared};
use crate::errors::{AppResult, MultiOutError};

/// Callback fired whenever an output transitions state or hits a notable error.
pub type StatusCallback = Arc<dyn Fn(&str, OutputRunState, Option<String>) + Send + Sync>;

/// Entry point of a single secondary output device's render thread.
#[cfg(windows)]
pub fn run_output_thread(
    shared: Arc<SessionShared>,
    out_shared: Arc<OutputShared>,
    mut consumer: FrameConsumer,
    on_status: StatusCallback,
) {
    let _com = match crate::audio::ComGuard::init_mta() {
        Ok(g) => g,
        Err(err) => {
            out_shared.set_state(OutputRunState::Failed);
            out_shared.set_error_blocking(Some(err.to_string()));
            on_status(
                &out_shared.device_id,
                OutputRunState::Failed,
                Some(err.to_string()),
            );
            return;
        }
    };
    let _mmcss = crate::audio::MmcssGuard::enter_pro_audio();

    let mut backoff_ms = 300u64;
    let mut consecutive_failures = 0u32;

    while !shared.shutdown.load(Ordering::Acquire) && !out_shared.should_stop() {
        out_shared.set_state(OutputRunState::Starting);
        on_status(&out_shared.device_id, OutputRunState::Starting, None);

        match render_session(&shared, &out_shared, &mut consumer, &on_status) {
            Ok(()) => break,
            Err(err) => {
                if shared.shutdown.load(Ordering::Acquire) || out_shared.should_stop() {
                    break;
                }
                let msg = err.to_string();
                warn!("Output {} interrupted: {msg}", out_shared.device_id);
                out_shared.set_peak(0.0);
                out_shared.set_error_blocking(Some(msg.clone()));

                if !shared.auto_reconnect() {
                    out_shared.set_state(OutputRunState::Failed);
                    on_status(&out_shared.device_id, OutputRunState::Failed, Some(msg));
                    return;
                }

                consecutive_failures = consecutive_failures.saturating_add(1);
                let state = if consecutive_failures >= 1 {
                    OutputRunState::Reconnecting
                } else {
                    OutputRunState::Failed
                };
                out_shared.set_state(state);
                on_status(&out_shared.device_id, state, Some(msg));

                // Sleep in small slices so shutdown or hot-plug wake interrupts immediately.
                let deadline = Instant::now() + Duration::from_millis(backoff_ms);
                while Instant::now() < deadline {
                    if shared.shutdown.load(Ordering::Acquire) || out_shared.should_stop() {
                        break;
                    }
                    if out_shared.take_reconnect_wake() {
                        backoff_ms = 300;
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(50));
                }
                backoff_ms = (backoff_ms * 2).min(5_000);
            }
        }
    }

    out_shared.set_peak(0.0);
    out_shared.set_state(OutputRunState::Stopped);
    on_status(&out_shared.device_id, OutputRunState::Stopped, None);
    info!("Output worker stopped for {}", out_shared.device_id);
}

#[cfg(windows)]
fn render_session(
    shared: &Arc<SessionShared>,
    out_shared: &Arc<OutputShared>,
    consumer: &mut FrameConsumer,
    on_status: &StatusCallback,
) -> AppResult<()> {
    use windows::Win32::Foundation::{CloseHandle, WAIT_TIMEOUT};
    use windows::Win32::Media::Audio::{
        AUDCLNT_BUFFERFLAGS_SILENT, AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM,
        AUDCLNT_STREAMFLAGS_EVENTCALLBACK, AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY, IAudioClient,
        IAudioRenderClient, IMMDeviceEnumerator, MMDeviceEnumerator, WAVEFORMATEX,
    };
    use windows::Win32::System::Com::{CLSCTX_ALL, CoCreateInstance, CoTaskMemFree};
    use windows::Win32::System::Threading::{CreateEventW, WaitForSingleObject};
    use windows_core::HSTRING;

    struct EventGuard(windows::Win32::Foundation::HANDLE);
    impl Drop for EventGuard {
        fn drop(&mut self) {
            unsafe {
                let _ = CloseHandle(self.0);
            }
        }
    }

    let dev_id = &out_shared.device_id;
    let enumerator: IMMDeviceEnumerator = unsafe {
        CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)
    }
    .map_err(|e| MultiOutError::from_hresult(dev_id, e.code().0, "Create MMDeviceEnumerator"))?;

    let wide_id = HSTRING::from(dev_id.as_str());
    let device = unsafe { enumerator.GetDevice(&wide_id) }
        .map_err(|e| MultiOutError::from_hresult(dev_id, e.code().0, "GetDevice"))?;

    let client: IAudioClient = unsafe { device.Activate(CLSCTX_ALL, None) }
        .map_err(|e| MultiOutError::from_hresult(dev_id, e.code().0, "Activate IAudioClient"))?;

    let mix_ptr = unsafe { client.GetMixFormat() }
        .map_err(|e| MultiOutError::from_hresult(dev_id, e.code().0, "GetMixFormat"))?;
    let parsed = unsafe { parse_waveformat(mix_ptr) };
    let (mix_fmt, mix_enc, mix_block_align) = match parsed {
        Ok(t) => t,
        Err(e) => {
            unsafe { CoTaskMemFree(Some(mix_ptr as *const _)) };
            return Err(e);
        }
    };

    let dst_rate = mix_fmt.sample_rate;
    let dst_channels = mix_fmt.channels.clamp(1, 8);
    let buffer_duration_hns = 300_000i64; // 30 ms shared endpoint buffer for stability

    // Prefer IEEE float32 at the device's native rate & channels so WASAPI does
    // zero unnecessary format conversion; fall back to exact MixFormat if rejected.
    let float_wf = WAVEFORMATEX {
        wFormatTag: 3, // WAVE_FORMAT_IEEE_FLOAT
        nChannels: dst_channels,
        nSamplesPerSec: dst_rate,
        nAvgBytesPerSec: dst_rate * (dst_channels as u32 * 4),
        nBlockAlign: dst_channels * 4,
        wBitsPerSample: 32,
        cbSize: 0,
    };

    let (active_encoding, active_block_align) = match unsafe {
        client.Initialize(
            AUDCLNT_SHAREMODE_SHARED,
            AUDCLNT_STREAMFLAGS_EVENTCALLBACK
                | AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM
                | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY,
            buffer_duration_hns,
            0,
            &float_wf,
            None,
        )
    } {
        Ok(()) => (SampleEncoding::F32, dst_channels as usize * 4),
        Err(_) => {
            let hr = unsafe {
                client.Initialize(
                    AUDCLNT_SHAREMODE_SHARED,
                    AUDCLNT_STREAMFLAGS_EVENTCALLBACK,
                    buffer_duration_hns,
                    0,
                    mix_ptr,
                    None,
                )
            };
            if let Err(e) = hr {
                unsafe { CoTaskMemFree(Some(mix_ptr as *const _)) };
                return Err(MultiOutError::from_hresult(
                    dev_id,
                    e.code().0,
                    "Initialize",
                ));
            }
            (mix_enc, mix_block_align)
        }
    };
    unsafe { CoTaskMemFree(Some(mix_ptr as *const _)) };

    let event =
        unsafe { CreateEventW(None, false, false, None) }.map_err(|e| MultiOutError::Stream {
            device: dev_id.clone(),
            detail: format!("CreateEventW failed: {e}"),
        })?;
    let event_guard = EventGuard(event);

    unsafe { client.SetEventHandle(event_guard.0) }
        .map_err(|e| MultiOutError::from_hresult(dev_id, e.code().0, "SetEventHandle"))?;

    let buffer_frames = unsafe { client.GetBufferSize() }
        .map_err(|e| MultiOutError::from_hresult(dev_id, e.code().0, "GetBufferSize"))?
        as usize;

    let stream_latency_ms = unsafe { client.GetStreamLatency() }
        .map(|hns| (hns.max(0) as f32) / 10_000.0)
        .unwrap_or(0.0);

    let render_client: IAudioRenderClient = unsafe { client.GetService() }
        .map_err(|e| MultiOutError::from_hresult(dev_id, e.code().0, "GetService"))?;

    // Clear stale pre-reconnect audio and start clean.
    let _ = consumer.clear();

    // Pre-fill endpoint buffer with silence before Start to avoid initial startup glitch.
    if buffer_frames > 0 {
        if let Ok(_ptr) = unsafe { render_client.GetBuffer(buffer_frames as u32) } {
            let _ = unsafe {
                render_client
                    .ReleaseBuffer(buffer_frames as u32, AUDCLNT_BUFFERFLAGS_SILENT.0 as u32)
            };
        }
    }

    unsafe { client.Start() }
        .map_err(|e| MultiOutError::from_hresult(dev_id, e.code().0, "Start"))?;

    out_shared.set_device_format(dst_rate, dst_channels);
    out_shared.set_stream_latency_ms(stream_latency_ms);
    out_shared.set_error(None);
    out_shared.set_state(OutputRunState::Active);
    on_status(dev_id, OutputRunState::Active, None);
    info!(
        "Output active: {} ({}Hz, {}ch, {:?}, latency={:.1}ms, buf={}f)",
        dev_id, dst_rate, dst_channels, active_encoding, stream_latency_ms, buffer_frames
    );

    // Preallocate all DSP state outside the hot loop.
    let src_rate = shared.format.sample_rate;
    let src_ch = shared.format.channels as usize;
    let dst_ch = dst_channels as usize;
    let resample_ch = src_ch.min(dst_ch);
    let map_before_resample = dst_ch <= src_ch;

    let mapper = ChannelMapper::new(src_ch, dst_ch);
    let mut resampler = CubicResampler::new(src_rate, dst_rate, resample_ch);
    let mut corrector = DriftCorrector::new(shared.drift_enabled());

    let init_master = if shared.master_muted() {
        0.0
    } else {
        volume_to_gain(shared.master_volume())
    };
    let init_dev = if out_shared.is_muted() {
        0.0
    } else {
        volume_to_gain(out_shared.volume())
    };
    let (init_l, init_r) = balance_gains(out_shared.balance());

    let mut gain_smoother = GainSmoother::new(init_master * init_dev, dst_rate, 10.0);
    let mut left_smoother = GainSmoother::new(init_l, dst_rate, 10.0);
    let mut right_smoother = GainSmoother::new(init_r, dst_rate, 10.0);

    // Preallocated scratch buffers
    let max_out_samples = buffer_frames.max(1024) * dst_ch;
    let mut resamp_buf: Vec<f32> = vec![0.0; buffer_frames.max(1024) * resample_ch];
    let mut out_f32: Vec<f32> = vec![0.0; max_out_samples];
    let mut encoded_buf: Vec<u8> = vec![0u8; buffer_frames.max(1024) * active_block_align];
    let mut pull_tmp_src = [0.0f32; 16];
    let mut pending_silence_src_frames: usize = 0;

    let mut prebuffering = true;
    let mut last_telemetry_push = Instant::now();

    while !shared.shutdown.load(Ordering::Acquire) && !out_shared.should_stop() {
        let wait_res = unsafe { WaitForSingleObject(event_guard.0, 50) };
        if shared.shutdown.load(Ordering::Acquire) || out_shared.should_stop() {
            break;
        }
        if wait_res == WAIT_TIMEOUT {
            out_shared.set_peak(0.0);
            corrector.reset_clock();
            continue;
        }

        let padding_dst = unsafe { client.GetCurrentPadding() }
            .map_err(|e| MultiOutError::from_hresult(dev_id, e.code().0, "GetCurrentPadding"))?
            as usize;
        let avail_dst = buffer_frames.saturating_sub(padding_dst);
        if avail_dst == 0 {
            continue;
        }

        // Refresh live lock-free control targets.
        corrector.set_enabled(shared.drift_enabled());
        let user_delay_ms = out_shared.delay_ms();
        let target_ms = shared.base_cushion_ms().saturating_add(user_delay_ms);
        let target_src_frames = ms_to_frames(target_ms, src_rate);

        let target_gain = if shared.master_muted() || out_shared.is_muted() {
            0.0
        } else {
            volume_to_gain(shared.master_volume()) * volume_to_gain(out_shared.volume())
        };
        gain_smoother.set_target(target_gain);
        let (tl, tr) = balance_gains(out_shared.balance());
        left_smoother.set_target(tl);
        right_smoother.set_target(tr);

        let ring_frames = consumer.available_frames();
        let padding_src_equiv =
            ((padding_dst as u64 * src_rate as u64) / dst_rate.max(1) as u64) as usize;
        let backlog_src_frames = padding_src_equiv
            + ring_frames
            + pending_silence_src_frames
            + resampler.carry_frames().max(0.0).round() as usize;

        // Prebuffer gate: wait until cushion fills (unless source is silent).
        if prebuffering {
            if ring_frames + pending_silence_src_frames
                >= ms_to_frames(shared.base_cushion_ms(), src_rate)
            {
                prebuffering = false;
                corrector.reset_clock();
            } else {
                emit_silent(&render_client, avail_dst, dev_id)?;
                if last_telemetry_push.elapsed().as_millis() >= 50 {
                    last_telemetry_push = Instant::now();
                    out_shared.set_fill_ms(frames_to_ms(backlog_src_frames, src_rate));
                    out_shared.set_peak(0.0);
                    out_shared.set_drift_ppm(0.0);
                }
                continue;
            }
        }

        // If source went completely idle and ring drained, play silence without winding drift integral.
        if ring_frames == 0 && pending_silence_src_frames == 0 {
            if !shared.is_source_silent(150) {
                consumer.record_underrun(
                    ((avail_dst as u64 * src_rate as u64) / dst_rate.max(1) as u64).max(1),
                );
            }
            corrector.reset_clock();
            resampler.reset();
            gain_smoother.snap(0.0);
            emit_silent(&render_client, avail_dst, dev_id)?;
            if last_telemetry_push.elapsed().as_millis() >= 50 {
                last_telemetry_push = Instant::now();
                out_shared.set_fill_ms(0.0);
                out_shared.set_peak(0.0);
                out_shared.set_drift_ppm(0.0);
            }
            continue;
        }

        // Evaluate drift controller & discrete delay-splice state machine.
        let action = corrector.evaluate(
            backlog_src_frames,
            target_src_frames,
            src_rate,
            Instant::now(),
        );
        let rate_ppm = match action {
            SyncAction::AdjustRate { rate_ppm } => rate_ppm,
            SyncAction::DropFrames { frames, rate_ppm } => {
                // Consume pending silence first before dropping real audio frames.
                let from_sil = frames.min(pending_silence_src_frames);
                pending_silence_src_frames -= from_sil;
                let rem = frames - from_sil;
                if rem > 0 {
                    let _ = consumer.skip_frames(rem);
                    resampler.reset();
                    // Brief click-free fade-in after splice discontinuity.
                    gain_smoother.snap(0.0);
                    gain_smoother.set_target(target_gain);
                }
                rate_ppm
            }
            SyncAction::PrependSilence { frames, rate_ppm } => {
                // Cap pending silence to ring capacity ceiling so absurd values cannot stall.
                let max_sil = ms_to_frames(2_200, src_rate);
                pending_silence_src_frames = pending_silence_src_frames
                    .saturating_add(frames)
                    .min(max_sil);
                rate_ppm
            }
        };

        // Produce exactly `avail_dst` output frames with zero heap allocations.
        let needed_resamp_samples = avail_dst * resample_ch;
        let (produced, ran_dry) = resampler.process_with(
            avail_dst,
            rate_ppm,
            &mut resamp_buf[..needed_resamp_samples],
            |dst_frame| {
                if pending_silence_src_frames > 0 {
                    pending_silence_src_frames -= 1;
                    dst_frame.fill(0.0);
                    return true;
                }
                let got = consumer.pop_frames(&mut pull_tmp_src[..src_ch], 1);
                if got == 0 {
                    return false;
                }
                if map_before_resample {
                    mapper.map_frames(&pull_tmp_src[..src_ch], dst_frame);
                } else {
                    dst_frame.copy_from_slice(&pull_tmp_src[..src_ch]);
                }
                true
            },
        );

        if ran_dry && !shared.is_source_silent(150) {
            consumer.record_underrun(1);
        }

        let work_samples = produced * dst_ch;
        if map_before_resample {
            out_f32[..work_samples].copy_from_slice(&resamp_buf[..work_samples]);
        } else {
            mapper.map_frames(
                &resamp_buf[..produced * resample_ch],
                &mut out_f32[..work_samples],
            );
        }

        let peak = process_gain_and_balance(
            &mut out_f32[..work_samples],
            dst_ch,
            &mut gain_smoother,
            &mut left_smoother,
            &mut right_smoother,
        );

        // Write rendered samples into WASAPI shared buffer.
        let dst_ptr = unsafe { render_client.GetBuffer(produced as u32) }
            .map_err(|e| MultiOutError::from_hresult(dev_id, e.code().0, "GetBuffer"))?;

        let byte_len = produced * active_block_align;
        if active_encoding == SampleEncoding::F32 {
            let src_bytes =
                unsafe { std::slice::from_raw_parts(out_f32.as_ptr() as *const u8, byte_len) };
            unsafe {
                core::ptr::copy_nonoverlapping(src_bytes.as_ptr(), dst_ptr, byte_len);
            }
        } else {
            encode_from_f32(
                &out_f32[..work_samples],
                active_encoding,
                &mut encoded_buf[..byte_len],
            );
            unsafe {
                core::ptr::copy_nonoverlapping(encoded_buf.as_ptr(), dst_ptr, byte_len);
            }
        }

        unsafe { render_client.ReleaseBuffer(produced as u32, 0) }
            .map_err(|e| MultiOutError::from_hresult(dev_id, e.code().0, "ReleaseBuffer"))?;

        if last_telemetry_push.elapsed().as_millis() >= 45 {
            last_telemetry_push = Instant::now();
            out_shared.set_peak(peak);
            out_shared.set_fill_ms(frames_to_ms(backlog_src_frames, src_rate));
            out_shared.set_drift_ppm(rate_ppm as f32);
        }
    }

    unsafe {
        let _ = client.Stop();
    }
    Ok(())
}

#[cfg(windows)]
fn emit_silent(
    render_client: &windows::Win32::Media::Audio::IAudioRenderClient,
    frames: usize,
    dev_id: &str,
) -> AppResult<()> {
    use windows::Win32::Media::Audio::AUDCLNT_BUFFERFLAGS_SILENT;
    let _ptr = unsafe { render_client.GetBuffer(frames as u32) }
        .map_err(|e| MultiOutError::from_hresult(dev_id, e.code().0, "GetBuffer(silent)"))?;
    unsafe { render_client.ReleaseBuffer(frames as u32, AUDCLNT_BUFFERFLAGS_SILENT.0 as u32) }
        .map_err(|e| MultiOutError::from_hresult(dev_id, e.code().0, "ReleaseBuffer(silent)"))?;
    Ok(())
}
