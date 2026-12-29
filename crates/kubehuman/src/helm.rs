//! Helm releases ([helm spec](../../../intent/helm/spec.md)). View only.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use gpui::{AnyElement, App, Context, Div, FontWeight, Task, Window, div, prelude::*, px};
use gpui::{point, uniform_list};
use kh_core::browse::Status;
use kh_core::helm::{self, Release, ReleaseRef, Values};
use kh_core::text::{age, find_ci, now_unix};

use crate::app::{KubeHuman, Page};
use crate::browse::{status_chip, tab_button};
use crate::settings::Column;
use crate::theme::Theme;
use crate::ui;
use crate::view::centered_note;

const ROW_H: f32 = 54.;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum HelmTab {
    #[default]
    Chart,
    Values,
}

/// The two blocks of the Values tab (HE6).
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub enum Block {
    User,
    All,
}

/// The release in the detail pane, and which blocks are revealed (HE7).
pub struct HelmOpen {
    namespace: String,
    name: String,
    tab: HelmTab,
    revealed: HashSet<Block>,
}

impl HelmOpen {
    fn is(&self, r: &ReleaseRef) -> bool {
        self.namespace == r.secret.namespace && self.name == r.name
    }
}

/// Context, namespace, Secret name and `resourceVersion`.
type CacheKey = (String, String, String, Option<String>);
type Decoded = Result<Arc<Release>, String>;

/// Decoded releases, kept only while the page is shown.
#[derive(Default)]
pub struct HelmState {
    pub open: Option<HelmOpen>,
    decoded: HashMap<CacheKey, Decoded>,
    task: Option<Task<()>>,
}

impl KubeHuman {
    /// Decodes what the page shows and isn't decoded yet; drops what it no longer shows.
    pub(crate) fn sync_helm(&mut self, cx: &mut Context<Self>) {
        if self.page != Page::Helm {
            self.helm = HelmState::default();
            return;
        }
        let want: Vec<(CacheKey, ReleaseRef)> = self
            .all_releases()
            .into_iter()
            .filter_map(|r| Some((self.helm_key(&r)?, r)))
            .collect();
        let keys: HashSet<&CacheKey> = want.iter().map(|(k, _)| k).collect();
        self.helm.decoded.retain(|k, _| keys.contains(k));
        if self.helm.task.is_some() {
            return;
        }
        let todo: Vec<(CacheKey, ReleaseRef)> = want
            .into_iter()
            .filter(|(k, _)| !self.helm.decoded.contains_key(k))
            .collect();
        if todo.is_empty() {
            return;
        }
        self.helm.task = Some(cx.spawn(async move |this, cx| {
            let done: Vec<(CacheKey, Decoded)> = cx
                .background_executor()
                .spawn(async move {
                    todo.into_iter()
                        .map(|(k, r)| (k, helm::decode(&r.secret).map(Arc::new)))
                        .collect()
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.helm.task = None;
                this.helm.decoded.extend(done);
                // The snapshot may have moved on meanwhile.
                this.sync_helm(cx);
                cx.notify();
            });
        }));
    }

    fn all_releases(&self) -> Vec<ReleaseRef> {
        self.snapshot()
            .map(|s| helm::releases(&s.secrets))
            .unwrap_or_default()
    }

    fn helm_key(&self, r: &ReleaseRef) -> Option<CacheKey> {
        Some((
            self.context.clone()?,
            r.secret.namespace.clone(),
            r.secret.name.clone(),
            r.secret.resource_version.clone(),
        ))
    }

    fn decoded(&self, r: &ReleaseRef) -> Option<&Decoded> {
        self.helm.decoded.get(&self.helm_key(r)?)
    }

    /// HE1: the sidebar's count. `None` until the secrets are loaded (R16).
    pub(crate) fn helm_count(&self) -> Option<usize> {
        self.state()
            .filter(|s| !s.secrets_skipped())
            .filter(|s| !(s.loading && s.snapshot.secrets.is_empty()))
            .map(|s| helm::releases(&s.snapshot.secrets).len())
    }

    /// HE2: the rows, filtered by release or chart name.
    pub(crate) fn helm_rows(&self, cx: &App) -> Vec<ReleaseRef> {
        let q = self.list_filter.read(cx).text().trim().to_string();
        let mut rows = self.all_releases();
        rows.retain(|r| {
            q.is_empty()
                || find_ci(&r.name, &q).is_some()
                || matches!(self.decoded(r), Some(Ok(d)) if find_ci(&d.chart.name, &q).is_some())
        });
        rows
    }

