//! Browse pages ([browse spec](../../../intent/browse/spec.md) B1–B9): per-kind lists with
//! child rows, and a Summary / YAML detail.

use std::sync::Arc;

use futures::StreamExt;
use gpui::{
    AnyElement, App, Context, Div, FontWeight, IntoElement, SharedString, Stateful, Task, Window,
    div, prelude::*, px, uniform_list,
};
use kh_core::Namespaces;
use kh_core::browse::{self, Health, RawObject, ResType, Status};
use kh_core::text::{age, find_ci, now_unix};
use kh_kube::KhError;
use kh_kube::browse::{ListEvent, ListRequest, TypesSource};

use crate::app::{KubeHuman, Page};
use crate::manage::EditTarget;
use crate::pages::search_box;
use crate::settings::Column;
use crate::theme::Theme;
use crate::ui;
use crate::view::centered_note;

const ROW_H: f32 = 50.;

/// One cached list for (context, kind) (B7).
#[derive(Default)]
pub struct ListState {
    pub items: Vec<Arc<RawObject>>,
    /// B8: a refresh of a loaded list fills this and swaps it in when done.
    incoming: Option<Vec<Arc<RawObject>>>,
    pub loading: bool,
    pub loaded: bool,
    pub stale: bool,
    pub error: Option<KhError>,
    pub update_failed: Option<KhError>,
    pub no_access: Vec<String>,
    pub warnings: Vec<KhError>,
    pub fetched_at: Option<i64>,
    /// The namespace scope `items` were listed with.
    pub scope: Option<kh_core::NamespaceScope>,
    /// The scope of the load in flight; becomes `scope` when its items are shown.
    pending_scope: Option<kh_core::NamespaceScope>,
    /// Each load gets its own id, so a refresh can't drop another list's results.
    pub(crate) generation: u64,
    task: Option<Task<()>>,
    /// Live updates: following `items` as they change.
    pub(crate) live: crate::live::ListLive,
}

impl ListState {
    pub fn first_load(&self) -> bool {
        self.loading && self.incoming.is_none()
    }

    pub fn updating(&self) -> bool {
        self.loading && self.incoming.is_some()
    }

    fn stop(&mut self) {
        self.live.leave();
        if self.loading {
            self.task = None;
            self.loading = false;
            self.incoming = None;
            self.stale = true;
        }
    }
}

/// B5: the custom resource types of one context.
#[derive(Default)]
pub enum CustomTypes {
    #[default]
    NotLoaded,
    /// Held so the request runs; dropping it cancels.
    Loading {
        _task: Task<()>,
    },
    Loaded(Vec<ResType>, TypesSource),
    Failed(KhError),
}

#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub enum DetailTab {
    #[default]
    Summary,
    Yaml,
    /// Pods only (logs spec L1).
    Logs,
    /// Nodes and Pods (usage spec U4–U7).
    Usage,
    /// Pods and Services: copyable kubectl commands (B6b).
    Commands,
}

/// Nodes and Pods get a Usage tab (usage U4–U7).
fn has_usage_tab(kind: &str) -> bool {
    matches!(kind, "Node" | "Pod")
}

/// Pods and Services get a Commands tab (B6b).
pub(crate) fn has_commands_tab(kind: &str) -> bool {
    matches!(kind, "Pod" | "Service")
}

/// The object shown in the browse detail pane.
#[derive(Clone, PartialEq, Eq)]
pub struct BrowseOpen {
    pub res: ResType,
    pub key: String,
}

/// A visible list row: a parent, or one of its children (B3).
#[derive(Clone)]
pub struct Row {
    pub res: ResType,
    pub obj: Arc<RawObject>,
    pub child: bool,
    pub kids: usize,
    pub expandable: bool,
    pub expanded: bool,
}

/// What the top bar says for a browse page (B8).
pub struct PageStatus {
    pub first_load: Option<usize>,
    pub updating: bool,
    pub failed: bool,
    pub fetched_at: Option<i64>,
}

impl Page {
    /// B1: the kind a browse page lists.
    pub fn primary(self) -> Option<ResType> {
        match self {
            Page::Nodes => Some(ResType::nodes()),
            Page::Deployments => Some(ResType::deployments()),
            Page::StatefulSets => Some(ResType::stateful_sets()),
            Page::CronJobs => Some(ResType::cron_jobs()),
            Page::Jobs => Some(ResType::jobs()),
            Page::Services => Some(ResType::services()),
            Page::Volumes => Some(ResType::pvcs()),
            _ => None,
        }
    }

    pub fn is_browse(self) -> bool {
        self.primary().is_some() || self.is_picker()
    }

    /// B5, B14: pages that list types first, and a picked type's objects after.
    pub fn is_picker(self) -> bool {
        matches!(self, Page::CustomResources | Page::BuiltIn)
    }
}

impl KubeHuman {
    // ---------- loading (B7–B9) ----------

    /// The kinds the visible page shows: its kind, then its child kind.
    pub(crate) fn visible_types(&self) -> Vec<ResType> {
        let primary = match self.page {
            p if p.is_picker() => self.custom_type.clone(),
            // IP4: an object opened from an IP hit.
            Page::Search => self.browse_open.as_ref().map(|o| o.res.clone()),
            p => p.primary(),
        };
        let mut types: Vec<ResType> = primary
            .into_iter()
            .flat_map(|r| {
                let child = r.child();
                std::iter::once(r).chain(child)
            })
            .collect();
        // B11: a workload reached by a link, of a kind this page doesn't list. Not Pods:
        // linked Pods are a listed child, and a Node's pods load on their own (U4).
        if let Some(o) = &self.browse_open
            && o.res != ResType::pods()
            && !types.contains(&o.res)
        {
            types.push(o.res.clone());
        }
        // Logs L14: a Job's pods (e.g. a Job opened on the CronJobs page), and a Pod opened
        // from it. Nodes and Top pods load their pods on their own.
        if let Some(o) = &self.browse_open
            && (o.res == ResType::jobs() || o.res == ResType::pods())
            && !matches!(self.page, Page::Nodes | Page::TopPods)
            && !types.contains(&ResType::pods())
        {
            types.push(ResType::pods());
        }
        types
    }

    pub(crate) fn list_state(&self, r: &ResType) -> Option<&ListState> {
        self.state()?.lists.get(r)
    }

    /// B7: load the visible page's kinds unless they're cached.
    pub(crate) fn ensure_visible(&mut self, cx: &mut Context<Self>) {
        self.sync_live(cx);
        self.sync_helm(cx);
        if self.page.is_picker() && self.custom_type.is_none() {
            if self.page == Page::CustomResources
                && self
                    .state()
                    .is_some_and(|s| matches!(s.custom_types, CustomTypes::NotLoaded))
            {
                self.load_custom_types(cx);
            }
            return;
        }
        for r in self.visible_types().into_iter().chain(self.usage_types()) {
            let need = self
                .list_state(&r)
                .is_none_or(|l| l.stale || (!l.loaded && !l.loading));
            if need {
                self.load_list(r, cx);
            }
        }
        self.sync_volume_stats(cx);
    }

    /// B8: reload the visible kinds and mark the other cached lists stale. Auto-refresh
    /// skips the lists that are live (LU12).
    pub(crate) fn refresh_visible(&mut self, auto: bool, cx: &mut Context<Self>) {
        let mut visible = self.visible_types();
        visible.extend(self.usage_types());
        // Usage U2: the open Node's pods reload too.
        self.reload_node_pods(cx);
        self.refresh_extras(cx);
        // B14: the Built-in type list is fixed, so only Custom resources reloads its types.
        let picking = self.page == Page::CustomResources && self.custom_type.is_none();
        if let Some(st) = self.state_mut() {
            for (r, l) in st.lists.iter_mut() {
                if !visible.contains(r) {
                    l.stale = true;
                }
            }
            if !picking && !matches!(st.custom_types, CustomTypes::Loading { .. }) {
                st.custom_types = CustomTypes::NotLoaded;
            }
        }
        if picking {
            self.load_custom_types(cx);
        }
        for r in visible {
            if !(auto && self.list_state(&r).is_some_and(|l| l.live.is_open())) {
                self.load_list(r, cx);
            }
        }
        // V7: disk usage follows a pods load; with pods live there is none.
        if auto && self.page == Page::Volumes {
            self.refresh_volume_stats(cx);
        }
    }

    /// B12: every page's kind (not Built-in or Custom resources), with child kinds and metrics.
    fn refresh_all_types() -> Vec<ResType> {
        let mut out: Vec<ResType> = Vec::new();
        let pages = [
            Page::Nodes,
            Page::Deployments,
            Page::StatefulSets,
            Page::CronJobs,
            Page::Jobs,
            Page::Services,
            Page::Volumes,
        ];
        let extra = [
            ResType::node_metrics(),
            ResType::pods(),
            ResType::pod_metrics(),
        ];
        let types = pages
            .into_iter()
            .filter_map(Page::primary)
            .flat_map(|r| {
                let child = r.child();
                std::iter::once(r).chain(child)
            })
            .chain(extra);
        for r in types {
            if !out.contains(&r) {
                out.push(r);
            }
        }
        out
    }

