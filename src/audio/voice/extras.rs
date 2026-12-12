//! More building blocks: the talk detector, the vocoder, the stutter, the wah and the crackle.

use std::f32::consts::PI;

use super::dsp::{Biquad, DelayLine, Envelope, Noise};

/// Tells speech from room noise. It learns how loud the room is, so a quiet microphone is treated
/// the same as a loud one and soft word endings aren't mistaken for silence.
pub struct Detector {
    level: Envelope,
    /// The room's own noise level: the quietest the mic has been in the last few seconds.
    floor: f32,
    /// The quietest level in each of the last four stretches, and in the one under way.
    lows: [f32; 4],
    low: f32,
    count: usize,
    stretch: usize,
    /// Samples still to skip at the start, while the level meter settles.
    settling: usize,
    /// Samples left of the first listen, when the room is learned quickly.
    learning: usize,
    rise: f32,
    open: bool,
    /// Samples since the level was last above the threshold.
    quiet_for: usize,
    hold: usize,
    sr: f32,
}

/// What the detector heard in one sample.
#[derive(Clone, Copy)]
pub struct Heard {
    pub level: f32,
    /// Sound above the room noise right now (with a short hold, for the noise gate).
    pub open: bool,
    /// Someone is speaking; short gaps between words still count.
    pub talking: bool,
}

impl Detector {
    pub fn new(sr: f32) -> Self {
        Self {
            level: Envelope::new(sr, 1.0, 120.0),
            floor: 0.0012,
            lows: [f32::MAX; 4],
            low: f32::MAX,
            count: 0,
            stretch: (0.75 * sr) as usize,
            settling: (0.05 * sr) as usize,
            learning: (0.6 * sr) as usize,
            rise: 2f32.powf(1.0 / (2.0 * sr)), // at most doubles in two seconds
            open: false,
            quiet_for: usize::MAX / 2,
            hold: (0.18 * sr) as usize,
            sr,
        }
    }

    pub fn process(&mut self, x: f32) -> Heard {
        let level = self.level.process(x);
        // Speech always dips between words and syllables; steady room noise doesn't. So the
        // quietest moment of the last three seconds is the room.
        if self.settling > 0 {
            self.settling -= 1;
        } else {
            self.low = self.low.min(level);
            self.count += 1;
            if self.count >= self.stretch {
                self.lows = [self.lows[1], self.lows[2], self.lows[3], self.low];
                self.low = f32::MAX;
                self.count = 0;
            }
            let lowest = self.lows.iter().fold(self.low, |m, &l| m.min(l));
            if lowest < f32::MAX {
                let lowest = lowest.clamp(0.000_05, 0.012);
                self.learning = self.learning.saturating_sub(1);
                if lowest < self.floor || self.learning > 0 {
                    self.floor += (lowest - self.floor) * 0.001;
                } else {
                    // a room only gets noisier slowly; a long loud sentence mustn't count as noise
                    self.floor = (self.floor * self.rise).min(lowest);
                }
            }
        }
        // speech has to stand clear of the room noise; the limits keep it sane in a silent or noisy room
        // (the floor is the room at its quietest, so the room itself reaches about twice that)
        let threshold = (self.floor * 5.0).clamp(0.0016, 0.03);
        if level > threshold {
            self.quiet_for = 0;
            self.open = true;
        } else {
            self.quiet_for = self.quiet_for.saturating_add(1);
            if level < 0.6 * threshold && self.quiet_for > self.hold {
                self.open = false;
            }
        }
        Heard { level, open: self.open, talking: self.quiet_for < (0.3 * self.sr) as usize }
    }

    pub fn clear(&mut self) {
        self.level.clear();
        self.lows = [f32::MAX; 4];
        self.low = f32::MAX;
        self.count = 0;
        self.settling = (0.05 * self.sr) as usize;
        self.open = false;
        self.quiet_for = usize::MAX / 2;
    }
}

const BANDS: usize = 16;

/// The notes a vocoder chord adds above its root, in semitones.
pub const CHORDS: [&[f32]; 6] = [
    &[0.0],             // one note
    &[0.0, 7.0],        // power chord
    &[0.0, 4.0, 7.0],   // major
    &[0.0, 3.0, 7.0],   // minor
    &[0.0, 12.0, 19.0], // octaves, organ-like
    &[0.0, 3.0, 6.0],   // diminished: evil
];

