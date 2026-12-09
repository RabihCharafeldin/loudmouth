//! Small custom widgets: sliders, switches, pill buttons, the mic meter and the status pill.

use egui::{
    Color32, CornerRadius, CursorIcon, FontId, Rect, Response, Sense, Stroke, StrokeKind, Ui, Vec2, pos2, vec2,
};

use super::theme::{self, ACCENT, BORDER, DIM, TEXT, TILE, TILE_HOVER, WHITE};

/// A 0..=`max` percentage slider with a notch at 100 % that the knob gently snaps to.
pub fn slider(ui: &mut Ui, value: &mut i32, max: i32, color: Color32, width: Option<f32>) -> bool {
    range_slider(ui, value, (0, max), 100, 5, color, width)
}

/// A slider over `range` with a notch at `notch` that the knob gently snaps to. The mouse wheel
/// moves it by `step`. The coloured part runs from the notch (or the start) to the knob.
pub fn range_slider(
    ui: &mut Ui,
    value: &mut i32,
    (min, max): (i32, i32),
    notch: i32,
    step: i32,
    color: Color32,
    width: Option<f32>,
) -> bool {
    let w = width.unwrap_or_else(|| ui.available_width());
    let (rect, resp) = ui.allocate_exact_size(vec2(w, 26.0), Sense::click_and_drag());
    let (x1, x2, cy) = (rect.left() + 10.0, rect.right() - 10.0, rect.center().y);
    let span = (max - min).max(1) as f32;
    let to_x = |v: i32| x1 + (x2 - x1) * ((v - min) as f32 / span);
    let old = *value;
    if let Some(p) = resp.interact_pointer_pos().filter(|_| resp.is_pointer_button_down_on() || resp.clicked()) {
        let mut v = min as f32 + (p.x - x1) / (x2 - x1).max(1.0) * span;
        if (v - notch as f32).abs() < span * 0.02 {
            v = notch as f32;
        }
        *value = (v.round() as i32).clamp(min, max);
    }
    if resp.hovered() {
        let scroll = wheel(ui);
        if scroll != 0.0 {
            *value = (*value + if scroll > 0.0 { step } else { -step }).clamp(min, max);
        }
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    if ui.is_rect_visible(rect) {
        let p = ui.painter();
        let fx = to_x(*value);
        p.rect_filled(Rect::from_min_max(pos2(x1, cy - 3.0), pos2(x2, cy + 3.0)), 3.0, BORDER);
        // a percentage fills from the start; a centred value (pitch) fills from its notch
        let from = if min < notch && notch < max && notch != 100 { to_x(notch) } else { x1 };
        let (a, b) = if fx < from { (fx, from) } else { (from, fx.max(from + 6.0)) };
        p.rect_filled(Rect::from_min_max(pos2(a, cy - 3.0), pos2(b, cy + 3.0)), 3.0, color);
        if (min..=max).contains(&notch) {
            let mx = to_x(notch);
            p.line_segment([pos2(mx, cy + 7.0), pos2(mx, cy + 11.0)], Stroke::new(2.0, DIM));
        }
        let hot = resp.hovered() || resp.dragged();
        p.circle_filled(pos2(fx, cy), if hot { 9.0 } else { 7.0 }, WHITE);
    }
    *value != old
}

/// A page tab: a heading that lights up when chosen, with an optional count and status dot.
pub fn tab(ui: &mut Ui, text: &str, count: Option<&str>, active: bool, dot: Option<Color32>) -> Response {
    let galley = ui.painter().layout_no_wrap(text.to_owned(), theme::h2(), TEXT);
    let count_galley = count.map(|c| ui.painter().layout_no_wrap(c.to_owned(), theme::small_bold(), theme::MUTED));
    let mut w = galley.size().x;
    if let Some(g) = &count_galley {
        w += 8.0 + g.size().x + 16.0;
    }
    if dot.is_some() {
        w += 16.0;
    }
    let (rect, resp) = ui.allocate_exact_size(vec2(w, 36.0), Sense::click());
    if resp.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    let fg = if active || resp.hovered() { TEXT } else { theme::MUTED };
    let p = ui.painter();
    let text_pos = pos2(rect.left(), rect.center().y - galley.size().y / 2.0 - 2.0);
    let text_w = galley.size().x;
    p.galley(text_pos, galley, fg);
    let mut x = rect.left() + text_w + 8.0;
    if let Some(g) = count_galley {
        let chip = Rect::from_min_size(pos2(x, rect.center().y - 11.0), vec2(g.size().x + 16.0, 20.0));
        p.rect_filled(chip, 7.0, theme::blend(theme::BG, TEXT, 0.07));
        p.galley(pos2(chip.left() + 8.0, chip.center().y - g.size().y / 2.0), g, theme::MUTED);
        x = chip.right() + 8.0;
    }
    if let Some(c) = dot {
        p.circle_filled(pos2(x + 4.0, rect.center().y - 2.0), 4.5, c);
    }
    if active {
        let bar = Rect::from_min_max(pos2(rect.left(), rect.bottom() - 3.0), pos2(rect.left() + text_w, rect.bottom()));
        p.rect_filled(bar, 1.5, ACCENT);
    }
    resp
}

/// An on/off switch.
pub fn switch(ui: &mut Ui, on: &mut bool, on_color: Color32) -> Response {
    let (rect, mut resp) = ui.allocate_exact_size(vec2(40.0, 22.0), Sense::click());
    if resp.clicked() {
        *on = !*on;
        resp.mark_changed();
    }
    if resp.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    let t = ui.ctx().animate_bool_with_time(resp.id, *on, 0.12);
    let p = ui.painter();
    let fill = theme::blend(BORDER, on_color, t);
    p.rect_filled(rect, 11.0, fill);
    let x = egui::lerp(rect.left() + 11.0..=rect.right() - 11.0, t);
    p.circle_filled(pos2(x, rect.center().y), 8.0, WHITE);
    resp
}

#[derive(Clone, Copy)]
pub struct PillStyle {
    pub fill: Color32,
    pub hover: Color32,
    pub fg: Color32,
    pub height: f32,
    pub pad: f32,
}

impl PillStyle {
    pub const PLAIN: Self = Self { fill: TILE, hover: TILE_HOVER, fg: TEXT, height: 36.0, pad: 16.0 };
    pub const PRIMARY: Self = Self { fill: ACCENT, hover: theme::ACCENT_HOVER, fg: WHITE, height: 36.0, pad: 16.0 };
    pub const DANGER: Self =
        Self { fill: theme::BAD, hover: Color32::from_rgb(0xf6, 0x5c, 0x77), fg: WHITE, height: 36.0, pad: 16.0 };

    pub fn small(mut self) -> Self {
        self.height = 30.0;
        self.pad = 12.0;
        self
    }
}

/// A rounded button with an optional icon. An empty label makes a round icon button.
pub fn pill(ui: &mut Ui, icon: Option<&str>, text: &str, style: PillStyle) -> Response {
    let font = theme::body();
    let icon_font = FontId::proportional(16.0);
    let text_galley = (!text.is_empty()).then(|| ui.painter().layout_no_wrap(text.to_owned(), font, style.fg));
    let icon_galley = icon.map(|i| ui.painter().layout_no_wrap(i.to_owned(), icon_font, style.fg));
    let content_w = text_galley.as_ref().map_or(0.0, |g| g.size().x)
        + icon_galley.as_ref().map_or(0.0, |g| g.size().x)
        + if text_galley.is_some() && icon_galley.is_some() { 8.0 } else { 0.0 };
    let w = if text_galley.is_none() { style.height } else { content_w + 2.0 * style.pad };
    let (rect, resp) = ui.allocate_exact_size(vec2(w, style.height), Sense::click());
    if resp.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    let p = ui.painter();
    let fill = if resp.is_pointer_button_down_on() {
        theme::blend(style.hover, WHITE, 0.06)
    } else if resp.hovered() {
        style.hover
    } else {
        style.fill
    };
    p.rect_filled(rect, style.height / 2.0, fill);
    let mut x = rect.center().x - content_w / 2.0;
    if let Some(g) = icon_galley {
        let size = g.size();
        p.galley(pos2(x, rect.center().y - size.y / 2.0), g, style.fg);
        x += size.x + 8.0;
    }
    if let Some(g) = text_galley {
        let size = g.size();
        p.galley(pos2(x, rect.center().y - size.y / 2.0), g, style.fg);
    }
    resp
}

/// The mic level as a row of lit segments.
pub fn meter(ui: &mut Ui, level: f32) {
    const SEGMENTS: usize = 20;
    let (rect, _) = ui.allocate_exact_size(vec2(150.0, 8.0), Sense::hover());
    let p = ui.painter();
    let gap = 2.0;
    let seg_w = (rect.width() - gap * (SEGMENTS as f32 - 1.0)) / SEGMENTS as f32;
    let lit = (level.clamp(0.0, 1.0) * SEGMENTS as f32).round() as usize;
    for i in 0..SEGMENTS {
        let x = rect.left() + i as f32 * (seg_w + gap);
        let frac = i as f32 / SEGMENTS as f32;
        let color = if i >= lit {
            BORDER
        } else if frac < 0.7 {
            theme::GOOD
        } else if frac < 0.9 {
            theme::WARN
        } else {
            theme::BAD
        };
        p.rect_filled(Rect::from_min_size(pos2(x, rect.top()), vec2(seg_w, rect.height())), 2.0, color);
    }
}

/// The "Live" pill in the header. Its dot pulses while audio is flowing.
pub fn status_pill(ui: &mut Ui, text: &str, color: Color32, live: bool) -> Response {
    let galley = ui.painter().layout_no_wrap(text.to_owned(), theme::small_bold(), color);
    let size = vec2(galley.size().x + 40.0, 30.0);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    if resp.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    let p = ui.painter();
    let bg = theme::blend(theme::BG, color, if resp.hovered() { 0.16 } else { 0.10 });
    p.rect(rect, 15.0, bg, Stroke::new(1.0, theme::blend(theme::BG, color, 0.3)), StrokeKind::Inside);
    let dot = pos2(rect.left() + 16.0, rect.center().y);
    if live {
        let t = ui.input(|i| i.time) as f32;
        let pulse = 0.5 + 0.5 * (t * 2.6).sin();
        p.circle_filled(dot, 4.0 + 4.0 * pulse, color.gamma_multiply(0.25 * (1.0 - pulse)));
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(50));
    }
    p.circle_filled(dot, 4.0, color);
    p.galley(pos2(rect.left() + 28.0, rect.center().y - galley.size().y / 2.0), galley, color);
    resp
}

