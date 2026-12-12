//! Small building blocks for the voice changer. Each one works a sample at a time and only
//! allocates when it is created, so they are safe to run inside the audio callback.

use std::f32::consts::{PI, TAU};

/// White noise from a tiny xorshift generator.
pub struct Noise(u32);

impl Noise {
    pub fn new(seed: u32) -> Self {
        Self(seed.max(1))
    }

    /// Uniform in -1..1.
    pub fn sample(&mut self) -> f32 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        self.0 = x;
        (x as f32 / u32::MAX as f32) * 2.0 - 1.0
    }
}

/// A sine oscillator's phase, 0..1.
#[derive(Clone, Copy, Default)]
pub struct Phase(f32);

impl Phase {
    /// The current sine value, then advances by `hz`.
    pub fn sine(&mut self, hz: f32, sr: f32) -> f32 {
        let s = (TAU * self.0).sin();
        self.0 = (self.0 + hz / sr).fract();
        s
    }
}

/// A second-order filter (the RBJ "audio EQ cookbook" designs).
#[derive(Clone, Copy, Debug)]
pub struct Biquad {
    b0: f32,
    b1: f32,
    b2: f32,
    a1: f32,
    a2: f32,
    z1: f32,
    z2: f32,
}

impl Default for Biquad {
    fn default() -> Self {
        Self::PASS
    }
}

impl Biquad {
    /// Lets everything through unchanged.
    pub const PASS: Self = Self { b0: 1.0, b1: 0.0, b2: 0.0, a1: 0.0, a2: 0.0, z1: 0.0, z2: 0.0 };

    fn new(b0: f32, b1: f32, b2: f32, a0: f32, a1: f32, a2: f32) -> Self {
        Self { b0: b0 / a0, b1: b1 / a0, b2: b2 / a0, a1: a1 / a0, a2: a2 / a0, z1: 0.0, z2: 0.0 }
    }

    fn omega(sr: f32, hz: f32) -> (f32, f32) {
        let w = TAU * hz.clamp(10.0, sr * 0.45) / sr;
        (w.cos(), w.sin())
    }

    pub fn lowpass(sr: f32, hz: f32, q: f32) -> Self {
        let (c, s) = Self::omega(sr, hz);
        let alpha = s / (2.0 * q);
        Self::new((1.0 - c) / 2.0, 1.0 - c, (1.0 - c) / 2.0, 1.0 + alpha, -2.0 * c, 1.0 - alpha)
    }

    pub fn highpass(sr: f32, hz: f32, q: f32) -> Self {
        let (c, s) = Self::omega(sr, hz);
        let alpha = s / (2.0 * q);
        Self::new(f32::midpoint(1.0, c), -(1.0 + c), f32::midpoint(1.0, c), 1.0 + alpha, -2.0 * c, 1.0 - alpha)
    }

    /// Passes a band around `hz` (at full level in the middle) and rejects the rest.
    pub fn bandpass(sr: f32, hz: f32, q: f32) -> Self {
        let (c, s) = Self::omega(sr, hz);
        let alpha = s / (2.0 * q);
        Self::new(alpha, 0.0, -alpha, 1.0 + alpha, -2.0 * c, 1.0 - alpha)
    }

    /// A bell boost or cut of `db` around `hz`.
    pub fn peaking(sr: f32, hz: f32, q: f32, db: f32) -> Self {
        let (c, s) = Self::omega(sr, hz);
        let a = 10f32.powf(db / 40.0);
        let alpha = s / (2.0 * q);
        Self::new(1.0 + alpha * a, -2.0 * c, 1.0 - alpha * a, 1.0 + alpha / a, -2.0 * c, 1.0 - alpha / a)
    }

