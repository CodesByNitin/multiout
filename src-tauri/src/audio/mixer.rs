//! Real-time volume curves, stereo balance, smooth gain ramping, soft limiting,
//! and peak metering. Every function is allocation-free and branch-minimal.

/// Map a normalized UI volume slider `[0.0, 1.0]` to a perceptual linear gain.
///
/// Uses a smooth quadratic curve (`v^2`) which gives natural control across
/// quiet and loud levels while mapping `0.0 -> 0.0` (exact silence) and
/// `1.0 -> 1.0` (unity gain).
#[inline]
pub fn volume_to_gain(volume: f32) -> f32 {
    if !volume.is_finite() {
        return 0.0;
    }
    let v = volume.clamp(0.0, 1.0);
    v * v
}

/// Convert a balance slider `[-1.0, 1.0]` into non-boosting `(left, right)` gains.
///
/// Never boosts above `1.0`, avoiding accidental clipping when panning hard.
#[inline]
pub fn balance_gains(balance: f32) -> (f32, f32) {
    if !balance.is_finite() {
        return (1.0, 1.0);
    }
    let b = balance.clamp(-1.0, 1.0);
    if b <= 0.0 {
        (1.0, 1.0 + b)
    } else {
        (1.0 - b, 1.0)
    }
}

/// Convert a Windows endpoint decibel level into make-up gain to undo attenuation
/// in endpoint-loopback fallback mode. Clamped to `1.0..=8.0` (+18 dB max).
#[inline]
pub fn makeup_gain_from_db(db: f32, is_muted: bool) -> f32 {
    if is_muted || !db.is_finite() {
        return 1.0;
    }
    let linear = 10.0_f64.powf(db as f64 / 20.0);
    if linear <= 0.0001 {
        return 1.0;
    }
    (1.0 / linear).clamp(1.0, 8.0) as f32
}

/// Soft knee limiter preventing harsh digital clipping when make-up gain lifts peaks.
/// Passes samples strictly untouched below `KNEE` (`0.85`).
#[inline]
pub fn soft_limit(sample: f32) -> f32 {
    const KNEE: f32 = 0.85;
    const HEADROOM: f32 = 1.0 - KNEE;
    let abs = sample.abs();
    if abs <= KNEE {
        return sample;
    }
    let over = abs - KNEE;
    let shaped = KNEE + HEADROOM * (over / (over + HEADROOM));
    shaped.copysign(sample)
}

/// Compute the peak absolute amplitude of an interleaved `f32` buffer in `[0.0, 1.0+]`.
#[inline]
pub fn compute_peak(samples: &[f32]) -> f32 {
    let mut peak = 0.0f32;
    for &s in samples {
        let a = s.abs();
        if a > peak {
            peak = a;
        }
    }
    peak
}

/// Per-sample linear gain smoother eliminating clicks/zipper noise during
/// volume drags, mute toggles, and discrete delay splice fades.
#[derive(Debug, Clone)]
pub struct GainSmoother {
    current: f32,
    target: f32,
    step_per_frame: f32,
    ramp_frames: usize,
}

impl GainSmoother {
    /// Create a smoother whose transition spans `ramp_ms` milliseconds at `sample_rate`.
    pub fn new(initial: f32, sample_rate: u32, ramp_ms: f32) -> Self {
        let ramp_frames = ((sample_rate as f32 * ramp_ms / 1000.0).round() as usize).max(1);
        let init = initial.max(0.0);
        Self {
            current: init,
            target: init,
            step_per_frame: 0.0,
            ramp_frames,
        }
    }

    /// Update the target gain without causing a step discontinuity.
    #[inline]
    pub fn set_target(&mut self, target: f32) {
        let clamped = if target.is_finite() {
            target.clamp(0.0, 2.0)
        } else {
            0.0
        };
        if (clamped - self.target).abs() <= 1e-6 {
            return;
        }
        self.target = clamped;
        self.step_per_frame = (self.target - self.current) / self.ramp_frames as f32;
    }

    /// Jump immediately to `value` (used only when stream is silent/restarted).
    #[inline]
    pub fn snap(&mut self, value: f32) {
        let v = value.max(0.0);
        self.current = v;
        self.target = v;
        self.step_per_frame = 0.0;
    }

    #[inline]
    pub fn current(&self) -> f32 {
        self.current
    }

    #[inline]
    pub fn target(&self) -> f32 {
        self.target
    }

    #[inline]
    pub fn is_settled(&self) -> bool {
        (self.target - self.current).abs() <= 1e-6
    }

