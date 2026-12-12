//! Carries microphone audio from the input stream to the output streams: the virtual mic, and
//! the headphones when you want to hear yourself. The voice changer runs on the way.
//!
//! The devices run on separate clocks and Windows hands audio over in 10 ms blocks that arrive
//! a little early or late, more so while a game keeps the CPU busy. So each hand-off keeps a
//! small reserve of audio and, instead of ever cutting or skipping, plays a hair faster or slower
//! (a few thousandths, far too little to hear) to keep that reserve steady. If the mic does fall
//! silent for a moment the voice fades out and back in rather than clicking, and the reserve
//! grows a little so it doesn't happen again.

use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

use super::SR;
use super::voice::{Link, VoiceChain};

/// The reserve a hand-off starts with: 15 ms of mic audio.
pub const RESERVE: f32 = 720.0;
/// The reserve grows by this much each time the mic runs dry, up to [`MAX_RESERVE`].
const RESERVE_STEP: f32 = 240.0;
const MAX_RESERVE: f32 = 2880.0;
/// After this long without running dry the reserve shrinks a step again.
const CALM_FRAMES: usize = 90 * SR as usize;
/// More than this much audio waiting (beyond the reserve) means the output stalled: skip ahead.
const BACKLOG: usize = SR as usize / 5;
/// The most the playback speed is bent to follow the mic's clock.
const MAX_BEND: f32 = 0.004;
/// 2 ms fades.
const FADE_STEP: f32 = 1.0 / 96.0;

/// A smooth curve through four evenly spaced samples, read `t` (0..1) of the way from `y1` to `y2`.
pub fn hermite(y0: f32, y1: f32, y2: f32, y3: f32, t: f32) -> f32 {
    let c1 = 0.5 * (y2 - y0);
    let c2 = y0 - 2.5 * y1 + 2.0 * y2 - 0.5 * y3;
    let c3 = 0.5 * (y3 - y0) + 1.5 * (y1 - y2);
    ((c3 * t + c2) * t + c1) * t + y1
}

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
            hist: [0.0; 4],
            voice: VoiceChain::new(voice, SR as f32),
        },
        MicTap::new(cons),
        MicTap::new(cons2),
    )
}

/// The input-stream side: turns each block into 48 kHz mono, changes the voice and queues it.
pub struct MicFeed {
    prods: [rtrb::Producer<f32>; 2],
    voice: VoiceChain,
    peak: Arc<AtomicU32>,
    /// Input samples per output sample.
    step: f64,
    /// Time of the next output sample, in input samples after `hist[1]`.
    t: f64,
    /// The last four input samples, newest last.
    hist: [f32; 4],
}