    /// Boosts or cuts everything below `hz`.
    pub fn low_shelf(sr: f32, hz: f32, db: f32) -> Self {
        let (c, s) = Self::omega(sr, hz);
        let a = 10f32.powf(db / 40.0);
        let k = 2.0 * a.sqrt() * s / std::f32::consts::SQRT_2;
        Self::new(
            a * ((a + 1.0) - (a - 1.0) * c + k),
            2.0 * a * ((a - 1.0) - (a + 1.0) * c),
            a * ((a + 1.0) - (a - 1.0) * c - k),
            (a + 1.0) + (a - 1.0) * c + k,
            -2.0 * ((a - 1.0) + (a + 1.0) * c),
            (a + 1.0) + (a - 1.0) * c - k,
        )
    }

    /// Boosts or cuts everything above `hz`.
    pub fn high_shelf(sr: f32, hz: f32, db: f32) -> Self {
        let (c, s) = Self::omega(sr, hz);
        let a = 10f32.powf(db / 40.0);
        let k = 2.0 * a.sqrt() * s / std::f32::consts::SQRT_2;
        Self::new(
            a * ((a + 1.0) + (a - 1.0) * c + k),
            -2.0 * a * ((a - 1.0) + (a + 1.0) * c),
            a * ((a + 1.0) + (a - 1.0) * c - k),
            (a + 1.0) - (a - 1.0) * c + k,
            2.0 * ((a - 1.0) - (a + 1.0) * c),
            (a + 1.0) - (a - 1.0) * c - k,
        )
    }

    /// New coefficients, keeping the filter's memory so a retune doesn't click.
    pub fn retuned(self, new: Self) -> Self {
        Self { z1: self.z1, z2: self.z2, ..new }
    }

    /// The same filter with its memory wiped.
    pub fn cleared(self) -> Self {
        Self { z1: 0.0, z2: 0.0, ..self }
    }

    pub fn process(&mut self, x: f32) -> f32 {
        let y = self.b0 * x + self.z1;
        self.z1 = self.b1 * x - self.a1 * y + self.z2;
        self.z2 = self.b2 * x - self.a2 * y;
        y
    }
}

/// A ring buffer of past samples.
pub struct DelayLine {
    buf: Vec<f32>,
    mask: usize,
    pos: usize,
}

impl DelayLine {
    /// Remembers at least `max` samples.
    pub fn new(max: usize) -> Self {
        let n = (max + 4).next_power_of_two();
        Self { buf: vec![0.0; n], mask: n - 1, pos: 0 }
    }

    pub fn push(&mut self, x: f32) {
        self.pos = (self.pos + 1) & self.mask;
        self.buf[self.pos] = x;
    }

    /// The sample pushed `d` pushes ago (0 = the latest).
    pub fn tap(&self, d: usize) -> f32 {
        self.buf[self.pos.wrapping_sub(d.min(self.mask)) & self.mask]
    }

    /// Like [`tap`](Self::tap) between samples, with linear interpolation.
    pub fn read(&self, d: f32) -> f32 {
        let d = d.clamp(0.0, (self.mask - 1) as f32);
        let i = d as usize;
        let f = d - i as f32;
        let a = self.buf[self.pos.wrapping_sub(i) & self.mask];
        let b = self.buf[self.pos.wrapping_sub(i + 1) & self.mask];
        a + (b - a) * f
    }

    /// Like [`read`](Self::read), with a smooth curve through four samples instead of a straight
    /// line between two: keeps the highs when audio is replayed at another speed.
    pub fn read_smooth(&self, d: f32) -> f32 {
        let d = d.clamp(1.0, (self.mask - 3) as f32);
        let i = d as usize;
        let t = d - i as f32;
        let at = |k: usize| self.buf[self.pos.wrapping_sub(k) & self.mask];
        // newer samples have smaller delays, so the curve runs from i+2 (oldest) to i-1
        crate::audio::mic::hermite(at(i + 2), at(i + 1), at(i), at(i - 1), 1.0 - t)
    }

    pub fn clear(&mut self) {
        self.buf.fill(0.0);
    }
}

