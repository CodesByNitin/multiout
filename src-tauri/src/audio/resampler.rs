//! Real-time sample format conversion, channel layout mapping, anti-aliasing
//! low-pass filter, and 4-point Catmull-Rom cubic fractional resampler.
//!
//! Designed specifically for variable-frame WASAPI render cycles: zero heap
//! allocations inside the processing loop and continuous phase across cycles.

/// Sample format encoding encountered on Windows WASAPI endpoints.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SampleEncoding {
    U8,
    I16,
    I24Packed,
    I24InI32,
    I32,
    F32,
    F64,
}

/// Convert raw WASAPI capture bytes into interleaved canonical `f32` samples.
/// Writes `frames * channels` samples into `dst` (truncating safely to `dst.len()`).
pub fn decode_to_f32(src_bytes: &[u8], encoding: SampleEncoding, dst: &mut [f32]) -> usize {
    let mut written = 0usize;
    match encoding {
        SampleEncoding::F32 => {
            for (chunk, out) in src_bytes.chunks_exact(4).zip(dst.iter_mut()) {
                let s = f32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]);
                *out = if s.is_finite() { s } else { 0.0 };
                written += 1;
            }
        }
        SampleEncoding::F64 => {
            for (chunk, out) in src_bytes.chunks_exact(8).zip(dst.iter_mut()) {
                let s = f64::from_le_bytes([
                    chunk[0], chunk[1], chunk[2], chunk[3], chunk[4], chunk[5], chunk[6], chunk[7],
                ]);
                *out = if s.is_finite() { s as f32 } else { 0.0 };
                written += 1;
            }
        }
        SampleEncoding::I16 => {
            const SCALE: f32 = 1.0 / 32768.0;
            for (chunk, out) in src_bytes.chunks_exact(2).zip(dst.iter_mut()) {
                *out = i16::from_le_bytes([chunk[0], chunk[1]]) as f32 * SCALE;
                written += 1;
            }
        }
        SampleEncoding::I24Packed => {
            const SCALE: f32 = 1.0 / 8_388_608.0;
            for (chunk, out) in src_bytes.chunks_exact(3).zip(dst.iter_mut()) {
                let raw = ((chunk[2] as i32) << 24)
                    | ((chunk[1] as i32) << 16)
                    | ((chunk[0] as i32) << 8);
                *out = (raw >> 8) as f32 * SCALE;
                written += 1;
            }
        }
        SampleEncoding::I24InI32 => {
            const SCALE: f32 = 1.0 / 8_388_608.0;
            for (chunk, out) in src_bytes.chunks_exact(4).zip(dst.iter_mut()) {
                let raw = i32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]) >> 8;
                *out = raw as f32 * SCALE;
                written += 1;
            }
        }
        SampleEncoding::I32 => {
            const SCALE: f32 = 1.0 / 2_147_483_648.0;
            for (chunk, out) in src_bytes.chunks_exact(4).zip(dst.iter_mut()) {
                *out = i32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]) as f32 * SCALE;
                written += 1;
            }
        }
        SampleEncoding::U8 => {
            for (&b, out) in src_bytes.iter().zip(dst.iter_mut()) {
                *out = (b as f32 - 128.0) / 128.0;
                written += 1;
            }
        }
    }
    written
}

