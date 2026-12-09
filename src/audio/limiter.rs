//! A smooth peak limiter for one output stream.
//!
//! Volumes above 100 % would otherwise be hard-clipped at full scale, which squares off the
//! waveform: it sounds crunchy, and the noise suppression in Discord and games treats that
//! distortion as noise and turns it down. The limiter lowers the gain just enough to keep peaks
//! under the ceiling, then eases back up, so loud settings stay loud and clean.

use super::SR;

/// Gain is worked out every 32 frames (0.7 ms) and blended linearly in between.
const CHUNK: usize = 32;

/// Room for this many chunks without reallocating (131 072 frames, far more than any callback).
const MAX_CHUNKS: usize = 4096;

pub struct Limiter {
    ceiling: f32,
    /// Share of the gain reduction still left after one chunk.
    keep: f32,
    /// Gain at the end of the previous block.
    g: f32,
    need: Vec<f32>,
    env: Vec<f32>,
}

impl Limiter {
    pub fn new(ceiling_db: f32, release_seconds: f32) -> Self {
        Self {
            ceiling: 10f32.powf(ceiling_db / 20.0),
            keep: (-(CHUNK as f32) / (release_seconds * SR as f32)).exp(),
            g: 1.0,
            need: Vec::with_capacity(MAX_CHUNKS),
            env: Vec::with_capacity(MAX_CHUNKS),
        }
    }

    /// Limits an interleaved stereo block in place.
    pub fn process(&mut self, mix: &mut [f32]) {
        let frames = mix.len() / 2;
        if frames == 0 {
            return;
        }
        let chunks = frames.div_ceil(CHUNK);
        self.need.clear();
        let mut lowest = 1.0f32;
        for k in 0..chunks {
            let (a, b) = (k * CHUNK, ((k + 1) * CHUNK).min(frames));
            let peak = mix[a * 2..b * 2].iter().fold(0.0f32, |m, &x| m.max(x.abs()));
            let need = (self.ceiling / peak.max(1e-9)).min(1.0);
            lowest = lowest.min(need);
            self.need.push(need);
        }
        if self.g >= 1.0 && lowest >= 1.0 {
            return; // nothing too loud and nothing left to release: costs next to nothing
        }

        // The gain each chunk is allowed: drops instantly, recovers gradually.
        self.env.clear();
        let mut g = self.g;
        for &need in &self.need {
            g = need.min(1.0 - (1.0 - g) * self.keep);
            self.env.push(g);
        }

        // The gain at each chunk boundary must suit the chunks on both sides of it, so a linear
        // ramp between two boundaries never exceeds what the chunk in between allows.
        for k in 0..chunks {
            let g0 = if k == 0 { self.g.min(self.need[0]) } else { self.env[k - 1].min(self.env[k]) };
            let g1 = if k + 1 < chunks { self.env[k].min(self.env[k + 1]) } else { self.env[chunks - 1] };
            let (a, b) = (k * CHUNK, ((k + 1) * CHUNK).min(frames));
            for i in a..b {
                let t = (i - a) as f32 / CHUNK as f32;
                let gain = g0 + (g1 - g0) * t;
                mix[i * 2] *= gain;
                mix[i * 2 + 1] *= gain;
            }
        }
        let last = self.env[chunks - 1];
        self.g = if last > 0.9999 { 1.0 } else { last };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sine(frames: usize, amp: f32) -> Vec<f32> {
        (0..frames)
            .flat_map(|i| {
                let v = amp * (i as f32 * 2.0 * std::f32::consts::PI * 440.0 / SR as f32).sin();
                [v, v]
            })
            .collect()
    }

    fn peak(x: &[f32]) -> f32 {
        x.iter().fold(0.0, |m, &v| m.max(v.abs()))
    }

    #[test]
    fn quiet_audio_passes_through_untouched() {
        let original = sine(4800, 0.5);
        let mut block = original.clone();
        Limiter::new(-1.0, 0.08).process(&mut block);
        assert_eq!(block, original);
    }

    #[test]
    fn loud_audio_never_exceeds_the_ceiling_in_odd_sized_blocks() {
        let mut lim = Limiter::new(-1.0, 0.08);
        let mut all = sine(48_000, 2.5);
        let ceiling = 10f32.powf(-1.0 / 20.0);
        for block in all.chunks_mut(2 * 441) {
            lim.process(block);
            assert!(peak(block) <= ceiling + 1e-4, "peak {} over ceiling {}", peak(block), ceiling);
        }
        // and the level stays close to the ceiling instead of being crushed
        assert!(peak(&all[all.len() / 2..]) > 0.8);
    }

    #[test]
    fn gain_recovers_after_a_loud_burst() {
        let mut lim = Limiter::new(-1.0, 0.08);
        let mut loud = sine(4800, 3.0);
        lim.process(&mut loud);
        // half a second of quiet audio later the gain is back to (almost) one
        let mut quiet = sine(24_000, 0.3);
        for block in quiet.chunks_mut(960) {
            lim.process(block);
        }
        let tail = &quiet[quiet.len() - 960..];
        assert!(peak(tail) > 0.29, "gain did not recover: {}", peak(tail));
    }
}
