//! The Logs tab of a Pod ([logs spec](../../../intent/logs/spec.md) L1–L13).

use std::collections::VecDeque;
use std::sync::Arc;

use futures::StreamExt;
use gpui::{
    AnyElement, Context, Div, FontWeight, HighlightStyle, IntoElement,
    ListHorizontalSizingBehavior, Overflow, SharedString, Stateful, StyledText, Task, Window, div,
    prelude::*, px, svg, uniform_list,
};
use kh_core::browse::{RawObject, ResType};
use kh_core::logs::{Level, LogLine, json_tokens, parse_line, pretty_json};
use kh_core::text::find_ci;
use kh_kube::KhError;
use kh_kube::logs::{LogEvent, LogRequest};
use serde_json::Value;

use crate::app::KubeHuman;
use crate::browse::DetailTab;
use crate::pages::search_box;
use crate::theme::{MONO, Theme};
use crate::ui;
use crate::view::centered_note;

/// L3.
pub const TAIL: i64 = 1_000;
pub const TAIL_MORE: i64 = 10_000;
/// L5: older lines drop off past this.
pub const MAX_LINES: usize = 50_000;
const ROW_H: f32 = 22.;

/// The logs of one container, in memory only (L12).
pub struct LogView {
    pub ctx: String,
    /// The Pod's browse key, `namespace/name`.
    pub key: String,
    pub container: String,
    pub previous: bool,
    pub follow: bool,
    /// L5a: newest line on top instead of at the bottom.
    pub newest_first: bool,
    pub tail: i64,
    pub lines: VecDeque<Arc<LogLine>>,
    /// The sequence number of `lines[0]`; each line keeps its number as old ones drop off.
    pub first_seq: u64,
    /// L10: sequence numbers of the lines that pass the filter.
    pub shown: Vec<u64>,
    pub filter: String,
    pub level: Option<Level>,
    pub levels_seen: bool,
    pub selected: Option<u64>,
    pub loading: bool,
    pub error: Option<KhError>,
    generation: u64,
    _task: Option<Task<()>>,
}

impl LogView {
    fn line(&self, seq: u64) -> Option<&Arc<LogLine>> {
        let i = seq.checked_sub(self.first_seq)?;
        self.lines.get(usize::try_from(i).ok()?)
    }

    fn passes(&self, l: &LogLine) -> bool {
        (self.level.is_none() || l.level == self.level)
            && (self.filter.is_empty() || find_ci(&l.raw, &self.filter).is_some())
    }

    /// The sequence number of the line at list row `i`, honouring the order (L5a).
    fn shown_at(&self, i: usize) -> Option<u64> {
        let i = if self.newest_first {
            self.shown.len().checked_sub(i + 1)?
        } else {
            i
        };
        self.shown.get(i).copied()
    }

    fn refilter(&mut self) {
        self.shown = (0..self.lines.len() as u64)
            .map(|i| self.first_seq + i)
            .filter(|&s| self.line(s).is_some_and(|l| self.passes(l)))
            .collect();
    }

    fn push(&mut self, raw: Vec<String>) {
        for r in raw {
            let line = Arc::new(parse_line(&r));
            self.levels_seen |= line.level.is_some();
            let seq = self.first_seq + self.lines.len() as u64;
            if self.passes(&line) {
                self.shown.push(seq);
            }
            self.lines.push_back(line);
        }
        if self.lines.len() > MAX_LINES {
            let drop = self.lines.len() - MAX_LINES;
            self.lines.drain(..drop);
            self.first_seq += drop as u64;
            let cut = self.shown.partition_point(|&s| s < self.first_seq);
            self.shown.drain(..cut);
            if self.selected.is_some_and(|s| s < self.first_seq) {
                self.selected = None;
            }
        }
    }
}

/// A container of the Pod, for the picker (L2) and Previous (L4).
pub struct ContainerInfo {
    pub name: String,
    pub init: bool,
    pub restarts: i64,
}

