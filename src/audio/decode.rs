//! Reads any supported audio file into 48 kHz interleaved stereo `f32`.

use std::fs::File;
use std::path::Path;

use anyhow::{Context, anyhow, bail};
use rubato::audioadapter_buffers::direct::InterleavedSlice;
use rubato::{Fft, FixedSync, Resampler};
use symphonia::core::codecs::audio::AudioDecoderOptions;
use symphonia::core::codecs::audio::well_known::CODEC_ID_OPUS;
use symphonia::core::errors::Error as SymphoniaError;
use symphonia::core::formats::probe::Hint;
use symphonia::core::formats::{FormatOptions, FormatReader, TrackType};
use symphonia::core::io::{MediaSourceStream, MediaSourceStreamOptions};
use symphonia::core::meta::MetadataOptions;

use super::SR;

/// File extensions the board accepts.
pub const AUDIO_EXTS: &[&str] = &["wav", "mp3", "ogg", "opus", "flac", "aif", "aiff"];

pub fn is_audio_file(path: &Path) -> bool {
    path.extension().and_then(|e| e.to_str()).is_some_and(|e| AUDIO_EXTS.iter().any(|x| x.eq_ignore_ascii_case(e)))
}

fn open(path: &Path) -> anyhow::Result<Box<dyn FormatReader>> {
    let file = File::open(path).with_context(|| format!("opening {}", path.display()))?;
    let mss = MediaSourceStream::new(Box::new(file), MediaSourceStreamOptions::default());
    let mut hint = Hint::new();
    if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
        hint.with_extension(ext);
    }
    symphonia::default::get_probe()
        .probe(&hint, mss, FormatOptions::default(), MetadataOptions::default())
        .map_err(|e| anyhow!("not a supported audio file ({e})"))
}

/// The length in seconds from the file's header, when the header says.
pub fn probe_duration(path: &Path) -> Option<f64> {
    let format = open(path).ok()?;
    let track = format.default_track(TrackType::Audio)?;
    let frames = track.num_frames?;
    let rate = track.codec_params.as_ref()?.audio()?.sample_rate.unwrap_or(SR);
    Some(frames as f64 / f64::from(rate))
}

/// Decodes the whole file to 48 kHz interleaved stereo.
pub fn decode_file(path: &Path) -> anyhow::Result<Vec<f32>> {
    let mut format = open(path)?;
    let track = format.default_track(TrackType::Audio).ok_or_else(|| anyhow!("the file has no audio track"))?;
    let track_id = track.id;
    let delay = track.delay.unwrap_or(0) as usize;
    let params = track
        .codec_params
        .as_ref()
        .and_then(|p| p.audio())
        .ok_or_else(|| anyhow!("the file has no audio track"))?
        .clone();

    if params.codec == CODEC_ID_OPUS {
        return decode_opus(format.as_mut(), track_id, delay);
    }

    let mut decoder = symphonia::default::get_codecs()
        .make_audio_decoder(&params, &AudioDecoderOptions::default())
        .map_err(|e| anyhow!("this kind of audio isn't supported ({e})"))?;

    let mut stereo = Vec::new();
    let mut rate = params.sample_rate.unwrap_or(SR);
    let mut scratch: Vec<f32> = Vec::new();
    loop {
        let packet = match format.next_packet() {
            Ok(Some(p)) => p,
            Ok(None) | Err(SymphoniaError::ResetRequired) => break,
            Err(SymphoniaError::IoError(e)) if e.kind() == std::io::ErrorKind::UnexpectedEof => break,
            Err(e) => return Err(anyhow!("couldn't read the file ({e})")),
        };
        if packet.track_id != track_id {
            continue;
        }
        let buf = match decoder.decode(&packet) {
            Ok(b) => b,
            Err(SymphoniaError::DecodeError(_)) => continue, // skip a damaged packet, like players do
            Err(e) => return Err(anyhow!("couldn't decode the file ({e})")),
        };
        rate = buf.spec().rate();
        let channels = buf.spec().channels().count().max(1);
        scratch.resize(buf.samples_interleaved(), 0.0);
        buf.copy_to_slice_interleaved(&mut scratch);
        push_as_stereo(&mut stereo, &scratch, channels);
    }
    if stereo.is_empty() {
        bail!("the file contains no audio");
    }
    resample_to_sr(stereo, rate)
}

