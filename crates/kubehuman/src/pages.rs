//! Secrets page (R5–R8), Search page (R9–R12) and the shared detail pane.

use gpui::{
    AnyElement, Context, CursorStyle, DispatchPhase, Div, FontWeight, HighlightStyle, Hsla,
    IntoElement, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, StyledText, TextLayout,
    Window, canvas, div, prelude::*, px, uniform_list,
};
use kh_core::search::describe_source;
use kh_core::text::{age, find_ci, now_unix};
use kh_core::value::binary_label;
use kh_core::{ConfigValue, EnvSource, HitValue, Kind, ResourceRef, SearchIn};

use crate::app::{KubeHuman, TextSelection};
use crate::live::Stored;
use crate::manage::{Action, EditTarget};
use crate::settings::Column;
use crate::theme::{MONO, Theme};
use crate::ui::{self, ButtonKind};
use crate::view::centered_note;
use zeroize::Zeroizing;

const ROW_H: f32 = 54.;

#[derive(Clone)]
pub(crate) struct StoreItem {
    pub r: ResourceRef,
    pub name: String,
    pub meta: String,
}

impl KubeHuman {
    /// R5, B4: Secrets or ConfigMaps from the snapshot, filtered by name.
    pub(crate) fn store_items(&self, kind: Kind, cx: &gpui::App) -> Vec<StoreItem> {
        let q = self.list_filter.read(cx).text().trim().to_string();
        let Some(st) = self.state() else {
            return Vec::new();
        };
        let multi_ns = st.scope.is_all() || st.scope.namespaces().len() > 1;
        let now = now_unix();
        let ns = |n: &str| {
            if multi_ns {
                format!("{n} · ")
            } else {
                String::new()
            }
        };
        let ago = |c: Option<i64>| c.map(|c| format!(" · {}", age(c, now))).unwrap_or_default();
        let keep = |name: &str| q.is_empty() || find_ci(name, &q).is_some();
        let snap = &st.snapshot;
        match kind {
            Kind::Secret => snap
                .secrets
                .iter()
                .filter(|x| keep(&x.name))
                .map(|s| StoreItem {
                    r: s.reference(),
                    name: s.name.clone(),
                    meta: format!(
                        "{}{} · {}{}",
                        ns(&s.namespace),
                        short_type(&s.type_),
                        keys_label(s.data.len()),
                        ago(s.created)
                    ),
                })
                .collect(),
            _ => snap
                .config_maps
                .iter()
                .filter(|x| keep(&x.name))
                .map(|c| StoreItem {
                    r: c.reference(),
                    name: c.name.clone(),
                    meta: format!(
                        "{}{}{}",
                        ns(&c.namespace),
                        keys_label(c.data.len()),
                        ago(c.created)
                    ),
                })
                .collect(),
        }
    }

    // ---------- Secrets page ----------

