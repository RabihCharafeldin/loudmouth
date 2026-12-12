//! The in-game overlay: a small card on top of the game that shows which voice you switched to,
//! and a list of your quick-switch voices while you step through them.
//!
//! It is an ordinary always-on-top window that never takes the keyboard or mouse: clicks pass
//! straight through it and the game keeps the focus. Nothing is injected into the game, so
//! anti-cheat has nothing to object to. (A game in *exclusive* fullscreen covers every other
//! window, this one included; borderless or windowed mode shows it.)
//!
//! The card is drawn here, pixel by pixel, into a picture with see-through edges, and Windows is
//! asked to show that picture. A thread of its own owns the window, so the overlay works while the
//! main window is minimised.

use std::sync::{Arc, Mutex};

use serde::{Deserialize, Serialize};

/// Where on the screen the card sits.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Corner {
    TopLeft,
    TopCentre,
    #[default]
    TopRight,
    BottomLeft,
    BottomCentre,
    BottomRight,
}

impl Corner {
    pub const ALL: [Self; 6] =
        [Self::TopLeft, Self::TopCentre, Self::TopRight, Self::BottomLeft, Self::BottomCentre, Self::BottomRight];

    pub fn title(self) -> &'static str {
        match self {
            Self::TopLeft => "Top left",
            Self::TopCentre => "Top centre",
            Self::TopRight => "Top right",
            Self::BottomLeft => "Bottom left",
            Self::BottomCentre => "Bottom centre",
            Self::BottomRight => "Bottom right",
        }
    }

    /// The card's top-left corner on a screen of the given size.
    fn place(self, screen: (i32, i32, i32, i32), size: (i32, i32), margin: i32) -> (i32, i32) {
        let (left, top, right, bottom) = screen;
        let (w, h) = size;
        let x = match self {
            Self::TopLeft | Self::BottomLeft => left + margin,
            Self::TopCentre | Self::BottomCentre => left + (right - left - w) / 2,
            Self::TopRight | Self::BottomRight => right - margin - w,
        };
        let y = match self {
            Self::TopLeft | Self::TopCentre | Self::TopRight => top + margin,
            Self::BottomLeft | Self::BottomCentre | Self::BottomRight => bottom - margin - h,
        };
        (x, y)
    }
}

/// One line of the quick-switch list.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Row {
    pub name: String,
    /// The voice's own hotkey, if it has one.
    pub hotkey: String,
}

/// What the card shows.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Hud {
    pub name: String,
    pub blurb: String,
    pub on: bool,
    pub accent: [u8; 3],
    /// The quick-switch list; empty shows just the voice.
    pub rows: Vec<Row>,
    /// Which row is the voice in use.
    pub current: Option<usize>,
    /// A line of help under the list.
    pub hint: String,
    /// How long to stay up; `None` stays until hidden.
    pub seconds: Option<f32>,
    pub corner: Corner,
}

pub struct Overlay {
    wanted: Arc<Mutex<Option<Hud>>>,
    imp: imp::Thread,
}

impl Overlay {
    pub fn start() -> Self {
        let wanted: Arc<Mutex<Option<Hud>>> = Arc::default();
        Self { imp: imp::Thread::spawn(wanted.clone()), wanted }
    }

    pub fn show(&self, hud: Hud) {
        if let Ok(mut w) = self.wanted.lock() {
            *w = Some(hud);
        }
        self.imp.wake();
    }

    pub fn hide(&self) {
        if let Ok(mut w) = self.wanted.lock() {
            *w = None;
        }
        self.imp.wake();
    }
}

impl Drop for Overlay {
    fn drop(&mut self) {
        self.imp.stop();
    }
}

/// The most rows of the list shown at once; a longer list scrolls with the voice in use.
const MAX_ROWS: usize = 8;

const WIDTH: f32 = 340.0;
const HEAD: f32 = 72.0;
const ROW: f32 = 30.0;
const HINT: f32 = 28.0;
const PAD: f32 = 14.0;

