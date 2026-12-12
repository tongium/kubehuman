//! Resource usage ([usage spec](../../../intent/usage/spec.md) U1–U7): Nodes list
//! columns, a Node's pods ranked by usage, the Top pods page and per-container usage.

use std::collections::HashMap;
use std::sync::Arc;

use futures::StreamExt;
use gpui::{
    AnyElement, Context, Div, FontWeight, IntoElement, Rgba, Task, Window, div, prelude::*, px,
    uniform_list,
};
use kh_core::Namespaces;
use kh_core::browse::{RawObject, ResType};
use kh_core::text::{find_ci, now_unix};
use kh_core::usage::{
    NodeUsage, PodUsage, Res, SortBy, fmt_cpu, fmt_mem, node_usage, pct, pod_usage, sort_pods,
    totals,
};
use kh_kube::KhError;
use kh_kube::browse::{ListEvent, ListRequest};

use crate::app::{KubeHuman, Page};
use crate::browse::ListState;
use crate::pages::search_box;
use crate::settings::Column;
use crate::theme::Theme;
use crate::ui;
use crate::view::centered_note;

const ROW_H: f32 = 50.;

/// U4: every pod on one Node, cluster-wide, with all pod metrics.
pub struct NodePods {
    pub ctx: String,
    pub node: String,
    pub pods: Vec<Arc<RawObject>>,
    pub metrics: Vec<Arc<RawObject>>,
    pub pods_loading: bool,
    pub metrics_loading: bool,
    pub pods_error: Option<KhError>,
    pub metrics_error: Option<KhError>,
    pub no_access: bool,
    pub fetched_at: Option<i64>,
    generation: u64,
    _tasks: Vec<Task<()>>,
}

impl KubeHuman {
    /// U3, U6, U7: the metrics (and pods) the visible page needs, loaded beside its lists.
    pub(crate) fn usage_types(&self) -> Vec<ResType> {
        let mut out = match self.page {
            Page::Nodes => vec![ResType::node_metrics()],
            Page::TopPods => vec![ResType::pods(), ResType::pod_metrics()],
            _ => Vec::new(),
        };
        let pod_open = self
            .browse_open
            .as_ref()
            .is_some_and(|o| o.res == ResType::pods());
        if pod_open && !out.contains(&ResType::pod_metrics()) {
            out.push(ResType::pod_metrics());
        }
        out
    }

    /// Metrics by `namespace/name` from a cached list.
    fn metrics_map(&self, r: &ResType) -> HashMap<String, Arc<RawObject>> {
        self.list_state(r)
            .map(|l| l.items.iter().map(|m| (m.key(), m.clone())).collect())
            .unwrap_or_default()
    }

    /// U1: why usage isn't shown, if it isn't.
    fn metrics_problem(&self, r: &ResType) -> Option<String> {
        let l = self.list_state(r)?;
        if let Some(e) = &l.error {
            return Some(metrics_message(e));
        }
        (!l.no_access.is_empty() && l.items.is_empty()).then(|| {
            "Usage needs access to the Metrics API (metrics.k8s.io). Requests and limits are shown."
                .to_string()
        })
    }

    // ---------- Node detail (U4, U5) ----------

    /// Keeps the Node's pod list in step with the open Node.
    pub(crate) fn sync_node_pods(&mut self, cx: &mut Context<Self>) {
        let node = self
            .browse_open
            .as_ref()
            .filter(|o| o.res == ResType::nodes())
            .map(|o| o.key.trim_start_matches('/').to_string());
        let same = match (&self.node_pods, &node, &self.context) {
            (Some(n), Some(name), Some(ctx)) => &n.node == name && &n.ctx == ctx,
            _ => false,
        };
        // A pod opened from the Node's list keeps the list.
        let pod_of_node = node.is_none()
            && self.node_pods.as_ref().is_some_and(|n| {
                self.browse_open.as_ref().is_some_and(|o| {
                    o.res == ResType::pods() && n.pods.iter().any(|p| p.key() == o.key)
                })
            });
        if same || pod_of_node {
            return;
        }
        self.node_pods = None;
        // Listing a Node's pods spans every namespace, so it waits for the Usage tab.
        if let Some(node) = node
            && self.detail_tab == crate::browse::DetailTab::Usage
        {
            self.load_node_pods(node, cx);
        }
    }

