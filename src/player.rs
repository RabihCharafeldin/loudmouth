//! The part of the app that other threads use: playing sounds (from the hotkey thread too),
//! loading files in the background, and reporting back to the UI.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex, OnceLock};

use std::sync::atomic::{AtomicBool, Ordering};

use crate::audio::decode::{self, is_audio_file};
use crate::audio::engine::Shared;
use crate::audio::mixer::SoundData;
use crate::audio::voice::{self, VoiceSettings};
use crate::library::{Library, sound_key, unique_path};
use crate::overlay::{Corner, Hud, Overlay, Row};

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
    /// Step to the next quick-switch voice.
    Next,
    /// Step to the previous quick-switch voice.
    Previous,
    /// Show or hide the quick-switch list on top of the game.
    ShowList,
}

/// What the hotkey thread needs to step through voices and draw the in-game card. The UI keeps
/// it up to date.
#[derive(Clone, Debug, Default)]
pub struct Quick {
    /// The starred voices, in the order they are stepped through (every voice when empty).
    pub favorites: Vec<String>,
    /// Show the card when a hotkey changes the voice.
    pub overlay_on: bool,
    pub corner: Corner,
    /// Each voice's own hotkey, as text.
    pub hotkeys: HashMap<String, String>,
    /// The help line under the list.
    pub hint: String,
    /// The app's tile colours, for the card's accent.
    pub palette: Vec<[u8; 3]>,
}

impl Quick {
    /// The voices "next" and "previous" step through.
    pub fn cycle(&self) -> Vec<&'static voice::Preset> {
        let starred: Vec<_> = self.favorites.iter().filter_map(|id| voice::presets::find(id)).collect();
        if starred.is_empty() { voice::PRESETS.iter().collect() } else { starred }
    }
}

