//! The clip editor: pick part of a song on its waveform and add it to the board.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, channel};
use std::sync::{Arc, Mutex};

use egui::{Align, Align2, CursorIcon, Key, Layout, Mesh, Rect, Sense, Stroke, Ui, pos2, vec2};

use super::icons;
use super::theme::{self, ACCENT, BAD, BG, BORDER, DIM, MUTED, TEXT, TILE, WHITE};
use super::widgets::{self, PillStyle};
use crate::audio::SR;
use crate::audio::decode::{decode_file, probe_duration};
use crate::audio::encode::{clip_extension, save_clip};
use crate::audio::engine::Shared;
use crate::audio::mixer::{PREVIEW_KEY, SoundData};
use crate::library::{clean_name, unique_path};
use crate::player::{Kind, LONG_SOUND_SECONDS};

/// Frames per waveform overview block.
const BLOCK: usize = 256;
const MAX_EDIT_SECONDS: f64 = 20.0 * 60.0;
const MIN_SEL: usize = SR as usize / 20; // 50 ms
const MIN_VIEW: f64 = SR as f64 / 2.0; // 0.5 s
const WAVE_H: f32 = 200.0;
const RULER_H: f32 = 22.0;
const OVERVIEW_H: f32 = 34.0;

pub enum Outcome {
    Open,
    Cancelled,
    Added(String),
}

struct Loaded {
    data: Arc<[f32]>,
    bmin: Vec<f32>,
    bmax: Vec<f32>,
}

#[derive(Clone, Copy)]
enum Drag {
    Start,
    End,
    Move(f64),
    New(f64),
}

type LoadSlot = Arc<Mutex<Option<Result<Loaded, String>>>>;

pub struct Cropper {
    path: PathBuf,
    default_name: String,
    name: String,
    loading: Option<LoadSlot>,
    clip: Option<Loaded>,
    error: Option<String>,
    n: usize,
    sel: [usize; 2],
    view: [f64; 2],
    drag: Option<Drag>,
    press_x: f32,
    moved: bool,
    preview_from: usize,
    fade: bool,
    start_text: String,
    end_text: String,
    saving: Option<Receiver<Result<String, String>>>,
}

pub fn fmt_time(seconds: f64, decimals: usize) -> String {
    let seconds = seconds.max(0.0);
    let m = (seconds / 60.0).floor();
    let s = seconds - 60.0 * m;
    if decimals == 0 {
        format!("{m}:{:02}", s.floor() as u32)
    } else {
        format!("{m}:{s:0width$.decimals$}", width = 3 + decimals)
    }
}

/// "12.5", "0:12.5" or "1:02" -> seconds.
pub fn parse_time(text: &str) -> Option<f64> {
    let text = text.trim().replace(',', ".");
    match text.rsplit_once(':') {
        Some((m, s)) => {
            let m: f64 = if m.is_empty() { 0.0 } else { m.parse::<u32>().ok()?.into() };
            Some(m * 60.0 + s.parse::<f64>().ok()?)
        }
        None => text.parse().ok(),
    }
}

impl Cropper {
    pub fn new(path: PathBuf, default_name: String) -> Self {
        let slot: LoadSlot = Arc::default();
        let out = slot.clone();
        let p = path.clone();
        std::thread::spawn(move || {
            let result = load(&p);
            if let Err(e) = &result {
                log::warn!("editor can't open {}: {e}", p.display());
            }
            if let Ok(mut s) = out.lock() {
                *s = Some(result);
            }
        });
        Self {
            path,
            name: default_name.clone(),
            default_name,
            loading: Some(slot),
            clip: None,
            error: None,
            n: 0,
            sel: [0, 0],
            view: [0.0, 1.0],
            drag: None,
            press_x: 0.0,
            moved: false,
            preview_from: 0,
            fade: true,
            start_text: String::new(),
            end_text: String::new(),
            saving: None,
        }
    }

