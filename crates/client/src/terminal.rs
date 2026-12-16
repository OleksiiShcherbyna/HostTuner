//! What a key press sends to a terminal.

#[derive(Default, Clone, Copy)]
pub struct Mods {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
}

/// The bytes for a key: `key` is its name (`enter`, `up`, `a`), `typed` the text it produces.
/// `app_cursor` is the mode full-screen programs switch the arrows into.
pub fn key_bytes(key: &str, typed: Option<&str>, mods: Mods, app_cursor: bool) -> Option<Vec<u8>> {
    let arrow = |letter: char| {
        let lead = if app_cursor { "\x1bO" } else { "\x1b[" };
        Some(format!("{lead}{letter}").into_bytes())
    };
    let fixed: Option<&str> = match key {
        "enter" => Some("\r"),
        "backspace" if mods.alt => Some("\x1b\x7f"),
        "backspace" => Some("\x7f"),
        "tab" if mods.shift => Some("\x1b[Z"),
        "tab" => Some("\t"),
        "escape" => Some("\x1b"),
        "delete" => Some("\x1b[3~"),
        "insert" => Some("\x1b[2~"),
        "pageup" => Some("\x1b[5~"),
        "pagedown" => Some("\x1b[6~"),
        "f1" => Some("\x1bOP"),
        "f2" => Some("\x1bOQ"),
        "f3" => Some("\x1bOR"),
        "f4" => Some("\x1bOS"),
        "f5" => Some("\x1b[15~"),
        "f6" => Some("\x1b[17~"),
        "f7" => Some("\x1b[18~"),
        "f8" => Some("\x1b[19~"),
        "f9" => Some("\x1b[20~"),
        "f10" => Some("\x1b[21~"),
        _ => None,
    };
    if let Some(bytes) = fixed {
        return Some(bytes.as_bytes().to_vec());
    }
    match key {
        "up" => return arrow('A'),
        "down" => return arrow('B'),
        "right" => return arrow('C'),
        "left" => return arrow('D'),
        "home" => return arrow('H'),
        "end" => return arrow('F'),
        _ => {}
    }
    if mods.ctrl {
        // Ctrl with a letter is its place in the alphabet, whatever the keyboard layout.
        let c = match key {
            "space" => return Some(vec![0]),
            key if key.len() == 1 => key.as_bytes()[0],
            _ => return None,
        };
        return match c {
            b'a'..=b'z' => Some(vec![c - b'a' + 1]),
            b'[' | b'\\' | b']' => Some(vec![c - b'@']),
            _ => None,
        };
    }
    let text = match typed {
        Some(text) if !text.is_empty() => text,
        _ if key == "space" => " ",
        _ => return None,
    };
    let mut bytes = Vec::new();
    if mods.alt && text.is_ascii() {
        bytes.push(0x1b);
    }
    bytes.extend_from_slice(text.as_bytes());
    Some(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_become_what_a_terminal_sends() {
        let plain = Mods::default();
        let ctrl = Mods {
            ctrl: true,
            ..plain
        };
        assert_eq!(key_bytes("enter", None, plain, false).unwrap(), b"\r");
        assert_eq!(key_bytes("up", None, plain, false).unwrap(), b"\x1b[A");
        assert_eq!(key_bytes("up", None, plain, true).unwrap(), b"\x1bOA");
        assert_eq!(key_bytes("c", Some("c"), ctrl, false).unwrap(), [3]);
        assert_eq!(
            key_bytes("a", Some("ф"), plain, false).unwrap(),
            "ф".as_bytes()
        );
        assert_eq!(key_bytes("shift", None, plain, false), None);
    }
}
