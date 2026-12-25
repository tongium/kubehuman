//! Shells in containers ([exec spec](../../../intent/exec/spec.md)): opened after the
//! confirm (X2), shown in a sheet over the panes (X4), listed in the Sessions panel (X8).

use futures::StreamExt;
use gpui::{
    AnyElement, AppContext, Context, Entity, Focusable, FontWeight, InteractiveElement,
    IntoElement, ParentElement, StatefulInteractiveElement, Styled, Task, Window, div,
    prelude::FluentBuilder, px,
};
use kh_kube::exec::{ExecEvent, ExecRequest};

use crate::app::KubeHuman;
use crate::terminal::{PAD, Terminal};
use crate::theme::Theme;
use crate::ui;

/// Sheet chrome around the terminal, for sizing the shell before the first paint.
const HEADER_H: f32 = 44.;

/// One shell. Dropping it ends it (X10): the task owns the backend handle.
pub struct Shell {
    pub id: u64,
    pub ctx: String,
    pub namespace: String,
    pub pod: String,
    pub container: String,
    pub terminal: Entity<Terminal>,
    /// Connected and not yet exited.
    pub running: bool,
    started: bool,
    _task: Task<()>,
}

impl KubeHuman {
    /// X2: after the confirm, opens a shell and shows it.
    pub(crate) fn open_shell(
        &mut self,
        ctx: String,
        namespace: String,
        pod: String,
        container: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(configs) = self.configs.clone() else {
            return;
        };
        // The sheet covers the list and detail panes; size the shell to fit it.
        let (cw, ch) = Terminal::measure(window);
        let view = window.viewport_size();
        let w = view.width - px(self.settings.columns.sidebar + 2. * PAD);
        let h = view.height - px(HEADER_H + 2. * PAD + 90.);
        let cols = (w / cw).floor().clamp(20., 500.) as u16;
        let rows = (h / ch).floor().clamp(5., 300.) as u16;
        let req = ExecRequest {
            context: ctx.clone(),
            namespace: namespace.clone(),
            pod: pod.clone(),
            container: container.clone(),
            cols,
            rows,
        };
        self.shell_seq += 1;
        let id = self.shell_seq;
        let mut handle = self.backend.exec(&configs, req);
        let input = handle.input.clone();
        let terminal = cx.new(|cx| Terminal::new(input, cols, rows, cx));
        let task = cx.spawn(async move |this, cx| {
            while let Some(ev) = handle.events.next().await {
                if this
                    .update(cx, |this, cx| this.apply_shell(id, ev, cx))
                    .is_err()
                {
                    break;
                }
            }
            // `handle` drops here, or with the task when the shell is ended.
        });
        window.focus(&terminal.focus_handle(cx), cx);
        self.shells.push(Shell {
            id,
            ctx,
            namespace,
            pod,
            container,
            terminal,
            running: false,
            started: false,
            _task: task,
        });
        self.shown_shell = Some(id);
        self.reveal_sessions();
        cx.notify();
    }

    fn apply_shell(&mut self, id: u64, ev: ExecEvent, cx: &mut Context<Self>) {
        let Some(i) = self.shells.iter().position(|s| s.id == id) else {
            return;
        };
        match ev {
            ExecEvent::Started => {
                let s = &mut self.shells[i];
                s.running = true;
                s.started = true;
            }
            ExecEvent::Output(bytes) => {
                self.shells[i]
                    .terminal
                    .update(cx, |t, cx| t.feed(&bytes, cx));
                return;
            }
            // X7: the text stays until the shell is ended.
            ExecEvent::Exited(why) => {
                let s = &mut self.shells[i];
                s.running = false;
                s.terminal.update(cx, |t, cx| t.end(why, cx));
            }
            // X3: it didn't start.
            ExecEvent::Failed(e) => {
                let s = &self.shells[i];
                if s.started {
                    s.terminal.update(cx, |t, cx| t.end(e.message.clone(), cx));
                    self.shells[i].running = false;
                } else {
                    let s = self.shells.remove(i);
                    if self.shown_shell == Some(id) {
                        self.shown_shell = None;
                    }
                    self.show_warn_toast(format!("Shell in {}: {}", s.container, e.message), cx);
                }
            }
        }
        cx.notify();
    }

    /// X8: shows a shell's sheet and gives it the keys.
    pub(crate) fn show_shell(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(s) = self.shells.iter().find(|s| s.id == id) {
            window.focus(&s.terminal.focus_handle(cx), cx);
            self.shown_shell = Some(id);
            cx.notify();
        }
    }

    /// X9: hides the sheet; the shell keeps running.
    pub(crate) fn hide_shell(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.shown_shell.take().is_some() {
            window.focus(&self.focus, cx);
            cx.notify();
        }
    }