/// Encode canonical interleaved `f32` samples into raw WASAPI endpoint bytes.
pub fn encode_from_f32(src: &[f32], encoding: SampleEncoding, dst_bytes: &mut [u8]) -> usize {
    let mut frames_written = 0usize;
    match encoding {
        SampleEncoding::F32 => {
            for (&s, chunk) in src.iter().zip(dst_bytes.chunks_exact_mut(4)) {
                let clean = if s.is_finite() { s } else { 0.0 };
                chunk.copy_from_slice(&clean.to_le_bytes());
                frames_written += 1;
            }
        }
        SampleEncoding::F64 => {
            for (&s, chunk) in src.iter().zip(dst_bytes.chunks_exact_mut(8)) {
                let clean = if s.is_finite() { s as f64 } else { 0.0 };
                chunk.copy_from_slice(&clean.to_le_bytes());
                frames_written += 1;
            }
        }
        SampleEncoding::I16 => {
            for (&s, chunk) in src.iter().zip(dst_bytes.chunks_exact_mut(2)) {
                let v = (s.clamp(-1.0, 1.0) * 32767.0).round() as i16;
                chunk.copy_from_slice(&v.to_le_bytes());
                frames_written += 1;
            }
        }
        SampleEncoding::I24Packed => {
            for (&s, chunk) in src.iter().zip(dst_bytes.chunks_exact_mut(3)) {
                let v = (s.clamp(-1.0, 1.0) * 8_388_607.0).round() as i32;
                let bytes = v.to_le_bytes();
                chunk.copy_from_slice(&bytes[..3]);
                frames_written += 1;
            }
        }
        SampleEncoding::I24InI32 => {
            for (&s, chunk) in src.iter().zip(dst_bytes.chunks_exact_mut(4)) {
                let v = ((s.clamp(-1.0, 1.0) * 8_388_607.0).round() as i32) << 8;
                chunk.copy_from_slice(&v.to_le_bytes());
                frames_written += 1;
            }
        }
        SampleEncoding::I32 => {
            for (&s, chunk) in src.iter().zip(dst_bytes.chunks_exact_mut(4)) {
                let v = (s.clamp(-1.0, 1.0) * 2_147_483_647.0).round() as i32;
                chunk.copy_from_slice(&v.to_le_bytes());
                frames_written += 1;
            }
        }
        SampleEncoding::U8 => {
            for (&s, byte) in src.iter().zip(dst_bytes.iter_mut()) {
                *byte = ((s.clamp(-1.0, 1.0) * 127.0) + 128.0).round() as u8;
                frames_written += 1;
            }
        }
    }
    frames_written
}

/// Convert interleaved audio frames between channel layouts (mono/stereo/multichannel)
/// using a precomputed gain matrix with zero runtime allocation.
pub struct ChannelMapper {
    src_channels: usize,
    dst_channels: usize,
    /// Flat row-major matrix `[dst_ch * src_channels + src_ch]`.
    matrix: Vec<f32>,
}

impl ChannelMapper {
    pub fn new(src_channels: usize, dst_channels: usize) -> Self {
        let sc = src_channels.max(1);
        let dc = dst_channels.max(1);
        let mut matrix = vec![0.0f32; sc * dc];

        if sc == dc {
            for i in 0..sc {
                matrix[i * sc + i] = 1.0;
            }
        } else if sc == 2 && dc == 1 {
            // Stereo -> Mono
            matrix[0] = 0.5;
            matrix[1] = 0.5;
        } else if sc == 1 && dc >= 2 {
            // Mono -> Stereo / multichannel front L+R (and center if 5.1/7.1)
            matrix[0] = 1.0;
            matrix[1] = 1.0;
            for cell in matrix.iter_mut().take(dc).skip(2) {
                *cell = std::f32::consts::FRAC_1_SQRT_2;
            }
        } else if dc == 2 && sc >= 3 {
            // Standard ITU-style fold-down to stereo: FL(0), FR(1), FC(2), LFE(3), RL(4), RR(5), SL(6), SR(7)
            matrix[0] = 1.0; // FL -> L
            matrix[sc + 1] = 1.0; // FR -> R
            // Center at -3 dB to both L and R
            matrix[2] = std::f32::consts::FRAC_1_SQRT_2;
            matrix[sc + 2] = std::f32::consts::FRAC_1_SQRT_2;
            // Skip LFE (3) to avoid low-end mud/clipping unless 3ch layout
            for s in 4..sc {
                if s % 2 == 0 {
                    matrix[s] = std::f32::consts::FRAC_1_SQRT_2;
                } else {
                    matrix[sc + s] = std::f32::consts::FRAC_1_SQRT_2;
                }
            }
            // Normalize rows so worst-case full-scale signals do not exceed unity
            for d in 0..dc {
                let sum: f32 = matrix[d * sc..(d + 1) * sc].iter().sum();
                if sum > 1.0 {
                    for w in &mut matrix[d * sc..(d + 1) * sc] {
                        *w /= sum;
                    }
                }
            }
        } else if sc > dc {
            // Generic fold-down: distribute source channels evenly across destination
            let mut counts = vec![0usize; dc];
            for s in 0..sc {
                let d = s % dc;
                matrix[d * sc + s] = 1.0;
                counts[d] += 1;
            }
            for (d, count) in counts.into_iter().enumerate() {
                if count > 1 {
                    let norm = 1.0 / count as f32;
                    for w in &mut matrix[d * sc..(d + 1) * sc] {
                        *w *= norm;
                    }
                }
            }
        } else {
            // Generic fan-out (e.g. stereo -> 4ch/6ch/8ch): repeat pairs across outputs
            for d in 0..dc {
                matrix[d * sc + (d % sc)] = 1.0;
            }
        }

        Self {
            src_channels: sc,
            dst_channels: dc,
            matrix,
        }
    }

