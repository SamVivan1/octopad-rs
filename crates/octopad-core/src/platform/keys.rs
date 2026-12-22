//! Key names -> virtual-key codes and the event sequences that type them.
//! Pure data; the operating system part sends the events.

/// One keyboard event to inject.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeyEvent {
    /// A virtual key; `extended` sets `KEYEVENTF_EXTENDEDKEY`.
    Vk { vk: u16, up: bool, extended: bool },
    /// One UTF-16 code unit typed as a character (`KEYEVENTF_UNICODE`).
    Unit { unit: u16, up: bool },
}

pub const VK_CONTROL: u16 = 0x11;
pub const VK_MENU: u16 = 0x12;
pub const VK_SHIFT: u16 = 0x10;
pub const VK_LWIN: u16 = 0x5B;
pub const VK_RETURN: u16 = 0x0D;
pub const VK_TAB: u16 = 0x09;

pub fn modifier_vk(name: &str) -> Option<u16> {
    match name {
        "ctrl" => Some(VK_CONTROL),
        "alt" => Some(VK_MENU),
        "shift" => Some(VK_SHIFT),
        "super" => Some(VK_LWIN),
        _ => None,
    }
}

/// Config key name -> virtual-key code (letters, digits, F1-F24, named keys).
pub fn vk_for(key: &str) -> Option<u16> {
    let upper = key.trim().to_ascii_uppercase();
    let mut chars = upper.chars();
    if let (Some(first), None) = (chars.next(), chars.clone().next())
        && (first.is_ascii_uppercase() || first.is_ascii_digit())
    {
        return Some(first as u16);
    }
    if let Some(number) = upper.strip_prefix('F').and_then(|n| n.parse::<u16>().ok())
        && (1..=24).contains(&number)
        && upper.len() >= 2
    {
        return Some(0x70 + number - 1);
    }
    Some(match upper.as_str() {
        "ENTER" => 0x0D,
        "ESC" => 0x1B,
        "BACKSPACE" => 0x08,
        "TAB" => 0x09,
        "SPACE" => 0x20,
        "UP" => 0x26,
        "DOWN" => 0x28,
        "LEFT" => 0x25,
        "RIGHT" => 0x27,
        "HOME" => 0x24,
        "END" => 0x23,
        "PAGE_UP" => 0x21,
        "PAGE_DOWN" => 0x22,
        "DELETE" => 0x2E,
        _ => return None,
    })
}

/// The config key name for a key pressed in the window, and whether the name
/// itself says Shift was held. `None` for a key no shortcut can hold.
///
/// The window reports Shift+1 as `!` without Shift. Only the US digit row is
/// undone here: on another layout the symbol can belong to a different digit.
pub fn key_from_press(pressed: &str) -> Option<(String, bool)> {
    const SHIFTED_DIGITS: &str = ")!@#$%^&*(";
    if let Some(digit) = SHIFTED_DIGITS.find(pressed)
        && pressed.len() == 1
    {
        return Some((digit.to_string(), true));
    }
    let name = match pressed {
        "escape" => "ESC".to_string(),
        "pageup" => "PAGE_UP".to_string(),
        "pagedown" => "PAGE_DOWN".to_string(),
        other => other.to_ascii_uppercase(),
    };
    vk_for(&name).is_some().then_some((name, false))
}

pub fn media_vk(key: &str) -> Option<u16> {
    Some(match key {
        "MUTE" => 0xAD,
        "VOL_UP" => 0xAF,
        "VOL_DOWN" => 0xAE,
        "PLAY_PAUSE" => 0xB3,
        "NEXT_TRACK" => 0xB0,
        "PREV_TRACK" => 0xB1,
        _ => return None,
    })
}

/// Keys that need `KEYEVENTF_EXTENDEDKEY` (arrows, navigation, media).
pub fn is_extended(vk: u16) -> bool {
    matches!(
        vk,
        0x26 | 0x28 | 0x25 | 0x27 | 0x24 | 0x23 | 0x21 | 0x22 | 0x2E | 0xAD..=0xB3
    )
}

fn vk_event(vk: u16, up: bool) -> KeyEvent {
    KeyEvent::Vk {
        vk,
        up,
        extended: is_extended(vk),
    }
}

/// Modifiers down in order, the key down and up, modifiers up in reverse.
/// Unknown modifier names are skipped, like the Python app.
pub fn shortcut_events(modifiers: &[String], key: &str) -> Result<Vec<KeyEvent>, &'static str> {
    let vk = vk_for(key).ok_or("Target key not selected yet")?;
    let mods: Vec<u16> = modifiers.iter().filter_map(|m| modifier_vk(m)).collect();
    let mut events: Vec<KeyEvent> = mods.iter().map(|&m| vk_event(m, false)).collect();
    events.push(vk_event(vk, false));
    events.push(vk_event(vk, true));
    events.extend(mods.iter().rev().map(|&m| vk_event(m, true)));
    Ok(events)
}

