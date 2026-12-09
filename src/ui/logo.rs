//! The Loudmouth logo: a violet-to-pink rounded square with white equalizer bars, drawn in code
//! (anti-aliased signed distances), the same shape as the Python version's icon.

use super::theme::{ACCENT, PINK};

/// `size`×`size` RGBA pixels, not premultiplied.
pub fn logo_rgba(size: usize) -> Vec<u8> {
    let s = size as f32;
    let half = s / 2.0;
    let r = s * 0.26;
    let bars = [0.32f32, 0.58, 0.86, 0.52, 0.30];
    let bw = s * 0.09;
    let gap = s * 0.055;
    let x0 = (s - (bars.len() as f32 * bw + (bars.len() as f32 - 1.0) * gap)) / 2.0;
    let mut out = Vec::with_capacity(size * size * 4);
    for py in 0..size {
        for px in 0..size {
            let (x, y) = (px as f32 + 0.5, py as f32 + 0.5);
            // rounded square
            let qx = (x - half).abs() - (half - r);
            let qy = (y - half).abs() - (half - r);
            let dist = qx.max(0.0).hypot(qy.max(0.0)) + qx.max(qy).min(0.0) - r;
            let alpha = (0.5 - dist).clamp(0.0, 1.0);
            // diagonal gradient
            let t = ((x * 0.6 + y * 0.4) / s).clamp(0.0, 1.0);
            let mut rgb = [
                f32::from(ACCENT.r()) * (1.0 - t) + f32::from(PINK.r()) * t,
                f32::from(ACCENT.g()) * (1.0 - t) + f32::from(PINK.g()) * t,
                f32::from(ACCENT.b()) * (1.0 - t) + f32::from(PINK.b()) * t,
            ];
            // equalizer bars (capsules)
            let mut white = 0.0f32;
            for (i, h) in bars.iter().enumerate() {
                let cx = x0 + i as f32 * (bw + gap) + bw / 2.0;
                let hh = h * s * 0.56 / 2.0;
                let d = (x - cx).hypot(((y - half).abs() - (hh - bw / 2.0).max(0.0)).max(0.0)) - bw / 2.0;
                white = white.max((0.5 - d).clamp(0.0, 1.0));
            }
            for c in &mut rgb {
                *c = *c * (1.0 - white) + 255.0 * white;
            }
            out.extend([
                rgb[0].round() as u8,
                rgb[1].round() as u8,
                rgb[2].round() as u8,
                (alpha * 255.0).round() as u8,
            ]);
        }
    }
    out
}

pub fn logo_image(size: usize) -> egui::ColorImage {
    egui::ColorImage::from_rgba_unmultiplied([size, size], &logo_rgba(size))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn corners_are_transparent_and_the_middle_has_a_white_bar() {
        let px = logo_rgba(64);
        let at = |x: usize, y: usize| &px[(y * 64 + x) * 4..(y * 64 + x) * 4 + 4];
        assert_eq!(at(0, 0)[3], 0);
        assert_eq!(at(32, 32), [255, 255, 255, 255]);
        assert_eq!(at(32, 4)[3], 255);
    }
}