    pub fn is_identity(&self) -> bool {
        self.src_channels == self.dst_channels
    }

    pub fn map_frames(&self, src: &[f32], dst: &mut [f32]) -> usize {
        let frames = (src.len() / self.src_channels).min(dst.len() / self.dst_channels);
        if self.is_identity() {
            let n = frames * self.src_channels;
            dst[..n].copy_from_slice(&src[..n]);
            return frames;
        }
        for f in 0..frames {
            let s_base = f * self.src_channels;
            let d_base = f * self.dst_channels;
            for d in 0..self.dst_channels {
                let row = &self.matrix[d * self.src_channels..(d + 1) * self.src_channels];
                let mut acc = 0.0f32;
                for s in 0..self.src_channels {
                    acc += src[s_base + s] * row[s];
                }
                dst[d_base + d] = acc;
            }
        }
        frames
    }
}

/// Second-order Butterworth low-pass filter (Direct Form II transposed) for
/// anti-aliasing when downsampling between mismatched sample rates.
struct BiquadState {
    z1: f32,
    z2: f32,
}

#[derive(Clone, Copy)]
struct BiquadCoeffs {
    b0: f32,
    b1: f32,
    b2: f32,
    a1: f32,
    a2: f32,
}

impl BiquadCoeffs {
    fn lowpass(sample_rate: f64, cutoff_hz: f64) -> Self {
        let fc = cutoff_hz.clamp(20.0, sample_rate * 0.48);
        let omega = 2.0 * std::f64::consts::PI * fc / sample_rate;
        let sin_w = omega.sin();
        let cos_w = omega.cos();
        let q = std::f64::consts::FRAC_1_SQRT_2; // Butterworth Q
        let alpha = sin_w / (2.0 * q);
        let a0 = 1.0 + alpha;
        Self {
            b0: (((1.0 - cos_w) * 0.5) / a0) as f32,
            b1: ((1.0 - cos_w) / a0) as f32,
            b2: (((1.0 - cos_w) * 0.5) / a0) as f32,
            a1: ((-2.0 * cos_w) / a0) as f32,
            a2: ((1.0 - alpha) / a0) as f32,
        }
    }
}

/// Streaming 4-point Catmull-Rom cubic Hermite resampler with optional
/// Butterworth anti-aliasing filter for downsampling.
///
/// Consumes frames directly from a callback/ring chunk and supports continuous
/// fractional ratio changes (nominal `src_rate / dst_rate` × drift factor) with
/// zero heap allocation in `process`.
pub struct CubicResampler {
    channels: usize,
    base_ratio: f64,
    /// Last 4 input frames (`hist[0]` oldest .. `hist[3]` newest), interleaved.
    hist: Vec<f32>,
    /// Number of valid history frames currently loaded (0..=4).
    hist_len: usize,
    /// Fractional read cursor relative to `hist[1]` (`0.0 <= pos < 1.0`).
    pos: f64,
    /// Optional anti-aliasing low-pass filter when downsampling.
    aa_coeffs: Option<BiquadCoeffs>,
    aa_state: Vec<BiquadState>,
}

impl CubicResampler {
    pub fn new(src_rate: u32, dst_rate: u32, channels: usize) -> Self {
        let sr = src_rate.max(1) as f64;
        let dr = dst_rate.max(1) as f64;
        let ch = channels.max(1);
        let base_ratio = sr / dr;
        let aa_coeffs = if base_ratio > 1.04 {
            Some(BiquadCoeffs::lowpass(sr, dr * 0.45))
        } else {
            None
        };
        let aa_state = (0..ch).map(|_| BiquadState { z1: 0.0, z2: 0.0 }).collect();
        Self {
            channels: ch,
            base_ratio,
            hist: vec![0.0f32; 4 * ch],
            hist_len: 0,
            pos: 0.0,
            aa_coeffs,
            aa_state,
        }
    }

