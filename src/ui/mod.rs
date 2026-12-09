//! The window: header, audio setup, volume cards, the board of pads and the dialogs.

mod cropper;
mod dialogs;
mod grid;
mod icons;
pub mod logo;
mod popups;
mod text;
pub mod theme;
mod voice;
pub mod widgets;

use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};

use egui::{Align, Color32, Key, Layout, Modifiers, RichText, TextureHandle, Ui, vec2};

use crate::audio::decode::AUDIO_EXTS;
use crate::audio::engine::{DeviceLists, Engine};
use crate::config::{Config, SoundSettings};
use crate::hotkeys::{Action, Hotkeys};
use crate::keys::Hotkey;
use crate::library::display_name;
use crate::platform;
use crate::player::{Core, Event, Kind, VoiceRequest};

use cropper::Cropper;
use theme::{ACCENT, BAD, BG, BORDER, CARD, DIM, GOOD, MUTED, SURFACE, TEXT, TILE, WARN};
use widgets::PillStyle;

const CONNECT_HINT: &str = "In Discord / games / meetings choose “CABLE Output (VB-Audio Virtual Cable)” as your microphone. Keep Loudmouth open (minimized is fine).";

pub struct Paths {
    pub config: PathBuf,
    pub sounds: PathBuf,
}

/// What a hotkey does.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Target {
    StopAll,
    Sound(String),
    VoiceToggle,
    Voice(String),
}

/// The two pages under the volume cards.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Tab {
    Sounds,
    Voice,
}

enum Overlay {
    Hotkey(dialogs::HotkeyCapture),
    Rename { name: String, text: String, error: String, focus: bool },
    Remove { name: String },
    Close,
    Crop(Box<Cropper>),
}

enum Popup {
    Menu { name: String, pos: egui::Pos2, born: u64 },
    Volume { name: String, pos: egui::Pos2, born: u64 },
    VoiceMenu { id: String, pos: egui::Pos2, born: u64 },
}

struct Toast {
    text: String,
    color: Color32,
    until: Instant,
}

#[expect(clippy::struct_excessive_bools, reason = "independent on/off UI flags")]
pub struct LoudmouthApp {
    core: Arc<Core>,
    events: Receiver<Event>,
    engine: Engine,
    hotkeys: Hotkeys,
    cfg: Config,
    paths: Paths,
    names: Vec<String>,
    bad: HashMap<String, String>,
    devices: DeviceLists,
    mic_sel: String,
    out_sel: String,
    mon_sel: String,
    settings_open: bool,
    tab: Tab,
    search: String,
    base_status: (String, Color32),
    toast: Option<Toast>,
    pill: (String, Color32, bool),
    flashes: HashMap<String, Instant>,
    popup: Option<Popup>,
    overlay: Option<Overlay>,
    crop_queue: VecDeque<PathBuf>,
    save_at: Option<Instant>,
    logo: Option<TextureHandle>,
    autostart: bool,
    allow_close: bool,
    started: bool,
    meter: f32,
    start_minimized: bool,
}

impl LoudmouthApp {
    pub fn new(
        cc: &eframe::CreationContext<'_>,
        core: Arc<Core>,
        events: Receiver<Event>,
        cfg: Config,
        paths: Paths,
        start_minimized: bool,
    ) -> Self {
        theme::install_fonts(&cc.egui_ctx);
        theme::install_style(&cc.egui_ctx);
        core.set_context(&cc.egui_ctx);
        style_title_bar(cc);

        let press_core = core.clone();
        let fail_core = core.clone();
        let hotkeys = Hotkeys::start(
            move |action| match action {
                Action::Play(name) => press_core.play(name),
                Action::StopAll => press_core.audio.stop_all(),
                Action::Voice(request) => press_core.voice_hotkey(request),
            },
            move |failed| fail_core.send(Event::HotkeysFailed(failed)),
        );
        let engine = Engine::new(core.audio.clone());
        let logo = cc.egui_ctx.load_texture("logo", logo::logo_image(96), egui::TextureOptions::LINEAR);
        let mut app = Self {
            core,
            events,
            engine,
            hotkeys,
            cfg,
            paths,
            names: Vec::new(),
            bad: HashMap::new(),
            devices: DeviceLists::default(),
            mic_sel: String::new(),
            out_sel: String::new(),
            mon_sel: String::new(),
            settings_open: false,
            tab: Tab::Sounds,
            search: String::new(),
            base_status: (String::new(), MUTED),
            toast: None,
            pill: ("Starting…".into(), MUTED, false),
            flashes: HashMap::new(),
            popup: None,
            overlay: None,
            crop_queue: VecDeque::new(),
            save_at: None,
            logo: Some(logo),
            autostart: platform::autostart_enabled(),
            allow_close: false,
            started: false,
            meter: 0.0,
            start_minimized,
        };
        app.core.audio.mic_on.store(app.cfg.mic_on, std::sync::atomic::Ordering::Relaxed);
        app.core.audio.mon_on.store(app.cfg.monitor_on, std::sync::atomic::Ordering::Relaxed);
        app.apply_gains();
        app.core.set_voice(app.cfg.voice.clone());
        app.reload_sounds();
        app
    }

