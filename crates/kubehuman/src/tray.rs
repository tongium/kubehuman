//! Menu bar icon (menu-bar spec): switch context, open the window, quit.

/// A click in the menu bar icon's menu, handled on the GPUI foreground.
pub enum Event {
    /// MB3: a context, by full name.
    Pick(String),
    Open,
    Quit,
}

#[cfg(target_os = "macos")]
pub use mac::{install, set_current, sync};

/// MB5: no icon elsewhere.
#[cfg(not(target_os = "macos"))]
pub fn install() -> Option<futures::channel::mpsc::UnboundedReceiver<Event>> {
    None
}

#[cfg(not(target_os = "macos"))]
pub fn sync<'a>(_contexts: impl Iterator<Item = &'a str> + Clone, _current: Option<&str>) {}

#[cfg(not(target_os = "macos"))]
pub fn set_current(_current: &str) {}

#[cfg(target_os = "macos")]
mod mac {
    use std::cell::RefCell;

    use futures::channel::mpsc::{UnboundedReceiver, UnboundedSender, unbounded};
    use objc2::rc::Retained;
    use objc2::runtime::{AnyObject, NSObject};
    use objc2::{MainThreadMarker, MainThreadOnly, define_class, msg_send, sel};
    use objc2_app_kit::{
        NSControlStateValueOn, NSImage, NSMenu, NSMenuItem, NSStatusBar, NSStatusItem,
        NSVariableStatusItemLength,
    };
    use objc2_foundation::NSString;

    use super::Event;

    struct Tray {
        _item: Retained<NSStatusItem>,
        menu: Retained<NSMenu>,
        target: Retained<Target>,
        events: UnboundedSender<Event>,
        /// What the menu shows now (MB4), so it's rebuilt only on a change.
        contexts: Vec<String>,
        current: Option<String>,
    }

    thread_local! {
        static TRAY: RefCell<Option<Tray>> = const { RefCell::new(None) };
    }

    fn send(event: Event) {
        TRAY.with_borrow(|t| {
            if let Some(t) = t {
                let _ = t.events.unbounded_send(event);
            }
        });
    }

    define_class!(
        // SAFETY: NSObject has no subclassing requirements; no Drop impl.
        #[unsafe(super(NSObject))]
        #[thread_kind = MainThreadOnly]
        #[name = "KubeHumanTrayTarget"]
        struct Target;

        impl Target {
            #[unsafe(method(pick:))]
            fn pick(&self, sender: &NSMenuItem) {
                let name = TRAY.with_borrow(|t| {
                    let i = usize::try_from(sender.tag()).ok()?;
                    t.as_ref()?.contexts.get(i).cloned()
                });
                if let Some(name) = name {
                    send(Event::Pick(name));
                }
            }

            #[unsafe(method(open:))]
            fn open(&self, _sender: &AnyObject) {
                send(Event::Open);
            }

            #[unsafe(method(quit:))]
            fn quit(&self, _sender: &AnyObject) {
                send(Event::Quit);
            }
        }
    );

    impl Target {
        fn new(mtm: MainThreadMarker) -> Retained<Self> {
            let this = Self::alloc(mtm).set_ivars(());
            // SAFETY: NSObject's init on a freshly allocated object.
            unsafe { msg_send![super(this), init] }
        }
    }

    /// MB1: adds the icon. Returns the menu's clicks; `None` off the main thread.
    pub fn install() -> Option<UnboundedReceiver<Event>> {
        let mtm = MainThreadMarker::new()?;
        let item = NSStatusBar::systemStatusBar().statusItemWithLength(NSVariableStatusItemLength);
        if let Some(button) = item.button(mtm) {
            let symbol = NSImage::imageWithSystemSymbolName_accessibilityDescription(
                &NSString::from_str("helm"),
                Some(&NSString::from_str("KubeHuman")),
            );
            match symbol {
                Some(image) => {
                    image.setTemplate(true);
                    button.setImage(Some(&image));
                }
                None => button.setTitle(&NSString::from_str("KH")),
            }
            button.setToolTip(Some(&NSString::from_str("KubeHuman")));
        }
        let menu = NSMenu::new(mtm);
        menu.setAutoenablesItems(false);
        item.setMenu(Some(&menu));

        let (events, rx) = unbounded();
        let tray = Tray {
            _item: item,
            menu,
            target: Target::new(mtm),
            events,
            contexts: Vec::new(),
            current: None,
        };
        rebuild(&tray, mtm);
        TRAY.set(Some(tray));
        Some(rx)
    }

    /// MB4: shows these contexts, with ✓ on `current`.
    pub fn sync<'a>(contexts: impl Iterator<Item = &'a str> + Clone, current: Option<&str>) {
        let Some(mtm) = MainThreadMarker::new() else {
            return;
        };
        TRAY.with_borrow_mut(|t| {
            let Some(t) = t else { return };
            if t.current.as_deref() == current
                && contexts.clone().eq(t.contexts.iter().map(String::as_str))
            {
                return;
            }
            t.contexts = contexts.map(str::to_owned).collect();
            t.current = current.map(str::to_owned);
            rebuild(t, mtm);
        });
    }

    /// MB3: moves the ✓ after a pick made with no window open.
    pub fn set_current(current: &str) {
        let Some(mtm) = MainThreadMarker::new() else {
            return;
        };
        TRAY.with_borrow_mut(|t| {
            let Some(t) = t else { return };
            t.current = Some(current.to_owned());
            rebuild(t, mtm);
        });
    }

    /// MB2: the menu's items.
    fn rebuild(t: &Tray, mtm: MainThreadMarker) {
        let menu = &t.menu;
        menu.removeAllItems();
        menu.addItem(&disabled("Contexts", mtm));
        if t.contexts.is_empty() {
            menu.addItem(&disabled("No contexts", mtm));
        }
        for (i, name) in t.contexts.iter().enumerate() {
            let item = action_item(name, sel!(pick:), "", &t.target, mtm);
            item.setTag(i as isize);
            if t.current.as_deref() == Some(name.as_str()) {
                item.setState(NSControlStateValueOn);
            }
            menu.addItem(&item);
        }
        menu.addItem(&NSMenuItem::separatorItem(mtm));
        menu.addItem(&action_item(
            "Open KubeHuman",
            sel!(open:),
            "",
            &t.target,
            mtm,
        ));
        menu.addItem(&action_item(
            "Quit KubeHuman",
            sel!(quit:),
            "q",
            &t.target,
            mtm,
        ));
    }

    fn disabled(title: &str, mtm: MainThreadMarker) -> Retained<NSMenuItem> {
        // SAFETY: no action selector.
        let item = unsafe {
            NSMenuItem::initWithTitle_action_keyEquivalent(
                NSMenuItem::alloc(mtm),
                &NSString::from_str(title),
                None,
                &NSString::from_str(""),
            )
        };
        item.setEnabled(false);
        item
    }

    fn action_item(
        title: &str,
        action: objc2::runtime::Sel,
        key: &str,
        target: &Target,
        mtm: MainThreadMarker,
    ) -> Retained<NSMenuItem> {
        // SAFETY: `action` is a method `Target` defines, taking the sender.
        let item = unsafe {
            NSMenuItem::initWithTitle_action_keyEquivalent(
                NSMenuItem::alloc(mtm),
                &NSString::from_str(title),
                Some(action),
                &NSString::from_str(key),
            )
        };
        // SAFETY: the target is kept alive by `Tray` for as long as the menu exists.
        unsafe { item.setTarget(Some(target)) };
        item
    }
}