/// The classic "singing robot": your mouth shapes a synthesiser chord. The voice is split into
/// bands, the loudness of each band is measured, and the same bands of a buzzing chord are turned
/// up and down to match. The words stay; the sound is all synth.
pub struct Vocoder {
    analysis: [Biquad; BANDS],
    synthesis: [Biquad; BANDS],
    level: [f32; BANDS],
    /// How much hiss each band's carrier gets (the high bands carry "s" and "t").
    breath: [f32; BANDS],
    phases: [f32; 8],
    noise: Noise,
    attack: f32,
    release: f32,
}

impl Vocoder {
    pub fn new(sr: f32) -> Self {
        let (lo, hi) = (140.0f32, 7200.0f32);
        let hz = |k: usize| lo * (hi / lo).powf(k as f32 / (BANDS - 1) as f32);
        let band = |k: usize| Biquad::bandpass(sr, hz(k), 5.0);
        Self {
            analysis: std::array::from_fn(band),
            synthesis: std::array::from_fn(band),
            level: [0.0; BANDS],
            breath: std::array::from_fn(|k| if hz(k) > 2500.0 { ((hz(k) - 2500.0) / 4000.0).min(1.0) } else { 0.0 }),
            phases: [0.0, 0.31, 0.62, 0.17, 0.48, 0.79, 0.05, 0.93],
            noise: Noise::new(0x7ea_cafe),
            attack: 1.0 - (-1.0 / (0.004 * sr)).exp(),
            release: 1.0 - (-1.0 / (0.03 * sr)).exp(),
        }
    }

    /// `root` is the lowest note in Hz and `chord` the notes above it (see [`CHORDS`]).
    pub fn process(&mut self, x: f32, root: f32, chord: &[f32], sr: f32) -> f32 {
        // the carrier: two slightly detuned sawtooth waves per note
        let mut buzz = 0.0;
        let notes = chord.len().min(4);
        for (i, semis) in chord.iter().take(4).enumerate() {
            let hz = root * 2f32.powf(semis / 12.0);
            for (j, detune) in [0.997f32, 1.003].into_iter().enumerate() {
                let p = &mut self.phases[2 * i + j];
                *p = (*p + hz * detune / sr).fract();
                buzz += 2.0 * *p - 1.0;
            }
        }
        buzz /= (2.0 * notes.max(1) as f32).sqrt();
        let hiss = self.noise.sample();
        let mut out = 0.0;
        for k in 0..BANDS {
            let heard = self.analysis[k].process(x).abs();
            let coef = if heard > self.level[k] { self.attack } else { self.release };
            self.level[k] += (heard - self.level[k]) * coef;
            let carrier = buzz * (1.0 - 0.7 * self.breath[k]) + hiss * self.breath[k] * 1.5;
            out += self.synthesis[k].process(carrier) * self.level[k];
        }
        out * 5.0
    }

    pub fn clear(&mut self) {
        for f in self.analysis.iter_mut().chain(&mut self.synthesis) {
            *f = f.cleared();
        }
        self.level = [0.0; BANDS];
    }
}

/// 3 ms fades at the joins.
const SEAM: usize = 144;

/// The "my connection is lagging" sound: every so often the last syllable gets stuck and repeats
/// a few times before the voice carries on.
pub struct Stutter {
    line: DelayLine,
    len: usize,
    /// Samples of repeating still to play, and how far into them we are.
    left: usize,
    pos: usize,
    /// Fades the live voice back in after a repeat.
    back: usize,
    /// Seconds of talking until the next one.
    wait: f32,
    rng: Noise,
}

impl Stutter {
    pub fn new(sr: f32) -> Self {
        Self {
            line: DelayLine::new((0.3 * sr) as usize),
            len: 1,
            left: 0,
            pos: 0,
            back: SEAM,
            wait: 0.6,
            rng: Noise::new(0x51a7_7e12),
        }
    }

    fn random(&mut self) -> f32 {
        0.5 + 0.5 * self.rng.sample()
    }

    /// `amount` (0..1) sets how often it happens.
    pub fn process(&mut self, x: f32, amount: f32, talking: bool, sr: f32) -> f32 {
        if self.left == 0 {
            self.line.push(x);
            if talking {
                self.wait -= 1.0 / sr;
                if self.wait <= 0.0 {
                    self.len = ((0.045 + 0.08 * self.random()) * sr) as usize;
                    self.left = self.len * (2 + (self.random() * 3.99) as usize);
                    self.pos = 0;
                    self.wait = (1.7 - 1.4 * amount.clamp(0.0, 1.0)) * (0.5 + self.random());
                }
            }
            let fade = (self.back as f32 / SEAM as f32).min(1.0);
            self.back = (self.back + 1).min(SEAM);
            return x * fade;
        }
        // replay what was heard `len` samples ago, and remember it so it comes round again
        let y = self.line.tap(self.len - 1);
        self.line.push(y);
        let k = self.pos % self.len;
        let edge = (k.min(self.len - k) as f32 / SEAM as f32).min(1.0);
        // the first time round, the live voice fades out as the repeat fades in
        let live = if self.pos < SEAM { 1.0 - self.pos as f32 / SEAM as f32 } else { 0.0 };
        self.pos += 1;
        self.left -= 1;
        if self.left == 0 {
            self.back = 0;
        }
        y * edge + x * live
    }

