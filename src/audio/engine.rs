//! Opens the three audio devices and connects them.
//!
//! * the microphone (input),
//! * the virtual mic, usually VB-Audio's "CABLE Input", which gets mic + sounds,
//! * the monitor, usually your headphones, which gets the sounds (and your own voice, if you
//!   want to hear what the voice changer does).
//!
//! [`Shared`] holds everything other threads need (gains, play commands, what is playing), so the
//! global-hotkey thread can play sounds even while the window is minimized. [`Engine`] owns the
//! device streams and lives on the UI thread.

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, SampleFormat, SizedSample, StreamConfig};

use super::SR;
use super::limiter::Limiter;
use super::mic::{self, MicFeed, MicTap};
use super::mixer::{Command, Mixer, PREVIEW_KEY, SoundData, Status, VoiceInfo};
use super::voice::Link;

/// An `f32` that several threads read and write.
#[derive(Default)]
pub struct AtomicF32(AtomicU32);

impl AtomicF32 {
    pub fn new(v: f32) -> Self {
        Self(AtomicU32::new(v.to_bits()))
    }
    pub fn get(&self) -> f32 {
        f32::from_bits(self.0.load(Ordering::Relaxed))
    }
    pub fn set(&self, v: f32) {
        self.0.store(v.to_bits(), Ordering::Relaxed);
    }
}

#[derive(Default)]
struct Links {
    out: Option<rtrb::Producer<Command>>,
    mon: Option<rtrb::Producer<Command>>,
    trash: Vec<rtrb::Consumer<SoundData>>,
}

impl Links {
    fn empty_trash(&mut self) {
        for t in &mut self.trash {
            while t.pop().is_ok() {}
        }
    }
}

/// State shared between the UI, the hotkey thread and the audio callbacks.
pub struct Shared {
    pub mic_gain: AtomicF32,
    pub sfx_gain: AtomicF32,
    pub mon_gain: AtomicF32,
    pub mic_on: AtomicBool,
    pub mon_on: AtomicBool,
    /// Play your own (changed) voice in the headphones.
    pub hear_voice: AtomicBool,
    /// The voice changer's settings, for the mic's audio thread.
    pub voice: Arc<Link>,
    mic_peak: Arc<AtomicU32>,
    links: Mutex<Links>,
    out_status: Arc<Status>,
    mon_status: Arc<Status>,
    errors: Mutex<Vec<String>>,
    waker: OnceLock<Box<dyn Fn() + Send + Sync>>,
}

impl Default for Shared {
    fn default() -> Self {
        Self {
            mic_gain: AtomicF32::new(1.0),
            sfx_gain: AtomicF32::new(1.0),
            mon_gain: AtomicF32::new(1.0),
            mic_on: AtomicBool::new(true),
            mon_on: AtomicBool::new(true),
            hear_voice: AtomicBool::new(false),
            voice: Arc::default(),
            mic_peak: Arc::default(),
            links: Mutex::default(),
            out_status: Arc::default(),
            mon_status: Arc::default(),
            errors: Mutex::default(),
            waker: OnceLock::new(),
        }
    }
}

impl Shared {
    /// Called (from any thread) when something the UI should show happens.
    pub fn set_waker(&self, wake: impl Fn() + Send + Sync + 'static) {
        let _ = self.waker.set(Box::new(wake));
    }

    fn wake(&self) {
        if let Some(w) = self.waker.get() {
            w();
        }
    }

    /// Plays a sound on every open output. Returns false when nothing is open to play on.
    pub fn play(&self, key: u64, data: &SoundData, gain: f32) -> bool {
        let Ok(mut guard) = self.links.lock() else { return false };
        let links = &mut *guard;
        links.empty_trash();
        let mut any = false;
        for p in [&mut links.out, &mut links.mon].into_iter().flatten() {
            let _ = p.push(Command::Play { key, data: data.clone(), gain });
            any = true;
        }
        any
    }

