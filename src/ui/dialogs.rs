//! Modal dialogs: "press a key", rename, remove, close, and the clip editor's frame.

use egui::{Color32, Key, Ui, vec2};

use super::cropper::Outcome;
use super::icons;
use super::theme::{self, ACCENT, BAD, DIM, MUTED, SURFACE, TEXT, TILE, WARN};
use super::widgets::{self, PillStyle};
use super::{LoudmouthApp, Overlay, Target};
use crate::keys::{self, Hotkey, VK_BACK, VK_ESCAPE};
use crate::library::display_name;
use crate::platform;

pub struct HotkeyCapture {
    target: Target,
    subject: String,
    after_crop: bool,
    /// Keys already held when the dialog opened (Enter from the editor, say) don't count until released.
    held: Vec<u32>,
}

enum Captured {
    Cancel,
    Clear,
    Key(Hotkey),
}

impl HotkeyCapture {
    pub fn new(target: Target, subject: String, after_crop: bool) -> Self {
        Self { target, subject, after_crop, held: platform::keys_down() }
    }

    fn poll(&mut self, ctx: &egui::Context) -> Option<Captured> {
        let decide = |vk: u32, mods: u32| match (vk, mods) {
            (VK_ESCAPE, 0) => Captured::Cancel,
            (VK_BACK, 0) => Captured::Clear,
            _ => Captured::Key(Hotkey { mods, vk }),
        };
        if platform::READS_KEYBOARD {
            if !ctx.input(|i| i.viewport().focused.unwrap_or(true)) {
                return None;
            }
            let down = platform::keys_down();
            self.held.retain(|k| down.contains(k));
            let pressed = down.into_iter().find(|k| !self.held.contains(k))?;
            return Some(decide(pressed, platform::current_modifiers()));
        }
        ctx.input(|i| {
            i.events.iter().find_map(|e| match e {
                egui::Event::Key { key, pressed: true, modifiers, .. } => {
                    let vk = keys::vk_from_egui(*key)?;
                    let mods = (if modifiers.ctrl { keys::MOD_CONTROL } else { 0 })
                        | (if modifiers.alt { keys::MOD_ALT } else { 0 })
                        | (if modifiers.shift { keys::MOD_SHIFT } else { 0 });
                    Some(decide(vk, mods))
                }
                _ => None,
            })
        })
    }

    fn held_modifiers(ctx: &egui::Context) -> u32 {
        if platform::READS_KEYBOARD {
            return platform::current_modifiers();
        }
        let m = ctx.input(|i| i.modifiers);
        (if m.ctrl { keys::MOD_CONTROL } else { 0 })
            | (if m.alt { keys::MOD_ALT } else { 0 })
            | (if m.shift { keys::MOD_SHIFT } else { 0 })
    }
}

fn dialog_title(ui: &mut Ui, icon: &str, title: &str, subtitle: Option<&str>, color: Color32) {
    ui.vertical_centered(|ui| {
        widgets::label(ui, icon, theme::icon_big(), color);
        ui.add_space(10.0);
        widgets::label(ui, title, theme::big(), TEXT);
        if let Some(s) = subtitle {
            ui.add_space(4.0);
            ui.add(egui::Label::new(super::text::job(s, theme::body(), MUTED)).wrap().halign(egui::Align::Center));
        }
    });
}

/// A centred row of buttons; returns the index of the one clicked.
fn dialog_buttons(ui: &mut Ui, buttons: &[(&str, PillStyle)]) -> Option<usize> {
    ui.add_space(22.0);
    let widths: f32 = buttons
        .iter()
        .map(|(t, s)| ui.painter().layout_no_wrap((*t).to_owned(), theme::body(), TEXT).size().x + 2.0 * s.pad)
        .sum::<f32>()
        + 10.0 * (buttons.len() as f32 - 1.0);
    let mut clicked = None;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 10.0;
        ui.add_space(((ui.available_width() - widths) / 2.0).max(0.0));
        for (i, (text, style)) in buttons.iter().enumerate() {
            if widgets::pill(ui, None, text, *style).clicked() {
                clicked = Some(i);
            }
        }
    });
    clicked
}