    // ------------------------------------------------------------------ status
    fn set_base_status(&mut self, text: impl Into<String>, color: Color32) {
        self.base_status = (text.into(), color);
    }

    fn toast(&mut self, text: impl Into<String>, kind: Kind, seconds: f32) {
        let color = match kind {
            Kind::Info => TEXT,
            Kind::Good => GOOD,
            Kind::Warn => WARN,
            Kind::Bad => BAD,
        };
        self.toast = Some(Toast { text: text.into(), color, until: Instant::now() + Duration::from_secs_f32(seconds) });
    }

    // ------------------------------------------------------------------ settings file
    fn save_now(&mut self) {
        self.save_at = None;
        if let Err(e) = self.cfg.save(&self.paths.config) {
            log::error!("saving config: {e}");
        }
    }

    fn save_soon(&mut self) {
        self.save_at = Some(Instant::now() + Duration::from_millis(600));
    }

    // ------------------------------------------------------------------ devices
    fn refresh_devices(&mut self, reinit: bool) {
        self.devices = self.engine.refresh_devices();
        let is_cable = |n: &str| n.to_lowercase().contains("cable");
        let d = &self.devices;
        let mic_default = if !d.default_input.is_empty() && !is_cable(&d.default_input) {
            d.default_input.clone()
        } else {
            d.inputs.iter().find(|n| !is_cable(n)).cloned().unwrap_or_default()
        };
        let mon_default = if !d.default_output.is_empty() && !is_cable(&d.default_output) {
            d.default_output.clone()
        } else {
            d.outputs.iter().find(|n| !is_cable(n)).cloned().unwrap_or_default()
        };
        let cable = d.outputs.iter().find(|n| n.to_lowercase().contains("cable input")).cloned().unwrap_or_default();
        let pick = |saved: &str, names: &[String], fallback: String| {
            if names.iter().any(|n| n == saved) { saved.to_owned() } else { fallback }
        };
        self.mic_sel = pick(&self.cfg.mic_device, &d.inputs, mic_default);
        self.out_sel = pick(&self.cfg.out_device, &d.outputs, cable);
        self.mon_sel = pick(&self.cfg.mon_device, &d.outputs, mon_default);
        self.start_audio();
        if reinit {
            self.toast("Devices refreshed.", Kind::Good, 2.5);
        }
    }

    fn start_audio(&mut self) {
        self.cfg.mic_device.clone_from(&self.mic_sel);
        self.cfg.out_device.clone_from(&self.out_sel);
        self.cfg.mon_device.clone_from(&self.mon_sel);
        self.save_now();
        let (mut mic, out, mut mon) = (self.mic_sel.clone(), self.out_sel.clone(), self.mon_sel.clone());
        let mut problems = Vec::new();
        let sends_to_cable = out.to_lowercase().contains("cable input");
        if out.is_empty() {
            problems.push("Virtual cable not installed — install VB-Cable, restart the PC, then click “Refresh devices”. Sounds still play in your headset meanwhile.".to_owned());
        } else if !sends_to_cable {
            problems.push("“Send to” isn't the CABLE Input device, so Discord won't hear your sounds.".to_owned());
        }
        if mic.to_lowercase().contains("cable") {
            problems.push(
                "Your microphone can't be a CABLE device (it would echo forever) — pick your headset mic.".to_owned(),
            );
            mic.clear();
        }
        if !mon.is_empty() && mon == out {
            mon.clear();
        }
        let errors = self.engine.start(&mic, &out, &mon);
        self.pill = if !errors.is_empty() {
            ("Audio problem".into(), BAD, false)
        } else if out.is_empty() {
            ("Virtual cable missing".into(), WARN, false)
        } else if !sends_to_cable {
            ("Not sending to CABLE".into(), WARN, false)
        } else {
            ("Live".into(), GOOD, true)
        };
        let has_errors = !errors.is_empty();
        let msgs: Vec<String> = problems.into_iter().chain(errors).collect();
        if msgs.is_empty() {
            self.set_base_status(CONNECT_HINT, MUTED);
        } else {
            self.set_base_status(msgs.join("  •  "), if has_errors { BAD } else { WARN });
            self.settings_open = true;
        }
    }