impl MicFeed {
    /// `mono` is one block of microphone audio at the device's own rate.
    pub fn push(&mut self, mono: impl Iterator<Item = f32>) {
        self.voice.sync();
        let mut block_peak = 0.0f32;
        let same_rate = (self.step - 1.0).abs() < 1e-9;
        for x in mono {
            // a broken driver can hand over NaNs; one of those would poison every filter after it
            let x = if x.is_finite() { x.clamp(-4.0, 4.0) } else { 0.0 };
            block_peak = block_peak.max(x.abs());
            if same_rate {
                self.send(x);
                continue;
            }
            self.hist = [self.hist[1], self.hist[2], self.hist[3], x];
            // a smooth curve between the two middle samples
            while self.t < 1.0 {
                let [a, b, c, d] = self.hist;
                self.send(hermite(a, b, c, d, self.t as f32));
                self.t += self.step;
            }
            self.t -= 1.0;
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

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum State {
    /// Silent until the reserve has built up.
    Waiting,
    Playing,
    /// Fading out before skipping a backlog.
    Skipping,
}

/// The output-stream side.
pub struct MicTap {
    cons: rtrb::Consumer<f32>,
    state: State,
    /// The last four samples taken from the queue, newest last.
    hist: [f32; 4],
    /// How far playback is between `hist[1]` and `hist[2]`.
    frac: f32,
    /// The reserve aimed for, in samples.
    reserve: f32,
    /// The reserve actually there, smoothed over about a second.
    level: f32,
    fade: f32,
    calm: usize,
    /// How many times the mic has run dry (for the log and the tests).
    pub dropouts: u32,
}

impl MicTap {
    fn new(cons: rtrb::Consumer<f32>) -> Self {
        Self {
            cons,
            state: State::Waiting,
            hist: [0.0; 4],
            frac: 0.0,
            reserve: RESERVE,
            level: RESERVE,
            fade: 0.0,
            calm: 0,
            dropouts: 0,
        }
    }

    /// Adds the next block of mic audio to `out` (interleaved stereo), scaled by `gain`.
    pub fn read_into(&mut self, out: &mut [f32], gain: f32) {
        let frames = out.len() / 2;
        if frames == 0 {
            return;
        }
        let waiting = self.cons.slots();
        match self.state {
            State::Waiting => {
                if waiting as f32 >= frames as f32 + self.reserve {
                    self.state = State::Playing;
                    self.level = self.reserve;
                    self.hist = [0.0; 4];
                    self.frac = 0.0;
                }
            }
            State::Playing => {
                if waiting > frames + self.reserve as usize + BACKLOG {
                    self.state = State::Skipping;
                }
            }
            State::Skipping => {}
        }
        if self.state == State::Playing {
            // follow the mic's clock: a little faster when audio piles up, slower when it runs low
            let spare = waiting as f32 - frames as f32;
            self.level += (spare - self.level) * 0.02;
            self.calm += frames;
            if self.calm > CALM_FRAMES {
                self.calm = 0;
                self.reserve = (self.reserve - RESERVE_STEP).max(RESERVE);
            }
        }
        // 5 ms too much or too little in reserve bends the speed all the way
        let bend = ((self.level - self.reserve) * (MAX_BEND / 240.0)).clamp(-MAX_BEND, MAX_BEND);
        let speed = 1.0 + bend;

        for frame in out.as_chunks_mut::<2>().0 {
            let target = if self.state == State::Playing { 1.0 } else { 0.0 };
            self.fade =
                if self.fade < target { (self.fade + FADE_STEP).min(1.0) } else { (self.fade - FADE_STEP).max(target) };
            if self.state == State::Skipping && self.fade <= 0.0 {
                // the output stalled and a pile of old audio is waiting: jump to the newest
                let extra = self.cons.slots().saturating_sub(self.reserve as usize + frames);
                if let Ok(chunk) = self.cons.read_chunk(extra) {
                    chunk.commit_all();
                }
                self.state = State::Playing;
                self.level = self.reserve;
                self.hist = [0.0; 4];
            }
            if self.state == State::Playing {
                self.frac += speed;
                while self.frac >= 1.0 {
                    if let Ok(x) = self.cons.pop() {
                        self.hist = [self.hist[1], self.hist[2], self.hist[3], x];
                        self.frac -= 1.0;
                    } else {
                        // ran dry: fade out on what we have, and keep more in reserve from now on
                        self.state = State::Waiting;
                        self.dropouts += 1;
                        self.calm = 0;
                        self.reserve = (self.reserve + RESERVE_STEP).min(MAX_RESERVE);
                        self.frac = 0.999;
                        break;
                    }
                }
            }
            if self.fade > 0.0 {
                let [a, b, c, d] = self.hist;
                let s = hermite(a, b, c, d, self.frac.min(1.0)) * self.fade * gain;
                frame[0] += s;
                frame[1] += s;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(i: usize) -> f32 {
        (i as f32 * 0.03).sin() * 0.4
    }

    #[test]
    fn audio_starts_once_a_reserve_has_built_up() {
        let peak = Arc::new(AtomicU32::new(0));
        let (mut feed, mut tap, _) = channel(SR, peak.clone(), Arc::default());
        feed.push(std::iter::repeat_n(0.5, 400));
        let mut out = vec![0.0; 2 * 256];
        tap.read_into(&mut out, 1.0);
        assert!(out.iter().all(|&s| s == 0.0), "not primed yet");
        feed.push(std::iter::repeat_n(0.5, 2000));
        tap.read_into(&mut out, 2.0);
        let mut out = vec![0.0; 2 * 256];
        tap.read_into(&mut out, 2.0);
        assert!(out.iter().all(|&s| (s - 1.0).abs() < 1e-3), "{:?}", &out[..4]);
        assert!((f32::from_bits(peak.load(Ordering::Relaxed)) - 0.5).abs() < 1e-6);
    }

    /// Runs mic blocks of `mic_block` against output blocks of 480 for `seconds`, with the mic's
    /// clock running at `mic_speed` times the output's, and returns the output and the tap.
    fn run(seconds: usize, mic_block: usize, mic_speed: f64, late_every: usize) -> (Vec<f32>, MicTap) {
        let (mut feed, mut tap, _) = channel(SR, Arc::new(AtomicU32::new(0)), Arc::default());
        let mut out = Vec::new();
        let (mut sent, mut owed) = (0usize, 0.0f64);
        for block in 0..seconds * 100 {
            // the mic delivers whole blocks as its own clock reaches them
            owed += 480.0 * mic_speed;
            let late = late_every > 0 && block % late_every == late_every - 1;
            while owed >= mic_block as f64 && !late {
                feed.push((sent..sent + mic_block).map(tone));
                sent += mic_block;
                owed -= mic_block as f64;
            }
            let mut buf = vec![0.0; 2 * 480];
            tap.read_into(&mut buf, 1.0);
            out.extend(buf.as_chunks::<2>().0.iter().map(|f| f[0]));
        }
        (out, tap)
    }

    fn biggest_jump(x: &[f32]) -> f32 {
        x.windows(2).map(|w| (w[1] - w[0]).abs()).fold(0.0, f32::max)
    }

    #[test]
    fn steady_devices_never_drop_out() {
        let (out, tap) = run(20, 480, 1.0, 0);
        assert_eq!(tap.dropouts, 0);
        assert!(out[SR as usize..].iter().any(|s| s.abs() > 0.3));
        assert!(biggest_jump(&out) < 0.02, "{}", biggest_jump(&out));
    }

    #[test]
    fn a_mic_clock_that_drifts_is_followed_without_gaps_or_jumps() {
        for speed in [0.9995, 1.0005, 0.998, 1.002] {
            let (out, tap) = run(60, 480, speed, 0);
            assert_eq!(tap.dropouts, 0, "mic at {speed}");
            // a 0.4 tone at this pitch moves 0.012 a sample; a skipped or repeated chunk would jump
            assert!(biggest_jump(&out) < 0.02, "mic at {speed}: {}", biggest_jump(&out));
            let spare = tap.cons.slots() as f32;
            assert!(spare < 2.0 * MAX_RESERVE, "mic at {speed}: {spare} samples piled up");
        }
    }

    #[test]
    fn odd_block_sizes_are_fine() {
        for mic_block in [128, 441, 1024] {
            let (out, tap) = run(20, mic_block, 1.0, 0);
            assert!(tap.dropouts <= 1, "blocks of {mic_block}: {}", tap.dropouts);
            assert!(biggest_jump(&out) < 0.02);
        }
    }

    #[test]
    fn a_late_block_fades_instead_of_clicking_and_the_reserve_grows() {
        // every second, one mic block arrives 10 ms late
        let (out, tap) = run(30, 480, 1.0, 100);
        assert!(biggest_jump(&out) < 0.03, "{}", biggest_jump(&out));
        assert!(tap.dropouts <= 3, "it learns to keep more in reserve: {} dropouts", tap.dropouts);
    }

    #[test]
    fn a_backlog_after_a_stall_is_skipped() {
        let (mut feed, mut tap, _) = channel(SR, Arc::new(AtomicU32::new(0)), Arc::default());
        feed.push((0..40_000).map(tone));
        let mut out = vec![0.0; 2 * 480];
        for _ in 0..4 {
            tap.read_into(&mut out, 1.0);
        }
        assert!(tap.cons.slots() < 2 * MAX_RESERVE as usize, "{}", tap.cons.slots());
    }

    #[test]
    fn a_44k_mic_is_resampled_to_48k() {
        let (mut feed, tap, _) = channel(44_100, Arc::new(AtomicU32::new(0)), Arc::default());
        feed.push(std::iter::repeat_n(0.2, 44_100));
        let produced = tap.cons.slots() as i64;
        assert!((produced - 48_000).abs() <= 2, "{produced}");
    }

    #[test]
    fn resampling_keeps_a_tone_clean() {
        let (mut feed, mut tap, _) = channel(16_000, Arc::new(AtomicU32::new(0)), Arc::default());
        // 1 kHz at 16 kHz in
        feed.push((0..16_000).map(|i| (std::f32::consts::TAU * 1000.0 * i as f32 / 16_000.0).sin() * 0.5));
        let mut got = Vec::new();
        while let Ok(x) = tap.cons.pop() {
            got.push(x);
        }
        // compare with the ideal 1 kHz tone at 48 kHz, allowing for the interpolator's delay
        let ideal = |i: f32| (std::f32::consts::TAU * 1000.0 * i / 48_000.0).sin() * 0.5;
        let error = |delay: f32| {
            got[1000..9000]
                .iter()
                .enumerate()
                .map(|(i, &y)| (y - ideal((i + 1000) as f32 - delay)).powi(2))
                .sum::<f32>()
        };
        let best = (0..120).map(|d| error(d as f32 * 0.1)).fold(f32::MAX, f32::min);
        let rms = (best / 8000.0).sqrt();
        assert!(rms < 0.01, "error {rms}");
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