    pub(crate) fn render_store_page(
        &self,
        kind: Kind,
        t: &Theme,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let st = self.state();
        let count = self.store_items(kind, cx).len();
        // A refresh keeps the old list on screen; with nothing to keep (e.g. right
        // after "Load all secrets") it's still loading, not empty.
        let loading = st.is_some_and(|s| {
            let none_yet = match kind {
                Kind::Secret => s.snapshot.secrets.is_empty(),
                _ => s.snapshot.config_maps.is_empty(),
            };
            s.loading && (s.incoming.is_none() || none_yet)
        });
        let skipped = kind == Kind::Secret && st.is_some_and(|s| s.secrets_skipped());
        let what = if kind == Kind::Secret {
            "secrets"
        } else {
            "configmaps"
        };
        let no_access: Vec<String> = st
            .map(|s| {
                s.snapshot
                    .no_access
                    .iter()
                    .filter(|(_, w)| w.contains(what))
                    .map(|(ns, _)| {
                        if ns == "*" {
                            "all namespaces".into()
                        } else {
                            ns.clone()
                        }
                    })
                    .collect()
            })
            .unwrap_or_default();
        let selected = self.store_open.as_ref().map(|o| o.resource.clone());

        let list = uniform_list(
            "secret-list",
            count,
            cx.processor(
                move |this, range: std::ops::Range<usize>, window: &mut Window, cx| {
                    let t = Theme::for_appearance(window.appearance());
                    let items = this.store_items(kind, cx);
                    range
                        .filter_map(|i| items.get(i).cloned().map(|s| (i, s)))
                        .map(|(i, s)| {
                            let r = s.r.clone();
                            let active = this.store_open.as_ref().is_some_and(|o| o.resource == r);
                            let meta = s.meta.clone();
                            div()
                                .id(("secret", i))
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
                                        .truncate()
                                        .font_weight(FontWeight::MEDIUM)
                                        .child(s.name.clone()),
                                )
                                .child(
                                    div()
                                        .truncate()
                                        .text_size(px(11.))
                                        .text_color(t.faint)
                                        .child(meta),
                                )
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.open_resource(r.clone(), None, cx)
                                }))
                        })
                        .collect::<Vec<_>>()
                },
            ),
        )
        .track_scroll(&self.list_scroll)
        .flex_1();
        let list = self.scrollbars(
            t,
            "sb-store",
            &crate::scrollbar::base(&self.list_scroll),
            list,
            cx,
        );

        let list_body: AnyElement = if count == 0 {
            let secret = kind == Kind::Secret;
            let (title, body) = if loading {
                (
                    if secret {
                        "Loading secrets…"
                    } else {
                        "Loading ConfigMaps…"
                    },
                    "Results appear as they arrive.",
                )
            } else if skipped {
                ("", "")
            } else if !self.list_filter.read(cx).text().is_empty() {
                ("No matches", "No name contains that text.")
            } else if secret {
                (
                    "No secrets",
                    "There are no secrets you can read in this scope.",
                )
            } else {
                (
                    "No ConfigMaps",
                    "There are no ConfigMaps you can read in this scope.",
                )
            };
            if title.is_empty() {
                div().flex_1().into_any_element()
            } else {
                centered_note(t, title, body)
            }
        } else {
            list.into_any_element()
        };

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
                    .child(
                        div()
                            .p(px(10.))
                            .border_b_1()
                            .border_color(t.border)
                            .child(search_box(
                                t,
                                self.list_filter.clone().into_any_element(),
                                30.,
                            )),
                    )
                    .when(skipped, |d| {
                        d.child(
                            div()
                                .m(px(10.))
                                .p(px(12.))
                                .flex()
                                .flex_col()
                                .gap(px(8.))
                                .rounded(px(8.))
                                .bg(t.warn_soft)
                                .text_size(px(12.))
                                .child(
                                    ui::warn_line(t, 12., "Secrets not loaded for all namespaces")
                                        .font_weight(FontWeight::SEMIBOLD),
                                )
                                .child(div().text_color(t.muted).child(
                                    "Reading every secret in the cluster uses memory and may \
                                     trigger audit alerts. Pick namespaces, or load them all.",
                                ))
                                .child(
                                    div().flex().child(
                                        ui::button(
                                            t,
                                            "load-all-secrets",
                                            "Load all secrets",
                                            ButtonKind::Secondary,
                                        )
                                        .on_click(
                                            cx.listener(|this, _, _, cx| {
                                                this.allow_all_secrets(cx)
                                            }),
                                        ),
                                    ),
                                ),
                        )
                    })
                    .when(!no_access.is_empty(), |d| {
                        d.child(
                            ui::warn_line(
                                t,
                                11.,
                                format!("No access to {what} in: {}", no_access.join(", ")),
                            )
                            .px(px(14.))
                            .py(px(8.))
                            .border_b_1()
                            .border_color(t.border),
                        )
                    })
                    .child(list_body)
                    .child(
                        div()
                            .px(px(14.))
                            .py(px(6.))
                            .border_t_1()
                            .border_color(t.border)
                            .text_size(px(11.))
                            .text_color(t.faint)
                            .child(match (kind, count) {
                                (Kind::Secret, 1) => "1 secret".to_string(),
                                (Kind::Secret, n) => format!("{n} secrets"),
                                (_, 1) => "1 ConfigMap".to_string(),
                                (_, n) => format!("{n} ConfigMaps"),
                            }),
                    ),
            )
            .child(self.splitter(Column::List, t, cx))
            .child(match (selected, kind) {
                (Some(_), _) => self.render_detail(t, cx),
                (None, Kind::Secret) => centered_note(
                    t,
                    "Select a secret",
                    "Values are masked until you reveal them. Copy works without revealing.",
                ),
                (None, _) => centered_note(
                    t,
                    "Select a ConfigMap",
                    "Its keys, values and the workloads that use it show here.",
                ),
            })
    }

    // ---------- Search page ----------

    pub(crate) fn render_search_page(&self, t: &Theme, cx: &mut Context<Self>) -> impl IntoElement {
        let query = self.search_input.read(cx).text().trim().to_string();
        let results = self.results.clone();
        let st = self.state();
        let loading = st.is_some_and(|s| s.loading);
        let skipped = st.is_some_and(|s| s.secrets_skipped())
            && matches!(self.search_in, SearchIn::All | SearchIn::Secrets);
        let summary = if query.is_empty() {
            String::new()
        } else {
            let groups = results.groups.len() + object_rows(&results).len();
            format!(
                "{} match{} in {} resource{}{}{}",
                results.hit_count(),
                if results.hit_count() == 1 { "" } else { "es" },
                groups,
                if groups == 1 { "" } else { "s" },
                if results.truncated || results.ip_truncated {
                    " (first 500 shown)"
                } else {
                    ""
                },
                if loading { " · still loading…" } else { "" },
            )
        };
        let selected = self.search_open.as_ref().map(|o| o.resource.clone());

        let body: AnyElement = if query.is_empty() {
            centered_note(
                t,
                "Find where a value is set and who uses it",
                "Type in the search field (⌘F). It searches resource names, ConfigMaps, \
                 Secret keys, env vars and the IPs of Pods, Services and Nodes. Try a name, \
                 a hostname, a key like DB_PASSWORD, or an IP like 10.42.3.17.",
            )
        } else if results.is_empty() && self.results_for.trim() == query {
            centered_note(
                t,
                "No matches",
                if loading {
                    "Still loading. Results stream in as data arrives."
                } else {
                    "Nothing matches. Try All, another namespace, or Secret values."
                },
            )
        } else {
            let list = div()
                .id("results")
                .flex()
                .flex_col()
                .flex_1()
                .overflow_y_scroll()
                .track_scroll(&self.results_scroll)
                .children(self.render_object_rows(t, &results, cx))
                .children(results.groups.iter().enumerate().map(|(gi, g)| {
                    let active = selected.as_ref() == Some(&g.resource);
                    let r = g.resource.clone();
                    div()
                        .id(("group", gi))
                        .flex()
                        .flex_col()
                        .gap(px(6.))
                        .px(px(16.))
                        .py(px(12.))
                        .border_b_1()
                        .border_color(t.border)
                        .when(active, |d| d.bg(t.selected))
                        .child(
                            div()
                                .id(("group-head", gi))
                                .flex()
                                .items_center()
                                .gap(px(8.))
                                .cursor_pointer()
                                .child(ui::kind_badge(t, g.resource.kind))
                                .child(div().truncate().font_weight(FontWeight::SEMIBOLD).child(
                                    ui::highlighted(
                                        t,
                                        g.resource.name.clone(),
                                        g.name_match.clone().into_iter().collect(),
                                    ),
                                ))
                                .child(
                                    div()
                                        .text_size(px(11.))
                                        .text_color(t.faint)
                                        .child(g.resource.namespace.clone()),
                                )
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.open_resource(r.clone(), None, cx)
                                })),
                        )
                        .children(g.hits.iter().enumerate().map(|(hi, h)| {
                            let r = g.resource.clone();
                            let key = h.jump_key.clone();
                            div()
                                .id(("hit", gi * 10_000 + hi))
                                .flex()
                                .items_center()
                                .gap(px(10.))
                                .px(px(8.))
                                .py(px(4.))
                                .rounded(px(5.))
                                .cursor_pointer()
                                .hover(|s| s.bg(t.hover))
                                .child(
                                    div()
                                        .flex_none()
                                        .max_w(px(220.))
                                        .truncate()
                                        .font_family(MONO)
                                        .text_size(px(12.))
                                        .child(ui::highlighted(
                                            t,
                                            h.key.clone(),
                                            h.key_match.clone().into_iter().collect(),
                                        )),
                                )
                                .child(div().text_color(t.faint).child("="))
                                .child(hit_value(t, &h.value, h.value_matched))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.open_resource(r.clone(), Some(key.clone()), cx)
                                }))
                        }))
                        .when(!g.used_by.is_empty(), |d| {
                            let key = format!("search:{}", g.resource);
                            let open = self.used_by_open.contains(&key);
                            d.child(used_by_row(t, ("used", gi), &g.used_by, open, key, cx))
                        })
                }));
            self.scrollbars(t, "sb-results", &self.results_scroll, list, cx)
                .into_any_element()
        };

        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w(px(0.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .px(px(16.))
                    .py(px(10.))
                    .border_b_1()
                    .border_color(t.border)
                    .child(ui::label(t, "SEARCH IN"))
                    .children(SearchIn::ALL.into_iter().map(|scope| {
                        let on = self.search_in == scope;
                        div()
                            .id(scope.label())
                            .flex()
                            .flex_none()
                            .items_center()
                            .h(px(24.))
                            .px(px(10.))
                            .rounded(px(12.))
                            .border_1()
                            .border_color(if on { t.accent } else { t.border_strong })
                            .when(on, |d| d.bg(t.accent_soft).text_color(t.accent))
                            .when(!on, |d| d.text_color(t.muted).hover(|s| s.bg(t.hover)))
                            .cursor_pointer()
                            .text_size(px(12.))
                            .font_weight(FontWeight::MEDIUM)
                            .child(scope.label())
                            .on_click(
                                cx.listener(move |this, _, _, cx| this.set_search_in(scope, cx)),
                            )
                    }))
                    .child(div().flex_1())
                    .when(
                        matches!(self.search_in, SearchIn::All | SearchIn::Secrets),
                        |d| {
                            d.child(
                                div()
                                    .id("toggle-secret-values")
                                    .flex()
                                    .flex_none()
                                    .items_center()
                                    .gap(px(7.))
                                    .h(px(24.))
                                    .px(px(10.))
                                    .rounded(px(12.))
                                    .border_1()
                                    .border_color(if self.include_secret_values {
                                        t.warn
                                    } else {
                                        t.border_strong
                                    })
                                    .when(self.include_secret_values, |d| {
                                        d.bg(t.warn_soft).text_color(t.warn)
                                    })
                                    .when(!self.include_secret_values, |d| {
                                        d.text_color(t.muted).hover(|s| s.bg(t.hover))
                                    })
                                    .cursor_pointer()
                                    .text_size(px(12.))
                                    .child(ui::checkbox(t, self.include_secret_values))
                                    .child("Secret values")
                                    .tooltip(ui::tip(
                                        "Off by default. Matching values stay masked.",
                                    ))
                                    .on_click(
                                        cx.listener(|this, _, _, cx| this.toggle_secret_values(cx)),
                                    ),
                            )
                        },
                    ),
            )
            .when(!summary.is_empty() || skipped, |d| {
                d.child(
                    div()
                        .flex()
                        .gap(px(12.))
                        .px(px(16.))
                        .py(px(6.))
                        .border_b_1()
                        .border_color(t.border)
                        .text_size(px(11.))
                        .text_color(t.faint)
                        .child(summary)
                        .when(skipped, |d| {
                            d.child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(4.))
                                    .text_color(t.warn)
                                    .child(
                                        gpui::svg()
                                            .path(ui::Icon::Warn.path())
                                            .flex_none()
                                            .size(px(12.))
                                            .text_color(t.warn),
                                    )
                                    .child("Secrets not loaded for all namespaces ·")
                                    .child(
                                        div()
                                            .id("search-load-secrets")
                                            .underline()
                                            .cursor_pointer()
                                            .child("Load")
                                            .tooltip(ui::tip(
                                                "Reads every secret in the cluster. \
                                                 May trigger audit alerts.",
                                            ))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.allow_all_secrets(cx)
                                            })),
                                    ),
                            )
                        }),
                )
            })
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h(px(0.))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_none()
                            .w(px(self.settings.columns.results))
                            .h_full()
                            .border_r_1()
                            .border_color(t.border)
                            .child(body),
                    )
                    .child(self.splitter(Column::Results, t, cx))
                    .child(match selected {
                        _ if self.browse_open.is_some() => self.render_search_object(t, cx),
                        Some(_) => self.render_detail(t, cx),
                        None => centered_note(t, "", "Pick a result to see the full resource."),
                    }),
            )
    }

    /// IP3, N3: one row per Pod, Service or Node, with its name and address matches.
    fn render_object_rows(
        &self,
        t: &Theme,
        results: &kh_core::SearchResults,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let open_key = self.browse_open.as_ref().map(|o| o.key.clone());
        object_rows(results)
            .into_iter()
            .enumerate()
            .map(|(gi, row)| {
                let e = row.entry.clone();
                let active = open_key.as_deref() == Some(e.key().as_str())
                    && self
                        .browse_open
                        .as_ref()
                        .is_some_and(|o| o.res.kind == e.kind.label());
                let open = e.clone();
                div()
                    .id(("ip-group", gi))
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .px(px(16.))
                    .py(px(12.))
                    .border_b_1()
                    .border_color(t.border)
                    .cursor_pointer()
                    .when(active, |d| d.bg(t.selected))
                    .when(!active, |d| d.hover(|s| s.bg(t.hover)))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .child(ui::badge(e.kind.label(), t.success, t.hover))
                            .child(div().truncate().font_weight(FontWeight::SEMIBOLD).child(
                                ui::highlighted(
                                    t,
                                    e.name.clone(),
                                    row.name_match.clone().into_iter().collect(),
                                ),
                            ))
                            .children(
                                e.namespace.clone().map(|ns| {
                                    div().text_size(px(11.)).text_color(t.faint).child(ns)
                                }),
                            ),
                    )
                    .children(row.ips.iter().map(|h| {
                        div()
                            .flex()
                            .items_center()
                            .gap(px(10.))
                            .px(px(8.))
                            .child(
                                div()
                                    .flex_none()
                                    .font_family(MONO)
                                    .text_size(px(12.))
                                    .child(ui::highlighted(
                                        t,
                                        h.address.ip.clone(),
                                        vec![h.matched.clone()],
                                    )),
                            )
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .text_color(t.faint)
                                    .child(h.address.label),
                            )
                    }))
                    .when(!e.facts.is_empty(), |d| {
                        d.child(
                            div()
                                .px(px(8.))
                                .truncate()
                                .text_size(px(11.))
                                .text_color(t.muted)
                                .child(e.facts.join(" · ")),
                        )
                    })
                    .on_click(cx.listener(move |this, _, _, cx| this.open_ip_entry(&open, cx)))
                    .into_any_element()
            })
            .collect()
    }

    // ---------- Detail pane ----------

    pub(crate) fn render_detail(&self, t: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let (Some(open), Some(snap)) = (self.open(), self.snapshot()) else {
            return div().into_any_element();
        };
        let r = open.resource.clone();
        // LU7: a deleted object keeps its last state on screen, but nothing can be done to it.
        let ghost = self.deleted_stored();
        let deleted = ghost.is_some();
        // Value scroll handles belong to the open resource; drop the rest.
        let prefix = field_id(&r, "");
        self.value_scroll
            .borrow_mut()
            .retain(|k, _| k.starts_with(&prefix));
        let now = now_unix();
        let usage = snap.usage();
        let used_by = usage.used_by(&r).to_vec();
        let mut rows: Vec<AnyElement> = Vec::new();
        let mut meta: Vec<String> = vec![r.namespace.clone()];
        let mut extra: Option<AnyElement> = None;
        let mut config_keys: Vec<String> = Vec::new();
        let key_name = |i: usize, name: &str, cx: &mut Context<Self>| {
            let field = field_id(&r, &format!("key:{name}"));
            self.selectable_label(t, ("key-name", i), field, name.to_string(), cx)
                .into_any_element()
        };

        match r.kind {
            Kind::Secret => {
                let Some(s) = snap.secret(&r) else {
                    return self.missing_detail(t, &r, cx);
                };
                meta.push(s.type_.clone());
                meta.push(keys_label(s.data.len()));
                if let Some(c) = s.created {
                    meta.push(age(c, now));
                }
                for (i, (key, value)) in s.data.iter().enumerate() {
                    let revealed = open.revealed.contains(key);
                    let focused = open.focus_key.as_deref() == Some(key.as_str());
                    let editing = self.editing_key(&r, Some(key));
                    let value_el: AnyElement = if let Some(session) = editing {
                        self.render_key_edit(t, session, cx)
                    } else if value.is_binary() {
                        ui::badge(binary_label(value.len()), t.muted, t.hover).into_any_element()
                    } else if revealed {
                        let text = value.revealed_text();
                        let v = self.selectable(
                            t,
                            ("val", i),
                            field_id(&r, key),
                            key,
                            text.as_str().to_string(),
                            true,
                            cx,
                        );
                        self.value_strip(t, field_id(&r, key), v, cx)
                    } else {
                        ui::mask(t).into_any_element()
                    };
                    let (k1, k2, v) = (key.clone(), key.clone(), value.clone());
                    let (er, ek) = (r.clone(), key.clone());
                    let can_edit = !value.is_binary() && editing.is_none();
                    let delete = Action::DeleteKey {
                        r: r.clone(),
                        key: key.clone(),
                        binary: false,
                    };
                    rows.push(
                        key_row(t, ("key", i), key_name(i, key, cx), focused, value_el)
                            .child_actions(vec![
                                can_edit.then(|| {
                                    ui::icon_button(t, ("edit", i), ui::Icon::Pencil, "Edit value")
                                        .on_click(cx.listener(move |this, _, w, cx| {
                                            this.start_key_edit(er.clone(), Some(ek.clone()), w, cx)
                                        }))
                                        .into_any_element()
                                }),
                                editing.is_none().then(|| delete_button(t, i, delete, cx)),
                                (!value.is_binary()).then(|| {
                                    let (icon, tip) = if revealed {
                                        (ui::Icon::EyeOff, "Hide")
                                    } else {
                                        (ui::Icon::Eye, "Reveal")
                                    };
                                    ui::icon_button(t, ("reveal", i), icon, tip)
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.toggle_reveal(&k1, cx)
                                        }))
                                        .into_any_element()
                                }),
                                Some(
                                    ui::icon_button(
                                        t,
                                        ("copy", i),
                                        ui::Icon::Copy,
                                        if value.is_binary() {
                                            "Copy as base64"
                                        } else {
                                            "Copy without revealing"
                                        },
                                    )
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.copy_secret(k2.clone(), v.clone(), cx)
                                    }))
                                    .into_any_element(),
                                ),
                            ])
                            .into_any_element(),
                    );
                }
            }
            Kind::ConfigMap => {
                let found = match ghost {
                    Some(Stored::ConfigMap(c)) => Some(c),
                    _ => snap.config_map(&r),
                };
                let Some(c) = found else {
                    return self.missing_detail(t, &r, cx);
                };
                config_keys = c.data.iter().map(|(k, _)| k.clone()).collect();
                meta.push(keys_label(c.data.len()));
                if let Some(at) = c.created {
                    meta.push(age(at, now));
                }
                for (i, (key, value)) in c.data.iter().enumerate() {
                    let focused = open.focus_key.as_deref() == Some(key.as_str());
                    let editing = self.editing_key(&r, Some(key));
                    let (value_el, copy): (AnyElement, Option<String>) = match value {
                        ConfigValue::Text(_) if editing.is_some() => {
                            (self.render_key_edit(t, editing.expect("checked"), cx), None)
                        }
                        ConfigValue::Text(s) => {
                            let v = self.selectable(
                                t,
                                ("val", i),
                                field_id(&r, key),
                                key,
                                s.clone(),
                                false,
                                cx,
                            );
                            (
                                self.value_strip(t, field_id(&r, key), v, cx),
                                Some(s.clone()),
                            )
                        }
                        ConfigValue::Binary(n) => (
                            ui::badge(binary_label(*n), t.muted, t.hover).into_any_element(),
                            None,
                        ),
                    };
                    let k = key.clone();
                    let (er, ek) = (r.clone(), key.clone());
                    let can_edit =
                        matches!(value, ConfigValue::Text(_)) && editing.is_none() && !deleted;
                    let delete = Action::DeleteKey {
                        r: r.clone(),
                        key: key.clone(),
                        binary: matches!(value, ConfigValue::Binary(_)),
                    };
                    rows.push(
                        key_row(t, ("key", i), key_name(i, key, cx), focused, value_el)
                            .child_actions(vec![
                                // Manage M8.
                                can_edit.then(|| {
                                    ui::icon_button(t, ("edit", i), ui::Icon::Pencil, "Edit value")
                                        .on_click(cx.listener(move |this, _, w, cx| {
                                            this.start_key_edit(er.clone(), Some(ek.clone()), w, cx)
                                        }))
                                        .into_any_element()
                                }),
                                // Manage M8b.
                                (editing.is_none() && !deleted)
                                    .then(|| delete_button(t, i, delete, cx)),
                                copy.map(|text| {
                                    ui::icon_button(t, ("copy", i), ui::Icon::Copy, "Copy value")
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.copy_text(k.clone(), text.clone(), cx)
                                        }))
                                        .into_any_element()
                                }),
                            ])
                            .into_any_element(),
                    );
                }
            }
            _ => {
                let found = match ghost {
                    Some(Stored::Workload(w)) => Some(w),
                    _ => snap.workload(&r),
                };
                let Some(w) = found else {
                    return self.missing_detail(t, &r, cx);
                };
                meta.push(format!(
                    "{} env var{}",
                    w.env.len(),
                    if w.env.len() == 1 { "" } else { "s" }
                ));
                if let Some(at) = w.created {
                    meta.push(age(at, now));
                }
                for (i, e) in w.env.iter().enumerate() {
                    let focused = open.focus_key.as_deref() == Some(e.name.as_str());
                    let target = match &e.source {
                        EnvSource::ConfigMapKey { name, key } => Some((
                            ResourceRef::new(Kind::ConfigMap, &w.namespace, name),
                            key.clone(),
                        )),
                        EnvSource::SecretKey { name, key } => Some((
                            ResourceRef::new(Kind::Secret, &w.namespace, name),
                            key.clone(),
                        )),
                        _ => None,
                    };
                    let value_el: AnyElement = match &e.source {
                        EnvSource::Literal(v) => {
                            let field = field_id(&r, &format!("{}/{}", e.container, e.name));
                            let v = self.selectable(
                                t,
                                ("val", i),
                                field.clone(),
                                &e.name,
                                v.clone(),
                                false,
                                cx,
                            );
                            self.value_strip(t, field, v, cx)
                        }
                        other => {
                            let text = describe_source(other);
                            match target {
                                Some((tr, key)) => div()
                                    .id(("env-ref", i))
                                    .font_family(MONO)
                                    .text_size(px(12.))
                                    .text_color(t.accent)
                                    .cursor_pointer()
                                    .hover(|s| s.underline())
                                    .child(format!("→ {text}"))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.follow_link(tr.clone(), Some(key.clone()), cx)
                                    }))
                                    .into_any_element(),
                                None => ui::mono(text).text_color(t.muted).into_any_element(),
                            }
                        }
                    };
                    rows.push(
                        key_row(
                            t,
                            ("key", i),
                            key_name(i, &format!("{}: {}", e.container, e.name), cx),
                            focused,
                            value_el,
                        )
                        .into_any_element(),
                    );
                }
                let mut refs: Vec<ResourceRef> = Vec::new();
                for b in &w.bulk {
                    let rr = ResourceRef::new(b.kind, &w.namespace, &b.name);
                    if !refs.contains(&rr) {
                        refs.push(rr);
                    }
                }
                if !refs.is_empty() {
                    extra = Some(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(6.))
                            .child(ui::label(t, "USES (envFrom, volumes)"))
                            .child(chips(t, "uses", &refs, cx))
                            .into_any_element(),
                    );
                }
            }
        }

        // LU8: the key being edited was deleted; its editor stays, so the text isn't lost.
        if let Some((session, key)) = self.edit.as_ref().and_then(|e| match &e.target {
            EditTarget::Key(er, Some(k)) if *er == r && r.kind == Kind::ConfigMap => Some((e, k)),
            _ => None,
        }) && !config_keys.contains(key)
        {
            let el = self.render_key_edit(t, session, cx);
            let name = div().child(key.clone()).into_any_element();
            rows.insert(
                0,
                key_row(t, ("key-gone", 0), name, true, el).into_any_element(),
            );
        }

        if rows.is_empty() {
            rows.push(
                div()
                    .px(px(20.))
                    .py(px(16.))
                    .text_color(t.faint)
                    .child("No keys")
                    .into_any_element(),
            );
        }
        // Manage M8a: add a key to a ConfigMap or Secret, above the keys so it's seen.
        if matches!(r.kind, Kind::Secret | Kind::ConfigMap) {
            rows.insert(
                0,
                match self.editing_key(&r, None) {
                    Some(session) => div()
                        .px(px(20.))
                        .py(px(12.))
                        .border_b_1()
                        .border_color(t.border)
                        .flex()
                        .flex_col()
                        .gap(px(6.))
                        .child(ui::label(t, "NEW KEY"))
                        .child(self.render_key_edit(t, session, cx))
                        .into_any_element(),
                    None if deleted => div().into_any_element(),
                    None => {
                        let ar = r.clone();
                        div()
                            .flex()
                            .px(px(20.))
                            .py(px(12.))
                            .border_b_1()
                            .border_color(t.border)
                            .child(
                                ui::button(t, "add-key", "+ Add key", ButtonKind::Secondary)
                                    .on_click(cx.listener(move |this, _, w, cx| {
                                        this.start_key_edit(ar.clone(), None, w, cx)
                                    })),
                            )
                            .into_any_element()
                    }
                },
            );
        }

        let name = r.name.clone();
        let header = div()
            .flex()
            .flex_col()
            .gap(px(10.))
            .px(px(20.))
            .pt(px(18.))
            .pb(px(14.))
            .border_b_1()
            .border_color(t.border)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .child(ui::kind_badge(t, r.kind))
                    .child(
                        div()
                            .flex_shrink(1.)
                            .min_w(px(0.))
                            .text_size(px(17.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(self.selectable_label(
                                t,
                                ("detail-name", 0),
                                field_id(&r, "name:"),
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
                    // Manage M4, M12, M13.
                    .when(deleted, |d| d.child(ui::deleted_badge(t)))
                    .children(
                        kh_core::browse::ResType::for_kind(r.kind)
                            .filter(|_| !deleted)
                            .and_then(|res| {
                                self.header_actions(
                                    t,
                                    &res,
                                    Some(r.namespace.clone()),
                                    r.name.clone(),
                                    true,
                                    cx,
                                )
                            }),
                    ),
            )
            .child(
                div()
                    .text_size(px(12.))
                    .text_color(t.muted)
                    .child(self.selectable_label(
                        t,
                        ("detail-meta", 0),
                        field_id(&r, "meta:"),
                        meta.join("  ·  "),
                        cx,
                    )),
            )
            .when(r.kind != Kind::Secret && r.kind != Kind::ConfigMap, |d| d)
            .when(matches!(r.kind, Kind::Secret | Kind::ConfigMap), |d| {
                d.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(6.))
                        .child(ui::label(t, "USED BY"))
                        .child(if used_by.is_empty() {
                            div()
                                .text_size(px(12.))
                                .text_color(t.faint)
                                .child("No workload in this namespace references it.")
                                .into_any_element()
                        } else {
                            let key = format!("detail:{r}");
                            let open = self.used_by_open.contains(&key);
                            let shown = if open {
                                &used_by[..]
                            } else {
                                &used_by[..used_by.len().min(USED_BY_SHOWN)]
                            };
                            chips(t, "used-by", shown, cx)
                                .when(used_by.len() > USED_BY_SHOWN, |d| {
                                    d.child(more_button(
                                        t,
                                        ("used-by-more", 0),
                                        used_by.len(),
                                        open,
                                        key,
                                        cx,
                                    ))
                                })
                                .into_any_element()
                        }),
                )
            })
            .children(extra);

        let pane = div()
            .id(gpui::SharedString::from(format!(
                "detail-{}-{}",
                r.namespace, r.name
            )))
            .flex()
            .flex_col()
            .flex_1()
            .min_w(px(0.))
            .h_full()
            .overflow_y_scroll()
            .track_scroll(&self.detail_scroll)
            .child(header)
            .children(rows);
        self.scrollbars(t, "sb-detail", &self.detail_scroll, pane, cx)
            .into_any_element()
    }
}

