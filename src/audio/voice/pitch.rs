//! Pitch and "size" as two separate things.
//!
//! A voice has a pitch (how fast the vocal cords buzz) and formants (the resonances of the throat
//! and mouth, which say how big the speaker is). Speeding audio up moves both together, which is
//! the chipmunk sound. Here they are moved apart:
//!
//! * [`PitchTracker`] listens to the mic and works out the length of one cycle of the voice.
//! * [`Grains`] cuts the voice into overlapping two-cycle grains and lays them down again closer
//!   together or further apart (the pitch), each one played faster or slower (the formants). This
//!   is the classic pitch-synchronous overlap-add method.
//! * [`Tuner`] decides what pitch should come out: shifted, flattened to a monotone, snapped to
//!   the notes of a scale (the "auto-tune" sound), wandering, or cracking like a teenager's.

use std::f32::consts::TAU;

use super::dsp::{Biquad, DelayLine, Noise};

/// The tracker listens at a quarter of the sample rate: plenty for a voice's pitch.
const DEC: usize = 4;
/// Decimated samples analysed at a time (33 ms at 48 kHz) and between analyses (8 ms).
const WINDOW: usize = 400;
const HOP: usize = 96;
/// The pitch range looked for, in Hz.
const LOWEST: f32 = 62.0;
const HIGHEST: f32 = 520.0;

/// Works out the pitch of a voice with the normalised square difference function (`McLeod`'s
/// "smarter way to find pitch"): robust against the octave mistakes plain autocorrelation makes.
pub struct PitchTracker {
    highpass: Biquad,
    lowpass: [Biquad; 2],
    phase: usize,
    ring: Vec<f32>,
    pos: usize,
    since: usize,
    frame: Vec<f32>,
    nsdf: Vec<f32>,
    min_lag: usize,
    max_lag: usize,
    period: f32,
    clarity: f32,
}

impl PitchTracker {
    pub fn new(sr: f32) -> Self {
        let dsr = sr / DEC as f32;
        let min_lag = ((dsr / HIGHEST) as usize).max(4);
        let max_lag = ((dsr / LOWEST) as usize).min(WINDOW / 2);
        Self {
            highpass: Biquad::highpass(sr, 55.0, 0.707),
            lowpass: [Biquad::lowpass(sr, 1100.0, 0.54), Biquad::lowpass(sr, 1100.0, 1.31)],
            phase: 0,
            ring: vec![0.0; WINDOW],
            pos: 0,
            since: 0,
            frame: vec![0.0; WINDOW],
            nsdf: vec![0.0; max_lag + 2],
            min_lag,
            max_lag,
            period: 0.0,
            clarity: 0.0,
        }
    }

    /// Samples in one cycle of the voice right now, or 0 when there is no clear pitch
    /// (silence, breath, "s" and "f" sounds).
    pub fn period(&self) -> f32 {
        self.period
    }

    pub fn feed(&mut self, x: f32) {
        let mut y = self.highpass.process(x);
        for f in &mut self.lowpass {
            y = f.process(y);
        }
        self.phase += 1;
        if self.phase < DEC {
            return;
        }
        self.phase = 0;
        self.ring[self.pos] = y;
        self.pos = (self.pos + 1) % WINDOW;
        self.since += 1;
        if self.since >= HOP {
            self.since = 0;
            self.analyse();
        }
    }