    pub fn base_ratio(&self) -> f64 {
        self.base_ratio
    }

    /// Approximate fractional delay currently held inside the resampler (in source frames).
    pub fn carry_frames(&self) -> f64 {
        self.hist_len.saturating_sub(1) as f64 - self.pos
    }

    pub fn reset(&mut self) {
        self.hist.fill(0.0);
        self.hist_len = 0;
        self.pos = 0.0;
        for st in &mut self.aa_state {
            st.z1 = 0.0;
            st.z2 = 0.0;
        }
    }

    #[inline]
    fn push_frame(&mut self, frame: &[f32]) {
        let ch = self.channels;
        let dst = if self.hist_len == 4 {
            self.hist.copy_within(ch..4 * ch, 0);
            &mut self.hist[3 * ch..4 * ch]
        } else {
            let slot = self.hist_len * ch;
            self.hist_len += 1;
            &mut self.hist[slot..slot + ch]
        };
        if let Some(c) = self.aa_coeffs {
            for i in 0..ch {
                let x = frame[i];
                let st = &mut self.aa_state[i];
                let y = c.b0 * x + st.z1;
                st.z1 = c.b1 * x - c.a1 * y + st.z2;
                st.z2 = c.b2 * x - c.a2 * y;
                dst[i] = y;
            }
        } else {
            dst.copy_from_slice(&frame[..ch]);
        }
    }

