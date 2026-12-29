//! Window shell: top bar, sidebar, popovers, toast.

use std::time::Duration;

use gpui::{
    Animation, AnimationExt, AnyElement, Context, CursorStyle, Div, FontWeight, IntoElement,
    MouseButton, Transformation, Window, WindowControlArea, div, percentage, prelude::*, px,
};
use kh_core::{Kind, Namespaces};

use crate::app::{
    CopySelection, Dismiss, GoBack, GoForward, KubeHuman, OpenContextPicker, OpenNamespacePicker,
    OpenSettings, Page, Popover, Refresh, ShowSearch,
};
use crate::keys::{
    FocusNext, FocusPrev, NavDown, NavEnter, NavLeft, NavRight, NavUp, PAGES, ShowClusterInfo,
    ShowShortcuts,
};
use crate::nav::{NavKey, Pane};
use crate::settings::Column;
use crate::theme::Theme;
use crate::ui::{self, ButtonKind};

/// A Go menu page action: show the page and focus its list.
fn go<A: gpui::Action>(
    page: Page,
    cx: &mut Context<KubeHuman>,
) -> impl Fn(&A, &mut Window, &mut gpui::App) + 'static {
    cx.listener(move |this, _: &A, w, cx| this.show_page(page, w, cx))
}

pub const TOPBAR_H: f32 = 44.;
const BOTTOMBAR_H: f32 = 22.;
const TRAFFIC_LIGHTS_W: f32 = 92.;
const CONTEXT_PILL_W: f32 = 200.;
const NAMESPACE_PILL_W: f32 = 200.;
const PILL_GAP: f32 = 8.;
/// The top bar's search field, right-aligned; it shrinks with the window (keyboard spec Design).
const SEARCH_W: f32 = 480.;

impl Render for KubeHuman {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // menu-bar MB4: the menu bar icon lists the same contexts.
        crate::tray::sync(
            self.configs
                .iter()
                .flat_map(|c| c.contexts.iter().map(|x| x.name.as_str())),
            self.context.as_deref(),
        );
        let t = Theme::for_appearance(window.appearance());
        div()
            .size_full()
            .relative()
            .flex()
            .flex_col()
            .bg(t.bg)
            .text_color(t.text)
            .text_size(px(13.))
            .track_focus(&self.focus)
            .key_context("KubeHuman")
            .on_action(cx.listener(|this, _: &Refresh, _, cx| {
                // L6: ⌘R also reloads the open logs; auto-refresh doesn't.
                this.reload_logs(cx);
                this.request_refresh_all(cx)
            }))
            .on_action(cx.listener(|this, _: &CopySelection, _, cx| this.copy_selection(cx)))
            .on_action(cx.listener(|this, _: &GoBack, _, cx| this.step_link(true, cx)))
            .on_action(cx.listener(|this, _: &GoForward, _, cx| this.step_link(false, cx)))
            // R17: clicking outside a value clears the selection; releasing ends a drag.
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    if this.selection.take().is_some() {
                        cx.notify();
                    }
                }),
            )
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, _| {
                    if let Some(s) = this.selection.as_mut() {
                        s.dragging = false;
                    }
                    this.end_resize();
                }),
            )
            .on_mouse_move(cx.listener(|this, ev: &gpui::MouseMoveEvent, _, cx| {
                if this.resizing.is_some() {
                    if ev.pressed_button == Some(MouseButton::Left) {
                        this.drag_resize(ev.position, cx);
                    } else {
                        this.end_resize();
                    }
                }
            }))
            .on_action(cx.listener(|this, _: &OpenContextPicker, w, cx| {
                this.open_popover(Popover::Context, w, cx)
            }))
            .on_action(cx.listener(|this, _: &OpenNamespacePicker, w, cx| {
                this.open_popover(Popover::Namespace, w, cx)
            }))
            // Keyboard K4: Go menu pages (⌘1–⌘9).
            .on_action(go::<crate::keys::GoNodes>(Page::Nodes, cx))
            .on_action(go::<crate::keys::GoTopPods>(Page::TopPods, cx))
            .on_action(go::<crate::keys::GoDeployments>(Page::Deployments, cx))
            .on_action(go::<crate::keys::GoStatefulSets>(Page::StatefulSets, cx))
            .on_action(go::<crate::keys::GoCronJobs>(Page::CronJobs, cx))
            .on_action(go::<crate::keys::GoJobs>(Page::Jobs, cx))
            .on_action(go::<crate::keys::GoBuiltIn>(Page::BuiltIn, cx))
            .on_action(go::<crate::keys::GoConfigMaps>(Page::ConfigMaps, cx))
            .on_action(go::<crate::keys::GoSecrets>(Page::Secrets, cx))
            .on_action(go::<crate::keys::GoServices>(Page::Services, cx))
            .on_action(go::<crate::keys::GoVolumes>(Page::Volumes, cx))
            .on_action(go::<crate::keys::GoHelm>(Page::Helm, cx))
            .on_action(go::<crate::keys::GoCustomResources>(
                Page::CustomResources,
                cx,
            ))
            .on_action(cx.listener(|this, _: &ShowShortcuts, w, cx| {
                this.open_popover(Popover::Shortcuts, w, cx)
            }))
            .on_action(cx.listener(|this, _: &ShowClusterInfo, w, cx| {
                this.open_popover(Popover::ClusterInfo, w, cx)
            }))
            .on_action(cx.listener(|this, _: &FocusNext, w, cx| this.cycle_pane(1, w, cx)))
            .on_action(cx.listener(|this, _: &FocusPrev, w, cx| this.cycle_pane(-1, w, cx)))
            .on_action(cx.listener(|this, _: &NavUp, w, cx| this.nav_key(NavKey::Up, w, cx)))
            .on_action(cx.listener(|this, _: &NavDown, w, cx| this.nav_key(NavKey::Down, w, cx)))
            .on_action(cx.listener(|this, _: &NavLeft, w, cx| this.nav_key(NavKey::Left, w, cx)))
            .on_action(cx.listener(|this, _: &NavRight, w, cx| this.nav_key(NavKey::Right, w, cx)))
            .on_action(cx.listener(|this, _: &NavEnter, w, cx| this.nav_key(NavKey::Enter, w, cx)))
            .on_action(cx.listener(|this, _: &ShowSearch, w, cx| this.focus_search(w, cx)))
            .on_action(cx.listener(|this, _: &OpenSettings, w, cx| {
                this.open_popover(Popover::Settings, w, cx)
            }))
            .on_action(cx.listener(|this, _: &Dismiss, w, cx| {
                // Manage M1, M4: Esc leaves the confirm, or closes the edit modal.
                if this.escape_edit(w, cx) {
                    return;
                }
                if this.popover.is_some() {
                    this.close_popover(w, cx)
                } else {
                    this.escape_pane(w, cx)
                }
            }))
            .child(self.render_topbar(&t, cx))
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h(px(0.))
                    .relative()
                    .child(self.render_sidebar(&t, cx))
                    .child(self.splitter(Column::Sidebar, &t, cx))
                    .child(self.render_main(&t, cx))
                    // Exec X8, port forward P7: running sessions on the right.
                    .when(self.sessions_shown(), |d| {
                        d.child(self.splitter(Column::Sessions, &t, cx))
                            .child(self.render_sessions_panel(&t, cx))
                    })
                    // Exec X4: the shown shell covers the list and detail panes.
                    .when(self.shown_shell.is_some(), |d| {
                        d.child(self.render_shell_sheet(&t, cx))
                    })
                    .when(self.popover.is_none() && self.shown_shell.is_none(), |d| {
                        d.child(self.focus_marker(&t, window, cx))
                    }),
            )
            .child(self.render_bottombar(&t, cx))
            .when_some(self.popover, |d, p| d.child(self.render_popover(p, &t, cx)))
            // Manage M4, M8, M1: the edit modal, then the confirm above it.
            .when(self.editing_full().is_some(), |d| {
                d.child(self.render_edit_modal(&t, cx))
            })
            .when(self.edit.as_ref().is_some_and(|e| e.confirming()), |d| {
                d.child(self.render_confirm(&t, cx))
            })
            .when_some(self.toast.as_ref(), |d, toast| {
                d.child(
                    div()
                        .absolute()
                        .bottom(px(BOTTOMBAR_H + 16.))
                        .left_0()
                        .right_0()
                        .flex()
                        .justify_center()
                        .child(
                            div()
                                .px(px(14.))
                                .py(px(8.))
                                .rounded(px(8.))
                                .bg(if t.dark { t.raised } else { t.text })
                                .text_color(if t.dark { t.text } else { t.bg })
                                .text_size(px(12.))
                                .shadow_lg()
                                .child(if toast.warn {
                                    format!("⚠  {}", toast.text)
                                } else {
                                    format!("✓  {}", toast.text)
                                }),
                        ),
                )
            })
    }
}

