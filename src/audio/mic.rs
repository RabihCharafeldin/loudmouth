//! Carries microphone audio from the input stream to the output streams: the virtual mic, and
//! the headphones when you want to hear yourself. The voice changer runs on the way.
//!
//! The devices run on separate clocks, so each hand-off keeps a small reserve: it waits until
//! a little audio has built up before playing, and drops the excess when the mic runs faster.

use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

use super::SR;
use super::voice::{Link, VoiceChain};

/// 10 ms of mic audio kept in reserve to absorb clock drift.
pub const MIC_MARGIN: usize = 480;

/// Creates the queues from the mic: one for the virtual mic and one for the headphones, each
/// holding up to a second of 48 kHz mono.
pub fn channel(input_rate: u32, peak: Arc<AtomicU32>, voice: Arc<Link>) -> (MicFeed, MicTap, MicTap) {
    let (prod, cons) = rtrb::RingBuffer::new(SR as usize);
    let (prod2, cons2) = rtrb::RingBuffer::new(SR as usize);
    (
        MicFeed {
            prods: [prod, prod2],
            peak,
            step: f64::from(input_rate) / f64::from(SR),
            t: 0.0,
            last: 0.0,
            voice: VoiceChain::new(voice, SR as f32),
        },
        MicTap { cons, primed: false },
        MicTap { cons: cons2, primed: false },
    )
}

/// The input-stream side: turns each block into 48 kHz mono, changes the voice and queues it.
pub struct MicFeed {
    prods: [rtrb::Producer<f32>; 2],
    voice: VoiceChain,
    peak: Arc<AtomicU32>,
    /// Input samples per output sample.
    step: f64,
    /// Time of the next output sample, in input samples after `last`.
    t: f64,
    last: f32,
}

impl MicFeed {
    /// `mono` is one block of microphone audio at the device's own rate.
    pub fn push(&mut self, mono: impl Iterator<Item = f32>) {
        self.voice.sync();
        let mut block_peak = 0.0f32;
        for x in mono {
            block_peak = block_peak.max(x.abs());
            if (self.step - 1.0).abs() < 1e-9 {
                self.send(x);
                continue;
            }
            // linear interpolation between the previous sample and this one
            while self.t < 1.0 {
                let y = self.last + (x - self.last) * self.t as f32;
                self.send(y);
                self.t += self.step;
            }
            self.t -= 1.0;
            self.last = x;
        }
        // Non-negative floats compare the same way as their bit patterns, so fetch_max works.
        self.peak.fetch_max(block_peak.to_bits(), Ordering::Relaxed);
    }

    fn send(&mut self, x: f32) {
        let y = self.voice.process(x);
        for p in &mut self.prods {
            let _ = p.push(y); // a full queue means nobody is listening there
        }
    }
}

/// The output-stream side.
pub struct MicTap {
    cons: rtrb::Consumer<f32>,
    primed: bool,
}

impl MicTap {
    /// Adds the next block of mic audio to `out` (interleaved stereo), scaled by `gain`.
    pub fn read_into(&mut self, out: &mut [f32], gain: f32) {
        let frames = out.len() / 2;
        if !self.primed && self.cons.slots() >= frames + MIC_MARGIN {
            self.primed = true;
        }
        if !self.primed {
            return;
        }
        let take = frames.min(self.cons.slots());
        if let Ok(chunk) = self.cons.read_chunk(take) {
            let (a, b) = chunk.as_slices();
            for (frame, &s) in out.chunks_exact_mut(2).zip(a.iter().chain(b)) {
                frame[0] += s * gain;
                frame[1] += s * gain;
            }
            chunk.commit_all();
        }
        if take < frames {
            self.primed = false; // ran dry: wait until a little mic audio has built up again
        }
        let available = self.cons.slots();
        if available > frames + 4 * MIC_MARGIN {
            // the mic's clock runs faster: drop the oldest excess
            if let Ok(chunk) = self.cons.read_chunk(available - (frames + MIC_MARGIN)) {
                chunk.commit_all();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn audio_starts_once_a_reserve_has_built_up() {
        let peak = Arc::new(AtomicU32::new(0));
        let (mut feed, mut tap, _) = channel(SR, peak.clone(), Arc::default());
        feed.push(std::iter::repeat_n(0.5, 400));
        let mut out = vec![0.0; 2 * 256];
        tap.read_into(&mut out, 1.0);
        assert!(out.iter().all(|&s| s == 0.0), "not primed yet");
        feed.push(std::iter::repeat_n(0.5, 600));
        tap.read_into(&mut out, 2.0);
        assert!(out.iter().all(|&s| (s - 1.0).abs() < 1e-6));
        assert!((f32::from_bits(peak.load(Ordering::Relaxed)) - 0.5).abs() < 1e-6);
    }

    #[test]
    fn a_fast_mic_clock_is_trimmed_back_to_the_reserve() {
        let (mut feed, mut tap, _) = channel(SR, Arc::new(AtomicU32::new(0)), Arc::default());
        feed.push(std::iter::repeat_n(0.1, 10_000));
        let mut out = vec![0.0; 2 * 480];
        tap.read_into(&mut out, 1.0);
        assert_eq!(tap.cons.slots(), 480 + MIC_MARGIN);
    }

    #[test]
    fn a_44k_mic_is_resampled_to_48k() {
        let (mut feed, tap, _) = channel(44_100, Arc::new(AtomicU32::new(0)), Arc::default());
        feed.push(std::iter::repeat_n(0.2, 44_100));
        let produced = tap.cons.slots() as i64;
        assert!((produced - 48_000).abs() <= 2, "{produced}");
    }

    #[test]
    fn both_taps_get_the_changed_voice() {
        let link = Arc::new(Link::default());
        let robot = crate::audio::voice::presets::find("robot").unwrap().params;
        link.set(true, robot);
        let (mut feed, mut game, mut ears) = channel(SR, Arc::new(AtomicU32::new(0)), link);
        let input: Vec<f32> = (0..9_600).map(|i| (i as f32 * 0.02).sin() * 0.3).collect();
        feed.push(input.iter().copied());
        let mut a = vec![0.0; 2 * 4_800];
        let mut b = vec![0.0; 2 * 4_800];
        game.read_into(&mut a, 1.0);
        ears.read_into(&mut b, 1.0);
        assert_eq!(a, b, "the same audio goes to both");
        let plain: Vec<f32> = input[..4_800].iter().flat_map(|&x| [x, x]).collect();
        assert_ne!(a, plain, "and it isn't the plain voice");
    }
}
