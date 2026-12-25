//! Key presses to the bytes a terminal program expects ([exec spec](../../../intent/exec/spec.md) X6).
//! xterm conventions. UI-free: the caller passes the key name, modifiers and typed text.

/// Modifier keys held with a key.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Mods {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    /// ⌘: such keys stay with the app (X6).
    pub cmd: bool,
}

impl Mods {
    /// xterm's modifier parameter: 1 + shift + 2·alt + 4·ctrl.
    fn param(self) -> u8 {
        1 + u8::from(self.shift) + 2 * u8::from(self.alt) + 4 * u8::from(self.ctrl)
    }

    fn any(self) -> bool {
        self.ctrl || self.alt || self.shift
    }
}

/// The bytes for one key press, or `None` when it isn't the terminal's (⌘ keys, bare
/// modifiers). `key` is the key's name (`a`, `enter`, `up`, `f5`); `text` is what it
/// types, if anything; `app_cursor` is the program's application-cursor mode.
pub fn encode(key: &str, text: Option<&str>, mods: Mods, app_cursor: bool) -> Option<Vec<u8>> {
    if mods.cmd {
        return None;
    }
    let esc = |rest: &str| format!("\x1b{rest}").into_bytes();
    // Arrows, Home and End: `CSI 1;m X` with modifiers, `SS3 X` in app-cursor mode.
    let cursor = |c: char| {
        if mods.any() {
            esc(&format!("[1;{}{c}", mods.param()))
        } else if app_cursor {
            esc(&format!("O{c}"))
        } else {
            esc(&format!("[{c}"))
        }
    };
    // `CSI n ~`, or `CSI n;m ~` with modifiers.
    let tilde = |n: u8| {
        if mods.any() {
            esc(&format!("[{n};{}~", mods.param()))
        } else {
            esc(&format!("[{n}~"))
        }
    };
    let with_alt = |bytes: Vec<u8>| {
        if mods.alt {
            let mut out = vec![0x1b];
            out.extend(bytes);
            out
        } else {
            bytes
        }
    };
    let bytes = match key {
        "enter" => with_alt(b"\r".to_vec()),
        "tab" if mods.shift => esc("[Z"),
        "tab" => with_alt(b"\t".to_vec()),
        "backspace" if mods.ctrl => with_alt(vec![0x08]),
        "backspace" => with_alt(vec![0x7f]),
        "escape" => vec![0x1b],
        "up" => cursor('A'),
        "down" => cursor('B'),
        "right" => cursor('C'),
        "left" => cursor('D'),
        "home" => cursor('H'),
        "end" => cursor('F'),
        "insert" => tilde(2),
        "delete" => tilde(3),
        "pageup" => tilde(5),
        "pagedown" => tilde(6),
        "f1" => esc("OP"),
        "f2" => esc("OQ"),
        "f3" => esc("OR"),
        "f4" => esc("OS"),
        "f5" => tilde(15),
        "f6" => tilde(17),
        "f7" => tilde(18),
        "f8" => tilde(19),
        "f9" => tilde(20),
        "f10" => tilde(21),
        "f11" => tilde(23),
        "f12" => tilde(24),
        _ if mods.ctrl => with_alt(vec![ctrl_byte(key)?]),
        _ => {
            let text = text.filter(|t| !t.is_empty())?;
            text.as_bytes().to_vec()
        }
    };
    Some(bytes)
}

/// Ctrl with a letter or symbol: the C0 control code.
fn ctrl_byte(key: &str) -> Option<u8> {
    let mut chars = key.chars();
    let c = chars.next()?;
    if chars.next().is_some() {
        return (key == "space").then_some(0);
    }
    match c.to_ascii_lowercase() {
        c @ 'a'..='z' => Some(c as u8 - b'a' + 1),
        '@' | '2' | ' ' => Some(0),
        '[' | '3' => Some(0x1b),
        '\\' | '4' => Some(0x1c),
        ']' | '5' => Some(0x1d),
        '^' | '6' => Some(0x1e),
        '_' | '-' | '/' | '7' => Some(0x1f),
        '8' | '?' => Some(0x7f),
        _ => None,
    }
}

/// X6: a paste, wrapped when the program turned on bracketed paste. Control bytes that
/// could end the bracket early are dropped from the text.
pub fn paste(text: &str, bracketed: bool) -> Vec<u8> {
    if !bracketed {
        return text.replace("\r\n", "\r").replace('\n', "\r").into_bytes();
    }
    let clean: String = text.chars().filter(|c| *c != '\x1b').collect();
    format!("\x1b[200~{clean}\x1b[201~").into_bytes()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn none() -> Mods {
        Mods::default()
    }

    fn ctrl() -> Mods {
        Mods {
            ctrl: true,
            ..Mods::default()
        }
    }

    #[test]
    fn text_and_named_keys() {
        assert_eq!(encode("a", Some("a"), none(), false), Some(b"a".to_vec()));
        assert_eq!(encode("enter", None, none(), false), Some(b"\r".to_vec()));
        assert_eq!(encode("backspace", None, none(), false), Some(vec![0x7f]));
        assert_eq!(encode("escape", None, none(), false), Some(vec![0x1b]));
        assert_eq!(encode("tab", None, none(), false), Some(b"\t".to_vec()));
        let shift = Mods {
            shift: true,
            ..none()
        };
        assert_eq!(encode("tab", None, shift, false), Some(b"\x1b[Z".to_vec()));
        assert_eq!(
            encode("delete", None, none(), false),
            Some(b"\x1b[3~".to_vec())
        );
        assert_eq!(
            encode("f5", None, none(), false),
            Some(b"\x1b[15~".to_vec())
        );
        assert_eq!(encode("f1", None, none(), false), Some(b"\x1bOP".to_vec()));
    }

    #[test]
    fn arrows_follow_cursor_mode_and_mods() {
        assert_eq!(encode("up", None, none(), false), Some(b"\x1b[A".to_vec()));
        assert_eq!(encode("up", None, none(), true), Some(b"\x1bOA".to_vec()));
        assert_eq!(
            encode("left", None, ctrl(), true),
            Some(b"\x1b[1;5D".to_vec())
        );
    }

    #[test]
    fn ctrl_letters_and_symbols() {
        assert_eq!(encode("c", Some("c"), ctrl(), false), Some(vec![0x03]));
        assert_eq!(encode("d", None, ctrl(), false), Some(vec![0x04]));
        assert_eq!(encode("[", None, ctrl(), false), Some(vec![0x1b]));
        assert_eq!(encode("space", None, ctrl(), false), Some(vec![0]));
        let ctrl_alt = Mods {
            ctrl: true,
            alt: true,
            ..none()
        };
        assert_eq!(encode("b", None, ctrl_alt, false), Some(vec![0x1b, 0x02]));
    }

    #[test]
    fn cmd_and_bare_modifiers_stay_with_the_app() {
        let cmd = Mods {
            cmd: true,
            ..none()
        };
        assert_eq!(encode("v", Some("v"), cmd, false), None);
        assert_eq!(encode("shift", None, none(), false), None);
    }

    #[test]
    fn paste_brackets_and_newlines() {
        assert_eq!(paste("a\nb", false), b"a\rb".to_vec());
        assert_eq!(
            paste("x\x1b[201~y", true),
            b"\x1b[200~x[201~y\x1b[201~".to_vec()
        );
    }
}
