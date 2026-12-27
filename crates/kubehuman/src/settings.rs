//! The only file kubehuman writes. It never holds values.

use std::collections::BTreeMap;
use std::path::PathBuf;

use kh_core::NamespaceScope;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// R13: namespace filter per context.
    pub scopes: BTreeMap<String, NamespaceScope>,
    /// Spec: optional clipboard auto-clear after 30s. Off by default.
    pub clear_clipboard: bool,
    /// R15: auto-refresh interval in seconds; 0 is off (the default).
    pub refresh_secs: u64,
    /// LU4: live updates are on unless turned off here.
    pub live_off: bool,
    /// Column widths in points, set by dragging their edges.
    pub columns: Columns,
    /// Spec UI: closing the window leaves the app in the Dock instead of quitting.
    pub keep_running: bool,
    /// Browse B5a: custom resource types pinned to the sidebar, per context.
    pub pinned_types: BTreeMap<String, Vec<kh_core::browse::ResType>>,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Columns {
    pub sidebar: f32,
    pub list: f32,
    pub results: f32,
    /// Logs L8: the line inspector's height.
    pub log_inspector: f32,
    /// The Sessions panel's width (spec Design → UI).
    pub sessions: f32,
}

impl Default for Columns {
    fn default() -> Self {
        Self {
            sidebar: 200.,
            list: 330.,
            results: 520.,
            log_inspector: 220.,
            sessions: 240.,
        }
    }
}

/// A draggable pane edge: column widths, and the log inspector's height.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Column {
    Sidebar,
    List,
    Results,
    LogInspector,
    /// The Sessions panel, on the right.
    Sessions,
}

impl Column {
    /// The inspector's edge is on top, so it moves up and down and grows upward.
    pub fn vertical(self) -> bool {
        self == Column::LogInspector
    }

    /// The edge is on the pane's left or top, so moving it left or up makes it bigger.
    pub fn grows_back(self) -> bool {
        matches!(self, Column::LogInspector | Column::Sessions)
    }
}

impl Columns {
    pub fn get(&self, c: Column) -> f32 {
        match c {
            Column::Sidebar => self.sidebar,
            Column::List => self.list,
            Column::Results => self.results,
            Column::LogInspector => self.log_inspector,
            Column::Sessions => self.sessions,
        }
    }

    /// Sets a width, clamped so no pane collapses.
    pub fn set(&mut self, c: Column, w: f32) {
        let (min, max) = match c {
            Column::Sidebar => (160., 320.),
            Column::List => (240., 720.),
            Column::Results => (320., 960.),
            Column::LogInspector => (100., 640.),
            Column::Sessions => (180., 480.),
        };
        let w = w.clamp(min, max).round();
        match c {
            Column::Sidebar => self.sidebar = w,
            Column::List => self.list = w,
            Column::Results => self.results = w,
            Column::LogInspector => self.log_inspector = w,
            Column::Sessions => self.sessions = w,
        }
    }
}

/// R15: the auto-refresh choices.
pub const REFRESH_CHOICES: &[(u64, &str)] = &[
    (0, "Off"),
    (15, "15s"),
    (30, "30s"),
    (60, "1m"),
    (300, "5m"),
];

pub fn refresh_label(secs: u64) -> &'static str {
    REFRESH_CHOICES
        .iter()
        .find(|(s, _)| *s == secs)
        .map(|(_, l)| *l)
        .unwrap_or("Off")
}

/// `KH_CONFIG_DIR` overrides the location (used for isolated dev runs).
fn path() -> Option<PathBuf> {
    if let Some(dir) = std::env::var_os("KH_CONFIG_DIR") {
        return Some(PathBuf::from(dir).join("settings.json"));
    }
    dirs::config_dir().map(|d| d.join("kubehuman").join("settings.json"))
}

impl Settings {
    pub fn load() -> Self {
        path()
            .and_then(|p| std::fs::read(p).ok())
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default()
    }

    /// Spec Settings → Reset settings: back to defaults by deleting the file.
    pub fn delete() {
        let Some(p) = path() else { return };
        if let Err(e) = std::fs::remove_file(&p)
            && e.kind() != std::io::ErrorKind::NotFound
        {
            tracing::warn!("could not delete settings: {e}");
        }
    }

    pub fn save(&self) {
        let Some(p) = path() else { return };
        let write = || -> std::io::Result<()> {
            if let Some(dir) = p.parent() {
                std::fs::create_dir_all(dir)?;
            }
            let tmp = p.with_extension("json.tmp");
            std::fs::write(&tmp, serde_json::to_vec_pretty(self)?)?;
            std::fs::rename(tmp, &p)
        };
        if let Err(e) = write() {
            tracing::warn!("could not save settings: {e}");
        }
    }
}