    /// Produce up to `out_frames` output frames into `out`, pulling input frames
    /// from `pull_frame` (returns `Some(&[f32])` with one frame or `None` when dry).
    ///
    /// Returns `(frames_produced, ran_dry)`.
    pub fn process_with<F>(
        &mut self,
        out_frames: usize,
        drift_ppm: f64,
        out: &mut [f32],
        mut pull_frame: F,
    ) -> (usize, bool)
    where
        F: FnMut(&mut [f32]) -> bool,
    {
        let ch = self.channels;
        let max_frames = out_frames.min(out.len() / ch);
        if max_frames == 0 {
            return (0, false);
        }

        // Clamp scratch stack buffer for common channel counts (<= 16 channels)
        let mut scratch = [0.0f32; 16];
        let step = (self.base_ratio * (1.0 + drift_ppm / 1_000_000.0)).max(0.05);

        // Prime initial 4-frame window cleanly
        while self.hist_len < 4 {
            if pull_frame(&mut scratch[..ch]) {
                self.push_frame(&scratch[..ch]);
            } else {
                // Dry before priming — emit silence
                out[..max_frames * ch].fill(0.0);
                return (max_frames, true);
            }
        }

        let mut produced = 0usize;
        let mut dry = false;

        while produced < max_frames {
            let t = self.pos as f32;
            let base = produced * ch;

            // Exact passthrough fast-path when ratio == 1.0 and cursor == 0
            if (step - 1.0).abs() < 1e-9 && self.pos.abs() < 1e-9 {
                out[base..base + ch].copy_from_slice(&self.hist[ch..2 * ch]);
            } else {
                for i in 0..ch {
                    let y0 = self.hist[i];
                    let y1 = self.hist[ch + i];
                    let y2 = self.hist[2 * ch + i];
                    let y3 = self.hist[3 * ch + i];
                    // Catmull-Rom cubic Hermite interpolation
                    let a0 = -0.5 * y0 + 1.5 * y1 - 1.5 * y2 + 0.5 * y3;
                    let a1 = y0 - 2.5 * y1 + 2.0 * y2 - 0.5 * y3;
                    let a2 = -0.5 * y0 + 0.5 * y2;
                    let a3 = y1;
                    out[base + i] = ((a0 * t + a1) * t + a2) * t + a3;
                }
            }
            produced += 1;

            self.pos += step;
            while self.pos >= 1.0 {
                if pull_frame(&mut scratch[..ch]) {
                    self.push_frame(&scratch[..ch]);
                    self.pos -= 1.0;
                } else {
                    dry = true;
                    // Keep `pos` pinned just below 1.0 so we don't lose fractional phase
                    self.pos = 0.999_999;
                    break;
                }
            }

            if dry {
                if produced < max_frames {
                    out[produced * ch..max_frames * ch].fill(0.0);
                }
                break;
            }
        }

        (max_frames, dry)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sample_format_roundtrips() {
        let input = [-1.0f32, -0.5, 0.0, 0.5, 0.999];
        for enc in [
            SampleEncoding::F32,
            SampleEncoding::F64,
            SampleEncoding::I16,
            SampleEncoding::I24Packed,
            SampleEncoding::I24InI32,
            SampleEncoding::I32,
            SampleEncoding::U8,
        ] {
            let b_per_s = match enc {
                SampleEncoding::U8 => 1,
                SampleEncoding::I16 => 2,
                SampleEncoding::I24Packed => 3,
                SampleEncoding::I24InI32 | SampleEncoding::I32 | SampleEncoding::F32 => 4,
                SampleEncoding::F64 => 8,
            };
            let mut bytes = vec![0u8; input.len() * b_per_s];
            let mut decoded = vec![0.0f32; input.len()];
            assert_eq!(encode_from_f32(&input, enc, &mut bytes), input.len());
            assert_eq!(decode_to_f32(&bytes, enc, &mut decoded), input.len());
            let tol = if enc == SampleEncoding::U8 {
                0.02
            } else {
                0.001
            };
            for (a, b) in input.iter().zip(decoded.iter()) {
                assert!((a - b).abs() < tol, "enc={enc:?}: {a} vs {b}");
            }
        }
    }

    #[test]
    fn channel_mapping_covers_mono_stereo_and_surround() {
        let s2m = ChannelMapper::new(2, 1);
        let mut mono = [0.0f32; 2];
        s2m.map_frames(&[1.0, 0.0, -0.5, 0.5], &mut mono);
        assert!((mono[0] - 0.5).abs() < 1e-6);
        assert!(mono[1].abs() < 1e-6);

        let m2s = ChannelMapper::new(1, 2);
        let mut st = [0.0f32; 4];
        m2s.map_frames(&[0.3, -0.7], &mut st);
        assert_eq!(st, [0.3, 0.3, -0.7, -0.7]);

        let sur2st = ChannelMapper::new(6, 2);
        let mut st2 = [0.0f32; 2];
        // Only center channel active
        sur2st.map_frames(&[0.0, 0.0, 1.0, 0.0, 0.0, 0.0], &mut st2);
        assert!(st2[0] > 0.2 && (st2[0] - st2[1]).abs() < 1e-5);
    }

    #[test]
    fn resampler_preserves_sine_frequency_44100_to_48000() {
        let src_rate = 44_100u32;
        let dst_rate = 48_000u32;
        let freq = 440.0f64;
        let mut src_idx = 0usize;
        let mut resampler = CubicResampler::new(src_rate, dst_rate, 1);

        let total_out = 4800usize;
        let mut out = vec![0.0f32; total_out];
        let (got, dry) = resampler.process_with(total_out, 0.0, &mut out, |frame| {
            frame[0] =
                (2.0 * std::f64::consts::PI * freq * src_idx as f64 / src_rate as f64).sin() as f32;
            src_idx += 1;
            true
        });
        assert_eq!(got, total_out);
        assert!(!dry);

        // Count rising zero-crossings after initial transient (first 200 samples)
        let mut crossings = 0usize;
        for w in out[200..].windows(2) {
            if w[0] <= 0.0 && w[1] > 0.0 {
                crossings += 1;
            }
        }
        let duration_s = (total_out - 200) as f64 / dst_rate as f64;
        let expected = freq * duration_s;
        assert!(
            (crossings as f64 - expected).abs() <= 1.5,
            "expected ~{expected:.1} crossings, got {crossings}"
        );
    }

    #[test]
    fn resampler_downsampling_96k_to_48k_remains_stable() {
        let mut src_idx = 0usize;
        let mut resampler = CubicResampler::new(96_000, 48_000, 2);
        let mut out = vec![0.0f32; 960 * 2];
        let (got, dry) = resampler.process_with(960, 0.0, &mut out, |frame| {
            let s = (2.0 * std::f64::consts::PI * 1000.0 * src_idx as f64 / 96_000.0).sin() as f32;
            frame[0] = s;
            frame[1] = -s;
            src_idx += 1;
            true
        });
        assert_eq!(got, 960);
        assert!(!dry);
        for &s in &out {
            assert!(s.is_finite() && s.abs() < 1.2);
        }
    }
}
