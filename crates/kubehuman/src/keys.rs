//! Keyboard and menus (keyboard spec K1–K5): one table feeds the key bindings,
//! the menu bar and the Keyboard Shortcuts sheet.

use gpui::{Action, App, KeyBinding, Menu, MenuItem, SystemMenuType, actions};

use crate::app::{
    About, CopySelection, Dismiss, GoBack, GoForward, OpenContextPicker, OpenNamespacePicker,
    OpenSettings, Page, Quit, Refresh, ShowSearch,
};
use crate::ui::Icon;

actions!(
    kubehuman,
    [
        GoNodes,
        GoTopPods,
        GoDeployments,
        GoStatefulSets,
        GoCronJobs,
        GoJobs,
        GoConfigMaps,
        GoSecrets,
        GoServices,
        GoVolumes,
        GoHelm,
        GoBuiltIn,
        GoCustomResources,
        ShowShortcuts,
        ShowClusterInfo,
        FocusNext,
        FocusPrev,
        NavUp,
        NavDown,
        NavLeft,
        NavRight,
        NavEnter
    ]
);

/// The sidebar section labelled "Others" (browse B1).
pub const OTHERS: u8 = 5;

/// A sidebar page, in sidebar order. `section` starts a new ruled group when it changes;
/// section [`OTHERS`] is labelled.
pub struct PageEntry {
    pub page: Page,
    pub id: &'static str,
    pub icon: Icon,
    pub label: &'static str,
    pub section: u8,
    pub keys: &'static str,
    action: fn() -> Box<dyn Action>,
}

pub const PAGES: [PageEntry; 13] = [
    page(
        Page::Nodes,
        "nav-nodes",
        Icon::Server,
        "Nodes",
        0,
        "cmd-1",
        || Box::new(GoNodes),
    ),
    page(
        Page::TopPods,
        "nav-top-pods",
        Icon::Gauge,
        "Top pods",
        0,
        "cmd-2",
        || Box::new(GoTopPods),
    ),
    page(
        Page::Deployments,
        "nav-deploy",
        Icon::Layers,
        "Deployments",
        1,
        "cmd-3",
        || Box::new(GoDeployments),
    ),
    page(
        Page::StatefulSets,
        "nav-sts",
        Icon::Database,
        "StatefulSets",
        1,
        "cmd-4",
        || Box::new(GoStatefulSets),
    ),
    page(
        Page::CronJobs,
        "nav-cron",
        Icon::Clock,
        "CronJobs",
        1,
        "cmd-5",
        || Box::new(GoCronJobs),
    ),
    page(
        Page::Jobs,
        "nav-jobs",
        Icon::Job,
        "Jobs",
        1,
        "cmd-shift-j",
        || Box::new(GoJobs),
    ),
    page(
        Page::ConfigMaps,
        "nav-cm",
        Icon::File,
        "ConfigMaps",
        2,
        "cmd-6",
        || Box::new(GoConfigMaps),
    ),
    page(
        Page::Secrets,
        "nav-secrets",
        Icon::Key,
        "Secrets",
        2,
        "cmd-7",
        || Box::new(GoSecrets),
    ),
    page(
        Page::Services,
        "nav-svc",
        Icon::Network,
        "Services",
        3,
        "cmd-8",
        || Box::new(GoServices),
    ),
    page(
        Page::Volumes,
        "nav-volumes",
        Icon::HardDrive,
        "Volumes",
        4,
        "cmd-9",
        || Box::new(GoVolumes),
    ),
    page(
        Page::BuiltIn,
        "nav-builtin",
        Icon::Box,
        "Built-in",
        OTHERS,
        "cmd-shift-b",
        || Box::new(GoBuiltIn),
    ),
    page(
        Page::CustomResources,
        "nav-crd",
        Icon::Puzzle,
        "Custom resources",
        OTHERS,
        "cmd-0",
        || Box::new(GoCustomResources),
    ),
    page(
        Page::Helm,
        "nav-helm",
        Icon::Helm,
        "Helm",
        OTHERS,
        "cmd-shift-h",
        || Box::new(GoHelm),
    ),
];

#[allow(clippy::too_many_arguments)]
const fn page(
    page: Page,
    id: &'static str,
    icon: Icon,
    label: &'static str,
    section: u8,
    keys: &'static str,
    action: fn() -> Box<dyn Action>,
) -> PageEntry {
    PageEntry {
        page,
        id,
        icon,
        label,
        section,
        keys,
        action,
    }
}

/// Go menu commands after the pages (K4).
struct Command {
    label: &'static str,
    keys: &'static str,
    action: fn() -> Box<dyn Action>,
}

const GO: [Command; 7] = [
    Command {
        label: "Search",
        keys: "cmd-f",
        action: || Box::new(ShowSearch),
    },
    Command {
        label: "Switch Context…",
        keys: "cmd-k",
        action: || Box::new(OpenContextPicker),
    },
    Command {
        label: "Choose Namespaces…",
        keys: "cmd-shift-n",
        action: || Box::new(OpenNamespacePicker),
    },
    Command {
        label: "Refresh",
        keys: "cmd-r",
        action: || Box::new(Refresh),
    },
    Command {
        label: "Cluster Info",
        keys: "cmd-i",
        action: || Box::new(ShowClusterInfo),
    },
    Command {
        label: "Back",
        keys: "cmd-[",
        action: || Box::new(GoBack),
    },
    Command {
        label: "Forward",
        keys: "cmd-]",
        action: || Box::new(GoForward),
    },
];