impl KubeHuman {
    /// R15, browse B8: connection dot, load state, and when the data was last updated.
    fn status_line(&self, t: &Theme) -> Status {
        let st = self.state();
        // R15, browse B8: when the visible page's data was last updated.
        let browse = self.browse_status();
        let at = match &browse {
            Some(b) => b.fetched_at,
            None => st.and_then(|s| s.snapshot.fetched_at),
        };
        let status = |dot, text: &str, at, color| Status {
            dot,
            busy: false,
            text: text.to_string(),
            at,
            color,
        };
        match st {
            None => status(t.faint, "", None, t.muted),
            Some(s) if s.error.is_some() => status(t.danger, "Not connected", None, t.muted),
            Some(_) if browse.is_some() => {
                let b = browse.as_ref().expect("checked");
                if let Some(n) = b.first_load {
                    Status {
                        busy: true,
                        ..status(t.warn, &format!("Loading… {n} objects"), None, t.muted)
                    }
                } else if b.failed {
                    status(t.warn, "Update failed", at, t.warn)
                } else {
                    status(t.success, "", at, t.muted)
                }
            }
            Some(s) if s.loading && s.incoming.is_none() => {
                let n = s.snapshot.secrets.len()
                    + s.snapshot.config_maps.len()
                    + s.snapshot.workloads.len();
                Status {
                    busy: true,
                    ..status(t.warn, &format!("Loading… {n} objects"), None, t.muted)
                }
            }
            Some(s) if s.refresh_failed.is_some() => status(t.warn, "Update failed", at, t.warn),
            Some(_) => status(t.success, "", at, t.muted),
        }
    }