impl KubeHuman {
    /// R17: a value whose long lines aren't wrapped or cut. It scrolls sideways on its
    /// own, with a slim scrollbar below when it overflows. Restricted to the x axis so
    /// the wheel still scrolls the pane up and down.
    pub(crate) fn value_strip(
        &self,
        t: &Theme,
        field: String,
        value: AnyElement,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let handle = self
            .value_scroll
            .borrow_mut()
            .entry(field.clone())
            .or_default()
            .clone();
        let strip = div()
            .id(gpui::SharedString::from(format!("value-{field}")))
            .flex()
            .min_w(px(0.))
            // Room for the scrollbar under the last line, taken back below so rows
            // keep their height: the bar sits in the row's bottom padding.
            .pb(px(9.))
            .overflow_x_scroll()
            .restrict_scroll_to_axis()
            .track_scroll(&handle)
            .whitespace_nowrap()
            .child(div().flex_none().child(value));
        let id = gpui::SharedString::from(format!("sb-value-{field}"));
        self.scrollbars_in(t, id, &handle, strip, Some(&self.detail_scroll), cx)
            .mb(px(-9.))
            .into_any_element()
    }

    /// R17: a value whose text can be selected by dragging (double-click selects all) and copied with ⌘C.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn selectable(
        &self,
        t: &Theme,
        id: (&'static str, usize),
        field: String,
        key: &str,
        text: String,
        secret: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        self.selectable_styled(t, id, field, key, text, secret, &[], cx)
    }

