//! Live rollout watch ([rollout-watch spec](../../../intent/rollout-watch/spec.md)).

use std::sync::Arc;

use gpui::{AnyElement, Context, FontWeight, Task, div, prelude::*, px};
use kh_core::browse::{self, RawObject, ResType};
use kh_core::rollout::Progress;
use kh_core::text::{age, now_unix};
use kh_kube::KhError;
use kh_kube::rollout::RolloutRead;

use crate::app::{KubeHuman, Place};
use crate::browse::{BrowseOpen, health_color};
use crate::theme::Theme;
use crate::ui;

/// RW4: a watch gives up after this long.
const MAX_SECS: i64 = 600;

#[derive(Clone, PartialEq, Eq)]
pub enum Outcome {
    Running,
    /// RW4: done or failed (the last `progress` says which), or stopped by time.
    Finished,
    TimedOut,
}

pub struct Rollout {
    pub context: String,
    pub res: ResType,
    pub namespace: String,
    pub name: String,
    started: i64,
    pub progress: Option<Progress>,
    pub pods: Vec<Arc<RawObject>>,
    pub error: Option<String>,
    pub outcome: Outcome,
    /// RW2: the read in flight; a tick is skipped while it runs.
    reading: Option<Task<()>>,
}

impl Rollout {
    fn is(&self, ctx: &str, res: &ResType, key: &str) -> bool {
        self.context == ctx
            && &self.res == res
            && format!("{}/{}", self.namespace, self.name) == key
    }
}

impl KubeHuman {
    /// RW1: starts (or restarts) the watch on a Deployment or StatefulSet.
    pub(crate) fn start_rollout(
        &mut self,
        context: String,
        res: ResType,
        namespace: String,
        name: String,
        cx: &mut Context<Self>,
    ) {
        if res != ResType::deployments() && res != ResType::stateful_sets() {
            return;
        }
        let key = format!("{namespace}/{name}");
        self.rollouts.retain(|r| !r.is(&context, &res, &key));
        self.rollouts.push(Rollout {
            context,
            res,
            namespace,
            name,
            started: now_unix(),
            progress: None,
            pods: Vec::new(),
            error: None,
            outcome: Outcome::Running,
            reading: None,
        });
        self.rollout_tick(cx);
    }

    /// RW2: once a second, from the app's ticker.
    pub(crate) fn rollout_tick(&mut self, cx: &mut Context<Self>) {
        let Some(configs) = self.configs.clone() else {
            return;
        };
        let now = now_unix();
        let mut changed = false;
        for i in 0..self.rollouts.len() {
            let r = &mut self.rollouts[i];
            if r.outcome != Outcome::Running || r.reading.is_some() {
                continue;
            }
            if now - r.started >= MAX_SECS {
                r.outcome = Outcome::TimedOut;
                changed = true;
                continue;
            }
            let rx = self.backend.rollout_status(
                &configs,
                r.context.clone(),
                r.res.clone(),
                r.namespace.clone(),
                r.name.clone(),
            );
            let (ctx, res, key) = (
                r.context.clone(),
                r.res.clone(),
                format!("{}/{}", r.namespace, r.name),
            );
            r.reading = Some(cx.spawn(async move |this, cx| {
                let got = rx.await.unwrap_or_else(|_| {
                    Err(KhError::new(
                        kh_kube::ErrorKind::Other,
                        "The request stopped.",
                    ))
                });
                let _ = this.update(cx, |this, cx| this.rollout_read(&ctx, &res, &key, got, cx));
            }));
        }
        if changed {
            cx.notify();
        }
    }

    fn rollout_read(
        &mut self,
        ctx: &str,
        res: &ResType,
        key: &str,
        got: Result<RolloutRead, KhError>,
        cx: &mut Context<Self>,
    ) {
        let Some(r) = self.rollouts.iter_mut().find(|r| r.is(ctx, res, key)) else {
            return;
        };
        r.reading = None;
        if r.outcome != Outcome::Running {
            return;
        }
        let read = match got {
            Ok(read) => read,
            Err(e) => {
                // RW5: shown, and tried again next tick.
                r.error = Some(e.to_string());
                cx.notify();
                return;
            }
        };
        let progress = kh_core::rollout::progress(&read.object);
        r.error = None;
        r.pods = read.pods.into_iter().map(Arc::new).collect();
        // RW4: a rollout counts as done before its old pods finish terminating; keep
        // reading until they're gone.
        let finished = match &progress {
            Progress::Done(_) => !r.pods.iter().any(|p| p.deleting),
            p => p.finished(),
        };
        r.progress = Some(progress);
        if finished {
            r.outcome = Outcome::Finished;
        }
        // The Summary's other fields show the fresh object too.
        let object = Arc::new(read.object);
        if let Some(l) = self.states.get_mut(ctx).and_then(|s| s.lists.get_mut(res))
            && let Some(slot) = l.items.iter_mut().find(|o| o.key() == key)
        {
            *slot = object;
        }
        if finished && self.context.as_deref() == Some(ctx) {
            self.load_list(res.clone(), cx);
            self.load_list(ResType::pods(), cx);
        }
        cx.notify();
    }

