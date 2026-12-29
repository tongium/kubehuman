//! Keyboard navigation (keyboard spec K1–K3): panes, Tab, arrows, Enter and Esc.

use std::sync::Arc;

use gpui::{App, Context, Focusable, ScrollStrategy, Window, point, px};
use kh_core::browse::ResType;
use kh_core::{IpEntry, Kind, ResourceRef};

use crate::app::{KubeHuman, Page};
use crate::browse::{CustomTypes, DetailTab, Row};
use crate::keys::PAGES;

/// The pane with keyboard focus (K1).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Pane {
    Sidebar,
    List,
    Detail,
}

const ORDER: [Pane; 3] = [Pane::Sidebar, Pane::List, Pane::Detail];
/// How far ↑ ↓ scroll the detail pane.
const SCROLL_STEP: f32 = 80.;

/// One row the arrows step through, in the order shown (K3).
enum Item {
    Row(Row),
    Store(ResourceRef),
    Type,
    Pod(String),
    Ip(Arc<IpEntry>),
    Group(ResourceRef),
    Release(kh_core::helm::ReleaseRef),
}

impl KubeHuman {
    /// The pane holding focus: the list's field means the list, the log filter is in the detail.
    pub(crate) fn pane(&self, window: &Window, cx: &App) -> Pane {
        if self.list_filter.focus_handle(cx).is_focused(window)
            || self.search_input.focus_handle(cx).is_focused(window)
        {
            Pane::List
        } else if self.log_filter.focus_handle(cx).is_focused(window) {
            Pane::Detail
        } else {
            self.pane
        }
    }

    pub(crate) fn focus_pane(&mut self, pane: Pane, window: &mut Window, cx: &mut Context<Self>) {
        match pane {
            Pane::List => {
                let field = if self.page == Page::Search {
                    &self.search_input
                } else {
                    &self.list_filter
                };
                window.focus(&field.focus_handle(cx), cx);
            }
            p => {
                self.pane = p;
                window.focus(&self.focus, cx);
            }
        }
        cx.notify();
    }

    /// K2: Tab and Shift-Tab.
    pub(crate) fn cycle_pane(&mut self, step: isize, window: &mut Window, cx: &mut Context<Self>) {
        if self.popover.is_some() || self.modal_open() {
            return;
        }
        let i = ORDER
            .iter()
            .position(|p| *p == self.pane(window, cx))
            .unwrap_or(1) as isize;
        let next = ORDER[(i + step).rem_euclid(ORDER.len() as isize) as usize];
        self.focus_pane(next, window, cx);
    }

    /// ↑ ↓ ← → ↩ while the sidebar or the detail has focus.
    pub(crate) fn nav_key(&mut self, key: NavKey, window: &mut Window, cx: &mut Context<Self>) {
        if self.popover.is_some() || self.modal_open() {
            return;
        }
        match (self.pane(window, cx), key) {
            (Pane::Sidebar, NavKey::Up | NavKey::Down) => {
                // The sidebar's order: each page, then (under a picker page) its pins (B5a).
                let mut items: Vec<(Page, Option<ResType>)> = Vec::new();
                for p in &PAGES {
                    items.push((p.page, None));
                    if p.page.is_picker() {
                        items.extend(self.pins_for(p.page).into_iter().map(|r| (p.page, Some(r))));
                    }
                }
                let here = self
                    .page
                    .is_picker()
                    .then(|| self.custom_type.clone())
                    .flatten()
                    .filter(|c| self.pinned_types().contains(c));
                let at = items
                    .iter()
                    .position(|(p, r)| *p == self.page && *r == here);
                let next = match (at, key) {
                    (None, _) => 0,
                    (Some(i), NavKey::Up) => i.saturating_sub(1),
                    (Some(i), _) => (i + 1).min(items.len() - 1),
                };
                match items[next].clone() {
                    (_, Some(r)) => self.open_pinned(r, window, cx),
                    (page, None) if page.is_picker() && self.page == page => {
                        if self.custom_type.is_some() {
                            self.set_custom_type(None, cx);
                        }
                    }
                    (page, None) => self.show_page(page, window, cx),
                }
                self.focus_pane(Pane::Sidebar, window, cx);
            }
            (Pane::Sidebar, NavKey::Enter | NavKey::Right) => {
                self.focus_pane(Pane::List, window, cx)
            }
            (Pane::Detail, NavKey::Up | NavKey::Down) => {
                let h = &self.detail_scroll;
                let max = h.max_offset().y;
                let step = if key == NavKey::Up {
                    SCROLL_STEP
                } else {
                    -SCROLL_STEP
                };
                let y = (h.offset().y + px(step)).clamp(-max, px(0.));
                h.set_offset(point(h.offset().x, y));
                cx.notify();
            }
            // The root has focus but the list is the pane: give the field focus back.
            (Pane::List, _) => {
                self.focus_pane(Pane::List, window, cx);
                match key {
                    NavKey::Up => self.move_selection(-1, cx),
                    NavKey::Down => self.move_selection(1, cx),
                    NavKey::Enter => self.list_enter(window, cx),
                    _ => {}
                }
            }
            (Pane::Detail, NavKey::Left | NavKey::Right) => {
                self.step_tab(if key == NavKey::Left { -1 } else { 1 }, cx)
            }
            _ => {}
        }
    }