/// The voice after (or before) `current` in `ids`, wrapping round; the first (or last) when
/// `current` isn't one of them.
fn step<'a>(ids: &[&'a str], current: &str, forward: bool) -> Option<&'a str> {
    let n = ids.len();
    let next = match (ids.iter().position(|id| *id == current), forward) {
        (Some(i), true) => (i + 1) % n.max(1),
        (Some(i), false) => (i + n - 1) % n.max(1),
        (None, true) => 0,
        (None, false) => n.saturating_sub(1),
    };
    ids.get(next).copied()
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
    quick: Mutex<Quick>,
    /// The in-game card; its window is made the first time it is shown.
    overlay: OnceLock<Overlay>,
    /// The quick-switch list is being kept on screen.
    list_open: AtomicBool,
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
            quick: Mutex::default(),
            overlay: OnceLock::new(),
            list_open: AtomicBool::new(false),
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
        let quick = self.quick.lock().map_or_default(|q| q.clone());
        let mut stepped = false;
        match request {
            VoiceRequest::ShowList => {
                // nothing about the voice changes: only the list comes or goes
                if self.list_open.fetch_xor(true, Ordering::Relaxed) {
                    self.overlay().hide();
                } else {
                    self.overlay().show(hud(&settings, &quick, true, None));
                }
                return;
            }
            VoiceRequest::Next | VoiceRequest::Previous => {
                let ids: Vec<&str> = quick.cycle().iter().map(|p| p.id).collect();
                // from "off", the first press brings back the voice you had
                if settings.enabled || !ids.contains(&settings.preset.as_str()) {
                    let forward = *request == VoiceRequest::Next;
                    if let Some(id) = step(&ids, &settings.preset, forward) {
                        id.clone_into(&mut settings.preset);
                    }
                }
                settings.enabled = true;
                stepped = true;
            }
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
        if self.list_open.load(Ordering::Relaxed) {
            self.overlay().show(hud(&settings, &quick, true, None));
        } else if quick.overlay_on {
            let seconds = if stepped { 2.6 } else { 1.8 };
            self.overlay().show(hud(&settings, &quick, stepped, Some(seconds)));
        }
        self.send(Event::VoiceChanged(settings));
    }

    /// What the hotkey thread should know about quick switching and the in-game card.
    pub fn set_quick(&self, quick: Quick) {
        if let Ok(mut q) = self.quick.lock() {
            *q = quick;
        }
    }

    /// Shows the in-game card for a moment, as a hotkey would (the "Test" button).
    pub fn preview_overlay(&self) {
        let (Ok(settings), Ok(quick)) = (self.voice.lock().map(|v| v.clone()), self.quick.lock().map(|q| q.clone()))
        else {
            return;
        };
        self.list_open.store(false, Ordering::Relaxed);
        self.overlay().show(hud(&settings, &quick, true, Some(3.5)));
    }

    fn overlay(&self) -> &Overlay {
        self.overlay.get_or_init(Overlay::start)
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

/// The in-game card for these settings; `list` adds the quick-switch voices under the one in use.
fn hud(settings: &VoiceSettings, quick: &Quick, list: bool, seconds: Option<f32>) -> Hud {
    let preset = settings.preset();
    let accent = quick.palette.get(preset.category.color_index()).copied().unwrap_or([139, 92, 246]);
    let voices = if list { quick.cycle() } else { Vec::new() };
    Hud {
        name: preset.name.to_owned(),
        blurb: if settings.enabled {
            preset.blurb.to_owned()
        } else {
            "Voice changer off — your normal voice".to_owned()
        },
        on: settings.enabled,
        accent,
        current: voices.iter().position(|p| p.id == preset.id),
        rows: voices
            .iter()
            .map(|p| Row { name: p.name.to_owned(), hotkey: quick.hotkeys.get(p.id).cloned().unwrap_or_default() })
            .collect(),
        hint: quick.hint.clone(),
        seconds,
        corner: quick.corner,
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stepping_wraps_round_and_starts_at_an_end() {
        let ids = ["a", "b", "c"];
        assert_eq!(step(&ids, "a", true), Some("b"));
        assert_eq!(step(&ids, "c", true), Some("a"));
        assert_eq!(step(&ids, "a", false), Some("c"));
        assert_eq!(step(&ids, "zzz", true), Some("a"));
        assert_eq!(step(&ids, "zzz", false), Some("c"));
        assert_eq!(step(&[], "a", true), None);
        assert_eq!(step(&["only"], "only", true), Some("only"));
    }

    #[test]
    fn the_quick_list_is_the_starred_voices_or_all_of_them() {
        let mut quick = Quick::default();
        assert_eq!(quick.cycle().len(), voice::PRESETS.len());
        quick.favorites = vec!["robot".into(), "no-such-voice".into(), "demon".into()];
        let ids: Vec<&str> = quick.cycle().iter().map(|p| p.id).collect();
        assert_eq!(ids, ["robot", "demon"]);
    }

    #[test]
    fn the_card_lists_the_quick_voices_and_marks_the_one_in_use() {
        let mut settings = VoiceSettings { enabled: true, ..Default::default() };
        settings.preset = "demon".into();
        let mut quick = Quick { favorites: vec!["robot".into(), "demon".into()], ..Default::default() };
        quick.hotkeys.insert("demon".into(), "Ctrl+2".into());
        let card = hud(&settings, &quick, true, Some(2.0));
        assert_eq!((card.name.as_str(), card.on, card.current), ("Demon", true, Some(1)));
        assert_eq!(card.rows[1], Row { name: "Demon".into(), hotkey: "Ctrl+2".into() });
        let plain = hud(&settings, &quick, false, Some(2.0));
        assert!(plain.rows.is_empty() && plain.current.is_none());
        settings.enabled = false;
        assert!(!hud(&settings, &quick, false, None).on);
    }

    #[test]
    fn next_and_previous_hotkeys_step_through_the_starred_voices() {
        let (core, events) = Core::new(std::env::temp_dir());
        core.set_quick(Quick {
            favorites: vec!["robot".into(), "demon".into(), "chipmunk".into()],
            ..Default::default()
        });
        let now = |events: &Receiver<Event>| loop {
            match events.try_recv() {
                Ok(Event::VoiceChanged(s)) => break (s.preset.clone(), s.enabled),
                Ok(_) => {}
                Err(e) => panic!("no voice change was reported: {e}"),
            }
        };
        core.set_voice(VoiceSettings { preset: "demon".into(), enabled: false, ..Default::default() });
        core.voice_hotkey(&VoiceRequest::Next);
        assert_eq!(now(&events), ("demon".to_owned(), true), "from off, the first press switches the voice back on");
        core.voice_hotkey(&VoiceRequest::Next);
        assert_eq!(now(&events).0, "chipmunk");
        core.voice_hotkey(&VoiceRequest::Next);
        assert_eq!(now(&events).0, "robot", "wraps round");
        core.voice_hotkey(&VoiceRequest::Previous);
        assert_eq!(now(&events).0, "chipmunk");
        core.voice_hotkey(&VoiceRequest::Toggle);
        assert_eq!(now(&events), ("chipmunk".to_owned(), false));
    }
}
