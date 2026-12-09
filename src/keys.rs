//! Hotkeys as Windows virtual-key codes plus modifier flags, the format `config.json` stores.

use serde::{Deserialize, Serialize};

pub const MOD_ALT: u32 = 0x1;
pub const MOD_CONTROL: u32 = 0x2;
pub const MOD_SHIFT: u32 = 0x4;
pub const MOD_WIN: u32 = 0x8;

pub const VK_BACK: u32 = 0x08;
pub const VK_ESCAPE: u32 = 0x1B;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Hotkey {
    pub mods: u32,
    pub vk: u32,
}

/// Shift, Ctrl, Alt and the Windows keys, in all their left/right variants.
#[cfg_attr(all(not(windows), not(test)), expect(dead_code, reason = "only the Windows keyboard reader needs it"))]
pub fn is_modifier(vk: u32) -> bool {
    matches!(vk, 0x10 | 0x11 | 0x12 | 0x5B | 0x5C | 0xA0..=0xA5)
}

pub fn key_name(vk: u32) -> String {
    let special = match vk {
        0x09 => "Tab",
        0x0D => "Enter",
        0x13 => "Pause",
        0x14 => "CapsLock",
        0x20 => "Space",
        0x21 => "PageUp",
        0x22 => "PageDown",
        0x23 => "End",
        0x24 => "Home",
        0x25 => "Left",
        0x26 => "Up",
        0x27 => "Right",
        0x28 => "Down",
        0x2C => "PrintScreen",
        0x2D => "Insert",
        0x2E => "Delete",
        0x6A => "Num *",
        0x6B => "Num +",
        0x6D => "Num -",
        0x6E => "Num .",
        0x6F => "Num /",
        0x90 => "NumLock",
        0x91 => "ScrollLock",
        0xAD => "Mute",
        0xAE => "Vol-",
        0xAF => "Vol+",
        0xB0 => "Next track",
        0xB1 => "Prev track",
        0xB2 => "Stop media",
        0xB3 => "Play/Pause",
        _ => "",
    };
    if !special.is_empty() {
        return special.to_owned();
    }
    match vk {
        0x30..=0x39 | 0x41..=0x5A => char::from_u32(vk).map_or_else(String::new, String::from),
        0x60..=0x69 => format!("Num {}", vk - 0x60),
        0x70..=0x87 => format!("F{}", vk - 0x6F),
        _ => crate::platform::system_key_name(vk).unwrap_or_else(|| format!("Key {vk}")),
    }
}

pub fn mods_text(mods: u32) -> String {
    [(MOD_CONTROL, "Ctrl"), (MOD_ALT, "Alt"), (MOD_SHIFT, "Shift"), (MOD_WIN, "Win")]
        .iter()
        .filter(|(flag, _)| mods & flag != 0)
        .map(|(_, name)| *name)
        .collect::<Vec<_>>()
        .join("+")
}

impl std::fmt::Display for Hotkey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let m = mods_text(self.mods);
        if m.is_empty() { write!(f, "{}", key_name(self.vk)) } else { write!(f, "{m}+{}", key_name(self.vk)) }
    }
}

/// Maps an egui key to a virtual-key code. Used where the OS can't be asked directly (tests,
/// non-Windows builds); on Windows the hotkey dialog reads the keyboard itself, which also tells
/// the number pad apart from the top-row digits.
pub fn vk_from_egui(key: egui::Key) -> Option<u32> {
    use egui::Key as K;
    let vk = match key {
        K::Escape => VK_ESCAPE,
        K::Backspace => VK_BACK,
        K::Tab => 0x09,
        K::Enter => 0x0D,
        K::Space => 0x20,
        K::PageUp => 0x21,
        K::PageDown => 0x22,
        K::End => 0x23,
        K::Home => 0x24,
        K::ArrowLeft => 0x25,
        K::ArrowUp => 0x26,
        K::ArrowRight => 0x27,
        K::ArrowDown => 0x28,
        K::Insert => 0x2D,
        K::Delete => 0x2E,
        _ => {
            let name = key.name();
            let mut chars = name.chars();
            match (chars.next(), chars.next()) {
                (Some(c), None) if c.is_ascii_alphanumeric() => u32::from(c.to_ascii_uppercase()),
                _ => {
                    let n: u32 = name.strip_prefix('F')?.parse().ok()?;
                    if (1..=24).contains(&n) { 0x6F + n } else { return None }
                }
            }
        }
    };
    Some(vk)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_match_the_old_app() {
        assert_eq!(Hotkey { mods: MOD_CONTROL, vk: 0x67 }.to_string(), "Ctrl+Num 7");
        assert_eq!(Hotkey { mods: 0, vk: 0x61 }.to_string(), "Num 1");
        assert_eq!(Hotkey { mods: MOD_CONTROL | MOD_SHIFT, vk: 0x41 }.to_string(), "Ctrl+Shift+A");
        assert_eq!(Hotkey { mods: MOD_ALT, vk: 0x7B }.to_string(), "Alt+F12");
        assert_eq!(key_name(0xB3), "Play/Pause");
    }

    #[test]
    fn egui_keys_map_to_virtual_keys() {
        assert_eq!(vk_from_egui(egui::Key::A), Some(0x41));
        assert_eq!(vk_from_egui(egui::Key::Num7), Some(0x37));
        assert_eq!(vk_from_egui(egui::Key::F5), Some(0x74));
        assert_eq!(vk_from_egui(egui::Key::Escape), Some(VK_ESCAPE));
    }

    #[test]
    fn modifier_keys_are_recognised() {
        assert!(is_modifier(0x11) && is_modifier(0xA4) && is_modifier(0x5B));
        assert!(!is_modifier(0x41));
    }
}