fn modal(ctx: &egui::Context, id: &str, width: f32, add: impl FnOnce(&mut Ui)) -> egui::ModalResponse<()> {
    egui::Modal::new(egui::Id::unique(id))
        .backdrop_color(Color32::from_black_alpha(160))
        .frame(
            egui::Frame::new()
                .fill(SURFACE)
                .corner_radius(18)
                .inner_margin(28)
                .stroke(egui::Stroke::new(1.0, theme::BORDER)),
        )
        .show(ctx, |ui| {
            ui.set_width(width);
            ui.spacing_mut().item_spacing = vec2(8.0, 0.0);
            add(ui);
        })
}

impl LoudmouthApp {
    pub(super) fn overlays(&mut self, ctx: &egui::Context) {
        let Some(mut overlay) = self.overlay.take() else { return };
        let keep = match &mut overlay {
            Overlay::Hotkey(cap) => self.hotkey_dialog(ctx, cap),
            Overlay::Rename { name, text, error, focus } => self.rename_dialog(ctx, name, text, error, focus),
            Overlay::Remove { name } => self.remove_dialog(ctx, name),
            Overlay::Close => self.close_dialog(ctx),
            Overlay::Crop(cropper) => {
                let width = (ctx.content_rect().width() - 80.0).clamp(660.0, 1000.0);
                let audio = self.core.audio.clone();
                let dir = self.paths.sounds.clone();
                let mut toasts = Vec::new();
                let mut outcome = Outcome::Open;
                egui::Modal::new(egui::Id::unique("cropper"))
                    .backdrop_color(Color32::from_black_alpha(160))
                    .frame(
                        egui::Frame::new()
                            .fill(SURFACE)
                            .corner_radius(18)
                            .inner_margin(24)
                            .stroke(egui::Stroke::new(1.0, theme::BORDER)),
                    )
                    .show(ctx, |ui| {
                        ui.set_width(width);
                        ui.spacing_mut().item_spacing = vec2(8.0, 0.0);
                        outcome = cropper.show(ui, &audio, &dir, &mut |t, k| toasts.push((t, k)));
                    });
                for (t, k) in toasts {
                    self.toast(t, k, 4.0);
                }
                match outcome {
                    Outcome::Open => true,
                    Outcome::Cancelled => {
                        self.crop_finished(None);
                        return;
                    }
                    Outcome::Added(file) => {
                        self.crop_finished(Some(file));
                        return;
                    }
                }
            }
        };
        if keep {
            if self.overlay.is_none() {
                self.overlay = Some(overlay);
            }
        } else if let Overlay::Hotkey(cap) = overlay {
            self.apply_hotkeys();
            if cap.after_crop {
                self.next_crop();
            }
        } else {
            self.next_crop();
        }
    }

    fn hotkey_dialog(&mut self, ctx: &egui::Context, cap: &mut HotkeyCapture) -> bool {
        ctx.request_repaint_after(std::time::Duration::from_millis(16));
        let mods = HotkeyCapture::held_modifiers(ctx);
        let resp = modal(ctx, "hotkey", 420.0, |ui| {
            dialog_title(ui, icons::KEYBOARD, "Press a key", Some(&cap.subject), ACCENT);
            ui.add_space(20.0);
            ui.vertical_centered(|ui| {
                let m = keys::mods_text(mods);
                let (text, color) =
                    if m.is_empty() { ("waiting…".to_owned(), DIM) } else { (format!("{m} + …"), TEXT) };
                widgets::chip(ui, &text, theme::h2(), color, TILE, vec2(22.0, 10.0));
                ui.add_space(18.0);
                widgets::label(
                    ui,
                    "Tip: number-pad keys or Ctrl / Alt combos won't clash with your game.",
                    theme::small(),
                    DIM,
                );
                ui.add_space(2.0);
                widgets::label(ui, "Esc = cancel   ·   Backspace = remove hotkey", theme::small(), DIM);
            });
        });
        let backdrop_click = resp.backdrop_response.clicked();
        match cap.poll(ctx) {
            Some(Captured::Cancel) => false,
            Some(Captured::Clear) => {
                let target = cap.target.clone();
                self.assign(&target, None);
                false
            }
            Some(Captured::Key(hk)) => {
                let target = cap.target.clone();
                self.assign(&target, Some(hk));
                false
            }
            None => !backdrop_click,
        }
    }