/// Changes pitch without changing speed: two read heads sweep through a short delay line at the
/// new speed, and each fades out while it jumps back (a "rotating tape head" shifter). When a
/// head jumps, it lands where the audio lines up best with the other head, so the crossfade
/// doesn't warble. Low latency, which matters more than polish for a live voice.
pub struct PitchShifter {
    line: DelayLine,
    /// Each head's delay in samples, between `min` and `min + window`.
    heads: [f32; 2],
    window: f32,
    min: f32,
    search: usize,
    /// The heads need placing (after a reset), once the direction is known.
    fresh: bool,
}

/// Samples compared when lining a head up.
const MATCH_LEN: usize = 384;

impl PitchShifter {
    pub fn new(sr: f32) -> Self {
        let window = (0.05 * sr).round();
        let search = (0.005 * sr) as usize;
        let min = search as f32 + 2.0;
        let line = DelayLine::new((min + window) as usize + search + MATCH_LEN + 8);
        Self { line, heads: [min + 0.5 * window, min + window], window, min, search, fresh: true }
    }

    /// Remembers audio without playing it, so the heads line up straight away when it starts.
    pub fn feed(&mut self, x: f32) {
        self.line.push(x);
    }

    /// `ratio` 2.0 is an octave up, 0.5 an octave down.
    pub fn process(&mut self, x: f32, ratio: f32) -> f32 {
        self.line.push(x);
        let step = 1.0 - ratio;
        let (lo, hi) = (self.min, self.min + self.window);
        if self.fresh {
            // one head in the middle, the other silent at the end it moves away from
            self.fresh = false;
            self.heads[0] = lo + 0.5 * self.window;
            let half = if step >= 0.0 { -0.5 } else { 0.5 };
            self.heads[1] = self.line_up(self.heads[0] + half * self.window, self.heads[0]);
        }
        for i in 0..2 {
            let d = self.heads[i] + step;
            // A head jumps when it runs off the far end of the window (where it is silent),
            // and may land up to `search` outside the near end while it lines up.
            // It aims for half a window from the other head, so the two never drift together.
            let other = self.heads[1 - i];
            let jump = if step > 0.0 && d > hi {
                Some(other - 0.5 * self.window)
            } else if step < 0.0 && d < lo {
                Some(other + 0.5 * self.window)
            } else {
                None
            };
            self.heads[i] = match jump {
                Some(target) => self.line_up(target, other),
                None => d,
            };
        }
        let gain = |d: f32| (PI * ((d - lo) / self.window).clamp(0.0, 1.0)).sin().powi(2);
        let (ga, gb) = (gain(self.heads[0]), gain(self.heads[1]));
        let sum = (ga + gb).max(0.25);
        (ga * self.line.read(self.heads[0]) + gb * self.line.read(self.heads[1])) / sum
    }

    /// The delay near `target` whose audio best matches the audio at `other`.
    fn line_up(&self, target: f32, other: f32) -> f32 {
        let other = other.round() as usize;
        let corr = |c: usize| {
            let (mut dot, mut energy) = (0.0, 1e-9);
            for k in (0..MATCH_LEN).step_by(2) {
                let a = self.line.tap(c + k);
                dot += a * self.line.tap(other + k);
                energy += a * a;
            }
            dot / energy.sqrt()
        };
        let centre = target.round() as isize;
        let s = self.search as isize;
        let lowest = 2isize;
        let mut best = (centre.max(lowest), f32::MIN);
        for c in (centre - s..=centre + s).step_by(2) {
            if c < lowest {
                continue;
            }
            let score = corr(c as usize);
            if score > best.1 {
                best = (c, score);
            }
        }
        for c in [best.0 - 1, best.0 + 1] {
            if c >= lowest && corr(c as usize) > best.1 {
                best = (c, corr(c as usize));
            }
        }
        best.0 as f32 + (target - target.round())
    }

    /// Starts again from the current position. The audio it remembers stays: it is the mic's
    /// recent past (see [`feed`](Self::feed)), which is what lines the heads up.
    pub fn clear(&mut self) {
        self.fresh = true;
    }
}