/// The direction of plain (unmodified) mouse-wheel turns this frame: +1 up, -1 down, 0 none.
pub fn wheel(ui: &Ui) -> f32 {
    // Not `signum()`: an empty float sum is -0.0, whose signum is -1, which would read as a turn.
    let total: f32 = ui.input(|i| {
        i.events
            .iter()
            .map(|e| match e {
                egui::Event::MouseWheel { delta, modifiers, .. } if modifiers.is_none() => delta.y,
                _ => 0.0,
            })
            .sum()
    });
    if total > 0.0 {
        1.0
    } else if total < 0.0 {
        -1.0
    } else {
        0.0
    }
}

/// A rounded panel frame.
pub fn card(fill: Color32, radius: u8, pad: i8) -> egui::Frame {
    egui::Frame::new().fill(fill).corner_radius(CornerRadius::same(radius)).inner_margin(egui::Margin::same(pad))
}

/// Text in a small rounded chip, like a key cap.
pub fn chip(ui: &mut Ui, text: &str, font: FontId, fg: Color32, bg: Color32, pad: Vec2) -> Response {
    let galley = ui.painter().layout_no_wrap(text.to_owned(), font, fg);
    let (rect, resp) = ui.allocate_exact_size(galley.size() + pad * 2.0, Sense::hover());
    ui.painter().rect_filled(rect, 7.0, bg);
    ui.painter().galley(rect.min + pad, galley, fg);
    resp
}