    /// X10: End closes the stream and drops the output (X11).
    pub(crate) fn end_shell(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(i) = self.shells.iter().position(|s| s.id == id) {
            let s = self.shells.remove(i);
            if self.shown_shell == Some(id) {
                self.hide_shell(window, cx);
            }
            self.show_toast(format!("Ended shell in {}", s.container), cx);
        }
    }

    /// X4: the shown shell's sheet, over the list and detail panes.
    pub(crate) fn render_shell_sheet(&self, t: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let Some(s) = self
            .shown_shell
            .and_then(|id| self.shells.iter().find(|s| s.id == id))
        else {
            return div().into_any_element();
        };
        let id = s.id;
        let ended = s.terminal.read(cx).ended.clone();
        let place = format!("{}/{} · {}", s.namespace, s.pod, s.ctx);
        let status: AnyElement = match (&ended, s.running) {
            (Some(why), _) => ui::warn_line(t, 12., why.clone()).into_any_element(),
            (None, false) => div()
                .flex()
                .items_center()
                .gap(px(6.))
                .text_size(px(12.))
                .text_color(t.muted)
                .child(ui::spinner("shell-connecting", 11., t.muted))
                .child("Connecting…")
                .into_any_element(),
            (None, true) => div().into_any_element(),
        };
        div()
            .id("shell-sheet")
            .absolute()
            .top_0()
            .bottom_0()
            .left(px(self.settings.columns.sidebar))
            .right(px(self.sessions_width()))
            .flex()
            .flex_col()
            .occlude()
            .bg(t.bg)
            .border_l_1()
            .border_color(t.border)
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(10.))
                    .h(px(HEADER_H))
                    .px(px(14.))
                    .border_b_1()
                    .border_color(t.border)
                    .bg(t.surface)
                    .child(
                        gpui::svg()
                            .flex_none()
                            .path(ui::Icon::Terminal.path())
                            .size(px(15.))
                            .text_color(t.muted),
                    )
                    .child(
                        div()
                            .flex_none()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_size(px(13.))
                            .child(s.container.clone()),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .truncate()
                            .text_size(px(12.))
                            .text_color(t.muted)
                            .child(place),
                    )
                    .child(status)
                    .child(
                        ui::icon_button(
                            t,
                            "shell-hide",
                            ui::Icon::Minimize,
                            "Hide (keeps running)",
                        )
                        .on_click(cx.listener(|this, _, w, cx| this.hide_shell(w, cx))),
                    )
                    .child(
                        ui::icon_button(t, "shell-end", ui::Icon::Close, "End shell")
                            .on_click(cx.listener(move |this, _, w, cx| this.end_shell(id, w, cx))),
                    ),
            )
            .child(div().flex_1().min_h(px(0.)).child(s.terminal.clone()))
            .into_any_element()
    }

    /// X8: the Sessions panel's SHELLS rows, empty when there are none.
    pub(crate) fn render_shells(&self, t: &Theme, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut out = Vec::new();
        if self.shells.is_empty() {
            return out;
        }
        out.push(
            div()
                .flex_none()
                .px(px(8.))
                .pt(px(4.))
                .pb(px(4.))
                .child(ui::label(t, "SHELLS"))
                .into_any_element(),
        );
        for s in &self.shells {
            let id = s.id;
            let active = self.shown_shell == Some(id);
            let (dot, tip) = if s.running {
                (t.success, "Running".to_string())
            } else if let Some(why) = s.terminal.read(cx).ended.clone() {
                (t.faint, why)
            } else {
                (t.warn, "Connecting…".to_string())
            };
            let mut sub = s.pod.clone();
            if self.context.as_deref() != Some(s.ctx.as_str()) {
                let short = s.ctx.rsplit('_').next().unwrap_or(&s.ctx);
                sub = format!("{short} · {sub}");
            }
            out.push(
                div()
                    .id(("nav-shell", id as usize))
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(9.))
                    .py(px(4.))
                    .px(px(8.))
                    .rounded(px(6.))
                    .cursor_pointer()
                    .text_color(if active { t.text } else { t.muted })
                    .when(active, |d| d.bg(t.selected))
                    .when(!active, |d| d.hover(|s| s.bg(t.hover).text_color(t.text)))
                    .tooltip(ui::tip_text(format!(
                        "{tip}\n{}/{} · {}",
                        s.namespace, s.pod, s.ctx
                    )))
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
                                    .child(s.container.clone()),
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
                        ui::icon_button(t, ("shell-end-row", id as usize), ui::Icon::Close, "End")
                            .size(px(22.))
                            .on_click(cx.listener(move |this, _, w, cx| {
                                cx.stop_propagation();
                                this.end_shell(id, w, cx)
                            })),
                    )
                    .on_click(cx.listener(move |this, _, w, cx| this.show_shell(id, w, cx)))
                    .into_any_element(),
            );
        }
        out
    }
}