/// A delay whose length wobbles: vibrato on its own, chorus or flanger mixed with the dry voice.
pub struct ModDelay {
    line: DelayLine,
    lfo: Phase,
    last: f32,
}

impl ModDelay {
    pub fn new(max: usize) -> Self {
        Self { line: DelayLine::new(max), lfo: Phase::default(), last: 0.0 }
    }

    /// Returns only the delayed signal. Delays are in samples.
    pub fn process(&mut self, x: f32, base: f32, depth: f32, hz: f32, feedback: f32, sr: f32) -> f32 {
        self.line.push(x + feedback * self.last);
        let d = base + depth * self.lfo.sine(hz, sr);
        self.last = self.line.read(d.max(0.0));
        self.last
    }

    /// The `depth` (in samples) that makes the pitch swing by `semitones` at `hz`.
    pub fn vibrato_depth(semitones: f32, hz: f32, sr: f32) -> f32 {
        (2f32.powf(semitones / 12.0) - 1.0) / (TAU * hz / sr)
    }

    pub fn clear(&mut self) {
        self.line.clear();
        self.last = 0.0;
    }
}

/// Repeats with darker and darker copies.
pub struct Echo {
    line: DelayLine,
    tone: f32,
}

impl Echo {
    pub fn new(max: usize) -> Self {
        Self { line: DelayLine::new(max), tone: 0.0 }
    }

    /// Returns only the echoes.
    pub fn process(&mut self, x: f32, delay: usize, feedback: f32) -> f32 {
        let wet = self.line.tap(delay.max(1) - 1);
        self.tone += (wet - self.tone) * 0.35;
        self.line.push(x + self.tone * feedback);
        wet
    }

    pub fn clear(&mut self) {
        self.line.clear();
        self.tone = 0.0;
    }
}

struct Comb {
    buf: Vec<f32>,
    i: usize,
    store: f32,
}

impl Comb {
    fn process(&mut self, x: f32, feedback: f32, damp: f32) -> f32 {
        let y = self.buf[self.i];
        self.store = y * (1.0 - damp) + self.store * damp;
        self.buf[self.i] = x + self.store * feedback;
        self.i = (self.i + 1) % self.buf.len();
        y
    }
}

struct Allpass {
    buf: Vec<f32>,
    i: usize,
}

impl Allpass {
    fn process(&mut self, x: f32) -> f32 {
        let b = self.buf[self.i];
        self.buf[self.i] = x + b * 0.5;
        self.i = (self.i + 1) % self.buf.len();
        b - x
    }
}

/// A room, hall or cave: the classic Freeverb design (eight combs into four all-passes).
pub struct Reverb {
    pre: DelayLine,
    combs: Vec<Comb>,
    allpasses: Vec<Allpass>,
}

impl Reverb {
    pub fn new(sr: f32) -> Self {
        let scale = sr / 44_100.0;
        let len = |n: usize| ((n as f32 * scale) as usize).max(1);
        let combs = [1116, 1188, 1277, 1356, 1422, 1491, 1557, 1617]
            .into_iter()
            .map(|n| Comb { buf: vec![0.0; len(n)], i: 0, store: 0.0 })
            .collect();
        let allpasses = [556, 441, 341, 225].into_iter().map(|n| Allpass { buf: vec![0.0; len(n)], i: 0 }).collect();
        Self { pre: DelayLine::new((0.1 * sr) as usize), combs, allpasses }
    }

    /// Returns only the reverb. `size` and `damp` are 0..1; `predelay` is in samples.
    pub fn process(&mut self, x: f32, size: f32, damp: f32, predelay: usize) -> f32 {
        self.pre.push(x);
        let input = self.pre.tap(predelay) * 0.015;
        let feedback = 0.7 + 0.28 * size.clamp(0.0, 1.0);
        let damp = damp.clamp(0.0, 0.95);
        let mut y: f32 = self.combs.iter_mut().map(|c| c.process(input, feedback, damp)).sum();
        for a in &mut self.allpasses {
            y = a.process(y);
        }
        y * 3.0
    }