    fn render_topbar(&self, t: &Theme, cx: &mut Context<Self>) -> impl IntoElement {
        let st = self.state();
        let dot = self.status_line(t).dot;
        // e.g. `gke_project_zone_name` → `name`; the bottom bar shows it in full.
        let ctx_name = self
            .context
            .as_deref()
            .map(short_context)
            .unwrap_or("No context")
            .to_string();
        let scope_label = st.map(|s| s.scope.label()).unwrap_or_default();

        div()
            .id("topbar")
            .flex()
            .flex_none()
            .items_center()
            .h(px(TOPBAR_H))
            .pl(px(TRAFFIC_LIGHTS_W))
            .pr(px(12.))
            .gap(px(PILL_GAP))
            .bg(t.sidebar)
            .border_b_1()
            .border_color(t.border)
            .window_control_area(WindowControlArea::Drag)
            // Dragging an empty part of the bar moves the window; double-click zooms it,
            // and again restores it. Controls occlude, so presses on them don't reach here.
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, ev: &gpui::MouseDownEvent, w, _| {
                    this.moving_window = ev.click_count == 1;
                    if ev.click_count == 2 {
                        w.zoom_window();
                    }
                }),
            )
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, _| this.moving_window = false),
            )
            .on_mouse_move(cx.listener(|this, ev: &gpui::MouseMoveEvent, w, _| {
                if std::mem::take(&mut this.moving_window)
                    && ev.pressed_button == Some(MouseButton::Left)
                {
                    w.start_window_move();
                }
            }))
            .child(
                pill(
                    t,
                    "ctx-pill",
                    CONTEXT_PILL_W,
                    self.popover == Some(Popover::Context),
                )
                .child(div().size(px(8.)).rounded_full().bg(dot).flex_none())
                .child(div().flex_1().truncate().child(ctx_name))
                .child(div().text_color(t.faint).child("▾"))
                .tooltip(ui::tip("Switch context (⌘K)"))
                .occlude()
                .on_click(cx.listener(|this, _, w, cx| this.open_popover(Popover::Context, w, cx))),
            )
            .child(
                pill(
                    t,
                    "ns-pill",
                    NAMESPACE_PILL_W,
                    self.popover == Some(Popover::Namespace),
                )
                .child(div().text_color(t.faint).text_size(px(11.)).child("ns"))
                .child(div().flex_1().truncate().child(scope_label))
                .child(div().text_color(t.faint).child("▾"))
                .occlude()
                .on_click(
                    cx.listener(|this, _, w, cx| this.open_popover(Popover::Namespace, w, cx)),
                ),
            )
            .child(div().flex_1().min_w(px(PILL_GAP)))
            .child(self.render_search_field(t, cx))
            .child(self.link_buttons(t, cx))
            .child(self.sessions_button(t, cx))
            .child(
                ui::icon_button(t, "settings", ui::Icon::Settings, "Settings (⌘,)")
                    .occlude()
                    .on_click(
                        cx.listener(|this, _, w, cx| this.open_popover(Popover::Settings, w, cx)),
                    ),
            )
            .child(self.refresh_button(t, cx))
    }

    /// The search field (R5, IP1) sits in the top bar and grows with the window.
    fn render_search_field(&self, t: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let searching = self.page == Page::Search;
        let has_query = !self.search_input.read(cx).text().is_empty();
        div()
            .id("nav-search")
            .occlude()
            .flex()
            .flex_shrink(1.)
            .flex_basis(px(SEARCH_W))
            .min_w(px(160.))
            .items_center()
            .gap(px(6.))
            .h(px(28.))
            .pl(px(8.))
            .pr(px(4.))
            .rounded(px(7.))
            .border_1()
            .border_color(if searching { t.accent } else { t.border })
            .bg(t.surface)
            .text_size(px(13.))
            .child(
                gpui::svg()
                    .flex_none()
                    .path(ui::Icon::Search.path())
                    .size(px(13.))
                    .text_color(t.faint),
            )
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .child(self.search_input.clone()),
            )
            .map(|d| {
                if has_query {
                    d.child(
                        div()
                            .id("search-clear")
                            .flex()
                            .flex_none()
                            .items_center()
                            .justify_center()
                            .size(px(18.))
                            .rounded_full()
                            .cursor_pointer()
                            .hover(|s| s.bg(t.hover))
                            .tooltip(ui::tip("Clear (Esc)"))
                            .child(
                                gpui::svg()
                                    .path(ui::Icon::Close.path())
                                    .size(px(11.))
                                    .text_color(t.faint),
                            )
                            .on_click(cx.listener(|this, _, w, cx| this.clear_search(w, cx))),
                    )
                } else {
                    d.child(
                        div()
                            .flex_none()
                            .pr(px(4.))
                            .text_size(px(11.))
                            .text_color(t.faint)
                            .child("⌘F"),
                    )
                }
            })
            .tooltip(ui::tip("Search ConfigMaps, Secrets, env vars and IPs"))
            .into_any_element()
    }

    /// K1: an accent line on the top edge of the focused pane.
    fn focus_marker(&self, t: &Theme, window: &Window, cx: &Context<Self>) -> impl IntoElement {
        let cols = &self.settings.columns;
        let list = match self.page {
            Page::TopPods => cols.list.max(420.),
            Page::Search => cols.results,
            _ => cols.list,
        };
        let (left, width) = match self.pane(window, cx) {
            Pane::Sidebar => (0., Some(cols.sidebar)),
            Pane::List => (cols.sidebar, Some(list)),
            Pane::Detail => (cols.sidebar + list, None),
        };
        div()
            .absolute()
            .top_0()
            .left(px(left))
            .h(px(2.))
            .bg(t.accent)
            .map(|d| match width {
                Some(w) => d.w(px(w)),
                None => d.right(px(self.sessions_width())),
            })
    }

    /// The Refresh icon spins while loading and ignores clicks until done.
    fn refresh_button(&self, t: &Theme, cx: &mut Context<Self>) -> AnyElement {
        if !self.is_refreshing() {
            return ui::icon_button(
                t,
                "refresh",
                ui::Icon::Refresh,
                "Refresh all except custom resources (⌘R)",
            )
            .occlude()
            .on_click(cx.listener(|this, _, _, cx| {
                this.reload_logs(cx);
                this.request_refresh_all(cx)
            }))
            .into_any_element();
        }
        div()
            .id("refresh-busy")
            .occlude()
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(px(28.))
            .tooltip(ui::tip("Refreshing…"))
            .child(
                gpui::svg()
                    .path(ui::Icon::Refresh.path())
                    .size(px(15.))
                    .text_color(t.accent)
                    .with_animation(
                        "refresh-spin",
                        Animation::new(Duration::from_millis(900)).repeat(),
                        |svg, delta| {
                            svg.with_transformation(Transformation::rotate(percentage(delta)))
                        },
                    ),
            )
            .into_any_element()
    }

    /// A draggable column edge: zero width, with a wider hit area over the border.
    pub(crate) fn splitter(
        &self,
        col: Column,
        t: &Theme,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let active = self.resizing.is_some_and(|(c, _, _)| c == col);
        let accent = t.accent;
        div().relative().flex_none().w(px(0.)).h_full().child(
            div()
                .id(match col {
                    Column::Sidebar => "split-sidebar",
                    Column::List => "split-list",
                    Column::Results => "split-results",
                    Column::LogInspector => "split-log-inspector",
                    Column::Sessions => "split-sessions",
                })
                .absolute()
                .top_0()
                .bottom_0()
                .left(px(-3.))
                .w(px(6.))
                .cursor(CursorStyle::ResizeLeftRight)
                .group("splitter")
                // A 1px line exactly over the column's border, tinted on hover and drag.
                .child(
                    div()
                        .absolute()
                        .top_0()
                        .bottom_0()
                        .left(px(2.))
                        .w(px(1.))
                        .when(active, |d| d.bg(accent))
                        .group_hover("splitter", move |s| s.bg(accent)),
                )
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, ev: &gpui::MouseDownEvent, _, cx| {
                        cx.stop_propagation();
                        if ev.click_count >= 2 {
                            // Double-click restores the default width.
                            let d = crate::settings::Columns::default().get(col);
                            this.settings.columns.set(col, d);
                            this.settings.save();
                        } else {
                            this.start_resize(col, f32::from(ev.position.x));
                        }
                        cx.notify();
                    }),
                ),
        )
    }

    /// The log inspector's top edge (logs L8): drag to set its height, double-click resets.
    pub(crate) fn row_splitter(
        &self,
        t: &Theme,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let col = Column::LogInspector;
        let active = self.resizing.is_some_and(|(c, _, _)| c == col);
        let accent = t.accent;
        div().relative().flex_none().h(px(0.)).w_full().child(
            div()
                .id("split-log-inspector")
                .absolute()
                .left_0()
                .right_0()
                .top(px(-3.))
                .h(px(6.))
                .cursor(CursorStyle::ResizeUpDown)
                .group("row-splitter")
                .child(
                    div()
                        .absolute()
                        .left_0()
                        .right_0()
                        .top(px(2.))
                        .h(px(1.))
                        .when(active, |d| d.bg(accent))
                        .group_hover("row-splitter", move |s| s.bg(accent)),
                )
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, ev: &gpui::MouseDownEvent, _, cx| {
                        cx.stop_propagation();
                        if ev.click_count >= 2 {
                            let d = crate::settings::Columns::default().get(col);
                            this.settings.columns.set(col, d);
                            this.settings.save();
                        } else {
                            this.start_resize(col, f32::from(ev.position.y));
                        }
                        cx.notify();
                    }),
                ),
        )
    }

    /// kubectl-context K1/K4: (kubectl's context, ours) when they differ.
    fn kubectl_mismatch(&self) -> Option<(String, String)> {
        let ours = self.context.as_ref()?;
        let kubectl = self.kubectl_context.as_ref()?;
        (kubectl != ours).then(|| (kubectl.clone(), ours.clone()))
    }

    /// A slim status bar: the full context and cluster names, load state, last update.
    fn render_bottombar(&self, t: &Theme, cx: &mut Context<Self>) -> impl IntoElement {
        let status = self.status_line(t);
        let live = self.live_status();
        let why_not = live
            .as_ref()
            .filter(|l| l.label.is_none())
            .and_then(|l| l.tip.clone());
        let info = self.context.as_ref().and_then(|name| {
            self.configs
                .as_ref()
                .and_then(|c| c.contexts.iter().find(|x| &x.name == name))
        });
        div()
            .id("bottombar")
            .flex()
            .flex_none()
            .items_center()
            .gap(px(8.))
            .h(px(BOTTOMBAR_H))
            .px(px(10.))
            .bg(t.sidebar)
            .border_t_1()
            .border_color(t.border)
            .text_size(px(11.))
            .text_color(t.muted)
            .map(|d| {
                if status.busy {
                    d.child(ui::spinner("status-spin", 11., status.dot))
                } else {
                    d.child(div().flex_none().size(px(6.)).rounded_full().bg(status.dot))
                }
            })
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_w(px(0.))
                    .gap(px(6.))
                    .overflow_hidden()
                    .child(
                        div()
                            .id("bottom-context")
                            .flex_none()
                            .text_color(t.text)
                            .cursor_pointer()
                            .hover(|s| s.text_color(t.accent))
                            .tooltip(ui::tip("Cluster info (⌘I)"))
                            .child(self.context.clone().unwrap_or_else(|| "No context".into()))
                            .on_click(cx.listener(|this, _, w, cx| {
                                this.open_popover(Popover::ClusterInfo, w, cx)
                            })),
                    )
                    .when_some(
                        info.filter(|i| !i.cluster.is_empty() && i.cluster != i.name),
                        |d, i| {
                            d.child(div().flex_none().text_color(t.faint).child("cluster"))
                                .child(div().truncate().child(i.cluster.clone()))
                        },
                    ),
            )
            .when_some(self.kubectl_mismatch(), |d, (kubectl, ours)| {
                d.child(
                    div()
                        .id("bottom-kubectl")
                        .flex()
                        .flex_none()
                        .items_center()
                        .gap(px(4.))
                        .text_color(t.warn)
                        .cursor_pointer()
                        .hover(|s| s.underline())
                        .tooltip(ui::tip_text(format!(
                            "kubectl is on another context. Click to copy:\n{}",
                            kh_kube::use_context_command(&ours)
                        )))
                        .child(
                            gpui::svg()
                                .path(ui::Icon::Warn.path())
                                .size(px(11.))
                                .text_color(t.warn),
                        )
                        .child(format!("kubectl: {kubectl}"))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.copy_text(
                                "kubectl command".into(),
                                kh_kube::use_context_command(&ours),
                                cx,
                            )
                        })),
                )
            })
            .when(self.settings.refresh_secs > 0, |d| {
                d.child(div().flex_none().text_color(t.faint).child(format!(
                    "Auto {}",
                    crate::settings::refresh_label(self.settings.refresh_secs)
                )))
            })
            .when(!status.text.is_empty(), |d| {
                d.child(
                    div()
                        .flex_none()
                        .text_color(status.color)
                        .child(status.text),
                )
            })
            // LU5: whether the page follows the cluster.
            .when_some(live, |d, live| {
                d.children(live.label.map(|label| {
                    div()
                        .id("bottom-live")
                        .flex_none()
                        .text_color(if live.warn { t.warn } else { t.success })
                        .when_some(live.tip, |d, tip| d.tooltip(ui::tip_text(tip)))
                        .child(label)
                }))
            })
            // R15: just the time; hover for the full date and time.
            .when_some(status.at, |d, at| {
                d.child(
                    div()
                        .id("bottom-updated")
                        .flex()
                        .flex_none()
                        .items_center()
                        .gap(px(4.))
                        .text_color(status.color)
                        .tooltip(ui::tip_text(match why_not {
                            Some(why) => format!("Updated {}\n{why}", full_time(at)),
                            None => format!("Updated {}", full_time(at)),
                        }))
                        .child(
                            gpui::svg()
                                .path(ui::Icon::Clock.path())
                                .size(px(11.))
                                .text_color(status.color),
                        )
                        .child(local_time(at)),
                )
            })
    }

    /// Browse B1: a search field on top, then kinds in sections.
    fn render_sidebar(&self, t: &Theme, cx: &mut Context<Self>) -> impl IntoElement {
        let snap = self.snapshot();
        let count = |page: Page| -> Option<usize> {
            match page {
                // R16: skipped secrets aren't "0 secrets".
                Page::Secrets => self
                    .state()
                    .filter(|s| !s.secrets_skipped())
                    // Still loading isn't "0 secrets" either.
                    .filter(|s| !(s.loading && s.snapshot.secrets.is_empty()))
                    .map(|s| s.snapshot.secrets.len()),
                Page::ConfigMaps => snap.map(|s| s.config_maps.len()),
                Page::Helm => self.helm_count(),
                p => p
                    .primary()
                    .and_then(|r| self.list_state(&r))
                    // A count from another namespace scope would mislead.
                    .filter(|l| {
                        let scope = self.state().map(|s| &s.scope);
                        (l.loaded || !l.items.is_empty())
                            && (!p.primary().is_some_and(|r| r.namespaced)
                                || l.scope.as_ref() == scope)
                    })
                    .map(|l| self.page_items(p, l).len()),
            }
        };
        let pinned = self.pinned_types();
        // B5a: an open pinned type takes the highlight from its picker page.
        let on_pin = self.page.is_picker()
            && self
                .custom_type
                .as_ref()
                .is_some_and(|c| pinned.contains(c));
        let item = |id: &'static str, icon: ui::Icon, label: &'static str, page: Page| {
            let active = self.page == page && !(page.is_picker() && on_pin);
            let fg = if active { t.accent } else { t.muted };
            div()
                .id(id)
                .flex()
                .flex_none()
                .items_center()
                .gap(px(9.))
                .h(px(28.))
                .px(px(8.))
                .rounded(px(6.))
                .cursor_pointer()
                .text_size(px(13.))
                .text_color(if active { t.text } else { t.muted })
                .when(active, |d| d.bg(t.selected).font_weight(FontWeight::MEDIUM))
                .when(!active, |d| d.hover(|s| s.bg(t.hover).text_color(t.text)))
                .child(
                    gpui::svg()
                        .flex_none()
                        .path(icon.path())
                        .size(px(15.))
                        .text_color(fg),
                )
                .child(div().flex_1().truncate().child(label))
                // R16: secrets wait for "Load all secrets"; a warning in place of the count.
                .when(
                    matches!(page, Page::Secrets | Page::Helm)
                        && self.state().is_some_and(|s| s.secrets_skipped()),
                    |d| {
                        d.child(
                            div()
                                .id(gpui::SharedString::from(format!("{id}-skipped")))
                                .flex_none()
                                .tooltip(ui::tip("Secrets not loaded for all namespaces"))
                                .child(
                                    gpui::svg()
                                        .path(ui::Icon::Warn.path())
                                        .size(px(12.))
                                        .text_color(t.warn),
                                ),
                        )
                    },
                )
                // B13: a spinner in place of the count while the kind loads.
                .when(self.page_loading(page), |d| {
                    d.child(ui::spinner(
                        gpui::SharedString::from(format!("{id}-spin")),
                        11.,
                        if active { t.accent } else { t.faint },
                    ))
                })
                .when_some(count(page).filter(|_| !self.page_loading(page)), |d, n| {
                    d.child(
                        div()
                            .flex_none()
                            .text_size(px(11.))
                            .text_color(if active { t.accent } else { t.faint })
                            .child(n.to_string()),
                    )
                })
                .on_click(cx.listener(move |this, _, w, cx| this.show_page(page, w, cx)))
        };
        let rule = || {
            div()
                .flex_none()
                .h(px(1.))
                .mx(px(8.))
                .my(px(6.))
                .bg(t.border)
        };

        let mut footer: Vec<AnyElement> = Vec::new();
        if let Some(st) = self.state() {
            let s = &st.snapshot;
            if !s.no_access.is_empty() {
                let n = s.no_access.len();
                footer.push(
                    ui::warn_line(
                        t,
                        11.,
                        format!(
                            "No access in {n} namespace{}",
                            if n == 1 { "" } else { "s" }
                        ),
                    )
                    .into_any_element(),
                );
            }
            for w in st.warnings.iter().take(3) {
                footer.push(
                    ui::warn_line(t, 11., div().line_clamp(2).child(w.message.clone()))
                        .into_any_element(),
                );
            }
        }

        // Keyboard K4: the sidebar follows the Go menu's page table.
        let mut nav_items: Vec<AnyElement> = Vec::new();
        let mut section = 0;
        for p in &PAGES {
            if p.section != section {
                section = p.section;
                nav_items.push(rule().into_any_element());
                if section == crate::keys::OTHERS {
                    nav_items.push(
                        div()
                            .flex_none()
                            .px(px(8.))
                            .pt(px(4.))
                            .pb(px(4.))
                            .child(ui::label(t, "OTHERS"))
                            .into_any_element(),
                    );
                }
            }
            nav_items.push(item(p.id, p.icon, p.label, p.page).into_any_element());
            // B5a: pinned types, indented under their picker page.
            if p.page.is_picker() {
                for (i, r) in self.pins_for(p.page).into_iter().enumerate() {
                    let r = &r;
                    let active = on_pin && self.custom_type.as_ref() == Some(r);
                    let target = r.clone();
                    nav_items.push(
                        div()
                            .id((
                                if p.page == Page::BuiltIn {
                                    "nav-pin-builtin"
                                } else {
                                    "nav-pin"
                                },
                                i,
                            ))
                            .flex()
                            .flex_none()
                            .items_center()
                            .gap(px(7.))
                            .h(px(26.))
                            .pl(px(32.))
                            .pr(px(8.))
                            .rounded(px(6.))
                            .cursor_pointer()
                            .text_size(px(12.))
                            .text_color(if active { t.text } else { t.muted })
                            .when(active, |d| d.bg(t.selected).font_weight(FontWeight::MEDIUM))
                            .when(!active, |d| d.hover(|s| s.bg(t.hover).text_color(t.text)))
                            .tooltip(ui::tip_text(format!("{} · {}", r.kind, r.group)))
                            .child(
                                gpui::svg()
                                    .flex_none()
                                    .path(ui::Icon::StarFilled.path())
                                    .size(px(11.))
                                    .text_color(if active { t.accent } else { t.faint }),
                            )
                            .child(div().flex_1().truncate().child(r.kind.clone()))
                            .on_click(cx.listener(move |this, _, w, cx| {
                                this.open_pinned(target.clone(), w, cx)
                            }))
                            .into_any_element(),
                    );
                }
            }
        }

        div()
            .flex()
            .flex_col()
            .flex_none()
            .w(px(self.settings.columns.sidebar))
            .h_full()
            .bg(t.sidebar)
            .border_r_1()
            .border_color(t.border)
            .child(
                self.scrollbars(
                    t,
                    "sb-nav",
                    &self.nav_scroll,
                    div()
                        .id("nav")
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_h(px(0.))
                        .overflow_y_scroll()
                        .track_scroll(&self.nav_scroll)
                        .px(px(10.))
                        .pt(px(10.))
                        .pb(px(10.))
                        .gap(px(1.))
                        .children(nav_items),
                    cx,
                ),
            )
            .when(!footer.is_empty(), |d| {
                d.child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_none()
                        .gap(px(6.))
                        .p(px(14.))
                        .text_size(px(11.))
                        .children(footer),
                )
            })
    }

    fn render_main(&self, t: &Theme, cx: &mut Context<Self>) -> AnyElement {
        if let Some(e) = &self.load_error {
            return error_card(
                t,
                e.kind.title(),
                &e.message,
                Self::error_hint(e.kind),
                None,
                cx,
            );
        }
        if self.context.is_none() {
            return centered_note(
                t,
                "No contexts found",
                "Add a cluster to your kubeconfig (KUBECONFIG or ~/.kube/config).",
            );
        }
        if let Some(st) = self.state()
            && let Some(e) = &st.error
        {
            return error_card(
                t,
                e.kind.title(),
                &e.message,
                Self::error_hint(e.kind),
                Some("retry"),
                cx,
            );
        }
        match self.page {
            Page::Secrets => self
                .render_store_page(Kind::Secret, t, cx)
                .into_any_element(),
            Page::ConfigMaps => self
                .render_store_page(Kind::ConfigMap, t, cx)
                .into_any_element(),
            Page::Search => self.render_search_page(t, cx).into_any_element(),
            Page::TopPods => self.render_top_pods(t, cx),
            Page::Helm => self.render_helm_page(t, cx),
            _ => self.render_browse_page(t, cx),
        }
    }

    fn render_popover(&self, p: Popover, t: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let (left, body) = match p {
            Popover::Context => (
                TRAFFIC_LIGHTS_W,
                self.render_context_list(t, cx).into_any_element(),
            ),
            Popover::Namespace => (
                TRAFFIC_LIGHTS_W + CONTEXT_PILL_W + PILL_GAP,
                self.render_namespace_list(t, cx).into_any_element(),
            ),
            Popover::Settings => return self.render_settings(t, cx),
            Popover::Shortcuts => return self.render_shortcuts(t, cx),
            Popover::ClusterInfo => return self.render_cluster_info(t, cx),
            Popover::CronTimeline => return self.render_cron_timeline(t, cx),
        };
        div()
            .absolute()
            .inset_0()
            .child(
                div()
                    .id("backdrop")
                    .absolute()
                    .inset_0()
                    .occlude()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _, w, cx| this.close_popover(w, cx)),
                    ),
            )
            .child(
                div()
                    .id("popover")
                    .occlude()
                    .absolute()
                    .top(px(TOPBAR_H - 4.))
                    .left(px(left))
                    // Full context names can be long (gke_project_zone_name).
                    .w(px(if p == Popover::Context { 520. } else { 380. }))
                    .max_h(px(460.))
                    .flex()
                    .flex_col()
                    .bg(t.raised)
                    .border_1()
                    .border_color(t.border_strong)
                    .rounded(px(10.))
                    .shadow_lg()
                    .overflow_hidden()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .h(px(40.))
                            .px(px(12.))
                            .border_b_1()
                            .border_color(t.border)
                            .child(
                                gpui::svg()
                                    .flex_none()
                                    .path(ui::Icon::Search.path())
                                    .size(px(13.))
                                    .text_color(t.faint),
                            )
                            .child(self.picker_input.clone()),
                    )
                    .child(body),
            )
            .into_any_element()
    }

    /// Settings sheet (⌘,): options that rarely change. Esc or a click outside closes it.
    fn render_settings(&self, t: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let current = self.settings.refresh_secs;
        let clear = self.settings.clear_clipboard;
        let columns_default = self.settings.columns == crate::settings::Columns::default();
        let row = |title: &'static str, hint: &'static str| {
            div().flex().items_center().gap(px(16.)).py(px(12.)).child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w(px(0.))
                    .gap(px(2.))
                    .child(div().text_color(t.text).child(title))
                    .child(div().text_size(px(11.)).text_color(t.muted).child(hint)),
            )
        };
        let segmented = div()
            .flex()
            .flex_none()
            .p(px(2.))
            .gap(px(2.))
            .rounded(px(7.))
            .bg(t.surface)
            .border_1()
            .border_color(t.border_strong)
            .children(
                crate::settings::REFRESH_CHOICES
                    .iter()
                    .map(|&(secs, label)| {
                        let on = secs == current;
                        div()
                            .id(("refresh-every", secs as usize))
                            .px(px(9.))
                            .py(px(3.))
                            .rounded(px(5.))
                            .text_size(px(12.))
                            .cursor_pointer()
                            .when(on, |d| d.bg(t.accent).text_color(t.accent_text))
                            .when(!on, |d| d.text_color(t.muted).hover(|s| s.bg(t.hover)))
                            .child(label)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.set_refresh_interval(secs, cx)
                            }))
                    }),
            );
        let button = |id: &'static str, label: &'static str| {
            div()
                .id(id)
                .flex_none()
                .px(px(10.))
                .py(px(4.))
                .rounded(px(6.))
                .border_1()
                .border_color(t.border_strong)
                .text_size(px(12.))
                .child(label)
        };
        let reset = button("reset-columns", "Reset")
            .when(columns_default, |d| d.text_color(t.faint))
            .when(!columns_default, |d| {
                d.cursor_pointer()
                    .hover(|s| s.bg(t.hover))
                    .on_click(cx.listener(|this, _, _, cx| this.reset_columns(cx)))
            });
        let keep = self.settings.keep_running;
        let on_close = div()
            .flex()
            .flex_none()
            .p(px(2.))
            .gap(px(2.))
            .rounded(px(7.))
            .bg(t.surface)
            .border_1()
            .border_color(t.border_strong)
            .children(
                [(false, "Quit"), (true, "Keep in Dock")].map(|(value, label)| {
                    let on = value == keep;
                    div()
                        .id(("on-close", value as usize))
                        .px(px(9.))
                        .py(px(3.))
                        .rounded(px(5.))
                        .text_size(px(12.))
                        .cursor_pointer()
                        .when(on, |d| d.bg(t.accent).text_color(t.accent_text))
                        .when(!on, |d| d.text_color(t.muted).hover(|s| s.bg(t.hover)))
                        .child(label)
                        .on_click(
                            cx.listener(move |this, _, _, cx| this.set_keep_running(value, cx)),
                        )
                }),
            );
        let clear_cache = button("clear-cache", "Clear")
            .cursor_pointer()
            .hover(|s| s.bg(t.hover))
            .on_click(cx.listener(|this, _, w, cx| this.clear_cache(w, cx)));
        let confirm = self.confirm_reset;
        let reset_settings = button(
            "reset-settings",
            if confirm { "Click to confirm" } else { "Reset" },
        )
        .cursor_pointer()
        .hover(|s| s.bg(t.hover))
        .when(confirm, |d| d.text_color(t.danger).border_color(t.danger))
        .on_click(cx.listener(|this, _, w, cx| this.reset_settings(w, cx)));
        let section = |name: &'static str| div().pt(px(14.)).child(ui::label(t, name));
        let content = div()
            .id("settings-body")
            .flex()
            .flex_col()
            .flex_1()
            .min_h(px(0.))
            .overflow_y_scroll()
            .track_scroll(&self.settings_scroll)
            .px(px(18.))
            .pb(px(6.))
            .child(section("DATA"))
            .child(
                row(
                    "Live updates",
                    "Follow changes on the open page as they happen. Not for Secrets.",
                )
                .child(
                    div()
                        .id("live-updates")
                        .cursor_pointer()
                        .child(ui::checkbox(t, !self.settings.live_off))
                        .on_click(cx.listener(|this, _, _, cx| this.toggle_live(cx))),
                ),
            )
            .child(
                row(
                    "Auto-refresh",
                    "Re-fetch what isn't live in the background.",
                )
                .child(segmented),
            )
            .child(ui::divider(t))
            .child(section("CLIPBOARD"))
            .child(
                row(
                    "Clear copied secrets after 30s",
                    "Only if nothing else was copied since.",
                )
                .child(
                    div()
                        .id("clear-clipboard")
                        .cursor_pointer()
                        .child(ui::checkbox(t, clear))
                        .on_click(cx.listener(|this, _, _, cx| this.toggle_clear_clipboard(cx))),
                ),
            )
            .child(ui::divider(t))
            .child(section("LAYOUT"))
            .child(row("Column widths", "Drag column edges to resize.").child(reset))
            .child(ui::divider(t))
            .child(section("WINDOW"))
            .child(
                row(
                    "When the window closes",
                    "Keep in Dock: click the Dock icon to reopen.",
                )
                .child(on_close),
            )
            .child(ui::divider(t))
            .child(section("RESET"))
            .child(
                row(
                    "Cached data",
                    "Drop loaded data and cluster connections, then reload.",
                )
                .child(clear_cache),
            )
            .child(
                row(
                    "All settings",
                    "Restore defaults and delete the settings file.",
                )
                .child(reset_settings),
            );
        let body = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h(px(0.))
            .child(self.scrollbars(t, "sb-settings", &self.settings_scroll, content, cx))
            .child(
                div()
                    .flex_none()
                    .px(px(18.))
                    .py(px(10.))
                    .border_t_1()
                    .border_color(t.border)
                    .text_size(px(11.))
                    .text_color(t.faint)
                    .child(format!("kubehuman {}", crate::about::VERSION)),
            );
        self.sheet(t, "settings", "Settings", 500., body.into_any_element(), cx)
    }

    /// A centred modal sheet with a title and a close button. Esc or a click outside closes it.
    pub(crate) fn sheet(
        &self,
        t: &Theme,
        id: &'static str,
        title: &'static str,
        width: f32,
        body: AnyElement,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        self.sheet_frame(t, id, title, SheetSize::Width(width), body, cx)
    }

    /// A sheet that fills the window but for a margin, with `header` beside the title
    /// (cron-timeline T1).
    pub(crate) fn sheet_full(
        &self,
        t: &Theme,
        id: &'static str,
        title: &'static str,
        header: AnyElement,
        body: AnyElement,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        self.sheet_frame(t, id, title, SheetSize::Full(header), body, cx)
    }

    fn sheet_frame(
        &self,
        t: &Theme,
        id: &'static str,
        title: &'static str,
        size: SheetSize,
        body: AnyElement,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        const MARGIN: f32 = 28.;
        let (width, header) = match size {
            SheetSize::Width(w) => (Some(w), None),
            SheetSize::Full(h) => (None, Some(h)),
        };
        // A column with a margin, so a sheet taller than the window shrinks to fit
        // and its body scrolls.
        div()
            .absolute()
            .inset_0()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .py(px(MARGIN))
            .child(
                div()
                    .id("sheet-backdrop")
                    .absolute()
                    .inset_0()
                    .occlude()
                    .bg(gpui::black().opacity(if t.dark { 0.45 } else { 0.18 }))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _, w, cx| this.close_popover(w, cx)),
                    ),
            )
            .child(
                div()
                    .id(id)
                    .occlude()
                    .map(|d| match width {
                        Some(w) => d.w(px(w)).max_h(px(620.)).min_h(px(0.)),
                        None => d
                            .absolute()
                            .top(px(MARGIN))
                            .bottom(px(MARGIN))
                            .left(px(MARGIN))
                            .right(px(MARGIN)),
                    })
                    .flex()
                    .flex_col()
                    .bg(t.raised)
                    .border_1()
                    .border_color(t.border_strong)
                    .rounded(px(12.))
                    .shadow_lg()
                    .overflow_hidden()
                    .child(
                        div()
                            .flex()
                            .flex_none()
                            .items_center()
                            // Full sheets get a slim bar; their tabs fill its height.
                            .h(px(if width.is_none() { 36. } else { 44. }))
                            .pl(px(18.))
                            .pr(px(8.))
                            .border_b_1()
                            .border_color(t.border_strong)
                            // Full sheets have tabs: a darker header lets the open one stand out.
                            .when(width.is_none(), |d| {
                                d.bg(if t.dark { t.surface } else { t.sidebar })
                            })
                            // A full sheet's header brings its own title (cron-timeline T1b).
                            .when(header.is_none(), |d| {
                                d.child(
                                    div()
                                        .flex_1()
                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                        .child(title),
                                )
                            })
                            .children(header.map(|h| {
                                div()
                                    .flex()
                                    .flex_1()
                                    .min_w(px(0.))
                                    .h_full()
                                    .items_center()
                                    .pr(px(8.))
                                    .child(h)
                            }))
                            .child(
                                ui::icon_button(t, "sheet-close", ui::Icon::Close, "Close (Esc)")
                                    .on_click(
                                        cx.listener(|this, _, w, cx| this.close_popover(w, cx)),
                                    ),
                            ),
                    )
                    .child(body),
            )
            .into_any_element()
    }

    fn render_context_list(&self, t: &Theme, cx: &mut Context<Self>) -> impl IntoElement {
        let items = self.context_matches(cx);
        let current = self.context.clone();
        div()
            .id("ctx-list")
            .flex()
            .flex_col()
            .p(px(6.))
            .overflow_y_scroll()
            .when(items.is_empty(), |d| {
                d.child(
                    div()
                        .p(px(12.))
                        .text_color(t.faint)
                        .child("No matching contexts"),
                )
            })
            .children(items.into_iter().enumerate().map(|(i, c)| {
                let active = current.as_deref() == Some(c.name.as_str());
                let name = c.name.clone();
                div()
                    .id(("ctx", i))
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .px(px(10.))
                    .py(px(7.))
                    .rounded(px(6.))
                    .cursor_pointer()
                    .when(i == self.picker_index, |d| d.bg(t.hover))
                    .hover(|s| s.bg(t.hover))
                    .child(div().w(px(12.)).text_color(t.accent).child(if active {
                        "✓"
                    } else {
                        ""
                    }))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w(px(0.))
                            .child(div().child(c.name.clone()))
                            // GKE and others name the cluster like the context: show it once.
                            .when(!c.cluster.is_empty() && c.cluster != c.name, |d| {
                                d.child(
                                    div()
                                        .text_size(px(11.))
                                        .text_color(t.faint)
                                        .child(c.cluster.clone()),
                                )
                            }),
                    )
                    // Manage M11: × asks, a second click deletes. Not on the active one.
                    .when(!active, |d| {
                        let del = c.name.clone();
                        // M11: quiet until the × itself is hovered, so it doesn't invite a delete.
                        let group = gpui::SharedString::from(format!("ctx-del-{i}"));
                        d.child(
                            div()
                                .id(("ctx-del", i))
                                .group(group.clone())
                                .flex()
                                .flex_none()
                                .items_center()
                                .justify_center()
                                .h(px(22.))
                                .rounded(px(5.))
                                .cursor_pointer()
                                .occlude()
                                .w(px(22.))
                                .hover(|s| s.bg(t.danger_soft))
                                .tooltip(ui::tip("Delete context from kubeconfig"))
                                .child(
                                    gpui::svg()
                                        .path(ui::Icon::Close.path())
                                        .size(px(12.))
                                        .text_color(t.faint)
                                        .group_hover(group, |s| s.text_color(t.danger)),
                                )
                                .on_click(cx.listener(move |this, _, w, cx| {
                                    cx.stop_propagation();
                                    this.ask_delete_context(del.clone(), w, cx)
                                })),
                        )
                    })
                    .on_click(
                        cx.listener(move |this, _, w, cx| this.pick_context(name.clone(), w, cx)),
                    )
            }))
    }

    fn render_namespace_list(&self, t: &Theme, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(st) = self.state() else {
            return div().into_any_element();
        };
        let items = self.namespace_matches(cx);
        let forbidden = st.snapshot.namespaces == Namespaces::Forbidden;
        let unknown = st.snapshot.namespaces == Namespaces::Unknown;
        let is_all = st.scope.is_all();
        div()
            .flex()
            .flex_col()
            .min_h(px(0.))
            .child(
                div()
                    .id("ns-list")
                    .flex()
                    .flex_col()
                    .p(px(6.))
                    .max_h(px(340.))
                    .overflow_y_scroll()
                    .child(
                        ns_row(t, "ns-all", is_all, "All namespaces", None).on_click(cx.listener(
                            |this, _, _, cx| {
                                this.set_scope(kh_core::NamespaceScope::All, cx);
                            },
                        )),
                    )
                    .child(div().my(px(4.)).child(ui::divider(t)))
                    .when(forbidden, |d| {
                        d.child(
                            div()
                                .px(px(10.))
                                .py(px(6.))
                                .text_size(px(12.))
                                .text_color(t.muted)
                                .child(
                                    "You can't list namespaces in this cluster. \
                                     Type a name above and press Enter to add it.",
                                ),
                        )
                    })
                    .when(unknown && items.is_empty(), |d| {
                        d.child(
                            div()
                                .px(px(10.))
                                .py(px(6.))
                                .text_color(t.faint)
                                .child("Namespaces load after connecting."),
                        )
                    })
                    .children(items.into_iter().enumerate().map(|(i, ns)| {
                        let checked = !is_all && st.scope.includes(&ns);
                        let no_access = st.snapshot.no_access.contains_key(&ns);
                        let name = ns.clone();
                        ns_row(t, ("ns", i), checked, ns, no_access.then_some("no access"))
                            .when(i == self.picker_index, |d| d.bg(t.hover))
                            .on_click(
                                cx.listener(move |this, _, _, cx| this.toggle_namespace(&name, cx)),
                            )
                    })),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .px(px(12.))
                    .py(px(8.))
                    .border_t_1()
                    .border_color(t.border)
                    .child(
                        div()
                            .flex_1()
                            .text_size(px(11.))
                            .text_color(t.faint)
                            .child("Saved for this context"),
                    )
                    .child(
                        ui::button(t, "ns-done", "Apply", ButtonKind::Primary)
                            .on_click(cx.listener(|this, _, w, cx| this.close_popover(w, cx))),
                    ),
            )
            .into_any_element()
    }
}

