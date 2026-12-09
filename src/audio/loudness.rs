//! Loudness levelling, so every sound on the board plays about equally loud at 100 %.
//!
//! Loudness is measured with the ITU-R BS.1770 "K" weighting (a high shelf plus a high-pass filter
//! that model how loud sound feels, rather than how big the waveform is), over 100 ms blocks, with
//! silence and quiet tails gated out.

use super::SR;

/// LUFS every board sound is levelled to.
pub const TARGET_LOUDNESS_DB: f32 = -10.0;
/// A sound is never boosted or cut by more than this.
pub const MAX_LEVEL_DB: f32 = 18.0;

/// BS.1770 K-weighting at 48 kHz: (b, a) for the shelf, then the high-pass.
const SHELF: ([f64; 3], [f64; 3]) = (
    [1.535_124_859_586_97, -2.691_696_189_406_38, 1.198_392_810_852_85],
    [1.0, -1.690_659_293_182_41, 0.732_480_774_215_85],
);
const HIGHPASS: ([f64; 3], [f64; 3]) = ([1.0, -2.0, 1.0], [1.0, -1.990_047_454_833_98, 0.990_072_250_366_21]);

#[derive(Clone, Copy)]
struct Biquad {
    b: [f64; 3],
    a: [f64; 3],
    z1: f64,
    z2: f64,
}

impl Biquad {
    fn new((b, a): ([f64; 3], [f64; 3])) -> Self {
        Self { b, a, z1: 0.0, z2: 0.0 }
    }

    fn run(&mut self, x: f64) -> f64 {
        let y = self.b[0] * x + self.z1;
        self.z1 = self.b[1] * x - self.a[1] * y + self.z2;
        self.z2 = self.b[2] * x - self.a[2] * y;
        y
    }
}

/// Loudness of an interleaved stereo 48 kHz clip in LUFS, or `None` for silence.
pub fn loudness_db(stereo: &[f32]) -> Option<f32> {
    let frames = stereo.len() / 2;
    if frames == 0 {
        return None;
    }
    let block = (SR as usize / 10).min(frames);
    let blocks = frames / block;
    let mut filters = [[Biquad::new(SHELF), Biquad::new(HIGHPASS)]; 2];
    let mut powers = Vec::with_capacity(blocks);
    for b in 0..blocks {
        let mut sum = 0.0f64;
        for frame in stereo[b * block * 2..(b + 1) * block * 2].chunks_exact(2) {
            for (ch, &x) in frame.iter().enumerate() {
                let [shelf, highpass] = &mut filters[ch];
                let y = highpass.run(shelf.run(f64::from(x)));
                sum += y * y;
            }
        }
        powers.push(sum / block as f64);
    }
    let absolute_gate = 10f64.powf((-70.0 + 0.691) / 10.0);
    powers.retain(|&p| p > absolute_gate);
    if powers.is_empty() {
        return None;
    }
    let mean = powers.iter().sum::<f64>() / powers.len() as f64;
    powers.retain(|&p| p > mean * 0.1); // ignore blocks more than 10 LU under the clip's average
    let mean = powers.iter().sum::<f64>() / powers.len() as f64;
    Some((-0.691 + 10.0 * mean.log10()) as f32)
}

/// The gain in dB that brings a clip to the target loudness.
pub fn level_gain_db(stereo: &[f32]) -> f32 {
    loudness_db(stereo).map_or(0.0, |loud| (TARGET_LOUDNESS_DB - loud).clamp(-MAX_LEVEL_DB, MAX_LEVEL_DB))
}

/// Scales a clip in place so it plays at the target loudness. Peaks may end up above full scale;
/// the output limiter takes care of them.
pub fn level_sound(stereo: &mut [f32]) {
    let gain = 10f32.powf(level_gain_db(stereo) / 20.0);
    for s in stereo {
        *s *= gain;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(freq: f32, amp: f32, seconds: f32) -> Vec<f32> {
        let frames = (seconds * SR as f32) as usize;
        (0..frames)
            .flat_map(|i| {
                let v = amp * (i as f32 * 2.0 * std::f32::consts::PI * freq / SR as f32).sin();
                [v, v]
            })
            .collect()
    }

    #[test]
    fn a_full_scale_1khz_stereo_sine_measures_about_zero_lufs() {
        // BS.1770's reference: a 0 dBFS 1 kHz sine in one channel reads -3.01 LUFS, so the same
        // sine in both channels reads about 0 LUFS.
        let l = loudness_db(&tone(1000.0, 1.0, 2.0)).unwrap();
        assert!((l - 0.0).abs() < 0.3, "measured {l}");
    }

    #[test]
    fn halving_the_amplitude_lowers_loudness_by_six_db() {
        let a = loudness_db(&tone(1000.0, 0.5, 2.0)).unwrap();
        let b = loudness_db(&tone(1000.0, 0.25, 2.0)).unwrap();
        assert!((a - b - 6.02).abs() < 0.05, "{a} vs {b}");
    }

    #[test]
    fn silence_is_left_alone() {
        let mut s = vec![0.0f32; 9600];
        assert_eq!(loudness_db(&s), None);
        level_sound(&mut s);
        assert!(s.iter().all(|&x| x == 0.0));
    }

    #[test]
    fn levelling_brings_quiet_and_loud_sounds_to_the_same_loudness() {
        let mut quiet = tone(440.0, 0.05, 1.0);
        let mut loud = tone(440.0, 0.4, 1.0);
        level_sound(&mut quiet);
        level_sound(&mut loud);
        let (q, l) = (loudness_db(&quiet).unwrap(), loudness_db(&loud).unwrap());
        assert!((q - TARGET_LOUDNESS_DB).abs() < 0.1 && (l - TARGET_LOUDNESS_DB).abs() < 0.1, "{q} {l}");
    }

    #[test]
    fn the_boost_is_capped() {
        let whisper = tone(440.0, 0.001, 1.0);
        assert!((level_gain_db(&whisper) - MAX_LEVEL_DB).abs() < 1e-3);
    }
}