    /// ← → in the detail: the open object's tabs, in order.
    fn step_tab(&mut self, step: isize, cx: &mut Context<Self>) {
        if self.page == Page::Helm {
            self.step_helm_tab(step, cx);
            return;
        }
        let Some((_, obj)) = self.opened() else {
            return;
        };
        let mut tabs = vec![DetailTab::Summary, DetailTab::Yaml];
        if obj.kind == "Pod" {
            tabs.push(DetailTab::Logs);
        }
        if matches!(obj.kind.as_str(), "Node" | "Pod") {
            tabs.push(DetailTab::Usage);
        }
        if crate::browse::has_commands_tab(&obj.kind) {
            tabs.push(DetailTab::Commands);
        }
        let i = tabs.iter().position(|t| *t == self.detail_tab).unwrap_or(0) as isize;
        let next = (i + step).clamp(0, tabs.len() as isize - 1) as usize;
        if tabs[next] != self.detail_tab {
            self.set_detail_tab(tabs[next], cx);
        }
    }

    /// Esc with nothing to dismiss: the detail goes back to the list.
    pub(crate) fn escape_pane(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.pane(window, cx) == Pane::Detail {
            self.focus_pane(Pane::List, window, cx);
        }
    }

    // ---------- the list (K2 table, K3) ----------

    fn custom_picking(&self) -> bool {
        self.page.is_picker() && self.custom_type.is_none()
    }

    /// The picker page's types matching the filter, in the order the type list shows them:
    /// built-in kinds (B14) or installed custom types (B5).
    pub(crate) fn custom_type_rows(&self, cx: &App) -> Vec<ResType> {
        let q = self.list_filter.read(cx).text().trim().to_string();
        let all = match self.page {
            Page::BuiltIn => ResType::builtin_catalog(),
            _ => match self.state().map(|s| &s.custom_types) {
                Some(CustomTypes::Loaded(v, _)) => v.clone(),
                _ => Vec::new(),
            },
        };
        all.into_iter()
            .filter(|r| {
                q.is_empty()
                    || kh_core::text::find_ci(&r.kind, &q).is_some()
                    || kh_core::text::find_ci(&r.group, &q).is_some()
            })
            .collect()
    }

    fn items(&self, cx: &App) -> Vec<Item> {
        match self.page {
            Page::Secrets | Page::ConfigMaps => {
                let kind = if self.page == Page::Secrets {
                    Kind::Secret
                } else {
                    Kind::ConfigMap
                };
                self.store_items(kind, cx)
                    .into_iter()
                    .map(|s| Item::Store(s.r))
                    .collect()
            }
            Page::Helm => self.helm_rows(cx).into_iter().map(Item::Release).collect(),
            Page::TopPods => self
                .top_pods(cx)
                .into_iter()
                .map(|p| Item::Pod(p.key()))
                .collect(),
            Page::Search => crate::pages::object_rows(&self.results)
                .into_iter()
                .map(|row| Item::Ip(row.entry))
                .chain(
                    self.results
                        .groups
                        .iter()
                        .map(|g| Item::Group(g.resource.clone())),
                )
                .collect(),
            _ if self.custom_picking() => self
                .custom_type_rows(cx)
                .into_iter()
                .map(|_| Item::Type)
                .collect(),
            _ => self.browse_rows(cx).into_iter().map(Item::Row).collect(),
        }
    }

    fn is_current(&self, item: &Item) -> bool {
        let browse = |res: &ResType, key: &str| {
            self.browse_open
                .as_ref()
                .is_some_and(|o| &o.res == res && o.key == key)
        };
        match item {
            Item::Row(r) => browse(&r.res, &r.obj.key()),
            Item::Store(r) => self.store_open.as_ref().is_some_and(|o| &o.resource == r),
            Item::Type => false,
            Item::Release(r) => self.helm_is_open(r),
            Item::Pod(k) => browse(&ResType::pods(), k),
            Item::Ip(e) => self
                .browse_open
                .as_ref()
                .is_some_and(|o| o.key == e.key() && o.res.kind == e.kind.label()),
            Item::Group(r) => self.search_open.as_ref().is_some_and(|o| &o.resource == r),
        }
    }

