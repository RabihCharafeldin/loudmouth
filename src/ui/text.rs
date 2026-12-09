//! Text that may mix left-to-right and right-to-left scripts, like sound names with Arabic in them.
//!
//! egui shapes each section of a layout job on its own and picks the direction from the section's
//! script, but it doesn't reorder a line that mixes directions. So the text is split into the
//! Unicode bidirectional algorithm's runs, in display order, one section per run: each Arabic run
//! is then shaped right-to-left with its letters joined, and the runs sit in the right order.

use egui::text::{ByteIndex, LayoutJob, LayoutSection, TextFormat};
use egui::{Color32, FontId};

fn is_rtl(c: char) -> bool {
    matches!(u32::from(c), 0x0590..=0x08FF | 0xFB1D..=0xFDFF | 0xFE70..=0xFEFF | 0x1_0800..=0x1_0FFF | 0x1_E800..=0x1_EFFF)
}

/// The runs of `text` in display order, as byte ranges into it.
pub fn visual_runs(text: &str) -> Vec<std::ops::Range<usize>> {
    if !text.chars().any(is_rtl) {
        return std::iter::once(0..text.len()).collect();
    }
    let info = unicode_bidi::BidiInfo::new(text, None);
    let mut runs = Vec::new();
    for para in &info.paragraphs {
        let (_, para_runs) = info.visual_runs(para, para.range.clone());
        runs.extend(para_runs);
    }
    runs
}

/// A layout job showing `text` with mixed-direction runs in the right order.
pub fn job(text: &str, font: FontId, color: Color32) -> LayoutJob {
    let format = TextFormat { font_id: font, color, ..Default::default() };
    let mut job = LayoutJob::default();
    for run in visual_runs(text) {
        let start = job.text.len();
        job.text.push_str(&text[run]);
        // pushed directly: `LayoutJob::append` would merge runs that share a format
        job.sections.push(LayoutSection {
            leading_space: 0.0,
            byte_range: ByteIndex(start)..ByteIndex(job.text.len()),
            format: format.clone(),
        });
    }
    job
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_text_is_one_run() {
        assert_eq!(visual_runs("Airhorn"), std::iter::once(0..7).collect::<Vec<_>>());
    }

    #[test]
    fn arabic_inside_english_keeps_its_words_in_reading_order() {
        let text = "Song زياد الرحباني (clip)";
        let runs: Vec<&str> = visual_runs(text).into_iter().map(|r| &text[r]).collect();
        // the two Arabic words form one right-to-left run, so "زياد" ends up on the right
        let arabic = runs.iter().find(|r| r.contains('ز')).unwrap();
        assert!(arabic.contains("زياد الرحباني"), "{runs:?}");
        assert_eq!(runs.concat().len(), text.len());
        assert!(runs.first().unwrap().starts_with("Song"));
    }

    #[test]
    fn a_job_has_one_section_per_run() {
        let j = job("a زياد b", egui::FontId::default(), Color32::WHITE);
        assert!(j.sections.len() >= 3, "{:?}", j.sections.len());
        assert_eq!(j.text.len(), "a زياد b".len());
    }
}