pub fn containers(pod: &RawObject) -> Vec<ContainerInfo> {
    let names = |key: &str| -> Vec<String> {
        pod.body
            .pointer(&format!("/spec/{key}"))
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(|c| c.get("name")?.as_str().map(str::to_string))
                    .collect()
            })
            .unwrap_or_default()
    };
    let restarts = |name: &str| -> i64 {
        ["containerStatuses", "initContainerStatuses"]
            .iter()
            .filter_map(|k| pod.body.pointer(&format!("/status/{k}"))?.as_array())
            .flatten()
            .find(|s| s.get("name").and_then(Value::as_str) == Some(name))
            .and_then(|s| s.get("restartCount")?.as_i64())
            .unwrap_or(0)
    };
    let app = names("containers").into_iter().map(|n| (n, false));
    let init = names("initContainers").into_iter().map(|n| (n, true));
    app.chain(init)
        .map(|(name, init)| ContainerInfo {
            restarts: restarts(&name),
            name,
            init,
        })
        .collect()
}

impl KubeHuman {
    /// L12: keeps the logs in step with the open Pod. Called whenever the open object,
    /// the tab or the context changes.
    pub(crate) fn sync_logs(&mut self, cx: &mut Context<Self>) {
        let pod = self
            .browse_open
            .as_ref()
            .filter(|o| o.res == ResType::pods())
            .map(|o| o.key.clone());
        let same = match (&self.logs, &pod, &self.context) {
            (Some(l), Some(k), Some(ctx)) => &l.key == k && &l.ctx == ctx,
            _ => false,
        };
        if !same {
            self.logs = None;
        }
        if pod.is_none() {
            if self.detail_tab == DetailTab::Logs {
                self.detail_tab = DetailTab::Summary;
            }
            return;
        }
        if self.detail_tab == DetailTab::Logs
            && self.logs.is_none()
            && let Some((_, obj)) = self.opened()
            && let Some(first) = containers(&obj).into_iter().find(|c| !c.init)
        {
            self.start_logs(&obj, first.name, false, false, TAIL, cx);
        }
    }

    fn start_logs(
        &mut self,
        pod: &RawObject,
        container: String,
        previous: bool,
        follow: bool,
        tail: i64,
        cx: &mut Context<Self>,
    ) {
        let (Some(ctx), Some(configs)) = (self.context.clone(), self.configs.clone()) else {
            return;
        };
        self.log_seq += 1;
        let generation = self.log_seq;
        let namespace = pod.namespace.clone().unwrap_or_default();
        // Keep the filter, level and order when only the options change.
        let (filter, level, newest_first) = match &self.logs {
            Some(l) if l.key == pod.key() => (l.filter.clone(), l.level, l.newest_first),
            _ => (String::new(), None, false),
        };
        let req = LogRequest {
            context: ctx.clone(),
            namespace,
            pod: pod.name.clone(),
            container: container.clone(),
            previous,
            tail_lines: tail,
            follow,
        };
        let mut rx = self.backend.logs(&configs, req);
        let task = cx.spawn(async move |this, cx| {
            while let Some(ev) = rx.next().await {
                if this
                    .update(cx, |this, cx| this.apply_log(generation, ev, cx))
                    .is_err()
                {
                    break;
                }
            }
        });
        self.logs = Some(LogView {
            ctx,
            key: pod.key(),
            container,
            previous,
            follow,
            newest_first,
            tail,
            lines: VecDeque::new(),
            first_seq: 0,
            shown: Vec::new(),
            filter,
            level,
            levels_seen: false,
            selected: None,
            loading: true,
            error: None,
            generation,
            _task: Some(task),
        });
        cx.notify();
    }