    /// Plays audio in the headphones only (the editor's preview).
    pub fn preview(&self, data: SoundData, gain: f32) -> bool {
        let Ok(mut links) = self.links.lock() else { return false };
        links.empty_trash();
        match &mut links.mon {
            Some(p) => {
                let _ = p.push(Command::Play { key: PREVIEW_KEY, data, gain });
                true
            }
            None => false,
        }
    }

    fn send_all(&self, cmd: impl Fn() -> Command) {
        if let Ok(mut guard) = self.links.lock() {
            let links = &mut *guard;
            for p in [&mut links.out, &mut links.mon].into_iter().flatten() {
                let _ = p.push(cmd());
            }
        }
    }

    pub fn stop_all(&self) {
        self.send_all(|| Command::StopAll);
    }

    pub fn stop_key(&self, key: u64) {
        self.send_all(|| Command::Stop(key));
    }

    /// Frames of `key` already sent to the headphones, or `None` if it isn't playing there.
    pub fn monitor_position(&self, key: u64) -> Option<usize> {
        self.mon_status.position(key)
    }

    /// `(key, fraction played)` for every board sound that is playing.
    pub fn progress(&self) -> Vec<(u64, f32)> {
        let out_open = self.links.lock().is_ok_and(|l| l.out.is_some());
        let status = if out_open { &self.out_status } else { &self.mon_status };
        status
            .snapshot()
            .into_iter()
            .filter(|v: &VoiceInfo| v.key != PREVIEW_KEY && v.len > 0 && v.pos < v.len)
            .map(|v| (v.key, v.pos as f32 / v.len as f32))
            .collect()
    }

    /// The loudest mic sample since the last call.
    pub fn take_mic_peak(&self) -> f32 {
        f32::from_bits(self.mic_peak.swap(0, Ordering::Relaxed))
    }

    pub fn take_errors(&self) -> Vec<String> {
        self.errors.lock().map(|mut e| std::mem::take(&mut *e)).unwrap_or_default()
    }

    fn report(&self, msg: String) {
        // Windows reports every late or lost block of audio this way. It is over in a few
        // milliseconds and the mic hand-off smooths it out, so it isn't worth a red warning.
        if msg.contains("underrun or overrun") {
            log::warn!("{msg}");
            return;
        }
        log::error!("{msg}");
        if let Ok(mut e) = self.errors.lock()
            && e.len() < 20
        {
            e.push(msg);
        }
        self.wake();
    }
}

/// The device names the setup panel offers.
#[derive(Clone, Debug, Default)]
pub struct DeviceLists {
    pub inputs: Vec<String>,
    pub outputs: Vec<String>,
    pub default_input: String,
    pub default_output: String,
}

pub struct Engine {
    shared: Arc<Shared>,
    inputs: Vec<cpal::Device>,
    outputs: Vec<cpal::Device>,
    streams: Vec<cpal::Stream>,
    pub out_active: bool,
    pub mon_active: bool,
    /// The microphone is open and going to the virtual mic.
    pub mic_active: bool,
}

impl Engine {
    pub fn new(shared: Arc<Shared>) -> Self {
        Self {
            shared,
            inputs: Vec::new(),
            outputs: Vec::new(),
            streams: Vec::new(),
            out_active: false,
            mon_active: false,
            mic_active: false,
        }
    }

    /// Looks for devices again (a freshly installed cable shows up after this).
    pub fn refresh_devices(&mut self) -> DeviceLists {
        self.stop();
        let host = cpal::default_host();
        self.inputs = host.input_devices().map(Iterator::collect).unwrap_or_default();
        self.outputs = host.output_devices().map(Iterator::collect).unwrap_or_default();
        let name = |d: &cpal::Device| d.to_string();
        DeviceLists {
            inputs: self.inputs.iter().map(name).collect(),
            outputs: self.outputs.iter().map(name).collect(),
            default_input: host.default_input_device().map(|d| d.to_string()).unwrap_or_default(),
            default_output: host.default_output_device().map(|d| d.to_string()).unwrap_or_default(),
        }
    }