    pub fn clear(&mut self) {
        self.pre.clear();
        for c in &mut self.combs {
            c.buf.fill(0.0);
            c.store = 0.0;
        }
        for a in &mut self.allpasses {
            a.buf.fill(0.0);
        }
    }
}

/// Fewer bits and a lower sample rate: the sound of old consoles.
#[derive(Default)]
pub struct Crusher {
    hold: f32,
    count: f32,
}

impl Crusher {
    /// `bits` below 1 leaves the resolution alone; `every` 1 keeps the sample rate.
    pub fn process(&mut self, x: f32, bits: f32, every: f32) -> f32 {
        self.count += 1.0;
        if self.count >= every {
            self.count -= every;
            self.hold = if bits >= 1.0 {
                let steps = 2f32.powf(bits - 1.0);
                (x * steps).round() / steps
            } else {
                x
            };
        }
        self.hold
    }
}

/// Soft clipping that gets harsher with `amount` (0..1) without getting much louder.
pub fn drive(x: f32, amount: f32) -> f32 {
    if amount <= 0.0 {
        return x;
    }
    let g = 10f32.powf(amount.min(1.0) * 1.5); // up to +30 dB into the clipper
    (g * x).tanh() / g.sqrt()
}

/// Follows a signal's level: rises quickly, falls slowly.
pub struct Envelope {
    level: f32,
    attack: f32,
    release: f32,
}

impl Envelope {
    pub fn new(sr: f32, attack_ms: f32, release_ms: f32) -> Self {
        let coef = |ms: f32| (-1.0 / (ms * 0.001 * sr)).exp();
        Self { level: 0.0, attack: coef(attack_ms), release: coef(release_ms) }
    }

    pub fn process(&mut self, x: f32) -> f32 {
        let a = x.abs();
        let c = if a > self.level { self.attack } else { self.release };
        self.level = a + (self.level - a) * c;
        self.level
    }