    // ------------------------------------------------------------------ volumes & toggles
    fn apply_gains(&self) {
        let a = &self.core.audio;
        a.mic_gain.set(self.cfg.mic_volume as f32 / 100.0);
        a.sfx_gain.set(self.cfg.sfx_volume as f32 / 100.0);
        a.mon_gain.set(self.cfg.mon_volume as f32 / 100.0);
    }

    fn set_sound_volume(&mut self, name: &str, v: i32) {
        if let Some(s) = self.cfg.sounds.get_mut(name) {
            s.volume = v;
            self.core.set_volume(name, v as f32 / 100.0);
            self.save_soon();
        }
    }

    fn nudge_volume(&mut self, name: &str, delta: i32) {
        let Some(v) = self.cfg.sounds.get(name).map(|s| (s.volume + delta).clamp(0, 200)) else { return };
        self.set_sound_volume(name, v);
        self.toast(format!("{} — volume {v}%", display_name(name)), Kind::Info, 1.5);
    }

    // ------------------------------------------------------------------ sounds
    fn reload_sounds(&mut self) {
        let names = self.core.library.list_files();
        let old = std::mem::take(&mut self.cfg.sounds);
        self.cfg.sounds = names.iter().map(|n| (n.clone(), old.get(n).cloned().unwrap_or_default())).collect();
        self.bad.retain(|k, _| names.contains(k));
        self.core.library.prune(&names);
        self.core.set_volumes(self.cfg.sounds.iter().map(|(n, s)| (n.clone(), s.volume as f32 / 100.0)).collect());
        self.names = names;
        self.apply_hotkeys();
        self.save_now();
        self.core.preload(self.names.clone());
    }

    fn pick_audio_files(title: &str) -> Vec<PathBuf> {
        rfd::FileDialog::new()
            .set_title(title)
            .add_filter("Audio files", AUDIO_EXTS)
            .add_filter("All files", &["*"])
            .pick_files()
            .unwrap_or_default()
    }

    fn add_sounds(&mut self) {
        let files = Self::pick_audio_files("Add sounds");
        if !files.is_empty() {
            self.core.add_files(files);
        }
    }

    fn files_added(&mut self, added: usize, songs: Vec<PathBuf>, skipped: usize, failures: Vec<String>) {
        if let Some(f) = failures.into_iter().next() {
            self.toast(f, Kind::Bad, 4.0);
        }
        if added > 0 {
            self.reload_sounds();
            let s = if added == 1 { "" } else { "s" };
            self.toast(format!("Added {added} sound{s}. Right-click one to give it a hotkey."), Kind::Good, 4.0);
        } else if skipped > 0 && songs.is_empty() {
            self.toast("Only audio files can be added (wav, mp3, ogg, opus, flac, aiff).", Kind::Warn, 4.0);
        }
        if !songs.is_empty() {
            self.crop_queue.extend(songs);
            self.next_crop();
        }
    }

    fn crop_song(&mut self) {
        let files = Self::pick_audio_files("Pick a song to crop");
        self.crop_queue.extend(files);
        self.next_crop();
    }

    fn open_cropper(&mut self, path: PathBuf, default_name: String) {
        self.overlay = Some(Overlay::Crop(Box::new(Cropper::new(path, default_name))));
    }

    /// Opens the next queued song in the editor, unless a dialog is already open.
    fn next_crop(&mut self) {
        if self.overlay.is_none()
            && let Some(path) = self.crop_queue.pop_front()
        {
            let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            self.open_cropper(path, format!("{} (clip)", display_name(&name)));
        }
    }

    fn crop_finished(&mut self, added: Option<String>) {
        let Some(file) = added else {
            self.next_crop();
            return;
        };
        self.reload_sounds();
        self.toast(format!("Added “{}” to the board.", display_name(&file)), Kind::Good, 4.0);
        let subject = format!("for “{}”  (Esc to skip)", display_name(&file));
        self.capture_hotkey(Target::Sound(file), subject, true);
    }