    /// B12: reload the snapshot and the visible page first, then every other
    /// built-in kind. Secrets still wait for R16's confirmation.
    pub(crate) fn refresh_all(&mut self, cx: &mut Context<Self>) {
        self.refresh(cx);
        for r in Self::refresh_all_types() {
            if !self.list_state(&r).is_some_and(|l| l.loading) {
                self.load_list(r, cx);
            }
        }
        cx.notify();
    }

    /// B12: any of Refresh's kinds is loading.
    pub(crate) fn refresh_all_loading(&self) -> bool {
        Self::refresh_all_types()
            .iter()
            .any(|r| self.list_state(r).is_some_and(|l| l.loading))
    }

    /// B13: the sidebar item's kinds are loading.
    pub(crate) fn page_loading(&self, page: Page) -> bool {
        let Some(st) = self.state() else {
            return false;
        };
        let busy = |r: &ResType| self.list_state(r).is_some_and(|l| l.loading);
        match page {
            Page::ConfigMaps => st.loading,
            Page::Secrets | Page::Helm => st.loading && !st.secrets_skipped(),
            Page::TopPods => busy(&ResType::pods()) || busy(&ResType::pod_metrics()),
            Page::CustomResources => {
                matches!(st.custom_types, CustomTypes::Loading { .. })
                    || self.custom_type.as_ref().is_some_and(busy)
            }
            Page::BuiltIn => self.custom_type.as_ref().is_some_and(busy),
            p => p.primary().as_ref().is_some_and(busy),
        }
    }

    /// Leaving a context stops its loads; they restart when it's shown again.
    pub(crate) fn stop_lists(&mut self) {
        if let Some(st) = self.state_mut() {
            st.lists.values_mut().for_each(ListState::stop);
            if matches!(st.custom_types, CustomTypes::Loading { .. }) {
                st.custom_types = CustomTypes::NotLoaded;
            }
        }
    }

    pub(crate) fn load_list(&mut self, res: ResType, cx: &mut Context<Self>) {
        let (Some(ctx), Some(configs)) = (self.context.clone(), self.configs.clone()) else {
            return;
        };
        self.list_seq += 1;
        let generation = self.list_seq;
        let Some(st) = self.state_mut() else { return };
        let scope = st.scope.clone();
        let fallback = match &st.snapshot.namespaces {
            Namespaces::Known(n) => n.clone(),
            _ => Vec::new(),
        };
        let l = st.lists.entry(res.clone()).or_default();
        let keep = l.loaded && l.error.is_none();
        l.live.reload(keep);
        l.incoming = keep.then(Vec::new);
        if !keep {
            l.items.clear();
            l.loaded = false;
        }
        l.pending_scope = Some(scope.clone());
        if !keep {
            l.scope = Some(scope.clone());
        }
        l.loading = true;
        l.stale = false;
        l.error = None;
        l.update_failed = None;
        l.no_access.clear();
        l.warnings.clear();
        l.generation = generation;

        let req = ListRequest {
            context: ctx.clone(),
            scope,
            res: res.clone(),
            fallback,
            field_selector: None,
        };
        let mut rx = self.backend.list(&configs, req);
        let key = res.clone();
        let task = cx.spawn(async move |this, cx| {
            while let Some(ev) = rx.next().await {
                if this
                    .update(cx, |this, cx| {
                        this.apply_list(&ctx, &key, generation, ev, cx)
                    })
                    .is_err()
                {
                    break;
                }
            }
        });
        if let Some(l) = self.state_mut().and_then(|s| s.lists.get_mut(&res)) {
            l.task = Some(task);
        }
    }

    fn apply_list(
        &mut self,
        ctx: &str,
        res: &ResType,
        generation: u64,
        ev: ListEvent,
        cx: &mut Context<Self>,
    ) {
        let Some(l) = self.states.get_mut(ctx).and_then(|s| s.lists.get_mut(res)) else {
            return;
        };
        if l.generation != generation {
            return;
        }
        match ev {
            ListEvent::Items(v) => {
                let streaming = l.incoming.is_none();
                let target = l.incoming.as_mut().unwrap_or(&mut l.items);
                target.extend(v.into_iter().map(Arc::new));
                if !streaming {
                    return;
                }
                sort(&mut l.items);
            }
            ListEvent::Listed(c) => {
                l.live.listed(c);
                return;
            }
            ListEvent::NoAccess(ns) => l.no_access.push(ns),
            ListEvent::Warning(w) => l.warnings.push(w),
            ListEvent::Failed(e) => {
                if l.incoming.is_some() {
                    l.update_failed = Some(e);
                } else {
                    l.error = Some(e);
                }
            }
            ListEvent::Done => {
                l.loading = false;
                l.loaded = true;
                l.live
                    .loaded(l.update_failed.is_none() && l.error.is_none());
                let mut gone = None;
                match l.incoming.take() {
                    Some(mut next) if l.update_failed.is_none() => {
                        sort(&mut next);
                        // LU7: the open object may have gone since the last load. A list
                        // that's incomplete, or of another scope, can't tell.
                        if l.warnings.is_empty()
                            && l.no_access.is_empty()
                            && l.scope == l.pending_scope
                            && let Some(o) = self.browse_open.as_ref().filter(|o| o.res == *res)
                            && !next.iter().any(|i| i.key() == o.key)
                        {
                            gone = l.items.iter().find(|i| i.key() == o.key).cloned();
                        }
                        l.items = next;
                        l.scope = l.pending_scope.clone();
                        l.fetched_at = Some(now_unix());
                    }
                    Some(_) => {}
                    None if l.error.is_none() => l.fetched_at = Some(now_unix()),
                    None => {}
                }
                if self.context.as_deref() == Some(ctx) {
                    self.note_deleted(res, gone);
                }
                // A Pod opened before its list arrived can start its logs now.
                self.sync_open(cx);
                self.sync_live(cx);
                // V7: claims and pods are in, so ask the nodes.
                self.sync_volume_stats(cx);
            }
        }
        cx.notify();
    }

    fn load_custom_types(&mut self, cx: &mut Context<Self>) {
        let (Some(ctx), Some(configs)) = (self.context.clone(), self.configs.clone()) else {
            return;
        };
        let rx = self.backend.custom_types(&configs, ctx.clone());
        let key = ctx.clone();
        let task = cx.spawn(async move |this, cx| {
            let res = rx.await;
            let _ = this.update(cx, |this, cx| {
                if let Some(st) = this.states.get_mut(&key) {
                    st.custom_types = match res {
                        Ok(Ok((types, src))) => CustomTypes::Loaded(types, src),
                        Ok(Err(e)) => CustomTypes::Failed(e),
                        Err(_) => CustomTypes::NotLoaded,
                    };
                }
                cx.notify();
            });
        });
        if let Some(st) = self.states.get_mut(&ctx) {
            st.custom_types = CustomTypes::Loading { _task: task };
        }
    }

    /// B8: the top bar status for a browse page.
    pub(crate) fn browse_status(&self) -> Option<PageStatus> {
        let types = match self.page {
            Page::TopPods => vec![ResType::pods()],
            p if p.is_browse() => self.visible_types(),
            _ => return None,
        };
        let lists: Vec<&ListState> = types.iter().filter_map(|r| self.list_state(r)).collect();
        if lists.is_empty() {
            return None;
        }
        let first = lists.iter().any(|l| l.first_load());
        Some(PageStatus {
            first_load: first.then(|| lists.iter().map(|l| l.items.len()).sum()),
            updating: lists.iter().any(|l| l.updating()),
            failed: lists.iter().any(|l| l.update_failed.is_some()),
            fetched_at: lists
                .iter()
                .map(|l| l.fetched_at)
                .collect::<Option<Vec<_>>>()
                .and_then(|v| {
                    // LU5: a quiet live list is as current as the page's latest news.
                    if lists.iter().all(|l| l.live.is_open()) {
                        v.into_iter().max()
                    } else {
                        v.into_iter().min()
                    }
                }),
        })
    }

    // ---------- selection ----------

    pub(crate) fn toggle_expanded(&mut self, key: String, cx: &mut Context<Self>) {
        if !self.expanded.remove(&key) {
            self.expanded.insert(key);
        }
        cx.notify();
    }

    /// Opens an object picked from a list: starts a new link history (R19).
    pub(crate) fn open_object(&mut self, res: ResType, key: String, cx: &mut Context<Self>) {
        self.links = crate::app::LinkHistory::default();
        self.show_object(res, key, cx);
    }

