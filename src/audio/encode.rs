//! Saves clips made in the editor.

use std::fs::{self, File};
use std::io::BufWriter;
use std::num::{NonZeroU8, NonZeroU32};
use std::path::{Path, PathBuf};

use anyhow::{Context, anyhow};

use super::SR;

/// Clips longer than this are saved as Ogg Vorbis instead of WAV, to keep them small.
pub const LONG_CLIP_SECONDS: usize = 60;

/// The file extension a clip of `frames` frames is saved with.
pub fn clip_extension(frames: usize) -> &'static str {
    if frames > LONG_CLIP_SECONDS * SR as usize { "ogg" } else { "wav" }
}

/// Writes interleaved stereo to `dest`, as WAV or Ogg Vorbis depending on the extension.
///
/// The audio goes to a `.part` file first and is renamed into place at the end, so a half-written
/// file never appears on the board.
pub fn save_clip(dest: &Path, stereo: &[f32]) -> anyhow::Result<()> {
    let mut tmp = PathBuf::from(dest);
    tmp.as_mut_os_string().push(".part");
    let result = if dest.extension().is_some_and(|e| e.eq_ignore_ascii_case("ogg")) {
        write_ogg(&tmp, stereo)
    } else {
        write_wav(&tmp, stereo)
    };
    if let Err(e) = result {
        let _ = fs::remove_file(&tmp);
        return Err(e);
    }
    fs::rename(&tmp, dest).with_context(|| format!("moving the clip into place as {}", dest.display()))?;
    Ok(())
}

fn write_wav(path: &Path, stereo: &[f32]) -> anyhow::Result<()> {
    let spec =
        hound::WavSpec { channels: 2, sample_rate: SR, bits_per_sample: 16, sample_format: hound::SampleFormat::Int };
    let mut w = hound::WavWriter::create(path, spec)?;
    for &s in stereo {
        w.write_sample((s.clamp(-1.0, 1.0) * 32767.0).round() as i16)?;
    }
    w.finalize()?;
    Ok(())
}

fn write_ogg(path: &Path, stereo: &[f32]) -> anyhow::Result<()> {
    let sink = BufWriter::new(File::create(path)?);
    let (Some(rate), Some(channels)) = (NonZeroU32::new(SR), NonZeroU8::new(2)) else {
        unreachable!("constants are non-zero")
    };
    let mut encoder = vorbis_rs::VorbisEncoderBuilder::new(rate, channels, sink)
        .and_then(|mut b| b.build())
        .map_err(|e| anyhow!("starting the Ogg encoder: {e}"))?;
    let mut left = Vec::with_capacity(4096);
    let mut right = Vec::with_capacity(4096);
    for block in stereo.chunks(2 * 4096) {
        left.clear();
        right.clear();
        for frame in block.chunks_exact(2) {
            left.push(frame[0].clamp(-1.0, 1.0));
            right.push(frame[1].clamp(-1.0, 1.0));
        }
        encoder.encode_audio_block([&left[..], &right[..]]).map_err(|e| anyhow!("encoding Ogg audio: {e}"))?;
    }
    encoder.finish().map_err(|e| anyhow!("finishing the Ogg file: {e}"))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::decode::decode_file;

    fn tone(seconds: usize) -> Vec<f32> {
        (0..seconds * SR as usize)
            .flat_map(|i| {
                let v = 0.4 * (i as f32 * 2.0 * std::f32::consts::PI * 330.0 / SR as f32).sin();
                [v, -v]
            })
            .collect()
    }

    #[test]
    fn short_clips_round_trip_through_wav() {
        let dir = std::env::temp_dir().join(format!("lm-enc-wav-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let clip = tone(2);
        let dest = dir.join(format!("c.{}", clip_extension(clip.len() / 2)));
        save_clip(&dest, &clip).unwrap();
        assert_eq!(dest.extension().unwrap(), "wav");
        let back = decode_file(&dest).unwrap();
        assert_eq!(back.len(), clip.len());
        assert!(back.iter().zip(&clip).all(|(a, b)| (a - b).abs() < 1e-3));
        assert!(!dir.join("c.wav.part").exists());
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn long_clips_are_saved_as_ogg_and_decode_back() {
        let dir = std::env::temp_dir().join(format!("lm-enc-ogg-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let clip = tone(LONG_CLIP_SECONDS + 5);
        let dest = dir.join(format!("song.{}", clip_extension(clip.len() / 2)));
        save_clip(&dest, &clip).unwrap();
        assert_eq!(dest.extension().unwrap(), "ogg");
        let size = fs::metadata(&dest).unwrap().len();
        assert!(size < (clip.len() as u64 * 2) / 5, "ogg should be much smaller than wav: {size} bytes");
        let back = decode_file(&dest).unwrap();
        assert!((back.len() as i64 - clip.len() as i64).abs() < 4800, "{} vs {}", back.len(), clip.len());
        fs::remove_dir_all(&dir).unwrap();
    }
}
