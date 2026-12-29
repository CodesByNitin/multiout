//! Adaptive clock-drift correction and live delay-compensation state machine.
//!
//! Pure arithmetic with zero Windows or allocation dependencies so 30-minute
//! clock-drift soak tests run deterministically in `cargo test`.

#[cfg(test)]
use std::time::Duration;
use std::time::Instant;

/// Maximum fractional rate adjustment in parts per million (`0.1%` ≈ 1.7 cents).
pub const MAX_RATE_PPM: f64 = 1_000.0;
/// Proportional gain: ppm correction per millisecond of backlog error.
const KP_PPM_PER_MS: f64 = 90.0;
/// Integral gain: ppm correction per millisecond-second of sustained error.
const KI_PPM_PER_MS_S: f64 = 35.0;
/// Normal backlog band handled smoothly by PI rate steering (milliseconds).
pub const SMOOTH_BAND_MS: f64 = 3.0;
/// Severe backlog error triggering immediate discrete recovery (milliseconds).
const SEVERE_BAND_MS: f64 = 15.0;
/// Live delay change threshold separating smooth drift convergence from mute-splice.
pub const SMOOTH_DELAY_STEP_MS: i64 = 10;
/// Clamp on `dt` per update to prevent integral windup after preemption or sleep.
const MAX_DT_SECS: f64 = 0.25;

/// Action decided by [`DriftCorrector::evaluate`] at the start of a render cycle.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum SyncAction {
    /// Stay in continuous mode and consume input at `rate_ppm` adjustment.
    AdjustRate { rate_ppm: f64 },
    /// Discard `frames` excess source frames behind a brief mute ramp.
    DropFrames { frames: usize, rate_ppm: f64 },
    /// Insert `frames` silent frames ahead of audio so an increased delay takes effect now.
    PrependSilence { frames: usize, rate_ppm: f64 },
}

enum TimeSource {
    Real(Option<Instant>),
    #[cfg(test)]
    Fixed(Duration),
}

/// Per-output PI drift controller and discrete-settle coordinator.
pub struct DriftCorrector {
    rate_ppm: f64,
    integral_ppm: f64,
    enabled: bool,
    time_source: TimeSource,
    last_target_frames: Option<usize>,
    out_of_band_streak: u8,
}

impl DriftCorrector {
    pub fn new(enabled: bool) -> Self {
        Self {
            rate_ppm: 0.0,
            integral_ppm: 0.0,
            enabled,
            time_source: TimeSource::Real(None),
            last_target_frames: None,
            out_of_band_streak: 0,
        }
    }

    #[cfg(test)]
    pub fn with_fixed_period(period: Duration, enabled: bool) -> Self {
        Self {
            time_source: TimeSource::Fixed(period),
            ..Self::new(enabled)
        }
    }

    pub fn set_enabled(&mut self, enabled: bool) {
        self.enabled = enabled;
        if !enabled {
            self.rate_ppm = 0.0;
        }
    }

    pub fn current_rate_ppm(&self) -> f64 {
        if self.enabled { self.rate_ppm } else { 0.0 }
    }

    /// Forget elapsed wall time after an idle/silence pause so the integral never winds up.
    pub fn reset_clock(&mut self) {
        match &mut self.time_source {
            TimeSource::Real(last) => *last = None,
            #[cfg(test)]
            TimeSource::Fixed(_) => {}
        }
        self.out_of_band_streak = 0;
    }