    /// [`Self::selectable`] with base highlights, e.g. YAML syntax colours.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn selectable_styled(
        &self,
        t: &Theme,
        id: (&'static str, usize),
        field: String,
        key: &str,
        text: String,
        secret: bool,
        base: &[(std::ops::Range<usize>, HighlightStyle)],
        cx: &mut Context<Self>,
    ) -> AnyElement {
        self.select_area(t, id, field, key, text, secret, base, cx)
            .font_family(MONO)
            .text_size(px(12.))
            .text_color(t.text)
            .into_any_element()
    }

    /// Selectable plain text (name, labels, key names) that takes the caller's text style.
    pub(crate) fn selectable_label(
        &self,
        t: &Theme,
        id: (&'static str, usize),
        field: String,
        text: String,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<Div> {
        let key = text.clone();
        self.select_area(t, id, field, &key, text, false, &[], cx)
    }

    /// The selection mechanics behind [`Self::selectable_styled`], without a text style.
    #[allow(clippy::too_many_arguments)]
    fn select_area(
        &self,
        t: &Theme,
        id: (&'static str, usize),
        field: String,
        key: &str,
        text: String,
        secret: bool,
        base: &[(std::ops::Range<usize>, HighlightStyle)],
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<Div> {
        let range = self
            .selection
            .as_ref()
            // The text can change under a kept selection (refresh, ages), so match it too.
            .filter(|s| s.field == field && s.text.as_str() == text)
            .map(|s| s.range())
            .filter(|r| !r.is_empty());
        let sel = range.map(|r| {
            let style = HighlightStyle {
                background_color: Some(Hsla::from(t.accent).opacity(0.5)),
                ..Default::default()
            };
            (r, style)
        });
        let highlights = ui::merge_highlights(base, sel);
        let mut styled = StyledText::new(text.clone());
        if !highlights.is_empty() {
            styled = styled.with_highlights(highlights);
        }
        let down_layout = styled.layout().clone();
        let move_layout = down_layout.clone();
        let move_field = field.clone();
        let dragging = self
            .selection
            .as_ref()
            .is_some_and(|s| s.dragging && s.field == field && s.text.as_str() == text);
        let key = key.to_string();
        div()
            .id(id)
            .cursor(CursorStyle::IBeam)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, ev: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    window.focus(&this.focus, cx);
                    let ix = text_index(&down_layout, ev.position, &text);
                    let same = this
                        .selection
                        .as_ref()
                        .filter(|s| s.field == field && s.text.as_str() == text);
                    let (anchor, head) = if ev.click_count >= 2 {
                        (0, text.len())
                    } else if ev.modifiers.shift
                        && let Some(s) = same
                    {
                        (s.anchor, ix)
                    } else {
                        (ix, ix)
                    };
                    this.selection = Some(TextSelection {
                        field: field.clone(),
                        key: key.clone(),
                        text: Zeroizing::new(text.clone()),
                        secret,
                        anchor,
                        head,
                        dragging: ev.click_count < 2,
                    });
                    cx.notify();
                }),
            )
            // While this text is being drag-selected, follow the mouse anywhere in the
            // window. In a value strip, scroll it (and the pane) when the mouse nears an edge.
            .when(dragging, |d| {
                let strip = self.value_scroll.borrow().get(&move_field).cloned();
                let pane = self.detail_scroll.clone();
                let view = cx.entity().downgrade();
                d.child(
                    canvas(
                        |_, _, _| {},
                        move |_, _, window, _| {
                            // Ends the drag even when released outside the window.
                            let up = view.clone();
                            window.on_mouse_event(move |_: &MouseUpEvent, phase, _, cx| {
                                if phase == DispatchPhase::Bubble {
                                    let _ = up.update(cx, |this, _| {
                                        if let Some(s) = this.selection.as_mut() {
                                            s.dragging = false;
                                        }
                                    });
                                }
                            });
                            let (strip, pane) = (strip.clone(), pane.clone());
                            let (layout, view) = (move_layout.clone(), view.clone());
                            window.on_mouse_event(move |ev: &MouseMoveEvent, phase, _, cx| {
                                if phase != DispatchPhase::Bubble
                                    || ev.pressed_button != Some(MouseButton::Left)
                                {
                                    return;
                                }
                                let mut scrolled = false;
                                if let Some(strip) = &strip {
                                    scrolled |= edge_scroll(strip, ev.position, false);
                                    scrolled |= edge_scroll(&pane, ev.position, true);
                                }
                                let _ = view.update(cx, |this, cx| {
                                    let Some(sel) = this.selection.as_mut() else {
                                        return;
                                    };
                                    if !sel.dragging {
                                        return;
                                    }
                                    let ix = text_index(&layout, ev.position, &sel.text);
                                    if ix != sel.head || scrolled {
                                        sel.head = ix;
                                        cx.notify();
                                    }
                                });
                            });
                        },
                    )
                    .absolute()
                    .size_0(),
                )
            })
            .child(styled)
    }
}

/// R17: drag-selecting near or past an edge of a scroll area scrolls it that way,
/// faster the further out the mouse is. Returns whether it moved.
fn edge_scroll(h: &gpui::ScrollHandle, at: gpui::Point<gpui::Pixels>, vertical: bool) -> bool {
    const MARGIN: f32 = 16.;
    const MAX_STEP: f32 = 48.;
    let b = h.bounds();
    let (pos, lo, len, max, off) = if vertical {
        (
            at.y,
            b.origin.y,
            b.size.height,
            h.max_offset().y,
            h.offset().y,
        )
    } else {
        (
            at.x,
            b.origin.x,
            b.size.width,
            h.max_offset().x,
            h.offset().x,
        )
    };
    let (pos, lo, hi) = (f32::from(pos), f32::from(lo), f32::from(lo + len));
    let step = if pos > hi - MARGIN {
        -(pos - (hi - MARGIN)).min(MAX_STEP)
    } else if pos < lo + MARGIN {
        (lo + MARGIN - pos).min(MAX_STEP)
    } else {
        return false;
    };
    let next = (f32::from(off) + step).clamp(-f32::from(max), 0.);
    if next == f32::from(off) {
        return false;
    }
    let cur = h.offset();
    h.set_offset(if vertical {
        gpui::point(cur.x, gpui::px(next))
    } else {
        gpui::point(gpui::px(next), cur.y)
    });
    true
}

/// Byte offset under the pointer, clamped to a char boundary.
fn text_index(layout: &TextLayout, pos: gpui::Point<gpui::Pixels>, text: &str) -> usize {
    let mut ix = layout
        .index_for_position(pos)
        .unwrap_or_else(|i| i)
        .min(text.len());
    while !text.is_char_boundary(ix) {
        ix -= 1;
    }
    ix
}

fn field_id(r: &ResourceRef, key: &str) -> String {
    format!("{}/{}/{}/{key}", r.kind.short(), r.namespace, r.name)
}

impl KubeHuman {
    /// R19: a linked resource that isn't in the snapshot. Keeps Back, and says why.
    fn missing_detail(&self, t: &Theme, r: &ResourceRef, cx: &mut Context<Self>) -> AnyElement {
        let st = self.state();
        let plural = format!("{}s", r.kind.label().to_lowercase());
        let denied = st.is_some_and(|s| {
            [r.namespace.as_str(), "*"].iter().any(|ns| {
                s.snapshot
                    .no_access
                    .get(*ns)
                    .is_some_and(|w| w.contains(plural.as_str()))
            })
        });
        let skipped = r.kind == Kind::Secret && st.is_some_and(|s| s.secrets_skipped());
        let (title, body) = if skipped {
            (
                "Secrets not loaded for all namespaces",
                "Reading every secret in the cluster uses memory and may trigger audit alerts. \
                 Pick namespaces, or load them all.",
            )
        } else if denied {
            (
                "No access",
                "Your account can't list this kind in this namespace.",
            )
        } else if st.is_some_and(|s| s.loading) {
            ("Loading…", "")
        } else {
            (
                "Not found",
                "It's referenced but doesn't exist, or it was deleted since the last refresh.",
            )
        };
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w(px(0.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .px(px(20.))
                    .pt(px(18.))
                    .pb(px(14.))
                    .border_b_1()
                    .border_color(t.border)
                    .child(ui::kind_badge(t, r.kind))
                    .child(
                        div()
                            .flex_shrink(1.)
                            .min_w(px(0.))
                            .text_size(px(17.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(r.name.clone()),
                    )
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(t.muted)
                            .child(r.namespace.clone()),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .justify_center()
                    .child(div().flex().flex_col().child(centered_note(t, title, body)))
                    .when(skipped, |d| {
                        d.child(
                            div().flex().justify_center().child(
                                ui::button(
                                    t,
                                    "missing-load-secrets",
                                    "Load all secrets",
                                    ButtonKind::Secondary,
                                )
                                .on_click(cx.listener(|this, _, _, cx| this.allow_all_secrets(cx))),
                            ),
                        )
                    }),
            )
            .into_any_element()
    }

    /// R19: Back and Forward in the top bar; each dims when it has nowhere to go.
    pub(crate) fn link_buttons(&self, t: &Theme, cx: &mut Context<Self>) -> Div {
        let button = |id: &'static str, icon, tip, back: bool, cx: &mut Context<Self>| {
            let b = ui::icon_button(t, id, icon, tip).occlude();
            if self.can_step_link(back) {
                b.on_click(cx.listener(move |this, _, _, cx| this.step_link(back, cx)))
            } else {
                b.opacity(0.35).cursor_default()
            }
        };
        div()
            .flex()
            .flex_none()
            .child(button("link-back", ui::Icon::Back, "Back (⌘[)", true, cx))
            .child(button(
                "link-forward",
                ui::Icon::Forward,
                "Forward (⌘])",
                false,
                cx,
            ))
    }
}

/// Clickable chips for related resources.
fn chips(t: &Theme, id: &'static str, refs: &[ResourceRef], cx: &mut Context<KubeHuman>) -> Div {
    div()
        .flex()
        .flex_wrap()
        .items_center()
        .gap(px(6.))
        .children(refs.iter().enumerate().map(|(i, r)| {
            let target = r.clone();
            div()
                .id((id, i))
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
                .child(div().text_color(t.faint).child(r.kind.short()))
                .child(r.name.clone())
                .on_click(
                    cx.listener(move |this, _, _, cx| this.follow_link(target.clone(), None, cx)),
                )
        }))
}

/// R11a: Used by lists show this many until expanded.
const USED_BY_SHOWN: usize = 2;

/// R11a: `…` expands a Used by list; once open, it collapses it again.
fn more_button(
    t: &Theme,
    id: (&'static str, usize),
    total: usize,
    open: bool,
    key: String,
    cx: &mut Context<KubeHuman>,
) -> gpui::Stateful<Div> {
    // A text link, not a chip, so it reads as an action: "9 more ⌄" / "Show less ⌃".
    let (text, icon) = if open {
        ("Show less".to_string(), ui::Icon::Collapse)
    } else {
        (format!("{} more", total - USED_BY_SHOWN), ui::Icon::Expand)
    };
    div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .gap(px(3.))
        .h(px(20.))
        .px(px(6.))
        .rounded(px(4.))
        .text_size(px(11.))
        .font_weight(gpui::FontWeight::MEDIUM)
        .text_color(t.accent)
        .cursor_pointer()
        .hover(|s| s.bg(t.accent_soft))
        .child(text)
        .child(
            gpui::svg()
                .path(icon.path())
                .size(px(12.))
                .text_color(t.accent),
        )
        .on_click(cx.listener(move |this, _, _, cx| {
            cx.stop_propagation();
            if !this.used_by_open.remove(&key) {
                this.used_by_open.insert(key.clone());
            }
            cx.notify();
        }))
}

fn used_by_row(
    t: &Theme,
    id: (&'static str, usize),
    refs: &[ResourceRef],
    open: bool,
    key: String,
    cx: &mut Context<KubeHuman>,
) -> impl IntoElement {
    let shown = if open {
        refs.len()
    } else {
        refs.len().min(USED_BY_SHOWN)
    };
    div()
        .id(id)
        .flex()
        .items_center()
        .flex_wrap()
        .gap(px(6.))
        .pt(px(2.))
        .text_size(px(11.))
        .child(div().text_color(t.faint).child("Used by"))
        .children(refs.iter().take(shown).enumerate().map(|(i, r)| {
            let target = r.clone();
            div()
                .id(("used-chip", id.1 * 100 + i))
                .px(px(6.))
                .py(px(1.))
                .rounded(px(4.))
                .bg(t.hover)
                .text_color(t.muted)
                .cursor_pointer()
                .hover(|s| s.text_color(t.text))
                .child(r.to_string())
                .on_click(
                    cx.listener(move |this, _, _, cx| this.open_resource(target.clone(), None, cx)),
                )
        }))
        .when(refs.len() > USED_BY_SHOWN, |d| {
            d.child(more_button(
                t,
                ("used-more", id.1),
                refs.len(),
                open,
                key,
                cx,
            ))
        })
}

fn hit_value(t: &Theme, v: &HitValue, value_matched: bool) -> AnyElement {
    let base = div()
        .flex_1()
        .min_w(px(0.))
        .truncate()
        .font_family(MONO)
        .text_size(px(12.));
    match v {
        HitValue::Matched(s) => {
            let text = format!("{}{}{}", s.before, s.matched, s.after);
            let start = s.before.len();
            base.child(ui::highlighted(
                t,
                text,
                std::iter::once(start..start + s.matched.len()).collect(),
            ))
            .into_any_element()
        }
        HitValue::Preview(p) => base.text_color(t.muted).child(p.clone()).into_any_element(),
        HitValue::Masked => div()
            .flex()
            .flex_1()
            .items_center()
            .gap(px(8.))
            .child(ui::mask(t))
            .when(value_matched, |d| {
                d.child(ui::badge("value matches", t.warn, t.warn_soft))
            })
            .into_any_element(),
        HitValue::Binary(n) => base
            .text_color(t.faint)
            .child(binary_label(*n))
            .into_any_element(),
        HitValue::Reference(r) => base.text_color(t.muted).child(r.clone()).into_any_element(),
    }
}

pub(crate) fn search_box(t: &Theme, input: AnyElement, h: f32) -> Div {
    div()
        .flex()
        .items_center()
        .gap(px(8.))
        .h(px(h))
        .px(px(10.))
        .rounded(px(7.))
        .border_1()
        .border_color(t.border_strong)
        .bg(t.surface)
        .child(
            gpui::svg()
                .flex_none()
                .path(ui::Icon::Search.path())
                .size(px(13.))
                .text_color(t.faint),
        )
        .child(input)
}

struct KeyRow {
    inner: gpui::Stateful<Div>,
    value: AnyElement,
    key: AnyElement,
    focused: bool,
    t: Theme,
    actions: Vec<AnyElement>,
}

fn key_row(
    t: &Theme,
    id: (&'static str, usize),
    key: AnyElement,
    focused: bool,
    value: AnyElement,
) -> KeyRow {
    KeyRow {
        inner: div().id(id),
        value,
        key,
        focused,
        t: *t,
        actions: Vec::new(),
    }
}

impl KeyRow {
    fn child_actions(mut self, actions: Vec<Option<AnyElement>>) -> Self {
        self.actions = actions.into_iter().flatten().collect();
        self
    }
}

impl IntoElement for KeyRow {
    type Element = gpui::Stateful<Div>;

    fn into_element(self) -> Self::Element {
        let t = self.t;
        self.inner
            .flex()
            .flex_col()
            .gap(px(6.))
            .px(px(20.))
            .py(px(12.))
            .relative()
            .border_b_1()
            .border_color(t.border)
            .when(self.focused, |d| {
                d.bg(t.accent_soft).child(
                    div()
                        .absolute()
                        .left_0()
                        .top_0()
                        .bottom_0()
                        .w(px(2.))
                        .bg(t.accent),
                )
            })
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .font_family(MONO)
                            .text_size(px(12.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(self.key),
                    )
                    .children(self.actions),
            )
            .child(div().flex().min_w(px(0.)).child(self.value))
    }
}

fn keys_label(n: usize) -> String {
    format!("{n} key{}", if n == 1 { "" } else { "s" })
}

fn short_type(t: &str) -> &str {
    t.strip_prefix("kubernetes.io/").unwrap_or(t)
}

/// IP hits grouped by object, in order. Hits of one object are next to each other.
/// A Pod, Service or Node in the search results, matched by IP (IP3), name (N3) or both.
pub(crate) struct ObjectRow<'a> {
    pub entry: std::sync::Arc<kh_core::IpEntry>,
    pub name_match: Option<std::ops::Range<usize>>,
    pub ips: &'a [kh_core::IpHit],
}

/// IP matches grouped per object, then name-only matches; an object shows once (N3).
pub(crate) fn object_rows(r: &kh_core::SearchResults) -> Vec<ObjectRow<'_>> {
    use std::collections::HashMap;
    use std::sync::Arc;
    let mut rows: Vec<ObjectRow> = r
        .ip_hits
        .chunk_by(|a, b| Arc::ptr_eq(&a.entry, &b.entry))
        .map(|ips| ObjectRow {
            entry: ips[0].entry.clone(),
            name_match: None,
            ips,
        })
        .collect();
    let at: HashMap<*const kh_core::IpEntry, usize> = rows
        .iter()
        .enumerate()
        .map(|(i, row)| (Arc::as_ptr(&row.entry), i))
        .collect();
    for n in &r.name_hits {
        match at.get(&Arc::as_ptr(&n.entry)) {
            Some(&i) => rows[i].name_match = Some(n.matched.clone()),
            None => rows.push(ObjectRow {
                entry: n.entry.clone(),
                name_match: Some(n.matched.clone()),
                ips: &[],
            }),
        }
    }
    rows
}

/// Manage M8b: the trash action on a ConfigMap or Secret key.
fn delete_button(t: &Theme, i: usize, action: Action, cx: &mut Context<KubeHuman>) -> AnyElement {
    ui::icon_button(t, ("delete", i), ui::Icon::Trash, "Delete key")
        .on_click(cx.listener(move |this, _, w, cx| this.start_action(action.clone(), w, cx)))
        .into_any_element()
}