    fn poll_loading(&mut self) {
        let Some(slot) = &self.loading else { return };
        let Some(result) = slot.lock().ok().and_then(|mut s| s.take()) else { return };
        self.loading = None;
        match result {
            Err(e) => {
                self.error =
                    Some(format!("Couldn't open this file.\n{e}\n\nSupported: mp3, wav, ogg, opus, flac, aiff."));
            }
            Ok(clip) => {
                self.n = clip.data.len() / 2;
                self.sel = if self.n as f64 <= LONG_SOUND_SECONDS * f64::from(SR) {
                    [0, self.n]
                } else {
                    // a five second selection where the audio first gets going (skips silent intros)
                    let env: Vec<f32> = clip.bmin.iter().zip(&clip.bmax).map(|(a, b)| a.abs().max(b.abs())).collect();
                    let top = env.iter().copied().fold(0.0f32, f32::max);
                    let s = env.iter().position(|&e| e >= top * 0.3).unwrap_or(0) * BLOCK;
                    [s, (s + 5 * SR as usize).min(self.n)]
                };
                self.view = [0.0, self.n as f64];
                self.clip = Some(clip);
            }
        }
    }

    fn f2x(&self, frame: f64, rect: Rect) -> f32 {
        let [v0, v1] = self.view;
        rect.left() + ((frame - v0) / (v1 - v0).max(1.0)) as f32 * rect.width()
    }

    fn x2f(&self, x: f32, rect: Rect) -> f64 {
        let [v0, v1] = self.view;
        v0 + f64::from((x - rect.left()) / rect.width().max(1.0)) * (v1 - v0)
    }

    fn set_view(&mut self, start: f64, span: f64) {
        let n = self.n as f64;
        let span = span.max(MIN_VIEW).min(n);
        let start = start.max(0.0).min(n - span);
        self.view = [start, start + span];
    }

    /// Min/max per pixel column for frames `f0..f1`.
    fn columns(&self, f0: f64, f1: f64, cols: usize) -> Vec<(f32, f32)> {
        let Some(clip) = &self.clip else { return Vec::new() };
        let f0 = f0.max(0.0);
        let f1 = f1.min(self.n as f64).max(f0 + 1.0);
        let per = (f1 - f0) / cols as f64;
        (0..cols)
            .map(|c| {
                let a = (f0 + c as f64 * per) as usize;
                let b = ((f0 + (c + 1) as f64 * per) as usize).max(a + 1).min(self.n);
                if a >= b {
                    return (0.0, 0.0);
                }
                if per >= 2.0 * BLOCK as f64 {
                    let (ba, bb) = (a / BLOCK, b.div_ceil(BLOCK).max(a / BLOCK + 1).min(clip.bmin.len()));
                    let mn = clip.bmin[ba..bb].iter().copied().fold(f32::MAX, f32::min);
                    let mx = clip.bmax[ba..bb].iter().copied().fold(f32::MIN, f32::max);
                    (mn, mx)
                } else {
                    clip.data[a * 2..b * 2]
                        .chunks_exact(2)
                        .map(|f| 0.5 * (f[0] + f[1]))
                        .fold((f32::MAX, f32::MIN), |(mn, mx), v| (mn.min(v), mx.max(v)))
                }
            })
            .collect()
    }

    fn sync_fields(&mut self, ctx: &egui::Context) {
        let focused = |id: &str| ctx.memory(|m| m.has_focus(egui::Id::unique(id)));
        if !focused("crop-start") {
            self.start_text = fmt_time(self.sel[0] as f64 / f64::from(SR), 2);
        }
        if !focused("crop-end") {
            self.end_text = fmt_time(self.sel[1] as f64 / f64::from(SR), 2);
        }
    }

    fn commit_fields(&mut self) {
        let sr = f64::from(SR);
        if let (Some(s), Some(t)) = (parse_time(&self.start_text), parse_time(&self.end_text)) {
            let s = ((s * sr).max(0.0) as usize).min(self.n);
            let t = ((t * sr).max(0.0) as usize).min(self.n);
            if t >= s + MIN_SEL {
                self.sel = [s, t];
            }
        }
        self.start_text = fmt_time(self.sel[0] as f64 / sr, 2);
        self.end_text = fmt_time(self.sel[1] as f64 / sr, 2);
    }