    fn analyse(&mut self) {
        for (i, f) in self.frame.iter_mut().enumerate() {
            *f = self.ring[(self.pos + i) % WINDOW];
        }
        let x = &self.frame;
        let energy = x.iter().map(|s| s * s).sum::<f32>() / WINDOW as f32;
        if energy < 4e-8 {
            (self.period, self.clarity) = (0.0, 0.0);
            return;
        }
        let (lo, hi) = (self.min_lag - 1, self.max_lag + 1);
        for lag in lo..=hi {
            let (mut acf, mut m) = (0.0f32, 1e-12f32);
            for (a, b) in x[..WINDOW - lag].iter().zip(&x[lag..]) {
                acf += a * b;
                m += a * a + b * b;
            }
            self.nsdf[lag] = 2.0 * acf / m;
        }
        let n = &self.nsdf;
        let is_peak = |lag: usize| n[lag] > n[lag - 1] && n[lag] >= n[lag + 1];
        let best = (self.min_lag..=self.max_lag).filter(|&l| is_peak(l)).map(|l| n[l]).fold(0.0f32, f32::max);
        // the first peak nearly as tall as the tallest is the true period; later ones are multiples
        let mut pick = (self.min_lag..=self.max_lag).find(|&l| is_peak(l) && n[l] >= 0.9 * best);
        // stick with the pitch we were following if it is still about as good (no octave hops)
        if let Some(chosen) = pick
            && self.period > 0.0
        {
            let prev = self.period / DEC as f32;
            let near = (self.min_lag..=self.max_lag)
                .filter(|&l| is_peak(l) && (l as f32 / prev - 1.0).abs() < 0.15)
                .max_by(|&a, &b| n[a].total_cmp(&n[b]));
            if let Some(near) = near
                && n[near] >= 0.85 * n[chosen]
            {
                pick = Some(near);
            }
        }
        let needed = if self.period > 0.0 { 0.45 } else { 0.6 };
        match pick {
            Some(lag) if n[lag] >= needed => {
                // a parabola through the peak and its neighbours finds the top between samples
                let (a, b, c) = (n[lag - 1], n[lag], n[lag + 1]);
                let denom = a - 2.0 * b + c;
                let offset = if denom.abs() > 1e-9 { (0.5 * (a - c) / denom).clamp(-0.5, 0.5) } else { 0.0 };
                let period = (lag as f32 + offset) * DEC as f32;
                let steady = self.period > 0.0 && (period / self.period - 1.0).abs() < 0.12;
                self.period = if steady { f32::midpoint(self.period, period) } else { period };
                self.clarity = b;
            }
            _ => (self.period, self.clarity) = (0.0, 0.0),
        }
    }

    pub fn clear(&mut self) {
        self.ring.fill(0.0);
        self.since = 0;
        self.period = 0.0;
        self.clarity = 0.0;
        self.highpass = self.highpass.cleared();
        for f in &mut self.lowpass {
            *f = f.cleared();
        }
    }
}

const HANN_SIZE: usize = 2048;
/// Grains are laid into this ring; it must hold the longest grain.
const OUT_SIZE: usize = 8192;
/// The grain length used when the voice has no pitch.
const NOISE_PERIOD: f32 = 256.0;

/// Moves pitch and formants separately (see the module notes).
pub struct Grains {
    line: DelayLine,
    /// Samples pushed so far.
    written: f64,
    /// Where in the input the last grain was centred.
    mark: f64,
    out: Vec<f32>,
    out_pos: usize,
    until: f32,
    hann: Vec<f32>,
    rng: Noise,
}

impl Grains {
    pub fn new() -> Self {
        let hann = (0..=HANN_SIZE).map(|i| 0.5 - 0.5 * (TAU * i as f32 / HANN_SIZE as f32).cos()).collect();
        Self {
            line: DelayLine::new(8192),
            written: 0.0,
            mark: 0.0,
            out: vec![0.0; OUT_SIZE],
            out_pos: 0,
            until: 0.0,
            hann,
            rng: Noise::new(0x9e37_79b9),
        }
    }

    /// Remembers audio without playing it, so the first grains after a switch have something real.
    pub fn feed(&mut self, x: f32) {
        self.line.push(x);
        self.written += 1.0;
    }

    /// `period` is the voice's cycle length from the tracker (0 = no pitch). `pitch` 2.0 is an
    /// octave up; `formant` 2.0 makes the speaker sound half the size.
    pub fn process(&mut self, x: f32, period: f32, pitch: f32, formant: f32) -> f32 {
        self.feed(x);
        self.until -= 1.0;
        if self.until <= 0.0 {
            let spacing = self.grain(period, pitch.clamp(0.25, 4.0), formant.clamp(0.4, 2.5));
            self.until += spacing.max(12.0);
            if self.until <= 0.0 {
                self.until = spacing.max(12.0);
            }
        }
        let y = self.out[self.out_pos];
        self.out[self.out_pos] = 0.0;
        self.out_pos = (self.out_pos + 1) % OUT_SIZE;
        y
    }

