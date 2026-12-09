//! The board: one pad per sound, plus the "Add sounds" pad.

use std::time::Instant;

use egui::text::TextWrapping;
use egui::{Align2, CursorIcon, Rect, Sense, Stroke, StrokeKind, Ui, pos2, vec2};

use super::theme::{self, ACCENT, BG, BORDER, DIM, MUTED, TEXT, TILE, TILE_HOVER, WARN, WHITE};
use super::{LoudmouthApp, Popup, icons};
use crate::library::{display_name, sound_key};

const TILE_H: f32 = 106.0;
const MIN_W: f32 = 180.0;
const GAP: f32 = 14.0;
const PAD: f32 = 2.0;

enum Item<'a> {
    Sound(&'a str),
    Add,
}

impl LoudmouthApp {
    pub(super) fn grid(&mut self, ui: &mut Ui) {
        let filter = self.search.trim().to_lowercase();
        let shown: Vec<String> =
            self.names.iter().filter(|n| display_name(n).to_lowercase().contains(&filter)).cloned().collect();
        let mut items: Vec<Item> = shown.iter().map(|n| Item::Sound(n)).collect();
        if filter.is_empty() {
            items.push(Item::Add);
        }
        let progress: Vec<(u64, f32)> = self.core.audio.progress();
        let now = Instant::now();
        let mut play = None;
        let mut menu = None;
        let mut nudge = None;
        let mut add = false;

        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            let width = ui.available_width().max(240.0);
            let cols = (((width - 2.0 * PAD + GAP) / (MIN_W + GAP)).floor() as usize).max(1);
            let tw = (width - 2.0 * PAD - (cols as f32 - 1.0) * GAP) / cols as f32;
            let rows = items.len().div_ceil(cols).max(1);
            let height = if items.is_empty() { 100.0 } else { 2.0 * PAD + rows as f32 * (TILE_H + GAP) - GAP };
            let (area, _) = ui.allocate_exact_size(vec2(width, height), Sense::hover());
            if items.is_empty() {
                ui.painter().text(
                    pos2(area.center().x, area.top() + 50.0),
                    Align2::CENTER_CENTER,
                    format!("No sounds match “{}”", self.search.trim()),
                    theme::body(),
                    MUTED,
                );
            }
            for (i, item) in items.iter().enumerate() {
                let (row, col) = (i / cols, i % cols);
                let min = area.min + vec2(PAD + col as f32 * (tw + GAP), PAD + row as f32 * (TILE_H + GAP));
                let rect = Rect::from_min_size(min, vec2(tw, TILE_H));
                match item {
                    Item::Add => {
                        let resp = ui.interact(rect, ui.make_persistent_id("add-pad"), Sense::click());
                        if ui.is_rect_visible(rect) {
                            draw_add(ui, rect, resp.hovered());
                        }
                        if resp.hovered() {
                            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                        }
                        add |= resp.clicked();
                    }
                    Item::Sound(name) => {
                        let resp = ui.interact(rect, ui.make_persistent_id(("pad", *name)), Sense::click());
                        if resp.clicked() {
                            play = Some((*name).to_owned());
                        }
                        if resp.secondary_clicked() {
                            menu = Some(((*name).to_owned(), resp.interact_pointer_pos().unwrap_or(rect.center())));
                        }
                        if resp.hovered() {
                            for e in ui.input(|i| i.events.clone()) {
                                if let egui::Event::MouseWheel { delta, modifiers, .. } = e
                                    && modifiers.command
                                    && delta.y != 0.0
                                {
                                    nudge = Some(((*name).to_owned(), if delta.y > 0.0 { 10 } else { -10 }));
                                }
                            }
                        }
                        if ui.is_rect_visible(rect) {
                            let frac = progress.iter().find(|(k, _)| *k == sound_key(name)).map(|(_, f)| *f);
                            let flashing = self.flashes.get(*name).is_some_and(|t| *t > now);
                            self.draw_tile(ui, rect, name, resp.hovered(), frac, flashing);
                        }
                    }
                }
            }
        });
        self.flashes.retain(|_, t| *t > now);

        if let Some(name) = play {
            self.core.play(&name);
        }
        if let Some((name, pos)) = menu {
            let born = ui.ctx().cumulative_frame_nr();
            self.popup = Some(Popup::Menu { name, pos, born });
        }
        if let Some((name, delta)) = nudge {
            self.nudge_volume(&name, delta);
        }
        if add {
            self.add_sounds();
        }
    }

    fn draw_tile(&self, ui: &Ui, rect: Rect, name: &str, hovered: bool, frac: Option<f32>, flashing: bool) {
        let p = ui.painter();
        let color = theme::tile_color(name);
        let settings = self.cfg.sounds.get(name).cloned().unwrap_or_default();
        let bad = self.bad.contains_key(name);
        let (fill, outline) = if flashing {
            (theme::blend(TILE, color, 0.34), theme::blend(color, WHITE, 0.35))
        } else if frac.is_some() {
            (theme::blend(TILE, color, 0.13), color)
        } else if hovered {
            (TILE_HOVER, TILE_HOVER)
        } else {
            (TILE, TILE)
        };
        p.rect(rect, 16.0, fill, Stroke::new(2.0, outline), StrokeKind::Inside);
        let (x, y, w, h) = (rect.left(), rect.top(), rect.width(), rect.height());
        p.rect_filled(
            Rect::from_min_max(pos2(x + 16.0, y + 17.0), pos2(x + 20.0, y + 37.0)),
            2.0,
            if bad { DIM } else { color },
        );

        // the name, on up to two lines
        let mut job = super::text::job(display_name(name), theme::tile(), if bad { MUTED } else { TEXT });
        job.wrap =
            TextWrapping { max_width: w - 46.0, max_rows: 2, break_anywhere: false, overflow_character: Some('…') };
        let galley = p.layout_job(job);
        p.galley(pos2(x + 30.0, y + 14.0), galley, TEXT);

        let by = y + h - 33.0;
        if bad {
            p.text(pos2(x + 16.0, by + 10.0), Align2::LEFT_CENTER, icons::WARNING, theme::icon_small(), WARN);
            p.text(pos2(x + 36.0, by + 10.0), Align2::LEFT_CENTER, "can't read this file", theme::small(), WARN);
        } else if let Some(hk) = settings.hotkey {
            let label = hk.to_string();
            let g = p.layout_no_wrap(label, theme::small_bold(), theme::blend(color, TEXT, 0.55));
            let badge = Rect::from_min_size(pos2(x + 16.0, by), vec2(g.size().x + 18.0, 21.0));
            p.rect_filled(badge, 7.0, BG);
            p.galley(pos2(x + 25.0, badge.center().y - g.size().y / 2.0), g, TEXT);
        } else {
            p.text(pos2(x + 16.0, by + 10.0), Align2::LEFT_CENTER, "no hotkey", theme::small(), DIM);
        }
        let vol_color = if settings.volume == 100 { DIM } else { TEXT };
        p.text(pos2(x + w - 16.0, by + 10.0), Align2::RIGHT_CENTER, settings.volume_text(), theme::small(), vol_color);

        if let Some(f) = frac {
            let x1 = x + 16.0;
            let x2 = x + w - 16.0;
            p.rect_filled(
                Rect::from_min_max(pos2(x1, y + h - 8.0), pos2(x1 + (x2 - x1) * f.min(1.0), y + h - 5.0)),
                1.0,
                color,
            );
        }
    }
}

fn draw_add(ui: &Ui, rect: Rect, hovered: bool) {
    let p = ui.painter();
    let (fill, outline, fg) =
        if hovered { (theme::blend(BG, ACCENT, 0.06), ACCENT, TEXT) } else { (BG, BORDER, MUTED) };
    p.rect(rect, 16.0, fill, Stroke::new(2.0, outline), StrokeKind::Inside);
    let c = rect.center();
    p.text(pos2(c.x, c.y - 16.0), Align2::CENTER_CENTER, icons::PLUS, theme::icon_big(), fg);
    p.text(pos2(c.x, c.y + 18.0), Align2::CENTER_CENTER, "Add sounds", theme::body_bold(), fg);
    p.text(pos2(c.x, c.y + 36.0), Align2::CENTER_CENTER, "or drop audio files anywhere", theme::small(), DIM);
}
