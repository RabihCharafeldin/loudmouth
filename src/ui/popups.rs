//! The right-click menu on a pad and the per-sound volume popup.

use egui::{Align2, CursorIcon, Key, Order, Sense, Ui, pos2, vec2};

use super::theme::{self, ACCENT, BAD, BORDER, MUTED, SURFACE, TEXT, TILE_HOVER};
use super::{LoudmouthApp, Overlay, Popup, Target, icons, widgets};
use crate::library::display_name;

#[derive(Clone, Copy)]
enum MenuAction {
    Play,
    SetHotkey,
    RemoveHotkey,
    Volume,
    Crop,
    Rename,
    ShowInFolder,
    Remove,
}

impl LoudmouthApp {
    pub(super) fn popups(&mut self, ctx: &egui::Context) {
        let Some(popup) = &self.popup else { return };
        let frame_nr = ctx.cumulative_frame_nr();
        let (id, pos, born) = match popup {
            Popup::Menu { pos, born, .. } => (egui::Id::unique("pad-menu"), *pos, *born),
            Popup::Volume { pos, born, .. } => (egui::Id::unique("volume-popup"), *pos, *born),
            Popup::VoiceMenu { pos, born, .. } => (egui::Id::unique("voice-menu"), *pos, *born),
        };
        let mut action = None;
        let mut voice_action = None;
        let mut volume_change = None;
        let frame = egui::Frame::new()
            .fill(SURFACE)
            .corner_radius(12)
            .stroke(egui::Stroke::new(1.0, BORDER))
            .inner_margin(6)
            .shadow(egui::Shadow { offset: [0, 10], blur: 28, spread: 0, color: egui::Color32::from_black_alpha(150) });
        let area = egui::Area::new(id).order(Order::Foreground).fixed_pos(pos).constrain(true).show(ctx, |ui| {
            frame.show(ui, |ui| match popup {
                Popup::Menu { name, .. } => {
                    let has_hotkey = self.cfg.sounds.get(name).is_some_and(|s| s.hotkey.is_some());
                    action = menu_items(ui, has_hotkey);
                }
                Popup::Volume { name, .. } => {
                    volume_change = self.volume_contents(ui, name);
                }
                Popup::VoiceMenu { id, .. } => {
                    voice_action = self.voice_menu_items(ui, id);
                }
            })
        });
        let inside = ctx.input(|i| i.pointer.interact_pos()).is_some_and(|p| area.response.rect.contains(p));
        let clicked_outside = frame_nr > born && ctx.input(|i| i.pointer.any_pressed()) && !inside;
        let escape = ctx.input(|i| i.key_pressed(Key::Escape));

        let name = match popup {
            Popup::Menu { name, .. } | Popup::Volume { name, .. } | Popup::VoiceMenu { id: name, .. } => name.clone(),
        };
        if let Some(v) = volume_change {
            self.set_sound_volume(&name, v);
        }
        if clicked_outside || escape {
            self.popup = None;
        }
        if let Some(a) = action {
            self.popup = None;
            self.menu_action(a, &name, pos, frame_nr);
        }
        if let Some(a) = voice_action {
            self.popup = None;
            self.voice_menu_action(a, &name);
        }
    }

