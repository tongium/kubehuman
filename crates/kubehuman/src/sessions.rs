//! The Sessions panel on the right ([spec](../../../intent/spec.md) Design → UI): running
//! shells ([exec X8](../../../intent/exec/spec.md)) and port forwards
//! ([P7](../../../intent/port-forward/spec.md)).

use gpui::{
    AnyElement, Context, FontWeight, InteractiveElement, IntoElement, ParentElement,
    StatefulInteractiveElement, Styled, div, prelude::FluentBuilder, px,
};

use crate::app::KubeHuman;
use crate::theme::Theme;
use crate::ui;

impl KubeHuman {
    fn session_count(&self) -> usize {
        self.shells.len() + self.forwards.len()
    }

    /// Shown while any session exists, unless hidden from the top bar.
    pub(crate) fn sessions_shown(&self) -> bool {
        self.session_count() > 0 && !self.sessions_hidden
    }

    /// The width the panel takes from the panes.
    pub(crate) fn sessions_width(&self) -> f32 {
        if self.sessions_shown() {
            self.settings.columns.sessions
        } else {
            0.
        }
    }

    fn toggle_sessions(&mut self, cx: &mut Context<Self>) {
        if self.session_count() > 0 {
            self.sessions_hidden = !self.sessions_hidden;
            cx.notify();
        }
    }

    /// A new session shows the panel.
    pub(crate) fn reveal_sessions(&mut self) {
        self.sessions_hidden = false;
    }

    /// The top bar's Sessions button: always there, icon only, accented while any
    /// session runs, disabled while none does.
    pub(crate) fn sessions_button(&self, t: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let n = self.session_count();
        let shown = self.sessions_shown();
        let fg = if n > 0 { t.accent } else { t.faint };
        let tip = match n {
            0 => "No sessions running".to_string(),
            1 => "Sessions: 1 running".to_string(),
            n => format!("Sessions: {n} running"),
        };
        div()
            .id("sessions-toggle")
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(px(28.))
            .rounded(px(6.))
            .when(n == 0, |d| d.opacity(0.5))
            .when(n > 0, |d| d.cursor_pointer())
            .when(shown, |d| d.bg(t.selected))
            .when(n > 0 && !shown, |d| d.hover(|s| s.bg(t.hover)))
            .tooltip(ui::tip_text(tip))
            .occlude()
            .child(
                gpui::svg()
                    .path(ui::Icon::Terminal.path())
                    .size(px(15.))
                    .text_color(fg),
            )
            .on_click(cx.listener(|this, _, _, cx| this.toggle_sessions(cx)))
            .into_any_element()
    }

    /// Shells, then port forwards, each under its label.
    pub(crate) fn render_sessions_panel(&self, t: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let mut items = self.render_shells(t, cx);
        let forwards = self.render_forwards(t, cx);
        if !items.is_empty() && !forwards.is_empty() {
            let rule = div()
                .flex_none()
                .h(px(1.))
                .mx(px(8.))
                .my(px(6.))
                .bg(t.border);
            items.push(rule.into_any_element());
        }
        items.extend(forwards);
        div()
            .flex()
            .flex_col()
            .flex_none()
            .w(px(self.settings.columns.sessions))
            .h_full()
            .bg(t.sidebar)
            .border_l_1()
            .border_color(t.border)
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .h(px(36.))
                    .pl(px(18.))
                    .pr(px(8.))
                    .border_b_1()
                    .border_color(t.border)
                    .child(
                        div()
                            .flex_1()
                            .text_size(px(12.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(t.muted)
                            .child("Sessions"),
                    )
                    .child(
                        ui::icon_button(t, "sessions-hide", ui::Icon::Minimize, "Hide sessions")
                            .size(px(24.))
                            .on_click(cx.listener(|this, _, _, cx| this.toggle_sessions(cx))),
                    ),
            )
            .child(
                div()
                    .id("sessions")
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h(px(0.))
                    .overflow_y_scroll()
                    .px(px(10.))
                    .py(px(8.))
                    .gap(px(1.))
                    .children(items),
            )
            .into_any_element()
    }
}
