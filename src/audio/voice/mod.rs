//! The voice changer. It runs on the microphone's audio thread, between the mic and everything
//! it is sent to, so the game (and your headphones, if you want) hear the changed voice.
//!
//! The UI and the hotkey thread describe the voice they want as a [`VoiceParams`] and hand it over
//! through a [`Link`]; the audio thread picks it up at the start of its next block. Switching to a
//! different voice crossfades through your plain voice for a few milliseconds, so it never clicks.

mod dsp;
pub mod presets;
mod spectral;

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};

use dsp::{Biquad, Crusher, DelayLine, Echo, Envelope, ModDelay, Noise, Phase, PitchShifter, Reverb};
pub use presets::{CUSTOM, Category, PRESETS, Preset, Tweak, VoiceParams, VoiceSettings};
use spectral::{Mode, Spectral};

/// How the UI hands the wanted voice to the audio thread.
pub struct Link {
    on: AtomicBool,
    generation: AtomicU32,
    params: Mutex<VoiceParams>,
}

impl Default for Link {
    fn default() -> Self {
        Self { on: AtomicBool::new(false), generation: AtomicU32::new(0), params: Mutex::new(VoiceParams::CLEAN) }
    }
}

impl Link {
    pub fn set(&self, on: bool, params: VoiceParams) {
        if let Ok(mut p) = self.params.lock() {
            *p = params;
        }
        self.on.store(on, Ordering::Release);
        self.generation.fetch_add(1, Ordering::Release);
    }
}

/// 10 ms crossfades.
const FADE_STEP: f32 = 1.0 / 480.0;
/// Mic levels for "you are talking" and for the noise gate (opens above, closes below).
const TALKING: f32 = 0.008;
const GATE_OPEN: f32 = 0.006;
const GATE_CLOSE: f32 = 0.003;

fn ratio(semitones: f32) -> f32 {
    2f32.powf(semitones / 12.0)
}

/// Keeps every voice about as loud as your plain voice, whatever the effects do to the level.
struct LevelMatch {
    input: f32,
    output: f32,
    gain: f32,
    coef: f32,
    glide: f32,
}

impl LevelMatch {
    fn new(sr: f32) -> Self {
        Self {
            input: 0.0,
            output: 0.0,
            gain: 1.0,
            coef: 1.0 - (-1.0 / (0.4 * sr)).exp(),
            glide: 1.0 - (-1.0 / (0.25 * sr)).exp(),
        }
    }

    fn process(&mut self, dry: f32, wet: f32, talking: bool) -> f32 {
        if talking {
            self.input += (dry * dry - self.input) * self.coef;
            self.output += (wet * wet - self.output) * self.coef;
            if self.output > 1e-9 && self.input > 1e-9 {
                // -9 dB .. +12 dB
                let target = (self.input / self.output).sqrt().clamp(0.35, 4.0);
                self.gain += (target - self.gain) * self.glide;
            }
        }
        wet * self.gain
    }

    fn reset(&mut self) {
        *self = Self { input: 0.0, output: 0.0, gain: 1.0, ..*self };
    }
}

/// Everything after the mic: one sample in, one sample out, at the given rate.
pub struct VoiceChain {
    link: Arc<Link>,
    seen: u32,
    sr: f32,
    current: VoiceParams,
    pending: Option<VoiceParams>,
    on: bool,
    /// 0 = plain voice, 1 = fully changed.
    mix: f32,
    /// The effects' memory holds old audio and must be cleared before they're heard again.
    stale: bool,

    level: Envelope,
    gate: f32,
    gate_open: bool,
    hiss_level: f32,
    /// Samples since the mic was last above the talking level.
    quiet_for: usize,
    talk_time: usize,
    /// Samples since you stopped talking, for the radio "beep, kssh".
    tail: Option<usize>,
    noise: Noise,
    beep: Phase,