    fn volume_contents(&self, ui: &mut Ui, name: &str) -> Option<i32> {
        let mut v = self.cfg.sounds.get(name).map_or(100, |s| s.volume);
        let before = v;
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            ui.add_space(6.0);
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                widgets::label(ui, "Volume", theme::body_bold(), TEXT);
                widgets::label(ui, display_name(name), theme::small(), MUTED);
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    widgets::slider(ui, &mut v, 200, theme::tile_color(name), Some(240.0));
                    ui.add_sized(
                        vec2(44.0, 20.0),
                        egui::Label::new(egui::RichText::new(format!("{v}%")).font(theme::body_bold()).color(TEXT)),
                    );
                });
                let reset = ui.add(
                    egui::Label::new(egui::RichText::new("Reset to 100%").font(theme::small()).color(ACCENT))
                        .sense(Sense::click()),
                );
                if reset.hovered() {
                    ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                }
                if reset.clicked() {
                    v = 100;
                }
                ui.add_space(4.0);
            });
            ui.add_space(6.0);
        });
        (v != before).then_some(v)
    }

    fn menu_action(&mut self, action: MenuAction, name: &str, pos: egui::Pos2, frame_nr: u64) {
        match action {
            MenuAction::Play => self.core.play(name),
            MenuAction::SetHotkey => {
                self.capture_hotkey(Target::Sound(name.to_owned()), format!("for “{}”", display_name(name)), false);
            }
            MenuAction::RemoveHotkey => self.assign(&Target::Sound(name.to_owned()), None),
            MenuAction::Volume => self.popup = Some(Popup::Volume { name: name.to_owned(), pos, born: frame_nr }),
            MenuAction::Crop => {
                let path = self.core.library.path(name);
                self.open_cropper(path, format!("{} (trimmed)", display_name(name)));
            }
            MenuAction::Rename => {
                self.overlay = Some(Overlay::Rename {
                    name: name.to_owned(),
                    text: display_name(name).to_owned(),
                    error: String::new(),
                    focus: true,
                });
            }
            MenuAction::ShowInFolder => crate::platform::show_in_folder(&self.core.library.path(name)),
            MenuAction::Remove => self.overlay = Some(Overlay::Remove { name: name.to_owned() }),
        }
    }
}

fn menu_items(ui: &mut Ui, has_hotkey: bool) -> Option<MenuAction> {
    let mut items: Vec<Option<(&str, &str, MenuAction, bool)>> = vec![
        Some((icons::PLAY, "Play", MenuAction::Play, false)),
        Some((
            icons::KEYBOARD,
            if has_hotkey { "Change hotkey…" } else { "Set hotkey…" },
            MenuAction::SetHotkey,
            false,
        )),
    ];
    if has_hotkey {
        items.push(Some((icons::X, "Remove hotkey", MenuAction::RemoveHotkey, false)));
    }
    items.extend([
        Some((icons::SPEAKER_HIGH, "Volume…", MenuAction::Volume, false)),
        Some((icons::SCISSORS, "Crop / trim…", MenuAction::Crop, false)),
        Some((icons::PENCIL_SIMPLE, "Rename…", MenuAction::Rename, false)),
        Some((icons::FOLDER_OPEN, "Show in folder", MenuAction::ShowInFolder, false)),
        None,
        Some((icons::TRASH, "Remove", MenuAction::Remove, true)),
    ]);
    menu_list(ui, &items)
}

/// A list of menu rows (`None` draws a divider). Returns the value of the row clicked.
pub(super) fn menu_list<T: Copy>(ui: &mut Ui, items: &[Option<(&str, &str, T, bool)>]) -> Option<T> {
    let mut chosen = None;
    ui.spacing_mut().item_spacing.y = 2.0;
    for item in items {
        let Some((icon, text, action, danger)) = *item else {
            let (rect, _) = ui.allocate_exact_size(vec2(210.0, 9.0), Sense::hover());
            ui.painter().hline(rect.x_range().shrink(8.0), rect.center().y, egui::Stroke::new(1.0, BORDER));
            continue;
        };
        let (rect, resp) = ui.allocate_exact_size(vec2(210.0, 32.0), Sense::click());
        let fg = if danger { BAD } else { TEXT };
        if resp.hovered() {
            ui.painter().rect_filled(rect, 8.0, if danger { theme::blend(SURFACE, BAD, 0.15) } else { TILE_HOVER });
            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        }
        let p = ui.painter();
        p.text(
            pos2(rect.left() + 12.0, rect.center().y),
            Align2::LEFT_CENTER,
            icon,
            theme::icon_small(),
            if danger { BAD } else { MUTED },
        );
        p.text(pos2(rect.left() + 38.0, rect.center().y), Align2::LEFT_CENTER, text, theme::body(), fg);
        if resp.clicked() {
            chosen = Some(action);
        }
    }
    chosen
}
