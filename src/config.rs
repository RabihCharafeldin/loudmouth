//! `config.json`, in the same format the Python version used, so both read the same settings.

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::audio::voice::VoiceSettings;
use crate::keys::Hotkey;
use crate::overlay::Corner;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SoundSettings {
    #[serde(default)]
    pub hotkey: Option<Hotkey>,
    /// Percent, 0 to 200.
    #[serde(default = "hundred")]
    pub volume: i32,
}

impl Default for SoundSettings {
    fn default() -> Self {
        Self { hotkey: None, volume: 100 }
    }
}

fn hundred() -> i32 {
    100
}
fn seventy() -> i32 {
    70
}
fn fifty() -> i32 {
    50
}
fn yes() -> bool {
    true
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[expect(clippy::struct_excessive_bools, reason = "independent on/off settings")]
pub struct Config {
    #[serde(default)]
    pub mic_device: String,
    #[serde(default)]
    pub out_device: String,
    #[serde(default)]
    pub mon_device: String,
    #[serde(default = "hundred")]
    pub mic_volume: i32,
    #[serde(default = "seventy")]
    pub sfx_volume: i32,
    #[serde(default = "fifty")]
    pub mon_volume: i32,
    #[serde(default = "yes")]
    pub mic_on: bool,
    #[serde(default = "yes")]
    pub monitor_on: bool,
    #[serde(default)]
    pub stop_hotkey: Option<Hotkey>,
    /// The window's size and position as `WIDTHxHEIGHT+X+Y` in screen pixels.
    #[serde(default)]
    pub geometry: String,
    /// File name -> its settings.
    #[serde(default)]
    pub sounds: BTreeMap<String, SoundSettings>,
    #[serde(default)]
    pub voice: VoiceSettings,
    /// Switches the voice changer on and off.
    #[serde(default)]
    pub voice_hotkey: Option<Hotkey>,
    /// Voice id -> the hotkey that picks it.
    #[serde(default)]
    pub voice_hotkeys: BTreeMap<String, Hotkey>,
    /// Become Windows' default microphone while open, and give it back on closing.
    #[serde(default = "yes")]
    pub take_over_mic: bool,
    /// The microphone to give the default back to: Windows' id for it, and its name.
    #[serde(default)]
    pub real_mic: String,
    #[serde(default)]
    pub real_mic_name: String,
    /// The voices that "next voice" and "previous voice" step through (all of them when empty).
    #[serde(default)]
    pub voice_favorites: Vec<String>,
    #[serde(default)]
    pub voice_next_hotkey: Option<Hotkey>,
    #[serde(default)]
    pub voice_prev_hotkey: Option<Hotkey>,
    /// Shows or hides the quick-switch list on top of the game.
    #[serde(default)]
    pub overlay_hotkey: Option<Hotkey>,
    /// Show the in-game card when a hotkey changes the voice.
    #[serde(default = "yes")]
    pub overlay_on: bool,
    #[serde(default)]
    pub overlay_corner: Corner,
    /// Anything else in the file is kept as it was.
    #[serde(flatten)]
    pub extra: serde_json::Map<String, serde_json::Value>,
}

impl Default for Config {
    fn default() -> Self {
        serde_json::from_str("{}").unwrap_or_else(|_| unreachable!("every field has a default"))
    }
}

impl Config {
    pub fn load(path: &Path) -> Self {
        match fs::read_to_string(path) {
            Ok(text) => serde_json::from_str(&text).unwrap_or_else(|e| {
                log::error!("reading {}: {e}", path.display());
                Self::default()
            }),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Self::default(),
            Err(e) => {
                log::error!("reading {}: {e}", path.display());
                Self::default()
            }
        }
    }

    /// Writes the file atomically: a temporary file renamed over the old one.
    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        let text = serde_json::to_string_pretty(self).map_err(std::io::Error::other)?;
        let mut tmp = path.as_os_str().to_owned();
        tmp.push(".tmp");
        fs::write(&tmp, text)?;
        // On Windows a virus scanner can hold the file for a moment, so retry briefly.
        let mut last = Ok(());
        for _ in 0..5 {
            last = fs::rename(&tmp, path);
            if last.is_ok() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(40));
        }
        last
    }

    /// Parses `geometry`.
    pub fn window_geometry(&self) -> Option<Geometry> {
        let (size, pos) = match self.geometry.find(['+', '-']) {
            Some(i) => (&self.geometry[..i], Some(&self.geometry[i..])),
            None => (self.geometry.as_str(), None),
        };
        let (w, h) = size.split_once('x')?;
        let (w, h) = (w.trim().parse().ok()?, h.trim().parse().ok()?);
        let pos = pos.and_then(|p| {
            // "+X+Y", where X or Y may be negative ("+-1200+30") on a second monitor
            let sign = |s: &str| if s.starts_with('-') { -1.0 } else { 1.0 };
            let rest = &p[1..];
            let skip = usize::from(rest.starts_with('-'));
            let split = rest[skip..].find(['+', '-'])? + skip;
            let x: f32 = rest[..split].parse().ok()?;
            let y: f32 = rest[split + 1..].parse().ok()?;
            Some((sign(p) * x, y))
        });
        Some(Geometry { width: w, height: h, position: pos })
    }
}