    pub(crate) fn show_object(&mut self, res: ResType, key: String, cx: &mut Context<Self>) {
        let open = BrowseOpen { res, key };
        if self.browse_open.as_ref() != Some(&open) {
            self.selection = None;
            self.deleted = None;
            self.browse_open = Some(open);
            self.detail_scroll
                .set_offset(gpui::point(gpui::px(0.), gpui::px(0.)));
        }
        self.sync_open(cx);
        cx.notify();
    }

    /// IP4: opens a Pod, Service or Node from an IP hit, loading its kind if needed.
    pub(crate) fn open_ip_entry(&mut self, e: &kh_core::IpEntry, cx: &mut Context<Self>) {
        self.search_open = None;
        let res = match e.kind {
            kh_core::IpKind::Pod => ResType::pods(),
            kh_core::IpKind::Service => ResType::services(),
            kh_core::IpKind::Node => ResType::nodes(),
        };
        self.open_object(res, e.key(), cx);
        self.ensure_visible(cx);
    }

    /// IP4, B11: the browse detail of an object opened from Search or a link, or why it isn't shown.
    pub(crate) fn render_search_object(&self, t: &Theme, cx: &mut Context<Self>) -> AnyElement {
        if let Some((_, obj)) = self.opened() {
            return self.render_browse_detail(t, &obj, cx);
        }
        let list = self
            .browse_open
            .as_ref()
            .and_then(|o| self.list_state(&o.res));
        match list {
            Some(l) if l.error.is_some() => centered_note(
                t,
                "Couldn't load it",
                l.error
                    .as_ref()
                    .map(|e| e.message.as_str())
                    .unwrap_or_default(),
            ),
            Some(l) if !l.no_access.is_empty() && l.items.is_empty() => {
                centered_note(t, "No access", "Your account can't list this kind here.")
            }
            Some(l) if !l.loading => centered_note(
                t,
                "Not found",
                "It may be gone since the last refresh. Press ⌘R to refresh.",
            ),
            _ => centered_note(t, "Loading…", ""),
        }
    }

    /// B5a: this context's pinned custom resource types.
    pub(crate) fn pinned_types(&self) -> &[ResType] {
        self.context
            .as_ref()
            .and_then(|c| self.settings.pinned_types.get(c))
            .map_or(&[], |v| v.as_slice())
    }

    /// B5a: the pins nested under one picker page.
    pub(crate) fn pins_for(&self, page: Page) -> Vec<ResType> {
        let builtin = page == Page::BuiltIn;
        self.pinned_types()
            .iter()
            .filter(|r| r.is_builtin_catalog() == builtin)
            .cloned()
            .collect()
    }

    /// B1: the objects a page lists from a cached list. The Jobs page skips Jobs a
    /// CronJob started; they show under their CronJob.
    pub(crate) fn page_items(&self, page: Page, l: &ListState) -> Vec<Arc<RawObject>> {
        if page == Page::Jobs {
            l.items
                .iter()
                .filter(|j| browse::is_standalone_job(j))
                .cloned()
                .collect()
        } else {
            l.items.clone()
        }
    }

    /// B5a: pins a type to the sidebar, or unpins it.
    pub(crate) fn toggle_pin(&mut self, r: ResType, cx: &mut Context<Self>) {
        let Some(ctx) = self.context.clone() else {
            return;
        };
        let pins = self.settings.pinned_types.entry(ctx.clone()).or_default();
        if let Some(i) = pins.iter().position(|p| *p == r) {
            pins.remove(i);
        } else {
            pins.push(r);
        }
        if pins.is_empty() {
            self.settings.pinned_types.remove(&ctx);
        }
        self.settings.save();
        cx.notify();
    }

    /// B5a: a pinned type's sidebar item opens its list.
    pub(crate) fn open_pinned(&mut self, r: ResType, window: &mut Window, cx: &mut Context<Self>) {
        self.hide_shell(window, cx);
        let page = if r.is_builtin_catalog() {
            Page::BuiltIn
        } else {
            Page::CustomResources
        };
        self.show_page(page, window, cx);
        if self.custom_type.as_ref() != Some(&r) {
            self.set_custom_type(Some(r), cx);
        }
    }

    pub(crate) fn set_custom_type(&mut self, r: Option<ResType>, cx: &mut Context<Self>) {
        self.custom_type = r;
        self.browse_open = None;
        self.expanded.clear();
        self.selection = None;
        let placeholder = if self.custom_type.is_some() {
            "Filter by name"
        } else {
            "Filter types"
        };
        self.list_filter.update(cx, |i, cx| {
            i.set_placeholder(placeholder);
            i.set_text("", cx);
        });
        self.ensure_visible(cx);
        cx.notify();
    }