    // ------------------------------------------------------------------ hotkeys
    fn capture_hotkey(&mut self, target: Target, subject: String, after_crop: bool) {
        self.hotkeys.suspend(); // release our own hotkeys so they can be picked again
        self.popup = None;
        self.overlay = Some(Overlay::Hotkey(dialogs::HotkeyCapture::new(target, subject, after_crop)));
    }

    /// A key combo belongs to one action only.
    fn assign(&mut self, target: &Target, hk: Option<Hotkey>) {
        if let Some(hk) = hk {
            for (n, s) in &mut self.cfg.sounds {
                if s.hotkey == Some(hk) && *target != Target::Sound(n.clone()) {
                    s.hotkey = None;
                }
            }
            if self.cfg.stop_hotkey == Some(hk) && *target != Target::StopAll {
                self.cfg.stop_hotkey = None;
            }
            if self.cfg.voice_hotkey == Some(hk) && *target != Target::VoiceToggle {
                self.cfg.voice_hotkey = None;
            }
            self.cfg.voice_hotkeys.retain(|id, k| *k != hk || *target == Target::Voice(id.clone()));
        }
        match target {
            Target::StopAll => self.cfg.stop_hotkey = hk,
            Target::VoiceToggle => self.cfg.voice_hotkey = hk,
            Target::Sound(name) => {
                if let Some(s) = self.cfg.sounds.get_mut(name) {
                    s.hotkey = hk;
                }
            }
            Target::Voice(id) => match hk {
                Some(hk) => {
                    self.cfg.voice_hotkeys.insert(id.clone(), hk);
                }
                None => {
                    self.cfg.voice_hotkeys.remove(id);
                }
            },
        }
        self.apply_hotkeys();
        self.save_now();
        if let Some(hk) = hk {
            let what = match target {
                Target::StopAll => "Stop all".to_owned(),
                Target::VoiceToggle => "Voice changer on/off".to_owned(),
                Target::Sound(name) => display_name(name).to_owned(),
                Target::Voice(id) => {
                    crate::audio::voice::presets::find(id).map_or_else(|| id.clone(), |p| p.name.to_owned())
                }
            };
            self.toast(format!("{hk} → {what}"), Kind::Good, 4.0);
        }
    }

    fn apply_hotkeys(&self) {
        let mut names: Vec<&String> = self.cfg.sounds.keys().collect();
        names.sort_by_key(|n| n.to_lowercase());
        let mut keys: Vec<(Hotkey, Action)> = names
            .into_iter()
            .filter_map(|n| self.cfg.sounds[n].hotkey.map(|hk| (hk, Action::Play(n.clone()))))
            .collect();
        if let Some(stop) = self.cfg.stop_hotkey {
            keys.push((stop, Action::StopAll));
        }
        if let Some(toggle) = self.cfg.voice_hotkey {
            keys.push((toggle, Action::Voice(VoiceRequest::Toggle)));
        }
        for (id, hk) in &self.cfg.voice_hotkeys {
            keys.push((*hk, Action::Voice(VoiceRequest::Use(id.clone()))));
        }
        self.hotkeys.set(keys);
    }

    // ------------------------------------------------------------------ rename & remove
    fn rename(&mut self, name: &str, new: &str) -> Result<(), String> {
        let new = new.trim();
        if new.is_empty() || new == display_name(name) {
            return Ok(());
        }
        if new.contains(crate::library::FORBIDDEN) {
            return Err("A name can't contain < > : \" / \\ | ? *".into());
        }
        let new_file = format!("{new}{}", crate::library::extension(name));
        let dest = self.core.library.path(&new_file);
        if dest.exists() {
            return Err("There's already a sound with that name.".into());
        }
        std::fs::rename(self.core.library.path(name), &dest).map_err(|e| format!("Couldn't rename: {e}"))?;
        let settings = self.cfg.sounds.remove(name).unwrap_or_default();
        self.cfg.sounds.insert(new_file, settings);
        self.core.library.forget(name);
        self.reload_sounds();
        Ok(())
    }

    fn remove(&mut self, name: &str) {
        self.core.audio.stop_all();
        if platform::send_to_recycle_bin(&self.core.library.path(name)) {
            self.core.library.forget(name);
            self.reload_sounds();
            self.toast(format!("Removed {}.", display_name(name)), Kind::Good, 4.0);
        } else {
            self.toast("Couldn't remove that file.", Kind::Bad, 4.0);
        }
    }

    // ------------------------------------------------------------------ closing
    fn request_close(&mut self) {
        if self.engine.out_active {
            self.popup = None;
            self.overlay = Some(Overlay::Close);
        } else {
            self.allow_close = true;
        }
    }