    /// Lays down one grain and returns how long to wait before the next.
    fn grain(&mut self, period: f32, pitch: f32, formant: f32) -> f32 {
        let voiced = period > 0.0;
        let t_in = if voiced { period.clamp(40.0, 900.0) } else { NOISE_PERIOD };
        // the grain reads one cycle either side of its centre, so the centre must be that old
        let limit = self.written - 1.0 - f64::from(t_in) - 2.0;
        if voiced {
            // step forward whole cycles, so every grain is cut at the same point in the cycle
            if self.mark > limit || self.mark < limit - 4.0 * f64::from(t_in) {
                self.mark = limit;
            }
            while self.mark + f64::from(t_in) <= limit {
                self.mark += f64::from(t_in);
            }
        } else {
            // no pitch: scatter the grains so the noise doesn't pick up a buzz of its own
            self.mark = limit - f64::from(f32::midpoint(1.0, self.rng.sample()) * 0.5 * t_in);
        }
        let len = ((2.0 * t_in / formant) as usize).clamp(16, OUT_SIZE - 1);
        let spacing = if voiced { t_in / pitch } else { 0.5 * len as f32 };
        // overlapping more grains adds up louder; even it out roughly (the level match does the rest)
        let gain = (2.0 * spacing / len as f32).sqrt().clamp(0.4, 1.6);
        let newest = self.written - 1.0;
        let centre = 0.5 * len as f32;
        let window_step = HANN_SIZE as f32 / len as f32;
        for i in 0..len {
            let src = self.mark + f64::from((i as f32 - centre) * formant);
            let delay = (newest - src) as f32;
            let w = self.hann[(i as f32 * window_step) as usize];
            let j = (self.out_pos + i) % OUT_SIZE;
            self.out[j] += w * gain * self.line.read_smooth(delay);
        }
        spacing
    }

    pub fn clear(&mut self) {
        self.out.fill(0.0);
        self.until = 0.0;
        self.mark = self.written;
    }
}

/// Twelve bits, one per note of the octave starting at C: the notes auto-tune may land on.
pub mod scale {
    pub const OFF: u16 = 0;
    pub const CHROMATIC: u16 = 0xFFF;
    /// C major: the plain "sung" sound.
    pub const MAJOR: u16 = 0b1010_1011_0101;
    /// A minor pentatonic: fewer notes, so bigger and more obvious jumps.
    pub const PENTATONIC: u16 = 0b0010_1001_0101;
    /// Only C and G: a voice that can sing two notes.
    pub const FIFTHS: u16 = 0b0000_1000_0001;
    /// Whole tones: dreamlike and slightly wrong.
    pub const WHOLE_TONE: u16 = 0b0101_0101_0101;
}

/// What the pitch should do.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Contour {
    /// Semitones up or down.
    pub pitch: f32,
    /// How much the pitch moves as you speak: 1 as you said it, 0 a flat monotone, 2 twice as
    /// expressive, negative upside down (questions fall, statements rise).
    pub intonation: f32,
    /// A fixed pitch to speak around instead of your own (0 = your own).
    pub centre_hz: f32,
    /// Notes the pitch snaps to (see [`scale`]); 0 leaves it free.
    pub scale: u16,
    /// How often the voice cracks into a squeak, 0..1.
    pub crack: f32,
    /// A slow drunken wander, in semitones either way.
    pub drift: f32,
}

pub struct Tuner {
    /// log2 of the speaker's usual pitch in Hz.
    usual: f32,
    note: f32,
    crack_left: f32,
    crack_semis: f32,
    was_voiced: bool,
    drift: f32,
    drift_goal: f32,
    drift_left: f32,
    rng: Noise,
    ratio: f32,
    out_hz: f32,
}

impl Tuner {
    pub fn new() -> Self {
        Self {
            usual: 140f32.log2(),
            note: f32::NAN,
            crack_left: 0.0,
            crack_semis: 0.0,
            was_voiced: false,
            drift: 0.0,
            drift_goal: 0.0,
            drift_left: 0.0,
            rng: Noise::new(0x0bad_cafe),
            ratio: 1.0,
            out_hz: 0.0,
        }
    }

    /// The pitch ratio to apply right now.
    pub fn ratio(&self) -> f32 {
        self.ratio
    }

    /// The pitch being produced, in Hz (0 while there is none).
    pub fn out_hz(&self) -> f32 {
        self.out_hz
    }