    /// Logs L14: a Job with a pod left gets **View logs**, which opens that pod's logs.
    fn job_logs_button(
        &self,
        t: &Theme,
        obj: &RawObject,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if obj.kind != "Job" || self.deleted_open().is_some() {
            return None;
        }
        let pods = self.list_state(&ResType::pods())?;
        let pod = browse::job_log_pod(obj, &pods.items)?;
        let to = crate::app::Place::Browse(BrowseOpen {
            res: ResType::pods(),
            key: pod.key(),
        });
        Some(
            div()
                .flex_1()
                .flex()
                .justify_end()
                .child(
                    ui::icon_label_button(t, "job-logs", ui::Icon::Logs, "View logs")
                        .tooltip(ui::tip_text(format!("Logs of {}", pod.name)))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.follow(to.clone(), cx);
                            this.set_detail_tab(DetailTab::Logs, cx);
                        })),
                )
                .into_any_element(),
        )
    }

    pub(crate) fn set_detail_tab(&mut self, tab: DetailTab, cx: &mut Context<Self>) {
        self.detail_tab = tab;
        self.selection = None;
        self.sync_open(cx);
        cx.notify();
    }

    /// Keeps per-object extras in step with the open object: a Node's pods (usage U4)
    /// and a Pod's logs (logs L12).
    pub(crate) fn sync_open(&mut self, cx: &mut Context<Self>) {
        if self.detail_tab == DetailTab::Usage
            && !self
                .browse_open
                .as_ref()
                .is_some_and(|o| has_usage_tab(&o.res.kind))
        {
            self.detail_tab = DetailTab::Summary;
        }
        if self.detail_tab == DetailTab::Commands
            && !self
                .browse_open
                .as_ref()
                .is_some_and(|o| has_commands_tab(&o.res.kind))
        {
            self.detail_tab = DetailTab::Summary;
        }
        self.sync_node_pods(cx);
        self.sync_logs(cx);
        self.sync_extras(cx);
        // Manage: an editor closes once its object or tab is gone.
        self.drop_stale_edit();
    }

    /// B6b: copyable kubectl commands for a Pod (exec, port-forward) or a Service
    /// (port-forward). Shown, never run.
    fn render_commands(&self, t: &Theme, obj: &RawObject, cx: &mut Context<Self>) -> AnyElement {
        use kh_core::commands;
        // Picking a context switches kubectl too (manage M10), so `--context` is only
        // added while kubectl is on another one.
        let ctx = self
            .context
            .as_deref()
            .filter(|c| self.kubectl_context.as_deref() != Some(*c));
        let ns = obj.namespace.as_deref();
        let is_pod = obj.kind == "Pod";
        // (section, caption, command, what the row's button runs)
        type Row = (&'static str, String, String, Option<RowRun>);
        let mut rows: Vec<Row> = Vec::new();
        if is_pod {
            for c in crate::logs::containers(obj).into_iter().filter(|c| !c.init) {
                let cmd = commands::exec(ctx, ns, &obj.name, &c.name);
                let run = RowRun::Shell(c.name.clone());
                rows.push(("EXEC", c.name, cmd, Some(run)));
            }
        }
        let (target, ports) = if is_pod {
            ("pod", commands::pod_ports(&obj.body))
        } else {
            ("svc", commands::service_ports(&obj.body))
        };
        let locals = commands::local_ports(&ports.iter().map(|p| p.port).collect::<Vec<_>>());
        for (p, local) in ports.into_iter().zip(locals) {
            let mut caption = [Some(p.port.to_string()), p.name, p.container]
                .into_iter()
                .flatten()
                .collect::<Vec<_>>()
                .join(" · ");
            if local != p.port {
                caption.push_str(&format!(" → localhost:{local}"));
            }
            let cmd = commands::port_forward(ctx, ns, target, &obj.name, local, p.port);
            let forward = u16::try_from(p.port).ok().zip(u16::try_from(local).ok());
            let run = forward.map(|(remote, local)| RowRun::Forward { remote, local });
            rows.push(("PORT FORWARD", caption, cmd, run));
        }
        let sections: &[&str] = if is_pod {
            &["EXEC", "PORT FORWARD"]
        } else {
            &["PORT FORWARD"]
        };
        let mut out = div()
            .flex()
            .flex_col()
            .gap(px(10.))
            .px(px(20.))
            .py(px(14.))
            .child(
                div()
                    .text_size(px(12.))
                    .text_color(t.muted)
                    .child("Copy one for a terminal, or run it here with its button."),
            );
        for (n, section) in sections.iter().enumerate() {
            if n > 0 {
                out = out.child(ui::divider(t).my(px(6.)));
            }
            out = out.child(ui::label(t, *section).mt(px(6.)));
            let mut any = false;
            for (i, (sec, caption, cmd, run)) in rows.iter().enumerate() {
                let run = run.as_ref().filter(|_| self.deleted_open().is_none());
                if sec != section {
                    continue;
                }
                any = true;
                out = out.child(self.command_row(
                    t,
                    i,
                    caption.clone(),
                    cmd.clone(),
                    run.cloned(),
                    obj,
                    cx,
                ));
            }
            if !any {
                let empty = if *section == "EXEC" {
                    "No containers"
                } else {
                    "No TCP ports declared"
                };
                out = out.child(div().text_size(px(12.)).text_color(t.faint).child(empty));
            }
        }
        out.into_any_element()
    }

    /// One command: a caption, then the command (selectable) with a copy button, and a
    /// button that runs it: Start or Stop for a port forward (port-forward P1), Open shell
    /// for exec (exec X1).
    #[allow(clippy::too_many_arguments)]
    fn command_row(
        &self,
        t: &Theme,
        i: usize,
        mut caption: String,
        cmd: String,
        run: Option<RowRun>,
        obj: &RawObject,
        cx: &mut Context<Self>,
    ) -> Div {
        use kh_kube::forward::ForwardKind;
        let copy = cmd.clone();
        let kind = if obj.kind == "Pod" {
            ForwardKind::Pod
        } else {
            ForwardKind::Service
        };
        let ns = obj.namespace.clone().unwrap_or_default();
        let forward = match &run {
            Some(RowRun::Forward { remote, local }) => Some((*remote, *local)),
            _ => None,
        };
        let running = forward.and_then(|(remote, _)| {
            self.forward_for(&ns, &kind, &obj.name, remote)
                .map(|f| (f.id, f.local))
        });
        if let Some((_, local)) = running {
            caption.push_str(&match local {
                Some(l) => format!(" · forwarding on localhost:{l}"),
                None => " · starting…".into(),
            });
        }
        let shell = match run {
            Some(RowRun::Shell(container)) => {
                let action = crate::manage::Action::OpenShell {
                    namespace: ns.clone(),
                    pod: obj.name.clone(),
                    container,
                };
                Some(
                    ui::icon_button(t, ("cmd-shell", i), ui::Icon::Terminal, "Open shell")
                        .on_click(cx.listener(move |this, _, w, cx| {
                            this.start_action(action.clone(), w, cx)
                        })),
                )
            }
            _ => None,
        };
        let action = forward.map(|(remote, local)| match running {
            Some((id, _)) => {
                ui::icon_button(t, ("cmd-forward", i), ui::Icon::Stop, "Stop forwarding")
                    .on_click(cx.listener(move |this, _, _, cx| this.stop_forward(id, cx)))
            }
            None => {
                let name = obj.name.clone();
                let (ns, kind) = (ns.clone(), kind.clone());
                ui::icon_button(t, ("cmd-forward", i), ui::Icon::Play, "Start port forward")
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.start_forward(
                            ns.clone(),
                            kind.clone(),
                            name.clone(),
                            remote,
                            local,
                            cx,
                        )
                    }))
            }
        });
        let colours = ui::shell_highlights(t, &kh_core::commands::shell_tokens(&cmd));
        div()
            .flex()
            .flex_col()
            .gap(px(4.))
            .child(div().text_size(px(12.)).text_color(t.muted).child(caption))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .pl(px(10.))
                    .pr(px(2.))
                    .py(px(2.))
                    .rounded(px(6.))
                    .border_1()
                    .border_color(t.border)
                    .bg(t.raised)
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .font_family(crate::theme::MONO)
                            .text_size(px(12.))
                            .child(self.selectable_styled(
                                t,
                                ("cmd-text", i),
                                format!("cmd/{}/{}/{i}", obj.kind, obj.key()),
                                "command",
                                cmd,
                                false,
                                &colours,
                                cx,
                            )),
                    )
                    .child(
                        ui::icon_button(t, ("cmd-copy", i), ui::Icon::Copy, "Copy command")
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.copy_text("command".into(), copy.clone(), cx)
                            })),
                    )
                    .children(action)
                    .children(shell),
            )
    }

    pub(crate) fn opened(&self) -> Option<(ResType, Arc<RawObject>)> {
        let open = self.browse_open.as_ref()?;
        // LU7: a deleted object keeps its last state on screen.
        if let Some(obj) = self.deleted_open() {
            return Some((open.res.clone(), obj.clone()));
        }
        let found = |items: &[Arc<RawObject>]| items.iter().find(|o| o.key() == open.key).cloned();
        let obj = self
            .list_state(&open.res)
            .and_then(|l| found(&l.items))
            // Usage U4: a pod opened from a Node's pod list.
            .or_else(|| {
                (open.res == ResType::pods())
                    .then(|| self.node_pods.as_ref().and_then(|n| found(&n.pods)))
                    .flatten()
            })?;
        Some((open.res.clone(), obj))
    }

    /// B2, B3: parents matching the filter, each followed by its children when expanded.
    pub(crate) fn browse_rows(&self, cx: &App) -> Vec<Row> {
        let types = self.visible_types();
        let Some(primary) = types.first() else {
            return Vec::new();
        };
        let Some(list) = self.list_state(primary) else {
            return Vec::new();
        };
        let q = self.list_filter.read(cx).text().trim().to_string();
        let child = primary.child();
        let child = child.as_ref().filter(|c| types.contains(c));
        let grouped = child
            .and_then(|c| self.list_state(c))
            .map(|l| match primary.kind.as_str() {
                "Service" => browse::group_selected(&list.items, &l.items),
                kind => browse::group_children(kind, &l.items),
            })
            .unwrap_or_default();
        let mut parents = self.page_items(self.page, list);
        if self.page == Page::Volumes {
            self.sort_claims(&mut parents);
        }
        let mut rows = Vec::new();
        for p in &parents {
            // B15: on Nodes the filter also matches the pool.
            let pool_hit = || browse::node_pool(p).is_some_and(|v| find_ci(v, &q).is_some());
            if !q.is_empty() && find_ci(&p.name, &q).is_none() && !pool_hit() {
                continue;
            }
            let key = p.key();
            let kids = grouped.get(&key);
            let expanded = self.expanded.contains(&key);
            rows.push(Row {
                res: primary.clone(),
                obj: p.clone(),
                child: false,
                kids: kids.map_or(0, Vec::len),
                expandable: child.is_some(),
                expanded,
            });
            if let (true, Some(kids), Some(child)) = (expanded, kids, child) {
                rows.extend(kids.iter().map(|k| Row {
                    res: child.clone(),
                    obj: k.clone(),
                    child: true,
                    kids: 0,
                    expandable: false,
                    expanded: false,
                }));
            }
        }
        if self.page == Page::Nodes {
            self.sort_node_rows(&mut rows);
        }
        rows
    }

    // ---------- rendering ----------

    pub(crate) fn render_browse_page(&self, t: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let picking = self.page.is_picker() && self.custom_type.is_none();
        let list = if picking {
            self.render_type_list(t, cx)
        } else {
            self.render_object_list(t, cx)
        };
        let detail = match self.opened() {
            Some((_, obj)) => self.render_browse_detail(t, &obj, cx),
            None if picking => centered_note(
                t,
                if self.page == Page::BuiltIn {
                    "Pick a built-in type"
                } else {
                    "Pick a custom resource type"
                },
                "Its objects are listed here once you pick one.",
            ),
            // B11: a linked object whose kind is still loading, or gone.
            None if self.browse_open.is_some() => self.render_search_object(t, cx),
            None => centered_note(
                t,
                "Select a resource",
                "Its status, details and YAML show here.",
            ),
        };
        div()
            .flex()
            .flex_1()
            .min_w(px(0.))
            .child(list)
            .child(self.splitter(Column::List, t, cx))
            .child(detail)
            .into_any_element()
    }

    fn list_column(&self, t: &Theme, cx: &mut Context<Self>) -> Div {
        div()
            .flex()
            .flex_col()
            .flex_none()
            .w(px(self.settings.columns.list))
            .h_full()
            .border_r_1()
            .border_color(t.border)
            .child(
                div()
                    .p(px(10.))
                    .border_b_1()
                    .border_color(t.border)
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .child(
                        search_box(t, self.list_filter.clone().into_any_element(), 30.)
                            .flex_1()
                            .min_w(px(0.)),
                    )
                    // Cron-timeline T1: analytics sits next to the filter it honours.
                    .when(self.page == Page::CronJobs, |d| {
                        d.child(self.cron_timeline_button(t, cx))
                    }),
            )
    }

    fn render_object_list(&self, t: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let types = self.visible_types();
        let Some(primary) = types.first().cloned() else {
            return self.list_column(t, cx).into_any_element();
        };
        let list = self.list_state(&primary);
        let rows = self.browse_rows(cx).len();
        let parents = list.map_or(0, |l| self.page_items(self.page, l).len());
        let multi_ns = primary.namespaced
            && self
                .state()
                .is_some_and(|s| s.scope.is_all() || s.scope.namespaces().len() > 1);

        let body: AnyElement = if rows > 0 {
            let list = uniform_list(
                "browse-list",
                rows,
                cx.processor(
                    move |this, range: std::ops::Range<usize>, window: &mut Window, cx| {
                        let t = Theme::for_appearance(window.appearance());
                        let rows = this.browse_rows(cx);
                        let now = now_unix();
                        range
                            .filter_map(|i| rows.get(i).cloned().map(|r| (i, r)))
                            .map(|(i, row)| this.render_row(&t, i, row, multi_ns, now, cx))
                            .collect::<Vec<_>>()
                    },
                ),
            )
            .track_scroll(&self.list_scroll)
            .flex_1();
            let h = crate::scrollbar::base(&self.list_scroll);
            self.scrollbars(t, "sb-list", &h, list, cx)
                .into_any_element()
        } else {
            let plural = plural_label(&primary);
            let (title, body) = match list {
                Some(l) if l.first_load() => (
                    format!("Loading {plural}…"),
                    "Results appear as they arrive.".to_string(),
                ),
                Some(l) if l.error.is_some() => (
                    "Couldn't load".into(),
                    l.error
                        .as_ref()
                        .map(|e| e.message.clone())
                        .unwrap_or_default(),
                ),
                Some(l) if !l.no_access.is_empty() && l.items.is_empty() => (
                    "No access".into(),
                    format!("Your account can't list {plural} here."),
                ),
                _ if !self.list_filter.read(cx).text().is_empty() => {
                    ("No matches".into(), "No name contains that text.".into())
                }
                _ => (format!("No {plural}"), "None in this scope.".into()),
            };
            centered_note(t, &title, &body)
        };

        let mut notes: Vec<String> = Vec::new();
        if self.page == Page::Volumes {
            notes.extend(self.volume_note());
        }
        for l in types.iter().filter_map(|r| self.list_state(r)) {
            if !l.no_access.is_empty() && !l.items.is_empty() {
                notes.push(format!("No access in: {}", ns_list(&l.no_access)));
            }
            if let Some(e) = &l.update_failed {
                notes.push(format!("Update failed: {}", e.message));
            }
            notes.extend(l.warnings.iter().take(2).map(|w| w.message.clone()));
        }
        // A child kind the user can't list (e.g. Pods) is worth saying once.
        if let Some(c) = types.get(1).and_then(|r| self.list_state(r))
            && c.items.is_empty()
            && (!c.no_access.is_empty() || c.error.is_some())
        {
            notes.push(format!(
                "Can't list {} here, so rows can't expand.",
                plural_label(&types[1])
            ));
        }

        self.list_column(t, cx)
            // Usage U3: column titles sort Nodes by name, CPU or memory.
            .when(self.page == Page::Nodes, |d| {
                d.child(
                    div()
                        .border_b_1()
                        .border_color(t.border)
                        .child(self.render_node_header(t, cx)),
                )
            })
            // Volumes V2: column titles sort by name or used %.
            .when(self.page == Page::Volumes, |d| {
                d.child(
                    div()
                        .border_b_1()
                        .border_color(t.border)
                        .child(self.render_volume_header(t, cx)),
                )
            })
            .when(self.page.is_picker(), |d| {
                d.child(
                    div()
                        .id("crd-back")
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .px(px(14.))
                        .py(px(8.))
                        .border_b_1()
                        .border_color(t.border)
                        .cursor_pointer()
                        .hover(|s| s.bg(t.hover))
                        .child(div().text_color(t.faint).child("←"))
                        .child(
                            div()
                                .flex_1()
                                .truncate()
                                .font_weight(FontWeight::MEDIUM)
                                .child(primary.kind.clone()),
                        )
                        .child(
                            div()
                                .text_size(px(11.))
                                .text_color(t.faint)
                                .child(primary.group.clone()),
                        )
                        .child({
                            let pin = primary.clone();
                            pin_star(t, ("crd-pin-open", 0), self.pinned_types().contains(&pin))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    cx.stop_propagation();
                                    this.toggle_pin(pin.clone(), cx)
                                }))
                        })
                        .on_click(cx.listener(|this, _, _, cx| this.set_custom_type(None, cx))),
                )
            })
            .children(notes.into_iter().map(|n| {
                ui::warn_line(t, 11., div().line_clamp(2).child(n))
                    .px(px(14.))
                    .py(px(6.))
                    .border_b_1()
                    .border_color(t.border)
            }))
            .child(body)
            .child(footer(
                t,
                format!("{parents} {}", count_label(&primary, parents)),
            ))
            .into_any_element()
    }

    fn render_row(
        &self,
        t: &Theme,
        i: usize,
        row: Row,
        multi_ns: bool,
        now: i64,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let key = row.obj.key();
        let active = self
            .browse_open
            .as_ref()
            .is_some_and(|o| o.res == row.res && o.key == key);
        let status = browse::row_status(&row.obj);
        let mut meta: Vec<String> = Vec::new();
        if multi_ns
            && !row.child
            && let Some(ns) = &row.obj.namespace
        {
            meta.push(ns.clone());
        }
        // V2: capacity and storage class.
        if row.obj.kind == "PersistentVolumeClaim" {
            let b = &row.obj.body;
            meta.extend(
                ["/status/capacity/storage", "/spec/storageClassName"]
                    .iter()
                    .filter_map(|p| b.pointer(p)?.as_str().map(String::from)),
            );
        }
        // B15: a Node's pool; its status sits under the name, beside the meta.
        let status_below = row.obj.kind == "Node";
        if let Some(pool) = status_below.then(|| browse::node_pool(&row.obj)).flatten() {
            meta.push(pool.to_string());
        }
        if row.obj.kind == "Pod" {
            let ps = browse::pod_status(&row.obj);
            meta.push(format!("{} ready", ps.ready));
            if ps.restarts > 0 {
                meta.push(format!("{} restarts", ps.restarts));
            }
        }
        if let Some(sched) = row
            .obj
            .body
            .pointer("/spec/schedule")
            .and_then(|v| v.as_str())
        {
            meta.push(sched.to_string());
        }
        // B10: how long a Job ran.
        if row.obj.kind == "Job"
            && let Some(d) = browse::job_duration(&row.obj, now)
        {
            meta.push(d.row_label());
        }
        if row.expandable {
            meta.push(match (row.kids, row.res.kind.as_str()) {
                (1, "CronJob") => "1 job".into(),
                (0, "PersistentVolumeClaim" | "Service") => "no pods".into(),
                (n, "CronJob") => format!("{n} jobs"),
                (1, _) => "1 pod".into(),
                (n, _) => format!("{n} pods"),
            });
        }
        if let Some(c) = row.obj.created {
            meta.push(age(c, now));
        }

        let (res, open_key, toggle_key) = (row.res.clone(), key.clone(), key);
        let expand = row.expandable && row.kids > 0;
        let is_child = row.child;
        let chevron = div()
            .id(("chevron", i))
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(px(18.))
            .rounded(px(4.))
            .text_size(px(10.))
            .text_color(t.faint)
            .when(row.kids > 0, |d| {
                d.cursor_pointer()
                    .hover(|s| s.bg(t.hover).text_color(t.text))
                    .child(if row.expanded { "▼" } else { "▶" })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.toggle_expanded(toggle_key.clone(), cx)
                    }))
            });

        div()
            .id(("browse-row", i))
            .w_full()
            .h(px(ROW_H))
            .flex()
            .items_center()
            .gap(px(8.))
            .pl(px(if row.child { 36. } else { 8. }))
            .pr(px(14.))
            .cursor_pointer()
            .border_l_2()
            .border_color(if active {
                t.accent
            } else {
                gpui::transparent_black().into()
            })
            .when(active, |d| d.bg(t.selected))
            .when(!active, |d| d.hover(|s| s.bg(t.hover)))
            .when(row.expandable, |d| d.child(chevron))
            .when(!row.expandable && !row.child, |d| d.pl(px(14.)))
            .when(row.child, |d| {
                d.child(ui::badge(short_kind(&row.obj.kind), t.muted, t.hover))
            })
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w(px(0.))
                    .gap(px(2.))
                    .child(
                        div()
                            .truncate()
                            .font_weight(FontWeight::MEDIUM)
                            .child(row.obj.name.clone()),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .min_w(px(0.))
                            .when(status_below && !status.text.is_empty(), |d| {
                                // B15: a coloured dot; the full status shows on hover.
                                d.child(
                                    div()
                                        .id(("row-status", i))
                                        .flex()
                                        .flex_none()
                                        .items_center()
                                        .justify_center()
                                        .size(px(12.))
                                        .tooltip(ui::tip_text(status.text.clone()))
                                        .child(
                                            div()
                                                .size(px(8.))
                                                .rounded_full()
                                                .bg(health_color(t, status.health)),
                                        ),
                                )
                            })
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(px(0.))
                                    .truncate()
                                    .text_size(px(11.))
                                    .text_color(t.faint)
                                    .child(meta.join(" · ")),
                            ),
                    ),
            )
            .when(!status_below, |d| d.child(status_chip(t, &status)))
            // U3, V2: usage sits last so it lines up under the column titles.
            .when(row.obj.kind == "PersistentVolumeClaim", |d| {
                d.child(self.claim_row_usage(t, &row.obj))
            })
            .children(
                (row.obj.kind == "Node")
                    .then(|| self.node_row_usage(t, &row.obj))
                    .flatten(),
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                // B3: opening a top-level row expands it and collapses the others;
                // a child row leaves its parent open. The chevron still toggles.
                if !is_child {
                    this.expanded.retain(|k| *k == open_key);
                    if expand {
                        this.expanded.insert(open_key.clone());
                    }
                }
                this.open_object(res.clone(), open_key.clone(), cx)
            }))
            .into_any_element()
    }

    /// B5: installed types, grouped by API group.
    fn render_type_list(&self, t: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let q = self.list_filter.read(cx).text().trim().to_string();
        let builtin = self.page == Page::BuiltIn;
        // B14: the Built-in list is fixed, so it's always "loaded".
        let fixed = CustomTypes::Loaded(Vec::new(), TypesSource::Crds);
        let state = if builtin {
            Some(&fixed)
        } else {
            self.state().map(|s| &s.custom_types)
        };
        let (types, source): (Vec<ResType>, Option<TypesSource>) = match state {
            Some(CustomTypes::Loaded(_, src)) => (self.custom_type_rows(cx), Some(*src)),
            _ => (Vec::new(), None),
        };
        let count = types.len();

        let body: AnyElement = match state {
            Some(CustomTypes::Failed(e)) => centered_note(t, "Couldn't load types", &e.message),
            Some(CustomTypes::Loaded(..)) if types.is_empty() => {
                if q.is_empty() {
                    centered_note(
                        t,
                        "No custom resources",
                        "This cluster has no CRDs you can see.",
                    )
                } else {
                    centered_note(t, "No matches", "No type or group contains that text.")
                }
            }
            Some(CustomTypes::Loaded(..)) => {
                let mut children: Vec<AnyElement> = Vec::new();
                let mut group: Option<&str> = None;
                for (i, r) in types.iter().enumerate() {
                    if group != Some(r.group.as_str()) {
                        group = Some(r.group.as_str());
                        children.push(
                            div()
                                .px(px(14.))
                                .pt(px(12.))
                                .pb(px(4.))
                                .child(ui::label(
                                    t,
                                    if r.group.is_empty() {
                                        "core".to_string()
                                    } else {
                                        r.group.clone()
                                    },
                                ))
                                .into_any_element(),
                        );
                    }
                    let target = r.clone();
                    let pin = r.clone();
                    let pinned = self.pinned_types().contains(r);
                    let cursor = self.type_cursor == Some(i);
                    children.push(
                        div()
                            .id(("crd-type", i))
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .px(px(14.))
                            .py(px(7.))
                            .cursor_pointer()
                            .when(cursor, |d| d.bg(t.selected))
                            .hover(|s| s.bg(t.hover))
                            .child(
                                div()
                                    .flex_1()
                                    .truncate()
                                    .font_weight(FontWeight::MEDIUM)
                                    .child(r.kind.clone()),
                            )
                            .child(div().text_size(px(11.)).text_color(t.faint).child(format!(
                                "{} · {}",
                                r.version,
                                if r.namespaced {
                                    "namespaced"
                                } else {
                                    "cluster"
                                }
                            )))
                            .child(pin_star(t, ("crd-pin", i), pinned).on_click(cx.listener(
                                move |this, _, _, cx| {
                                    cx.stop_propagation();
                                    this.toggle_pin(pin.clone(), cx)
                                },
                            )))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.set_custom_type(Some(target.clone()), cx)
                            }))
                            .into_any_element(),
                    );
                }
                let list = div()
                    .id("crd-types")
                    .flex()
                    .flex_col()
                    .flex_1()
                    .overflow_y_scroll()
                    .track_scroll(&self.types_scroll)
                    .children(children);
                self.scrollbars(t, "sb-types", &self.types_scroll, list, cx)
                    .into_any_element()
            }
            _ => centered_note(t, "Loading types…", "Reading installed CRDs."),
        };

        let foot = match source {
            Some(TypesSource::Discovery) => format!(
                "{count} type{} · from API discovery",
                if count == 1 { "" } else { "s" }
            ),
            _ => format!("{count} type{}", if count == 1 { "" } else { "s" }),
        };
        self.list_column(t, cx)
            .child(body)
            .child(footer(t, foot))
            .into_any_element()
    }

    /// B6: Summary and YAML tabs.
    fn render_browse_detail(
        &self,
        t: &Theme,
        obj: &Arc<RawObject>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let now = now_unix();
        let key = obj.key();
        let name = obj.name.clone();
        let tab = self.detail_tab;
        let is_pod = obj.kind == "Pod";
        let has_usage = has_usage_tab(&obj.kind);
        let has_commands = has_commands_tab(&obj.kind);
        let api_version = obj
            .body
            .get("apiVersion")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();

        // LU7: its last state stays readable, but nothing can be done to it.
        let deleted = self.deleted_open().is_some();
        let header = div()
            .flex()
            .flex_col()
            .gap(px(10.))
            .px(px(20.))
            .pt(px(18.))
            .border_b_1()
            .border_color(t.border)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .child(ui::badge(obj.kind.clone(), t.success, t.hover))
                    .child(
                        div()
                            .flex_shrink(1.)
                            .min_w(px(0.))
                            .text_size(px(17.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(self.selectable_label(
                                t,
                                ("detail-name", 0),
                                format!("name/{}/{key}", obj.kind),
                                obj.name.clone(),
                                cx,
                            )),
                    )
                    .child(
                        ui::icon_button(t, "copy-name", ui::Icon::Copy, "Copy name").on_click(
                            cx.listener(move |this, _, _, cx| {
                                this.copy_text("name".into(), name.clone(), cx)
                            }),
                        ),
                    )
                    // Logs L14.
                    .children(self.job_logs_button(t, obj, cx))
                    // Manage M12, M13 (Edit YAML is in the YAML tab); workload-actions WA1, WA4.
                    .children(
                        self.browse_open
                            .as_ref()
                            .filter(|_| !deleted)
                            .and_then(|o| {
                                self.header_actions(
                                    t,
                                    &o.res,
                                    obj.namespace.clone(),
                                    obj.name.clone(),
                                    Some(obj),
                                    false,
                                    cx,
                                )
                            }),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .text_size(px(12.))
                    .text_color(t.muted)
                    .when(deleted, |d| {
                        d.child(
                            div()
                                .id("detail-deleted")
                                .flex_none()
                                .tooltip(ui::tip(
                                    "No longer in the cluster. This is its last state.",
                                ))
                                .child(ui::badge("Deleted", t.danger, t.hover)),
                        )
                    })
                    .child({
                        let status = browse::row_status(obj);
                        let tip = status.text.clone();
                        div()
                            .id("detail-status")
                            .when(!tip.is_empty(), |d| d.tooltip(ui::tip_text(tip)))
                            .child(status_chip(t, &status))
                    })
                    .children(obj.namespace.clone().map(|ns| {
                        let field = format!("ns/{}/{key}", obj.kind);
                        self.selectable_label(t, ("detail-ns", 0), field, ns, cx)
                    }))
                    .children(obj.created.map(|c| {
                        let field = format!("age/{}/{key}", obj.kind);
                        let text = age(c, now);
                        self.selectable_label(t, ("detail-age", 0), field, text, cx)
                    }))
                    .child(
                        self.selectable_label(
                            t,
                            ("detail-api", 0),
                            format!("api/{}/{key}", obj.kind),
                            api_version,
                            cx,
                        )
                        .text_color(t.faint),
                    ),
            )
            // B6: the tabs sit on the header's bottom rule.
            .child(
                div()
                    .flex()
                    .h(px(32.))
                    .ml(px(-10.))
                    .child(
                        tab_button(t, "tab-summary", "Summary", tab == DetailTab::Summary)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.set_detail_tab(DetailTab::Summary, cx)
                            })),
                    )
                    .child(
                        tab_button(t, "tab-yaml", "YAML", tab == DetailTab::Yaml).on_click(
                            cx.listener(|this, _, _, cx| this.set_detail_tab(DetailTab::Yaml, cx)),
                        ),
                    )
                    .when(is_pod, |d| {
                        d.child(
                            tab_button(t, "tab-logs", "Logs", tab == DetailTab::Logs).on_click(
                                cx.listener(|this, _, _, cx| {
                                    this.set_detail_tab(DetailTab::Logs, cx)
                                }),
                            ),
                        )
                    })
                    .when(has_usage, |d| {
                        d.child(
                            tab_button(t, "tab-usage", "Usage", tab == DetailTab::Usage).on_click(
                                cx.listener(|this, _, _, cx| {
                                    this.set_detail_tab(DetailTab::Usage, cx)
                                }),
                            ),
                        )
                    })
                    .when(has_commands, |d| {
                        d.child(
                            tab_button(t, "tab-commands", "Commands", tab == DetailTab::Commands)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.set_detail_tab(DetailTab::Commands, cx)
                                })),
                        )
                    }),
            );

        // L1: logs fill the pane and scroll on their own.
        if tab == DetailTab::Logs && is_pod {
            return div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w(px(0.))
                .h_full()
                .child(header)
                .child(self.render_logs(t, obj, cx))
                .into_any_element();
        }

        let body: AnyElement = match tab {
            DetailTab::Usage if obj.kind == "Node" => self.render_node_usage(t, obj, cx),
            DetailTab::Usage if is_pod => self.render_pod_usage(t, obj),
            DetailTab::Commands if has_commands => self.render_commands(t, obj, cx),
            DetailTab::Summary | DetailTab::Logs | DetailTab::Usage | DetailTab::Commands => {
                self.render_summary(t, obj, &key, now, cx)
            }
            DetailTab::Yaml => {
                let (yaml, tokens) = self.yaml_for(obj);
                let colours = ui::yaml_highlights(t, &tokens);
                let copy = yaml.to_string();
                // B6: the whole YAML copies in one click.
                div()
                    .relative()
                    .px(px(20.))
                    .py(px(14.))
                    // The button comes last so it sits above the text and gets the cursor.
                    // R17: long lines scroll sideways, like ConfigMap values.
                    .child({
                        let field = format!("yaml/{}/{key}", obj.kind);
                        self.value_scroll.borrow_mut().retain(|k, _| *k == field);
                        let text = self.selectable_styled(
                            t,
                            ("yaml", 0),
                            field.clone(),
                            "YAML",
                            yaml.to_string(),
                            false,
                            &colours,
                            cx,
                        );
                        self.value_strip(t, field, text, cx)
                    })
                    .child(
                        div()
                            .id("copy-yaml-wrap")
                            .absolute()
                            .top(px(10.))
                            .right(px(14.))
                            .flex()
                            .gap(px(2.))
                            .occlude()
                            // Manage M4: edit in a modal, for some kinds only.
                            .children(
                                self.browse_open
                                    .as_ref()
                                    .filter(|o| o.res.yaml_editable() && !deleted)
                                    .map(|o| {
                                        let (res, ns, name) = (
                                            o.res.clone(),
                                            obj.namespace.clone(),
                                            obj.name.clone(),
                                        );
                                        ui::icon_button(
                                            t,
                                            "edit-yaml",
                                            ui::Icon::Pencil,
                                            "Edit YAML",
                                        )
                                        .on_click(
                                            cx.listener(move |this, _, w, cx| {
                                                this.start_yaml_edit(
                                                    res.clone(),
                                                    ns.clone(),
                                                    name.clone(),
                                                    w,
                                                    cx,
                                                )
                                            }),
                                        )
                                    }),
                            )
                            .child(
                                ui::icon_button(t, "copy-yaml", ui::Icon::Copy, "Copy YAML")
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.copy_text("YAML".into(), copy.clone(), cx)
                                    })),
                            ),
                    )
                    .into_any_element()
            }
        };

        let pane = div()
            .id(SharedString::from(format!(
                "browse-detail-{}-{key}",
                obj.kind
            )))
            .flex()
            .flex_col()
            .flex_1()
            .min_w(px(0.))
            .h_full()
            .overflow_y_scroll()
            .track_scroll(&self.detail_scroll)
            .child(header)
            .child(body);
        self.scrollbars(t, "sb-detail", &self.detail_scroll, pane, cx)
            .into_any_element()
    }

    fn render_summary(
        &self,
        t: &Theme,
        obj: &RawObject,
        key: &str,
        now: i64,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mut sum = browse::summary(obj, now);
        if obj.kind == "PersistentVolumeClaim" {
            sum.sections.insert(0, self.disk_section(obj));
        }
        let mut n = 0usize;
        let mut row = |this: &Self, label: String, value: String, cx: &mut Context<Self>| {
            n += 1;
            div()
                .flex()
                .items_start()
                .gap(px(12.))
                .py(px(5.))
                .child(
                    div()
                        .flex_none()
                        .w(px(150.))
                        .text_size(px(12.))
                        .text_color(t.muted)
                        .child(this.selectable_label(
                            t,
                            ("summary-label", n),
                            format!("summary-label/{}/{key}/{n}", obj.kind),
                            label.clone(),
                            cx,
                        )),
                )
                .child(div().flex_1().min_w(px(0.)).child(this.selectable(
                    t,
                    ("summary", n),
                    format!("summary/{}/{key}/{n}", obj.kind),
                    &label,
                    value,
                    false,
                    cx,
                )))
                .into_any_element()
        };

        let mut blocks: Vec<AnyElement> = Vec::new();
        let fields: Vec<AnyElement> = sum
            .fields
            .into_iter()
            .map(|(k, v)| row(self, k, v, cx))
            .collect();
        blocks.push(
            div()
                .flex()
                .flex_col()
                .px(px(20.))
                .py(px(12.))
                .children(fields)
                .into_any_element(),
        );
        // Set-image SI1: the open object's type, when its images can be changed.
        let image_res = self
            .browse_open
            .as_ref()
            .map(|o| o.res.clone())
            .filter(|r| {
                [
                    ResType::deployments(),
                    ResType::stateful_sets(),
                    ResType::cron_jobs(),
                ]
                .contains(r)
            });
        let deleted = self.deleted_open().is_some();
        for s in sum.sections {
            let images = s.title == "Images";
            let rows: Vec<AnyElement> = s
                .rows
                .into_iter()
                .enumerate()
                .map(|(i, (k, v))| {
                    match image_res.as_ref().filter(|res| {
                        // LU7, LU8: no new edit once it's deleted, but an open one stays.
                        images && (!deleted || self.editing_image(res, key, &k).is_some())
                    }) {
                        Some(res) => self.image_row(t, res, obj, key, i, k, v, &mut row, cx),
                        None => row(self, k, v, cx),
                    }
                })
                .collect();
            blocks.push(
                div()
                    .flex()
                    .flex_col()
                    .px(px(20.))
                    .py(px(12.))
                    .border_t_1()
                    .border_color(t.border)
                    .child(div().pb(px(4.)).child(ui::label(t, s.title.to_uppercase())))
                    .children(rows)
                    .into_any_element(),
            );
        }
        if obj.kind == "Service" {
            blocks.insert(1, self.selects_section(t, obj, cx));
        }
        // Diagnose DG1, DG3.
        blocks.extend(self.history_section(t, obj, now, &mut row, cx));
        blocks.extend(self.events_section(t, obj, now, &mut row, cx));
        // Rollout-watch RW3: first, while a watch is on.
        if let Some(r) = self.rollout_section(t, obj, cx) {
            blocks.insert(0, r);
        }
        div().flex().flex_col().children(blocks).into_any_element()
    }

    /// Set-image SI1–SI2: an IMAGES row with an Edit image action, or the open field.
    #[allow(clippy::too_many_arguments)]
    fn image_row(
        &self,
        t: &Theme,
        res: &ResType,
        obj: &RawObject,
        key: &str,
        i: usize,
        container: String,
        image: String,
        row: &mut impl FnMut(&Self, String, String, &mut Context<Self>) -> AnyElement,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if let Some(session) = self.editing_image(res, key, &container) {
            return div()
                .flex()
                .items_start()
                .gap(px(12.))
                .py(px(5.))
                .child(
                    div()
                        .flex_none()
                        .w(px(150.))
                        .pt(px(7.))
                        .text_size(px(12.))
                        .text_color(t.muted)
                        .child(container),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.))
                        .child(self.render_image_edit(t, session, cx)),
                )
                .into_any_element();
        }
        let target = EditTarget::Image {
            res: res.clone(),
            namespace: obj.namespace.clone().unwrap_or_default(),
            name: obj.name.clone(),
            container: container.clone(),
            current: image.clone(),
        };
        div()
            .flex()
            .items_start()
            .gap(px(4.))
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .child(row(self, container, image, cx)),
            )
            .child(div().pt(px(2.)).child(
                ui::icon_button(t, ("edit-image", i), ui::Icon::Pencil, "Edit image").on_click(
                    cx.listener(move |this, _, w, cx| this.start_image_edit(target.clone(), w, cx)),
                ),
            ))
            .into_any_element()
    }

    /// B11: the Pods a Service selects and the workloads that own them, as links.
    fn selects_section(&self, t: &Theme, svc: &RawObject, cx: &mut Context<Self>) -> AnyElement {
        let pods_list = self.list_state(&ResType::pods());
        let pods: Vec<Arc<RawObject>> = pods_list
            .map(|l| {
                let mut v: Vec<_> = l
                    .items
                    .iter()
                    .filter(|p| browse::selects(svc, p))
                    .cloned()
                    .collect();
                v.sort_by(|a, b| a.name.cmp(&b.name));
                v
            })
            .unwrap_or_default();
        let mut workloads: Vec<(ResType, String)> = Vec::new();
        for p in &pods {
            if let Some(w) = browse::pod_workload(p)
                && !workloads.contains(&w)
            {
                workloads.push(w);
            }
        }
        let has_selector = svc
            .body
            .pointer("/spec/selector")
            .and_then(|v| v.as_object())
            .is_some_and(|m| !m.is_empty());
        let note = if !has_selector {
            Some("No selector, so it selects no Pods.")
        } else if pods.is_empty() {
            Some(match pods_list {
                Some(l) if !l.loaded => "Loading Pods…",
                Some(l) if !l.no_access.is_empty() => "No access to Pods here.",
                _ => "No Pods match the selector.",
            })
        } else {
            None
        };

        let link = |id: (&'static str, usize), to: crate::app::Place| {
            div()
                .id(id)
                .flex()
                .items_center()
                .gap(px(6.))
                .px(px(8.))
                .py(px(3.))
                .rounded(px(6.))
                .border_1()
                .border_color(t.border_strong)
                .text_size(px(12.))
                .cursor_pointer()
                .hover(|s| s.bg(t.hover))
                .on_click(cx.listener(move |this, _, _, cx| this.follow(to.clone(), cx)))
        };
        let open = |res: &ResType, key: &str| {
            crate::app::Place::Browse(BrowseOpen {
                res: res.clone(),
                key: key.to_string(),
            })
        };
        let workload_links = workloads.iter().enumerate().map(|(i, (res, key))| {
            let name = key.rsplit('/').next().unwrap_or(key).to_string();
            let short = if res.kind == "Deployment" {
                "deploy"
            } else {
                "sts"
            };
            link(("selects-workload", i), open(res, key))
                .child(div().text_color(t.faint).child(short))
                .child(name)
        });
        let pod_links = pods.iter().enumerate().map(|(i, p)| {
            let status = browse::row_status(p);
            link(("selects-pod", i), open(&ResType::pods(), &p.key()))
                .child(
                    div()
                        .size(px(7.))
                        .rounded_full()
                        .flex_none()
                        .bg(health_color(t, status.health)),
                )
                .child(p.name.clone())
                .child(div().text_color(t.faint).child(status.text))
        });

        div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .px(px(20.))
            .py(px(12.))
            .border_t_1()
            .border_color(t.border)
            .child(ui::label(t, "SELECTS"))
            .children(note.map(|n| div().text_size(px(12.)).text_color(t.faint).child(n)))
            .when(!workloads.is_empty(), |d| {
                d.child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap(px(6.))
                        .children(workload_links),
                )
            })
            .when(!pods.is_empty(), |d| {
                d.child(div().flex().flex_wrap().gap(px(6.)).children(pod_links))
            })
            .into_any_element()
    }

    /// YAML is built once per object, not every frame.
    fn yaml_for(&self, obj: &Arc<RawObject>) -> (SharedString, YamlTokens) {
        let mut cache = self.yaml_cache.borrow_mut();
        if let Some((o, y, tokens)) = cache.as_ref()
            && Arc::ptr_eq(o, obj)
        {
            return (y.clone(), tokens.clone());
        }
        let y = SharedString::from(obj.yaml());
        let tokens: YamlTokens = Arc::new(kh_core::yaml_syntax::yaml_tokens(&y));
        *cache = Some((obj.clone(), y.clone(), tokens.clone()));
        (y, tokens)
    }
}

