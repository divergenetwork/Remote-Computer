//! Keys and characters as X keysyms, which the portal's
//! `NotifyKeyboardKeysym` takes.
//!
//! The rules:
//!
//! 1. **A key the link parses is its keysym** ([`of`]): the modifiers as
//!    their left-hand keys (`Control_L`, `Shift_L`, `Alt_L`, `Super_L`), the
//!    named keys as X names them.
//! 2. **A character is its keysym** ([`of_char`]): Latin-1 as itself, any
//!    other as `0x01000000` and its code point, as X defines; a new line is
//!    Return and a tab is Tab.
//! 3. **A key with no keysym is none**, and is refused, named.

use enigo::Key;

/// The keysym of `key`, where it has one: rule 1.
pub fn of(key: Key) -> Option<u32> {
    Some(match key {
        Key::Control => 0xffe3,
        Key::Shift => 0xffe1,
        Key::Alt | Key::Option => 0xffe9,
        Key::Meta => 0xffeb,
        Key::Return => 0xff0d,
        Key::Tab => 0xff09,
        Key::Space => 0x20,
        Key::Backspace => 0xff08,
        Key::Delete => 0xffff,
        Key::Escape => 0xff1b,
        Key::LeftArrow => 0xff51,
        Key::UpArrow => 0xff52,
        Key::RightArrow => 0xff53,
        Key::DownArrow => 0xff54,
        Key::Home => 0xff50,
        Key::End => 0xff57,
        Key::PageUp => 0xff55,
        Key::PageDown => 0xff56,
        Key::CapsLock => 0xffe5,
        Key::VolumeUp => 0x1008_ff13,
        Key::VolumeDown => 0x1008_ff11,
        Key::VolumeMute => 0x1008_ff12,
        Key::F1 => 0xffbe,
        Key::F2 => 0xffbf,
        Key::F3 => 0xffc0,
        Key::F4 => 0xffc1,
        Key::F5 => 0xffc2,
        Key::F6 => 0xffc3,
        Key::F7 => 0xffc4,
        Key::F8 => 0xffc5,
        Key::F9 => 0xffc6,
        Key::F10 => 0xffc7,
        Key::F11 => 0xffc8,
        Key::F12 => 0xffc9,
        Key::F13 => 0xffca,
        Key::F14 => 0xffcb,
        Key::F15 => 0xffcc,
        Key::F16 => 0xffcd,
        Key::F17 => 0xffce,
        Key::F18 => 0xffcf,
        Key::F19 => 0xffd0,
        Key::F20 => 0xffd1,
        #[cfg(not(target_os = "macos"))]
        Key::F21 => 0xffd2,
        #[cfg(not(target_os = "macos"))]
        Key::F22 => 0xffd3,
        #[cfg(not(target_os = "macos"))]
        Key::F23 => 0xffd4,
        #[cfg(not(target_os = "macos"))]
        Key::F24 => 0xffd5,
        #[cfg(not(target_os = "macos"))]
        Key::Insert => 0xff63,
        #[cfg(not(target_os = "macos"))]
        Key::PrintScr => 0xff61,
        #[cfg(not(target_os = "macos"))]
        Key::Pause => 0xff13,
        #[cfg(not(target_os = "macos"))]
        Key::Numlock => 0xff7f,
        // On Linux, the parser names a key it has no variant for by its
        // keysym, such as the menu key's.
        #[cfg(all(unix, not(target_os = "macos")))]
        Key::Other(keysym) => keysym,
        #[cfg(windows)]
        Key::Apps => 0xff67,
        Key::Unicode(character) => return of_char(character),
        _ => return None,
    })
}

/// The keysym of `character`: rule 2. None for a control character other
/// than a new line or a tab.
pub fn of_char(character: char) -> Option<u32> {
    let point = u32::from(character);
    Some(match character {
        '\n' | '\r' => 0xff0d,
        '\t' => 0xff09,
        _ if character.is_control() => return None,
        _ if (0x20..=0x7e).contains(&point) || (0xa0..=0xff).contains(&point) => point,
        _ => 0x0100_0000 + point,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::screen::parse;

    /// The keysym of keys pressed together, as the link reads them.
    fn keysyms(keys: &str) -> Vec<u32> {
        let (held, key) = parse(keys).expect("keys");
        held.into_iter().chain([key]).map(|key| of(key).unwrap_or_else(|| panic!("{key:?} has a keysym"))).collect()
    }

    #[test]
    fn keys_are_their_keysyms() {
        assert_eq!(keysyms("Return"), [0xff0d]);
        assert_eq!(keysyms("KP_Enter"), [0xff0d]);
        assert_eq!(keysyms("ctrl+c"), [0xffe3, 0x63]);
        assert_eq!(keysyms("ctrl+shift+T"), [0xffe3, 0xffe1, 0x74]);
        assert_eq!(keysyms("alt+Tab"), [0xffe9, 0xff09]);
        assert_eq!(keysyms("super"), [0xffeb]);
        assert_eq!(keysyms("ISO_Left_Tab"), [0xffe1, 0xff09]);
        assert_eq!(keysyms("Page_Down"), [0xff56]);
        assert_eq!(keysyms("BackSpace"), [0xff08]);
        assert_eq!(keysyms("Escape"), [0xff1b]);
        assert_eq!(keysyms("F1"), [0xffbe]);
        assert_eq!(keysyms("F12"), [0xffc9]);
        assert_eq!(keysyms("ctrl+plus"), [0xffe3, 0x2b]);
        assert_eq!(keysyms("ctrl++"), [0xffe3, 0x2b]);
        assert_eq!(keysyms("ctrl+minus"), [0xffe3, 0x2d]);
        assert_eq!(keysyms("space"), [0x20]);
        #[cfg(not(target_os = "macos"))]
        {
            assert_eq!(keysyms("F24"), [0xffd5]);
            assert_eq!(keysyms("Insert"), [0xff63]);
            assert_eq!(keysyms("Print"), [0xff61]);
        }
        #[cfg(not(target_os = "macos"))]
        assert_eq!(keysyms("Menu"), [0xff67]);
    }

    #[test]
    fn characters_are_their_keysyms() {
        assert_eq!(of_char('a'), Some(0x61));
        assert_eq!(of_char('A'), Some(0x41));
        assert_eq!(of_char('é'), Some(0xe9));
        assert_eq!(of_char('€'), Some(0x0100_20ac));
        assert_eq!(of_char('\n'), Some(0xff0d));
        assert_eq!(of_char('\t'), Some(0xff09));
        assert_eq!(of_char('\u{7}'), None);
    }
}
