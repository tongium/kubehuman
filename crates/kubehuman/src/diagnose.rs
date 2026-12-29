//! EVENTS and HISTORY in the Summary ([diagnose spec](../../../intent/diagnose/spec.md)).

use gpui::{AnyElement, Context, Task, div, prelude::*, px, svg};
use kh_core::browse::{RawObject, ResType};
use kh_core::diagnose::{self, EventRow, Revision};
use kh_core::text::{age, now_unix};
use kh_kube::KhError;

use crate::app::KubeHuman;
use crate::browse::{BrowseOpen, DetailTab};
use crate::manage::Action;
use crate::theme::Theme;
use crate::ui;

/// DG2.
const MAX_EVENTS: usize = 10;
/// DG7: a changing object reloads them at most this often.
const RELOAD_SECS: i64 = 5;

/// DG7: what the Summary shows beyond the open object itself.
pub struct Extras {
    context: String,
    open: BrowseOpen,
    /// The object's `resourceVersion` they were loaded for; `None` reloads.
    version: Option<String>,
    loaded_at: i64,
    events: Option<Result<Vec<EventRow>, KhError>>,
    revisions: Option<Result<Vec<Revision>, KhError>>,
    loading: Option<Task<()>>,
}

type RowFn<'a> =
    &'a mut dyn FnMut(&KubeHuman, String, String, &mut Context<KubeHuman>) -> AnyElement;

impl KubeHuman {
    /// DG7: every second, and when the open object or tab changes.
    pub(crate) fn sync_extras(&mut self, cx: &mut Context<Self>) {
        // DG9.
        if self.deleted_open().is_some() {
            return;
        }
        let shown = (self.detail_tab == DetailTab::Summary)
            .then(|| self.opened())
            .flatten();
        let (Some((res, obj)), Some(open), Some(ctx), Some(configs)) = (
            shown,
            self.browse_open.clone(),
            self.context.clone(),
            self.configs.clone(),
        ) else {
            self.extras = None;
            return;
        };
        let version = kh_core::manage::resource_version(&obj.body)
            .unwrap_or_default()
            .to_string();
        let now = now_unix();
        if !self
            .extras
            .as_ref()
            .is_some_and(|x| x.context == ctx && x.open == open)
        {
            self.extras = Some(Extras {
                context: ctx.clone(),
                open: open.clone(),
                version: None,
                loaded_at: 0,
                events: None,
                revisions: None,
                loading: None,
            });
        }
        let Some(x) = self.extras.as_mut() else {
            return;
        };
        let due = match &x.version {
            None => true,
            Some(v) => *v != version && now - x.loaded_at >= RELOAD_SECS,
        };
        if x.loading.is_some() || !due {
            return;
        }
        x.version = Some(version);
        x.loaded_at = now;
        let events =
            (obj.kind != "Event").then(|| self.backend.events(&configs, ctx.clone(), obj.clone()));
        let sets = (res == ResType::deployments())
            .then(|| self.backend.revisions(&configs, ctx.clone(), obj.clone()));
        x.loading = Some(cx.spawn(async move |this, cx| {
            let stopped = |_| {
                Err(KhError::new(
                    kh_kube::ErrorKind::Other,
                    "The request stopped.",
                ))
            };
            let events = match events {
                Some(rx) => Some(rx.await.unwrap_or_else(stopped)),
                None => None,
            };
            let sets = match sets {
                Some(rx) => Some(rx.await.unwrap_or_else(stopped)),
                None => None,
            };
            let _ = this.update(cx, |this, cx| {
                let Some(x) = this
                    .extras
                    .as_mut()
                    .filter(|x| x.context == ctx && x.open == open)
                else {
                    return;
                };
                x.events = events.map(|r| r.map(|v| diagnose::events(&v)));
                x.revisions = sets.map(|r| r.map(|v| diagnose::revisions(&obj, &v)));
                x.loading = None;
                cx.notify();
            });
        }));
    }

    /// DG7: a refresh reloads them.
    pub(crate) fn refresh_extras(&mut self, cx: &mut Context<Self>) {
        if let Some(x) = self.extras.as_mut() {
            x.version = None;
        }
        self.sync_extras(cx);
    }

    fn extras_for(&self, obj: &RawObject) -> Option<&Extras> {
        self.extras.as_ref().filter(|x| {
            Some(x.context.as_str()) == self.context.as_deref()
                && Some(&x.open) == self.browse_open.as_ref()
                && x.open.key == obj.key()
        })
    }