const BACK: [u8; 3] = [16, 17, 24];
const EDGE: [u8; 3] = [52, 54, 70];
const TEXT: [u8; 3] = [240, 241, 248];
const MUTED: [u8; 3] = [150, 153, 172];
const GOOD: [u8; 3] = [52, 211, 153];

/// The rows of the list that are visible: `(first, count)`.
fn window(rows: usize, current: Option<usize>) -> (usize, usize) {
    let count = rows.min(MAX_ROWS);
    let first = current.unwrap_or(0).saturating_sub(MAX_ROWS / 2 - 1).min(rows - count);
    (first, count)
}

/// The card's size in pixels at `scale`.
fn card_size(hud: &Hud, scale: f32) -> (usize, usize) {
    let mut h = HEAD;
    if !hud.rows.is_empty() {
        h += window(hud.rows.len(), hud.current).1 as f32 * ROW + 10.0;
        if !hud.hint.is_empty() {
            h += HINT;
        }
    }
    ((WIDTH * scale).round() as usize, (h * scale).round() as usize)
}

/// A picture with see-through pixels, in the format Windows wants for layered windows:
/// `0xAARRGGBB` with the colours already multiplied by the alpha.
struct Canvas {
    w: usize,
    h: usize,
    px: Vec<u32>,
}

impl Canvas {
    fn new(w: usize, h: usize) -> Self {
        Self { w, h, px: vec![0; w * h] }
    }

    /// Paints `rgb` over one pixel, `alpha` (0..1) strong.
    fn blend(&mut self, x: usize, y: usize, rgb: [u8; 3], alpha: f32) {
        if x >= self.w || y >= self.h || alpha <= 0.0 {
            return;
        }
        let a = alpha.min(1.0);
        let p = &mut self.px[y * self.w + x];
        let old = [(*p >> 16) & 0xFF, (*p >> 8) & 0xFF, *p & 0xFF, *p >> 24];
        let mix = |new: f32, old: u32| (new * a + old as f32 * (1.0 - a)).round().min(255.0) as u32;
        let (r, g, b) =
            (mix(f32::from(rgb[0]), old[0]), mix(f32::from(rgb[1]), old[1]), mix(f32::from(rgb[2]), old[2]));
        let alpha = mix(255.0, old[3]);
        *p = (alpha << 24) | (r << 16) | (g << 8) | b;
    }

    /// A filled rectangle with rounded corners and smooth edges.
    fn round_rect(&mut self, rect: (f32, f32, f32, f32), radius: f32, rgb: [u8; 3], alpha: f32) {
        let (x, y, w, h) = rect;
        let r = radius.min(0.5 * w).min(0.5 * h);
        let (cx, cy) = (x + 0.5 * w, y + 0.5 * h);
        let (x0, y0) = (x.floor().max(0.0) as usize, y.floor().max(0.0) as usize);
        let (x1, y1) = (((x + w).ceil() as usize).min(self.w), ((y + h).ceil() as usize).min(self.h));
        for py in y0..y1 {
            for px in x0..x1 {
                // distance from the pixel's centre to the shape's edge (negative inside)
                let qx = (px as f32 + 0.5 - cx).abs() - (0.5 * w - r);
                let qy = (py as f32 + 0.5 - cy).abs() - (0.5 * h - r);
                let outside = (qx.max(0.0).powi(2) + qy.max(0.0).powi(2)).sqrt();
                let d = outside + qx.max(qy).min(0.0) - r;
                self.blend(px, py, rgb, alpha * (0.5 - d).clamp(0.0, 1.0));
            }
        }
    }
}

/// How text is asked for; the platform code draws it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Font {
    Small,
    SmallBold,
    Body,
    BodyBold,
    Title,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Align {
    Left,
    Right,
    Centre,
}