    fn apply_log(&mut self, generation: u64, ev: LogEvent, cx: &mut Context<Self>) {
        let Some(l) = self.logs.as_mut().filter(|l| l.generation == generation) else {
            return;
        };
        match ev {
            LogEvent::Lines(v) => {
                // L5: stay at the newest end unless the user scrolled away.
                if l.newest_first {
                    let stick = crate::scrollbar::base(&self.log_scroll).offset().y >= px(-1.);
                    l.push(v);
                    if stick {
                        self.log_scroll.scroll_to_item(0, gpui::ScrollStrategy::Top);
                    }
                } else {
                    let stick = self.log_scroll.is_scrolled_to_end().unwrap_or(true);
                    l.push(v);
                    if stick {
                        self.log_scroll.scroll_to_bottom();
                    }
                }
            }
            LogEvent::Failed(e) => l.error = Some(e),
            LogEvent::Done => l.loading = false,
        }
        cx.notify();
    }

    /// Restarts the logs with new options (container, Previous, Follow, Load more).
    pub(crate) fn restart_logs(
        &mut self,
        change: impl FnOnce(&mut String, &mut bool, &mut bool, &mut i64),
        cx: &mut Context<Self>,
    ) {
        let Some(l) = self.logs.as_ref() else { return };
        let (mut container, mut previous, mut follow, mut tail) =
            (l.container.clone(), l.previous, l.follow, l.tail);
        change(&mut container, &mut previous, &mut follow, &mut tail);
        if let Some((_, obj)) = self.opened() {
            self.start_logs(&obj, container, previous, follow, tail, cx);
        }
    }

    /// L6: ⌘R reloads the logs with the same options.
    pub(crate) fn reload_logs(&mut self, cx: &mut Context<Self>) {
        if self.detail_tab == DetailTab::Logs {
            self.restart_logs(|_, _, _, _| {}, cx);
        }
    }

    pub(crate) fn on_log_filter(&mut self, text: String, cx: &mut Context<Self>) {
        if let Some(l) = self.logs.as_mut() {
            l.filter = text.trim().to_string();
            l.refilter();
            cx.notify();
        }
    }

    fn set_log_level(&mut self, level: Option<Level>, cx: &mut Context<Self>) {
        if let Some(l) = self.logs.as_mut() {
            l.level = level;
            l.refilter();
            cx.notify();
        }
    }

    /// L5a: flips between oldest first and newest first, landing on the newest line.
    fn toggle_log_order(&mut self, cx: &mut Context<Self>) {
        if let Some(l) = self.logs.as_mut() {
            l.newest_first = !l.newest_first;
            if l.newest_first {
                self.log_scroll.scroll_to_item(0, gpui::ScrollStrategy::Top);
            } else {
                self.log_scroll.scroll_to_bottom();
            }
            cx.notify();
        }
    }

    fn select_log_line(&mut self, seq: u64, cx: &mut Context<Self>) {
        if let Some(l) = self.logs.as_mut() {
            l.selected = if l.selected == Some(seq) {
                None
            } else {
                Some(seq)
            };
            self.selection = None;
            cx.notify();
        }
    }

    /// L11: ⌘C with no text selected copies the selected line.
    pub(crate) fn copy_log_line(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(l) = self.logs.as_ref() else {
            return false;
        };
        let Some(line) = l.selected.and_then(|s| l.line(s)) else {
            return false;
        };
        let text = line.raw.clone();
        self.copy_text("log line".into(), text, cx);
        true
    }

    fn copy_all_logs(&mut self, cx: &mut Context<Self>) {
        let Some(l) = self.logs.as_ref() else { return };
        let text = l
            .shown
            .iter()
            .filter_map(|&s| l.line(s))
            .map(|x| x.raw.as_str())
            .collect::<Vec<_>>()
            .join("\n");
        let n = l.shown.len();
        self.copy_text(format!("{n} lines"), text, cx);
    }

    // ---------- rendering ----------