/// `\n` is Enter and `\t` is Tab; everything else is typed as Unicode, one
/// UTF-16 unit at a time (so characters outside the BMP become a surrogate pair).
pub fn text_events(text: &str) -> Vec<KeyEvent> {
    let mut events = Vec::new();
    for ch in text.chars() {
        match ch {
            '\n' => {
                events.push(vk_event(VK_RETURN, false));
                events.push(vk_event(VK_RETURN, true));
            }
            '\t' => {
                events.push(vk_event(VK_TAB, false));
                events.push(vk_event(VK_TAB, true));
            }
            '\r' => {}
            _ => {
                let mut units = [0u16; 2];
                for &unit in ch.encode_utf16(&mut units).iter() {
                    events.push(KeyEvent::Unit { unit, up: false });
                    events.push(KeyEvent::Unit { unit, up: true });
                }
            }
        }
    }
    events
}

pub fn media_events(key: &str) -> Option<Vec<KeyEvent>> {
    let vk = media_vk(key)?;
    Some(vec![vk_event(vk, false), vk_event(vk, true)])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(vk: u16, up: bool) -> KeyEvent {
        KeyEvent::Vk {
            vk,
            up,
            extended: is_extended(vk),
        }
    }

    #[test]
    fn key_names_follow_the_python_table() {
        assert_eq!(vk_for("a"), Some(0x41));
        assert_eq!(vk_for("Z"), Some(0x5A));
        assert_eq!(vk_for("0"), Some(0x30));
        assert_eq!(vk_for("F1"), Some(0x70));
        assert_eq!(vk_for("f12"), Some(0x7B));
        assert_eq!(vk_for("F24"), Some(0x87));
        assert_eq!(vk_for("F25"), None);
        assert_eq!(vk_for("F"), Some(0x46), "a lone F is the letter");
        assert_eq!(vk_for("PAGE_DOWN"), Some(0x22));
        assert_eq!(vk_for("enter"), Some(0x0D));
        assert_eq!(vk_for("nonsense"), None);
        assert_eq!(vk_for(""), None);
    }

    #[test]
    fn a_pressed_key_gets_its_config_name() {
        let named = |key: &str| Some((key.to_string(), false));
        assert_eq!(key_from_press("a"), named("A"));
        assert_eq!(key_from_press("7"), named("7"));
        assert_eq!(key_from_press("f24"), named("F24"));
        assert_eq!(key_from_press("escape"), named("ESC"));
        assert_eq!(key_from_press("pagedown"), named("PAGE_DOWN"));
        assert_eq!(key_from_press("!"), Some(("1".to_string(), true)));
        assert_eq!(key_from_press(")"), Some(("0".to_string(), true)));
        for key in ["", "-", "é", "insert", "menu", "shift"] {
            assert_eq!(key_from_press(key), None, "{key}");
        }
    }

    #[test]
    fn a_shortcut_presses_modifiers_then_releases_them_in_reverse() {
        let events =
            shortcut_events(&["ctrl".into(), "shift".into(), "bogus".into()], "t").unwrap();
        assert_eq!(
            events,
            [
                v(VK_CONTROL, false),
                v(VK_SHIFT, false),
                v(0x54, false),
                v(0x54, true),
                v(VK_SHIFT, true),
                v(VK_CONTROL, true),
            ]
        );
        assert_eq!(
            shortcut_events(&[], "").unwrap_err(),
            "Target key not selected yet"
        );
    }

    #[test]
    fn navigation_and_media_keys_are_extended() {
        let KeyEvent::Vk { extended, .. } = shortcut_events(&[], "LEFT").unwrap()[0] else {
            panic!()
        };
        assert!(extended);
        let KeyEvent::Vk { extended, .. } = shortcut_events(&[], "A").unwrap()[0] else {
            panic!()
        };
        assert!(!extended);
        assert!(
            media_events("PLAY_PAUSE")
                .unwrap()
                .iter()
                .all(|e| matches!(e, KeyEvent::Vk { extended: true, .. }))
        );
        assert!(media_events("EJECT").is_none());
    }

    #[test]
    fn text_uses_unicode_units_and_real_enter_and_tab() {
        let events = text_events("a\né\tz");
        assert_eq!(
            events,
            [
                KeyEvent::Unit {
                    unit: 0x61,
                    up: false
                },
                KeyEvent::Unit {
                    unit: 0x61,
                    up: true
                },
                v(VK_RETURN, false),
                v(VK_RETURN, true),
                KeyEvent::Unit {
                    unit: 0xE9,
                    up: false
                },
                KeyEvent::Unit {
                    unit: 0xE9,
                    up: true
                },
                v(VK_TAB, false),
                v(VK_TAB, true),
                KeyEvent::Unit {
                    unit: 0x7A,
                    up: false
                },
                KeyEvent::Unit {
                    unit: 0x7A,
                    up: true
                },
            ]
        );
    }

    #[test]
    fn a_character_outside_the_bmp_is_a_surrogate_pair() {
        // U+1F600 = D83D DE00
        assert_eq!(
            text_events("\u{1F600}"),
            [
                KeyEvent::Unit {
                    unit: 0xD83D,
                    up: false
                },
                KeyEvent::Unit {
                    unit: 0xD83D,
                    up: true
                },
                KeyEvent::Unit {
                    unit: 0xDE00,
                    up: false
                },
                KeyEvent::Unit {
                    unit: 0xDE00,
                    up: true
                },
            ]
        );
    }
}