    /// Call every `elapsed` samples with the tracker's latest period.
    pub fn update(&mut self, c: &Contour, period: f32, sr: f32, elapsed: f32) {
        let dt = elapsed / sr;
        // the wander: every second or so, head for a new random offset
        if c.drift > 0.0 {
            self.drift_left -= dt;
            if self.drift_left <= 0.0 {
                self.drift_left = 0.5 + 0.9 * (0.5 + 0.5 * self.rng.sample());
                self.drift_goal = self.rng.sample();
            }
            self.drift += (self.drift_goal - self.drift) * (dt / 0.35).min(1.0);
        } else {
            self.drift = 0.0;
        }
        let voiced = period > 0.0;
        if c.crack > 0.0 {
            self.crack_left -= dt;
            // cracks start at the beginning of a word, or sometimes in the middle of one
            let chance = if voiced && !self.was_voiced { 0.35 * c.crack } else { 0.9 * c.crack * dt };
            if voiced && self.crack_left < -0.25 && 0.5 + 0.5 * self.rng.sample() < chance {
                self.crack_left = 0.08 + 0.22 * (0.5 + 0.5 * self.rng.sample());
                self.crack_semis = 7.0 + 7.0 * (0.5 + 0.5 * self.rng.sample());
            }
        } else {
            self.crack_left = 0.0;
        }
        self.was_voiced = voiced;
        let extra = c.drift * self.drift + if self.crack_left > 0.0 { self.crack_semis } else { 0.0 };
        if !voiced {
            self.ratio = 2f32.powf((c.pitch + extra) / 12.0);
            self.out_hz = 0.0;
            self.note = f32::NAN;
            return;
        }
        let heard = (sr / period).log2();
        let centre = if c.centre_hz > 0.0 {
            c.centre_hz.log2()
        } else {
            self.usual += (heard - self.usual) * (dt / 1.5).min(1.0);
            self.usual
        };
        let mut wanted = centre + (heard - centre) * c.intonation + (c.pitch + extra) / 12.0;
        if c.scale != 0 {
            // as a note number: 69 is the A at 440 Hz, and each whole number is a semitone
            let note = 69.0 + 12.0 * (wanted - 440f32.log2());
            // stay on the note we're on until the voice is clearly nearer another
            if self.note.is_nan() || (note - self.note).abs() > 0.65 || !allowed(c.scale, self.note) {
                self.note = nearest_note(c.scale, note);
            }
            wanted = 440f32.log2() + (self.note - 69.0) / 12.0;
        } else {
            self.note = f32::NAN;
        }
        self.ratio = 2f32.powf(wanted - heard).clamp(0.25, 4.0);
        self.out_hz = 2f32.powf(heard) * self.ratio;
    }

    pub fn clear(&mut self) {
        self.note = f32::NAN;
        self.crack_left = 0.0;
        self.was_voiced = false;
        self.ratio = 1.0;
        self.out_hz = 0.0;
    }
}

fn allowed(scale: u16, note: f32) -> bool {
    let class = (note.round() as i32).rem_euclid(12);
    scale & (1 << class) != 0
}