struct Label {
    text: String,
    rect: (f32, f32, f32, f32),
    font: Font,
    align: Align,
    rgb: [u8; 3],
}

/// Draws the card's shapes and returns the text to put on top of them.
fn draw(hud: &Hud, scale: f32, canvas: &mut Canvas) -> Vec<Label> {
    let s = scale;
    let (w, h) = (canvas.w as f32, canvas.h as f32);
    let mut labels = Vec::new();
    canvas.round_rect((0.0, 0.0, w, h), 16.0 * s, EDGE, 0.95);
    canvas.round_rect((1.5 * s, 1.5 * s, w - 3.0 * s, h - 3.0 * s), 14.5 * s, BACK, 0.93);

    // the voice in use: a coloured bar, its name, and whether it is on
    let accent = if hud.on { hud.accent } else { MUTED };
    canvas.round_rect((PAD * s, 16.0 * s, 5.0 * s, (HEAD - 32.0) * s), 2.5 * s, accent, 1.0);
    let chip_w = 46.0 * s;
    let chip = (w - PAD * s - chip_w, 24.0 * s, chip_w, 24.0 * s);
    let chip_rgb = if hud.on { GOOD } else { MUTED };
    canvas.round_rect(chip, 12.0 * s, chip_rgb, 0.2);
    labels.push(Label {
        text: if hud.on { "ON" } else { "OFF" }.into(),
        rect: chip,
        font: Font::SmallBold,
        align: Align::Centre,
        rgb: chip_rgb,
    });
    let text_x = (PAD + 16.0) * s;
    let text_w = chip.0 - text_x - 8.0 * s;
    labels.push(Label {
        text: hud.name.clone(),
        rect: (text_x, 13.0 * s, text_w, 26.0 * s),
        font: Font::Title,
        align: Align::Left,
        rgb: if hud.on { TEXT } else { MUTED },
    });
    labels.push(Label {
        text: hud.blurb.clone(),
        rect: (text_x, 39.0 * s, text_w, 20.0 * s),
        font: Font::Small,
        align: Align::Left,
        rgb: MUTED,
    });
    if hud.rows.is_empty() {
        return labels;
    }

    let (first, count) = window(hud.rows.len(), hud.current);
    let mut y = HEAD * s;
    canvas.round_rect((PAD * s, y - 5.0 * s, w - 2.0 * PAD * s, 1.0 * s), 0.0, EDGE, 1.0);
    for (i, row) in hud.rows.iter().enumerate().skip(first).take(count) {
        let here = hud.current == Some(i);
        let rect = (8.0 * s, y, w - 16.0 * s, ROW * s);
        if here {
            canvas.round_rect(
                (rect.0, rect.1 + 1.0 * s, rect.2, rect.3 - 2.0 * s),
                8.0 * s,
                hud.accent,
                if hud.on { 0.32 } else { 0.14 },
            );
        }
        labels.push(Label {
            text: format!("{}", i + 1),
            rect: (rect.0 + 6.0 * s, y, 22.0 * s, ROW * s),
            font: Font::Small,
            align: Align::Right,
            rgb: MUTED,
        });
        let key_w = if row.hotkey.is_empty() { 0.0 } else { 96.0 * s };
        labels.push(Label {
            text: row.name.clone(),
            rect: (rect.0 + 38.0 * s, y, rect.2 - 48.0 * s - key_w, ROW * s),
            font: if here { Font::BodyBold } else { Font::Body },
            align: Align::Left,
            rgb: if here { TEXT } else { [200, 202, 216] },
        });
        if !row.hotkey.is_empty() {
            labels.push(Label {
                text: row.hotkey.clone(),
                rect: (rect.0 + rect.2 - key_w - 8.0 * s, y, key_w, ROW * s),
                font: Font::Small,
                align: Align::Right,
                rgb: MUTED,
            });
        }
        y += ROW * s;
    }
    if !hud.hint.is_empty() {
        labels.push(Label {
            text: hud.hint.clone(),
            rect: (PAD * s, y + 6.0 * s, w - 2.0 * PAD * s, (HINT - 6.0) * s),
            font: Font::Small,
            align: Align::Centre,
            rgb: MUTED,
        });
    }
    labels
}

