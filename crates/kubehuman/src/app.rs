//! App state: contexts, snapshots, selection and actions.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use futures::StreamExt;
use gpui::{
    App, AppContext, Context, Entity, FocusHandle, Focusable, ScrollHandle, Subscription, Task,
    UniformListScrollHandle, Window, actions,
};
use kh_core::browse::ResType;
use kh_core::text::now_unix;
use kh_core::{
    Kind, NamespaceScope, Namespaces, ResourceRef, SearchIn, SearchQuery, SearchResults,
    SecretValue, Snapshot,
};
use kh_kube::{Backend, ErrorKind, FetchEvent, FetchRequest, KhError, KubeConfigs};

use crate::browse::{BrowseOpen, CustomTypes, DetailTab, ListState};
use crate::clipboard;
use crate::input::{InputEvent, TextInput};
use crate::settings::{Column, Settings};
use zeroize::Zeroizing;

actions!(
    kubehuman,
    [
        Refresh,
        OpenContextPicker,
        OpenNamespacePicker,
        ShowSearch,
        CopySelection,
        About,
        OpenSettings,
        Dismiss,
        GoBack,
        GoForward,
        Quit
    ]
);

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Page {
    Nodes,
    /// Usage U6.
    TopPods,
    Deployments,
    StatefulSets,
    CronJobs,
    /// Browse B1: Jobs no CronJob started.
    Jobs,
    ConfigMaps,
    Secrets,
    Search,
    Services,
    /// Volumes V1.
    Volumes,
    /// Browse B14: built-in kinds without a page of their own.
    BuiltIn,
    CustomResources,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Popover {
    Context,
    Namespace,
    /// Rarely changed options: auto-refresh, clipboard, layout.
    Settings,
    /// Keyboard spec K5.
    Shortcuts,
    /// Cluster-info spec C1.
    ClusterInfo,
    /// Cron-timeline spec T1.
    CronTimeline,
}

impl Popover {
    /// Sheets have no text field: Esc reaches the Dismiss binding on the root.
    pub fn is_sheet(self) -> bool {
        matches!(
            self,
            Self::Settings | Self::Shortcuts | Self::ClusterInfo | Self::CronTimeline
        )
    }
}

/// The resource shown in a detail pane, and which keys are revealed (R6).
pub struct Open {
    pub resource: ResourceRef,
    pub revealed: HashSet<String>,
    pub focus_key: Option<String>,
}

impl Open {
    pub fn new(resource: ResourceRef, focus_key: Option<String>) -> Self {
        Self {
            resource,
            revealed: HashSet::new(),
            focus_key,
        }
    }
}

/// What a detail pane shows: a snapshot resource (and its focused key), or a listed object.
#[derive(Clone, PartialEq, Eq)]
pub enum Place {
    Store(ResourceRef, Option<String>),
    Browse(BrowseOpen),
}

/// Detail panes reached by following links (R19), on one page.
#[derive(Default)]
pub struct LinkHistory {
    pub page: Option<Page>,
    pub back: Vec<Place>,
    pub forward: Vec<Place>,
}

/// Everything known about one context. Cached in memory (R15).
pub struct CtxState {
    pub snapshot: Snapshot,
    pub scope: NamespaceScope,
    pub loading: bool,
    pub complete: bool,
    pub error: Option<KhError>,
    pub warnings: Vec<KhError>,
    /// Spec concern 5: the user agreed to fetch secrets across all namespaces.
    pub secrets_all_ok: bool,
    /// R15: a refresh of a complete snapshot fills this and swaps it in when done,
    /// so the current data stays on screen.
    pub incoming: Option<Snapshot>,
    /// A refresh failed; the previous snapshot is still shown.
    pub refresh_failed: Option<KhError>,
    /// Unix seconds of the last fetch start, for auto-refresh.
    pub attempted_at: i64,
    /// Browse B7: lists loaded per kind.
    pub lists: HashMap<ResType, ListState>,
    pub custom_types: CustomTypes,
    /// Live updates: following the snapshot's kinds as they change.
    pub(crate) live: HashMap<ResType, crate::live::ListLive>,
    /// The scope `snapshot` was listed with, and the one of the fetch in flight.
    pub(crate) snapshot_scope: Option<NamespaceScope>,
    pending_scope: Option<NamespaceScope>,
    /// What the fetch in flight leaves as it is.
    pub(crate) kept: Kept,
    /// LU5: when this page's snapshot kinds were last known current.
    pub(crate) live_at: Option<(Page, i64)>,
}

/// The part of a snapshot a partial fetch leaves out and keeps.
#[derive(Default)]
pub struct Kept {
    pub kinds: Vec<ResType>,
    pub secrets: bool,
}

/// What a refresh loads.
#[derive(Clone, PartialEq, Eq)]
pub(crate) enum Reload {
    All,
    /// Auto-refresh: what isn't live (LU12).
    Auto,
    /// Snapshot kinds whose watch lost its history, and nothing else.
    Only(Vec<ResType>),
}

impl CtxState {
    pub fn secrets_skipped(&self) -> bool {
        self.scope.is_all() && !self.secrets_all_ok
    }
}

/// Selected text inside one value (R17). Byte offsets into `text`.
pub struct TextSelection {
    pub field: String,
    pub key: String,
    pub text: Zeroizing<String>,
    pub secret: bool,
    pub anchor: usize,
    pub head: usize,
    pub dragging: bool,
}

impl TextSelection {
    pub fn range(&self) -> std::ops::Range<usize> {
        self.anchor.min(self.head)..self.anchor.max(self.head)
    }
}

pub struct Toast {
    pub text: String,
    /// A failure: shown with the alert mark instead of a tick.
    pub warn: bool,
    seq: u64,
}

pub struct KubeHuman {
    pub(crate) focus: FocusHandle,
    pub(crate) backend: Rc<Backend>,
    pub(crate) configs: Option<KubeConfigs>,
    pub(crate) load_error: Option<KhError>,
    pub(crate) settings: Settings,
    pub(crate) context: Option<String>,
    /// kubectl-context K1: `kubectl`'s current context, polled (K3).
    pub(crate) kubectl_context: Option<String>,
    pub(crate) generation: u64,
    pub(crate) states: HashMap<String, CtxState>,
    pub(crate) page: Page,

    // Browse pages.
    pub(crate) list_seq: u64,
    pub(crate) browse_open: Option<BrowseOpen>,
    /// LU7: the open object's last state, once the cluster has deleted it.
    pub(crate) deleted: Option<(ResType, Arc<kh_core::browse::RawObject>)>,
    /// The same for a ConfigMap or a workload from the snapshot.
    pub(crate) deleted_stored: Option<crate::live::Stored>,
    /// Live changes the search results don't show yet.
    pub(crate) search_due: bool,
    /// Wall clock of the last tick, to notice the Mac slept (LU10).
    pub(crate) last_tick: i64,
    pub(crate) expanded: HashSet<String>,
    /// R11a: Used by lists shown in full, keyed by where they're shown and whose.
    pub(crate) used_by_open: HashSet<String>,
    pub(crate) custom_type: Option<ResType>,
    pub(crate) detail_tab: DetailTab,
    pub(crate) yaml_cache: RefCell<Option<crate::browse::YamlCache>>,

    pub(crate) list_filter: Entity<TextInput>,
    pub(crate) store_open: Option<Open>,
    pub(crate) list_scroll: UniformListScrollHandle,

    pub(crate) search_input: Entity<TextInput>,
    pub(crate) include_secret_values: bool,
    pub(crate) search_in: SearchIn,
    /// Where Esc in the search field goes back to.
    page_before_search: Page,
    pub(crate) results: Arc<SearchResults>,
    pub(crate) results_for: String,
    search_running: bool,
    search_pending: bool,
    search_task: Option<Task<()>>,
    pub(crate) search_open: Option<Open>,
    pub(crate) links: LinkHistory,

    // Pod logs (logs spec): in memory only, for the open Pod.
    pub(crate) logs: Option<crate::logs::LogView>,
    pub(crate) log_filter: Entity<TextInput>,
    pub(crate) log_scroll: UniformListScrollHandle,
    pub(crate) log_seq: u64,

    // Port forwards (port-forward spec): stopped when dropped (P10).
    pub(crate) forwards: Vec<crate::forward::Forward>,
    pub(crate) forward_seq: u64,

    // Shells (exec spec): ended when dropped (X10).
    pub(crate) shells: Vec<crate::shell::Shell>,
    pub(crate) shell_seq: u64,
    /// X4: the shell whose sheet is shown.
    pub(crate) shown_shell: Option<u64>,
    /// The Sessions panel was hidden from the top bar.
    pub(crate) sessions_hidden: bool,
    /// Rollout watches (rollout-watch spec RW1).
    pub(crate) rollouts: Vec<crate::rollout::Rollout>,

    // Resource usage (usage spec).
    pub(crate) node_pods: Option<crate::usage::NodePods>,
    pub(crate) node_sort: Option<kh_core::usage::SortBy>,
    pub(crate) usage_sort: kh_core::usage::SortBy,

    // Volumes (volumes spec).
    pub(crate) volume_stats: Option<crate::volumes::VolumeStats>,
    pub(crate) volume_sort_used: bool,

    // CronJob timeline (cron-timeline spec).
    pub(crate) cron_timeline: crate::cron_timeline::CronTimeline,

    pub(crate) detail_scroll: ScrollHandle,
    /// R17: sideways scroll of each value in the open detail, by field id.
    pub(crate) value_scroll: RefCell<HashMap<String, ScrollHandle>>,
    pub(crate) nav_scroll: ScrollHandle,
    pub(crate) thumb_drag: Option<crate::scrollbar::ThumbDrag>,
    /// A press on the empty top bar: the next drag moves the window.
    pub(crate) moving_window: bool,
    pub(crate) settings_scroll: ScrollHandle,
    pub(crate) selection: Option<TextSelection>,
    /// Keyboard K1: the pane when the root view has focus (sidebar or detail).
    pub(crate) pane: crate::nav::Pane,
    /// Keyboard K2: the highlighted type while picking a custom resource type.
    pub(crate) type_cursor: Option<usize>,
    pub(crate) types_scroll: ScrollHandle,
    pub(crate) results_scroll: ScrollHandle,
    pub(crate) server_version: Option<crate::info::VersionState>,

    pub(crate) popover: Option<Popover>,
    /// A column edge being dragged: which, pointer x and width at the start.
    pub(crate) resizing: Option<(Column, f32, f32)>,
    pub(crate) picker_input: Entity<TextInput>,
    pub(crate) picker_index: usize,
    scope_before: Option<NamespaceScope>,

    /// Settings → Reset settings was clicked once and waits for a second click.
    pub(crate) confirm_reset: bool,
    /// Manage M4, M8: the open editor.
    pub(crate) edit: Option<crate::manage::EditSession>,
    pub(crate) toast: Option<Toast>,
    toast_seq: u64,
    fetch_task: Option<Task<()>>,
    _ticker: Task<()>,
    _kubectl_watch: Task<()>,
    _subs: Vec<Subscription>,
}

impl KubeHuman {
    pub fn new(backend: Rc<Backend>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let list_filter = cx.new(|cx| TextInput::new("Filter secrets", cx));
        let search_input = cx.new(|cx| TextInput::new("Search names, config or IP", cx));
        let picker_input = cx.new(|cx| TextInput::new("Filter", cx));
        let log_filter = cx.new(|cx| TextInput::new("Filter lines", cx));

        let subs = vec![
            cx.subscribe_in(&list_filter, window, |this, _, ev: &InputEvent, w, cx| {
                match ev {
                    InputEvent::Changed => {
                        this.type_cursor = None;
                        this.list_scroll
                            .scroll_to_item(0, gpui::ScrollStrategy::Top);
                        cx.notify();
                    }
                    // Keyboard K2: the list's keys arrive through its filter field.
                    InputEvent::Up => this.move_selection(-1, cx),
                    InputEvent::Down => this.move_selection(1, cx),
                    InputEvent::Confirm => this.list_enter(w, cx),
                    InputEvent::Cancel => this.list_escape(cx),
                }
            }),
            cx.subscribe_in(&search_input, window, Self::on_search_event),
            cx.subscribe_in(&picker_input, window, Self::on_picker_event),
            cx.subscribe(&log_filter, |this, input, ev: &InputEvent, cx| {
                if *ev == InputEvent::Changed {
                    let text = input.read(cx).text().to_string();
                    this.on_log_filter(text, cx);
                }
            }),
        ];

        // R15: auto-refresh at the chosen interval.
        let ticker = cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(1)).await;
                if this
                    .update(cx, |this, cx| {
                        // Rollout-watch RW2: every second, even while a popover is open.
                        this.rollout_tick(cx);
                        this.live_tick(cx);
                        this.auto_refresh_tick(cx)
                    })
                    .is_err()
                {
                    break;
                }
            }
        });

        // kubectl-context K3: re-read kubectl's context off the UI thread.
        let kubectl_watch = cx.spawn(async move |this, cx| {
            loop {
                let current = cx
                    .background_executor()
                    .spawn(async { kh_kube::kubectl_context() })
                    .await;
                let alive = this.update(cx, |this, cx| {
                    if this.kubectl_context != current {
                        this.kubectl_context = current;
                        cx.notify();
                    }
                });
                if alive.is_err() {
                    break;
                }
                cx.background_executor().timer(Duration::from_secs(3)).await;
            }
        });

        let (configs, load_error) = match kh_kube::load_kubeconfig() {
            Ok(c) => (Some(c), None),
            Err(e) => (None, Some(e)),
        };

        let mut this = Self {
            focus: cx.focus_handle(),
            backend,
            context: None,
            kubectl_context: None,
            configs,
            load_error,
            settings: Settings::load(),
            generation: 0,
            states: HashMap::new(),
            page: Page::ConfigMaps,
            list_seq: 0,
            browse_open: None,
            deleted: None,
            deleted_stored: None,
            search_due: false,
            last_tick: now_unix(),
            expanded: HashSet::new(),
            used_by_open: HashSet::new(),
            custom_type: None,
            detail_tab: DetailTab::Summary,
            yaml_cache: RefCell::new(None),
            list_filter,
            store_open: None,
            list_scroll: UniformListScrollHandle::new(),
            search_input,
            include_secret_values: false,
            search_in: SearchIn::All,
            page_before_search: Page::ConfigMaps,
            results: Arc::new(SearchResults::default()),
            results_for: String::new(),
            search_running: false,
            search_pending: false,
            search_task: None,
            search_open: None,
            links: LinkHistory::default(),
            logs: None,
            log_filter,
            log_scroll: UniformListScrollHandle::new(),
            log_seq: 0,
            forwards: Vec::new(),
            forward_seq: 0,
            shells: Vec::new(),
            shell_seq: 0,
            shown_shell: None,
            sessions_hidden: false,
            rollouts: Vec::new(),
            node_pods: None,
            node_sort: None,
            usage_sort: Default::default(),
            volume_stats: None,
            volume_sort_used: true,
            cron_timeline: Default::default(),
            detail_scroll: ScrollHandle::new(),
            value_scroll: RefCell::default(),
            nav_scroll: ScrollHandle::new(),
            thumb_drag: None,
            moving_window: false,
            settings_scroll: ScrollHandle::new(),
            selection: None,
            pane: crate::nav::Pane::List,
            type_cursor: None,
            types_scroll: ScrollHandle::new(),
            results_scroll: ScrollHandle::new(),
            server_version: None,
            popover: None,
            resizing: None,
            picker_input,
            picker_index: 0,
            scope_before: None,
            confirm_reset: false,
            edit: None,
            toast: None,
            toast_seq: 0,
            fetch_task: None,
            _ticker: ticker,
            _kubectl_watch: kubectl_watch,
            _subs: subs,
        };
        // R1: start on current-context.
        if let Some(current) = this.configs.as_ref().and_then(|c| c.current.clone()) {
            this.set_context(current, window, cx);
        }
        this
    }

    // ---------- context & fetching ----------

    pub fn state(&self) -> Option<&CtxState> {
        self.context.as_ref().and_then(|c| self.states.get(c))
    }

    pub(crate) fn state_mut(&mut self) -> Option<&mut CtxState> {
        let c = self.context.clone()?;
        self.states.get_mut(&c)
    }

    pub fn snapshot(&self) -> Option<&Snapshot> {
        self.state().map(|s| &s.snapshot)
    }

    pub fn set_context(&mut self, name: String, window: &mut Window, cx: &mut Context<Self>) {
        self.popover = None;
        if self.context.as_ref() == Some(&name) {
            return;
        }
        // Manage M3: an editor belongs to its context.
        self.edit = None;
        // Rollout-watch RW4.
        self.rollouts.clear();
        // Leaving a context drops any in-flight fetch; it's re-fetched when we come back.
        self.fetch_task = None;
        self.stop_lists();
        if let Some(prev) = self.state_mut()
            && prev.loading
        {
            prev.loading = false;
            // A refresh in progress leaves the previous complete snapshot in place.
            if prev.incoming.take().is_none() {
                prev.complete = false;
            }
        }
        // R6: values re-mask when leaving a secret.
        self.selection = None;
        self.store_open = None;
        self.search_open = None;
        self.browse_open = None;
        self.deleted = None;
        self.deleted_stored = None;
        self.links = LinkHistory::default();
        self.expanded.clear();
        self.custom_type = None;
        self.context = Some(name.clone());
        self.sync_open(cx);
        if !self.states.contains_key(&name) {
            let default_ns = self
                .configs
                .as_ref()
                .and_then(|c| c.contexts.iter().find(|x| x.name == name))
                .and_then(|x| x.namespace.clone());
            let scope = self
                .settings
                .scopes
                .get(&name)
                .cloned()
                .unwrap_or_else(|| NamespaceScope::for_context(default_ns.as_deref()));
            self.states.insert(
                name,
                CtxState {
                    snapshot: Snapshot::default(),
                    scope,
                    loading: false,
                    complete: false,
                    error: None,
                    warnings: Vec::new(),
                    secrets_all_ok: false,
                    incoming: None,
                    refresh_failed: None,
                    attempted_at: 0,
                    lists: HashMap::new(),
                    custom_types: CustomTypes::NotLoaded,
                    live: HashMap::new(),
                    snapshot_scope: None,
                    pending_scope: None,
                    kept: Kept::default(),
                    live_at: None,
                },
            );
        }
        if self.state().is_some_and(|s| !s.complete) {
            self.refresh(cx);
        } else {
            self.run_search(cx);
            self.ensure_visible(cx);
        }
        self.focus_pane(crate::nav::Pane::List, window, cx);
        cx.notify();
    }

    /// R15: re-fetch the current context.
    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        // LU9: a list the user may not watch gets another try.
        if let Some(st) = self.state_mut() {
            st.lists.values_mut().for_each(|l| l.live.unblock());
            st.live.values_mut().for_each(|l| l.unblock());
        }
        self.refresh_with(Reload::All, cx);
    }

    pub(crate) fn refresh_with(&mut self, what: Reload, cx: &mut Context<Self>) {
        let (Some(ctx), Some(configs)) = (self.context.clone(), self.configs.clone()) else {
            return;
        };
        self.generation += 1;
        let generation = self.generation;
        let keep = self
            .state()
            .is_some_and(|s| s.complete && s.error.is_none());
        if !keep {
            self.selection = None;
        }
        let Some(st) = self.state_mut() else { return };
        let only = matches!(what, Reload::Only(_));
        let kept = match &what {
            _ if !keep => Kept::default(),
            Reload::All => Kept::default(),
            Reload::Auto => Kept {
                kinds: st.live_kinds(),
                secrets: false,
            },
            // LU2: Secrets aren't read again just because another kind has to be.
            Reload::Only(kinds) => Kept {
                kinds: crate::live::stored_types(Page::Search)
                    .into_iter()
                    .filter(|r| !kinds.contains(r))
                    .collect(),
                secrets: true,
            },
        };
        let include_secrets = !st.secrets_skipped() && !kept.secrets;
        for r in crate::live::stored_types(Page::Search) {
            if !kept.kinds.contains(&r) {
                st.live.entry(r).or_default().reload(keep);
            }
        }
        let fresh = Snapshot {
            namespaces: st.snapshot.namespaces.clone(),
            ..Default::default()
        };
        if keep {
            st.incoming = Some(fresh);
        } else {
            st.incoming = None;
            st.snapshot = fresh;
            st.complete = false;
        }
        st.loading = true;
        st.error = None;
        st.refresh_failed = None;
        if !only {
            st.attempted_at = now_unix();
            st.warnings.clear();
        }
        st.pending_scope = Some(st.scope.clone());
        let req = FetchRequest {
            context: ctx,
            scope: st.scope.clone(),
            include_secrets,
            skip: kept.kinds.clone(),
        };
        st.kept = kept;
        let mut rx = self.backend.fetch(&configs, req);
        self.fetch_task = Some(cx.spawn(async move |this, cx| {
            while let Some(ev) = rx.next().await {
                if this
                    .update(cx, |this, cx| this.apply(generation, ev, cx))
                    .is_err()
                {
                    break;
                }
            }
        }));
        self.run_search(cx);
        if !only {
            self.refresh_visible(what == Reload::Auto, cx);
        }
        cx.notify();
    }

    /// Something is loading: the snapshot, the visible page, or any built-in kind (B12).
    pub fn is_refreshing(&self) -> bool {
        self.state().is_some_and(|s| s.loading)
            || self
                .browse_status()
                .is_some_and(|b| b.updating || b.first_load.is_some())
            || self.refresh_all_loading()
    }

    /// Auto-refresh: the visible page only. Ignored while a refresh runs.
    pub fn request_refresh(&mut self, cx: &mut Context<Self>) {
        if !self.is_refreshing() {
            self.refresh_with(Reload::Auto, cx);
        }
    }

    /// The Refresh icon and ⌘R: every built-in kind (B12). Ignored while a refresh runs.
    pub fn request_refresh_all(&mut self, cx: &mut Context<Self>) {
        if !self.is_refreshing() {
            self.refresh_all(cx);
        }
    }

    /// `at` is the pointer's x, or its y for a vertical edge.
    pub fn start_resize(&mut self, col: Column, at: f32) {
        self.resizing = Some((col, at, self.settings.columns.get(col)));
    }

    pub fn drag_resize(&mut self, at: gpui::Point<gpui::Pixels>, cx: &mut Context<Self>) {
        if let Some((col, from, w0)) = self.resizing {
            let moved = if col.vertical() {
                f32::from(at.y) - from
            } else {
                f32::from(at.x) - from
            };
            let w = if col.grows_back() {
                w0 - moved
            } else {
                w0 + moved
            };
            self.settings.columns.set(col, w);
            cx.notify();
        }
    }

    pub fn end_resize(&mut self) {
        if self.resizing.take().is_some() {
            self.settings.save();
        }
    }

    fn auto_refresh_tick(&mut self, cx: &mut Context<Self>) {
        let every = self.settings.refresh_secs;
        if every == 0 || self.popover.is_some() {
            return;
        }
        let due = self
            .state()
            .is_some_and(|s| now_unix() - s.attempted_at >= every as i64);
        if due {
            self.request_refresh(cx);
        }
    }

    pub fn set_refresh_interval(&mut self, secs: u64, cx: &mut Context<Self>) {
        self.settings.refresh_secs = secs;
        self.settings.save();
        cx.notify();
    }

    /// LU4.
    pub fn toggle_live(&mut self, cx: &mut Context<Self>) {
        self.settings.live_off = !self.settings.live_off;
        self.settings.save();
        self.sync_live(cx);
        cx.notify();
    }

    pub fn reset_columns(&mut self, cx: &mut Context<Self>) {
        self.settings.columns = Default::default();
        self.settings.save();
        cx.notify();
    }

    pub fn set_keep_running(&mut self, on: bool, cx: &mut Context<Self>) {
        self.settings.keep_running = on;
        self.settings.save();
        cx.notify();
    }

    /// Spec Settings → Clear cache: swaps in a fresh view (its own kubeconfig read,
    /// no data, no tasks) on the same context. The old view's work stops as it drops.
    pub fn clear_cache(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.rebuild("Cache cleared", window, cx);
    }

    /// Spec Settings → Reset settings: the first click asks, the second resets.
    pub fn reset_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.confirm_reset {
            self.confirm_reset = true;
            cx.notify();
            return;
        }
        Settings::delete();
        self.rebuild("Settings reset", window, cx);
    }

    fn rebuild(&mut self, done: &'static str, window: &mut Window, cx: &mut Context<Self>) {
        self.backend.clear_clients();
        let backend = self.backend.clone();
        let context = self.context.clone();
        window.defer(cx, move |window, cx| {
            let view = window.replace_root(cx, |window, cx| KubeHuman::new(backend, window, cx));
            view.update(cx, |v, cx| {
                let known = v.configs.as_ref().is_some_and(|c| {
                    context
                        .as_ref()
                        .is_some_and(|n| c.contexts.iter().any(|x| &x.name == n))
                });
                if known && let Some(ctx) = context {
                    v.set_context(ctx, window, cx);
                }
                v.show_toast(done.to_string(), cx);
            });
        });
    }

    /// Results from an older request (or another context) are dropped.
    fn apply(&mut self, generation: u64, ev: FetchEvent, cx: &mut Context<Self>) {
        if generation != self.generation {
            return;
        }
        // LU7: the open object may be gone from what this fetch brings.
        let open = self.open_stored();
        let Some(st) = self.state_mut() else { return };
        // First loads stream in (R12); refreshes fill `incoming` and swap when done (R15).
        let streaming = st.incoming.is_none();
        let target = match st.incoming.as_mut() {
            Some(s) => s,
            None => &mut st.snapshot,
        };
        let mut data_changed = false;
        let mut done = None;
        match ev {
            FetchEvent::Namespaces(n) => target.namespaces = n,
            FetchEvent::Secrets(v) => {
                target.add_secrets(v);
                data_changed = streaming;
            }
            FetchEvent::ConfigMaps(v) => {
                target.add_config_maps(v);
                data_changed = streaming;
            }
            FetchEvent::Workloads(v) => {
                target.add_workloads(v);
                data_changed = streaming;
            }
            FetchEvent::Ips(v) => {
                target.add_ips(v);
                data_changed = streaming;
            }
            FetchEvent::Listed(res, cursor) => {
                st.live.entry(res).or_default().listed(cursor);
                return;
            }
            FetchEvent::NoAccess { namespace, what } => target.mark_no_access(namespace, what),
            FetchEvent::Warning(w) => {
                if !st.warnings.contains(&w) {
                    st.warnings.push(w)
                }
            }
            FetchEvent::Failed(e) => {
                if streaming {
                    st.error = Some(e);
                } else {
                    st.refresh_failed = Some(e);
                }
            }
            FetchEvent::Done => {
                st.loading = false;
                let kept = std::mem::take(&mut st.kept);
                let ok = st.refresh_failed.is_none() && st.error.is_none();
                for (r, l) in st.live.iter_mut() {
                    if !kept.kinds.contains(r) {
                        l.loaded(ok);
                    }
                }
                let same_scope = st.snapshot_scope == st.pending_scope;
                if let Some(mut next) = st.incoming.take() {
                    if ok {
                        next.carry(&st.snapshot, &kept.kinds, kept.secrets);
                        // The time also covers Secrets, so it stays if they weren't read.
                        next.fetched_at = if kept.secrets {
                            st.snapshot.fetched_at
                        } else {
                            Some(now_unix())
                        };
                        // An incomplete list, or one of another scope, can't tell.
                        let sure = same_scope && st.warnings.is_empty();
                        done = Some(sure && next.no_access.is_empty());
                        st.snapshot = next;
                    }
                } else {
                    st.complete = st.error.is_none();
                    if st.complete {
                        st.snapshot.fetched_at = Some(now_unix());
                    }
                }
                if ok {
                    st.snapshot_scope = st.pending_scope.take();
                }
                data_changed = true;
            }
        }
        if let Some(sure) = done {
            self.note_stored(open.filter(|_| sure));
        }
        if data_changed {
            self.run_search(cx);
        }
        self.sync_live(cx);
        cx.notify();
    }

    // ---------- namespace scope (R13, R14) ----------

    pub fn set_scope(&mut self, scope: NamespaceScope, cx: &mut Context<Self>) {
        if let Some(st) = self.state_mut() {
            st.scope = scope;
        }
        cx.notify();
    }

    pub fn toggle_namespace(&mut self, ns: &str, cx: &mut Context<Self>) {
        if let Some(st) = self.state_mut() {
            st.scope.toggle(ns);
        }
        cx.notify();
    }

    pub fn allow_all_secrets(&mut self, cx: &mut Context<Self>) {
        if let Some(st) = self.state_mut() {
            st.secrets_all_ok = true;
        }
        self.refresh(cx);
    }

    // ---------- popovers ----------

    pub fn open_popover(&mut self, p: Popover, window: &mut Window, cx: &mut Context<Self>) {
        if self.popover == Some(p) {
            self.close_popover(window, cx);
            return;
        }
        self.close_popover(window, cx);
        // Manage M3: another popover closes the editor.
        if self.edit.as_ref().is_some_and(|e| !e.saving) {
            self.edit = None;
        }
        if self.context.is_none() && p == Popover::Namespace {
            return;
        }
        self.popover = Some(p);
        self.picker_index = 0;
        if p == Popover::ClusterInfo {
            self.load_server_version(cx);
        }
        if p == Popover::Settings {
            self.settings_scroll
                .set_offset(gpui::point(gpui::px(0.), gpui::px(0.)));
        }
        if p.is_sheet() {
            // Esc reaches the Dismiss binding, not a focused text field.
            window.focus(&self.focus, cx);
            cx.notify();
            return;
        }
        self.scope_before = self.state().map(|s| s.scope.clone());
        let placeholder = match p {
            Popover::Context => "Switch context…",
            Popover::Namespace => match self.snapshot().map(|s| &s.namespaces) {
                Some(Namespaces::Forbidden) => "Type a namespace and press Enter",
                _ => "Filter namespaces…",
            },
            _ => "",
        };
        self.picker_input.update(cx, |i, cx| {
            i.set_placeholder(placeholder);
            i.set_text("", cx);
        });
        window.focus(&self.picker_input.focus_handle(cx), cx);
        cx.notify();
    }

    pub fn close_popover(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(p) = self.popover.take() else { return };
        self.confirm_reset = false;
        if p == Popover::Namespace {
            let before = self.scope_before.take();
            let ctx = self.context.clone();
            if let (Some(ctx), Some(st)) = (ctx, self.state())
                && before.as_ref() != Some(&st.scope)
            {
                self.settings.scopes.insert(ctx, st.scope.clone());
                self.settings.save();
                self.store_open = None;
                self.search_open = None;
                self.refresh(cx);
            }
        }
        self.focus_pane(crate::nav::Pane::List, window, cx);
        cx.notify();
    }

    /// Context names matching the picker filter.
    pub fn context_matches(&self, cx: &App) -> Vec<kh_kube::ContextInfo> {
        let q = self.picker_input.read(cx).text().to_lowercase();
        self.configs
            .as_ref()
            .map(|c| {
                c.contexts
                    .iter()
                    .filter(|x| q.is_empty() || x.name.to_lowercase().contains(&q))
                    .cloned()
                    .collect()
            })
            .unwrap_or_default()
    }

    /// Namespaces shown in the picker: known ones plus any already selected.
    pub fn namespace_matches(&self, cx: &App) -> Vec<String> {
        let q = self.picker_input.read(cx).text().trim().to_lowercase();
        let Some(st) = self.state() else {
            return Vec::new();
        };
        let mut all: Vec<String> = match &st.snapshot.namespaces {
            Namespaces::Known(n) => n.clone(),
            _ => Vec::new(),
        };
        for ns in st.scope.namespaces() {
            if !all.contains(&ns) {
                all.push(ns);
            }
        }
        all.sort();
        all.into_iter()
            .filter(|n| q.is_empty() || n.to_lowercase().contains(&q))
            .collect()
    }

    fn on_picker_event(
        &mut self,
        _input: &Entity<TextInput>,
        ev: &InputEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(p) = self.popover else { return };
        let count = match p {
            Popover::Context => self.context_matches(cx).len(),
            Popover::Namespace => self.namespace_matches(cx).len(),
            _ => return,
        };
        match ev {
            InputEvent::Changed => self.picker_index = 0,
            InputEvent::Up => self.picker_index = self.picker_index.saturating_sub(1),
            InputEvent::Down => {
                self.picker_index = (self.picker_index + 1).min(count.saturating_sub(1))
            }
            InputEvent::Cancel => self.close_popover(window, cx),
            InputEvent::Confirm => match p {
                Popover::Context => {
                    if let Some(c) = self.context_matches(cx).get(self.picker_index) {
                        self.pick_context(c.name.clone(), window, cx);
                    }
                }
                Popover::Namespace => {
                    let typed = self.picker_input.read(cx).text().trim().to_string();
                    let matches = self.namespace_matches(cx);
                    // R14: when listing is forbidden, Enter adds the typed name.
                    let target = if matches.contains(&typed) || matches.is_empty() {
                        typed
                    } else {
                        matches.get(self.picker_index).cloned().unwrap_or(typed)
                    };
                    if is_dns_label(&target) {
                        self.toggle_namespace(&target, cx);
                        self.picker_input.update(cx, |i, cx| i.set_text("", cx));
                    }
                }
                _ => {}
            },
        }
        cx.notify();
    }

    // ---------- pages, selection ----------

    pub fn show_page(&mut self, page: Page, window: &mut Window, cx: &mut Context<Self>) {
        // Exec X9: picking a page hides a shown shell; it keeps running.
        self.hide_shell(window, cx);
        if self.page != page {
            if page == Page::Search {
                self.page_before_search = self.page;
            }
            // R6: leaving the page re-masks its values.
            self.selection = None;
            self.store_open = None;
            self.search_open = None;
            self.browse_open = None;
            self.links = LinkHistory::default();
            self.expanded.clear();
            self.custom_type = None;
            // Built-in and Custom resources share the type cursor and scroll.
            self.type_cursor = None;
            self.types_scroll
                .set_offset(gpui::point(gpui::px(0.), gpui::px(0.)));
            self.page = page;
            self.sync_open(cx);
            let placeholder = match page {
                Page::Secrets => "Filter secrets",
                Page::ConfigMaps => "Filter ConfigMaps",
                Page::CustomResources | Page::BuiltIn => "Filter types",
                Page::TopPods => "Filter pods",
                Page::Volumes => "Filter volumes",
                _ => "Filter by name",
            };
            self.list_filter.update(cx, |i, cx| {
                i.set_placeholder(placeholder);
                i.set_text("", cx);
            });
            self.list_scroll
                .scroll_to_item(0, gpui::ScrollStrategy::Top);
        }
        match page {
            Page::Search => window.focus(&self.search_input.focus_handle(cx), cx),
            _ => window.focus(&self.list_filter.focus_handle(cx), cx),
        }
        self.ensure_visible(cx);
        cx.notify();
    }

    /// Opens a resource picked from a list: starts a new link history (R19).
    pub fn open_resource(&mut self, r: ResourceRef, key: Option<String>, cx: &mut Context<Self>) {
        self.links = LinkHistory::default();
        self.show_resource(r, key, cx);
    }

    /// R19: opens a resource linked from the detail, so Back returns here.
    pub fn follow_link(&mut self, r: ResourceRef, key: Option<String>, cx: &mut Context<Self>) {
        self.follow(Place::Store(r, key), cx);
    }

    /// R19, B11: follows a link to `to`, recording where the detail was.
    pub(crate) fn follow(&mut self, to: Place, cx: &mut Context<Self>) {
        if let Some(here) = self.here()
            && !same_object(&here, &to)
        {
            if self.links.page != Some(self.page) {
                self.links = LinkHistory {
                    page: Some(self.page),
                    ..Default::default()
                };
            }
            self.links.back.push(here);
            self.links.forward.clear();
        }
        self.go(to, cx);
    }

    /// What the detail pane shows now, if anything.
    fn here(&self) -> Option<Place> {
        let store = |o: &Option<Open>| {
            o.as_ref()
                .map(|o| Place::Store(o.resource.clone(), o.focus_key.clone()))
        };
        let browse = || self.browse_open.clone().map(Place::Browse);
        match self.page {
            Page::Secrets | Page::ConfigMaps => store(&self.store_open),
            Page::Search => browse().or_else(|| store(&self.search_open)),
            _ => browse(),
        }
    }

    fn go(&mut self, to: Place, cx: &mut Context<Self>) {
        match to {
            Place::Store(r, key) => self.show_resource(r, key, cx),
            Place::Browse(o) => {
                self.search_open = None;
                self.show_object(o.res, o.key, cx);
                self.ensure_visible(cx);
            }
        }
    }

    /// Whether Back (or Forward, with `back` false) has somewhere to go (R19).
    pub fn can_step_link(&self, back: bool) -> bool {
        let stack = if back {
            &self.links.back
        } else {
            &self.links.forward
        };
        self.links.page == Some(self.page) && self.here().is_some() && !stack.is_empty()
    }

    /// R19: Back or Forward through followed links. Values re-mask (R6).
    pub fn step_link(&mut self, back: bool, cx: &mut Context<Self>) {
        if !self.can_step_link(back) {
            return;
        }
        let here = self.here();
        let (from, to) = if back {
            (&mut self.links.back, &mut self.links.forward)
        } else {
            (&mut self.links.forward, &mut self.links.back)
        };
        let Some(place) = from.pop() else { return };
        to.extend(here);
        self.go(place, cx);
    }

    fn show_resource(&mut self, r: ResourceRef, key: Option<String>, cx: &mut Context<Self>) {
        self.selection = None;
        if self.page == Page::Search {
            self.browse_open = None;
            self.sync_open(cx);
        }
        let slot = match self.page {
            Page::Search => &mut self.search_open,
            _ => &mut self.store_open,
        };
        if let Some(open) = slot
            && open.resource == r
        {
            open.focus_key = key;
        } else {
            // R6: a new selection starts masked.
            *slot = Some(Open::new(r, key));
            self.deleted_stored = None;
        }
        self.drop_stale_edit();
        self.scroll_detail_to_focus();
        cx.notify();
    }

    pub fn open(&self) -> Option<&Open> {
        match self.page {
            Page::Secrets | Page::ConfigMaps => self.store_open.as_ref(),
            Page::Search => self.search_open.as_ref(),
            _ => None,
        }
    }

    fn open_mut(&mut self) -> Option<&mut Open> {
        match self.page {
            Page::Secrets | Page::ConfigMaps => self.store_open.as_mut(),
            Page::Search => self.search_open.as_mut(),
            _ => None,
        }
    }

    fn scroll_detail_to_focus(&mut self) {
        let Some(open) = self.open() else { return };
        let ix = open
            .focus_key
            .as_ref()
            .and_then(|k| self.detail_index(&open.resource, k));
        match ix {
            // Child 0 of the detail pane is the header.
            Some(i) => self.detail_scroll.scroll_to_item(i + 1),
            None => self
                .detail_scroll
                .set_offset(gpui::point(gpui::px(0.), gpui::px(0.))),
        }
    }

    fn detail_index(&self, r: &ResourceRef, key: &str) -> Option<usize> {
        let snap = self.snapshot()?;
        // LU7: a deleted ConfigMap has no index; it opens at the top.
        match r.kind {
            Kind::Secret => snap.secret(r)?.data.iter().position(|(k, _)| k == key),
            Kind::ConfigMap => snap.config_map(r)?.data.iter().position(|(k, _)| k == key),
            _ => snap.workload(r)?.env.iter().position(|e| e.name == key),
        }
    }

    pub fn toggle_reveal(&mut self, key: &str, cx: &mut Context<Self>) {
        self.selection = None;
        if let Some(open) = self.open_mut()
            && !open.revealed.remove(key)
        {
            open.revealed.insert(key.to_string());
        }
        cx.notify();
    }

    /// R7: copies without revealing; the toast names the key only.
    pub fn copy_secret(&mut self, key: String, value: Arc<SecretValue>, cx: &mut Context<Self>) {
        let token = clipboard::copy_secret(value.clipboard_text(), cx);
        drop(value);
        let suffix = if self.settings.clear_clipboard {
            " · clears in 30s"
        } else {
            ""
        };
        self.show_toast(format!("Copied {key}{suffix}"), cx);
        if self.settings.clear_clipboard {
            cx.spawn(async move |_, cx| {
                cx.background_executor()
                    .timer(Duration::from_secs(30))
                    .await;
                cx.update(|cx| clipboard::clear_if_unchanged(token, cx));
            })
            .detach();
        }
    }

    /// R17: ⌘C copies only the selected part. Secret text goes through the concealed clipboard.
    pub fn copy_selection(&mut self, cx: &mut Context<Self>) {
        let Some(sel) = self.selection.as_ref() else {
            // L11: with no text selected, ⌘C copies the selected log line.
            self.copy_log_line(cx);
            return;
        };
        let range = sel.range();
        if range.is_empty() {
            return;
        }
        let part = Zeroizing::new(sel.text[range].to_string());
        let msg = format!("Copied selection from {}", sel.key);
        if sel.secret {
            clipboard::copy_secret(part, cx);
        } else {
            clipboard::copy_plain(part.to_string(), cx);
        }
        self.show_toast(msg, cx);
    }

    pub fn copy_text(&mut self, what: String, text: String, cx: &mut Context<Self>) {
        clipboard::copy_plain(text, cx);
        self.show_toast(format!("Copied {what}"), cx);
    }

    pub fn toggle_clear_clipboard(&mut self, cx: &mut Context<Self>) {
        self.settings.clear_clipboard = !self.settings.clear_clipboard;
        self.settings.save();
        cx.notify();
    }

    pub fn show_toast(&mut self, text: String, cx: &mut Context<Self>) {
        self.toast_with(text, false, cx);
    }

    pub fn show_warn_toast(&mut self, text: String, cx: &mut Context<Self>) {
        self.toast_with(text, true, cx);
    }

    fn toast_with(&mut self, text: String, warn: bool, cx: &mut Context<Self>) {
        self.toast_seq += 1;
        let seq = self.toast_seq;
        self.toast = Some(Toast { text, warn, seq });
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(1800))
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.toast.as_ref().is_some_and(|t| t.seq == seq) {
                    this.toast = None;
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }

    // ---------- search (R9–R12) ----------

    /// The sidebar search field: typing opens Search, Esc clears it and goes back.
    fn on_search_event(
        &mut self,
        input: &Entity<TextInput>,
        ev: &InputEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match ev {
            InputEvent::Changed => {
                if self.page != Page::Search && !input.read(cx).text().trim().is_empty() {
                    self.show_page(Page::Search, window, cx);
                }
                self.run_search(cx);
            }
            InputEvent::Cancel => self.clear_search(window, cx),
            InputEvent::Up => self.move_selection(-1, cx),
            InputEvent::Down => self.move_selection(1, cx),
            InputEvent::Confirm => self.search_enter(window, cx),
        }
    }

    /// ⌘F: focus the sidebar field; a query already typed reopens its results.
    pub fn focus_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.search_input.read(cx).text().trim().is_empty() {
            self.show_page(Page::Search, window, cx);
        }
        window.focus(&self.search_input.focus_handle(cx), cx);
        cx.notify();
    }

    pub fn clear_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.search_input.update(cx, |i, cx| i.set_text("", cx));
        if self.page == Page::Search {
            self.show_page(self.page_before_search, window, cx);
        }
    }

    pub fn set_search_in(&mut self, scope: SearchIn, cx: &mut Context<Self>) {
        self.search_in = scope;
        self.search_open = None;
        self.browse_open = None;
        self.sync_open(cx);
        self.run_search(cx);
    }

    pub fn toggle_secret_values(&mut self, cx: &mut Context<Self>) {
        self.include_secret_values = !self.include_secret_values;
        self.run_search(cx);
    }

    /// Runs the search off the UI thread. If one is running, another run follows it.
    pub fn run_search(&mut self, cx: &mut Context<Self>) {
        self.search_due = false;
        if self.search_running {
            self.search_pending = true;
            return;
        }
        let text = self.search_input.read(cx).text().to_string();
        let Some(snap) = self.snapshot().cloned() else {
            self.results = Arc::new(SearchResults::default());
            return;
        };
        let q = SearchQuery {
            text: text.clone(),
            include_secret_values: self.include_secret_values,
            scope: self.search_in,
        };
        self.search_running = true;
        self.search_task = Some(cx.spawn(async move |this, cx| {
            let results = cx
                .background_executor()
                .spawn(async move { kh_core::search(&snap, &q) })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.results = Arc::new(results);
                this.results_for = text;
                this.search_running = false;
                if std::mem::take(&mut this.search_pending) {
                    this.run_search(cx);
                }
                cx.notify();
            });
        }));
    }

    pub fn error_hint(kind: ErrorKind) -> &'static str {
        match kind {
            ErrorKind::PluginMissing => {
                "Install the login plugin your kubeconfig uses (for GKE: gke-gcloud-auth-plugin), then refresh."
            }
            ErrorKind::AuthFailed => "Log in again with your cloud CLI, then refresh.",
            ErrorKind::Unreachable => "Check your network or VPN, then refresh.",
            ErrorKind::Forbidden => {
                "Your account can't read this. Ask for access or pick another namespace."
            }
            ErrorKind::Config => "Check your kubeconfig file.",
            ErrorKind::Other => "Try refreshing.",
        }
    }
}

impl Focusable for KubeHuman {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

/// Kubernetes namespace names are DNS labels.
fn is_dns_label(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 63
        && s.bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        && !s.starts_with('-')
        && !s.ends_with('-')
}

/// The same object, whatever key is focused.
fn same_object(a: &Place, b: &Place) -> bool {
    match (a, b) {
        (Place::Store(x, _), Place::Store(y, _)) => x == y,
        (Place::Browse(x), Place::Browse(y)) => x == y,
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::is_dns_label;

    #[test]
    fn dns_labels() {
        assert!(is_dns_label("kube-system"));
        assert!(!is_dns_label("Kube"));
        assert!(!is_dns_label("-a"));
        assert!(!is_dns_label(""));
    }
}