/// Local time of a Unix timestamp: `14:32:05` today, `Dec 9 14:32` otherwise.
fn local_time(unix: i64) -> String {
    let tz = jiff::tz::TimeZone::system();
    let Ok(ts) = jiff::Timestamp::from_second(unix) else {
        return String::new();
    };
    let at = ts.to_zoned(tz.clone());
    let today = jiff::Timestamp::now().to_zoned(tz).date();
    if at.date() == today {
        at.strftime("%H:%M:%S").to_string()
    } else {
        at.strftime("%b %-d %H:%M").to_string()
    }
}

/// e.g. `2026-12-10 22:45:01 +07`.
fn full_time(unix: i64) -> String {
    jiff::Timestamp::from_second(unix)
        .map(|ts| {
            ts.to_zoned(jiff::tz::TimeZone::system())
                .strftime("%Y-%m-%d %H:%M:%S %Z")
                .to_string()
        })
        .unwrap_or_default()
}

/// The bottom bar's status (R15).
struct Status {
    dot: gpui::Rgba,
    /// First load in progress: a spinner in place of the dot.
    busy: bool,
    text: String,
    at: Option<i64>,
    color: gpui::Rgba,
}

fn pill(t: &Theme, id: &'static str, width: f32, open: bool) -> gpui::Stateful<Div> {
    div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .gap(px(8.))
        .w(px(width))
        .h(px(28.))
        .px(px(10.))
        .rounded(px(7.))
        .border_1()
        .border_color(if open { t.accent } else { t.border_strong })
        .bg(t.surface)
        .text_size(px(12.))
        .font_weight(FontWeight::MEDIUM)
        .cursor_pointer()
        .hover(|s| s.bg(t.hover))
}

