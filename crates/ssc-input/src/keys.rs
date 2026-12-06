//! DOM `KeyboardEvent.keyCode` → platform key mapping (M4-T4).
//!
//! The viewer sends the browser `keyCode` as `Key{ code }`. On Windows those
//! values are exactly the virtual-key codes enigo expects, so the mapping is a
//! whitelist check plus a raw passthrough. On macOS/Linux the named keys map to
//! enigo variants and printable keys fall back to Unicode input; unmapped keys
//! are rejected (better a dropped key than a stuck one).

use enigo::Key;

/// Key codes accepted from viewers (DOM `keyCode` values, Windows VK names).
pub fn is_supported_code(code: u16) -> bool {
    matches!(
        code,
        // Backspace, Tab, Enter, Shift, Ctrl, Alt, Pause, CapsLock, Esc, Space
        8 | 9 | 13 | 16 | 17 | 18 | 19 | 20 | 27 | 32
            // PageUp, PageDown, End, Home, arrows, Insert, Delete
            | 33..=46
            // digits
            | 48..=57
            // letters
            | 65..=90
            // left/right Windows keys
            | 91 | 92
            // F1–F12
            | 112..=123
            // punctuation: ; = , - . / ` [ \ ] '
            | 186..=192 | 219..=222
    )
}

/// Translates a DOM key code into an enigo key, or `None` when unsupported.
#[must_use]
pub fn key_from_code(code: u16) -> Option<Key> {
    if !is_supported_code(code) {
        return None;
    }
    #[cfg(target_os = "windows")]
    {
        // enigo's Windows backend treats `Other` as a raw virtual-key code.
        Some(Key::Other(u32::from(code)))
    }
    #[cfg(not(target_os = "windows"))]
    {
        Some(match code {
            8 => Key::Backspace,
            9 => Key::Tab,
            13 => Key::Return,
            16 => Key::Shift,
            17 => Key::Control,
            18 => Key::Alt,
            20 => Key::CapsLock,
            27 => Key::Escape,
            32 => Key::Space,
            33 => Key::PageUp,
            34 => Key::PageDown,
            35 => Key::End,
            36 => Key::Home,
            37 => Key::LeftArrow,
            38 => Key::UpArrow,
            39 => Key::RightArrow,
            40 => Key::DownArrow,
            45 => Key::Insert,
            46 => Key::Delete,
            // 48–57 digits, 65–90 letters, punctuation: type the character.
            _ => Key::Unicode(char::from(u8::try_from(code).ok()?).to_ascii_lowercase()),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn supports_letters_digits_and_navigation() {
        for code in [65, 90, 48, 57, 37, 38, 39, 40, 13, 9, 27, 8, 46, 112, 123] {
            assert!(is_supported_code(code), "code {code} should be supported");
            assert!(key_from_code(code).is_some(), "code {code} should map");
        }
    }

    #[test]
    fn supports_modifiers() {
        for code in [16, 17, 18, 91, 92] {
            assert!(key_from_code(code).is_some(), "modifier {code} should map");
        }
    }

    #[test]
    fn supports_f_keys_only_in_range() {
        assert!(key_from_code(112).is_some());
        assert!(key_from_code(123).is_some());
        assert!(key_from_code(124).is_none());
    }

    #[test]
    fn rejects_unknown_codes() {
        for code in [0, 1, 2, 3, 100, 200, 255] {
            assert!(!is_supported_code(code), "code {code} should be rejected");
            assert!(key_from_code(code).is_none());
        }
    }
}
