//! Lock-free, cache-line-padded, frame-atomic SPSC ring buffer.
//!
//! Topology invariant:
//! - Exactly ONE capture thread holds [`FrameProducer`].
//! - Exactly ONE render thread holds [`FrameConsumer`].
//! - Every operation works in whole interleaved frames (`channels` `f32` samples)
//!   so partial-frame tearing across channels is impossible by construction.
//! - Zero heap allocations after construction.

use std::cell::UnsafeCell;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};

#[repr(align(64))]
struct CachePadded<T>(T);

struct RingInner {
    buffer: Box<[UnsafeCell<f32>]>,
    /// Power-of-two capacity in frames.
    capacity_frames: usize,
    mask: usize,
    channels: usize,
    /// Monotonically advancing frame index written only by producer.
    write_frame: CachePadded<AtomicUsize>,
    /// Monotonically advancing frame index written only by consumer.
    read_frame: CachePadded<AtomicUsize>,
    /// Total frames dropped due to buffer overrun (producer could not fit whole chunk).
    overrun_frames: AtomicU64,
    /// Total frames requested when buffer was short (consumer observed shortfall).
    underrun_frames: AtomicU64,
}

// SAFETY: `RingInner` enforces strict single-producer/single-consumer ownership via
// `FrameProducer` and `FrameConsumer` (neither implements `Clone`). Atomic indices
// synchronize access to disjoint frame slots using Acquire/Release ordering.
unsafe impl Send for RingInner {}
unsafe impl Sync for RingInner {}

/// Producer endpoint (capture thread only).
pub struct FrameProducer {
    inner: Arc<RingInner>,
}

/// Consumer endpoint (render thread only).
pub struct FrameConsumer {
    inner: Arc<RingInner>,
}

/// Read-only observer safe to clone and share with telemetry/UI tasks.
#[derive(Clone)]
pub struct RingObserver {
    inner: Arc<RingInner>,
}

/// Allocate a new frame-atomic SPSC ring buffer holding at least `min_frames` frames.
pub fn frame_ring(
    min_frames: usize,
    channels: usize,
) -> (FrameProducer, FrameConsumer, RingObserver) {
    assert!(channels > 0, "channels must be > 0");
    let capacity_frames = min_frames.max(64).next_power_of_two();
    let total_samples = capacity_frames
        .checked_mul(channels)
        .expect("ring buffer size overflow");
    let storage: Vec<UnsafeCell<f32>> = (0..total_samples).map(|_| UnsafeCell::new(0.0)).collect();

    let inner = Arc::new(RingInner {
        buffer: storage.into_boxed_slice(),
        capacity_frames,
        mask: capacity_frames - 1,
        channels,
        write_frame: CachePadded(AtomicUsize::new(0)),
        read_frame: CachePadded(AtomicUsize::new(0)),
        overrun_frames: AtomicU64::new(0),
        underrun_frames: AtomicU64::new(0),
    });

    (
        FrameProducer {
            inner: Arc::clone(&inner),
        },
        FrameConsumer {
            inner: Arc::clone(&inner),
        },
        RingObserver { inner },
    )
}

impl FrameProducer {
    pub fn channels(&self) -> usize {
        self.inner.channels
    }

    pub fn capacity_frames(&self) -> usize {
        self.inner.capacity_frames
    }

    /// Number of whole frames that can currently be pushed without overflowing.
    pub fn free_frames(&self) -> usize {
        let read = self.inner.read_frame.0.load(Ordering::Acquire);
        let write = self.inner.write_frame.0.load(Ordering::Relaxed);
        self.inner
            .capacity_frames
            .saturating_sub(write.wrapping_sub(read))
    }

