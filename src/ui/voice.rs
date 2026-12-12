//! The voice changer page: the chosen voice with its sliders, and every voice by category.

use egui::text::TextWrapping;
use egui::{Align, Align2, Color32, CursorIcon, FontId, Layout, Rect, Sense, Stroke, StrokeKind, Ui, pos2, vec2};

use super::theme::{self, ACCENT, BG, CARD, DIM, GOOD, MUTED, SURFACE, TEXT, TILE, TILE_HOVER, WARN, WHITE};
use super::widgets::{self, PillStyle};
use super::{LoudmouthApp, Popup, Target, icons};
use crate::audio::voice::{CUSTOM, Category, PRESETS, Preset, Tweak, VoiceSettings, presets};
use crate::keys::Hotkey;
use crate::overlay::Corner;
use crate::player::Kind;

const TILE_H: f32 = 68.0;
const MIN_W: f32 = 210.0;
const GAP: f32 = 12.0;

#[derive(Clone, Copy)]
pub(super) enum VoiceMenuAction {
    Use,
    SetHotkey,
    RemoveHotkey,
    Reset,
    /// Add the voice to the quick-switch list, or take it off.
    Star,
}

fn category_color(c: Category) -> Color32 {
    theme::TILE_COLORS[c.color_index()]
}

/// Text cut to one line with an ellipsis.
fn one_line(ui: &Ui, text: &str, font: FontId, color: Color32, width: f32) -> std::sync::Arc<egui::Galley> {
    let mut job = super::text::job(text, font, color);
    job.wrap = TextWrapping { max_width: width, max_rows: 1, break_anywhere: true, overflow_character: Some('…') };
    ui.painter().layout_job(job)
}

impl LoudmouthApp {
    /// Changes the voice settings, applies them and saves them.
    fn update_voice(&mut self, change: impl FnOnce(&mut VoiceSettings)) {
        change(&mut self.cfg.voice);
        self.core.set_voice(self.cfg.voice.clone());
        self.save_soon();
    }

    fn use_voice(&mut self, id: &str) {
        let id = id.to_owned();
        self.update_voice(|v| {
            v.preset = id;
            v.enabled = true;
        });
    }

    pub(super) fn voice_changed_by_hotkey(&mut self, settings: VoiceSettings) {
        let msg = if settings.enabled {
            format!("Voice changer on: {}", settings.preset().name)
        } else {
            "Voice changer off".to_owned()
        };
        self.cfg.voice = settings;
        self.save_soon();
        self.toast(msg, Kind::Info, 2.5);
    }

    fn voice_hotkey_of(&self, id: &str) -> Option<Hotkey> {
        self.cfg.voice_hotkeys.get(id).copied()
    }

