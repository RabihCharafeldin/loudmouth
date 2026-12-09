//! The part of the app that other threads use: playing sounds (from the hotkey thread too),
//! loading files in the background, and reporting back to the UI.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex, OnceLock};

use std::sync::atomic::Ordering;

use crate::audio::decode::{self, is_audio_file};
use crate::audio::engine::Shared;
use crate::audio::mixer::SoundData;
use crate::audio::voice::{self, VoiceSettings};
use crate::library::{Library, sound_key, unique_path};

/// Files longer than this open in the clip editor instead of going straight onto the board.
pub const LONG_SOUND_SECONDS: f64 = 20.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Info,
    Good,
    Warn,
    Bad,
}

#[derive(Debug)]
pub enum Event {
    /// A pad was played (it flashes).
    Flash(String),
    Toast(String, Kind, f32),
    LoadError(String, String),
    HotkeysFailed(Vec<String>),
    FilesAdded {
        added: usize,
        songs: Vec<PathBuf>,
        skipped: usize,
        failures: Vec<String>,
    },
    /// A hotkey changed the voice changer; here are its new settings.
    VoiceChanged(VoiceSettings),
}

/// What a voice-changer hotkey asks for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum VoiceRequest {
    /// Switch the voice changer on or off.
    Toggle,
    /// Use this voice (or switch off, if it's already the one on).
    Use(String),
}

pub struct Core {
    pub audio: Arc<Shared>,
    pub library: Library,
    /// Per-sound gain (1.0 = 100 %), kept here so the hotkey thread can read it.
    volumes: Mutex<HashMap<String, f32>>,
    loading: Mutex<HashSet<String>>,
    /// The voice changer's settings. The UI and the hotkey thread both change them.
    voice: Mutex<VoiceSettings>,
    /// The "voice on" and "voice off" blips played in your headphones after a hotkey.
    blips: OnceLock<[SoundData; 2]>,
    events: Sender<Event>,
    ctx: OnceLock<egui::Context>,
}

impl Core {
    pub fn new(sounds_dir: PathBuf) -> (Arc<Self>, Receiver<Event>) {
        let (tx, rx) = channel();
        let core = Arc::new(Self {
            audio: Arc::default(),
            library: Library::new(sounds_dir),
            volumes: Mutex::default(),
            loading: Mutex::default(),
            voice: Mutex::default(),
            blips: OnceLock::new(),
            events: tx,
            ctx: OnceLock::new(),
        });
        (core, rx)
    }

    pub fn set_context(&self, ctx: &egui::Context) {
        let _ = self.ctx.set(ctx.clone());
        let ctx = ctx.clone();
        self.audio.set_waker(move || ctx.request_repaint());
    }

    pub fn send(&self, event: Event) {
        let _ = self.events.send(event);
        if let Some(c) = self.ctx.get() {
            c.request_repaint();
        }
    }

    pub fn set_volumes(&self, volumes: HashMap<String, f32>) {
        if let Ok(mut v) = self.volumes.lock() {
            *v = volumes;
        }
    }

    /// Applies new voice changer settings straight away.
    pub fn set_voice(&self, settings: VoiceSettings) {
        self.audio.voice.set(settings.enabled, settings.params());
        self.audio.hear_voice.store(settings.hear, Ordering::Relaxed);
        if let Ok(mut v) = self.voice.lock() {
            *v = settings;
        }
    }

    /// A voice hotkey was pressed (on the hotkey thread). The change happens here, so it works
    /// even while the window is minimised; the UI hears about it afterwards.
    pub fn voice_hotkey(&self, request: &VoiceRequest) {
        let Ok(mut settings) = self.voice.lock().map(|v| v.clone()) else { return };
        match request {
            VoiceRequest::Toggle => settings.enabled = !settings.enabled,
            VoiceRequest::Use(id) => {
                if settings.enabled && settings.preset == *id {
                    settings.enabled = false;
                } else if voice::presets::find(id).is_some() {
                    settings.preset.clone_from(id);
                    settings.enabled = true;
                }
            }
        }
        self.blip(settings.enabled);
        self.set_voice(settings.clone());
        self.send(Event::VoiceChanged(settings));
    }

    /// A short rising (on) or falling (off) tone in your headphones only.
    fn blip(&self, on: bool) {
        let blips = self.blips.get_or_init(|| [blip(&[660.0, 990.0]), blip(&[990.0, 660.0])]);
        let data = blips[usize::from(!on)].clone();
        self.audio.preview(data, 1.0);
    }