    fn play(&mut self, audio: &Shared, start: usize, end: usize, toast: &mut dyn FnMut(String, Kind)) {
        let Some(clip) = &self.clip else { return };
        if end <= start {
            return;
        }
        let slice: SoundData = clip.data[start * 2..end * 2].into();
        let g = audio.mon_gain.get();
        if audio.preview(slice, if g > 0.05 { g } else { 0.5 }) {
            self.preview_from = start;
        } else {
            toast("Pick your headphones in the audio setup to hear previews.".into(), Kind::Warn);
        }
    }

    fn toggle_preview(&mut self, audio: &Shared, toast: &mut dyn FnMut(String, Kind)) {
        if audio.monitor_position(PREVIEW_KEY).is_some() {
            audio.stop_key(PREVIEW_KEY);
        } else {
            let [s, t] = self.sel;
            self.play(audio, s, t, toast);
        }
    }

    fn start_saving(&mut self, sounds_dir: &Path) {
        if self.saving.is_some() {
            return;
        }
        self.commit_fields();
        let Some(clip) = &self.clip else { return };
        let [s, t] = self.sel;
        let mut data: Vec<f32> = clip.data[s * 2..t * 2].to_vec();
        let frames = data.len() / 2;
        // tiny fades so the clip never starts or ends with a click
        let fade_in = (frames / 2).min((0.006 * f64::from(SR)) as usize);
        let fade_out = (frames / 2).min(((if self.fade { 0.35 } else { 0.006 }) * f64::from(SR)) as usize);
        for i in 0..fade_in {
            let g = i as f32 / fade_in as f32;
            data[i * 2] *= g;
            data[i * 2 + 1] *= g;
        }
        for i in 0..fade_out {
            let g = i as f32 / fade_out as f32;
            let j = frames - 1 - i;
            data[j * 2] *= g;
            data[j * 2 + 1] *= g;
        }
        let mut name = clean_name(&self.name);
        if name.is_empty() {
            name = clean_name(&self.default_name);
        }
        if name.is_empty() {
            name = "Clip".into();
        }
        let dest = unique_path(&sounds_dir.join(format!("{name}.{}", clip_extension(frames))));
        let (tx, rx) = channel();
        self.saving = Some(rx);
        std::thread::spawn(move || {
            let result = save_clip(&dest, &data)
                .map(|()| dest.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default())
                .map_err(|e| {
                    log::error!("saving clip: {e:#}");
                    format!("Couldn't save the clip: {e}")
                });
            let _ = tx.send(result);
        });
    }

