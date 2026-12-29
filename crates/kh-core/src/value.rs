//! Secret values held in memory (R6–R8, R10).

use std::fmt;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use secrecy::{ExposeSecret, SecretSlice};
use zeroize::Zeroizing;

use crate::text::find_ci;

/// A decoded secret value. Wrapped in `secrecy` as soon as it arrives.
///
/// There's no `Display`, and `Debug` prints only the length.
pub struct SecretValue {
    bytes: SecretSlice<u8>,
    binary: bool,
    len: usize,
}

impl SecretValue {
    /// Takes ownership of decoded bytes. The vector's buffer moves into the
    /// secret box, so the plain copy doesn't outlive this call.
    pub fn new(bytes: Vec<u8>) -> Self {
        let binary = std::str::from_utf8(&bytes).is_err();
        let len = bytes.len();
        Self {
            bytes: SecretSlice::from(bytes),
            binary,
            len,
        }
    }

    /// R8: values that aren't valid UTF-8 are shown as binary.
    pub fn is_binary(&self) -> bool {
        self.binary
    }

    pub fn len(&self) -> usize {
        self.len
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// The text to show once the user has revealed it.
    /// Binary values are never shown as text (R8).
    pub fn revealed_text(&self) -> Zeroizing<String> {
        if self.binary {
            Zeroizing::new(binary_label(self.len))
        } else {
            self.as_text()
        }
    }

    /// The text to put on the clipboard (R7). Binary values are copied as base64 (R8).
    pub fn clipboard_text(&self) -> Zeroizing<String> {
        if self.binary {
            Zeroizing::new(STANDARD.encode(self.bytes.expose_secret()))
        } else {
            self.as_text()
        }
    }

    /// Case-insensitive substring match, for the secret-value search toggle (R10).
    /// Binary values never match.
    pub fn contains_ci(&self, needle: &str) -> bool {
        if self.binary {
            return false;
        }
        std::str::from_utf8(self.bytes.expose_secret())
            .map(|s| find_ci(s, needle).is_some())
            .unwrap_or(false)
    }

    /// For decoding inside this crate (helm). Never log or print it.
    pub(crate) fn expose(&self) -> &[u8] {
        self.bytes.expose_secret()
    }

    fn as_text(&self) -> Zeroizing<String> {
        Zeroizing::new(String::from_utf8_lossy(self.bytes.expose_secret()).into_owned())
    }
}

impl fmt::Debug for SecretValue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "SecretValue([REDACTED], {} bytes)", self.len)
    }
}

pub fn binary_label(len: usize) -> String {
    format!("binary, {len} bytes")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_value() {
        let v = SecretValue::new(b"hunter2".to_vec());
        assert!(!v.is_binary());
        assert_eq!(v.len(), 7);
        assert_eq!(v.revealed_text().as_str(), "hunter2");
        assert_eq!(v.clipboard_text().as_str(), "hunter2");
        assert!(v.contains_ci("NTER"));
        assert!(!v.contains_ci("nope"));
    }

    #[test]
    fn binary_value_is_labelled_and_copied_as_base64() {
        let v = SecretValue::new(vec![0xff, 0xfe, 0x00]);
        assert!(v.is_binary());
        assert_eq!(v.revealed_text().as_str(), "binary, 3 bytes");
        assert_eq!(v.clipboard_text().as_str(), "//4A");
        assert!(!v.contains_ci("b"));
    }

    #[test]
    fn debug_never_shows_value() {
        let v = SecretValue::new(b"topsecret".to_vec());
        let dbg = format!("{v:?}");
        assert!(!dbg.contains("topsecret"));
        assert!(dbg.contains("REDACTED"));
    }
}
