//! Effects that work on the voice's spectrum: the robot and the whisper.
//!
//! Every [`HOP`] samples the last [`N`] samples are analysed with an FFT. The robot then rebuilds
//! the sound from that spectrum with every phase set to zero, one grain per robot "period", which
//! turns any voice into a flat buzz at a fixed pitch. The whisper rebuilds it with random phases,
//! which keeps the words but removes the pitch, like breathing them.

use std::sync::Arc;

use realfft::num_complex::Complex;
use realfft::{ComplexToReal, RealFftPlanner, RealToComplex};

use super::dsp::Noise;

/// FFT size: about 21 ms at 48 kHz.
pub const N: usize = 1024;
/// Samples between analyses.
const HOP: usize = N / 4;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Mode {
    /// A buzz with this many samples between pulses.
    Robot(f32),
    Whisper,
}

pub struct Spectral {
    fft: Arc<dyn RealToComplex<f32>>,
    ifft: Arc<dyn ComplexToReal<f32>>,
    window: Vec<f32>,
    input: Vec<f32>,
    in_pos: usize,
    since: usize,
    frame: Vec<f32>,
    spectrum: Vec<Complex<f32>>,
    mags: Vec<f32>,
    synth: Vec<Complex<f32>>,
    grain: Vec<f32>,
    scratch_fwd: Vec<Complex<f32>>,
    scratch_inv: Vec<Complex<f32>>,
    out: Vec<f32>,
    out_pos: usize,
    until_pulse: f32,
    rng: Noise,
}

impl Default for Spectral {
    fn default() -> Self {
        Self::new()
    }
}

impl Spectral {
    pub fn new() -> Self {
        let mut planner = RealFftPlanner::<f32>::new();
        let fft = planner.plan_fft_forward(N);
        let ifft = planner.plan_fft_inverse(N);
        let window = (0..N).map(|i| (std::f32::consts::PI * i as f32 / N as f32).sin().powi(2)).collect();
        Self {
            scratch_fwd: fft.make_scratch_vec(),
            scratch_inv: ifft.make_scratch_vec(),
            frame: fft.make_input_vec(),
            spectrum: fft.make_output_vec(),
            synth: ifft.make_input_vec(),
            grain: ifft.make_output_vec(),
            mags: vec![0.0; N / 2 + 1],
            fft,
            ifft,
            window,
            input: vec![0.0; N],
            in_pos: 0,
            since: 0,
            out: vec![0.0; 2 * N],
            out_pos: 0,
            until_pulse: 0.0,
            rng: Noise::new(0x5eed_1234),
        }
    }

    /// The delay between a sound going in and its effect coming out.
    pub const LATENCY: usize = N;

    pub fn process(&mut self, x: f32, mode: Mode) -> f32 {
        self.input[self.in_pos] = x;
        self.in_pos = (self.in_pos + 1) % N;
        self.since += 1;
        if self.since >= HOP {
            self.since = 0;
            self.analyse();
            if mode == Mode::Whisper {
                // Hann in and out at 75 % overlap, uncorrelated grains: power gain 0.5625.
                self.grain(false, 1.0 / 0.75);
            }
        }
        if let Mode::Robot(period) = mode {
            self.until_pulse -= 1.0;
            if self.until_pulse <= 0.0 {
                self.until_pulse += period.max(16.0);
                // one pulse per period carries the frame's energy (Hann power is 0.375)
                self.grain(true, (period / (0.375 * N as f32)).sqrt());
            }
        }
        let i = self.out_pos;
        let y = self.out[i];
        self.out[i] = 0.0;
        self.out_pos = (i + 1) % self.out.len();
        y
    }

    fn analyse(&mut self) {
        for (i, f) in self.frame.iter_mut().enumerate() {
            *f = self.input[(self.in_pos + i) % N] * self.window[i];
        }
        if self.fft.process_with_scratch(&mut self.frame, &mut self.spectrum, &mut self.scratch_fwd).is_ok() {
            for (m, s) in self.mags.iter_mut().zip(&self.spectrum) {
                *m = s.norm();
            }
        }
    }