    /// Push whole interleaved frames (`samples.len() / channels`).
    ///
    /// Returns the number of frames written. If the chunk does not fit, writes
    /// nothing (preserving frame alignment) and increments `overrun_frames`.
    pub fn push_frames(&mut self, samples: &[f32]) -> bool {
        let ch = self.inner.channels;
        let frames = samples.len() / ch;
        if frames == 0 {
            return true;
        }
        let read = self.inner.read_frame.0.load(Ordering::Acquire);
        let write = self.inner.write_frame.0.load(Ordering::Relaxed);
        let used = write.wrapping_sub(read);
        let free = self.inner.capacity_frames.saturating_sub(used);
        if frames > free {
            self.inner
                .overrun_frames
                .fetch_add(frames as u64, Ordering::Relaxed);
            return false;
        }

        let start = write & self.inner.mask;
        let first_frames = (self.inner.capacity_frames - start).min(frames);
        let second_frames = frames - first_frames;

        // SAFETY: Producer exclusively owns `[write, write + frames)` while `used + frames <= capacity`.
        unsafe {
            let base = self.inner.buffer.as_ptr() as *mut f32;
            std::ptr::copy_nonoverlapping(
                samples.as_ptr(),
                base.add(start * ch),
                first_frames * ch,
            );
            if second_frames > 0 {
                std::ptr::copy_nonoverlapping(
                    samples.as_ptr().add(first_frames * ch),
                    base,
                    second_frames * ch,
                );
            }
        }

        self.inner
            .write_frame
            .0
            .store(write.wrapping_add(frames), Ordering::Release);
        true
    }
}

impl FrameConsumer {
    pub fn channels(&self) -> usize {
        self.inner.channels
    }

    pub fn capacity_frames(&self) -> usize {
        self.inner.capacity_frames
    }

    /// Number of complete frames currently available to read.
    pub fn available_frames(&self) -> usize {
        let write = self.inner.write_frame.0.load(Ordering::Acquire);
        let read = self.inner.read_frame.0.load(Ordering::Relaxed);
        write.wrapping_sub(read)
    }

    /// Pop up to `max_frames` into `dst` (`dst.len() >= max_frames * channels`).
    /// Returns the number of frames actually read.
    pub fn pop_frames(&mut self, dst: &mut [f32], max_frames: usize) -> usize {
        let ch = self.inner.channels;
        let dst_cap_frames = dst.len() / ch;
        let requested = max_frames.min(dst_cap_frames);
        if requested == 0 {
            return 0;
        }

        let write = self.inner.write_frame.0.load(Ordering::Acquire);
        let read = self.inner.read_frame.0.load(Ordering::Relaxed);
        let avail = write.wrapping_sub(read);
        let to_read = requested.min(avail);
        if to_read == 0 {
            return 0;
        }

        let start = read & self.inner.mask;
        let first_frames = (self.inner.capacity_frames - start).min(to_read);
        let second_frames = to_read - first_frames;

        // SAFETY: Consumer exclusively owns `[read, read + to_read)` since `to_read <= avail`.
        unsafe {
            let base = self.inner.buffer.as_ptr() as *const f32;
            std::ptr::copy_nonoverlapping(
                base.add(start * ch),
                dst.as_mut_ptr(),
                first_frames * ch,
            );
            if second_frames > 0 {
                std::ptr::copy_nonoverlapping(
                    base,
                    dst.as_mut_ptr().add(first_frames * ch),
                    second_frames * ch,
                );
            }
        }

        self.inner
            .read_frame
            .0
            .store(read.wrapping_add(to_read), Ordering::Release);
        to_read
    }

    /// Consumer-only discard of up to `frames` buffered frames without copying.
    /// Returns the number of frames actually skipped.
    pub fn skip_frames(&mut self, frames: usize) -> usize {
        let write = self.inner.write_frame.0.load(Ordering::Acquire);
        let read = self.inner.read_frame.0.load(Ordering::Relaxed);
        let avail = write.wrapping_sub(read);
        let to_skip = frames.min(avail);
        if to_skip > 0 {
            self.inner
                .read_frame
                .0
                .store(read.wrapping_add(to_skip), Ordering::Release);
        }
        to_skip
    }