/// The saved window size and position, in screen pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Geometry {
    pub width: f32,
    pub height: f32,
    pub position: Option<(f32, f32)>,
}

#[cfg(test)]
mod tests {
    use super::*;

    const PYTHON_CONFIG: &str = r#"{
      "mic_device": "Headset Microphone (HyperX Virtual Surround Sound)",
      "out_device": "CABLE Input (VB-Audio Virtual Cable)",
      "mon_device": "Headset Earphone (HyperX Virtual Surround Sound)",
      "mic_volume": 100, "sfx_volume": 200, "mon_volume": 60,
      "mic_on": true, "monitor_on": true,
      "stop_hotkey": {"mods": 2, "vk": 96},
      "geometry": "1080x860+455+74",
      "sounds": {
        "Airhorn.wav": {"hotkey": {"mods": 2, "vk": 103}, "volume": 100},
        "Nasheed 𝕊.wav": {"hotkey": null, "volume": 150}
      },
      "future_setting": [1, 2]
    }"#;

    #[test]
    fn reads_the_python_versions_file_and_keeps_unknown_keys() {
        let cfg: Config = serde_json::from_str(PYTHON_CONFIG).unwrap();
        assert_eq!(cfg.sfx_volume, 200);
        assert_eq!(cfg.stop_hotkey, Some(Hotkey { mods: 2, vk: 96 }));
        assert_eq!(cfg.sounds["Airhorn.wav"].hotkey, Some(Hotkey { mods: 2, vk: 103 }));
        assert_eq!(cfg.sounds["Nasheed 𝕊.wav"].volume, 150);
        let back: serde_json::Value = serde_json::from_str(&serde_json::to_string(&cfg).unwrap()).unwrap();
        assert_eq!(back["future_setting"], serde_json::json!([1, 2]));
    }

    #[test]
    fn missing_fields_get_the_same_defaults_as_before() {
        let cfg = Config::default();
        assert_eq!((cfg.mic_volume, cfg.sfx_volume, cfg.mon_volume), (100, 70, 50));
        assert!(cfg.mic_on && cfg.monitor_on);
        assert!(!cfg.voice.enabled, "the voice changer starts off");
        assert!(cfg.overlay_on && cfg.overlay_corner == Corner::TopRight && cfg.voice_favorites.is_empty());
        assert!(cfg.take_over_mic && cfg.real_mic.is_empty());
    }

    #[test]
    fn voice_settings_are_saved() {
        let mut cfg = Config::default();
        cfg.voice.enabled = true;
        cfg.voice.preset = "demon".into();
        cfg.voice_hotkeys.insert("demon".into(), Hotkey { mods: 2, vk: 0x31 });
        cfg.voice_favorites = vec!["demon".into(), "robot".into()];
        cfg.voice_next_hotkey = Some(Hotkey { mods: 2, vk: 0x69 });
        cfg.overlay_corner = Corner::BottomLeft;
        cfg.overlay_on = false;
        let back: Config = serde_json::from_str(&serde_json::to_string(&cfg).unwrap()).unwrap();
        assert_eq!(back, cfg);
        assert!(back.extra.is_empty(), "the new keys aren't mistaken for unknown ones");
    }

    #[test]
    fn geometry_parses_size_and_position() {
        let mut cfg = Config { geometry: "1080x860+455+74".into(), ..Config::default() };
        assert_eq!(
            cfg.window_geometry(),
            Some(Geometry { width: 1080.0, height: 860.0, position: Some((455.0, 74.0)) })
        );
        cfg.geometry = "900x700+-1200+30".into();
        assert_eq!(cfg.window_geometry().and_then(|g| g.position), Some((-1200.0, 30.0)));
        cfg.geometry = "1080x860".into();
        assert_eq!(cfg.window_geometry(), Some(Geometry { width: 1080.0, height: 860.0, position: None }));
        cfg.geometry = String::new();
        assert_eq!(cfg.window_geometry(), None);
    }
}