    /// Adds one grain built from the latest spectrum to the output.
    fn grain(&mut self, zero_phase: bool, scale: f32) {
        let last = self.synth.len() - 1;
        for (k, (s, &m)) in self.synth.iter_mut().zip(&self.mags).enumerate() {
            // no DC: all-positive pulses would otherwise push the whole signal off centre
            let m = if k == 0 { 0.0 } else { m };
            *s = if zero_phase || k == 0 || k == last {
                Complex::new(m, 0.0)
            } else {
                Complex::from_polar(m, self.rng.sample() * std::f32::consts::PI)
            };
        }
        if self.ifft.process_with_scratch(&mut self.synth, &mut self.grain, &mut self.scratch_inv).is_err() {
            return;
        }
        let gain = scale / N as f32; // the inverse FFT isn't normalised
        let len = self.out.len();
        for i in 0..N {
            // a zero-phase grain peaks at sample 0; centre it under the window
            let src = if zero_phase { self.grain[(i + N / 2) % N] } else { self.grain[i] };
            self.out[(self.out_pos + i) % len] += src * self.window[i] * gain;
        }
    }

    pub fn clear(&mut self) {
        self.input.fill(0.0);
        self.out.fill(0.0);
        self.mags.fill(0.0);
        self.since = 0;
        self.until_pulse = 0.0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SR: f32 = 48_000.0;

    /// A rough vowel: a 140 Hz buzz with falling harmonics.
    fn vowel(n: usize) -> Vec<f32> {
        (0..n)
            .map(|i| {
                let t = i as f32 / SR;
                (1..30).map(|h| (std::f32::consts::TAU * 140.0 * h as f32 * t).sin() / h as f32).sum::<f32>() * 0.15
            })
            .collect()
    }

    fn rms(x: &[f32]) -> f32 {
        (x.iter().map(|s| s * s).sum::<f32>() / x.len() as f32).sqrt()
    }

    /// The strongest repeat period between 2 and 20 ms, by autocorrelation.
    fn period(x: &[f32]) -> usize {
        (96..960)
            .max_by(|&a, &b| {
                let c = |lag: usize| x.iter().zip(&x[lag..]).map(|(p, q)| p * q).sum::<f32>();
                c(a).total_cmp(&c(b))
            })
            .unwrap()
    }

    #[test]
    fn the_robot_buzzes_at_its_own_pitch_at_a_similar_level() {
        let input = vowel(48_000);
        let mut s = Spectral::new();
        let period_samples = SR / 100.0; // a 100 Hz robot
        let out: Vec<f32> = input.iter().map(|&x| s.process(x, Mode::Robot(period_samples))).collect();
        let steady = &out[4_800..];
        assert_eq!(period(steady), 480, "the robot's pitch replaces the voice's 140 Hz");
        let ratio = rms(steady) / rms(&input[4_800..]);
        assert!((0.5..2.0).contains(&ratio), "level ratio {ratio}");
    }

    #[test]
    fn the_whisper_keeps_the_level_but_loses_the_pitch() {
        let input = vowel(48_000);
        let mut s = Spectral::new();
        let out: Vec<f32> = input.iter().map(|&x| s.process(x, Mode::Whisper)).collect();
        let steady = &out[4_800..];
        let ratio = rms(steady) / rms(&input[4_800..]);
        assert!((0.6..1.6).contains(&ratio), "level ratio {ratio}");
        // a voiced sound correlates strongly with itself one period later; a whisper doesn't
        let lag = 343; // 140 Hz
        let corr = |x: &[f32]| {
            let num: f32 = x.iter().zip(&x[lag..]).map(|(a, b)| a * b).sum();
            num / x.iter().map(|a| a * a).sum::<f32>()
        };
        assert!(corr(&input[4_800..]) > 0.9);
        assert!(corr(steady) < 0.5, "{}", corr(steady));
    }
}