/// The closest note number the scale allows.
fn nearest_note(scale: u16, note: f32) -> f32 {
    let base = note.round() as i32;
    (0..=6)
        .flat_map(|d| [base - d, base + d])
        .filter(|n| scale & (1 << n.rem_euclid(12)) != 0)
        .min_by(|a, b| (*a as f32 - note).abs().total_cmp(&(*b as f32 - note).abs()))
        .map_or(note.round(), |n| n as f32)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SR: f32 = 48_000.0;

    /// A vowel: a buzz at `f0(t)` through one resonance at `formant` Hz.
    fn vowel(seconds: f32, f0: impl Fn(f32) -> f32, formant: f32) -> Vec<f32> {
        let mut resonance = Biquad::peaking(SR, formant, 4.0, 18.0);
        let mut phase = 0.0f32;
        (0..(seconds * SR) as usize)
            .map(|i| {
                let t = i as f32 / SR;
                phase = (phase + f0(t) / SR).fract();
                // a narrow pulse each cycle, like vocal cords closing
                let pulse = if phase < 0.08 { 1.0 - phase / 0.08 } else { 0.0 };
                resonance.process(pulse - 0.04) * 0.1
            })
            .collect()
    }

    fn track(x: &[f32]) -> Vec<f32> {
        let mut t = PitchTracker::new(SR);
        x.iter()
            .map(|&s| {
                t.feed(s);
                t.period()
            })
            .collect()
    }

    /// The pitch of `x` in Hz, by autocorrelation over 60..900 Hz.
    fn pitch_of(x: &[f32]) -> f32 {
        let score = |lag: usize| {
            let (mut acf, mut m) = (0.0f32, 1e-9f32);
            for (a, b) in x.iter().zip(&x[lag..]) {
                acf += a * b;
                m += a * a + b * b;
            }
            2.0 * acf / m
        };
        let scores: Vec<f32> = (0..=800).map(|l| if l < 53 { 0.0 } else { score(l) }).collect();
        let best = scores.iter().copied().fold(0.0, f32::max);
        let lag =
            (54..800).find(|&l| scores[l] > scores[l - 1] && scores[l] >= scores[l + 1] && scores[l] > 0.9 * best);
        lag.map_or(0.0, |l| SR / l as f32)
    }

    /// The level of `x` around `hz`.
    fn band(x: &[f32], hz: f32) -> f32 {
        let mut f = [Biquad::peaking(SR, hz, 6.0, 30.0), Biquad::peaking(SR, hz, 6.0, 30.0)];
        let y: Vec<f32> = x
            .iter()
            .map(|&s| {
                let first = f[0].process(s);
                f[1].process(first)
            })
            .collect();
        (y.iter().map(|s| s * s).sum::<f32>() / y.len() as f32).sqrt()
    }

    #[test]
    fn the_tracker_finds_the_pitch_of_a_voice() {
        for hz in [85.0f32, 140.0, 220.0, 330.0] {
            let periods = track(&vowel(0.5, |_| hz, 700.0));
            let got = periods[12_000..].iter().sum::<f32>() / (periods.len() - 12_000) as f32;
            let want = SR / hz;
            assert!((got / want - 1.0).abs() < 0.01, "{hz} Hz: wanted {want} samples, got {got}");
        }
    }

    #[test]
    fn the_tracker_follows_a_glide_and_ignores_noise() {
        let periods = track(&vowel(1.0, |t| 120.0 + 80.0 * t, 900.0));
        let at = |t: f32| SR / periods[(t * SR) as usize];
        assert!((at(0.5) - 160.0).abs() < 8.0, "{}", at(0.5));
        assert!((at(0.95) - 196.0).abs() < 8.0, "{}", at(0.95));
        let mut noise = Noise::new(7);
        let hiss: Vec<f32> = (0..24_000).map(|_| noise.sample() * 0.1).collect();
        let unvoiced = track(&hiss).iter().filter(|&&p| p == 0.0).count();
        assert!(unvoiced > 23_000, "noise has no pitch ({unvoiced} of 24000 samples agreed)");
        assert!(track(&vec![0.0; 9_600]).iter().all(|&p| p == 0.0), "nor does silence");
    }

    fn shift(input: &[f32], pitch: f32, formant: f32) -> Vec<f32> {
        let mut tracker = PitchTracker::new(SR);
        let mut grains = Grains::new();
        input
            .iter()
            .map(|&x| {
                tracker.feed(x);
                grains.process(x, tracker.period(), pitch, formant)
            })
            .collect()
    }

    #[test]
    fn pitch_moves_while_the_formant_stays() {
        let input = vowel(1.0, |_| 130.0, 1000.0);
        for (pitch, want) in [(1.5f32, 195.0f32), (0.75, 97.5), (2.0, 260.0)] {
            let out = shift(&input, pitch, 1.0);
            let steady = &out[24_000..];
            let got = pitch_of(steady);
            assert!((got / want - 1.0).abs() < 0.03, "x{pitch}: wanted {want} Hz, got {got}");
            // the resonance is still at 1 kHz, not dragged along with the pitch
            let (stays, moved) = (band(steady, 1000.0), band(steady, 1000.0 * pitch));
            assert!(stays > 1.5 * moved, "x{pitch}: 1 kHz {stays}, {} Hz {moved}", 1000.0 * pitch);
        }
    }

    #[test]
    fn the_formant_moves_while_the_pitch_stays() {
        let input = vowel(1.0, |_| 130.0, 1000.0);
        for formant in [1.4f32, 0.7] {
            let out = shift(&input, 1.0, formant);
            let steady = &out[24_000..];
            let got = pitch_of(steady);
            assert!((got / 130.0 - 1.0).abs() < 0.03, "formant x{formant}: pitch became {got}");
            let (old, new) = (band(steady, 1000.0), band(steady, 1000.0 * formant));
            assert!(new > 1.5 * old, "formant x{formant}: {} Hz {new}, 1 kHz {old}", 1000.0 * formant);
        }
    }

    #[test]
    fn unchanged_settings_give_the_voice_back_at_the_same_level() {
        let input = vowel(1.0, |t| 110.0 + 30.0 * (t * 4.0).sin(), 800.0);
        let out = shift(&input, 1.0, 1.0);
        let rms = |x: &[f32]| (x.iter().map(|s| s * s).sum::<f32>() / x.len() as f32).sqrt();
        let ratio = rms(&out[24_000..]) / rms(&input[24_000..]);
        assert!((0.8..1.25).contains(&ratio), "{ratio}");
        assert!(out.iter().all(|s| s.is_finite()));
    }

    #[test]
    fn the_tuner_flattens_snaps_and_shifts() {
        let flat = Contour { pitch: 0.0, intonation: 1.0, centre_hz: 0.0, scale: scale::OFF, crack: 0.0, drift: 0.0 };
        let mut t = Tuner::new();
        t.update(&Contour { pitch: 12.0, ..flat }, SR / 150.0, SR, 64.0);
        assert!((t.ratio() - 2.0).abs() < 1e-3);
        assert!((t.out_hz() - 300.0).abs() < 0.5);
        // a monotone at 100 Hz, whatever comes in
        for hz in [90.0, 150.0, 240.0] {
            t.update(&Contour { intonation: 0.0, centre_hz: 100.0, ..flat }, SR / hz, SR, 64.0);
            assert!((t.out_hz() - 100.0).abs() < 0.5, "{hz} -> {}", t.out_hz());
        }
        // snapped to C major: 450 Hz is nearest the A at 440
        let mut t = Tuner::new();
        t.update(&Contour { scale: scale::MAJOR, ..flat }, SR / 450.0, SR, 64.0);
        assert!((t.out_hz() - 440.0).abs() < 0.5, "{}", t.out_hz());
        // 466 Hz (A sharp) isn't in C major; it goes to A or B
        let mut t = Tuner::new();
        t.update(&Contour { scale: scale::MAJOR, ..flat }, SR / 466.16, SR, 64.0);
        assert!((t.out_hz() - 440.0).abs() < 0.5 || (t.out_hz() - 493.88).abs() < 0.5, "{}", t.out_hz());
        // no pitch in: just the plain shift
        t.update(&Contour { pitch: -12.0, ..flat }, 0.0, SR, 64.0);
        assert!((t.ratio() - 0.5).abs() < 1e-3);
    }

    #[test]
    fn a_tuned_voice_holds_its_note() {
        let flat =
            Contour { pitch: 0.0, intonation: 1.0, centre_hz: 0.0, scale: scale::PENTATONIC, crack: 0.0, drift: 0.0 };
        let mut t = Tuner::new();
        let mut notes = Vec::new();
        // a voice wobbling a third of a semitone around 220 Hz stays on one note
        for i in 0..200 {
            let hz = 220.0 * 2f32.powf(0.33 / 12.0 * (i as f32 * 0.3).sin());
            t.update(&flat, SR / hz, SR, 64.0);
            notes.push(t.out_hz());
        }
        assert!(notes.iter().all(|&n| (n - 220.0).abs() < 0.5), "{:?}", &notes[..8]);
    }

    #[test]
    fn scales_pick_the_nearest_allowed_note() {
        assert_eq!(nearest_note(scale::CHROMATIC, 60.4), 60.0);
        assert_eq!(nearest_note(scale::MAJOR, 61.2), 62.0);
        assert_eq!(nearest_note(scale::FIFTHS, 64.0), 67.0);
        assert_eq!(nearest_note(scale::FIFTHS, 62.0), 60.0);
        assert!(allowed(scale::PENTATONIC, 69.0) && !allowed(scale::PENTATONIC, 70.0));
    }
}
