//! The About panel: name and version from Cargo.

use gpui::App;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Shows AppKit's standard About panel.
#[cfg(target_os = "macos")]
pub fn show(_cx: &mut App) {
    use objc2::MainThreadMarker;
    use objc2::runtime::AnyObject;
    use objc2_app_kit::{
        NSAboutPanelOptionApplicationName, NSAboutPanelOptionApplicationVersion,
        NSAboutPanelOptionVersion, NSApplication,
    };
    use objc2_foundation::{NSDictionary, NSString};

    // Menu actions run on the main thread.
    let Some(mtm) = MainThreadMarker::new() else {
        return;
    };
    let name = NSString::from_str("kubehuman");
    let version = NSString::from_str(VERSION);
    let empty = NSString::from_str("");
    // SAFETY: the keys are AppKit constants that are always set.
    let keys = unsafe {
        [
            NSAboutPanelOptionApplicationName,
            NSAboutPanelOptionApplicationVersion,
            NSAboutPanelOptionVersion,
        ]
    };
    let values: [&AnyObject; 3] = [&name, &version, &empty];
    let options = NSDictionary::from_slices(&keys, &values);
    let app = NSApplication::sharedApplication(mtm);
    // SAFETY: every value is an NSString, as AppKit expects for these keys.
    unsafe { app.orderFrontStandardAboutPanelWithOptions(&options) };
    app.activate();
}

/// Elsewhere there's no native panel; the version is logged instead.
#[cfg(not(target_os = "macos"))]
pub fn show(_cx: &mut App) {
    tracing::info!("kubehuman {VERSION}");
}