    fn remember_geometry(&mut self, ctx: &egui::Context) {
        let (inner, outer, minimized, maximized, ppp) = ctx.input(|i| {
            let v = i.viewport();
            (v.inner_rect, v.outer_rect, v.minimized, v.maximized, v.native_pixels_per_point.unwrap_or(1.0))
        });
        if minimized == Some(true) || maximized == Some(true) {
            return;
        }
        if let (Some(inner), Some(outer)) = (inner, outer) {
            self.cfg.geometry = format!(
                "{}x{}+{}+{}",
                (inner.width() * ppp).round(),
                (inner.height() * ppp).round(),
                (outer.min.x * ppp).round(),
                (outer.min.y * ppp).round()
            );
        }
    }

    // ------------------------------------------------------------------ per-frame logic
    fn handle_events(&mut self) {
        while let Ok(ev) = self.events.try_recv() {
            match ev {
                Event::Flash(name) => {
                    self.flashes.insert(name, Instant::now() + Duration::from_millis(120));
                }
                Event::Toast(text, kind, secs) => self.toast(text, kind, secs),
                Event::LoadError(name, err) => {
                    self.bad.entry(name).or_insert(err);
                }
                Event::HotkeysFailed(labels) => {
                    let msg = format!("Another program already uses {} — pick a different key.", labels.join(", "));
                    self.toast(msg, Kind::Warn, 7.0);
                }
                Event::FilesAdded { added, songs, skipped, failures } => {
                    self.files_added(added, songs, skipped, failures);
                }
                Event::VoiceChanged(settings) => self.voice_changed_by_hotkey(settings),
            }
        }
        for e in self.core.audio.take_errors() {
            self.pill = ("Audio problem".into(), BAD, false);
            self.toast(e, Kind::Bad, 6.0);
        }
    }
}

impl eframe::App for LoudmouthApp {
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if !self.started {
            self.started = true;
            self.refresh_devices(false);
            if self.start_minimized {
                ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true));
            }
        }
        self.handle_events();
        if self.save_at.is_some_and(|t| Instant::now() >= t) {
            self.save_now();
        }
        if self.toast.as_ref().is_some_and(|t| Instant::now() >= t.until) {
            self.toast = None;
        }
        let peak =
            self.core.audio.take_mic_peak() * if self.cfg.mic_on { self.cfg.mic_volume as f32 / 100.0 } else { 0.0 };
        self.meter = if peak <= 1e-4 { 0.0 } else { ((20.0 * peak.log10() + 60.0) / 60.0).clamp(0.0, 1.0) };

        if ctx.input(|i| i.viewport().close_requested()) {
            if self.allow_close {
                self.remember_geometry(ctx);
                self.save_now();
                self.engine.stop();
            } else {
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
                self.request_close();
                if self.allow_close {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
            }
        }
        let dropped: Vec<PathBuf> = ctx.input(|i| {
            i.raw.dropped_files.iter().map(|f| f.path().to_path_buf()).filter(|p| !p.as_os_str().is_empty()).collect()
        });
        if !dropped.is_empty() {
            self.core.add_files(dropped);
        }
        if ctx.input_mut(|i| i.consume_key(Modifiers::CTRL, Key::F)) && self.overlay.is_none() {
            ctx.memory_mut(|m| m.request_focus(egui::Id::unique("search")));
        }
    }

    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        egui::Panel::bottom("footer")
            .frame(egui::Frame::new().fill(BG).inner_margin(egui::Margin { left: 24, right: 24, top: 8, bottom: 14 }))
            .show_separator_line(false)
            .show(ui, |ui| self.footer(ui));
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(BG).inner_margin(egui::Margin { left: 24, right: 14, top: 18, bottom: 0 }))
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing = vec2(8.0, 0.0);
                ui.set_max_width(ui.available_width() - 10.0);
                self.header(ui);
                ui.add_space(14.0);
                if self.settings_open {
                    self.settings_panel(ui);
                    ui.add_space(14.0);
                }
                self.volume_cards(ui);
                ui.add_space(22.0);
                self.board_header(ui);
                ui.add_space(10.0);
                match self.tab {
                    Tab::Sounds => self.grid(ui),
                    Tab::Voice => self.voice_page(ui),
                }
            });
        self.popups(&ctx);
        self.overlays(&ctx);
        Self::drop_hint(&ctx);
        // progress bars, the meter and toasts need regular repaints
        ctx.request_repaint_after(Duration::from_millis(33));
    }
}