const APP: [Command; 3] = [
    Command {
        label: "Settings",
        keys: "cmd-,",
        action: || Box::new(OpenSettings),
    },
    Command {
        label: "Keyboard Shortcuts",
        keys: "cmd-/",
        action: || Box::new(ShowShortcuts),
    },
    Command {
        label: "Quit",
        keys: "cmd-q",
        action: || Box::new(Quit),
    },
];

/// Keys that work inside the panes (K2 and the K1 table), for the sheet only.
pub const PANE_KEYS: [(&str, &str); 6] = [
    ("⇥ / ⇧⇥", "Next / previous pane"),
    ("↑ ↓", "Previous / next row, page or result"),
    ("← →", "Previous / next detail tab"),
    ("↩", "Expand a row, or focus the next pane"),
    ("Esc", "Clear the filter, close, or go back"),
    ("⌘C", "Copy the selection"),
];

pub fn bind_keys(cx: &mut App) {
    let mut bindings = Vec::new();
    let global = PAGES
        .iter()
        .map(|p| (p.keys, p.action))
        .chain(GO.iter().map(|c| (c.keys, c.action)))
        .chain(APP.iter().map(|c| (c.keys, c.action)));
    for (keys, action) in global {
        bindings.push(KeyBinding::load(keys, action(), None, false, None, cx).expect("valid keys"));
    }
    cx.bind_keys(bindings);
    let ctx = Some("KubeHuman");
    cx.bind_keys([
        KeyBinding::new("escape", Dismiss, ctx),
        KeyBinding::new("cmd-c", CopySelection, ctx),
        KeyBinding::new("tab", FocusNext, ctx),
        KeyBinding::new("shift-tab", FocusPrev, ctx),
        KeyBinding::new("up", NavUp, ctx),
        KeyBinding::new("down", NavDown, ctx),
        KeyBinding::new("left", NavLeft, ctx),
        KeyBinding::new("right", NavRight, ctx),
        KeyBinding::new("enter", NavEnter, ctx),
    ]);
    cx.on_action(|_: &Quit, cx| cx.quit());
    cx.on_action(|_: &About, cx| crate::about::show(cx));

    let item = |label: &'static str, action: fn() -> Box<dyn Action>| MenuItem::Action {
        name: label.into(),
        action: action(),
        os_action: None,
        checked: false,
        disabled: false,
    };
    let mut go: Vec<MenuItem> = Vec::new();
    let mut section = 0;
    for p in &PAGES {
        if p.section != section {
            go.push(MenuItem::separator());
            section = p.section;
        }
        go.push(item(p.label, p.action));
    }
    go.push(MenuItem::separator());
    for c in &GO {
        go.push(item(c.label, c.action));
    }
    cx.set_menus([
        Menu {
            name: "KubeHuman".into(),
            items: vec![
                MenuItem::action("About KubeHuman", About),
                MenuItem::separator(),
                MenuItem::action("Settings…", OpenSettings),
                MenuItem::separator(),
                MenuItem::os_submenu("Services", SystemMenuType::Services),
                MenuItem::separator(),
                MenuItem::action("Quit KubeHuman", Quit),
            ],
            disabled: false,
        },
        Menu {
            name: "Go".into(),
            items: go,
            disabled: false,
        },
        // macOS adds its menu search to the menu titled "Help" (K4).
        Menu {
            name: "Help".into(),
            items: vec![MenuItem::action("Keyboard Shortcuts", ShowShortcuts)],
            disabled: false,
        },
    ]);
}

/// A gpui keystroke string as macOS writes it: `cmd-shift-n` → `⇧⌘N`.
pub fn pretty(keys: &str) -> String {
    let mut mods = String::new();
    let mut key = String::new();
    for part in keys.split('-') {
        match part {
            "cmd" => mods.push('⌘'),
            "shift" => mods.insert(0, '⇧'),
            "alt" => mods.insert(0, '⌥'),
            "ctrl" => mods.insert(0, '⌃'),
            k => key = k.to_uppercase(),
        }
    }
    // macOS order: ⌃⌥⇧⌘.
    let order = |c: char| "⌃⌥⇧⌘".find(c).unwrap_or(9);
    let mut m: Vec<char> = mods.chars().collect();
    m.sort_by_key(|c| order(*c));
    m.into_iter().collect::<String>() + &key
}

/// Groups for the Keyboard Shortcuts sheet (K5): title, then (keys, what).
pub fn sheet() -> Vec<(&'static str, Vec<(String, &'static str)>)> {
    vec![
        (
            "Pages",
            PAGES.iter().map(|p| (pretty(p.keys), p.label)).collect(),
        ),
        ("Go", GO.iter().map(|c| (pretty(c.keys), c.label)).collect()),
        (
            "In a pane",
            PANE_KEYS.iter().map(|(k, w)| (k.to_string(), *w)).collect(),
        ),
        (
            "App",
            APP.iter().map(|c| (pretty(c.keys), c.label)).collect(),
        ),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_read_like_macos() {
        assert_eq!(pretty("cmd-shift-n"), "⇧⌘N");
        assert_eq!(pretty("cmd-1"), "⌘1");
        assert_eq!(pretty("cmd-,"), "⌘,");
        assert_eq!(pretty("cmd-/"), "⌘/");
    }

    #[test]
    fn every_page_has_its_own_key() {
        let mut keys: Vec<_> = PAGES.iter().map(|p| p.keys).collect();
        keys.extend(GO.iter().map(|c| c.keys));
        keys.extend(APP.iter().map(|c| c.keys));
        let n = keys.len();
        keys.sort();
        keys.dedup();
        assert_eq!(keys.len(), n);
    }
}