    /// ↑ ↓ in the list or search field: open the previous or next row.
    pub(crate) fn move_selection(&mut self, step: isize, cx: &mut Context<Self>) {
        let items = self.items(cx);
        if items.is_empty() {
            return;
        }
        let picking = self.custom_picking();
        let current = if picking {
            self.type_cursor.filter(|i| *i < items.len())
        } else {
            items.iter().position(|i| self.is_current(i))
        };
        let last = items.len() as isize - 1;
        let next = match current {
            None if step > 0 => 0,
            None => last as usize,
            Some(i) => (i as isize + step).clamp(0, last) as usize,
        };
        if current == Some(next) {
            return;
        }
        self.selection = None;
        match &items[next] {
            Item::Row(r) => self.open_object(r.res.clone(), r.obj.key(), cx),
            Item::Store(r) | Item::Group(r) => self.open_resource(r.clone(), None, cx),
            Item::Type => self.type_cursor = Some(next),
            Item::Release(r) => self.open_release(r, cx),
            Item::Pod(k) => {
                self.open_object(ResType::pods(), k.clone(), cx);
                self.ensure_visible(cx);
            }
            Item::Ip(e) => {
                let e = e.clone();
                self.open_ip_entry(&e, cx);
            }
        }
        match self.page {
            Page::Search => self.results_scroll.scroll_to_item(next),
            _ if picking => {
                // Group headers sit between types in the list.
                let types = self.custom_type_rows(cx);
                let mut child = 0;
                let mut group: Option<&str> = None;
                for (i, r) in types.iter().enumerate() {
                    if group != Some(r.group.as_str()) {
                        group = Some(r.group.as_str());
                        child += 1;
                    }
                    if i == next {
                        break;
                    }
                    child += 1;
                }
                self.types_scroll.scroll_to_item(child);
            }
            _ => self
                .list_scroll
                .scroll_to_item(next, ScrollStrategy::Nearest),
        }
        cx.notify();
    }

    /// ↩ in the list: expand or collapse a parent, pick a type, or move to the detail.
    pub(crate) fn list_enter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.custom_picking() {
            let types = self.custom_type_rows(cx);
            if let Some(r) = self.type_cursor.and_then(|i| types.get(i)).cloned() {
                self.type_cursor = None;
                self.set_custom_type(Some(r), cx);
            }
            return;
        }
        let parent = self.items(cx).into_iter().find_map(|i| match i {
            Item::Row(r) if r.expandable && !r.child && self.is_current(&Item::Row(r.clone())) => {
                Some(r)
            }
            _ => None,
        });
        match parent {
            Some(r) if r.kids > 0 => self.toggle_expanded(r.obj.key(), cx),
            _ if self.has_open() => self.focus_pane(Pane::Detail, window, cx),
            _ => {}
        }
    }

    /// ⎋ in the list: clear the filter, else close the detail (custom types: back to types).
    pub(crate) fn list_escape(&mut self, cx: &mut Context<Self>) {
        if !self.list_filter.read(cx).text().is_empty() {
            self.list_filter.update(cx, |i, cx| i.set_text("", cx));
            return;
        }
        self.selection = None;
        match self.page {
            Page::Secrets | Page::ConfigMaps => self.store_open = None,
            Page::Helm => self.helm.open = None,
            p if p.is_picker() && self.browse_open.is_none() && self.custom_type.is_some() => {
                self.set_custom_type(None, cx);
                return;
            }
            _ => self.browse_open = None,
        }
        self.sync_open(cx);
        cx.notify();
    }

    fn has_open(&self) -> bool {
        match self.page {
            Page::Secrets | Page::ConfigMaps => self.store_open.is_some(),
            Page::Helm => self.helm.open.is_some(),
            Page::Search => self.search_open.is_some() || self.browse_open.is_some(),
            _ => self.browse_open.is_some(),
        }
    }

    /// ↩ in the search field: open the first result if none is, then move to the detail.
    pub(crate) fn search_enter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.has_open() {
            self.move_selection(1, cx);
        }
        if self.has_open() {
            self.focus_pane(Pane::Detail, window, cx);
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum NavKey {
    Up,
    Down,
    Left,
    Right,
    Enter,
}