    /// Draws the editor inside a modal. Returns whether it should stay open.
    pub fn show(
        &mut self,
        ui: &mut Ui,
        audio: &Shared,
        sounds_dir: &Path,
        toast: &mut dyn FnMut(String, Kind),
    ) -> Outcome {
        self.poll_loading();
        let ctx = ui.ctx().clone();
        if self.loading.is_some() || self.saving.is_some() {
            ctx.request_repaint_after(std::time::Duration::from_millis(40));
        }
        if let Some(rx) = &self.saving
            && let Ok(result) = rx.try_recv()
        {
            self.saving = None;
            match result {
                Ok(file) => {
                    audio.stop_key(PREVIEW_KEY);
                    return Outcome::Added(file);
                }
                Err(e) => toast(e, Kind::Bad),
            }
        }
        // Space and Enter belong to whichever text field is being typed in; Enter in the name
        // field still adds the clip, like before.
        let focus = ctx.memory(egui::Memory::focused);
        let field = |id: &str| focus == Some(egui::Id::unique(id));
        let in_time_field = field("crop-start") || field("crop-end");
        let in_text_field = in_time_field || field("crop-name");
        if self.clip.is_some() {
            self.sync_fields(&ctx);
        }
        let mut outcome = Outcome::Open;
        let mut want_add = false;

        // header
        ui.horizontal(|ui| {
            widgets::label(ui, icons::SCISSORS, theme::icon(), ACCENT);
            widgets::label(ui, "Crop a sound", theme::h2(), TEXT);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let file = self.path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                let text = if self.n > 0 {
                    format!("{file}  ·  {}", fmt_time(self.n as f64 / f64::from(SR), 0))
                } else {
                    file
                };
                ui.add(egui::Label::new(super::text::job(&text, theme::small(), MUTED)).truncate());
            });
        });
        ui.add_space(14.0);

        // waveform card
        widgets::card(TILE, 14, 10).show(ui, |ui| {
            ui.set_width(ui.available_width());
            self.waveform(ui, audio, toast);
            ui.add_space(8.0);
            self.overview(ui);
        });
        ui.add_space(14.0);

        // selection row
        let enabled = self.clip.is_some() && self.saving.is_none();
        ui.add_enabled_ui(enabled, |ui| {
            ui.horizontal(|ui| {
                for (label, id, which) in [("Start", "crop-start", 0), ("End", "crop-end", 1)] {
                    widgets::label(ui, label, theme::small(), MUTED);
                    let text = if which == 0 { &mut self.start_text } else { &mut self.end_text };
                    let resp = ui.add(
                        egui::TextEdit::singleline(text)
                            .id(egui::Id::unique(id))
                            .font(theme::body_bold())
                            .align(Align2::CENTER_CENTER)
                            .desired_width(92.0),
                    );
                    if resp.lost_focus() {
                        self.commit_fields();
                    }
                    ui.add_space(6.0);
                }
                widgets::label(ui, "Length", theme::small(), MUTED);
                widgets::label(
                    ui,
                    format!("{:.2} s", (self.sel[1] - self.sel[0]) as f64 / f64::from(SR)),
                    theme::body_bold(),
                    TEXT,
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    widgets::switch(ui, &mut self.fade, ACCENT);
                    widgets::label(ui, "Fade out", theme::small(), MUTED);
                    ui.add_space(8.0);
                    if widgets::pill(
                        ui,
                        Some(icons::MAGNIFYING_GLASS_PLUS),
                        "Zoom to selection",
                        PillStyle::PLAIN.small(),
                    )
                    .clicked()
                    {
                        let len = (self.sel[1] - self.sel[0]) as f64;
                        let span = len * 1.3;
                        self.set_view(self.sel[0] as f64 - (span - len) / 2.0, span);
                    }
                    if widgets::pill(ui, Some(icons::MAGNIFYING_GLASS_MINUS), "Show all", PillStyle::PLAIN.small())
                        .clicked()
                    {
                        self.set_view(0.0, self.n as f64);
                    }
                    if widgets::pill(ui, Some(icons::SELECTION_ALL), "Select all", PillStyle::PLAIN.small()).clicked() {
                        self.sel = [0, self.n];
                    }
                });
            });
        });
        ui.add_space(16.0);

        // actions row
        ui.horizontal(|ui| {
            ui.add_enabled_ui(enabled, |ui| {
                if widgets::pill(ui, Some(icons::PLAY), "Preview", PillStyle::PLAIN).clicked() {
                    let [s, t] = self.sel;
                    self.play(audio, s, t, toast);
                }
                if widgets::pill(ui, Some(icons::STOP), "", PillStyle::PLAIN)
                    .on_hover_text("Stop the preview")
                    .clicked()
                {
                    audio.stop_key(PREVIEW_KEY);
                }
            });
            ui.add_space(12.0);
            widgets::label(ui, "Name", theme::small(), MUTED);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let label = if self.saving.is_some() { "Saving…" } else { "Add to soundboard" };
                let add = ui
                    .add_enabled_ui(enabled, |ui| widgets::pill(ui, Some(icons::PLUS), label, PillStyle::PRIMARY))
                    .inner;
                want_add |= add.clicked();
                if widgets::pill(ui, None, "Cancel", PillStyle::PLAIN).clicked() {
                    outcome = Outcome::Cancelled;
                }
                let name = ui.add(
                    egui::TextEdit::singleline(&mut self.name)
                        .id(egui::Id::unique("crop-name"))
                        .desired_width(f32::INFINITY)
                        .margin(vec2(8.0, 8.0)),
                );
                if name.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                    want_add = true;
                }
            });
        });
        ui.add_space(14.0);
        ui.vertical_centered(|ui| {
            widgets::label(
                ui,
                "Drag on the waveform to select  ·  drag the edges to fine-tune  ·  click anywhere to listen from there",
                theme::small(),
                DIM,
            );
            widgets::label(ui, "Scroll = zoom   ·   Shift + scroll = move   ·   Space = preview   ·   Enter = add   ·   Esc = cancel", theme::small(), DIM);
        });

        // keyboard
        if enabled && !in_text_field && ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, Key::Space)) {
            self.toggle_preview(audio, toast);
        }
        if enabled && !in_time_field && ui.input(|i| i.key_pressed(Key::Enter)) {
            want_add = true;
        }
        if ui.input(|i| i.key_pressed(Key::Escape)) && self.saving.is_none() {
            outcome = Outcome::Cancelled;
        }
        if want_add && enabled {
            self.start_saving(sounds_dir);
        }
        if matches!(outcome, Outcome::Cancelled) {
            audio.stop_key(PREVIEW_KEY);
        }
        outcome
    }

    fn waveform(&mut self, ui: &mut Ui, audio: &Shared, toast: &mut dyn FnMut(String, Kind)) {
        let (outer, resp) = ui.allocate_exact_size(vec2(ui.available_width(), WAVE_H), Sense::click_and_drag());
        let rect = Rect::from_min_size(outer.min, vec2(outer.width(), WAVE_H - RULER_H));
        let p = ui.painter_at(outer);
        let Some(_) = &self.clip else {
            let (text, color) = match &self.error {
                Some(e) => (e.clone(), BAD),
                None => ("Loading…".to_owned(), MUTED),
            };
            let galley = p.layout(text, theme::body(), color, outer.width() - 40.0);
            let pos = outer.center() - galley.size() / 2.0;
            p.galley(pos, galley, color);
            return;
        };
        let sel_wave = theme::blend(ACCENT, WHITE, 0.3);
        let handle = theme::blend(ACCENT, WHITE, 0.45);

        // mouse
        let pointer = resp.hover_pos();
        let pressed = ui.input(|i| i.pointer.primary_pressed());
        let released = ui.input(|i| i.pointer.primary_released());
        let xs = self.f2x(self.sel[0] as f64, rect);
        let xe = self.f2x(self.sel[1] as f64, rect);
        if let Some(pos) = pointer.filter(|_| pressed) {
            let f = self.x2f(pos.x, rect);
            self.press_x = pos.x;
            self.moved = false;
            self.drag = Some(if (pos.x - xs).abs() <= 8.0 && (pos.x - xs).abs() <= (pos.x - xe).abs() {
                Drag::Start
            } else if (pos.x - xe).abs() <= 8.0 {
                Drag::End
            } else if xs < pos.x && pos.x < xe {
                Drag::Move(f - self.sel[0] as f64)
            } else {
                Drag::New(f)
            });
        }
        if let (Some(drag), Some(pos)) = (self.drag, ui.input(|i| i.pointer.interact_pos())) {
            if (pos.x - self.press_x).abs() > 3.0 {
                self.moved = true;
            }
            if self.moved && ui.input(|i| i.pointer.primary_down()) {
                let n = self.n as f64;
                let f = self.x2f(pos.x, rect).clamp(0.0, n);
                let (mut s, mut t) = (self.sel[0] as f64, self.sel[1] as f64);
                let min = MIN_SEL as f64;
                match drag {
                    Drag::Start => s = f.min(t - min),
                    Drag::End => t = f.max(s + min),
                    Drag::Move(r) => {
                        let len = t - s;
                        s = (f - r).clamp(0.0, n - len);
                        t = s + len;
                    }
                    Drag::New(anchor) => {
                        (s, t) = if anchor <= f { (anchor, f) } else { (f, anchor) };
                        if t - s < min {
                            t = (s + min).min(n);
                        }
                    }
                }
                self.sel = [s.max(0.0) as usize, (t as usize).min(self.n)];
            }
            if released {
                if !self.moved && resp.hovered() {
                    // a plain click: listen from there
                    let f = (self.x2f(pos.x, rect).max(0.0) as usize).min(self.n.saturating_sub(1));
                    let end = if self.sel[0] <= f && f < self.sel[1] { self.sel[1] } else { self.n };
                    self.play(audio, f, end, toast);
                }
                self.drag = None;
            }
        }
        if let Some(pos) = pointer {
            let icon = if self.drag.is_some() && self.moved {
                CursorIcon::Grabbing
            } else if (pos.x - xs).abs().min((pos.x - xe).abs()) <= 8.0 {
                CursorIcon::ResizeHorizontal
            } else if xs < pos.x && pos.x < xe {
                CursorIcon::Grab
            } else {
                CursorIcon::Crosshair
            };
            ui.ctx().set_cursor_icon(icon);
            // scroll = zoom, shift + scroll = move
            for e in ui.input(|i| i.events.clone()) {
                if let egui::Event::MouseWheel { delta, modifiers, .. } = e {
                    let d = if delta.y == 0.0 { delta.x } else { delta.y };
                    if d == 0.0 {
                        continue;
                    }
                    let [v0, v1] = self.view;
                    let span = v1 - v0;
                    if modifiers.shift {
                        self.set_view(v0 - span * 0.12 * f64::from(d.signum()), span);
                    } else {
                        let new = (span * if d > 0.0 { 0.8 } else { 1.25 }).clamp(MIN_VIEW, self.n as f64);
                        let at = self.x2f(pos.x, rect);
                        let frac = f64::from((pos.x - rect.left()) / rect.width().max(1.0));
                        self.set_view(at - frac * new, new);
                    }
                }
            }
        }

        // drawing
        let w = rect.width().max(1.0) as usize;
        let mid = rect.center().y;
        let amp = rect.height() / 2.0 - 8.0;
        let (x0, x1) = (self.f2x(self.sel[0] as f64, rect), self.f2x(self.sel[1] as f64, rect));
        p.rect_filled(Rect::from_x_y_ranges(x0..=x1, rect.y_range()), 0.0, theme::blend(TILE, ACCENT, 0.12));
        p.hline(rect.x_range(), mid, Stroke::new(1.0, BORDER));
        let cols = self.columns(self.view[0], self.view[1], w);
        let mut mesh = Mesh::default();
        for (i, (mn, mx)) in cols.iter().enumerate() {
            let x = rect.left() + i as f32;
            let top = mid - mx.clamp(-1.0, 1.0) * amp;
            let bot = (mid - mn.clamp(-1.0, 1.0) * amp).max(top + 1.0);
            let color = if x >= x0 && x <= x1 { sel_wave } else { DIM };
            mesh.add_colored_rect(Rect::from_min_max(pos2(x, top), pos2(x + 1.0, bot)), color);
        }
        p.add(mesh);
        for x in [x0, x1] {
            if x > rect.left() - 12.0 && x < rect.right() + 12.0 {
                p.vline(x, rect.y_range(), Stroke::new(2.0, handle));
                p.rect_filled(Rect::from_center_size(pos2(x, mid), vec2(10.0, 32.0)), 5.0, handle);
            }
        }
        // playhead
        if let Some(pos) = audio.monitor_position(PREVIEW_KEY) {
            let frame = (self.preview_from + pos) as f64;
            let mut x = self.f2x(frame, rect);
            if x > rect.right() - 4.0 && self.drag.is_none() {
                let span = self.view[1] - self.view[0];
                self.set_view(frame - span * 0.1, span);
                x = self.f2x(frame, rect);
            }
            p.vline(x, rect.y_range(), Stroke::new(2.0, WHITE));
            ui.ctx().request_repaint();
        }
        self.ruler(&p, rect);
    }

    fn ruler(&self, p: &egui::Painter, rect: Rect) {
        let [v0, v1] = self.view;
        let sr = f64::from(SR);
        let secs = (v1 - v0) / sr;
        let w = f64::from(rect.width());
        let step = [0.1, 0.25, 0.5, 1.0, 2.0, 5.0, 10.0, 15.0, 30.0, 60.0, 120.0, 300.0]
            .into_iter()
            .find(|s| w / (secs / s) >= 80.0)
            .unwrap_or(600.0);
        let mut t = (v0 / sr / step).ceil() * step;
        while t * sr <= v1 {
            let x = self.f2x(t * sr, rect);
            p.vline(x, rect.bottom()..=rect.bottom() + 5.0, Stroke::new(1.0, DIM));
            p.text(
                pos2(x + 3.0, rect.bottom() + 13.0),
                Align2::LEFT_CENTER,
                fmt_time(t, usize::from(step < 1.0)),
                theme::small(),
                DIM,
            );
            t += step;
        }
    }

    fn overview(&mut self, ui: &mut Ui) {
        let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), OVERVIEW_H), Sense::click_and_drag());
        let p = ui.painter_at(rect);
        let bg = theme::blend(TILE, BG, 0.5);
        p.rect_filled(rect, 4.0, bg);
        if self.clip.is_none() || self.n == 0 {
            return;
        }
        if resp.hovered() {
            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        }
        if let Some(pos) = resp.interact_pointer_pos().filter(|_| resp.is_pointer_button_down_on()) {
            let span = self.view[1] - self.view[0];
            let at = f64::from((pos.x - rect.left()) / rect.width()) * self.n as f64;
            self.set_view(at - span / 2.0, span);
        }
        let n = self.n as f32;
        let w = rect.width();
        let sx = |f: f64| rect.left() + f as f32 / n * w;
        p.rect_filled(
            Rect::from_x_y_ranges(sx(self.sel[0] as f64)..=sx(self.sel[1] as f64), rect.y_range()),
            0.0,
            theme::blend(bg, ACCENT, 0.35),
        );
        let mid = rect.center().y;
        let amp = rect.height() / 2.0 - 3.0;
        let mut mesh = Mesh::default();
        for (i, (mn, mx)) in self.columns(0.0, self.n as f64, w.max(1.0) as usize).iter().enumerate() {
            let x = rect.left() + i as f32;
            let top = mid - mx.clamp(-1.0, 1.0) * amp;
            let bot = (mid - mn.clamp(-1.0, 1.0) * amp).max(top + 1.0);
            mesh.add_colored_rect(Rect::from_min_max(pos2(x, top), pos2(x + 1.0, bot)), DIM);
        }
        p.add(mesh);
        let (vx0, vx1) = (sx(self.view[0]), sx(self.view[1]));
        if vx1 - vx0 < w - 2.0 {
            p.rect_stroke(
                Rect::from_x_y_ranges(vx0..=vx1.max(vx0 + 3.0), rect.top() + 1.0..=rect.bottom() - 1.0),
                0.0,
                Stroke::new(1.0, TEXT),
                egui::StrokeKind::Inside,
            );
        }
    }
}