    pub fn stop(&mut self) {
        self.streams.clear(); // dropping a stream closes it
        if let Ok(mut links) = self.shared.links.lock() {
            *links = Links::default();
        }
        self.shared.out_status.clear();
        self.shared.mon_status.clear();
        self.out_active = false;
        self.mon_active = false;
        self.mic_active = false;
    }

    /// Opens the named devices (an empty name skips that role). Returns a message per failure.
    pub fn start(&mut self, mic: &str, out: &str, mon: &str) -> Vec<String> {
        self.stop();
        let mut errors = Vec::new();
        let mut links = Links::default();

        let mut tap = None;
        let mut ears = None;
        if let Some(out_dev) = find(&self.outputs, out) {
            let (tx, rx) = rtrb::RingBuffer::new(256);
            let (ttx, trx) = rtrb::RingBuffer::new(1024);
            if let Some(mic_dev) = find(&self.inputs, mic) {
                match open_input(mic_dev, &self.shared) {
                    Ok((stream, game, headphones)) => {
                        self.streams.push(stream);
                        tap = Some(game);
                        ears = Some(headphones);
                    }
                    Err(e) => errors.push(format!("Couldn't open your microphone ({e}).")),
                }
            }
            let has_mic = tap.is_some();
            let mixer = Mixer::new(rx, ttx, self.shared.out_status.clone());
            match open_output(out_dev, &self.shared, Role::VirtualMic, mixer, tap.take()) {
                Ok(stream) => {
                    self.streams.push(stream);
                    links.out = Some(tx);
                    links.trash.push(trx);
                    self.out_active = true;
                    self.mic_active = has_mic;
                }
                Err(e) => {
                    self.streams.clear(); // the mic is useless without somewhere to send it
                    ears = None;
                    errors.push(format!("Couldn't open the virtual mic ({e})."));
                }
            }
        }
        if let Some(mon_dev) = find(&self.outputs, mon) {
            let (tx, rx) = rtrb::RingBuffer::new(256);
            let (ttx, trx) = rtrb::RingBuffer::new(1024);
            let mixer = Mixer::new(rx, ttx, self.shared.mon_status.clone());
            match open_output(mon_dev, &self.shared, Role::Monitor, mixer, ears.take()) {
                Ok(stream) => {
                    self.streams.push(stream);
                    links.mon = Some(tx);
                    links.trash.push(trx);
                    self.mon_active = true;
                }
                Err(e) => errors.push(format!("Couldn't open your headphones ({e}).")),
            }
        }
        if let Ok(mut l) = self.shared.links.lock() {
            *l = links;
        }
        for e in &errors {
            log::error!("{e}");
        }
        errors
    }
}

fn find<'a>(devices: &'a [cpal::Device], name: &str) -> Option<&'a cpal::Device> {
    if name.is_empty() {
        return None;
    }
    devices.iter().find(|d| d.to_string() == name)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Role {
    VirtualMic,
    Monitor,
}