type YamlTokens = Arc<Vec<(std::ops::Range<usize>, kh_core::yaml_syntax::YamlToken)>>;
/// The YAML text and its syntax tokens for the open object.
pub(crate) type YamlCache = (Arc<RawObject>, SharedString, YamlTokens);

fn sort(items: &mut [Arc<RawObject>]) {
    items.sort_by(|a, b| (&a.namespace, &a.name).cmp(&(&b.namespace, &b.name)));
}

pub(crate) fn health_color(t: &Theme, h: Health) -> gpui::Rgba {
    match h {
        Health::Good => t.success,
        Health::Warn => t.warn,
        Health::Bad => t.danger,
        Health::Neutral => t.faint,
    }
}

pub(crate) fn status_chip(t: &Theme, s: &Status) -> Div {
    div()
        .flex()
        .flex_none()
        .items_center()
        .gap(px(6.))
        .max_w(px(150.))
        .text_size(px(11.))
        .text_color(if s.health == Health::Bad {
            t.danger
        } else {
            t.muted
        })
        .when(!s.text.is_empty(), |d| {
            d.child(
                div()
                    .flex_none()
                    .size(px(7.))
                    .rounded_full()
                    .bg(health_color(t, s.health)),
            )
            .child(div().truncate().child(s.text.clone()))
        })
}

