//! Port forwards ([port-forward spec](../../../intent/port-forward/spec.md)): started from
//! the Commands tab (P1), listed at the end of the sidebar (P7).

use futures::StreamExt;
use gpui::{AnyElement, Context, FontWeight, IntoElement, ParentElement, Styled, Task, div, px};
use gpui::{InteractiveElement, StatefulInteractiveElement, prelude::FluentBuilder};
use kh_kube::forward::{ForwardEvent, ForwardKind, ForwardRequest};

use crate::app::KubeHuman;
use crate::theme::Theme;
use crate::ui;

/// One forward. Dropping it stops it (P10): the task owns the backend handle.
pub struct Forward {
    pub id: u64,
    pub ctx: String,
    pub namespace: String,
    pub kind: ForwardKind,
    pub name: String,
    /// The pod's port, or the Service's `port`.
    pub remote: u16,
    /// `None` until listening.
    pub local: Option<u16>,
    /// P4: the pod it reaches, and that pod's port.
    pub pod: Option<(String, u16)>,
    /// P5: the last connection's error, until one succeeds.
    pub error: Option<String>,
    _task: Task<()>,
}

impl Forward {
    pub fn target(&self) -> String {
        let kind = match self.kind {
            ForwardKind::Pod => "pod",
            ForwardKind::Service => "svc",
        };
        format!("{kind}/{}:{}", self.name, self.remote)
    }
}

impl KubeHuman {
    /// P1: the running forward for a Commands row, if any.
    pub(crate) fn forward_for(
        &self,
        namespace: &str,
        kind: &ForwardKind,
        name: &str,
        remote: u16,
    ) -> Option<&Forward> {
        let ctx = self.context.as_deref()?;
        self.forwards.iter().find(|f| {
            f.ctx == ctx
                && f.namespace == namespace
                && &f.kind == kind
                && f.name == name
                && f.remote == remote
        })
    }

    /// P1: starts a forward in the active context.
    pub(crate) fn start_forward(
        &mut self,
        namespace: String,
        kind: ForwardKind,
        name: String,
        remote: u16,
        local: u16,
        cx: &mut Context<Self>,
    ) {
        let (Some(ctx), Some(configs)) = (self.context.clone(), self.configs.clone()) else {
            return;
        };
        if self.forward_for(&namespace, &kind, &name, remote).is_some() {
            return;
        }
        self.forward_seq += 1;
        let id = self.forward_seq;
        let req = ForwardRequest {
            context: ctx.clone(),
            namespace: namespace.clone(),
            kind: kind.clone(),
            name: name.clone(),
            remote,
            local,
        };
        let mut handle = self.backend.port_forward(&configs, req);
        let task = cx.spawn(async move |this, cx| {
            while let Some(ev) = handle.events.next().await {
                if this
                    .update(cx, |this, cx| this.apply_forward(id, ev, cx))
                    .is_err()
                {
                    break;
                }
            }
            // `handle` drops here, or with the task when the forward is removed.
        });
        self.forwards.push(Forward {
            id,
            ctx,
            namespace,
            kind,
            name,
            remote,
            local: None,
            pod: None,
            error: None,
            _task: task,
        });
        cx.notify();
    }

    fn apply_forward(&mut self, id: u64, ev: ForwardEvent, cx: &mut Context<Self>) {
        let Some(i) = self.forwards.iter().position(|f| f.id == id) else {
            return;
        };
        match ev {
            ForwardEvent::Listening { local, pod, remote } => {
                let f = &mut self.forwards[i];
                f.local = Some(local);
                f.pod = Some((pod, remote));
                let text = format!("Forwarding localhost:{local} → {}", f.target());
                self.show_toast(text, cx);
            }
            ForwardEvent::ConnOk => self.forwards[i].error = None,
            ForwardEvent::ConnFailed(e) => self.forwards[i].error = Some(e.message),
            // P6: a forward that couldn't start, or whose listener stopped, goes away.
            ForwardEvent::Failed(e) => {
                let f = self.forwards.remove(i);
                self.show_warn_toast(format!("Port forward {}: {}", f.target(), e.message), cx);
            }
        }
        cx.notify();
    }