    vibrato: ModDelay,
    shifter: PitchShifter,
    harmonies: [PitchShifter; 2],
    robot: Spectral,
    whisper: Spectral,
    aligned_dry: DelayLine,
    ring: Phase,
    crusher: Crusher,
    highpass: [Biquad; 2],
    lowpass: [Biquad; 2],
    peak: Biquad,
    bass: Biquad,
    treble: Biquad,
    chorus: ModDelay,
    tremolo: Phase,
    echo: Echo,
    reverb: Reverb,
    /// Removes any offset from zero the effects leave behind.
    dc: (f32, f32),
    level_match: LevelMatch,
}

impl VoiceChain {
    pub fn new(link: Arc<Link>, sr: f32) -> Self {
        let mut chain = Self {
            link,
            seen: u32::MAX,
            sr,
            current: VoiceParams::CLEAN,
            pending: None,
            on: false,
            mix: 0.0,
            stale: true,
            level: Envelope::new(sr, 1.0, 120.0),
            gate: 0.0,
            gate_open: false,
            hiss_level: 0.0,
            quiet_for: usize::MAX / 2,
            talk_time: 0,
            tail: None,
            noise: Noise::new(0x00c0_ffee),
            beep: Phase::default(),
            vibrato: ModDelay::new((0.02 * sr) as usize),
            shifter: PitchShifter::new(sr),
            harmonies: [PitchShifter::new(sr), PitchShifter::new(sr)],
            robot: Spectral::default(),
            whisper: Spectral::default(),
            aligned_dry: DelayLine::new(Spectral::LATENCY + 4),
            ring: Phase::default(),
            crusher: Crusher::default(),
            highpass: [Biquad::PASS; 2],
            lowpass: [Biquad::PASS; 2],
            peak: Biquad::PASS,
            bass: Biquad::PASS,
            treble: Biquad::PASS,
            chorus: ModDelay::new((0.05 * sr) as usize),
            tremolo: Phase::default(),
            echo: Echo::new(sr as usize),
            reverb: Reverb::new(sr),
            dc: (0.0, 0.0),
            level_match: LevelMatch::new(sr),
        };
        chain.sync();
        chain
    }

    /// Picks up a newly chosen voice. Call it once per audio block.
    pub fn sync(&mut self) {
        self.on = self.link.on.load(Ordering::Acquire);
        let generation = self.link.generation.load(Ordering::Acquire);
        if generation == self.seen {
            return;
        }
        let Ok(guard) = self.link.params.try_lock() else { return }; // the UI is mid-write: next block
        let p = *guard;
        drop(guard);
        self.seen = generation;
        // Silent effects, or the same voice with a slider moved: change it in place.
        // Anything else fades out first (see `process`).
        if self.mix <= 0.0 || (p.id == self.current.id && p.layout() == self.current.layout()) {
            self.pending = None;
            self.apply(p);
        } else {
            self.pending = Some(p);
        }
    }

    fn apply(&mut self, p: VoiceParams) {
        let sr = self.sr;
        let filter = |on: bool, f: Biquad| if on { f } else { Biquad::PASS };
        let hp = filter(p.highpass > 0.0, Biquad::highpass(sr, p.highpass, 0.707));
        let lp = filter(p.lowpass > 0.0, Biquad::lowpass(sr, p.lowpass, 0.707));
        let retune = |old: &mut Biquad, new: Biquad| *old = old.retuned(new);
        retune(&mut self.highpass[0], hp);
        retune(&mut self.highpass[1], filter(p.steep, hp));
        retune(&mut self.lowpass[0], lp);
        retune(&mut self.lowpass[1], filter(p.steep, lp));
        retune(&mut self.peak, filter(p.peak_db != 0.0, Biquad::peaking(sr, p.peak_hz, p.peak_q, p.peak_db)));
        retune(&mut self.bass, filter(p.bass_db != 0.0, Biquad::low_shelf(sr, 250.0, p.bass_db)));
        retune(&mut self.treble, filter(p.treble_db != 0.0, Biquad::high_shelf(sr, 4000.0, p.treble_db)));
        self.current = p;
    }