    /// Advance one frame and return the smoothed gain coefficient.
    #[inline]
    pub fn next_frame(&mut self) -> f32 {
        if self.is_settled() {
            self.current = self.target;
            return self.current;
        }
        let next = self.current + self.step_per_frame;
        if (self.step_per_frame > 0.0 && next >= self.target)
            || (self.step_per_frame < 0.0 && next <= self.target)
        {
            self.current = self.target;
            self.step_per_frame = 0.0;
        } else {
            self.current = next;
        }
        self.current
    }
}

/// Apply smoothed master/device/mute gain plus stereo balance to interleaved frames.
/// Returns the post-gain peak amplitude for metering.
pub fn process_gain_and_balance(
    samples: &mut [f32],
    channels: usize,
    gain_smoother: &mut GainSmoother,
    left_smoother: &mut GainSmoother,
    right_smoother: &mut GainSmoother,
) -> f32 {
    if channels == 0 || samples.is_empty() {
        return 0.0;
    }
    let frames = samples.len() / channels;
    let mut peak = 0.0f32;
    for frame in 0..frames {
        let g = gain_smoother.next_frame();
        let lg = left_smoother.next_frame();
        let rg = right_smoother.next_frame();
        let base = frame * channels;
        if channels == 1 {
            let s = samples[base] * g;
            samples[base] = s;
            let a = s.abs();
            if a > peak {
                peak = a;
            }
        } else {
            for ch in 0..channels {
                let pan = match ch {
                    0 => lg,
                    1 => rg,
                    c if c % 2 == 0 => lg,
                    _ => rg,
                };
                let s = samples[base + ch] * g * pan;
                samples[base + ch] = s;
                let a = s.abs();
                if a > peak {
                    peak = a;
                }
            }
        }
    }
    peak
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn volume_curve_endpoints_and_monotonicity() {
        assert_eq!(volume_to_gain(0.0), 0.0);
        assert_eq!(volume_to_gain(1.0), 1.0);
        assert_eq!(volume_to_gain(-0.5), 0.0);
        assert_eq!(volume_to_gain(1.5), 1.0);
        assert_eq!(volume_to_gain(f32::NAN), 0.0);
        assert!(volume_to_gain(0.25) < volume_to_gain(0.5));
        assert!(volume_to_gain(0.5) < volume_to_gain(0.75));
        assert!((volume_to_gain(0.5) - 0.25).abs() < 1e-6);
    }

    #[test]
    fn balance_never_boosts_above_unity() {
        assert_eq!(balance_gains(0.0), (1.0, 1.0));
        assert_eq!(balance_gains(-1.0), (1.0, 0.0));
        assert_eq!(balance_gains(1.0), (0.0, 1.0));
        assert_eq!(balance_gains(-0.5), (1.0, 0.5));
        assert_eq!(balance_gains(0.25), (0.75, 1.0));
    }

    #[test]
    fn gain_smoother_ramps_without_jumps() {
        let mut s = GainSmoother::new(1.0, 48_000, 10.0); // 480 frames
        s.set_target(0.0);
        let mut prev = 1.0;
        for _ in 0..480 {
            let v = s.next_frame();
            assert!(v <= prev + 1e-6);
            assert!((prev - v) < 0.01);
            prev = v;
        }
        assert!(s.is_settled());
        assert_eq!(s.current(), 0.0);
    }

    #[test]
    fn soft_limiter_preserves_linear_region_and_caps_peaks() {
        assert_eq!(soft_limit(0.5), 0.5);
        assert_eq!(soft_limit(-0.85), -0.85);
        let limited = soft_limit(5.0);
        assert!(limited > 0.85 && limited < 1.0);
        assert!((soft_limit(-5.0) + limited).abs() < 1e-6);
    }

    #[test]
    fn makeup_gain_tracks_decibels_and_clamps() {
        assert_eq!(makeup_gain_from_db(0.0, false), 1.0);
        assert_eq!(makeup_gain_from_db(-20.0, true), 1.0);
        assert!((makeup_gain_from_db(-6.0206, false) - 2.0).abs() < 0.02);
        // Very quiet (-40 dB = 0.01x -> 100x) clamps at +18 dB (8.0x).
        assert_eq!(makeup_gain_from_db(-40.0, false), 8.0);
        // Effectively silent (<= -80 dB) returns 1.0 to avoid boosting noise floor.
        assert_eq!(makeup_gain_from_db(-80.0, false), 1.0);
        assert_eq!(makeup_gain_from_db(-90.0, false), 1.0);
    }
}