    /// Evaluate the current pipeline backlog and return the synchronization action.
    ///
    /// - `backlog_frames`: WASAPI padding (in source frames) + ring frames + resampler carry
    /// - `target_frames`: desired cushion + user compensation delay (in source frames)
    /// - `src_rate`: source capture sample rate in Hz
    pub fn evaluate(
        &mut self,
        backlog_frames: usize,
        target_frames: usize,
        src_rate: u32,
        now: Instant,
    ) -> SyncAction {
        let sr = src_rate.max(1) as f64;
        let error_frames = backlog_frames as i64 - target_frames as i64;
        let error_ms = error_frames as f64 * 1_000.0 / sr;
        let smooth_band_frames = (sr * SMOOTH_BAND_MS / 1_000.0).round() as i64;
        let severe_band_frames = (sr * SEVERE_BAND_MS / 1_000.0).round() as i64;
        let smooth_delay_frames = (sr * SMOOTH_DELAY_STEP_MS as f64 / 1_000.0).round() as usize;

        // Detect whether the user changed the delay slider since the last cycle.
        let target_jump = match self.last_target_frames {
            Some(prev) => prev.abs_diff(target_frames) > smooth_delay_frames,
            None => false,
        };
        self.last_target_frames = Some(target_frames);

        if target_jump {
            self.out_of_band_streak = 0;
            // Preserve integral_ppm: the physical crystal offset did not change!
            return self.discrete_action(error_frames, self.current_rate_ppm());
        }

        if error_frames.abs() > severe_band_frames {
            self.out_of_band_streak = 0;
            return self.discrete_action(error_frames, self.current_rate_ppm());
        }

        if error_frames.abs() > smooth_band_frames {
            self.out_of_band_streak = self.out_of_band_streak.saturating_add(1);
            if self.out_of_band_streak >= 2 {
                self.out_of_band_streak = 0;
                return self.discrete_action(error_frames, self.current_rate_ppm());
            }
            // Wait one more cycle to filter single-packet phase jitter.
            return SyncAction::AdjustRate {
                rate_ppm: self.current_rate_ppm(),
            };
        }

        self.out_of_band_streak = 0;
        if self.enabled {
            self.update_pi(error_ms, now);
        } else {
            self.rate_ppm = 0.0;
        }
        SyncAction::AdjustRate {
            rate_ppm: self.current_rate_ppm(),
        }
    }

    fn discrete_action(&self, error_frames: i64, rate_ppm: f64) -> SyncAction {
        if error_frames > 0 {
            SyncAction::DropFrames {
                frames: error_frames as usize,
                rate_ppm,
            }
        } else if error_frames < 0 {
            SyncAction::PrependSilence {
                frames: (-error_frames) as usize,
                rate_ppm,
            }
        } else {
            SyncAction::AdjustRate { rate_ppm }
        }
    }

    fn update_pi(&mut self, error_ms: f64, now: Instant) {
        let dt = match self.time_source {
            TimeSource::Real(ref mut last) => match *last {
                None => {
                    *last = Some(now);
                    return;
                }
                Some(prev) => {
                    let elapsed = now.saturating_duration_since(prev).as_secs_f64();
                    *last = Some(now);
                    elapsed.clamp(0.0, MAX_DT_SECS)
                }
            },
            #[cfg(test)]
            TimeSource::Fixed(period) => period.as_secs_f64().clamp(0.0, MAX_DT_SECS),
        };

        self.integral_ppm = (self.integral_ppm + KI_PPM_PER_MS_S * error_ms * dt)
            .clamp(-MAX_RATE_PPM, MAX_RATE_PPM);
        self.rate_ppm =
            (KP_PPM_PER_MS * error_ms + self.integral_ppm).clamp(-MAX_RATE_PPM, MAX_RATE_PPM);
    }
}

/// Converts a target delay in milliseconds to whole source frames.
#[inline]
pub fn ms_to_frames(ms: u32, sample_rate: u32) -> usize {
    ((ms as u64 * sample_rate as u64) / 1000) as usize
}