    /// U2: Refresh reloads the open Node's pods.
    pub(crate) fn reload_node_pods(&mut self, cx: &mut Context<Self>) {
        if let Some(node) = self.node_pods.as_ref().map(|n| n.node.clone()) {
            self.load_node_pods(node, cx);
        }
    }

    fn load_node_pods(&mut self, node: String, cx: &mut Context<Self>) {
        let (Some(ctx), Some(configs)) = (self.context.clone(), self.configs.clone()) else {
            return;
        };
        let fallback = match self.state().map(|s| &s.snapshot.namespaces) {
            Some(Namespaces::Known(n)) => n.clone(),
            _ => Vec::new(),
        };
        self.list_seq += 1;
        let generation = self.list_seq;
        let request = |res: ResType, field_selector: Option<String>| ListRequest {
            context: ctx.clone(),
            scope: kh_core::NamespaceScope::All,
            res,
            fallback: fallback.clone(),
            field_selector,
        };
        let pods = self.backend.list(
            &configs,
            request(ResType::pods(), Some(format!("spec.nodeName={node}"))),
        );
        let metrics = self
            .backend
            .list(&configs, request(ResType::pod_metrics(), None));
        let spawn = |mut rx: futures::channel::mpsc::UnboundedReceiver<ListEvent>,
                     is_pods: bool,
                     cx: &mut Context<Self>| {
            cx.spawn(async move |this, cx| {
                while let Some(ev) = rx.next().await {
                    if this
                        .update(cx, |this, cx| {
                            this.apply_node_pods(generation, is_pods, ev, cx)
                        })
                        .is_err()
                    {
                        break;
                    }
                }
            })
        };
        let tasks = vec![spawn(pods, true, cx), spawn(metrics, false, cx)];
        // A reload keeps the current rows on screen until the new ones arrive.
        let (keep_pods, keep_metrics) = match self.node_pods.take() {
            Some(n) if n.node == node && n.ctx == ctx => (n.pods, n.metrics),
            _ => (Vec::new(), Vec::new()),
        };
        self.node_pods = Some(NodePods {
            ctx,
            node,
            pods: keep_pods,
            metrics: keep_metrics,
            pods_loading: true,
            metrics_loading: true,
            pods_error: None,
            metrics_error: None,
            no_access: false,
            fetched_at: None,
            generation,
            _tasks: tasks,
        });
        cx.notify();
    }

    fn apply_node_pods(
        &mut self,
        generation: u64,
        is_pods: bool,
        ev: ListEvent,
        cx: &mut Context<Self>,
    ) {
        let Some(n) = self
            .node_pods
            .as_mut()
            .filter(|n| n.generation == generation)
        else {
            return;
        };
        // The first page of a reload replaces the kept rows.
        let (items, loading, error) = if is_pods {
            (&mut n.pods, &mut n.pods_loading, &mut n.pods_error)
        } else {
            (&mut n.metrics, &mut n.metrics_loading, &mut n.metrics_error)
        };
        match ev {
            ListEvent::Items(v) => {
                if *loading && n.fetched_at.is_none() {
                    items.clear();
                    n.fetched_at = Some(0);
                }
                items.extend(v.into_iter().map(Arc::new));
            }
            ListEvent::NoAccess(_) if is_pods => n.no_access = true,
            ListEvent::NoAccess(_) | ListEvent::Warning(_) => {}
            ListEvent::Failed(e) => *error = Some(e),
            ListEvent::Done => {
                *loading = false;
                if !n.pods_loading && !n.metrics_loading {
                    n.fetched_at = Some(now_unix());
                }
            }
        }
        cx.notify();
    }