impl LoudmouthApp {
    fn header(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            if let Some(logo) = &self.logo {
                ui.add(egui::Image::new(logo).fit_to_exact_size(vec2(44.0, 44.0)));
            }
            ui.add_space(4.0);
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                widgets::label(ui, "Loudmouth", theme::title(), TEXT);
                widgets::label(ui, "your soundboard, straight through your mic", theme::subtitle(), MUTED);
            });
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if widgets::pill(ui, Some(icons::STOP), "Stop all", PillStyle::PLAIN).clicked() {
                    self.core.audio.stop_all();
                }
                if widgets::pill(ui, Some(icons::GEAR_SIX), "", PillStyle::PLAIN).on_hover_text("Audio setup").clicked()
                {
                    self.settings_open = !self.settings_open;
                }
                ui.add_space(2.0);
                let (text, color, live) = self.pill.clone();
                if widgets::status_pill(ui, &text, color, live).clicked() {
                    self.settings_open = !self.settings_open;
                }
                if self.cfg.voice.enabled {
                    ui.add_space(2.0);
                    let preset = self.cfg.voice.preset();
                    let style = PillStyle {
                        fill: theme::blend(BG, ACCENT, 0.35),
                        hover: theme::blend(BG, ACCENT, 0.5),
                        ..PillStyle::PLAIN.small()
                    };
                    if widgets::pill(ui, Some(preset.icon), preset.name, style)
                        .on_hover_text("Voice changer is on")
                        .clicked()
                    {
                        self.tab = Tab::Voice;
                    }
                }
            });
        });
    }

    fn settings_panel(&mut self, ui: &mut Ui) {
        widgets::card(SURFACE, 18, 20).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                widgets::label(ui, "Audio setup", theme::h2(), TEXT);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if widgets::pill(ui, Some(icons::ARROWS_CLOCKWISE), "Refresh devices", PillStyle::PLAIN.small()).clicked() {
                        self.refresh_devices(true);
                    }
                });
            });
            ui.add_space(14.0);
            let mut changed = false;
            egui::Grid::new("devices").num_columns(3).spacing(vec2(14.0, 8.0)).show(ui, |ui| {
                let combo_w = (ui.available_width() - 220.0).max(240.0);
                let rows: [(&str, &str, &mut String, &[String]); 3] = [
                    (icons::MICROPHONE, "Your microphone", &mut self.mic_sel, &self.devices.inputs),
                    (icons::SPEAKER_HIGH, "Send to (virtual mic)", &mut self.out_sel, &self.devices.outputs),
                    (icons::HEADPHONES, "You hear sounds on", &mut self.mon_sel, &self.devices.outputs),
                ];
                for (i, (icon, label, sel, options)) in rows.into_iter().enumerate() {
                    widgets::label(ui, icon, theme::icon_small(), MUTED);
                    widgets::label(ui, label, theme::body(), TEXT);
                    let shown = if sel.is_empty() { "(none)".to_owned() } else { sel.clone() };
                    egui::ComboBox::from_id_salt(("device", i))
                        .width(combo_w)
                        .selected_text(RichText::new(shown).color(TEXT))
                        .show_ui(ui, |ui| {
                            for o in options {
                                if ui.selectable_label(sel == o, o).clicked() && sel != o {
                                    sel.clone_from(o);
                                    changed = true;
                                }
                            }
                        });
                    ui.end_row();
                }
            });
            if changed {
                self.start_audio();
            }
            ui.add_space(14.0);
            let w = ui.available_width();
            ui.painter().hline(ui.cursor().left()..=ui.cursor().left() + w, ui.cursor().top(), egui::Stroke::new(1.0, BORDER));
            ui.add_space(14.0);
            ui.horizontal(|ui| {
                widgets::label(ui, "Stop-all hotkey", theme::body(), TEXT);
                ui.add_space(6.0);
                let (text, color) = self.cfg.stop_hotkey.map_or(("none".to_owned(), DIM), |h| (h.to_string(), TEXT));
                widgets::chip(ui, &text, theme::small_bold(), color, TILE, vec2(10.0, 5.0));
                ui.add_space(6.0);
                if widgets::pill(ui, None, "Change", PillStyle::PLAIN.small()).clicked() {
                    self.capture_hotkey(Target::StopAll, "to stop all sounds".into(), false);
                }
                if widgets::pill(ui, Some(icons::X), "", PillStyle::PLAIN.small()).on_hover_text("Remove the stop-all hotkey").clicked() {
                    self.assign(&Target::StopAll, None);
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let mut on = self.autostart;
                    if widgets::switch(ui, &mut on, ACCENT).changed() {
                        match platform::set_autostart(on) {
                            Ok(()) => {
                                self.autostart = on;
                                let msg = if on { "Loudmouth will start with Windows." } else { "Removed from Windows startup." };
                                self.toast(msg, Kind::Good, 4.0);
                            }
                            Err(e) => {
                                self.toast(format!("Couldn't change the startup setting: {e}"), Kind::Bad, 4.0);
                                self.autostart = platform::autostart_enabled();
                            }
                        }
                    }
                    widgets::label(ui, "Start with Windows", theme::body(), TEXT);
                });
            });
            ui.add_space(16.0);
            egui::Frame::new()
                .fill(theme::blend(SURFACE, ACCENT, 0.10))
                .corner_radius(10)
                .inner_margin(egui::Margin::symmetric(12, 10))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal_top(|ui| {
                        widgets::label(ui, icons::INFO, theme::icon_small(), ACCENT);
                        widgets::wrapped(
                            ui,
                            "Discord: User Settings → Voice & Video → Input Device → “CABLE Output (VB-Audio Virtual Cable)”. \
                             Set Noise Suppression to None so your sounds don't get filtered out. Games and meeting apps: pick \
                             the same device as the microphone.",
                            theme::small(),
                            TEXT,
                        );
                    });
                });
        });
    }

    fn volume_cards(&mut self, ui: &mut Ui) {
        let gap = 14.0;
        let w = (ui.available_width() - 2.0 * gap) / 3.0;
        ui.with_layout(Layout::left_to_right(Align::Min), |ui| {
            ui.spacing_mut().item_spacing.x = gap;
            // Microphone
            card_column(ui, w, |ui| {
                let on = self.cfg.mic_on;
                let value = if on { format!("{}%", self.cfg.mic_volume) } else { "Muted".into() };
                card_header(
                    ui,
                    if on { icons::MICROPHONE } else { icons::MICROPHONE_SLASH },
                    if on { ACCENT } else { BAD },
                    "Microphone",
                    &value,
                    if on { MUTED } else { BAD },
                );
                ui.add_space(10.0);
                if widgets::slider(ui, &mut self.cfg.mic_volume, 200, if on { ACCENT } else { DIM }, None) {
                    self.apply_gains();
                    self.save_soon();
                }
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    widgets::meter(ui, self.meter);
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let mut mic_on = self.cfg.mic_on;
                        if widgets::switch(ui, &mut mic_on, ACCENT).changed() {
                            self.cfg.mic_on = mic_on;
                            self.core.audio.mic_on.store(mic_on, std::sync::atomic::Ordering::Relaxed);
                            self.save_now();
                        }
                        widgets::label(ui, "Mic on", theme::small(), MUTED);
                    });
                });
            });
            // Others hear
            card_column(ui, w, |ui| {
                card_header(
                    ui,
                    icons::SPEAKER_HIGH,
                    ACCENT,
                    "Others hear",
                    &format!("{}%", self.cfg.sfx_volume),
                    MUTED,
                );
                ui.add_space(10.0);
                if widgets::slider(ui, &mut self.cfg.sfx_volume, 200, ACCENT, None) {
                    self.apply_gains();
                    self.save_soon();
                }
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    ui.set_min_height(22.0);
                    widgets::label(ui, "Sound volume in Discord, games & calls", theme::small(), DIM);
                });
            });
            // You hear
            card_column(ui, w, |ui| {
                let on = self.cfg.monitor_on;
                card_header(ui, icons::HEADPHONES, ACCENT, "You hear", &format!("{}%", self.cfg.mon_volume), MUTED);
                ui.add_space(10.0);
                if widgets::slider(ui, &mut self.cfg.mon_volume, 200, if on { ACCENT } else { DIM }, None) {
                    self.apply_gains();
                    self.save_soon();
                }
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    widgets::label(ui, "Sounds in your headset", theme::small(), DIM);
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let mut mon_on = self.cfg.monitor_on;
                        if widgets::switch(ui, &mut mon_on, ACCENT).changed() {
                            self.cfg.monitor_on = mon_on;
                            self.core.audio.mon_on.store(mon_on, std::sync::atomic::Ordering::Relaxed);
                            self.save_now();
                        }
                    });
                });
            });
        });
    }

    fn board_header(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            ui.set_min_height(36.0);
            if widgets::tab(ui, "Sounds", Some(&self.names.len().to_string()), self.tab == Tab::Sounds, None).clicked()
            {
                self.tab = Tab::Sounds;
            }
            ui.add_space(14.0);
            let dot = self.cfg.voice.enabled.then_some(GOOD);
            if widgets::tab(ui, "Voice changer", None, self.tab == Tab::Voice, dot).clicked() {
                self.tab = Tab::Voice;
            }
            if self.tab == Tab::Voice {
                self.voice_header_controls(ui);
                return;
            }
            ui.add_space(10.0);
            widgets::label(ui, "Right-click a pad for more", theme::small(), DIM);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if widgets::pill(ui, Some(icons::PLUS), "Add sounds", PillStyle::PRIMARY).clicked() {
                    self.add_sounds();
                }
                if widgets::pill(ui, Some(icons::SCISSORS), "Crop a song", PillStyle::PLAIN).clicked() {
                    self.crop_song();
                }
                if widgets::pill(ui, Some(icons::FOLDER_OPEN), "", PillStyle::PLAIN)
                    .on_hover_text("Open the sounds folder")
                    .clicked()
                {
                    platform::open_folder(&self.paths.sounds);
                }
                self.search_box(ui);
            });
        });
    }

    fn search_box(&mut self, ui: &mut Ui) {
        widgets::card(TILE, 11, 0).inner_margin(egui::Margin::symmetric(12, 7)).show(ui, |ui| {
            ui.set_width(226.0);
            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                widgets::label(ui, icons::MAGNIFYING_GLASS, theme::icon_small(), DIM);
                let resp = ui.add(
                    egui::TextEdit::singleline(&mut self.search)
                        .id(egui::Id::unique("search"))
                        .hint_text(RichText::new("Search sounds").color(DIM))
                        .frame(egui::Frame::NONE)
                        .font(theme::body())
                        .text_color(TEXT)
                        .desired_width(f32::INFINITY),
                );
                if resp.has_focus() && ui.input(|i| i.key_pressed(Key::Escape)) {
                    self.search.clear();
                    resp.surrender_focus();
                }
            });
        });
    }

    fn footer(&mut self, ui: &mut Ui) {
        let (text, color) = match &self.toast {
            Some(t) => (t.text.clone(), t.color),
            None => self.base_status.clone(),
        };
        ui.set_min_height(18.0);
        widgets::wrapped(ui, text, theme::small(), color);
    }

    fn drop_hint(ctx: &egui::Context) {
        if ctx.input(|i| i.raw.hovered_files.is_empty()) {
            return;
        }
        let rect = ctx.content_rect().shrink(6.0);
        let painter = ctx.layer_painter(egui::LayerId::new(egui::Order::Foreground, egui::Id::unique("drop")));
        painter.rect(rect, 18.0, BG.gamma_multiply(0.7), egui::Stroke::new(2.0, ACCENT), egui::StrokeKind::Inside);
        painter.text(rect.center(), egui::Align2::CENTER_CENTER, "Drop to add sounds", theme::h2(), TEXT);
    }
}