    pub(crate) fn helm_is_open(&self, r: &ReleaseRef) -> bool {
        self.helm.open.as_ref().is_some_and(|o| o.is(r))
    }

    pub(crate) fn open_release(&mut self, r: &ReleaseRef, cx: &mut Context<Self>) {
        if !self.helm_is_open(r) {
            // HE7: another release starts masked. The tab stays.
            self.selection = None;
            self.helm.open = Some(HelmOpen {
                namespace: r.secret.namespace.clone(),
                name: r.name.clone(),
                tab: self.helm.open.as_ref().map(|o| o.tab).unwrap_or_default(),
                revealed: HashSet::new(),
            });
            self.detail_scroll.set_offset(point(px(0.), px(0.)));
        }
        cx.notify();
    }

    pub(crate) fn set_helm_tab(&mut self, tab: HelmTab, cx: &mut Context<Self>) {
        if let Some(o) = self.helm.open.as_mut().filter(|o| o.tab != tab) {
            o.tab = tab;
            self.selection = None;
            self.detail_scroll.set_offset(point(px(0.), px(0.)));
            cx.notify();
        }
    }

    fn toggle_helm_reveal(&mut self, block: Block, cx: &mut Context<Self>) {
        self.selection = None;
        if let Some(o) = self.helm.open.as_mut()
            && !o.revealed.remove(&block)
        {
            o.revealed.insert(block);
        }
        cx.notify();
    }

    // ---------- rendering ----------