    pub(crate) fn render_logs(
        &self,
        t: &Theme,
        pod: &RawObject,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(l) = self.logs.as_ref() else {
            return centered_note(t, "Loading logs…", "");
        };
        let list = containers(pod);
        let current = list.iter().find(|c| c.name == l.container);
        let restarted = current.is_some_and(|c| c.restarts > 0);

        let chip = |id: SharedString, label: String, on: bool| {
            div()
                .id(id)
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
                .child(label)
        };

        let toolbar = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(8.))
            .px(px(20.))
            .py(px(10.))
            .border_b_1()
            .border_color(t.border)
            .child(
                div()
                    .flex_none()
                    .text_size(px(12.))
                    .text_color(t.faint)
                    .child(if list.len() > 1 {
                        "Containers:"
                    } else {
                        "Container:"
                    }),
            )
            .children(list.iter().filter(|_| list.len() > 1).map(|c| {
                let name = c.name.clone();
                let label = if c.init {
                    format!("{} (init)", c.name)
                } else {
                    c.name.clone()
                };
                chip(
                    format!("log-c-{}", c.name).into(),
                    label,
                    c.name == l.container,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    let name = name.clone();
                    this.restart_logs(
                        move |c, prev, _, tail| {
                            *c = name;
                            *prev = false;
                            *tail = TAIL;
                        },
                        cx,
                    )
                }))
            }))
            .when(list.len() == 1, |d| {
                d.child(
                    div()
                        .text_size(px(12.))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(t.text)
                        .child(l.container.clone()),
                )
            })
            .when(restarted || l.previous, |d| {
                d.child(
                    chip("log-previous".into(), "Previous run".into(), l.previous)
                        .tooltip(ui::tip(
                            "The container's last terminated run, like kubectl logs --previous.",
                        ))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.restart_logs(
                                |_, prev, follow, _| {
                                    *prev = !*prev;
                                    *follow = false;
                                },
                                cx,
                            )
                        })),
                )
            })
            .child(div().flex_1())
            .when(!l.previous, |d| {
                d.child(
                    toggle_icon(
                        t,
                        "log-follow",
                        ui::Icon::Follow,
                        l.follow,
                        if l.follow {
                            "Following new lines. Click to stop."
                        } else {
                            "Follow: stream new lines as they're written."
                        },
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.restart_logs(|_, _, follow, _| *follow = !*follow, cx)
                    })),
                )
            })
            .child(
                toggle_icon(
                    t,
                    "log-order",
                    ui::Icon::Order,
                    l.newest_first,
                    if l.newest_first {
                        "Newest first. Click for oldest first."
                    } else {
                        "Oldest first. Click for newest first."
                    },
                )
                .on_click(cx.listener(|this, _, _, cx| this.toggle_log_order(cx))),
            )
            .when(
                !l.follow && !l.loading && l.tail < TAIL_MORE && l.lines.len() as i64 >= l.tail,
                |d| {
                    d.child(
                        ui::button(t, "log-more", "Load more", ui::ButtonKind::Secondary)
                            .tooltip(ui::tip("Load the last 10,000 lines."))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.restart_logs(|_, _, _, tail| *tail = TAIL_MORE, cx)
                            })),
                    )
                },
            )
            .child(
                ui::icon_button(t, "log-copy-all", ui::Icon::Copy, "Copy all shown lines")
                    .on_click(cx.listener(|this, _, _, cx| this.copy_all_logs(cx))),
            );

        let count = if l.filter.is_empty() && l.level.is_none() {
            format!("{} lines", l.lines.len())
        } else {
            format!("{} of {} lines", l.shown.len(), l.lines.len())
        };
        let status = match (&l.error, l.loading, l.follow) {
            (Some(_), _, _) => String::new(),
            (None, true, true) => " · following".into(),
            (None, true, false) => " · loading…".into(),
            (None, false, true) => " · stream ended".into(),
            (None, false, false) => String::new(),
        };
        let filter_row = div()
            .flex()
            .items_center()
            .gap(px(8.))
            .px(px(20.))
            .py(px(8.))
            .border_b_1()
            .border_color(t.border)
            .child(div().w(px(260.)).flex_none().child(search_box(
                t,
                self.log_filter.clone().into_any_element(),
                28.,
            )))
            .when(l.levels_seen, |d| {
                d.child(
                    chip("log-level-all".into(), "All".into(), l.level.is_none())
                        .on_click(cx.listener(|this, _, _, cx| this.set_log_level(None, cx))),
                )
                .children(Level::ALL.into_iter().map(|lv| {
                    chip(
                        format!("log-level-{}", lv.label()).into(),
                        lv.label().into(),
                        l.level == Some(lv),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| this.set_log_level(Some(lv), cx)))
                }))
            })
            .child(div().flex_1())
            .child(
                div()
                    .flex_none()
                    .text_size(px(11.))
                    .text_color(t.faint)
                    .child(format!("{count}{status}")),
            );

        let body: AnyElement = if let Some(e) = &l.error
            && l.lines.is_empty()
        {
            centered_note(t, "Couldn't load logs", &e.message)
        } else if l.lines.is_empty() {
            if l.loading && !l.follow {
                centered_note(t, "Loading logs…", "")
            } else {
                centered_note(
                    t,
                    "No logs",
                    if l.follow {
                        "Waiting for new lines."
                    } else {
                        "The container hasn't written anything yet."
                    },
                )
            }
        } else if l.shown.is_empty() {
            centered_note(t, "No matching lines", "Try another filter or level.")
        } else {
            // L7: measure the widest shown line so the list can scroll sideways to it.
            let widest = l
                .shown
                .iter()
                .enumerate()
                .max_by_key(|(_, s)| l.line(**s).map_or(0, |x| shown_chars(x)))
                .map(|(i, _)| {
                    if l.newest_first {
                        l.shown.len() - 1 - i
                    } else {
                        i
                    }
                });
            let mut list = uniform_list(
                "log-lines",
                l.shown.len(),
                cx.processor(
                    move |this, range: std::ops::Range<usize>, window: &mut Window, cx| {
                        let t = Theme::for_appearance(window.appearance());
                        let Some(l) = this.logs.as_ref() else {
                            return Vec::new();
                        };
                        let rows: Vec<(u64, Arc<LogLine>)> = range
                            .filter_map(|i| {
                                let s = l.shown_at(i)?;
                                Some((s, l.line(s)?.clone()))
                            })
                            .collect();
                        let selected = l.selected;
                        let filter = l.filter.clone();
                        rows.into_iter()
                            .map(|(seq, line)| {
                                log_row(&t, seq, &line, selected == Some(seq), &filter, cx)
                            })
                            .collect()
                    },
                ),
            )
            .with_horizontal_sizing_behavior(ListHorizontalSizingBehavior::Unconstrained)
            .with_width_from_item(widest)
            .track_scroll(&self.log_scroll)
            .flex_1();
            list.style().overflow.x = Some(Overflow::Scroll);
            let h = crate::scrollbar::base(&self.log_scroll);
            self.scrollbars(t, "sb-logs", &h, list, cx)
                .into_any_element()
        };

        let inspector = l.selected.and_then(|s| l.line(s)).map(|line| {
            let (text, colours) = match pretty_json(&line.raw).filter(|_| line.json) {
                Some(j) => {
                    let tokens = json_tokens(&j);
                    (j, ui::yaml_highlights(t, &tokens))
                }
                None => (line.raw.clone(), Vec::new()),
            };
            let raw = line.raw.clone();
            div()
                .flex()
                .flex_col()
                // Its set height, giving way when the pane is short so the lines stay visible.
                .flex_shrink(1.)
                .min_h(px(60.))
                .h(px(self.settings.columns.log_inspector))
                .border_t_1()
                .border_color(t.border_strong)
                .bg(t.surface)
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .px(px(20.))
                        .py(px(6.))
                        .child(ui::label(t, if line.json { "JSON LINE" } else { "LINE" }))
                        .child(div().flex_1())
                        .child(
                            ui::icon_button(t, "log-copy-line", ui::Icon::Copy, "Copy line")
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.copy_text("log line".into(), raw.clone(), cx)
                                })),
                        )
                        .child(
                            ui::icon_button(t, "log-close-line", ui::Icon::Close, "Close")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    if let Some(l) = this.logs.as_mut() {
                                        l.selected = None;
                                    }
                                    cx.notify();
                                })),
                        ),
                )
                .child(
                    div()
                        .id("log-inspector")
                        .flex_1()
                        .overflow_y_scroll()
                        .px(px(20.))
                        .pb(px(10.))
                        .child(self.selectable_styled(
                            t,
                            ("log-line", 0),
                            format!("log/{}/{}", l.key, l.selected.unwrap_or(0)),
                            "log line",
                            text,
                            false,
                            &colours,
                            cx,
                        )),
                )
        });
        // L8: the inspector's top edge sets its height.
        let edge = inspector.is_some().then(|| self.row_splitter(t, cx));

        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h(px(0.))
            .child(toolbar)
            .child(filter_row)
            .when_some(l.error.as_ref().filter(|_| !l.lines.is_empty()), |d, e| {
                d.child(
                    ui::warn_line(t, 12., e.message.clone())
                        .px(px(20.))
                        .py(px(6.)),
                )
            })
            .child(div().flex().flex_col().flex_1().min_h(px(120.)).child(body))
            .children(edge)
            .children(inspector)
            .into_any_element()
    }
}