fn card_column(ui: &mut Ui, width: f32, add: impl FnOnce(&mut Ui)) {
    ui.allocate_ui_with_layout(vec2(width, 0.0), Layout::top_down(Align::Min), |ui| {
        widgets::card(CARD, 18, 18).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.set_min_height(98.0); // all three cards line up
            ui.spacing_mut().item_spacing = vec2(8.0, 0.0);
            add(ui);
        });
    });
}

fn card_header(ui: &mut Ui, icon: &str, icon_color: Color32, title: &str, value: &str, value_color: Color32) {
    ui.horizontal(|ui| {
        widgets::label(ui, icon, theme::icon(), icon_color);
        ui.add_space(2.0);
        widgets::label(ui, title, theme::body_bold(), TEXT);
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            widgets::label(ui, value, theme::body(), value_color);
        });
    });
}

/// Gives the window a dark title bar on Windows.
fn style_title_bar(cc: &eframe::CreationContext<'_>) {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    if let Ok(handle) = cc.window_handle()
        && let RawWindowHandle::Win32(h) = handle.as_raw()
    {
        platform::style_title_bar(h.hwnd.get(), [BG.r(), BG.g(), BG.b()]);
    }
}

impl SoundSettings {
    fn volume_text(&self) -> String {
        format!("{}%", self.volume)
    }
}