#[cfg(windows)]
mod imp {
    use std::sync::mpsc;
    use std::sync::{Arc, Mutex};

    use windows_sys::Win32::Foundation::{HWND, POINT, RECT, SIZE};
    use windows_sys::Win32::Graphics::Gdi::{
        AC_SRC_ALPHA, AC_SRC_OVER, BITMAPINFO, BITMAPINFOHEADER, BLENDFUNCTION, CreateCompatibleDC, CreateDIBSection,
        CreateFontW, DIB_RGB_COLORS, DT_CENTER, DT_END_ELLIPSIS, DT_LEFT, DT_NOPREFIX, DT_RIGHT, DT_SINGLELINE,
        DT_VCENTER, DeleteDC, DeleteObject, DrawTextW, GetDC, GetMonitorInfoW, HDC, HFONT, MONITOR_DEFAULTTOPRIMARY,
        MONITORINFO, MonitorFromWindow, ReleaseDC, SelectObject, SetBkMode, SetTextColor, TRANSPARENT,
    };
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::System::Threading::GetCurrentThreadId;
    use windows_sys::Win32::UI::HiDpi::GetDpiForSystem;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetForegroundWindow, GetMessageW,
        HWND_TOPMOST, KillTimer, MSG, PM_NOREMOVE, PeekMessageW, PostThreadMessageW, RegisterClassW, SW_HIDE,
        SW_SHOWNOACTIVATE, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SetTimer, SetWindowPos, ShowWindow, ULW_ALPHA,
        UpdateLayeredWindow, WM_APP, WM_QUIT, WM_TIMER, WNDCLASSW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
        WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
    };

    use super::{Align, Canvas, Font, Hud, Label, card_size, draw};

    const WM_UPDATE: u32 = WM_APP + 7;
    const HIDE_TIMER: usize = 1;
    const FADE_TIMER: usize = 2;
    /// The card fades out over this many 20 ms steps.
    const FADE_STEPS: u8 = 8;

    pub struct Thread {
        tid: u32,
    }

    impl Thread {
        pub fn spawn(wanted: Arc<Mutex<Option<Hud>>>) -> Self {
            let (tx, rx) = mpsc::channel();
            let spawned = std::thread::Builder::new().name("overlay".into()).spawn(move || {
                // SAFETY: a valid pointer to a local MSG; this only makes the thread's message queue.
                let tid = unsafe {
                    let mut msg: MSG = std::mem::zeroed();
                    PeekMessageW(&raw mut msg, std::ptr::null_mut(), 0, 0, PM_NOREMOVE);
                    GetCurrentThreadId()
                };
                let _ = tx.send(tid);
                run(&wanted);
            });
            if let Err(e) = spawned {
                log::warn!("the overlay thread didn't start: {e}");
            }
            Self { tid: rx.recv_timeout(std::time::Duration::from_secs(2)).unwrap_or(0) }
        }

        pub fn wake(&self) {
            // SAFETY: posting to our own thread id; a stale or zero id just fails.
            unsafe {
                PostThreadMessageW(self.tid, WM_UPDATE, 0, 0);
            }
        }

        pub fn stop(&self) {
            // SAFETY: as above.
            unsafe {
                PostThreadMessageW(self.tid, WM_QUIT, 0, 0);
            }
        }
    }

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    /// A 32-bit picture Windows can draw into and show, with its pixels reachable from here.
    struct Picture {
        dc: HDC,
        bitmap: *mut core::ffi::c_void,
        old: *mut core::ffi::c_void,
        bits: *mut u32,
        w: usize,
        h: usize,
    }

    impl Picture {
        fn new(w: usize, h: usize) -> Option<Self> {
            let header = BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w as i32,
                biHeight: -(h as i32), // top row first
                biPlanes: 1,
                biBitCount: 32,
                biCompression: 0, // BI_RGB
                biSizeImage: 0,
                biXPelsPerMeter: 0,
                biYPelsPerMeter: 0,
                biClrUsed: 0,
                biClrImportant: 0,
            };
            // SAFETY: zeroed is a valid BITMAPINFO; the header is then filled in.
            let mut info: BITMAPINFO = unsafe { std::mem::zeroed() };
            info.bmiHeader = header;
            let mut bits: *mut core::ffi::c_void = std::ptr::null_mut();
            // SAFETY: valid pointers to locals; the objects made here are released in `drop`.
            unsafe {
                let dc = CreateCompatibleDC(std::ptr::null_mut());
                if dc.is_null() {
                    return None;
                }
                let bitmap =
                    CreateDIBSection(dc, &raw const info, DIB_RGB_COLORS, &raw mut bits, std::ptr::null_mut(), 0);
                if bitmap.is_null() || bits.is_null() {
                    DeleteDC(dc);
                    return None;
                }
                let old = SelectObject(dc, bitmap);
                Some(Self { dc, bitmap, old, bits: bits.cast(), w, h })
            }
        }

        fn pixels(&mut self) -> &mut [u32] {
            // SAFETY: the DIB section holds exactly w*h 32-bit pixels and lives as long as `self`.
            unsafe { std::slice::from_raw_parts_mut(self.bits, self.w * self.h) }
        }
    }

    impl Drop for Picture {
        fn drop(&mut self) {
            // SAFETY: these are the objects `new` made, released in the reverse order.
            unsafe {
                SelectObject(self.dc, self.old);
                DeleteObject(self.bitmap);
                DeleteDC(self.dc);
            }
        }
    }

    struct Fonts {
        scale: f32,
        handles: [HFONT; 5],
    }

    impl Fonts {
        fn new(scale: f32) -> Self {
            let face = wide("Segoe UI");
            let make = |px: f32, weight: i32| {
                // SAFETY: plain values and a NUL-terminated face name that outlives the call.
                unsafe {
                    CreateFontW(-(px * scale).round() as i32, 0, 0, 0, weight, 0, 0, 0, 1, 0, 0, 4, 0, face.as_ptr())
                }
            };
            Self {
                scale,
                handles: [make(12.5, 400), make(12.0, 700), make(15.0, 400), make(15.0, 700), make(20.0, 700)],
            }
        }

        fn get(&self, font: Font) -> HFONT {
            self.handles[match font {
                Font::Small => 0,
                Font::SmallBold => 1,
                Font::Body => 2,
                Font::BodyBold => 3,
                Font::Title => 4,
            }]
        }
    }

    impl Drop for Fonts {
        fn drop(&mut self) {
            for f in self.handles {
                // SAFETY: fonts made in `new`, no longer selected into any DC.
                unsafe {
                    DeleteObject(f);
                }
            }
        }
    }

    /// Draws each label in white on a black scratch picture, then uses how bright each pixel
    /// came out as how much of the label's colour to paint: smooth text on a see-through card.
    fn draw_labels(canvas: &mut Canvas, scratch: &mut Picture, fonts: &Fonts, labels: &[Label]) {
        for label in labels {
            if label.text.is_empty() {
                continue;
            }
            let (x, y, w, h) = label.rect;
            let mut rect = RECT {
                left: x.round() as i32,
                top: y.round() as i32,
                right: (x + w).round() as i32,
                bottom: (y + h).round() as i32,
            };
            let (x0, y0) = (rect.left.max(0) as usize, rect.top.max(0) as usize);
            let (x1, y1) = ((rect.right.max(0) as usize).min(canvas.w), (rect.bottom.max(0) as usize).min(canvas.h));
            let width = scratch.w;
            for row in y0..y1 {
                scratch.pixels()[row * width + x0..row * width + x1].fill(0);
            }
            let mut text: Vec<u16> = label.text.encode_utf16().collect();
            let align = match label.align {
                Align::Left => DT_LEFT,
                Align::Right => DT_RIGHT,
                Align::Centre => DT_CENTER,
            };
            // SAFETY: the DC and font are live; `text` and `rect` are valid for the call.
            unsafe {
                let old = SelectObject(scratch.dc, fonts.get(label.font));
                SetBkMode(scratch.dc, TRANSPARENT as i32);
                SetTextColor(scratch.dc, 0x00FF_FFFF);
                DrawTextW(
                    scratch.dc,
                    text.as_mut_ptr(),
                    text.len() as i32,
                    &raw mut rect,
                    align | DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS | DT_NOPREFIX,
                );
                SelectObject(scratch.dc, old);
            }
            for row in y0..y1 {
                for col in x0..x1 {
                    let cover = (scratch.pixels()[row * width + col] >> 8) & 0xFF;
                    if cover > 0 {
                        canvas.blend(col, row, label.rgb, cover as f32 / 255.0);
                    }
                }
            }
        }
    }

    struct Window {
        hwnd: HWND,
        shown: Option<Picture>,
        fonts: Fonts,
        fade: u8,
    }

    impl Window {
        fn new() -> Option<Self> {
            let class = wide("LoudmouthOverlay");
            // SAFETY: the class and window are made from valid NUL-terminated names; the window
            // procedure is the system default.
            let hwnd = unsafe {
                let instance = GetModuleHandleW(std::ptr::null());
                let mut wc: WNDCLASSW = std::mem::zeroed();
                wc.lpfnWndProc = Some(DefWindowProcW);
                wc.hInstance = instance;
                wc.lpszClassName = class.as_ptr();
                RegisterClassW(&raw const wc);
                CreateWindowExW(
                    WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                    class.as_ptr(),
                    class.as_ptr(),
                    WS_POPUP,
                    0,
                    0,
                    1,
                    1,
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                    instance,
                    std::ptr::null(),
                )
            };
            if hwnd.is_null() {
                log::warn!("couldn't create the overlay window");
                return None;
            }
            // SAFETY: no arguments.
            let dpi = unsafe { GetDpiForSystem() };
            let scale = if dpi == 0 { 1.0 } else { dpi as f32 / 96.0 };
            Some(Self { hwnd, shown: None, fonts: Fonts::new(scale), fade: 0 })
        }

        /// The screen the game (the window in front) is on: left, top, right, bottom.
        fn screen() -> (i32, i32, i32, i32) {
            // SAFETY: valid pointers to locals; a null foreground window falls back to the primary screen.
            unsafe {
                let monitor = MonitorFromWindow(GetForegroundWindow(), MONITOR_DEFAULTTOPRIMARY);
                let mut info: MONITORINFO = std::mem::zeroed();
                info.cbSize = size_of::<MONITORINFO>() as u32;
                if GetMonitorInfoW(monitor, &raw mut info) != 0 {
                    let r = info.rcMonitor;
                    (r.left, r.top, r.right, r.bottom)
                } else {
                    (0, 0, 1920, 1080)
                }
            }
        }

        fn show(&mut self, hud: &Hud) {
            let scale = self.fonts.scale;
            let (w, h) = card_size(hud, scale);
            let mut canvas = Canvas::new(w, h);
            let labels = draw(hud, scale, &mut canvas);
            let (Some(mut picture), Some(mut scratch)) = (Picture::new(w, h), Picture::new(w, h)) else { return };
            draw_labels(&mut canvas, &mut scratch, &self.fonts, &labels);
            picture.pixels().copy_from_slice(&canvas.px);
            let (x, y) = hud.corner.place(Self::screen(), (w as i32, h as i32), (22.0 * scale) as i32);
            self.fade = 0;
            self.shown = Some(picture);
            self.present(Some((x, y)), 255);
            // SAFETY: our own live window; the timers belong to it.
            unsafe {
                ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
                SetWindowPos(self.hwnd, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
                KillTimer(self.hwnd, FADE_TIMER);
                KillTimer(self.hwnd, HIDE_TIMER);
                if let Some(seconds) = hud.seconds {
                    SetTimer(self.hwnd, HIDE_TIMER, (seconds * 1000.0) as u32, None);
                }
            }
        }

        /// Hands the picture to Windows, `alpha` (0..255) strong, optionally moving the window.
        fn present(&self, at: Option<(i32, i32)>, alpha: u8) {
            let Some(picture) = &self.shown else { return };
            let size = SIZE { cx: picture.w as i32, cy: picture.h as i32 };
            let origin = POINT { x: 0, y: 0 };
            let position = at.map(|(x, y)| POINT { x, y });
            let blend = BLENDFUNCTION {
                BlendOp: AC_SRC_OVER as u8,
                BlendFlags: 0,
                SourceConstantAlpha: alpha,
                AlphaFormat: AC_SRC_ALPHA as u8,
            };
            // SAFETY: live window and DCs; the pointers are to locals that outlive the call.
            unsafe {
                let screen = GetDC(std::ptr::null_mut());
                UpdateLayeredWindow(
                    self.hwnd,
                    screen,
                    position.as_ref().map_or(std::ptr::null(), std::ptr::from_ref),
                    &raw const size,
                    picture.dc,
                    &raw const origin,
                    0,
                    &raw const blend,
                    ULW_ALPHA,
                );
                ReleaseDC(std::ptr::null_mut(), screen);
            }
        }

        fn hide(&mut self) {
            // SAFETY: our own live window and its timers.
            unsafe {
                KillTimer(self.hwnd, HIDE_TIMER);
                KillTimer(self.hwnd, FADE_TIMER);
                ShowWindow(self.hwnd, SW_HIDE);
            }
            self.shown = None;
            self.fade = 0;
        }

        fn timer(&mut self, id: usize) {
            if id == HIDE_TIMER {
                // time is up: start fading
                self.fade = FADE_STEPS;
                // SAFETY: our own live window and its timers.
                unsafe {
                    KillTimer(self.hwnd, HIDE_TIMER);
                    SetTimer(self.hwnd, FADE_TIMER, 20, None);
                }
            } else if id == FADE_TIMER {
                self.fade = self.fade.saturating_sub(1);
                if self.fade == 0 {
                    self.hide();
                } else {
                    self.present(None, (255 * u32::from(self.fade) / u32::from(FADE_STEPS)) as u8);
                }
            }
        }
    }

    impl Drop for Window {
        fn drop(&mut self) {
            self.shown = None;
            // SAFETY: the window was made on this thread and is destroyed on it.
            unsafe {
                DestroyWindow(self.hwnd);
            }
        }
    }

    fn run(wanted: &Mutex<Option<Hud>>) {
        let Some(mut window) = Window::new() else { return };
        // SAFETY: a valid pointer to a local MSG for every call.
        unsafe {
            let mut msg: MSG = std::mem::zeroed();
            while GetMessageW(&raw mut msg, std::ptr::null_mut(), 0, 0) > 0 {
                if msg.message == WM_UPDATE {
                    match wanted.lock().ok().and_then(|w| w.clone()) {
                        Some(hud) => window.show(&hud),
                        None => window.hide(),
                    }
                } else if msg.message == WM_TIMER && msg.hwnd == window.hwnd {
                    window.timer(msg.wParam);
                } else {
                    DispatchMessageW(&raw const msg);
                }
            }
        }
    }
}