    /// U4, U5: the Node's totals and its pods, highest first.
    pub(crate) fn render_node_usage(
        &self,
        t: &Theme,
        node: &RawObject,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let node_metrics = self.metrics_map(&ResType::node_metrics());
        let nu = node_usage(node, node_metrics.get(&node.key()).map(Arc::as_ref));
        let Some(n) = self.node_pods.as_ref() else {
            return div().into_any_element();
        };
        let metrics: HashMap<String, &RawObject> =
            n.metrics.iter().map(|m| (m.key(), m.as_ref())).collect();
        let mut pods: Vec<PodUsage> = n
            .pods
            .iter()
            .map(|p| pod_usage(p, metrics.get(&p.key()).copied()))
            .filter(|p| p.active)
            .collect();
        sort_pods(&mut pods, self.usage_sort);
        let (used, req, lim) = totals(&pods);
        let used = Res {
            cpu: nu.used.cpu.or(used.cpu),
            mem: nu.used.mem.or(used.mem),
        };

        let alloc = nu.allocatable;
        let total_row =
            |label: &str, f: fn(f64) -> String, part: Option<f64>, whole: Option<f64>| {
                let text = match (part, pct(part, whole)) {
                    (Some(v), Some(p)) => format!("{} · {p:.0}%", f(v)),
                    (Some(v), None) => f(v),
                    _ => "—".into(),
                };
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .child(
                        div()
                            .w(px(90.))
                            .text_size(px(12.))
                            .text_color(t.muted)
                            .child(label.to_string()),
                    )
                    .child(meter(t, pct(part, whole), 120.))
                    .child(
                        div()
                            .text_size(px(12.))
                            .font_family(crate::theme::MONO)
                            .child(text),
                    )
            };
        let metrics_note = n
            .metrics_error
            .as_ref()
            .map(metrics_message)
            .or_else(|| self.metrics_problem(&ResType::node_metrics()));

        let header = div()
            .flex()
            .items_center()
            .gap(px(8.))
            .pb(px(6.))
            .child(ui::label(t, "TOTALS"))
            .child(div().flex_1())
            .child(sort_chips(self.usage_sort, t, cx));
        let totals_block = div()
            .flex()
            .gap(px(28.))
            .flex_wrap()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .child(
                        div()
                            .text_size(px(12.))
                            .font_weight(FontWeight::MEDIUM)
                            .child(format!(
                                "CPU · {} allocatable",
                                alloc.cpu.map(fmt_cpu).unwrap_or("—".into())
                            )),
                    )
                    .child(total_row("Used", fmt_cpu, used.cpu, alloc.cpu))
                    .child(total_row("Requested", fmt_cpu, req.cpu, alloc.cpu))
                    .child(total_row("Limits", fmt_cpu, lim.cpu, alloc.cpu)),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .child(
                        div()
                            .text_size(px(12.))
                            .font_weight(FontWeight::MEDIUM)
                            .child(format!(
                                "Memory · {} allocatable",
                                alloc.mem.map(fmt_mem).unwrap_or("—".into())
                            )),
                    )
                    .child(total_row("Used", fmt_mem, used.mem, alloc.mem))
                    .child(total_row("Requested", fmt_mem, req.mem, alloc.mem))
                    .child(total_row("Limits", fmt_mem, lim.mem, alloc.mem)),
            );

        let pods_body: AnyElement = if let Some(e) = &n.pods_error {
            note_line(t, t.warn, format!("Couldn't list pods: {}", e.message))
        } else if n.no_access && pods.is_empty() {
            note_line(t, t.warn, "No access to list pods on this node.".into())
        } else if pods.is_empty() && n.pods_loading {
            note_line(t, t.faint, "Loading pods…".into())
        } else if pods.is_empty() {
            note_line(t, t.faint, "No running pods.".into())
        } else {
            div()
                .flex()
                .flex_col()
                .child(usage_header(t, 6.))
                .children(
                    pods.iter()
                        .enumerate()
                        .map(|(i, p)| self.pod_usage_row(t, ("node-pod", i), p, true, false, cx)),
                )
                .into_any_element()
        };