    /// RW3: × stops the watch and hides its section.
    fn stop_rollout(&mut self, ctx: String, res: ResType, key: String, cx: &mut Context<Self>) {
        self.rollouts.retain(|r| !r.is(&ctx, &res, &key));
        cx.notify();
    }

    /// RW3: the ROLLOUT section for the open object, if it has a watch.
    pub(crate) fn rollout_section(
        &self,
        t: &Theme,
        obj: &RawObject,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let ctx = self.context.as_deref()?;
        let res = &self.browse_open.as_ref()?.res;
        let key = obj.key();
        let r = self.rollouts.iter().find(|r| r.is(ctx, res, &key))?;
        let terminating = r.pods.iter().filter(|p| p.deleting).count();
        let (line, color) = match (&r.outcome, &r.progress) {
            (Outcome::TimedOut, _) => ("Stopped watching after 10 minutes".to_string(), t.muted),
            (Outcome::Running, Some(Progress::Done(_))) if terminating > 0 => (
                format!(
                    "Rolled out · {terminating} old {} terminating",
                    if terminating == 1 { "pod" } else { "pods" }
                ),
                t.text,
            ),
            (_, Some(Progress::Done(s))) => (s.clone(), t.success),
            (_, Some(Progress::Failed(s))) => (s.clone(), t.danger),
            (_, Some(Progress::Waiting(s))) => (s.clone(), t.text),
            (_, None) => ("Reading…".to_string(), t.muted),
        };
        let running = r.outcome == Outcome::Running;
        let (c2, res2, key2) = (ctx.to_string(), res.clone(), key.clone());
        let now = now_unix();
        let pods = r.pods.iter().enumerate().map(|(i, p)| {
            let ps = browse::pod_status(p);
            let images: Vec<&str> = p
                .body
                .pointer("/spec/containers")
                .and_then(|v| v.as_array())
                .into_iter()
                .flatten()
                .filter_map(|c| c.get("image").and_then(|v| v.as_str()))
                .collect();
            let mut facts = vec![ps.status.text.clone(), format!("{} ready", ps.ready)];
            if ps.restarts > 0 {
                facts.push(format!("{} restarts", ps.restarts));
            }
            if let Some(c) = p.created {
                facts.push(age(c, now));
            }
            let to = Place::Browse(BrowseOpen {
                res: ResType::pods(),
                key: p.key(),
            });
            div()
                .id(("rollout-pod", i))
                .flex()
                .items_start()
                .gap(px(8.))
                .px(px(6.))
                .py(px(4.))
                .rounded(px(6.))
                .cursor_pointer()
                .hover(|s| s.bg(t.hover))
                .on_click(cx.listener(move |this, _, _, cx| this.follow(to.clone(), cx)))
                .child(
                    div()
                        .mt(px(5.))
                        .size(px(7.))
                        .rounded_full()
                        .flex_none()
                        .bg(health_color(t, ps.status.health)),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.))
                        .flex()
                        .flex_col()
                        .child(
                            div()
                                .flex()
                                .flex_wrap()
                                .gap_x(px(8.))
                                .text_size(px(12.))
                                .child(p.name.clone())
                                .child(div().text_color(t.muted).child(facts.join(" · "))),
                        )
                        .child(
                            div()
                                .text_size(px(11.))
                                .text_color(t.faint)
                                .child(images.join(", ")),
                        ),
                )
        });
        Some(
            div()
                .flex()
                .flex_col()
                .gap(px(6.))
                .px(px(20.))
                .py(px(12.))
                .border_b_1()
                .border_color(t.border)
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .child(ui::label(t, "ROLLOUT"))
                        .child(div().flex_1())
                        .child(
                            ui::icon_button(t, "rollout-stop", ui::Icon::Close, "Stop watching")
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.stop_rollout(c2.clone(), res2.clone(), key2.clone(), cx)
                                })),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .when(running, |d| {
                            d.child(ui::spinner("rollout-spin", 12., t.muted))
                        })
                        .child(
                            div()
                                .text_size(px(13.))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(color)
                                .child(line),
                        ),
                )
                .children(
                    r.error
                        .clone()
                        .map(|e| ui::warn_line(t, 12., e).text_color(t.danger)),
                )
                .when(r.pods.is_empty() && r.progress.is_some(), |d| {
                    d.child(
                        div()
                            .text_size(px(12.))
                            .text_color(t.muted)
                            .child("No pods match its selector."),
                    )
                })
                .children(pods)
                .into_any_element(),
        )
    }
}
