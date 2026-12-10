//! Cluster Info (cluster-info spec C1–C3) and Keyboard Shortcuts (keyboard spec K5) sheets.

use gpui::{AnyElement, Context, FontWeight, IntoElement, Task, div, prelude::*, px};
use kh_kube::KhError;
use kh_kube::info::ServerVersion;

use crate::app::KubeHuman;
use crate::theme::{MONO, Theme};
use crate::ui;

/// The server version for the sheet, asked again each time it opens (C3).
pub struct VersionState {
    pub ctx: String,
    pub result: Option<Result<ServerVersion, KhError>>,
    _task: Task<()>,
}

impl KubeHuman {
    pub(crate) fn load_server_version(&mut self, cx: &mut Context<Self>) {
        let (Some(ctx), Some(configs)) = (self.context.clone(), self.configs.clone()) else {
            return;
        };
        let rx = self.backend.server_version(&configs, ctx.clone());
        let task = cx.spawn(async move |this, cx| {
            let res = rx.await;
            let _ = this.update(cx, |this, cx| {
                if let Some(v) = this.server_version.as_mut() {
                    v.result = res.ok();
                }
                cx.notify();
            });
        });
        self.server_version = Some(VersionState {
            ctx,
            result: None,
            _task: task,
        });
    }

    pub(crate) fn render_cluster_info(&self, t: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let ctx = self.context.clone().unwrap_or_default();
        let details = self.configs.as_ref().and_then(|c| c.details(&ctx));
        let row = |label: &'static str, value: AnyElement| {
            div()
                .flex()
                .items_start()
                .gap(px(16.))
                .py(px(7.))
                .child(
                    div()
                        .w(px(130.))
                        .flex_none()
                        .text_color(t.muted)
                        .child(label),
                )
                .child(div().flex_1().min_w(px(0.)).child(value))
        };
        let text = |s: String| {
            div()
                .font_family(MONO)
                .text_size(px(12.))
                .child(s)
                .into_any_element()
        };
        let faint = |s: &'static str| div().text_color(t.faint).child(s).into_any_element();

        let version: AnyElement = match self
            .server_version
            .as_ref()
            .filter(|v| v.ctx == ctx)
            .and_then(|v| v.result.as_ref())
        {
            None => faint("Loading…"),
            Some(Ok(v)) => text(format!("{} · {}", v.git_version, v.platform)),
            Some(Err(e)) => div()
                .text_color(t.warn)
                .child(format!("{}: {}", e.kind.title(), e.message))
                .into_any_element(),
        };

        let mut rows = vec![row("Context", text(ctx.clone()))];
        match details {
            Some(d) => {
                rows.push(row("Cluster", text(d.cluster)));
                rows.push(row("User", d.user.map_or_else(|| faint("none"), &text)));
                rows.push(row(
                    "Default namespace",
                    text(d.namespace.unwrap_or_else(|| "default".into())),
                ));
                let server: AnyElement = match d.server {
                    Some(url) => {
                        let copy = url.clone();
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .child(div().flex_1().min_w(px(0.)).child(text(url)))
                            .child(
                                ui::icon_button(t, "copy-server", ui::Icon::Copy, "Copy URL")
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.copy_text("API server".into(), copy.clone(), cx)
                                    })),
                            )
                            .into_any_element()
                    }
                    None => faint("not set"),
                };
                rows.push(row("API server", server));
            }
            None => rows.push(row("Cluster", faint("not in the kubeconfig"))),
        }
        rows.push(row("Kubernetes", version));

        let body = div()
            .flex()
            .flex_col()
            .px(px(18.))
            .py(px(10.))
            .children(rows)
            .into_any_element();
        self.sheet(t, "cluster-info", "Cluster info", 520., body, cx)
    }

    pub(crate) fn render_shortcuts(&self, t: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let mut groups: Vec<_> = crate::keys::sheet()
            .into_iter()
            .map(|(title, keys)| {
                div()
                    .flex()
                    .flex_col()
                    .pb(px(8.))
                    .child(div().pt(px(12.)).pb(px(4.)).child(ui::label(t, title)))
                    .children(keys.into_iter().map(|(k, what)| {
                        div()
                            .flex()
                            .items_center()
                            .py(px(3.))
                            .child(div().flex_1().child(what))
                            .child(
                                div()
                                    .px(px(6.))
                                    .py(px(1.))
                                    .rounded(px(4.))
                                    .bg(t.surface)
                                    .border_1()
                                    .border_color(t.border)
                                    .text_size(px(12.))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(t.muted)
                                    .child(k),
                            )
                    }))
            })
            .collect();
        // Two columns: pages and Go on the left, pane keys and app on the right.
        let right = groups.split_off(2);
        let column = |g: Vec<gpui::Div>| div().flex().flex_col().flex_1().children(g);
        let body = div()
            .flex()
            .gap(px(28.))
            .px(px(18.))
            .pb(px(6.))
            .child(column(groups))
            .child(column(right))
            .into_any_element();
        self.sheet(t, "shortcuts", "Keyboard shortcuts", 720., body, cx)
    }
}