fn open_output(
    device: &cpal::Device,
    shared: &Arc<Shared>,
    role: Role,
    mut mixer: Mixer,
    mut tap: Option<MicTap>,
) -> anyhow::Result<cpal::Stream> {
    // Ask for 48 kHz stereo float; Windows converts it to whatever the device really uses.
    let mut config = StreamConfig { channels: 2, sample_rate: SR, buffer_size: cpal::BufferSize::Default };
    if device.supported_output_configs().is_ok_and(|mut c| !c.any(|c| c.channels() >= 2)) {
        config.channels = 1;
    }
    let channels = usize::from(config.channels);
    let s = shared.clone();
    let mut limiter = Limiter::new(-1.0, 0.08);
    let mut mix: Vec<f32> = vec![0.0; 2 * 8192];
    let data = move |data: &mut [f32], _: &cpal::OutputCallbackInfo| {
        let frames = data.len() / channels;
        if mix.len() < frames * 2 {
            mix.resize(frames * 2, 0.0); // only if a device ever asks for a huge block
        }
        let mix = &mut mix[..frames * 2];
        mix.fill(0.0);
        match role {
            Role::VirtualMic => {
                if let Some(t) = tap.as_mut() {
                    let gain = if s.mic_on.load(Ordering::Relaxed) { s.mic_gain.get() } else { 0.0 };
                    t.read_into(mix, gain);
                }
                mixer.mix(mix, s.sfx_gain.get(), 0.0);
            }
            Role::Monitor => {
                if let Some(t) = tap.as_mut() {
                    // your own voice, as the others hear it (read even when off, to keep it fresh)
                    let hear = s.hear_voice.load(Ordering::Relaxed) && s.mic_on.load(Ordering::Relaxed);
                    t.read_into(mix, if hear { s.mic_gain.get() } else { 0.0 });
                }
                let gain = if s.mon_on.load(Ordering::Relaxed) { s.mon_gain.get() } else { 0.0 };
                // editor previews play even when "You hear" is off
                mixer.mix(mix, gain, 1.0);
            }
        }
        limiter.process(mix);
        for (frame, m) in data.chunks_exact_mut(channels).zip(mix.chunks_exact(2)) {
            let (l, r) = (m[0].clamp(-1.0, 1.0), m[1].clamp(-1.0, 1.0));
            if channels == 1 {
                frame[0] = 0.5 * (l + r);
            } else {
                frame[0] = l;
                frame[1] = r;
                frame[2..].fill(0.0);
            }
        }
    };
    let s = shared.clone();
    let what = if role == Role::VirtualMic { "virtual mic" } else { "headphones" };
    let err = move |e: cpal::Error| s.report(format!("Audio problem on the {what}: {e}"));
    let stream = device.build_output_stream::<f32, _, _>(config, data, err, None)?;
    stream.play()?;
    Ok(stream)
}

/// Opens the mic. Returns its stream and the taps for the virtual mic and the headphones.
fn open_input(device: &cpal::Device, shared: &Arc<Shared>) -> anyhow::Result<(cpal::Stream, MicTap, MicTap)> {
    let supported = device.default_input_config()?;
    let config = supported.config();
    let (feed, tap, ears) = mic::channel(config.sample_rate, shared.mic_peak.clone(), shared.voice.clone());
    let stream = match supported.sample_format() {
        SampleFormat::F32 => build_input::<f32>(device, config, feed, shared)?,
        SampleFormat::I16 => build_input::<i16>(device, config, feed, shared)?,
        SampleFormat::I32 => build_input::<i32>(device, config, feed, shared)?,
        SampleFormat::U16 => build_input::<u16>(device, config, feed, shared)?,
        SampleFormat::U8 => build_input::<u8>(device, config, feed, shared)?,
        other => anyhow::bail!("unsupported sample format {other:?}"),
    };
    stream.play()?;
    Ok((stream, tap, ears))
}

fn build_input<T>(
    device: &cpal::Device,
    config: StreamConfig,
    mut feed: MicFeed,
    shared: &Arc<Shared>,
) -> anyhow::Result<cpal::Stream>
where
    T: SizedSample,
    f32: FromSample<T>,
{
    let channels = usize::from(config.channels.max(1));
    let data = move |data: &[T], _: &cpal::InputCallbackInfo| {
        let scale = 1.0 / channels as f32;
        feed.push(data.chunks_exact(channels).map(|f| f.iter().map(|&s| s.to_sample::<f32>()).sum::<f32>() * scale));
    };
    let s = shared.clone();
    let err = move |e: cpal::Error| s.report(format!("Audio problem on your microphone: {e}"));
    Ok(device.build_input_stream::<T, _, _>(config, data, err, None)?)
}