    /// P10: Stop ends the listener and its connections.
    pub(crate) fn stop_forward(&mut self, id: u64, cx: &mut Context<Self>) {
        if let Some(i) = self.forwards.iter().position(|f| f.id == id) {
            let f = self.forwards.remove(i);
            let local = f
                .local
                .map(|l| format!("localhost:{l} → "))
                .unwrap_or_default();
            self.show_toast(format!("Stopped {local}{}", f.target()), cx);
        }
    }

    /// P7: the sidebar's PORT FORWARDS rows, empty when there are none.
    pub(crate) fn render_forwards(&self, t: &Theme, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut out = Vec::new();
        if self.forwards.is_empty() {
            return out;
        }
        out.push(
            div()
                .flex_none()
                .h(px(1.))
                .mx(px(8.))
                .my(px(6.))
                .bg(t.border)
                .into_any_element(),
        );
        out.push(
            div()
                .flex_none()
                .px(px(8.))
                .pt(px(4.))
                .pb(px(4.))
                .child(ui::label(t, "PORT FORWARDS"))
                .into_any_element(),
        );
        for f in &self.forwards {
            let id = f.id;
            let (dot, tip) = match (&f.local, &f.error) {
                (None, _) => (t.warn, "Starting…".to_string()),
                (Some(_), Some(e)) => (t.warn, format!("Last connection failed: {e}")),
                (Some(_), None) => (t.success, "Listening".to_string()),
            };
            let tip = match &f.pod {
                Some((pod, port)) if f.kind == ForwardKind::Service => {
                    format!("{tip}\nvia pod/{pod}:{port}")
                }
                _ => tip,
            };
            let title = f
                .local
                .map_or_else(|| "starting…".into(), |l| format!("localhost:{l}"));
            let mut sub = f.target();
            if self.context.as_deref() != Some(f.ctx.as_str()) {
                sub = format!("{} · {sub}", short_context(&f.ctx));
            }
            let addr = f.local.map(|l| format!("localhost:{l}"));
            out.push(
                div()
                    .id(("nav-forward", id as usize))
                    .group("forward-row")
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(9.))
                    .py(px(4.))
                    .px(px(8.))
                    .rounded(px(6.))
                    .cursor_pointer()
                    .text_color(t.muted)
                    .hover(|s| s.bg(t.hover).text_color(t.text))
                    .tooltip(ui::tip_text(tip))
                    .child(
                        div()
                            .flex_none()
                            .size(px(7.))
                            .mx(px(4.))
                            .rounded_full()
                            .bg(dot),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w(px(0.))
                            .child(
                                div()
                                    .truncate()
                                    .text_size(px(13.))
                                    .font_weight(FontWeight::MEDIUM)
                                    .child(title),
                            )
                            .child(
                                div()
                                    .truncate()
                                    .text_size(px(11.))
                                    .text_color(t.faint)
                                    .child(sub),
                            ),
                    )
                    .child(
                        ui::icon_button(t, ("forward-stop", id as usize), ui::Icon::Close, "Stop")
                            .size(px(22.))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                this.stop_forward(id, cx)
                            })),
                    )
                    // P7: a click copies the local address.
                    .when_some(addr, |d, addr| {
                        d.on_click(cx.listener(move |this, _, _, cx| {
                            this.copy_text(addr.clone(), addr.clone(), cx)
                        }))
                    })
                    .into_any_element(),
            );
        }
        out
    }
}

/// The context name after its last `_`, as in the top bar.
fn short_context(ctx: &str) -> &str {
    ctx.rsplit('_').next().unwrap_or(ctx)
}