    pub(crate) fn render_helm_page(&self, t: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let count = self.helm_rows(cx).len();
        let st = self.state();
        let skipped = st.is_some_and(|s| s.secrets_skipped());
        let loading = st.is_some_and(|s| s.loading && s.snapshot.secrets.is_empty());
        let list = uniform_list(
            "helm-list",
            count,
            cx.processor(
                |this, range: std::ops::Range<usize>, window: &mut Window, cx| {
                    let t = Theme::for_appearance(window.appearance());
                    let rows = this.helm_rows(cx);
                    range
                        .filter_map(|i| rows.get(i).map(|r| this.helm_row(&t, i, r, cx)))
                        .collect::<Vec<_>>()
                },
            ),
        )
        .track_scroll(&self.list_scroll)
        .flex_1();
        let list = self.scrollbars(
            t,
            "sb-helm",
            &crate::scrollbar::base(&self.list_scroll),
            list,
            cx,
        );
        let body: AnyElement = if count > 0 {
            list.into_any_element()
        } else if skipped {
            div().flex_1().into_any_element()
        } else if loading {
            centered_note(t, "Loading releases…", "They're read from Secrets.")
        } else if !self.list_filter.read(cx).text().is_empty() {
            centered_note(
                t,
                "No matches",
                "No release or chart name contains that text.",
            )
        } else {
            centered_note(
                t,
                "No Helm releases",
                "There are no releases you can read in this scope.",
            )
        };
        let open = self
            .helm
            .open
            .as_ref()
            .and_then(|o| self.all_releases().into_iter().find(|r| o.is(r)));
        div()
            .flex()
            .flex_1()
            .min_w(px(0.))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_none()
                    .w(px(self.settings.columns.list))
                    .h_full()
                    .border_r_1()
                    .border_color(t.border)
                    .child(div().p(px(10.)).border_b_1().border_color(t.border).child(
                        crate::pages::search_box(
                            t,
                            self.list_filter.clone().into_any_element(),
                            30.,
                        ),
                    ))
                    .when(skipped, |d| d.child(self.secrets_skipped_note(t, cx)))
                    .children(self.no_access_line(t, "secrets"))
                    .child(body)
                    .child(
                        div()
                            .px(px(14.))
                            .py(px(6.))
                            .border_t_1()
                            .border_color(t.border)
                            .text_size(px(11.))
                            .text_color(t.faint)
                            .child(if count == 1 {
                                "1 release".to_string()
                            } else {
                                format!("{count} releases")
                            }),
                    ),
            )
            .child(self.splitter(Column::List, t, cx))
            .child(match open {
                Some(r) => self.helm_detail(t, &r, cx),
                None => centered_note(
                    t,
                    "Select a release",
                    "Its chart and values show here. Values are masked until you reveal them.",
                ),
            })
            .into_any_element()
    }

    fn helm_row(&self, t: &Theme, i: usize, r: &ReleaseRef, cx: &mut Context<Self>) -> AnyElement {
        let active = self.helm_is_open(r);
        let multi_ns = self
            .state()
            .is_some_and(|s| s.scope.is_all() || s.scope.namespaces().len() > 1);
        let mut meta: Vec<String> = Vec::new();
        if multi_ns {
            meta.push(r.secret.namespace.clone());
        }
        let mut chip = None;
        match self.decoded(r) {
            Some(Ok(d)) => {
                meta.push(format!("{} {}", d.chart.name, d.chart.version));
                meta.extend(d.updated.map(|at| age(at, now_unix())));
                chip = Some(helm_status(t, d));
            }
            // HE4.
            Some(Err(_)) => meta.push("Can't be read".into()),
            None => meta.push("Reading…".into()),
        }
        let target = r.clone();
        div()
            .id(("helm", i))
            .w_full()
            .h(px(ROW_H))
            .px(px(14.))
            .flex()
            .flex_col()
            .justify_center()
            .gap(px(2.))
            .cursor_pointer()
            .border_l_2()
            .border_color(if active {
                t.accent
            } else {
                gpui::transparent_black().into()
            })
            .when(active, |d| d.bg(t.selected))
            .when(!active, |d| d.hover(|s| s.bg(t.hover)))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .truncate()
                            .font_weight(FontWeight::MEDIUM)
                            .child(r.name.clone()),
                    )
                    .children(chip),
            )
            .child(
                div()
                    .truncate()
                    .text_size(px(11.))
                    .text_color(t.faint)
                    .child(meta.join(" · ")),
            )
            .on_click(cx.listener(move |this, _, _, cx| this.open_release(&target, cx)))
            .into_any_element()
    }

    fn helm_detail(&self, t: &Theme, r: &ReleaseRef, cx: &mut Context<Self>) -> AnyElement {
        let Some(open) = &self.helm.open else {
            return div().into_any_element();
        };
        let id = format!("helm/{}/{}", r.secret.namespace, r.name);
        let decoded = self.decoded(r);
        let name = r.name.clone();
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
                    .child(ui::badge("Helm", t.success, t.hover))
                    .child(
                        div()
                            .flex_shrink(1.)
                            .min_w(px(0.))
                            .text_size(px(17.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(self.selectable_label(
                                t,
                                ("detail-name", 0),
                                format!("{id}/name"),
                                r.name.clone(),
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
                    .children(match decoded {
                        Some(Ok(d)) => Some(helm_status(t, d)),
                        _ => None,
                    }),
            )
            .child(
                div()
                    .text_size(px(12.))
                    .text_color(t.muted)
                    .child(self.selectable_label(
                        t,
                        ("detail-meta", 0),
                        format!("{id}/meta"),
                        format!("{}  ·  revision {}", r.secret.namespace, r.revision),
                        cx,
                    )),
            )
            .child(
                div().flex().h(px(30.)).children(
                    [
                        ("helm-tab-chart", "Chart", HelmTab::Chart),
                        ("helm-tab-values", "Values", HelmTab::Values),
                    ]
                    .map(|(id, label, tab)| {
                        tab_button(t, id, label, open.tab == tab)
                            .on_click(cx.listener(move |this, _, _, cx| this.set_helm_tab(tab, cx)))
                    }),
                ),
            );
        let blocks = match decoded {
            None => vec![
                div()
                    .p(px(20.))
                    .child(ui::spinner("helm-loading", 14., t.muted))
                    .into_any_element(),
            ],
            Some(Err(e)) => vec![
                ui::warn_line(t, 12., e.clone())
                    .p(px(20.))
                    .into_any_element(),
            ],
            Some(Ok(d)) => match open.tab {
                HelmTab::Chart => self.helm_chart(t, &id, r, d, cx),
                HelmTab::Values => vec![
                    self.helm_values(t, &id, Block::User, d.user_values.as_ref(), cx),
                    self.helm_values(t, &id, Block::All, d.all_values.as_ref(), cx),
                ],
            },
        };
        let pane = div()
            .id("helm-detail")
            .flex()
            .flex_col()
            .flex_1()
            .min_w(px(0.))
            .h_full()
            .overflow_y_scroll()
            .track_scroll(&self.detail_scroll)
            .child(header)
            .children(blocks);
        self.scrollbars(t, "sb-detail", &self.detail_scroll, pane, cx)
            .into_any_element()
    }

    /// HE5.
    fn helm_chart(
        &self,
        t: &Theme,
        id: &str,
        r: &ReleaseRef,
        d: &Release,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let c = &d.chart;
        let now = now_unix();
        let sections: [(&'static str, Vec<(&str, String)>); 3] = [
            (
                "RELEASE",
                vec![
                    ("Status", d.status.clone()),
                    ("Revision", r.revision.to_string()),
                    (
                        "Updated",
                        d.updated
                            .map(|at| format!("{} ago", age(at, now)))
                            .unwrap_or_default(),
                    ),
                    ("Description", d.description.clone()),
                ],
            ),
            (
                "CHART",
                vec![
                    ("Name", c.name.clone()),
                    ("Version", c.version.clone()),
                    ("App version", c.app_version.clone()),
                    ("Description", c.description.clone()),
                    ("Type", c.type_.clone()),
                    ("Home", c.home.clone()),
                    (
                        "Deprecated",
                        if c.deprecated { "Yes" } else { "" }.to_string(),
                    ),
                ],
            ),
            (
                "DEPENDENCIES",
                c.dependencies
                    .iter()
                    .map(|x| {
                        let parts = [x.version.as_str(), x.repository.as_str()];
                        let known: Vec<&str> =
                            parts.into_iter().filter(|p| !p.is_empty()).collect();
                        (x.name.as_str(), known.join(" · "))
                    })
                    .collect(),
            ),
        ];
        let mut n = 0usize;
        let mut out = Vec::new();
        for (title, fields) in sections {
            let deps = title == "DEPENDENCIES";
            let rows: Vec<AnyElement> = fields
                .into_iter()
                .filter(|(_, v)| deps || !v.is_empty())
                .map(|(label, value)| {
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
                                .child(self.selectable_label(
                                    t,
                                    ("helm-label", n),
                                    format!("{id}/label/{n}"),
                                    label.to_string(),
                                    cx,
                                )),
                        )
                        .child(div().flex_1().min_w(px(0.)).child(self.selectable(
                            t,
                            ("helm-value", n),
                            format!("{id}/value/{n}"),
                            label,
                            value,
                            false,
                            cx,
                        )))
                        .into_any_element()
                })
                .collect();
            if !rows.is_empty() {
                out.push(
                    section(t)
                        .child(div().pb(px(4.)).child(ui::label(t, title)))
                        .children(rows)
                        .into_any_element(),
                );
            }
        }
        out
    }

    /// HE6, HE7: one block of values, masked until revealed.
    fn helm_values(
        &self,
        t: &Theme,
        id: &str,
        block: Block,
        values: Option<&Values>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (title, what, i) = match block {
            Block::User => ("USER-SUPPLIED", "user-supplied values", 0),
            Block::All => ("ALL VALUES", "all values", 1),
        };
        let revealed = self
            .helm
            .open
            .as_ref()
            .is_some_and(|o| o.revealed.contains(&block));
        let head = div()
            .flex()
            .items_center()
            .gap(px(4.))
            .h(px(28.))
            .child(ui::label(t, title))
            .child(div().flex_1());
        let Some(v) = values else {
            return section(t)
                .child(head)
                .child(div().text_size(px(12.)).text_color(t.muted).child("None"))
                .into_any_element();
        };
        let (icon, tip) = if revealed {
            (ui::Icon::EyeOff, "Hide")
        } else {
            (ui::Icon::Eye, "Reveal")
        };
        let copy = v.yaml.clone();
        let body = if revealed {
            let field = format!("{id}/{title}");
            let text = v.yaml.revealed_text();
            let el = self.selectable_styled(
                t,
                ("helm-yaml", i),
                field.clone(),
                what,
                text.as_str().to_string(),
                true,
                &ui::yaml_highlights(t, &v.tokens),
                cx,
            );
            self.value_strip(t, field, el, cx)
        } else {
            ui::mask(t).into_any_element()
        };
        section(t)
            .child(
                head.child(ui::icon_button(t, ("helm-reveal", i), icon, tip).on_click(
                    cx.listener(move |this, _, _, cx| this.toggle_helm_reveal(block, cx)),
                ))
                .child(
                    ui::icon_button(
                        t,
                        ("helm-copy", i),
                        ui::Icon::Copy,
                        "Copy without revealing",
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.copy_secret(what.into(), copy.clone(), cx)
                    })),
                ),
            )
            .child(body)
            .into_any_element()
    }

    /// ← → in the detail (keyboard K2).
    pub(crate) fn step_helm_tab(&mut self, step: isize, cx: &mut Context<Self>) {
        self.set_helm_tab(
            if step < 0 {
                HelmTab::Chart
            } else {
                HelmTab::Values
            },
            cx,
        );
    }
}

fn helm_status(t: &Theme, d: &Release) -> Div {
    status_chip(
        t,
        &Status {
            text: d.status.clone(),
            health: helm::health(&d.status),
        },
    )
}

fn section(t: &Theme) -> Div {
    div()
        .flex()
        .flex_col()
        .px(px(20.))
        .py(px(12.))
        .border_b_1()
        .border_color(t.border)
}
