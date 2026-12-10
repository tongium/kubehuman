//! Copying secret values (R7, R8).
//!
//! On macOS the value is marked `org.nspasteboard.ConcealedType`, so clipboard
//! managers can skip it, and auto-clear only clears if nothing else was copied since.

use gpui::{App, ClipboardItem};
use zeroize::Zeroizing;

/// A token for the copy we just made, used by auto-clear.
#[derive(Clone, Copy, Debug)]
pub struct CopyToken(#[allow(dead_code)] isize);

#[cfg(target_os = "macos")]
pub fn copy_secret(text: Zeroizing<String>, _cx: &mut App) -> CopyToken {
    use objc2_app_kit::{NSPasteboard, NSPasteboardTypeString};
    use objc2_foundation::{NSData, NSString};

    let pb = NSPasteboard::generalPasteboard();
    pb.clearContents();
    let s = NSString::from_str(&text);
    // SAFETY: NSPasteboardTypeString is an AppKit constant that's always set.
    let string_type = unsafe { NSPasteboardTypeString };
    pb.setString_forType(&s, string_type);
    let concealed = NSString::from_str("org.nspasteboard.ConcealedType");
    pb.setData_forType(Some(&NSData::new()), &concealed);
    CopyToken(pb.changeCount())
}

#[cfg(target_os = "macos")]
pub fn clear_if_unchanged(token: CopyToken, _cx: &mut App) {
    let pb = objc2_app_kit::NSPasteboard::generalPasteboard();
    if pb.changeCount() == token.0 {
        pb.clearContents();
    }
}

#[cfg(not(target_os = "macos"))]
pub fn copy_secret(text: Zeroizing<String>, cx: &mut App) -> CopyToken {
    cx.write_to_clipboard(ClipboardItem::new_string(text.to_string()));
    CopyToken(0)
}

#[cfg(not(target_os = "macos"))]
pub fn clear_if_unchanged(_token: CopyToken, cx: &mut App) {
    cx.write_to_clipboard(ClipboardItem::new_string(String::new()));
}

/// Plain text that isn't secret (names, ConfigMap values).
pub fn copy_plain(text: String, cx: &mut App) {
    cx.write_to_clipboard(ClipboardItem::new_string(text));
}