        div()
            .flex()
            .flex_col()
            .gap(px(10.))
            .px(px(20.))
            .py(px(12.))
            .border_t_1()
            .border_color(t.border)
            .child(header)
            .children(metrics_note.map(|m| note_line(t, t.warn, m)))
            .child(totals_block)
            .child(
                div()
                    .pt(px(8.))
                    .child(ui::label(t, format!("PODS · {}", pods.len()))),
            )
            .child(pods_body)
            .into_any_element()
    }

    // ---------- Pod detail (U7) ----------

    pub(crate) fn render_pod_usage(&self, t: &Theme, pod: &RawObject) -> AnyElement {
        let key = pod.key();
        // From the scope's metrics, else from the Node's (a pod opened from a Node).
        let metric = self
            .metrics_map(&ResType::pod_metrics())
            .remove(&key)
            .or_else(|| {
                self.node_pods
                    .as_ref()?
                    .metrics
                    .iter()
                    .find(|m| m.key() == key)
                    .cloned()
            });
        let u = pod_usage(pod, metric.as_deref());
        let problem = self.metrics_problem(&ResType::pod_metrics());
        let cell = |used: Option<f64>, req: Option<f64>, lim: Option<f64>, f: fn(f64) -> String| {
            let show = |v: Option<f64>| v.map(f).unwrap_or("—".into());
            format!(
                "{} used · {} request · {} limit",
                show(used),
                show(req),
                show(lim)
            )
        };
        div()
            .flex()
            .flex_col()
            .gap(px(6.))
            .px(px(20.))
            .py(px(12.))
            .child(div().pb(px(4.)).child(ui::label(t, "CONTAINERS")))
            .children(problem.map(|m| note_line(t, t.warn, m)))
            .children(u.containers.iter().map(|c| {
                let oom = matches!((c.used.mem, c.limits.mem), (Some(x), Some(l)) if l > 0.0 && x >= 0.9 * l);
                div()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .py(px(4.))
                    .child(
                        div()
                            .flex()
                            .gap(px(8.))
                            .child(div().text_size(px(12.)).font_weight(FontWeight::MEDIUM).child(c.name.clone()))
                            .when(oom, |d| d.child(ui::badge("OOM risk", t.danger, t.hover))),
                    )
                    .child(
                        div()
                            .text_size(px(12.))
                            .font_family(crate::theme::MONO)
                            .text_color(t.muted)
                            .child(format!("CPU     {}", cell(c.used.cpu, c.requests.cpu, c.limits.cpu, fmt_cpu))),
                    )
                    .child(
                        div()
                            .text_size(px(12.))
                            .font_family(crate::theme::MONO)
                            .text_color(t.muted)
                            .child(format!("Memory  {}", cell(c.used.mem, c.requests.mem, c.limits.mem, fmt_mem))),
                    )
            }))
            .into_any_element()
    }

    // ---------- Nodes list (U3) ----------

    /// U3: CPU and memory used as a % of allocatable, for a Nodes row.
    pub(crate) fn node_row_usage(&self, t: &Theme, node: &RawObject) -> Option<Div> {
        let m = self
            .list_state(&ResType::node_metrics())?
            .items
            .iter()
            .find(|m| m.name == node.name)?
            .clone();
        let u = node_usage(node, Some(&m));
        let col = |label: &'static str, p: Option<f64>| {
            div()
                .flex()
                .flex_col()
                .gap(px(3.))
                .w(px(58.))
                .child(
                    div()
                        .flex()
                        .justify_between()
                        .text_size(px(10.))
                        .text_color(t.faint)
                        .child(label)
                        .child(p.map(|p| format!("{p:.0}%")).unwrap_or("—".into())),
                )
                .child(meter(t, p, 58.))
        };
        Some(
            div()
                .flex()
                .flex_none()
                .gap(px(8.))
                .child(col("CPU", u.cpu_pct()))
                .child(col("MEM", u.mem_pct())),
        )
    }

    /// U3: sorts Nodes rows by usage when a sort is picked.
    pub(crate) fn sort_node_rows(&self, rows: &mut [crate::browse::Row]) {
        let Some(by) = self.node_sort else { return };
        let metrics = self.metrics_map(&ResType::node_metrics());
        let pick = |o: &RawObject| -> Option<f64> {
            let u: NodeUsage = node_usage(o, metrics.get(&o.key()).map(Arc::as_ref));
            match by {
                SortBy::Cpu => u.cpu_pct(),
                SortBy::Memory => u.mem_pct(),
            }
        };
        rows.sort_by(|a, b| kh_core::usage::desc(pick(&a.obj), pick(&b.obj)));
    }

    pub(crate) fn set_node_sort(&mut self, by: Option<SortBy>, cx: &mut Context<Self>) {
        self.node_sort = by;
        cx.notify();
    }

    pub(crate) fn render_node_sort(&self, t: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let chip = |id: &'static str, label: &'static str, on: bool| chip(t, id, label, on);
        div()
            .flex()
            .items_center()
            .gap(px(6.))
            .px(px(10.))
            .pb(px(8.))
            .child(ui::label(t, "SORT"))
            .child(
                chip("node-sort-name", "Name", self.node_sort.is_none())
                    .on_click(cx.listener(|this, _, _, cx| this.set_node_sort(None, cx))),
            )
            .child(
                chip("node-sort-cpu", "CPU", self.node_sort == Some(SortBy::Cpu)).on_click(
                    cx.listener(|this, _, _, cx| this.set_node_sort(Some(SortBy::Cpu), cx)),
                ),
            )
            .child(
                chip(
                    "node-sort-mem",
                    "Memory",
                    self.node_sort == Some(SortBy::Memory),
                )
                .on_click(
                    cx.listener(|this, _, _, cx| this.set_node_sort(Some(SortBy::Memory), cx)),
                ),
            )
            .children(
                self.metrics_problem(&ResType::node_metrics())
                    .map(|_| ui::warn_line(t, 11., "no metrics").items_center()),
            )
            .into_any_element()
    }

    // ---------- Top pods (U6) ----------

    pub(crate) fn set_usage_sort(&mut self, by: SortBy, cx: &mut Context<Self>) {
        self.usage_sort = by;
        cx.notify();
    }

    /// U6: pods in the namespace scope, highest usage first, filtered by name.
    pub(crate) fn top_pods(&self, cx: &gpui::App) -> Vec<PodUsage> {
        let Some(pods) = self.list_state(&ResType::pods()) else {
            return Vec::new();
        };
        let metrics = self.metrics_map(&ResType::pod_metrics());
        let q = self.list_filter.read(cx).text().trim().to_string();
        let mut rows: Vec<PodUsage> = pods
            .items
            .iter()
            .filter(|p| q.is_empty() || find_ci(&p.name, &q).is_some())
            .map(|p| pod_usage(p, metrics.get(&p.key()).map(Arc::as_ref)))
            .filter(|p| p.active)
            .collect();
        sort_pods(&mut rows, self.usage_sort);
        rows
    }

    pub(crate) fn render_top_pods(&self, t: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let rows = self.top_pods(cx);
        let pods_list: Option<&ListState> = self.list_state(&ResType::pods());
        let problem = self.metrics_problem(&ResType::pod_metrics());
        let n = rows.len();
        let body: AnyElement = if n > 0 {
            let list = uniform_list(
                "top-pods",
                n,
                cx.processor(
                    move |this, range: std::ops::Range<usize>, window: &mut Window, cx| {
                        let t = Theme::for_appearance(window.appearance());
                        let rows = this.top_pods(cx);
                        range
                            .filter_map(|i| rows.get(i).map(|r| (i, r.clone())))
                            .map(|(i, r)| {
                                this.pod_usage_row(&t, ("top-pod", i), &r, false, true, cx)
                            })
                            .collect::<Vec<_>>()
                    },
                ),
            )
            .track_scroll(&self.list_scroll)
            .flex_1();
            let h = crate::scrollbar::base(&self.list_scroll);
            self.scrollbars(t, "sb-top", &h, list, cx)
                .into_any_element()
        } else {
            match pods_list {
                Some(l) if l.first_load() => centered_note(t, "Loading pods…", ""),
                Some(l) if l.error.is_some() => centered_note(
                    t,
                    "Couldn't list pods",
                    l.error.as_ref().map(|e| e.message.as_str()).unwrap_or(""),
                ),
                _ => centered_note(t, "No running pods", "Try another namespace."),
            }
        };
        let list = div()
            .flex()
            .flex_col()
            .flex_none()
            .w(px(self.settings.columns.list.max(420.)))
            .h_full()
            .border_r_1()
            .border_color(t.border)
            .child(
                div()
                    .p(px(10.))
                    .border_b_1()
                    .border_color(t.border)
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .child(search_box(
                        t,
                        self.list_filter.clone().into_any_element(),
                        30.,
                    ))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .child(ui::label(t, "SORT"))
                            .child(sort_chips(self.usage_sort, t, cx)),
                    ),
            )
            .child(usage_header(t, 14.))
            .children(problem.map(|m| {
                ui::warn_line(t, 12., m)
                    .px(px(12.))
                    .py(px(8.))
                    .border_b_1()
                    .border_color(t.border)
            }))
            .child(body)
            .child(
                div()
                    .px(px(14.))
                    .py(px(8.))
                    .border_t_1()
                    .border_color(t.border)
                    .text_size(px(11.))
                    .text_color(t.faint)
                    .child(format!("{n} running pod{}", if n == 1 { "" } else { "s" })),
            );
        let detail = match self.browse_open {
            Some(_) => self.render_search_object(t, cx),
            None => centered_note(
                t,
                "Which pods use the most?",
                "Pods in the namespace scope, by CPU or memory used. Pick one to see its details and logs.",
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

    /// U4, U6: one pod with its CPU and memory used against request and limit.
    fn pod_usage_row(
        &self,
        t: &Theme,
        id: (&'static str, usize),
        p: &PodUsage,
        in_node: bool,
        show_node: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let key = p.key();
        let active = self
            .browse_open
            .as_ref()
            .is_some_and(|o| o.res == ResType::pods() && o.key == key);
        let mut sub = vec![p.namespace.clone()];
        if show_node && let Some(n) = &p.node {
            sub.push(n.clone());
        }
        let cpu = usage_cell(
            t,
            p.used.cpu.map(fmt_cpu),
            p.requests.cpu.map(fmt_cpu),
            p.limits.cpu.map(fmt_cpu),
            p.cpu_over_request().then_some(t.warn),
        );
        let mem = usage_cell(
            t,
            p.used.mem.map(fmt_mem),
            p.requests.mem.map(fmt_mem),
            p.limits.mem.map(fmt_mem),
            if p.oom_risk() {
                Some(t.danger)
            } else {
                p.mem_over_request().then_some(t.warn)
            },
        );
        let tip = format!("{}\n{}", p.name, sub.join(" · "));
        div()
            .id(id)
            .tooltip(ui::tip_text(tip))
            .w_full()
            .flex()
            .items_center()
            .gap(px(10.))
            .h(px(ROW_H))
            .when(!in_node, |d| d.px(px(14.)))
            .when(in_node, |d| d.px(px(6.)).rounded(px(6.)))
            .cursor_pointer()
            .when(active, |d| d.bg(t.selected))
            .when(!active, |d| d.hover(|s| s.bg(t.hover)))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w(px(0.))
                    .gap(px(2.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .min_w(px(0.))
                            .child(
                                div()
                                    .truncate()
                                    .min_w(px(0.))
                                    .font_weight(FontWeight::MEDIUM)
                                    .child(p.name.clone()),
                            )
                            .when(p.oom_risk(), |d| {
                                d.child(ui::badge("OOM risk", t.danger, t.hover).text_size(px(10.)))
                            }),
                    )
                    .child(
                        div()
                            .truncate()
                            .text_size(px(11.))
                            .text_color(t.faint)
                            .child(sub.join(" · ")),
                    ),
            )
            .child(cpu)
            .child(mem)
            .on_click(cx.listener(move |this, _, _, cx| {
                // U4: a pod in a Node's detail opens in place; its Node's pods stay loaded.
                // R19: it's a link, so Back returns to the Node.
                this.follow(
                    crate::app::Place::Browse(crate::browse::BrowseOpen {
                        res: ResType::pods(),
                        key: key.clone(),
                    }),
                    cx,
                );
            }))
            .into_any_element()
    }
}

/// Column titles for pod usage rows: what each number means.
fn usage_header(t: &Theme, pad: f32) -> Div {
    let col = |title: &'static str| {
        div()
            .flex()
            .flex_col()
            .flex_none()
            .items_end()
            .w(px(92.))
            .child(ui::label(t, title))
            .child(
                div()
                    .text_size(px(10.))
                    .text_color(t.faint)
                    .child("used · req / lim"),
            )
    };
    div()
        .w_full()
        .flex()
        .items_center()
        .gap(px(10.))
        .px(px(pad))
        .py(px(6.))
        .border_b_1()
        .border_color(t.border)
        .child(div().flex_1().child(ui::label(t, "POD")))
        .child(col("CPU"))
        .child(col("MEMORY"))
}

/// A used amount over `req · lim`, coloured when over its request or near its limit.
fn usage_cell(
    t: &Theme,
    used: Option<String>,
    req: Option<String>,
    lim: Option<String>,
    alert: Option<Rgba>,
) -> Div {
    let dash = || "—".to_string();
    div()
        .flex()
        .flex_col()
        .flex_none()
        .items_end()
        .w(px(92.))
        .gap(px(2.))
        .child(
            div()
                .font_family(crate::theme::MONO)
                .text_size(px(12.))
                .font_weight(FontWeight::MEDIUM)
                .text_color(alert.unwrap_or(t.text))
                .child(used.unwrap_or_else(dash)),
        )
        .child(div().text_size(px(10.)).text_color(t.faint).child(format!(
            "{} / {}",
            req.unwrap_or_else(dash),
            lim.unwrap_or_else(dash)
        )))
}

/// A small bar for a percentage; amber from 70%, red from 90%.
pub(crate) fn meter(t: &Theme, pct: Option<f64>, w: f32) -> Div {
    let p = pct.unwrap_or(0.0).clamp(0.0, 100.0) as f32;
    let colour = match pct {
        Some(p) if p >= 90.0 => t.danger,
        Some(p) if p >= 70.0 => t.warn,
        _ => t.accent,
    };
    div()
        .flex_none()
        .w(px(w))
        .h(px(5.))
        .rounded(px(3.))
        .bg(t.hover)
        .child(
            div()
                .h_full()
                .rounded(px(3.))
                .w(px(w * p / 100.))
                .bg(colour),
        )
}

pub(crate) fn chip(
    t: &Theme,
    id: &'static str,
    label: &'static str,
    on: bool,
) -> gpui::Stateful<Div> {
    div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .h(px(22.))
        .px(px(9.))
        .rounded(px(11.))
        .border_1()
        .border_color(if on { t.accent } else { t.border_strong })
        .when(on, |d| d.bg(t.accent_soft).text_color(t.accent))
        .when(!on, |d| d.text_color(t.muted).hover(|s| s.bg(t.hover)))
        .cursor_pointer()
        .text_size(px(11.))
        .font_weight(FontWeight::MEDIUM)
        .child(label)
}

fn sort_chips(current: SortBy, t: &Theme, cx: &mut Context<KubeHuman>) -> Div {
    div()
        .flex()
        .gap(px(6.))
        .child(
            chip(t, "usage-sort-cpu", "CPU", current == SortBy::Cpu)
                .on_click(cx.listener(|this, _, _, cx| this.set_usage_sort(SortBy::Cpu, cx))),
        )
        .child(
            chip(t, "usage-sort-mem", "Memory", current == SortBy::Memory)
                .on_click(cx.listener(|this, _, _, cx| this.set_usage_sort(SortBy::Memory, cx))),
        )
}

/// A line under the usage bars; warnings get the alert icon.
fn note_line(t: &Theme, colour: Rgba, text: String) -> AnyElement {
    if colour == t.warn {
        return ui::warn_line(t, 12., text).py(px(4.)).into_any_element();
    }
    div()
        .py(px(4.))
        .text_size(px(12.))
        .text_color(colour)
        .child(text)
        .into_any_element()
}

/// U1: a missing Metrics API (404, or "the server could not find the requested resource").
fn metrics_message(e: &KhError) -> String {
    let m = e.message.to_lowercase();
    if m.contains("404") || m.contains("could not find") || m.contains("not found") {
        "Usage needs metrics-server, which isn't installed here. Requests and limits are shown."
            .into()
    } else {
        format!("Usage isn't available: {}", e.message)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kh_kube::ErrorKind;

    #[test]
    fn missing_metrics_server_reads_plainly() {
        let gone = KhError::new(
            ErrorKind::Other,
            "the server could not find the requested resource (HTTP 404)",
        );
        assert!(metrics_message(&gone).starts_with("Usage needs metrics-server"));
        let other = KhError::new(ErrorKind::Other, "boom (HTTP 500)");
        assert_eq!(
            metrics_message(&other),
            "Usage isn't available: boom (HTTP 500)"
        );
    }
}