    /// Record an observed underrun of `frames` frames.
    pub fn record_underrun(&self, frames: u64) {
        self.inner
            .underrun_frames
            .fetch_add(frames, Ordering::Relaxed);
    }

    /// Drain all currently buffered frames on the consumer thread.
    pub fn clear(&mut self) -> usize {
        let avail = self.available_frames();
        self.skip_frames(avail)
    }
}

impl RingObserver {
    pub fn available_frames(&self) -> usize {
        let write = self.inner.write_frame.0.load(Ordering::Acquire);
        let read = self.inner.read_frame.0.load(Ordering::Acquire);
        write.wrapping_sub(read)
    }

    pub fn capacity_frames(&self) -> usize {
        self.inner.capacity_frames
    }

    pub fn overrun_frames(&self) -> u64 {
        self.inner.overrun_frames.load(Ordering::Relaxed)
    }

    pub fn underrun_frames(&self) -> u64 {
        self.inner.underrun_frames.load(Ordering::Relaxed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn push_pop_wraparound_preserves_frame_order() {
        let (mut prod, mut cons, obs) = frame_ring(64, 2);
        let mut out = vec![0.0f32; 40 * 2];

        for iter in 0..20usize {
            let mut batch = Vec::with_capacity(24 * 2);
            for f in 0..24usize {
                let id = (iter * 24 + f) as f32;
                batch.push(id);
                batch.push(-id);
            }
            assert!(prod.push_frames(&batch));
            assert_eq!(cons.available_frames(), 24);
            let popped = cons.pop_frames(&mut out, 24);
            assert_eq!(popped, 24);
            for f in 0..24usize {
                let id = (iter * 24 + f) as f32;
                assert_eq!(out[f * 2], id);
                assert_eq!(out[f * 2 + 1], -id);
            }
            assert_eq!(obs.available_frames(), 0);
        }
        assert_eq!(obs.overrun_frames(), 0);
    }

    #[test]
    fn rejects_partial_overflow_and_counts_overrun() {
        let (mut prod, mut cons, obs) = frame_ring(64, 2);
        assert!(prod.push_frames(&[1.0f32; 50 * 2]));
        assert!(!prod.push_frames(&[2.0f32; 20 * 2]));
        assert_eq!(obs.overrun_frames(), 20);
        assert_eq!(cons.available_frames(), 50);

        assert_eq!(cons.skip_frames(30), 30);
        assert_eq!(cons.available_frames(), 20);
        assert!(prod.push_frames(&[3.0f32; 20 * 2]));
        assert_eq!(cons.available_frames(), 40);
    }

    #[test]
    fn concurrent_spsc_integrity() {
        let (mut prod, mut cons, obs) = frame_ring(256, 2);
        let total_frames = 50_000usize;

        let writer = std::thread::spawn(move || {
            let mut seq = 0usize;
            let mut chunk = [0.0f32; 32 * 2];
            while seq < total_frames {
                let n = (total_frames - seq).min(32);
                for i in 0..n {
                    let v = (seq + i) as f32;
                    chunk[i * 2] = v;
                    chunk[i * 2 + 1] = v + 0.5;
                }
                if prod.free_frames() >= n && prod.push_frames(&chunk[..n * 2]) {
                    seq += n;
                } else {
                    std::thread::yield_now();
                }
            }
        });

        let mut received = 0usize;
        let mut out = [0.0f32; 24 * 2];
        while received < total_frames {
            let got = cons.pop_frames(&mut out, 24);
            if got == 0 {
                std::thread::yield_now();
                continue;
            }
            for i in 0..got {
                let expected = (received + i) as f32;
                assert_eq!(out[i * 2], expected);
                assert_eq!(out[i * 2 + 1], expected + 0.5);
            }
            received += got;
        }

        writer.join().unwrap();
        assert_eq!(obs.overrun_frames(), 0);
        assert_eq!(cons.available_frames(), 0);
    }
}
