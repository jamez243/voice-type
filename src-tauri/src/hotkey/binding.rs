#![cfg_attr(not(any(test, target_os = "windows")), allow(dead_code))]

use serde::{Deserialize, Serialize};

pub const VK_F1: u32 = 0x70;
pub const VK_F17: u32 = 0x80;
pub const VK_F24: u32 = 0x87;
pub const VK_V: u32 = 0x56;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Binding {
    pub vk: u32,
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub win: bool,
}

impl Binding {
    pub fn f17() -> Self {
        Self {
            vk: VK_F17,
            ctrl: false,
            alt: false,
            shift: false,
            win: false,
        }
    }

    /// The default for new installs: most keyboards have no F17.
    pub fn ctrl_shift_space() -> Self {
        Self {
            vk: 0x20,
            ctrl: true,
            alt: false,
            shift: true,
            win: false,
        }
    }

    pub fn ctrl_alt_v() -> Self {
        Self {
            vk: VK_V,
            ctrl: true,
            alt: true,
            shift: false,
            win: false,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Mods {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub win: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KeyEvent {
    pub vk: u32,
    pub down: bool,
    pub repeat: bool,
    pub mods: Mods,
    pub time_ms: u64,
}

pub fn is_modifier_vk(vk: u32) -> bool {
    matches!(
        vk,
        0x10 | 0x11 | 0x12 | 0x5B | 0x5C | 0xA0 | 0xA1 | 0xA2 | 0xA3 | 0xA4 | 0xA5
    )
}

pub fn binding_is_usable(binding: &Binding) -> bool {
    binding.vk > 0 && binding.vk <= 0xFE && !is_modifier_vk(binding.vk)
}

pub fn same_binding(binding: &Binding, event: &KeyEvent) -> bool {
    binding.vk == event.vk
        && binding.ctrl == event.mods.ctrl
        && binding.alt == event.mods.alt
        && binding.shift == event.mods.shift
        && binding.win == event.mods.win
}

pub fn matches_binding(global: &Binding, single: Option<&Binding>, event: &KeyEvent) -> bool {
    if is_modifier_vk(event.vk) {
        return false;
    }
    same_binding(global, event) || single.is_some_and(|binding| same_binding(binding, event))
}

#[cfg_attr(not(test), allow(dead_code))]
pub fn key_name(vk: u32) -> String {
    match vk {
        0x08 => "Backspace".to_string(),
        0x09 => "Tab".to_string(),
        0x0D => "Enter".to_string(),
        0x1B => "Esc".to_string(),
        0x20 => "Space".to_string(),
        0x21 => "PageUp".to_string(),
        0x22 => "PageDown".to_string(),
        0x23 => "End".to_string(),
        0x24 => "Home".to_string(),
        0x25 => "Left".to_string(),
        0x26 => "Up".to_string(),
        0x27 => "Right".to_string(),
        0x28 => "Down".to_string(),
        0x2D => "Insert".to_string(),
        0x2E => "Delete".to_string(),
        0x30..=0x39 => char::from(vk as u8).to_string(),
        0x41..=0x5A => char::from(vk as u8).to_string(),
        VK_F1..=VK_F24 => format!("F{}", vk - VK_F1 + 1),
        _ => format!("VK_{vk:02X}"),
    }
}

#[cfg_attr(not(test), allow(dead_code))]
pub fn format_binding(binding: &Binding) -> String {
    let mut parts = Vec::new();
    if binding.ctrl {
        parts.push("Ctrl".to_string());
    }
    if binding.alt {
        parts.push("Alt".to_string());
    }
    if binding.shift {
        parts.push("Shift".to_string());
    }
    if binding.win {
        parts.push("Win".to_string());
    }
    parts.push(key_name(binding.vk));
    parts.join("+")
}

#[cfg_attr(not(test), allow(dead_code))]
pub fn parse_binding(text: &str) -> Option<Binding> {
    let text = text.trim();
    if text.is_empty() {
        return None;
    }
    let mut parts: Vec<&str> = text.split('+').map(str::trim).filter(|p| !p.is_empty()).collect();
    let key = parts.pop()?;
    let mut binding = Binding {
        vk: parse_key(key)?,
        ctrl: false,
        alt: false,
        shift: false,
        win: false,
    };
    for part in parts {
        match part.to_ascii_lowercase().as_str() {
            "ctrl" | "control" => binding.ctrl = true,
            "alt" | "option" => binding.alt = true,
            "shift" => binding.shift = true,
            "win" | "meta" | "super" => binding.win = true,
            _ => return None,
        }
    }
    if !binding_is_usable(&binding) {
        return None;
    }
    Some(binding)
}

#[cfg_attr(not(test), allow(dead_code))]
fn parse_key(key: &str) -> Option<u32> {
    let key = key.trim();
    if key.len() == 1 {
        let ch = key.chars().next()?.to_ascii_uppercase();
        if ch.is_ascii_alphabetic() {
            return Some(ch as u32);
        }
        if ch.is_ascii_digit() {
            return Some(ch as u32);
        }
    }
    let lower = key.to_ascii_lowercase();
    if let Some(rest) = lower.strip_prefix('f') {
        if let Ok(n) = rest.parse::<u32>() {
            if (1..=24).contains(&n) {
                return Some(VK_F1 + n - 1);
            }
        }
    }
    Some(match lower.as_str() {
        "backspace" => 0x08,
        "tab" => 0x09,
        "enter" | "return" => 0x0D,
        "esc" | "escape" => 0x1B,
        "space" => 0x20,
        "pageup" => 0x21,
        "pagedown" => 0x22,
        "end" => 0x23,
        "home" => 0x24,
        "left" => 0x25,
        "up" => 0x26,
        "right" => 0x27,
        "down" => 0x28,
        "insert" => 0x2D,
        "delete" | "del" => 0x2E,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn f17_is_vk_0x80_and_formats() {
        assert_eq!(VK_F17, 0x80);
        assert_eq!(format_binding(&Binding::f17()), "F17");
        assert_eq!(parse_binding("F17"), Some(Binding::f17()));
        assert_eq!(key_name(0x7C), "F13");
        assert_eq!(key_name(0x87), "F24");
    }

    #[test]
    fn ctrl_alt_v_roundtrip() {
        assert_eq!(format_binding(&Binding::ctrl_alt_v()), "Ctrl+Alt+V");
        assert_eq!(parse_binding("ctrl+alt+v"), Some(Binding::ctrl_alt_v()));
        assert_eq!(
            parse_binding("Ctrl+Alt+Shift+Win+F13").unwrap(),
            Binding {
                vk: 0x7C,
                ctrl: true,
                alt: true,
                shift: true,
                win: true,
            }
        );
    }

    #[test]
    fn rejects_bad_shortcuts() {
        assert!(parse_binding("").is_none());
        assert!(parse_binding("Ctrl+").is_none());
        assert!(parse_binding("NotAKey").is_none());
        assert!(parse_binding("Ctrl").is_none());
        assert!(parse_binding("F25").is_none());
    }

    fn event(vk: u32, mods: Mods) -> KeyEvent {
        KeyEvent {
            vk,
            down: true,
            repeat: false,
            mods,
            time_ms: 0,
        }
    }

    #[test]
    fn matching_requires_exact_modifiers() {
        let global = Binding::f17();
        let single = Binding::ctrl_alt_v();
        let f17 = event(VK_F17, Mods::default());
        assert!(matches_binding(&global, Some(&single), &f17));

        let chord = event(
            VK_V,
            Mods {
                ctrl: true,
                alt: true,
                shift: false,
                win: false,
            },
        );
        assert!(matches_binding(&global, Some(&single), &chord));

        let ctrl_v = event(
            VK_V,
            Mods {
                ctrl: true,
                alt: false,
                shift: false,
                win: false,
            },
        );
        assert!(!matches_binding(&global, Some(&single), &ctrl_v));

        let plain_v = event(VK_V, Mods::default());
        assert!(!matches_binding(&global, Some(&single), &plain_v));

        let extra = event(
            VK_V,
            Mods {
                ctrl: true,
                alt: true,
                shift: true,
                win: false,
            },
        );
        assert!(!matches_binding(&global, Some(&single), &extra));

        let ctrl_key = event(0x11, Mods { ctrl: true, ..Mods::default() });
        assert!(!matches_binding(&global, Some(&single), &ctrl_key));
    }
}