fn ns_row(
    t: &Theme,
    id: impl Into<gpui::ElementId>,
    checked: bool,
    label: impl Into<gpui::SharedString>,
    tag: Option<&'static str>,
) -> gpui::Stateful<Div> {
    div()
        .id(id)
        .flex()
        .items_center()
        .gap(px(10.))
        .px(px(10.))
        .py(px(6.))
        .rounded(px(6.))
        .cursor_pointer()
        .hover(|s| s.bg(t.hover))
        .child(ui::checkbox(t, checked))
        .child(div().flex_1().truncate().child(label.into()))
        .when_some(tag, |d, tag| d.child(ui::badge(tag, t.warn, t.warn_soft)))
}

/// A "Loading…" title also gets a spinner above it.
pub fn centered_note(t: &Theme, title: &str, body: &str) -> AnyElement {
    let loading = title.starts_with("Loading");
    div()
        .flex()
        .flex_1()
        .flex_col()
        .items_center()
        .justify_center()
        .gap(px(6.))
        .p(px(24.))
        .when(loading, |d| {
            d.child(
                div()
                    .mb(px(4.))
                    .child(ui::spinner("note-spin", 20., t.faint)),
            )
        })
        .child(
            div()
                .text_size(px(14.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(t.muted)
                .child(title.to_string()),
        )
        .child(
            div()
                .max_w(px(420.))
                .text_size(px(12.))
                .text_color(t.faint)
                .text_center()
                .child(body.to_string()),
        )
        .into_any_element()
}

/// R4: a readable error; the rest of the app stays usable.
fn error_card(
    t: &Theme,
    title: &str,
    message: &str,
    hint: &str,
    retry: Option<&'static str>,
    cx: &mut Context<KubeHuman>,
) -> AnyElement {
    div()
        .flex()
        .flex_1()
        .items_center()
        .justify_center()
        .p(px(24.))
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(10.))
                .max_w(px(520.))
                .p(px(20.))
                .rounded(px(10.))
                .border_1()
                .border_color(t.border)
                .bg(t.raised)
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .child(div().size(px(8.)).rounded_full().bg(t.danger))
                        .child(
                            div()
                                .text_size(px(15.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(title.to_string()),
                        ),
                )
                .child(
                    div()
                        .text_size(px(12.))
                        .text_color(t.muted)
                        .font_family(crate::theme::MONO)
                        .line_clamp(8)
                        .child(message.to_string()),
                )
                .child(div().text_size(px(12.)).child(hint.to_string()))
                .when_some(retry, |d, id| {
                    d.child(
                        div()
                            .flex()
                            .gap(px(8.))
                            .pt(px(4.))
                            .child(
                                ui::button(t, id, "Try again", ButtonKind::Primary)
                                    .on_click(cx.listener(|this, _, _, cx| this.refresh(cx))),
                            )
                            .child(
                                ui::button(
                                    t,
                                    "switch-ctx",
                                    "Switch context",
                                    ButtonKind::Secondary,
                                )
                                .on_click(cx.listener(
                                    |this, _, w, cx| this.open_popover(Popover::Context, w, cx),
                                )),
                            ),
                    )
                }),
        )
        .into_any_element()
}

/// The part after the last `_`, or the whole name if that part is empty.
fn short_context(name: &str) -> &str {
    match name.rsplit('_').next() {
        Some(last) if !last.is_empty() => last,
        _ => name,
    }
}

/// A sheet's size: a fixed width, or the whole window with controls beside the title.
enum SheetSize {
    Width(f32),
    Full(AnyElement),
}

#[cfg(test)]
mod tests {
    use super::short_context;

    #[test]
    fn short_context_keeps_last_part() {
        assert_eq!(short_context("gke_my-proj_europe-west1_prod"), "prod");
        assert_eq!(short_context("demo-cluster"), "demo-cluster");
        assert_eq!(short_context("trailing_"), "trailing_");
    }
}