fn decode_opus(format: &mut dyn FormatReader, track_id: u32, delay: usize) -> anyhow::Result<Vec<f32>> {
    let mut decoder = opus_decoder::OpusDecoder::new(SR, 2).map_err(|e| anyhow!("Opus decoder: {e:?}"))?;
    let mut pcm = vec![0f32; decoder.max_frame_size_per_channel() * 2];
    let mut stereo = Vec::new();
    while let Ok(Some(packet)) = format.next_packet() {
        if packet.track_id != track_id {
            continue;
        }
        match decoder.decode_float(&packet.data, &mut pcm, false) {
            Ok(frames) => stereo.extend_from_slice(&pcm[..frames * 2]),
            Err(e) => log::warn!("skipping a damaged Opus packet: {e:?}"),
        }
    }
    let skip = (delay * 2).min(stereo.len());
    stereo.drain(..skip);
    if stereo.is_empty() {
        bail!("the file contains no audio");
    }
    Ok(stereo)
}

fn push_as_stereo(out: &mut Vec<f32>, interleaved: &[f32], channels: usize) {
    match channels {
        1 => out.extend(interleaved.iter().flat_map(|&s| [s, s])),
        2 => out.extend_from_slice(interleaved),
        n => out.extend(interleaved.chunks_exact(n).flat_map(|f| [f[0], f[1]])),
    }
}

/// Converts interleaved stereo at `rate` to 48 kHz.
pub fn resample_to_sr(stereo: Vec<f32>, rate: u32) -> anyhow::Result<Vec<f32>> {
    if rate == SR {
        return Ok(stereo);
    }
    let frames = stereo.len() / 2;
    let input = InterleavedSlice::new(&stereo, 2, frames).map_err(|e| anyhow!("resampling: {e}"))?;
    let mut resampler = Fft::<f32>::new(rate as usize, SR as usize, 1024, 2, FixedSync::Both)
        .map_err(|e| anyhow!("resampling from {rate} Hz: {e}"))?;
    let out = resampler.process_all(&input, frames, None).map_err(|e| anyhow!("resampling: {e}"))?;
    Ok(out.take_data())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write_wav(path: &Path, rate: u32, channels: u16, seconds: f32) {
        let spec = hound::WavSpec {
            channels,
            sample_rate: rate,
            bits_per_sample: 16,
            sample_format: hound::SampleFormat::Int,
        };
        let mut w = hound::WavWriter::create(path, spec).unwrap();
        for i in 0..(seconds * rate as f32) as usize {
            let v = (0.5 * (i as f32 * 2.0 * std::f32::consts::PI * 440.0 / rate as f32).sin() * 32767.0) as i16;
            for _ in 0..channels {
                w.write_sample(v).unwrap();
            }
        }
        w.finalize().unwrap();
    }

    #[test]
    fn mono_44k_becomes_stereo_48k_of_the_same_length() {
        let dir = std::env::temp_dir().join(format!("lm-decode-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("tone.wav");
        write_wav(&path, 44_100, 1, 1.5);
        let data = decode_file(&path).unwrap();
        let frames = data.len() / 2;
        assert!((frames as i64 - 72_000).abs() < 50, "got {frames} frames");
        assert!(data.chunks_exact(2).all(|f| f[0].to_bits() == f[1].to_bits()));
        let peak = data.iter().fold(0f32, |m, &x| m.max(x.abs()));
        assert!((peak - 0.5).abs() < 0.03, "peak {peak}");
        assert!((probe_duration(&path).unwrap() - 1.5).abs() < 1e-3);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn audio_extensions_are_case_insensitive() {
        assert!(is_audio_file(Path::new("a/B.MP3")));
        assert!(is_audio_file(Path::new("x.Opus")));
        assert!(!is_audio_file(Path::new("clip.wav.part")));
        assert!(!is_audio_file(Path::new("notes.txt")));
    }
}