/// How many characters a row's text takes: message, then `  key=value` per field.
fn shown_chars(line: &LogLine) -> usize {
    line.message.chars().count()
        + line
            .fields
            .iter()
            .map(|(k, v)| k.chars().count() + v.chars().count() + 3)
            .sum::<usize>()
}

/// L7–L9: time, level badge, message, then the other JSON fields dimmed.
fn log_row(
    t: &Theme,
    seq: u64,
    line: &LogLine,
    selected: bool,
    filter: &str,
    cx: &mut Context<KubeHuman>,
) -> AnyElement {
    let time = line.time.map(local_time_ms).unwrap_or_default();
    let mut text = line.message.clone();
    let msg_end = text.len();
    for (k, v) in &line.fields {
        text.push_str("  ");
        text.push_str(k);
        text.push('=');
        text.push_str(v);
    }
    // One byte for one, so highlight ranges stay put: control bytes (`\x00` in Kong's
    // escaped requests) show as spaces.
    let text: String = text
        .chars()
        .map(|c| match c {
            // C1 controls take two bytes, like a no-break space.
            c if c.is_control() && c.len_utf8() == 1 => ' ',
            c if c.is_control() => '\u{a0}',
            c => c,
        })
        .collect();
    let line_colour = match (line.json, line.level) {
        (false, Some(Level::Error)) => t.danger,
        (false, Some(Level::Warn)) => t.warn,
        _ => t.text,
    };
    let mut highlights: Vec<(std::ops::Range<usize>, HighlightStyle)> = Vec::new();
    if msg_end < text.len() {
        highlights.push((
            msg_end..text.len(),
            HighlightStyle {
                color: Some(t.faint.into()),
                ..Default::default()
            },
        ));
    }
    let found = (!filter.is_empty())
        .then(|| find_ci(&text, filter))
        .flatten()
        .map(|r| {
            (
                r,
                HighlightStyle {
                    background_color: Some(t.highlight.into()),
                    ..Default::default()
                },
            )
        });
    let highlights = ui::merge_highlights(&highlights, found);
    div()
        .id(("log-row", seq as usize))
        .flex()
        .items_center()
        .gap(px(10.))
        .h(px(ROW_H))
        .px(px(20.))
        .font_family(MONO)
        .text_size(px(12.))
        .cursor_pointer()
        .when(selected, |d| d.bg(t.selected))
        .when(!selected, |d| d.hover(|s| s.bg(t.hover)))
        // Wide enough for `12-09 14:32:05`; never wraps into the next row.
        .child(
            div()
                .flex_none()
                .w(px(112.))
                .whitespace_nowrap()
                .overflow_hidden()
                .text_color(t.faint)
                .child(time),
        )
        .child(div().flex_none().w(px(34.)).children(line.level.map(|lv| {
            let (fg, bg) = level_colours(t, lv);
            div()
                .flex()
                .justify_center()
                .rounded(px(4.))
                .text_size(px(10.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(fg)
                .bg(bg)
                .child(lv.short())
        })))
        // L7: one line, never cut; the list scrolls sideways instead.
        .child(
            div()
                .flex_none()
                .whitespace_nowrap()
                .text_color(line_colour)
                .child(StyledText::new(text).with_highlights(highlights)),
        )
        .on_click(cx.listener(move |this, _, _, cx| this.select_log_line(seq, cx)))
        .into_any_element()
}

fn level_colours(t: &Theme, lv: Level) -> (gpui::Rgba, gpui::Rgba) {
    match lv {
        Level::Error => (t.danger, t.hover),
        Level::Warn => (t.warn, t.warn_soft),
        Level::Info => (t.accent, t.accent_soft),
        Level::Debug => (t.faint, t.hover),
    }
}

/// `14:32:05.123` today, `12-09 14:32:05` otherwise, in local time.
fn local_time_ms(ms: i64) -> String {
    let tz = jiff::tz::TimeZone::system();
    let Ok(ts) = jiff::Timestamp::from_millisecond(ms) else {
        return String::new();
    };
    let at = ts.to_zoned(tz.clone());
    if at.date() == jiff::Timestamp::now().to_zoned(tz).date() {
        at.strftime("%H:%M:%S%.3f").to_string()
    } else {
        at.strftime("%m-%d %H:%M:%S").to_string()
    }
}

/// An icon button that shows an on/off state (Follow, order).
fn toggle_icon(
    t: &Theme,
    id: &'static str,
    icon: ui::Icon,
    on: bool,
    tooltip: &'static str,
) -> Stateful<Div> {
    let colour = if on { t.accent } else { t.muted };
    div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(28.))
        .rounded(px(6.))
        .border_1()
        .border_color(if on { t.accent } else { t.accent.opacity(0.) })
        .when(on, |d| d.bg(t.accent_soft))
        .when(!on, |d| d.hover(|s| s.bg(t.hover)))
        .cursor_pointer()
        .tooltip(ui::tip(tooltip))
        .child(svg().path(icon.path()).size(px(15.)).text_color(colour))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn view(newest_first: bool) -> LogView {
        let mut v = LogView {
            ctx: String::new(),
            key: String::new(),
            container: String::new(),
            previous: false,
            follow: false,
            newest_first,
            tail: TAIL,
            lines: VecDeque::new(),
            first_seq: 0,
            shown: Vec::new(),
            filter: String::new(),
            level: None,
            levels_seen: false,
            selected: None,
            loading: false,
            error: None,
            generation: 0,
            _task: None,
        };
        v.push(vec!["a".into(), "b".into(), "c".into()]);
        v
    }

    #[test]
    fn order_maps_rows_to_lines() {
        let old = view(false);
        assert_eq!(
            (0..4).map(|i| old.shown_at(i)).collect::<Vec<_>>(),
            [Some(0), Some(1), Some(2), None]
        );
        let new = view(true);
        assert_eq!(
            (0..4).map(|i| new.shown_at(i)).collect::<Vec<_>>(),
            [Some(2), Some(1), Some(0), None]
        );
    }
}