    pub fn clear(&mut self) {
        self.line.clear();
        self.left = 0;
        self.back = SEAM;
        self.wait = 0.6;
    }
}

/// A resonant filter that sweeps up and down: "wah-wah". It can follow a steady wobble or the
/// loudness of your voice (each word opens it).
#[derive(Default)]
pub struct Wah {
    ic1: f32,
    ic2: f32,
    a: (f32, f32, f32),
    count: usize,
    phase: f32,
    follow: f32,
}

impl Wah {
    /// `hz` is the wobble speed; 0 follows the voice's `level` instead. Returns only the wah.
    pub fn process(&mut self, x: f32, hz: f32, level: f32, sr: f32) -> f32 {
        if self.count == 0 {
            // retune every 16 samples: plenty for a sweep, and keeps the maths cheap
            self.count = 16;
            let open = if hz > 0.0 {
                self.phase = (self.phase + 16.0 * hz / sr).fract();
                0.5 - 0.5 * (std::f32::consts::TAU * self.phase).cos()
            } else {
                let target = (level * 9.0).min(1.0);
                self.follow += (target - self.follow) * if target > self.follow { 0.2 } else { 0.02 };
                self.follow
            };
            let fc = 320.0 * 2f32.powf(3.1 * open);
            let g = (PI * fc / sr).tan();
            let k = 1.0 / 4.5;
            let a1 = 1.0 / (1.0 + g * (g + k));
            self.a = (a1, g * a1, g * g * a1);
        }
        self.count -= 1;
        let (a1, a2, a3) = self.a;
        let v3 = x - self.ic2;
        let v1 = a1 * self.ic1 + a2 * v3;
        let v2 = self.ic2 + a2 * self.ic1 + a3 * v3;
        self.ic1 = 2.0 * v1 - self.ic1;
        self.ic2 = 2.0 * v2 - self.ic2;
        v1 * 1.6
    }

    pub fn clear(&mut self) {
        self.ic1 = 0.0;
        self.ic2 = 0.0;
        self.follow = 0.0;
        self.count = 0;
    }
}

/// The pops and crackle of an old record or a bad cable.
pub struct Crackle {
    rng: Noise,
    pop: f32,
    tone: f32,
}

impl Crackle {
    pub fn new() -> Self {
        Self { rng: Noise::new(0x0c4a_c41e), pop: 0.0, tone: 0.0 }
    }