/// Converts whole frames to milliseconds (floating point for live diagnostics).
#[inline]
pub fn frames_to_ms(frames: usize, sample_rate: u32) -> f32 {
    if sample_rate == 0 {
        return 0.0;
    }
    frames as f32 * 1000.0 / sample_rate as f32
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run_soak(crystal_drift_ppm: f64, minutes: u32) {
        let src_rate = 48_000u32;
        let period = Duration::from_millis(10);
        let period_frames = 480.0f64;
        let target_frames = ms_to_frames(40, src_rate);
        let mut backlog = target_frames as f64;
        let mut corrector = DriftCorrector::with_fixed_period(period, true);
        let cycles = minutes * 60 * 100;
        let mut discrete_events = 0u64;
        let now = Instant::now();

        for cycle in 0..cycles {
            // Evaluate the steady-state backlog (`padding + ring`) entering this period.
            let action = corrector.evaluate(backlog.round() as usize, target_frames, src_rate, now);
            let rate_ppm = match action {
                SyncAction::AdjustRate { rate_ppm } => rate_ppm,
                SyncAction::DropFrames { frames, rate_ppm } => {
                    discrete_events += 1;
                    backlog -= frames as f64;
                    rate_ppm
                }
                SyncAction::PrependSilence { frames, rate_ppm } => {
                    discrete_events += 1;
                    backlog += frames as f64;
                    rate_ppm
                }
            };

            // Over this 10 ms period, capture produces at `(1 + crystal_drift)` while
            // the render resampler consumes at `(1 + rate_ppm)`.
            let produced = period_frames * (1.0 + crystal_drift_ppm / 1_000_000.0);
            let consumed = period_frames * (1.0 + rate_ppm / 1_000_000.0);
            backlog += produced - consumed;

            // After initial 15-second settle, steady-state error stays tightly locked.
            if cycle > 1500 {
                let err_ms = (backlog - target_frames as f64).abs() * 1000.0 / src_rate as f64;
                assert!(
                    err_ms < 1.0,
                    "drift {crystal_drift_ppm} ppm diverged at cycle {cycle}: err={err_ms:.3}ms"
                );
            }
        }
        assert_eq!(
            discrete_events, 0,
            "expected zero discrete jumps for {crystal_drift_ppm} ppm drift, got {discrete_events}"
        );
        assert!(
            (corrector.current_rate_ppm() - crystal_drift_ppm).abs() < 5.0,
            "integral failed to learn {crystal_drift_ppm} ppm: got {:.2}",
            corrector.current_rate_ppm()
        );
    }

    #[test]
    fn thirty_minute_soak_tracks_positive_and_negative_drift() {
        run_soak(50.0, 30);
        run_soak(-200.0, 30);
        run_soak(500.0, 30);
    }

    #[test]
    fn ignores_single_cycle_jitter_spike() {
        let mut c = DriftCorrector::with_fixed_period(Duration::from_millis(10), true);
        let target = ms_to_frames(40, 48_000);
        let now = Instant::now();
        // Establish target
        let _ = c.evaluate(target, target, 48_000, now);
        // Single 5 ms packetization spike should NOT splice
        let spiked = target + ms_to_frames(5, 48_000);
        assert!(matches!(
            c.evaluate(spiked, target, 48_000, now),
            SyncAction::AdjustRate { .. }
        ));
        // Second consecutive out-of-band cycle confirms splice
        assert!(matches!(
            c.evaluate(spiked, target, 48_000, now),
            SyncAction::DropFrames { .. }
        ));
    }

    #[test]
    fn large_delay_change_triggers_immediate_splice_and_preserves_integral() {
        let mut c = DriftCorrector::with_fixed_period(Duration::from_millis(10), true);
        let now = Instant::now();
        let target_a = ms_to_frames(40, 48_000);
        let _ = c.evaluate(target_a, target_a, 48_000, now);
        // Learn a small positive crystal offset
        for _ in 0..200 {
            let _ = c.evaluate(target_a + 48, target_a, 48_000, now);
        }
        let learned = c.current_rate_ppm();
        assert!(learned > 50.0);

        // Increase delay by 100 ms -> immediate PrependSilence
        let target_b = ms_to_frames(140, 48_000);
        assert!(matches!(
            c.evaluate(target_a, target_b, 48_000, now),
            SyncAction::PrependSilence { .. }
        ));
        // Integral was kept
        assert!((c.current_rate_ppm() - learned).abs() < 1e-6);

        // Decrease delay by 100 ms -> immediate DropFrames
        assert!(matches!(
            c.evaluate(target_b, target_a, 48_000, now),
            SyncAction::DropFrames { .. }
        ));
    }
}