/// B5a: the star that pins a custom resource type to the sidebar.
fn pin_star(t: &Theme, id: (&'static str, usize), pinned: bool) -> Stateful<Div> {
    let (icon, colour, tip) = if pinned {
        (ui::Icon::StarFilled, t.warn, "Unpin from sidebar")
    } else {
        (ui::Icon::Star, t.faint, "Pin to sidebar")
    };
    div()
        .id(id)
        .flex_none()
        .p(px(3.))
        .rounded(px(4.))
        .cursor_pointer()
        .hover(|s| s.bg(t.hover))
        .tooltip(ui::tip(tip))
        .child(
            gpui::svg()
                .path(icon.path())
                .size(px(14.))
                .text_color(colour),
        )
}

pub(crate) fn tab_button(
    t: &Theme,
    id: &'static str,
    label: &'static str,
    active: bool,
) -> Stateful<Div> {
    // An underline tab: it fills its row's height, the open one marked in accent.
    div()
        .id(id)
        .h_full()
        .px(px(10.))
        .flex()
        .items_center()
        .border_b_2()
        .text_size(px(12.))
        .font_weight(FontWeight::MEDIUM)
        .cursor_pointer()
        .when(active, |d| d.border_color(t.accent).text_color(t.text))
        .when(!active, |d| {
            d.border_color(t.accent.opacity(0.))
                .text_color(t.muted)
                .hover(|s| s.text_color(t.text).border_color(t.border_strong))
        })
        .child(label)
}

fn footer(t: &Theme, text: String) -> Div {
    div()
        .px(px(14.))
        .py(px(6.))
        .border_t_1()
        .border_color(t.border)
        .text_size(px(11.))
        .text_color(t.faint)
        .child(text)
}

fn ns_list(ns: &[String]) -> String {
    ns.iter()
        .map(|n| {
            if n == "*" {
                "all namespaces"
            } else {
                n.as_str()
            }
        })
        .collect::<Vec<_>>()
        .join(", ")
}

fn short_kind(kind: &str) -> &'static str {
    match kind {
        "Pod" => "pod",
        "Job" => "job",
        _ => "",
    }
}

pub(crate) fn plural_label(r: &ResType) -> String {
    match r.plural.as_str() {
        "statefulsets" => "StatefulSets".into(),
        "cronjobs" => "CronJobs".into(),
        _ => format!("{}s", r.kind),
    }
}

fn count_label(r: &ResType, n: usize) -> String {
    if n == 1 {
        r.kind.clone()
    } else {
        plural_label(r)
    }
}

/// What a Commands row's button runs.
#[derive(Clone)]
enum RowRun {
    /// Port forward P1.
    Forward { remote: u16, local: u16 },
    /// Exec X1: a shell in this container.
    Shell(String),
}