    /// DG1, DG2.
    pub(crate) fn events_section(
        &self,
        t: &Theme,
        obj: &RawObject,
        now: i64,
        row: RowFn,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if obj.kind == "Event" {
            return None;
        }
        let rows = match self.extras_for(obj).and_then(|x| x.events.as_ref()) {
            None => vec![loading(t, "events-loading")],
            Some(Err(e)) => vec![ui::warn_line(t, 12., e.to_string()).into_any_element()],
            Some(Ok(events)) if events.is_empty() => vec![note(t, "No recent events".into())],
            Some(Ok(events)) => {
                let mut rows: Vec<AnyElement> = events
                    .iter()
                    .take(MAX_EVENTS)
                    .map(|e| {
                        let mut facts = Vec::new();
                        if e.count > 1 {
                            facts.push(format!("×{}", e.count));
                        }
                        facts.extend(e.last.map(|s| age(s, now)));
                        div()
                            .flex()
                            .items_start()
                            .gap(px(8.))
                            .child(div().flex_none().w(px(13.)).pt(px(7.)).children(
                                e.warning.then(|| {
                                    svg()
                                        .path(ui::Icon::Warn.path())
                                        .size(px(13.))
                                        .text_color(t.warn)
                                }),
                            ))
                            .child(div().flex_1().min_w(px(0.)).child(row(
                                self,
                                e.reason.clone(),
                                e.message.clone(),
                                cx,
                            )))
                            .child(facts_line(t, facts.join(" · ")))
                            .into_any_element()
                    })
                    .collect();
                if events.len() > MAX_EVENTS {
                    rows.push(note(t, format!("{} older", events.len() - MAX_EVENTS)));
                }
                rows
            }
        };
        Some(section(t, "EVENTS", rows))
    }

    /// DG3, DG4.
    pub(crate) fn history_section(
        &self,
        t: &Theme,
        obj: &RawObject,
        now: i64,
        row: RowFn,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if self.browse_open.as_ref()?.res != ResType::deployments() {
            return None;
        }
        let rows = match self.extras_for(obj).and_then(|x| x.revisions.as_ref()) {
            None => vec![loading(t, "history-loading")],
            Some(Err(e)) => vec![ui::warn_line(t, 12., e.to_string()).into_any_element()],
            Some(Ok(revs)) if revs.is_empty() => vec![note(t, "No revisions".into())],
            Some(Ok(revs)) => {
                let current = revs.iter().find(|r| r.current);
                let deleted = self.deleted_open().is_some();
                revs.iter()
                    .enumerate()
                    .map(|(i, r)| {
                        let action =
                            current
                                .filter(|_| !r.current && !deleted)
                                .map(|c| Action::RollBack {
                                    namespace: obj.namespace.clone().unwrap_or_default(),
                                    name: obj.name.clone(),
                                    to: r.clone(),
                                    from: c.clone(),
                                });
                        let label = if r.current {
                            format!("Revision {} · current", r.number)
                        } else {
                            format!("Revision {}", r.number)
                        };
                        div()
                            .flex()
                            .items_start()
                            .gap(px(4.))
                            .child(div().flex_1().min_w(px(0.)).child(row(
                                self,
                                label,
                                r.images.clone(),
                                cx,
                            )))
                            .child(facts_line(
                                t,
                                r.created.map(|c| age(c, now)).unwrap_or_default(),
                            ))
                            // As wide as the button, so ages line up.
                            .child(div().flex_none().w(px(28.)).children(action.map(|a| {
                                ui::icon_button(t, ("roll-back", i), ui::Icon::Undo, "Roll back")
                                    .on_click(cx.listener(move |this, _, w, cx| {
                                        this.start_action(a.clone(), w, cx)
                                    }))
                            })))
                            .into_any_element()
                    })
                    .collect()
            }
        };
        Some(section(t, "HISTORY", rows))
    }
}

fn section(t: &Theme, title: &'static str, rows: Vec<AnyElement>) -> AnyElement {
    div()
        .flex()
        .flex_col()
        .px(px(20.))
        .py(px(12.))
        .border_t_1()
        .border_color(t.border)
        .child(div().pb(px(4.)).child(ui::label(t, title)))
        .children(rows)
        .into_any_element()
}

fn note(t: &Theme, text: String) -> AnyElement {
    div()
        .py(px(5.))
        .text_size(px(12.))
        .text_color(t.muted)
        .child(text)
        .into_any_element()
}

fn loading(t: &Theme, id: &'static str) -> AnyElement {
    div()
        .py(px(5.))
        .child(ui::spinner(id, 12., t.muted))
        .into_any_element()
}

/// Count and age, right of a row.
fn facts_line(t: &Theme, text: String) -> AnyElement {
    div()
        .flex_none()
        .pt(px(6.))
        .text_size(px(12.))
        .text_color(t.muted)
        .child(text)
        .into_any_element()
}