    fn reset(&mut self) {
        self.level.clear();
        self.gate = 0.0;
        self.gate_open = false;
        self.hiss_level = 0.0;
        self.quiet_for = usize::MAX / 2;
        self.talk_time = 0;
        self.tail = None;
        self.vibrato.clear();
        self.shifter.clear();
        for h in &mut self.harmonies {
            h.clear();
        }
        self.robot.clear();
        self.whisper.clear();
        self.aligned_dry.clear();
        for f in self.highpass.iter_mut().chain(&mut self.lowpass) {
            *f = f.cleared();
        }
        for f in [&mut self.peak, &mut self.bass, &mut self.treble] {
            *f = f.cleared();
        }
        self.chorus.clear();
        self.echo.clear();
        self.reverb.clear();
        self.dc = (0.0, 0.0);
        self.level_match.reset();
        self.stale = false;
    }

    pub fn process(&mut self, x: f32) -> f32 {
        let wanted = self.on && self.pending.is_none();
        if self.mix <= 0.0 {
            if let Some(p) = self.pending.take() {
                self.apply(p);
                self.stale = true;
            }
            if !wanted {
                self.stale = true;
                // keep the pitch shifters' memory current, so they start cleanly
                self.shifter.feed(x);
                for h in &mut self.harmonies {
                    h.feed(x);
                }
                return x;
            }
            if self.stale {
                self.reset();
            }
        }
        let target = if wanted { 1.0 } else { 0.0 };
        self.mix = if self.mix < target { (self.mix + FADE_STEP).min(1.0) } else { (self.mix - FADE_STEP).max(0.0) };
        let wet = self.run(x);
        x + (wet - x) * self.mix
    }

    fn run(&mut self, x: f32) -> f32 {
        let p = self.current;
        let sr = self.sr;
        let level = self.level.process(x);
        // short gaps between words still count as talking
        self.quiet_for = if level > TALKING { 0 } else { self.quiet_for.saturating_add(1) };
        let talking = self.quiet_for < (0.3 * sr) as usize;

        let mut s = x;
        if p.gate {
            if level > GATE_OPEN {
                self.gate_open = true;
            } else if level < GATE_CLOSE {
                self.gate_open = false;
            }
            let (target, speed) = if self.gate_open { (1.0, 0.02) } else { (0.0, 0.0008) };
            self.gate += (target - self.gate) * speed;
            s *= self.gate;
        }

        if p.vibrato > 0.0 {
            let depth = ModDelay::vibrato_depth(p.vibrato, p.vibrato_hz, sr);
            s = self.vibrato.process(s, depth + 2.0, depth, p.vibrato_hz, 0.0, sr);
        }

        // pitch, plus any extra voices
        let mut v = if p.pitch == 0.0 {
            self.shifter.feed(s);
            s
        } else {
            self.shifter.process(s, ratio(p.pitch))
        };
        let mut voices = 1.0;
        for (shifter, &(semitones, level)) in self.harmonies.iter_mut().zip(&p.harmony) {
            if level > 0.0 {
                v += level * shifter.process(s, ratio(semitones));
                voices += level;
            } else {
                shifter.feed(s);
            }
        }
        if voices > 1.0 {
            v /= voices.sqrt();
        }

        if p.robot > 0.0 || p.whisper > 0.0 {
            let total = (p.robot + p.whisper).max(1.0);
            let (r, w) = (p.robot / total, p.whisper / total);
            self.aligned_dry.push(v);
            let mut out = self.aligned_dry.tap(Spectral::LATENCY) * (1.0 - r - w);
            if r > 0.0 {
                out += r * self.robot.process(v, Mode::Robot(sr / p.robot_hz.max(20.0)));
            }
            if w > 0.0 {
                out += w * self.whisper.process(v, Mode::Whisper);
            }
            v = out;
        }

        if p.ring > 0.0 {
            v *= 1.0 - p.ring + p.ring * self.ring.sine(p.ring_hz, sr);
        }
        v = dsp::drive(v, p.drive);
        if p.crush_bits >= 1.0 || p.crush_every > 1.0 {
            v = self.crusher.process(v, p.crush_bits, p.crush_every);
        }

        // radio hiss while talking, then "beep, kssh" when you stop
        if p.hiss > 0.0 {
            let target = if talking { 1.0 } else { 0.0 };
            self.hiss_level += (target - self.hiss_level) * if talking { 0.003 } else { 0.0005 };
            v += self.noise.sample() * p.hiss * 0.3 * self.hiss_level;
        }
        if p.squelch || p.beep {
            v += self.radio_tail(talking, p.beep, p.squelch);
        }

        for f in self.highpass.iter_mut().chain(&mut self.lowpass) {
            v = f.process(v);
        }
        v = self.treble.process(self.bass.process(self.peak.process(v)));

        if p.chorus > 0.0 {
            let ms = sr / 1000.0;
            let wet = self.chorus.process(
                v,
                p.chorus_ms * ms,
                p.chorus_depth_ms * ms,
                p.chorus_hz,
                p.chorus_feedback.clamp(0.0, 0.9),
                sr,
            );
            v = v * (1.0 - 0.5 * p.chorus) + wet * p.chorus;
        }
        if p.tremolo > 0.0 {
            v *= 1.0 - p.tremolo * (0.5 - 0.5 * self.tremolo.sine(p.tremolo_hz, sr));
        }
        if p.echo > 0.0 {
            let delay = (p.echo_ms * sr / 1000.0) as usize;
            v += p.echo * self.echo.process(v, delay, p.echo_feedback.clamp(0.0, 0.9));
        }
        if p.reverb > 0.0 {
            let pre = (p.predelay_ms * sr / 1000.0) as usize;
            let wet = self.reverb.process(v, p.reverb_size, p.reverb_damp, pre);
            v = v * (1.0 - 0.4 * p.reverb) + wet * p.reverb;
        }

        // DC blocker, about 20 Hz
        let (last_in, last_out) = self.dc;
        let blocked = v - last_in + 0.9974 * last_out;
        self.dc = (v, blocked);
        v = self.level_match.process(x, blocked, talking);
        // gentle safety clip above -1 dB
        if v.abs() > 0.89 {
            v = v.signum() * (0.89 + 0.11 * ((v.abs() - 0.89) / 0.11).tanh());
        }
        if v.is_finite() { v } else { 0.0 }
    }