fn load(path: &Path) -> Result<Loaded, String> {
    if let Some(d) = probe_duration(path).filter(|&d| d > MAX_EDIT_SECONDS) {
        return Err(format!("It's {} long — the editor handles up to 20 minutes.", fmt_time(d, 0)));
    }
    let data = decode_file(path).map_err(|e| e.to_string())?;
    if data.len() as f64 / 2.0 > MAX_EDIT_SECONDS * f64::from(SR) {
        return Err("It's longer than 20 minutes — the editor handles up to 20 minutes.".into());
    }
    let mut bmin = Vec::with_capacity(data.len() / 2 / BLOCK + 1);
    let mut bmax = Vec::with_capacity(bmin.capacity());
    for block in data.chunks(BLOCK * 2) {
        let (mn, mx) = block
            .chunks_exact(2)
            .map(|f| 0.5 * (f[0] + f[1]))
            .fold((f32::MAX, f32::MIN), |(a, b), v| (a.min(v), b.max(v)));
        bmin.push(mn);
        bmax.push(mx);
    }
    Ok(Loaded { data: data.into(), bmin, bmax })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times_format_and_parse_like_before() {
        assert_eq!(fmt_time(83.456, 2), "1:23.46");
        assert_eq!(fmt_time(5.0, 2), "0:05.00");
        assert_eq!(fmt_time(83.9, 0), "1:23");
        assert_eq!(fmt_time(0.25, 1), "0:00.2");
        assert_eq!(parse_time("12.5"), Some(12.5));
        assert_eq!(parse_time("1:02"), Some(62.0));
        assert_eq!(parse_time(":3,5"), Some(3.5));
        assert_eq!(parse_time("abc"), None);
    }
}