/// A plain coloured label in a given font.
pub fn label(ui: &mut Ui, text: impl Into<String>, font: FontId, color: Color32) -> Response {
    ui.add(egui::Label::new(super::text::job(&text.into(), font, color)).selectable(false))
}

/// A wrapping label.
pub fn wrapped(ui: &mut Ui, text: impl Into<String>, font: FontId, color: Color32) -> Response {
    ui.add(egui::Label::new(super::text::job(&text.into(), font, color)).wrap().selectable(false))
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::Modifiers;

    fn wheel_with(events: Vec<egui::Event>) -> f32 {
        let ctx = egui::Context::default();
        let mut got = f32::NAN;
        let mut out = ctx.run_ui(egui::RawInput { events, ..Default::default() }, |ui| got = wheel(ui));
        out.textures_delta.clear(); // there is no renderer to hand the font atlas to
        got
    }

    #[test]
    fn no_wheel_events_means_no_turn() {
        assert!(wheel_with(Vec::new()).abs() < f32::EPSILON);
    }

    #[test]
    fn wheel_turns_report_their_direction() {
        let turn = |y: f32, modifiers| egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Line,
            delta: vec2(0.0, y),
            phase: egui::TouchPhase::Move,
            modifiers,
            source: egui::MouseWheelSource::Wheel,
        };
        assert!((wheel_with(vec![turn(1.0, Modifiers::NONE)]) - 1.0).abs() < f32::EPSILON);
        assert!((wheel_with(vec![turn(-3.0, Modifiers::NONE)]) + 1.0).abs() < f32::EPSILON);
        assert!(
            wheel_with(vec![turn(1.0, Modifiers::CTRL)]).abs() < f32::EPSILON,
            "ctrl+wheel is for pads, not sliders"
        );
    }

    #[test]
    fn a_centred_slider_can_go_negative() {
        let ctx = egui::Context::default();
        let mut value = 0;
        let frame = |events: Vec<egui::Event>, value: &mut i32| {
            let mut left = egui::Pos2::ZERO;
            let mut out = ctx.run_ui(egui::RawInput { events, ..Default::default() }, |ui| {
                left = ui.cursor().left_top() + vec2(4.0, 13.0);
                range_slider(ui, value, (-12, 12), 0, 1, ACCENT, Some(300.0));
            });
            out.textures_delta.clear();
            left
        };
        let at = frame(Vec::new(), &mut value);
        let button = |pressed| egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        frame(vec![egui::Event::PointerMoved(at), button(true)], &mut value);
        frame(vec![button(false)], &mut value);
        assert_eq!(value, -12, "the far left is the minimum");
    }

    #[test]
    fn a_slider_left_alone_keeps_its_value() {
        let ctx = egui::Context::default();
        let mut value = 200;
        for _ in 0..5 {
            let input =
                egui::RawInput { events: vec![egui::Event::PointerMoved(pos2(100.0, 13.0))], ..Default::default() };
            let mut out = ctx.run_ui(input, |ui| {
                slider(ui, &mut value, 200, ACCENT, Some(300.0));
            });
            out.textures_delta.clear();
        }
        assert_eq!(value, 200);
    }
}
