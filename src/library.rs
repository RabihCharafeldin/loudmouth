//! The sounds folder: listing files, decoding and caching them, and file-name helpers.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::SystemTime;

use crate::audio::decode::{decode_file, is_audio_file};
use crate::audio::loudness::level_sound;
use crate::audio::mixer::{PREVIEW_KEY, SoundData};

pub struct Library {
    dir: PathBuf,
    cache: Mutex<HashMap<String, (Option<SystemTime>, SoundData)>>,
}

impl Library {
    pub fn new(dir: PathBuf) -> Self {
        Self { dir, cache: Mutex::default() }
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    pub fn path(&self, name: &str) -> PathBuf {
        self.dir.join(name)
    }

    /// Audio files in the folder, sorted case-insensitively.
    pub fn list_files(&self) -> Vec<String> {
        let _ = fs::create_dir_all(&self.dir);
        let mut names: Vec<String> = fs::read_dir(&self.dir)
            .map(|rd| {
                rd.filter_map(Result::ok)
                    .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
                    .filter(|e| is_audio_file(&e.path()))
                    .filter_map(|e| e.file_name().into_string().ok())
                    .collect()
            })
            .unwrap_or_default();
        names.sort_by_key(|n| n.to_lowercase());
        names
    }

    fn mtime(&self, name: &str) -> Option<SystemTime> {
        fs::metadata(self.path(name)).and_then(|m| m.modified()).ok()
    }

    /// The decoded sound if it's cached and the file hasn't changed since.
    pub fn cached(&self, name: &str) -> Option<SoundData> {
        let mtime = self.mtime(name);
        let cache = self.cache.lock().ok()?;
        cache.get(name).filter(|(t, _)| *t == mtime).map(|(_, d)| d.clone())
    }

    /// Decodes and levels the file (slow: call it off the UI thread).
    pub fn load(&self, name: &str) -> anyhow::Result<SoundData> {
        if let Some(d) = self.cached(name) {
            return Ok(d);
        }
        let mtime = self.mtime(name);
        let mut data = decode_file(&self.path(name))?;
        level_sound(&mut data);
        let data: SoundData = data.into();
        if let Ok(mut cache) = self.cache.lock() {
            cache.insert(name.to_owned(), (mtime, data.clone()));
        }
        Ok(data)
    }

    pub fn forget(&self, name: &str) {
        if let Ok(mut c) = self.cache.lock() {
            c.remove(name);
        }
    }

    pub fn prune(&self, keep: &[String]) {
        if let Ok(mut c) = self.cache.lock() {
            c.retain(|k, _| keep.contains(k));
        }
    }
}

/// The number the audio engine knows a sound by. Never `PREVIEW_KEY`.
pub fn sound_key(name: &str) -> u64 {
    // FNV-1a: stable and good enough to tell a few hundred file names apart.
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in name.to_lowercase().bytes() {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    if h == PREVIEW_KEY { 1 } else { h }
}

/// The name shown on a pad: the file name without its extension.
pub fn display_name(file_name: &str) -> &str {
    Path::new(file_name).file_stem().and_then(|s| s.to_str()).unwrap_or(file_name)
}

/// The extension including its dot, or "".
pub fn extension(file_name: &str) -> String {
    Path::new(file_name).extension().and_then(|e| e.to_str()).map_or_else(String::new, |e| format!(".{e}"))
}

/// Characters Windows doesn't allow in file names.
pub const FORBIDDEN: &[char] = &['<', '>', ':', '"', '/', '\\', '|', '?', '*'];

/// A user-typed name made safe for a file name, at most 80 characters.
pub fn clean_name(text: &str) -> String {
    let cleaned: String = text.chars().filter(|c| !FORBIDDEN.contains(c) && !c.is_control()).collect();
    cleaned.trim().chars().take(80).collect::<String>().trim().to_owned()
}

/// `path`, or `name (2).ext`, `name (3).ext`... if it already exists.
pub fn unique_path(path: &Path) -> PathBuf {
    if !path.exists() {
        return path.to_path_buf();
    }
    let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("sound");
    let ext = path.extension().and_then(|e| e.to_str()).map_or_else(String::new, |e| format!(".{e}"));
    (2..u32::MAX)
        .map(|i| path.with_file_name(format!("{stem} ({i}){ext}")))
        .find(|p| !p.exists())
        .unwrap_or_else(|| path.to_path_buf())
}

/// Each pad's accent colour, picked from its name so it never changes.
pub fn tile_color_index(name: &str, palette_len: usize) -> usize {
    crc32fast::hash(name.to_lowercase().as_bytes()) as usize % palette_len
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_cleaned_like_before() {
        assert_eq!(clean_name("  my: clip?  "), "my clip");
        assert_eq!(clean_name(&"x".repeat(100)).len(), 80);
        assert_eq!(display_name("Airhorn.wav"), "Airhorn");
        assert_eq!(display_name("Song (clip).ogg"), "Song (clip)");
        assert_eq!(extension("a.b.MP3"), ".MP3");
    }

    #[test]
    fn tile_colours_match_the_python_version() {
        // zlib.crc32("airhorn.wav") % 10 in the old app
        assert_eq!(tile_color_index("Airhorn.wav", 10), (crc32fast::hash(b"airhorn.wav") % 10) as usize);
    }

    #[test]
    fn unique_paths_count_up() {
        let dir = std::env::temp_dir().join(format!("lm-unique-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let p = dir.join("Clip.wav");
        assert_eq!(unique_path(&p), p);
        fs::write(&p, b"x").unwrap();
        fs::write(dir.join("Clip (2).wav"), b"x").unwrap();
        assert_eq!(unique_path(&p), dir.join("Clip (3).wav"));
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn sound_keys_are_stable_and_never_the_preview_key() {
        assert_eq!(sound_key("Airhorn.wav"), sound_key("AIRHORN.WAV"));
        assert_ne!(sound_key("a.wav"), sound_key("b.wav"));
        assert_ne!(sound_key(""), PREVIEW_KEY);
    }

    #[test]
    fn the_library_lists_only_audio_files_sorted() {
        let dir = std::env::temp_dir().join(format!("lm-lib-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        for n in ["b.wav", "A.mp3", "notes.txt", "c.wav.part"] {
            fs::write(dir.join(n), b"").unwrap();
        }
        let lib = Library::new(dir.clone());
        assert_eq!(lib.list_files(), vec!["A.mp3", "b.wav"]);
        fs::remove_dir_all(&dir).unwrap();
    }
}