    /// The sounds a radio makes when you let go of the button.
    fn radio_tail(&mut self, talking: bool, beep: bool, squelch: bool) -> f32 {
        let sr = self.sr;
        if talking {
            self.talk_time += 1;
            self.tail = None;
            return 0.0;
        }
        if self.talk_time > (0.25 * sr) as usize {
            self.tail = Some(0);
        }
        self.talk_time = 0;
        let Some(t) = self.tail else { return 0.0 };
        self.tail = Some(t + 1);
        let beep_len = if beep { (0.08 * sr) as usize } else { 0 };
        let squelch_len = if squelch { (0.14 * sr) as usize } else { 0 };
        if t < beep_len {
            let fade = (t.min(beep_len - t) as f32 / (0.004 * sr)).min(1.0);
            return 0.12 * fade * self.beep.sine(1400.0, sr);
        }
        let t = t - beep_len;
        if t < squelch_len {
            let decay = 1.0 - t as f32 / squelch_len as f32;
            return 0.25 * decay * decay * self.noise.sample();
        }
        self.tail = None;
        0.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SR: f32 = 48_000.0;

    /// A rough spoken vowel: a gliding buzz with falling harmonics, in syllables.
    fn speech(seconds: f32) -> Vec<f32> {
        let n = (seconds * SR) as usize;
        let mut phase = 0.0f32;
        (0..n)
            .map(|i| {
                let t = i as f32 / SR;
                let f0 = 130.0 + 25.0 * (t * 1.3).sin();
                phase += f0 / SR;
                let syllable = (std::f32::consts::PI * (t * 3.0).fract()).sin().max(0.0);
                let tone: f32 = (1..25).map(|h| (std::f32::consts::TAU * phase * h as f32).sin() / h as f32).sum();
                tone * 0.12 * syllable
            })
            .collect()
    }

    fn rms(x: &[f32]) -> f32 {
        (x.iter().map(|s| s * s).sum::<f32>() / x.len() as f32).sqrt()
    }

    fn run(chain: &mut VoiceChain, input: &[f32]) -> Vec<f32> {
        input
            .chunks(480)
            .flat_map(|block| {
                chain.sync();
                block.iter().map(|&x| chain.process(x)).collect::<Vec<_>>()
            })
            .collect()
    }

    #[test]
    fn off_means_untouched() {
        let link = Arc::new(Link::default());
        let mut chain = VoiceChain::new(link.clone(), SR);
        let input = speech(0.5);
        assert_eq!(run(&mut chain, &input), input);
        link.set(false, presets::find("demon").unwrap().params);
        assert_eq!(run(&mut chain, &input), input, "a voice chosen but switched off");
    }

    #[test]
    fn every_voice_is_safe_and_about_as_loud_as_you() {
        let input = speech(3.0);
        let reference = rms(&input[96_000..]);
        for preset in PRESETS {
            let link = Arc::new(Link::default());
            let mut chain = VoiceChain::new(link.clone(), SR);
            let params = if preset.id == CUSTOM { VoiceSettings::default().custom.params(200) } else { preset.params };
            link.set(true, params);
            let out = run(&mut chain, &input);
            assert!(out.iter().all(|s| s.is_finite() && s.abs() <= 1.0), "{}", preset.id);
            let level = rms(&out[96_000..]) / reference;
            assert!((0.7..1.4).contains(&level), "{} is {level:.2}x as loud", preset.id);
        }
    }

    #[test]
    fn no_voice_leaves_a_dc_offset() {
        let input = speech(2.0);
        for preset in PRESETS {
            let link = Arc::new(Link::default());
            let mut chain = VoiceChain::new(link.clone(), SR);
            link.set(true, preset.params);
            let out = run(&mut chain, &input);
            let mean = out[48_000..].iter().sum::<f32>() / (out.len() - 48_000) as f32;
            assert!(mean.abs() < 0.002, "{} sits at {mean}", preset.id);
        }
    }

    #[test]
    fn switching_voices_crossfades_without_clicks() {
        let link = Arc::new(Link::default());
        let mut chain = VoiceChain::new(link.clone(), SR);
        let input: Vec<f32> = (0..48_000).map(|i| (i as f32 * 0.05).sin() * 0.3).collect();
        link.set(true, presets::find("chipmunk").unwrap().params);
        let mut out = run(&mut chain, &input[..24_000]);
        link.set(true, presets::find("giant").unwrap().params);
        out.extend(run(&mut chain, &input[24_000..]));
        let worst = out.windows(2).map(|w| (w[1] - w[0]).abs()).fold(0.0, f32::max);
        // a 0.3 sine at this rate moves at most 0.015 per sample; pitch shifting can double that
        assert!(worst < 0.1, "biggest jump {worst}");
    }

    #[test]
    fn moving_a_slider_doesnt_restart_the_voice() {
        let link = Arc::new(Link::default());
        let mut chain = VoiceChain::new(link.clone(), SR);
        let mut settings = VoiceSettings { enabled: true, preset: "demon".into(), ..VoiceSettings::default() };
        link.set(true, settings.params());
        run(&mut chain, &speech(0.3));
        settings.set_tweak("demon", Tweak { pitch: 0, effects: 60 });
        link.set(true, settings.params());
        chain.sync();
        assert!(chain.pending.is_none(), "applied in place");
        assert!((chain.current.drive - settings.params().drive).abs() < 1e-6);
    }

    #[test]
    fn the_walkie_talkie_beeps_and_hisses_when_you_stop() {
        let link = Arc::new(Link::default());
        let mut chain = VoiceChain::new(link.clone(), SR);
        link.set(true, presets::find("walkie-talkie").unwrap().params);
        let mut input = speech(1.0);
        input.extend(std::iter::repeat_n(0.0, 48_000));
        let out = run(&mut chain, &input);
        let after = rms(&out[48_000 + 4_800..48_000 + 24_000]);
        let silence = rms(&out[out.len() - 4_800..]);
        assert!(after > 0.01, "beep and squelch after talking: {after}");
        assert!(silence < 0.001, "then quiet: {silence}");
    }
}