#[cfg(not(windows))]
mod imp {
    use std::sync::{Arc, Mutex};

    use super::Hud;

    /// The overlay is Windows-only; elsewhere showing it does nothing.
    pub struct Thread;

    #[expect(clippy::unused_self, reason = "same signatures as the Windows version")]
    impl Thread {
        pub fn spawn(_wanted: Arc<Mutex<Option<Hud>>>) -> Self {
            Self
        }
        pub fn wake(&self) {}
        pub fn stop(&self) {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hud(rows: usize, current: Option<usize>) -> Hud {
        Hud {
            name: "Demon".into(),
            blurb: "Two voices from below".into(),
            on: true,
            accent: [249, 115, 22],
            rows: (0..rows).map(|i| Row { name: format!("Voice {i}"), hotkey: "Ctrl+Num 1".into() }).collect(),
            current,
            hint: "Next: F9".into(),
            seconds: Some(2.0),
            corner: Corner::TopRight,
        }
    }

    #[test]
    fn the_card_grows_with_the_list_up_to_a_limit() {
        let plain = card_size(&hud(0, None), 1.0);
        let short = card_size(&hud(3, Some(1)), 1.0);
        let long = card_size(&hud(40, Some(20)), 1.0);
        assert_eq!(plain, (340, 72));
        assert!(short.1 > plain.1 && long.1 > short.1);
        assert_eq!(long, card_size(&hud(400, Some(7)), 1.0), "a long list scrolls instead of growing");
        assert_eq!(card_size(&hud(0, None), 1.5), (510, 108));
    }

    #[test]
    fn a_long_list_keeps_the_voice_in_use_in_view() {
        assert_eq!(window(3, Some(2)), (0, 3));
        assert_eq!(window(20, Some(0)), (0, MAX_ROWS));
        let (first, count) = window(20, Some(10));
        assert!(first <= 10 && 10 < first + count);
        assert_eq!(window(20, Some(19)), (20 - MAX_ROWS, MAX_ROWS));
    }

    #[test]
    fn the_card_is_solid_in_the_middle_and_clear_at_the_corners() {
        let h = hud(5, Some(2));
        let (w, hgt) = card_size(&h, 1.0);
        let mut canvas = Canvas::new(w, hgt);
        let labels = draw(&h, 1.0, &mut canvas);
        let alpha = |x: usize, y: usize| canvas.px[y * w + x] >> 24;
        assert_eq!(alpha(0, 0), 0, "rounded corner");
        assert!(alpha(w / 2, hgt / 2) > 220);
        // premultiplied: no colour channel may exceed the alpha
        assert!(canvas.px.iter().all(|&p| {
            let a = p >> 24;
            ((p >> 16) & 0xFF) <= a && ((p >> 8) & 0xFF) <= a && (p & 0xFF) <= a
        }));
        assert!(labels.iter().any(|l| l.text == "Demon" && l.font == Font::Title));
        assert!(labels.iter().any(|l| l.text == "Voice 2" && l.font == Font::BodyBold), "the voice in use is bold");
        assert!(labels.iter().all(|l| l.rect.0 >= 0.0 && l.rect.0 + l.rect.2 <= w as f32 + 0.5));
    }

    #[test]
    fn corners_place_the_card_inside_the_screen() {
        let screen = (0, 0, 1920, 1080);
        assert_eq!(Corner::TopRight.place(screen, (340, 72), 20), (1560, 20));
        assert_eq!(Corner::BottomLeft.place(screen, (340, 72), 20), (20, 988));
        assert_eq!(Corner::TopCentre.place(screen, (340, 72), 20), (790, 20));
        // a second monitor to the left has negative coordinates
        assert_eq!(Corner::TopLeft.place((-1920, 0, 0, 1080), (340, 72), 20), (-1900, 20));
        let back: Corner = serde_json::from_str(&serde_json::to_string(&Corner::BottomCentre).unwrap()).unwrap();
        assert_eq!(back, Corner::BottomCentre);
    }
}