    /// The right-hand side of the header row on the voice page: the on/off hotkey and switch.
    pub(super) fn voice_header_controls(&mut self, ui: &mut Ui) {
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let mut on = self.cfg.voice.enabled;
            if widgets::switch(ui, &mut on, GOOD).changed() {
                self.update_voice(|v| v.enabled = on);
            }
            let (text, color) = if on { ("On", GOOD) } else { ("Off", MUTED) };
            widgets::label(ui, text, theme::body_bold(), color);
            ui.add_space(16.0);
            if self.cfg.voice_hotkey.is_some()
                && widgets::pill(ui, Some(icons::X), "", PillStyle::PLAIN.small())
                    .on_hover_text("Remove the on/off hotkey")
                    .clicked()
            {
                self.assign(&Target::VoiceToggle, None);
            }
            let label = if self.cfg.voice_hotkey.is_some() { "Change" } else { "Set hotkey" };
            if widgets::pill(ui, None, label, PillStyle::PLAIN.small()).clicked() {
                self.capture_hotkey(Target::VoiceToggle, "to switch the voice changer on and off".into(), false);
            }
            if let Some(hk) = self.cfg.voice_hotkey {
                widgets::chip(ui, &hk.to_string(), theme::small_bold(), TEXT, TILE, vec2(10.0, 5.0));
            }
            widgets::label(ui, "On/off hotkey", theme::small(), MUTED);
        });
    }

    pub(super) fn voice_page(&mut self, ui: &mut Ui) {
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            ui.spacing_mut().item_spacing = vec2(8.0, 0.0);
            let width = ui.available_width() - 4.0;
            ui.set_width(width);
            self.voice_notice(ui);
            self.current_voice_card(ui);
            ui.add_space(12.0);
            self.quick_switch_card(ui);
            ui.add_space(20.0);
            for category in Category::ALL {
                self.voice_section(ui, category);
            }
            ui.add_space(8.0);
        });
    }

    fn voice_notice(&mut self, ui: &mut Ui) {
        let (text, button) = if !self.engine.mic_active {
            (
                "The voice changer works on your microphone on its way to the virtual cable. Pick both in the audio setup.",
                true,
            )
        } else if !self.cfg.mic_on {
            ("Your mic is switched off, so nobody hears your voice. Turn on “Mic on” above.", false)
        } else {
            return;
        };
        egui::Frame::new()
            .fill(theme::blend(SURFACE, WARN, 0.10))
            .corner_radius(10)
            .inner_margin(egui::Margin::symmetric(12, 10))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.allocate_ui_with_layout(
                    vec2(ui.available_width(), 30.0),
                    Layout::right_to_left(Align::Center),
                    |ui| {
                        if button
                            && widgets::pill(ui, Some(icons::GEAR_SIX), "Audio setup", PillStyle::PLAIN.small())
                                .clicked()
                        {
                            self.settings_open = true;
                        }
                        ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                            widgets::label(ui, icons::WARNING, theme::icon_small(), WARN);
                            widgets::wrapped(ui, text, theme::small(), TEXT);
                        });
                    },
                );
            });
        ui.add_space(12.0);
    }

    fn current_voice_card(&mut self, ui: &mut Ui) {
        let preset = self.cfg.voice.preset();
        let color = category_color(preset.category);
        let on = self.cfg.voice.enabled;
        widgets::card(CARD, 18, 18).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                let (rect, _) = ui.allocate_exact_size(vec2(52.0, 52.0), Sense::hover());
                let fill = if on { color } else { theme::blend(CARD, color, 0.25) };
                ui.painter().rect_filled(rect, 14.0, fill);
                ui.painter().text(
                    rect.center(),
                    Align2::CENTER_CENTER,
                    preset.icon,
                    FontId::proportional(26.0),
                    if on { WHITE } else { color },
                );
                ui.add_space(6.0);
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 2.0;
                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        widgets::label(ui, preset.name, theme::h2(), TEXT);
                        let (status, status_color) = if on { ("ON", GOOD) } else { ("OFF", DIM) };
                        let bg = theme::blend(CARD, status_color, 0.18);
                        widgets::chip(ui, status, theme::small_bold(), status_color, bg, vec2(7.0, 2.0));
                    });
                    widgets::label(ui, preset.blurb, theme::small(), MUTED);
                });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let mut hear = self.cfg.voice.hear;
                    if widgets::switch(ui, &mut hear, ACCENT)
                        .on_hover_text("Plays your voice in your headphones, as others hear it. Use headphones, not speakers, or it will echo.")
                        .changed()
                    {
                        self.update_voice(|v| v.hear = hear);
                    }
                    widgets::label(ui, "Hear yourself", theme::body(), TEXT);
                    widgets::label(ui, icons::HEADPHONES, theme::icon_small(), MUTED);
                });
            });
            ui.add_space(16.0);
            if preset.id == CUSTOM {
                self.custom_sliders(ui, color);
            } else {
                self.tweak_sliders(ui, preset, color);
            }
        });
    }

    fn is_starred(&self, id: &str) -> bool {
        self.cfg.voice_favorites.iter().any(|f| f == id)
    }

    fn toggle_star(&mut self, id: &str) {
        if self.is_starred(id) {
            self.cfg.voice_favorites.retain(|f| f != id);
        } else {
            self.cfg.voice_favorites.push(id.to_owned());
        }
        self.sync_quick();
        self.save_soon();
    }

    /// Switching voices without leaving the game: the step hotkeys and the card drawn on top of it.
    fn quick_switch_card(&mut self, ui: &mut Ui) {
        widgets::card(CARD, 18, 18).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                widgets::label(ui, icons::GAME_CONTROLLER, theme::icon_small(), ACCENT);
                widgets::label(ui, "In-game quick switch", theme::body_bold(), TEXT);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if widgets::pill(ui, Some(icons::PLAY), "Test", PillStyle::PLAIN.small())
                        .on_hover_text("Shows the card for a few seconds, where it will appear in game")
                        .clicked()
                    {
                        self.core.preview_overlay();
                    }
                    let mut corner = self.cfg.overlay_corner;
                    egui::ComboBox::from_id_salt("overlay-corner")
                        .width(128.0)
                        .selected_text(egui::RichText::new(corner.title()).color(TEXT))
                        .show_ui(ui, |ui| {
                            for c in Corner::ALL {
                                ui.selectable_value(&mut corner, c, c.title());
                            }
                        });
                    let mut on = self.cfg.overlay_on;
                    let switched = widgets::switch(ui, &mut on, ACCENT)
                        .on_hover_text("Shows the voice you switched to on top of the game for a moment")
                        .changed();
                    widgets::label(ui, "Show card in game", theme::small(), MUTED);
                    if switched || corner != self.cfg.overlay_corner {
                        self.cfg.overlay_on = on;
                        self.cfg.overlay_corner = corner;
                        self.sync_quick();
                        self.save_soon();
                    }
                });
            });
            ui.add_space(12.0);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
                let rows = [
                    ("Next voice", Target::VoiceNext, self.cfg.voice_next_hotkey, "to step to the next voice"),
                    ("Previous voice", Target::VoicePrevious, self.cfg.voice_prev_hotkey, "to step to the previous voice"),
                    ("Show list", Target::VoiceList, self.cfg.overlay_hotkey, "to show or hide the voice list in game"),
                ];
                for (label, target, hotkey, subject) in rows {
                    widgets::label(ui, label, theme::small(), MUTED);
                    let (text, color) = hotkey.map_or(("none".to_owned(), DIM), |h| (h.to_string(), TEXT));
                    widgets::chip(ui, &text, theme::small_bold(), color, TILE, vec2(10.0, 5.0));
                    let set = if hotkey.is_some() { "Change" } else { "Set" };
                    if widgets::pill(ui, None, set, PillStyle::PLAIN.small()).clicked() {
                        self.capture_hotkey(target.clone(), subject.into(), false);
                    }
                    if hotkey.is_some()
                        && widgets::pill(ui, Some(icons::X), "", PillStyle::PLAIN.small())
                            .on_hover_text("Remove this hotkey")
                            .clicked()
                    {
                        self.assign(&target, None);
                    }
                    ui.add_space(14.0);
                }
            });
            ui.add_space(10.0);
            let starred = self.cfg.voice_favorites.len();
            let which = match starred {
                0 => "Next and previous step through every voice. Right-click a voice and star it to step through just your favourites.".to_owned(),
                1 => "Next and previous step through your 1 starred voice. Right-click more voices to star them.".to_owned(),
                n => format!("Next and previous step through your {n} starred voices, in the order you starred them."),
            };
            widgets::wrapped(
                ui,
                format!("{which} The card can't draw over a game in exclusive fullscreen: use borderless or windowed mode."),
                theme::small(),
                DIM,
            );
        });
    }

    fn tweak_sliders(&mut self, ui: &mut Ui, preset: &'static Preset, color: Color32) {
        let mut t = self.cfg.voice.tweak(preset.id);
        let before = t;
        let gap = 28.0;
        let reset_w = 96.0;
        let col = ((ui.available_width() - 2.0 * gap - reset_w - 14.0) / 3.0).max(130.0);
        ui.with_layout(Layout::left_to_right(Align::Min), |ui| {
            ui.spacing_mut().item_spacing.x = gap;
            ui.allocate_ui_with_layout(vec2(col, 0.0), Layout::top_down(Align::Min), |ui| {
                let value = if t.pitch == 0 { "as designed".to_owned() } else { semitones(t.pitch) };
                slider_header(ui, "Pitch", &value);
                widgets::range_slider(ui, &mut t.pitch, (-12, 12), 0, 1, color, Some(col));
            });
            ui.allocate_ui_with_layout(vec2(col, 0.0), Layout::top_down(Align::Min), |ui| {
                let value = match t.size {
                    0 => "as designed".to_owned(),
                    n if n > 0 => format!("smaller {n:+}"),
                    n => format!("bigger {n}"),
                };
                slider_header(ui, "Size", &value);
                widgets::range_slider(ui, &mut t.size, (-12, 12), 0, 1, color, Some(col));
            });
            ui.allocate_ui_with_layout(vec2(col, 0.0), Layout::top_down(Align::Min), |ui| {
                slider_header(ui, "Effect strength", &format!("{}%", t.effects));
                widgets::range_slider(ui, &mut t.effects, (0, 200), 100, 5, color, Some(col));
            });
            ui.allocate_ui_with_layout(vec2(ui.available_width(), 50.0), Layout::right_to_left(Align::Center), |ui| {
                let changed = t != Tweak::default();
                let style =
                    if changed { PillStyle::PLAIN.small() } else { PillStyle { fg: DIM, ..PillStyle::PLAIN.small() } };
                if widgets::pill(ui, Some(icons::ARROW_COUNTER_CLOCKWISE), "Reset", style).clicked() && changed {
                    t = Tweak::default();
                }
            });
        });
        if t != before {
            let id = preset.id;
            self.update_voice(|v| v.set_tweak(id, t));
        }
    }

    fn custom_sliders(&mut self, ui: &mut Ui, color: Color32) {
        let mut custom = self.cfg.voice.custom;
        let before = custom;
        let cols = 3;
        let gap = 28.0;
        let col_w = (ui.available_width() - gap * (cols as f32 - 1.0)) / cols as f32;
        let mut sliders = custom.sliders();
        for row in sliders.chunks_mut(cols) {
            ui.with_layout(Layout::left_to_right(Align::Min), |ui| {
                ui.spacing_mut().item_spacing.x = gap;
                for (label, value, min, max) in row.iter_mut() {
                    ui.allocate_ui_with_layout(vec2(col_w, 0.0), Layout::top_down(Align::Min), |ui| {
                        let shown = match (*min < 0, **value) {
                            (true, 0) => "normal".to_owned(),
                            (true, v) => semitones(v),
                            (false, v) => format!("{v}%"),
                        };
                        slider_header(ui, label, &shown);
                        let notch = if *min < 0 { 0 } else { *min - 1 };
                        let step = if *min < 0 { 1 } else { 5 };
                        widgets::range_slider(ui, value, (*min, *max), notch, step, color, Some(col_w));
                    });
                }
            });
            ui.add_space(8.0);
        }
        ui.horizontal(|ui| {
            widgets::label(ui, "Mix and match: every slider stacks with the others.", theme::small(), DIM);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if widgets::pill(ui, Some(icons::ARROW_COUNTER_CLOCKWISE), "Start over", PillStyle::PLAIN.small())
                    .clicked()
                {
                    custom = VoiceSettings::default().custom;
                }
            });
        });
        if custom != before {
            self.update_voice(|v| v.custom = custom);
        }
    }

    fn voice_section(&mut self, ui: &mut Ui, category: Category) {
        let voices: Vec<&'static Preset> = PRESETS.iter().filter(|p| p.category == category).collect();
        ui.horizontal(|ui| {
            widgets::label(ui, category.title(), theme::body_bold(), MUTED);
            ui.add_space(2.0);
            widgets::label(ui, voices.len().to_string(), theme::small(), DIM);
        });
        ui.add_space(8.0);
        let width = ui.available_width().max(240.0);
        let cols = (((width + GAP) / (MIN_W + GAP)).floor() as usize).max(1);
        let tw = (width - (cols as f32 - 1.0) * GAP) / cols as f32;
        let rows = voices.len().div_ceil(cols);
        let (area, _) = ui.allocate_exact_size(vec2(width, rows as f32 * (TILE_H + GAP) - GAP), Sense::hover());
        let mut clicked = None;
        let mut menu = None;
        for (i, preset) in voices.iter().enumerate() {
            let (row, col) = (i / cols, i % cols);
            let min = area.min + vec2(col as f32 * (tw + GAP), row as f32 * (TILE_H + GAP));
            let rect = Rect::from_min_size(min, vec2(tw, TILE_H));
            let resp = ui.interact(rect, ui.make_persistent_id(("voice", preset.id)), Sense::click());
            if resp.hovered() {
                ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
            }
            if resp.clicked() {
                clicked = Some(preset.id);
            }
            if resp.secondary_clicked() {
                menu = Some((preset.id, resp.interact_pointer_pos().unwrap_or(rect.center())));
            }
            if ui.is_rect_visible(rect) {
                self.draw_voice_tile(ui, rect, preset, resp.hovered());
            }
        }
        ui.add_space(22.0);
        if let Some(id) = clicked {
            self.use_voice(id);
        }
        if let Some((id, pos)) = menu {
            let born = ui.ctx().cumulative_frame_nr();
            self.popup = Some(Popup::VoiceMenu { id: id.to_owned(), pos, born });
        }
    }

    fn draw_voice_tile(&self, ui: &Ui, rect: Rect, preset: &Preset, hovered: bool) {
        let color = category_color(preset.category);
        let selected = self.cfg.voice.preset == preset.id;
        let live = selected && self.cfg.voice.enabled;
        let (fill, outline) = if live {
            (theme::blend(TILE, color, 0.2), color)
        } else if selected {
            (theme::blend(TILE, color, 0.08), theme::blend(TILE, color, 0.6))
        } else if hovered {
            (TILE_HOVER, TILE_HOVER)
        } else {
            (TILE, TILE)
        };
        let p = ui.painter();
        p.rect(rect, 14.0, fill, Stroke::new(2.0, outline), StrokeKind::Inside);
        let icon_box = Rect::from_center_size(pos2(rect.left() + 34.0, rect.center().y), vec2(40.0, 40.0));
        p.rect_filled(icon_box, 11.0, if live { color } else { theme::blend(TILE, color, 0.22) });
        p.text(
            icon_box.center(),
            Align2::CENTER_CENTER,
            preset.icon,
            FontId::proportional(21.0),
            if live { WHITE } else { color },
        );

        let text_x = rect.left() + 64.0;
        let text_w = rect.right() - text_x - 14.0;
        let marks = if live { 16.0 } else { 0.0 } + if self.is_starred(preset.id) { 18.0 } else { 0.0 };
        let name = one_line(ui, preset.name, theme::tile(), TEXT, text_w - marks);
        p.galley(pos2(text_x, rect.top() + 14.0), name, TEXT);
        if live {
            p.circle_filled(pos2(rect.right() - 16.0, rect.top() + 16.0), 4.5, GOOD);
        }
        if self.is_starred(preset.id) {
            let x = rect.right() - if live { 34.0 } else { 16.0 };
            p.text(pos2(x, rect.top() + 16.0), Align2::CENTER_CENTER, icons::STAR, FontId::proportional(13.0), WARN);
        }

        // the hotkey sits at the end of the second line, and the description gives way to it
        let hotkey = self.voice_hotkey_of(preset.id);
        let badge =
            hotkey.map(|hk| one_line(ui, &hk.to_string(), theme::small_bold(), theme::blend(color, TEXT, 0.55), 90.0));
        let badge_w = badge.as_ref().map_or(0.0, |g| g.size().x + 14.0);
        let blurb = match preset.id {
            CUSTOM => "Your own mix",
            id if self.cfg.voice.tweaks.contains_key(id) => "Adjusted",
            _ => preset.blurb,
        };
        let gap = if badge.is_some() { 6.0 } else { 0.0 };
        let blurb = one_line(ui, blurb, theme::small(), DIM, text_w - badge_w - gap);
        p.galley(pos2(text_x, rect.top() + 37.0), blurb, DIM);
        if let Some(g) = badge {
            let r = Rect::from_min_size(pos2(rect.right() - 10.0 - badge_w, rect.top() + 35.0), vec2(badge_w, 20.0));
            p.rect_filled(r, 7.0, BG);
            p.galley(pos2(r.left() + 7.0, r.center().y - g.size().y / 2.0), g, TEXT);
        }
    }

    pub(super) fn voice_menu_items(&self, ui: &mut Ui, id: &str) -> Option<VoiceMenuAction> {
        let has_hotkey = self.voice_hotkey_of(id).is_some();
        let adjusted = if id == CUSTOM {
            self.cfg.voice.custom != VoiceSettings::default().custom
        } else {
            self.cfg.voice.tweaks.contains_key(id)
        };
        let using = self.cfg.voice.enabled && self.cfg.voice.preset == id;
        let mut items = vec![
            Some((icons::USER_SOUND, if using { "In use" } else { "Use this voice" }, VoiceMenuAction::Use, false)),
            Some((
                icons::KEYBOARD,
                if has_hotkey { "Change hotkey…" } else { "Set hotkey…" },
                VoiceMenuAction::SetHotkey,
                false,
            )),
        ];
        if has_hotkey {
            items.push(Some((icons::X, "Remove hotkey", VoiceMenuAction::RemoveHotkey, false)));
        }
        let star = if self.is_starred(id) { "Remove from quick switch" } else { "Add to quick switch" };
        items.push(Some((icons::STAR, star, VoiceMenuAction::Star, false)));
        if adjusted {
            items.push(Some((icons::ARROW_COUNTER_CLOCKWISE, "Reset sliders", VoiceMenuAction::Reset, false)));
        }
        super::popups::menu_list(ui, &items)
    }

    pub(super) fn voice_menu_action(&mut self, action: VoiceMenuAction, id: &str) {
        let name = presets::find(id).map_or(id, |p| p.name);
        match action {
            VoiceMenuAction::Use => self.use_voice(id),
            VoiceMenuAction::SetHotkey => {
                let subject = format!("for the “{name}” voice");
                self.capture_hotkey(Target::Voice(id.to_owned()), subject, false);
            }
            VoiceMenuAction::RemoveHotkey => self.assign(&Target::Voice(id.to_owned()), None),
            VoiceMenuAction::Star => self.toggle_star(id),
            VoiceMenuAction::Reset => {
                let id = id.to_owned();
                self.update_voice(|v| {
                    if id == CUSTOM {
                        v.custom = VoiceSettings::default().custom;
                    } else {
                        v.set_tweak(&id, Tweak::default());
                    }
                });
            }
        }
    }
}

fn semitones(n: i32) -> String {
    format!("{n:+} semitone{}", if n.abs() == 1 { "" } else { "s" })
}

fn slider_header(ui: &mut Ui, label: &str, value: &str) {
    ui.horizontal(|ui| {
        widgets::label(ui, label, theme::body_bold(), TEXT);
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            widgets::label(ui, value, theme::small(), MUTED);
        });
    });
}