    pub fn clear(&mut self) {
        self.level = 0.0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SR: f32 = 48_000.0;

    fn sine(hz: f32, n: usize) -> Vec<f32> {
        (0..n).map(|i| (TAU * hz * i as f32 / SR).sin() * 0.5).collect()
    }

    fn rms(x: &[f32]) -> f32 {
        (x.iter().map(|s| s * s).sum::<f32>() / x.len() as f32).sqrt()
    }

    /// The strongest frequency, by correlating with sines (a tiny DFT around the guess).
    fn frequency(x: &[f32], guess: f32) -> f32 {
        let power = |hz: f32| {
            let (mut re, mut im) = (0.0f64, 0.0f64);
            for (i, &s) in x.iter().enumerate() {
                let w = f64::from(TAU * hz * i as f32 / SR);
                re += f64::from(s) * w.cos();
                im += f64::from(s) * w.sin();
            }
            re * re + im * im
        };
        let mut best = (guess, 0.0);
        let mut hz = guess * 0.8;
        while hz < guess * 1.25 {
            let p = power(hz);
            if p > best.1 {
                best = (hz, p);
            }
            hz += guess * 0.002;
        }
        best.0
    }

    #[test]
    fn filters_pass_and_block_what_they_should() {
        let gain = |mut f: Biquad, hz: f32| {
            let y: Vec<f32> = sine(hz, 48_000).into_iter().map(|s| f.process(s)).collect();
            rms(&y[24_000..]) / rms(&sine(hz, 48_000)[24_000..])
        };
        assert!(gain(Biquad::lowpass(SR, 1000.0, 0.707), 100.0) > 0.95);
        assert!(gain(Biquad::lowpass(SR, 1000.0, 0.707), 8000.0) < 0.05);
        assert!(gain(Biquad::highpass(SR, 1000.0, 0.707), 100.0) < 0.05);
        assert!(gain(Biquad::highpass(SR, 1000.0, 0.707), 8000.0) > 0.95);
        let boost = gain(Biquad::peaking(SR, 1000.0, 1.0, 6.0), 1000.0);
        assert!((boost - 2.0).abs() < 0.1, "{boost}");
        let shelf = gain(Biquad::low_shelf(SR, 300.0, 6.0), 50.0);
        assert!((shelf - 2.0).abs() < 0.1, "{shelf}");
        let shelf = gain(Biquad::high_shelf(SR, 3000.0, -6.0), 12_000.0);
        assert!((shelf - 0.5).abs() < 0.05, "{shelf}");
    }

    #[test]
    fn the_pitch_shifter_moves_a_tone_by_the_right_interval() {
        for (semitones, input) in [(12.0f32, 220.0f32), (-12.0, 440.0), (7.0, 300.0), (-5.0, 300.0)] {
            let ratio = 2f32.powf(semitones / 12.0);
            let mut ps = PitchShifter::new(SR);
            let y: Vec<f32> = sine(input, 96_000).into_iter().map(|s| ps.process(s, ratio)).collect();
            let want = input * ratio;
            let got = frequency(&y[8_000..32_000], want);
            assert!((got / want - 1.0).abs() < 0.01, "{semitones}: wanted {want} Hz, got {got} Hz");
            // a well-lined-up crossfade keeps the level steady (no warble)
            let blocks: Vec<f32> = y[8_000..].chunks(480).map(rms).collect();
            let (lo, hi) = blocks.iter().fold((f32::MAX, 0.0f32), |(a, b), &r| (a.min(r), b.max(r)));
            assert!(lo > 0.25 && hi < 0.45, "{semitones}: level swings {lo}..{hi}");
        }
    }

    #[test]
    fn vibrato_depth_gives_the_asked_for_swing() {
        let d = ModDelay::vibrato_depth(1.0, 5.0, SR);
        // the delay's slope at its steepest is the speed change
        let slope = d * TAU * 5.0 / SR;
        assert!((1.0 + slope - 2f32.powf(1.0 / 12.0)).abs() < 1e-4);
    }

    #[test]
    fn reverb_and_echo_decay_and_stay_finite() {
        let mut rv = Reverb::new(SR);
        let mut echo = Echo::new(48_000);
        let mut tail = Vec::new();
        for i in 0..(SR as usize * 6) {
            let x = if i < 4800 { (i as f32 * 0.37).sin() * 0.5 } else { 0.0 };
            let y = rv.process(x, 0.9, 0.3, 0) + echo.process(x, 14_400, 0.6);
            assert!(y.is_finite() && y.abs() < 4.0);
            tail.push(y);
        }
        assert!(rms(&tail[4800..9600]) > 0.01, "there is a tail");
        assert!(rms(&tail[tail.len() - 4800..]) < 0.002, "and it dies away");
    }

    #[test]
    fn echo_repeats_after_the_delay() {
        let mut echo = Echo::new(1000);
        let mut out = Vec::new();
        for i in 0..400 {
            out.push(echo.process(if i == 0 { 1.0 } else { 0.0 }, 100, 0.0));
        }
        let first = out.iter().position(|s| s.abs() > 0.5).unwrap();
        assert_eq!(first, 100);
    }

    #[test]
    fn the_crusher_quantises() {
        let mut c = Crusher::default();
        let y = c.process(0.3, 2.0, 1.0);
        assert!((y - 0.5).abs() < 1e-6, "{y}");
        assert!((c.process(0.3, 0.0, 1.0) - 0.3).abs() < 1e-6);
    }

    #[test]
    fn drive_saturates_without_blowing_up() {
        for a in [0.0, 0.3, 1.0] {
            for x in [-1.0, -0.2, 0.0, 0.05, 0.9] {
                let y = drive(x, a);
                assert!(y.abs() <= 1.0 + 1e-6 && y.signum() == x.signum() || x == 0.0);
            }
        }
    }
}