    fn rename_dialog(
        &mut self,
        ctx: &egui::Context,
        name: &str,
        text: &mut String,
        error: &mut String,
        focus: &mut bool,
    ) -> bool {
        let mut save = false;
        let mut cancel = false;
        let resp = modal(ctx, "rename", 420.0, |ui| {
            dialog_title(ui, icons::PENCIL_SIMPLE, "Rename sound", None, ACCENT);
            ui.add_space(18.0);
            let edit = ui.add(
                egui::TextEdit::singleline(text)
                    .id(egui::Id::unique("rename"))
                    .font(theme::body())
                    .align(egui::Align2::CENTER_CENTER)
                    .desired_width(f32::INFINITY)
                    .margin(vec2(10.0, 9.0)),
            );
            if *focus {
                // start with the whole name selected, so typing replaces it
                let id = edit.id;
                if let Some(mut state) = egui::TextEdit::load_state(ui.ctx(), id) {
                    state.cursor.set_char_range(Some(egui::text_selection::CCursorRange::select_all_str(text)));
                    state.store(ui.ctx(), id);
                }
                edit.request_focus();
                *focus = false;
            }
            if edit.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                save = true;
            }
            ui.add_space(6.0);
            ui.vertical_centered(|ui| widgets::label(ui, error.as_str(), theme::small(), BAD));
            match dialog_buttons(ui, &[("Cancel", PillStyle::PLAIN), ("Save", PillStyle::PRIMARY)]) {
                Some(0) => cancel = true,
                Some(1) => save = true,
                _ => {}
            }
        });
        if save {
            match self.rename(name, text) {
                Ok(()) => return false,
                Err(e) => *error = e,
            }
        }
        !(cancel || resp.should_close())
    }

    fn remove_dialog(&mut self, ctx: &egui::Context, name: &str) -> bool {
        let mut choice = None;
        let title = format!("Remove “{}”?", display_name(name));
        let resp = modal(ctx, "remove", 420.0, |ui| {
            dialog_title(
                ui,
                icons::TRASH,
                &title,
                Some("The file goes to the Recycle Bin, so you can get it back."),
                BAD,
            );
            choice = dialog_buttons(ui, &[("Cancel", PillStyle::PLAIN), ("Remove", PillStyle::DANGER)]);
        });
        if choice == Some(1) {
            self.remove(name);
            return false;
        }
        !(choice == Some(0) || resp.should_close())
    }

    fn close_dialog(&mut self, ctx: &egui::Context) -> bool {
        let mut choice = None;
        let resp = modal(ctx, "close", 440.0, |ui| {
            dialog_title(
                ui,
                icons::WARNING,
                "Close Loudmouth?",
                Some("While it's closed, apps using “CABLE Output” as their microphone won't hear you."),
                WARN,
            );
            choice = dialog_buttons(ui, &[("Minimize instead", PillStyle::PRIMARY), ("Close", PillStyle::PLAIN)]);
        });
        match choice {
            Some(0) => {
                ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true));
                false
            }
            Some(1) => {
                self.allow_close = true;
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                false
            }
            _ => !resp.should_close(),
        }
    }
}