    /// `amount` 0..1 sets how many pops a second (up to about 40).
    pub fn sample(&mut self, amount: f32, sr: f32) -> f32 {
        let chance = 40.0 * amount / sr;
        if 0.5 + 0.5 * self.rng.sample() < chance {
            self.pop = self.rng.sample();
        }
        self.pop *= 0.82;
        // a little body, so they sound like vinyl rather than digital clicks
        self.tone += (self.pop - self.tone) * 0.45;
        self.tone
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SR: f32 = 48_000.0;

    fn rms(x: &[f32]) -> f32 {
        (x.iter().map(|s| s * s).sum::<f32>() / x.len() as f32).sqrt()
    }

    fn tone(hz: f32, amp: f32, n: usize) -> Vec<f32> {
        (0..n).map(|i| (std::f32::consts::TAU * hz * i as f32 / SR).sin() * amp).collect()
    }

    #[test]
    fn the_detector_hears_quiet_and_loud_mics_alike() {
        for amp in [0.004f32, 0.03, 0.4] {
            let mut d = Detector::new(SR);
            let mut noise = Noise::new(3);
            // room noise 30 dB under the voice, then a word, then noise again
            let mut talking = Vec::new();
            for i in 0..(3 * SR as usize) {
                let speaking = (SR as usize..2 * SR as usize).contains(&i);
                let x = noise.sample() * amp * 0.03 + if speaking { (i as f32 * 0.02).sin() * amp } else { 0.0 };
                talking.push(d.process(x).open);
            }
            let share =
                |r: std::ops::Range<usize>| talking[r.clone()].iter().filter(|&&t| t).count() as f32 / r.len() as f32;
            assert!(share(24_000..47_000) < 0.02, "amp {amp}: room noise opened it");
            assert!(share(49_000..95_000) > 0.99, "amp {amp}: speech wasn't heard");
            assert!(share(130_000..144_000) < 0.02, "amp {amp}: it stayed open afterwards");
        }
    }

    #[test]
    fn the_detector_keeps_soft_word_endings() {
        let mut d = Detector::new(SR);
        let mut open = Vec::new();
        // a second of quiet room, then a word that trails off to a twentieth of its level
        for _ in 0..48_000 {
            d.process(0.0);
        }
        for i in 0..96_000 {
            let amp = if i < 24_000 { 0.2 } else { 0.01 };
            open.push(d.process((i as f32 * 0.03).sin() * amp).open);
        }
        assert!(open[30_000..90_000].iter().all(|&o| o), "the quiet tail was cut off");
    }

    #[test]
    fn the_vocoder_sings_the_chord_with_your_words() {
        let mut v = Vocoder::new(SR);
        // a vowel-ish input at 130 Hz: the output should be at the chord's 220 Hz instead
        let input: Vec<f32> = (0..48_000)
            .map(|i| {
                (1..20)
                    .map(|h| (std::f32::consts::TAU * 130.0 * h as f32 * i as f32 / SR).sin() / h as f32)
                    .sum::<f32>()
                    * 0.1
            })
            .collect();
        let out: Vec<f32> = input.iter().map(|&x| v.process(x, 220.0, CHORDS[0], SR)).collect();
        let steady = &out[9_600..];
        let corr = |lag: usize| steady.iter().zip(&steady[lag..]).map(|(a, b)| a * b).sum::<f32>();
        let lag_220 = (SR / 220.0).round() as usize;
        let lag_130 = (SR / 130.0).round() as usize;
        assert!(corr(lag_220) > 2.0 * corr(lag_130).abs(), "it follows the synth's pitch, not yours");
        let ratio = rms(steady) / rms(&input[9_600..]);
        assert!((0.2..5.0).contains(&ratio), "level ratio {ratio}");
        // and silence in gives silence out
        let quiet: Vec<f32> = (0..24_000).map(|_| v.process(0.0, 220.0, CHORDS[2], SR)).collect();
        assert!(rms(&quiet[12_000..]) < 1e-3);
    }

    #[test]
    fn the_stutter_repeats_then_lets_the_voice_through() {
        let mut s = Stutter::new(SR);
        let input = tone(170.0, 0.3, 4 * SR as usize);
        let out: Vec<f32> = input.iter().map(|&x| s.process(x, 1.0, true, SR)).collect();
        assert!(out.iter().zip(&input).any(|(a, b)| (a - b).abs() > 0.05), "something repeated");
        let same = out.iter().zip(&input).filter(|(a, b)| (**a - **b).abs() < 1e-6).count();
        assert!(same > out.len() / 5, "and the live voice comes back in between ({same})");
        let worst = out.windows(2).map(|w| (w[1] - w[0]).abs()).fold(0.0, f32::max);
        assert!(worst < 0.05, "no clicks at the joins: {worst}");
        // nothing happens while you're quiet
        let mut s = Stutter::new(SR);
        let out: Vec<f32> = input.iter().map(|&x| s.process(x, 1.0, false, SR)).collect();
        assert_eq!(out, input);
    }

    #[test]
    fn the_wah_sweeps_a_band() {
        let mut w = Wah::default();
        let mut noise = Noise::new(11);
        let out: Vec<f32> = (0..96_000).map(|_| w.process(noise.sample() * 0.2, 1.0, 0.0, SR)).collect();
        assert!(out.iter().all(|s| s.is_finite() && s.abs() < 4.0));
        // closed (start of a cycle) it is dull, open (half a cycle later) it is bright
        let bright = |x: &[f32]| rms(&x.windows(2).map(|p| p[1] - p[0]).collect::<Vec<_>>()) / rms(x);
        assert!(bright(&out[70_000..74_000]) > 1.5 * bright(&out[46_000..50_000]));
    }

    #[test]
    fn crackle_pops_now_and_then() {
        let mut c = Crackle::new();
        let out: Vec<f32> = (0..96_000).map(|_| c.sample(0.5, SR)).collect();
        let pops = out.windows(2).filter(|w| w[0].abs() < 0.05 && w[1].abs() >= 0.05).count();
        assert!((10..120).contains(&pops), "{pops} pops in two seconds");
        assert!(out.iter().all(|s| s.abs() <= 1.0));
    }
}