    pub fn set_volume(&self, name: &str, gain: f32) {
        if let Ok(mut v) = self.volumes.lock() {
            v.insert(name.to_owned(), gain);
        }
    }

    /// Plays a board sound. Safe to call from any thread; loads the file first if needed.
    pub fn play(self: &Arc<Self>, name: &str) {
        let Some(data) = self.library.cached(name) else {
            let first = self.loading.lock().is_ok_and(|mut l| l.insert(name.to_owned()));
            if first {
                let me = self.clone();
                let name = name.to_owned();
                std::thread::spawn(move || {
                    let result = me.library.load(&name);
                    if let Ok(mut l) = me.loading.lock() {
                        l.remove(&name);
                    }
                    match result {
                        Ok(_) => me.play(&name),
                        Err(e) => me.send(Event::LoadError(name, e.to_string())),
                    }
                });
            }
            return;
        };
        let gain = self.volumes.lock().ok().and_then(|v| v.get(name).copied()).unwrap_or(1.0);
        if self.audio.play(sound_key(name), &data, gain) {
            self.send(Event::Flash(name.to_owned()));
        } else {
            self.send(Event::Toast(
                "Nothing to play on — open the audio setup and pick your devices.".into(),
                Kind::Warn,
                4.0,
            ));
        }
    }

    /// Decodes every sound in the background so the first press plays instantly.
    pub fn preload(self: &Arc<Self>, names: Vec<String>) {
        let me = self.clone();
        std::thread::spawn(move || {
            for n in names {
                if let Err(e) = me.library.load(&n) {
                    log::warn!("can't load {n}: {e}");
                    me.send(Event::LoadError(n, e.to_string()));
                }
            }
        });
    }

    /// Copies short files onto the board and collects long ones (songs) for the editor.
    /// Runs in the background; the result arrives as `Event::FilesAdded`.
    pub fn add_files(self: &Arc<Self>, paths: Vec<PathBuf>) {
        let me = self.clone();
        std::thread::spawn(move || {
            let mut files = Vec::new();
            let mut skipped = 0;
            for p in paths {
                if p.is_dir() {
                    let mut inner: Vec<PathBuf> = std::fs::read_dir(&p)
                        .map(|rd| {
                            rd.filter_map(Result::ok)
                                .map(|e| e.path())
                                .filter(|f| f.is_file() && is_audio_file(f))
                                .collect()
                        })
                        .unwrap_or_default();
                    inner.sort_by_key(|f| f.file_name().map(|n| n.to_string_lossy().to_lowercase()));
                    files.extend(inner);
                } else if is_audio_file(&p) {
                    files.push(p);
                } else {
                    skipped += 1;
                }
            }
            let (mut added, mut songs, mut failures) = (0, Vec::new(), Vec::new());
            for src in files {
                let seconds = decode::probe_duration(&src).or_else(|| {
                    decode::decode_file(&src).ok().map(|d| d.len() as f64 / 2.0 / f64::from(crate::audio::SR))
                });
                if seconds.is_some_and(|s| s > LONG_SOUND_SECONDS) {
                    songs.push(src);
                    continue;
                }
                // unreadable files are copied anyway; the pad then says it can't read them
                let Some(file_name) = src.file_name() else { continue };
                let dest = me.library.dir().join(file_name);
                if std::path::absolute(&src).ok() == std::path::absolute(&dest).ok() {
                    continue;
                }
                match std::fs::copy(&src, unique_path(&dest)) {
                    Ok(_) => added += 1,
                    Err(e) => failures.push(format!("Couldn't copy {}: {e}", file_name.to_string_lossy())),
                }
            }
            me.send(Event::FilesAdded { added, songs, skipped, failures });
        });
    }
}

/// Two short tones, one after the other, as 48 kHz stereo.
fn blip(notes: &[f32]) -> SoundData {
    let sr = crate::audio::SR as f32;
    let len = (0.07 * sr) as usize;
    let mut out = Vec::with_capacity(notes.len() * len * 2);
    for &hz in notes {
        for i in 0..len {
            let fade = (i.min(len - i) as f32 / (0.008 * sr)).min(1.0);
            let s = 0.22 * fade * (std::f32::consts::TAU * hz * i as f32 / sr).sin();
            out.extend([s, s]);
        }
    }
    out.into()
}
