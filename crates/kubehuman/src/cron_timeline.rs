//! CronJob analytics ([spec](../../../intent/cron-timeline/spec.md) T1–T13): a day of runs,
//! in a full-window modal opened from the CronJobs page.

use std::cell::RefCell;
use std::sync::Arc;

use gpui::{
    AnyElement, Context, Div, FontWeight, IntoElement, Rgba, ScrollHandle, SharedString, div,
    prelude::*, px, relative,
};
use kh_core::browse::ResType;
use kh_core::cron::{self, LaneSort, Timeline};
use kh_core::text::{find_ci, now_unix};

use crate::app::{KubeHuman, Popover};
use crate::browse::tab_button;
use crate::theme::{MONO, Theme};
use crate::ui;

const NAME_W: f32 = 220.;
const LANE_H: f32 = 36.;

/// T7: which CronJobs the timeline shows.
#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
pub enum CronFilter {
    #[default]
    Active,
    Suspended,
    All,
}

impl CronFilter {
    fn keeps(self, suspended: bool) -> bool {
        match self {
            Self::Active => !suspended,
            Self::Suspended => suspended,
            Self::All => true,
        }
    }
}

/// What the cached timeline was built from: lists, filters, sort and day.
#[derive(Clone, PartialEq, Eq)]
struct CacheKey {
    lists: [(Option<i64>, usize); 2],
    filter: CronFilter,
    sort: LaneSort,
    query: String,
    date: jiff::civil::Date,
}

/// T1a: the day's totals over every CronJob in scope, whatever the SHOW filter.
struct Summary {
    total: usize,
    suspended: usize,
    runs: u32,
    /// Slot label and how many run at once.
    busiest: Option<(String, u32)>,
    /// Hour label, runs and CronJobs.
    peak: Option<(String, u32, u32)>,
}

impl Summary {
    /// Counts from all inputs; runs from the active ones (suspended never fire).
    fn new(all: &[cron::CronInput], active: &Timeline) -> Self {
        let peak = active
            .hourly
            .iter()
            .filter(|h| h.runs > 0)
            .max_by_key(|h| (h.runs, std::cmp::Reverse(h.start)));
        Self {
            total: all.len(),
            suspended: all.iter().filter(|i| i.suspended).count(),
            runs: active.hourly.iter().map(|h| h.runs).sum(),
            busiest: active.busiest().map(|(i, n)| (active.slot_label(i), n)),
            peak: peak.map(|h| {
                (
                    format!("{:02}:00–{}", h.hour, active.clock(h.end)),
                    h.runs,
                    h.cron_jobs,
                )
            }),
        }
    }
}

/// The shown timeline (Timeline tab), and the active one behind the Summary tab (T1a, T12).
struct Data {
    tl: Timeline,
    active: Timeline,
    summary: Summary,
    /// T13: every CronJob's runs, for the table and the CSV.
    rows: Vec<cron::RunRow>,
}

/// T1: the modal's two tabs.
#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
pub enum CronTab {
    #[default]
    Summary,
    Timeline,
}

pub struct CronTimeline {
    pub tab: CronTab,
    pub filter: CronFilter,
    /// T11: lane order.
    pub sort: LaneSort,
    /// T2: days from today.
    pub day: i32,
    scroll: ScrollHandle,
    cache: RefCell<Option<(CacheKey, Arc<Data>)>>,
}

impl Default for CronTimeline {
    fn default() -> Self {
        Self {
            tab: CronTab::default(),
            filter: CronFilter::default(),
            sort: LaneSort::default(),
            day: 0,
            scroll: ScrollHandle::new(),
            cache: RefCell::new(None),
        }
    }
}

impl KubeHuman {
    /// T1: the icon next to the list's filter box that opens the analytics modal.
    pub(crate) fn cron_timeline_button(&self, t: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let on = self.popover == Some(Popover::CronTimeline);
        ui::icon_button(t, "cron-timeline", ui::Icon::Chart, "CronJob analytics")
            .size(px(30.))
            .rounded(px(7.))
            .border_1()
            .border_color(t.border_strong)
            .bg(if on { t.accent_soft } else { t.surface })
            .on_click(cx.listener(|this, _, w, cx| {
                this.cron_timeline
                    .scroll
                    .set_offset(gpui::point(px(0.), px(0.)));
                this.open_popover(Popover::CronTimeline, w, cx)
            }))
            .into_any_element()
    }

    /// T2–T11, built once per lists, filter, sort and day.
    fn cron_timeline_data(&self, cx: &gpui::App) -> Arc<Data> {
        let tz = jiff::tz::TimeZone::system();
        let today = jiff::Timestamp::now().to_zoned(tz.clone()).date();
        let date = today
            .checked_add(jiff::Span::new().days(self.cron_timeline.day))
            .unwrap_or(today);
        let cron_list = self.list_state(&ResType::cron_jobs());
        let jobs_list = self.list_state(&ResType::jobs());
        let sig = |l: Option<&crate::browse::ListState>| {
            l.map_or((None, 0), |l| (l.fetched_at, l.items.len()))
        };
        let key = CacheKey {
            lists: [sig(cron_list), sig(jobs_list)],
            filter: self.cron_timeline.filter,
            sort: self.cron_timeline.sort,
            query: self.list_filter.read(cx).text().trim().to_string(),
            date,
        };
        if let Some((k, d)) = self.cron_timeline.cache.borrow().as_ref()
            && *k == key
        {
            return d.clone();
        }
        let crons: Vec<_> = cron_list
            .map(|l| l.items.clone())
            .unwrap_or_default()
            .into_iter()
            // B2: the list's name filter applies too.
            .filter(|c| key.query.is_empty() || find_ci(&c.name, &key.query).is_some())
            .collect();
        let jobs = jobs_list.map(|l| l.items.clone()).unwrap_or_default();
        let all = cron::inputs(&crons, &jobs, now_unix());
        let pick = |f: CronFilter| -> Vec<_> {
            all.iter()
                .filter(|i| f.keeps(i.suspended))
                .cloned()
                .collect()
        };
        let active = cron::build(&pick(CronFilter::Active), &tz, date);
        let mut tl = if key.filter == CronFilter::Active {
            active.clone()
        } else {
            cron::build(&pick(key.filter), &tz, date)
        };
        cron::sort_lanes(&mut tl.lanes, key.sort);
        let summary = Summary::new(&all, &active);
        let data = Arc::new(Data {
            rows: cron::run_rows(&match key.filter {
                CronFilter::All => tl.clone(),
                _ => cron::build(&all, &tz, date),
            }),
            tl,
            active,
            summary,
        });
        *self.cron_timeline.cache.borrow_mut() = Some((key, data.clone()));
        data
    }

    fn set_cron(
        &mut self,
        f: impl FnOnce(&mut crate::cron_timeline::CronTimeline),
        cx: &mut Context<Self>,
    ) {
        f(&mut self.cron_timeline);
        cx.notify();
    }

    /// T13: save the runs table as CSV where the user picks.
    fn export_cron_csv(&mut self, cx: &mut Context<Self>) {
        let data = self.cron_timeline_data(cx);
        let runs = data.rows.len();
        if runs == 0 {
            self.show_toast("No runs to export".into(), cx);
            return;
        }
        let csv = cron::to_csv(&data.rows);
        let name = format!("cronjobs-{}.csv", data.active.date);
        let dir = dirs::download_dir()
            .or_else(dirs::home_dir)
            .unwrap_or_else(|| ".".into());
        let picked = cx.prompt_for_new_path(&dir, Some(&name));
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(path))) = picked.await else {
                return;
            };
            let to = path.clone();
            let saved = cx
                .background_spawn(async move { std::fs::write(&to, csv) })
                .await;
            let msg = match saved {
                Ok(()) => format!(
                    "Exported {runs} run{} to {}",
                    if runs == 1 { "" } else { "s" },
                    path.display()
                ),
                Err(e) => format!("Couldn't export: {e}"),
            };
            this.update(cx, |this, cx| this.show_toast(msg, cx)).ok();
        })
        .detach();
    }

    /// T1: the modal: tabs and day, then Summary (tiles, runs per hour, runs table) or Timeline (lanes).
    pub(crate) fn render_cron_timeline(&self, t: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let data = self.cron_timeline_data(cx);
        let (tl, sum) = (&data.tl, &data.summary);
        let ct = &self.cron_timeline;
        let (tab, day, filter, sort) = (ct.tab, ct.day, ct.filter, ct.sort);
        let now = now_unix();
        let zoned = jiff::Zoned::now();
        let offset = utc_offset(zoned.offset().seconds());
        let date_label = match day {
            0 => format!("Today, {}", tl.date.strftime("%a %b %-d")),
            _ => tl.date.strftime("%a %b %-d, %Y").to_string(),
        };

        let nav = |id: &'static str, label: &'static str| {
            div()
                .id(id)
                .flex()
                .items_center()
                .justify_center()
                .h(px(24.))
                .min_w(px(24.))
                .px(px(6.))
                .rounded(px(6.))
                .text_color(t.muted)
                .cursor_pointer()
                .hover(|s| s.bg(t.hover).text_color(t.text))
                .child(label)
        };
        let chip =
            |id: &'static str, label: &'static str, on: bool| crate::usage::chip(t, id, label, on);

        // T9: one remark for the tab's lanes, in the header.
        let meta_tl = match tab {
            CronTab::Summary => &data.active,
            CronTab::Timeline => tl,
        };
        // T9: the viewer's offset, with the full remark on hover.
        let meta = {
            let tl = meta_tl;
            let place = zoned
                .time_zone()
                .iana_name()
                .map(|n| format!(", {n}"))
                .unwrap_or_default();
            let tip = format!(
                "Times are in your local time ({offset}{place}).\n15-minute slots.{}",
                if tl.lanes.iter().any(|l| l.zone_assumed) {
                    "\nSchedules without a time zone are read as UTC."
                } else {
                    ""
                }
            );
            div()
                .id("cron-zone")
                .flex()
                .flex_none()
                .items_center()
                .gap(px(4.))
                .px(px(6.))
                .h(px(24.))
                .rounded(px(6.))
                .text_size(px(12.))
                .text_color(t.muted)
                .hover(|s| s.bg(t.hover))
                .tooltip(ui::tip_text(tip))
                .child(offset.clone())
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_center()
                        .size(px(14.))
                        .rounded_full()
                        .border_1()
                        .border_color(t.border_strong)
                        .text_size(px(9.))
                        .text_color(t.faint)
                        .child("?"),
                )
        };

        // Title row: icon and tabs on the left; zone and day (T2) on the right.
        let header = div()
            .flex()
            .flex_1()
            .min_w(px(0.))
            .h_full()
            .items_center()
            .gap(px(6.))
            .child(
                div()
                    .flex()
                    .h_full()
                    .items_center()
                    // The modal's only title: an icon, then tabs styled like the detail pane's.
                    .child(
                        div()
                            .id("cron-title")
                            .flex()
                            .items_center()
                            .pr(px(6.))
                            .tooltip(ui::tip("CronJob analytics"))
                            .child(
                                gpui::svg()
                                    .path(ui::Icon::Chart.path())
                                    .size(px(16.))
                                    .text_color(t.accent),
                            ),
                    )
                    .child(
                        tab_button(t, "cron-tab-summary", "Summary", tab == CronTab::Summary)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.set_cron(|c| c.tab = CronTab::Summary, cx)
                            })),
                    )
                    .child(
                        tab_button(t, "cron-tab-timeline", "Timeline", tab == CronTab::Timeline)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.set_cron(|c| c.tab = CronTab::Timeline, cx)
                            })),
                    ),
            )
            .child(div().flex_1())
            .child(meta)
            .when(day != 0, |d| {
                d.child(
                    nav("cron-today", "Today")
                        .text_size(px(12.))
                        .on_click(cx.listener(|this, _, _, cx| this.set_cron(|c| c.day = 0, cx))),
                )
            })
            .child(
                nav("cron-prev", "‹")
                    .tooltip(ui::tip("Previous day"))
                    .on_click(
                        cx.listener(move |this, _, _, cx| this.set_cron(|c| c.day = day - 1, cx)),
                    ),
            )
            .child(
                div()
                    .min_w(px(130.))
                    .flex()
                    .justify_center()
                    .text_size(px(12.))
                    .font_weight(FontWeight::MEDIUM)
                    .child(date_label),
            )
            .child(nav("cron-next", "›").tooltip(ui::tip("Next day")).on_click(
                cx.listener(move |this, _, _, cx| this.set_cron(|c| c.day = day + 1, cx)),
            ));

        let scroll = div()
            .id("cron-timeline-scroll")
            .flex()
            .flex_col()
            .size_full()
            .gap(px(14.))
            .px(px(20.))
            .py(px(16.))
            .overflow_y_scroll()
            .track_scroll(&ct.scroll);

        let (toolbar, sticky, scroll) = match tab {
            CronTab::Summary => (
                None,
                None,
                scroll
                    .child(self.render_summary_tiles(t, sum))
                    .child(self.render_hourly(t, &data.active))
                    .child(self.render_runs_table(t, &data.rows, cx)),
            ),
            CronTab::Timeline => {
                // T7, T13: filter, export.
                let toolbar = div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(6.))
                    .child(ui::label(t, "SHOW"))
                    .child(
                        chip("cron-f-active", "Active", filter == CronFilter::Active).on_click(
                            cx.listener(|this, _, _, cx| {
                                this.set_cron(|c| c.filter = CronFilter::Active, cx)
                            }),
                        ),
                    )
                    .child(
                        chip(
                            "cron-f-suspended",
                            "Suspended",
                            filter == CronFilter::Suspended,
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.set_cron(|c| c.filter = CronFilter::Suspended, cx)
                        })),
                    )
                    .child(
                        chip("cron-f-all", "All", filter == CronFilter::All).on_click(cx.listener(
                            |this, _, _, cx| this.set_cron(|c| c.filter = CronFilter::All, cx),
                        )),
                    );
                // T6: the hour axis and heat strip stay put while the lanes scroll.
                let sticky = div()
                    .flex_none()
                    .px(px(20.))
                    .pt(px(12.))
                    .pb(px(8.))
                    .border_b_1()
                    .border_color(t.border)
                    .child(self.render_heat(t, tl, sort, cx));
                (
                    Some(toolbar),
                    Some(sticky),
                    scroll
                        .pt(px(0.))
                        .gap(px(0.))
                        .child(self.render_lanes(t, tl, filter, sort, now)),
                )
            }
        };

        let bar = |child: Div| {
            div()
                .flex_none()
                .px(px(20.))
                .py(px(10.))
                .border_b_1()
                .border_color(t.border)
                .child(child)
        };
        let body = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h(px(0.))
            .children(toolbar.map(bar))
            .children(sticky)
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h(px(0.))
                    .child(self.scrollbars(t, "sb-cron", &ct.scroll, scroll, cx)),
            );
        self.sheet_full(
            t,
            "cron-analytics",
            "CronJob analytics",
            header.into_any_element(),
            body.into_any_element(),
            cx,
        )
    }

    /// T1a: the day's totals.
    fn render_summary_tiles(&self, t: &Theme, sum: &Summary) -> Div {
        let tile = |label: &'static str, value: String, note: String| {
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w(px(150.))
                .gap(px(2.))
                .px(px(14.))
                .py(px(10.))
                .rounded(px(8.))
                .border_1()
                .border_color(t.border)
                .child(ui::label(t, label))
                .child(
                    div()
                        .text_size(px(18.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(value),
                )
                .child(
                    div()
                        .truncate()
                        .text_size(px(11.))
                        .text_color(t.faint)
                        .child(note),
                )
        };
        div()
            .flex()
            .flex_wrap()
            .gap(px(10.))
            .child(tile(
                "CRONJOBS",
                sum.total.to_string(),
                format!(
                    "{} active · {} suspended",
                    sum.total - sum.suspended,
                    sum.suspended
                ),
            ))
            .child(tile(
                "RUNS",
                sum.runs.to_string(),
                "Jobs started this day".into(),
            ))
            .child(match &sum.busiest {
                Some((label, n)) => tile(
                    "BUSIEST 15 MIN",
                    label.clone(),
                    format!("{n} running at once"),
                ),
                None => tile("BUSIEST 15 MIN", "—".into(), "no runs".into()),
            })
            .child(match &sum.peak {
                Some((label, runs, crons)) => tile(
                    "PEAK HOUR",
                    label.clone(),
                    format!("{runs} runs from {crons} CronJobs"),
                ),
                None => tile("PEAK HOUR", "—".into(), "no runs".into()),
            })
    }

    /// T13: the active CronJobs' runs, as the CSV has them, with the export button.
    fn render_runs_table(&self, t: &Theme, rows: &[cron::RunRow], cx: &mut Context<Self>) -> Div {
        // Thousands of rows (`* * * * *`) would slow every frame; the CSV has them all.
        const MAX_ROWS: usize = 500;
        let cell = |w: Option<f32>| {
            let d = div().px(px(8.)).truncate();
            match w {
                Some(w) => d.flex_none().w(px(w)),
                None => d.flex_1().min_w(px(0.)),
            }
        };
        let row = || {
            div()
                .flex()
                .items_center()
                .h(px(26.))
                .border_b_1()
                .border_color(t.border)
                .text_size(px(12.))
        };
        let head = row().text_color(t.faint).children(
            [
                ("#", Some(52.)),
                ("START", Some(70.)),
                ("CRON", Some(170.)),
                ("NAME", None),
                ("NAMESPACE", Some(180.)),
                ("DURATION", Some(90.)),
                ("STATUS", Some(100.)),
            ]
            .map(|(l, w)| cell(w).child(ui::label(t, l))),
        );
        let body = rows.iter().take(MAX_ROWS).enumerate().map(|(n, r)| {
            let dur = r.duration();
            row()
                .hover(|s| s.bg(t.hover))
                .child(
                    cell(Some(52.))
                        .font_family(MONO)
                        .text_color(t.faint)
                        .child((n + 1).to_string()),
                )
                .child(cell(Some(70.)).font_family(MONO).child(r.clock.clone()))
                .child(
                    cell(Some(170.))
                        .font_family(MONO)
                        .text_color(t.muted)
                        .child(r.schedule.clone()),
                )
                .child(cell(None).child(r.name.clone()))
                .child(
                    cell(Some(180.))
                        .text_color(t.muted)
                        .child(r.namespace.clone()),
                )
                // T10: real durations in full colour, the mean faint.
                .child(
                    cell(Some(90.))
                        .font_family(MONO)
                        .text_color(if r.real { t.text } else { t.faint })
                        .child(if dur.is_empty() { "—".into() } else { dur }),
                )
                // T14: the CronJob's status.
                .child(
                    cell(Some(100.))
                        .text_color(if r.suspended { t.warn } else { t.muted })
                        .child(r.status()),
                )
        });
        let more = rows.len().saturating_sub(MAX_ROWS);
        div()
            .flex()
            .flex_col()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .pb(px(6.))
                    .child(ui::label(t, "RUNS"))
                    .child(div().flex_1().text_size(px(11.)).text_color(t.faint).child(format!(
                        "{} this day ({} from suspended CronJobs, which won't run) · duration from the run's Job, faint when averaged",
                        rows.len(),
                        rows.iter().filter(|r| r.suspended).count()
                    )))
                    .child(
                        ui::icon_button(t, "cron-export", ui::Icon::Download, "Export runs as CSV")
                            .on_click(cx.listener(|this, _, _, cx| this.export_cron_csv(cx))),
                    ),
            )
            .child(head)
            .children(body)
            .when(rows.is_empty(), |d| {
                d.child(
                    div()
                        .py(px(12.))
                        .text_size(px(12.))
                        .text_color(t.faint)
                        .child("No runs this day."),
                )
            })
            .when(more > 0, |d| {
                d.child(
                    div()
                        .py(px(8.))
                        .text_size(px(11.))
                        .text_color(t.faint)
                        .child(format!("{more} more runs; export to see all.")),
                )
            })
    }

    /// T4, T6: the hour axis over the heat strip.
    fn render_heat(&self, t: &Theme, tl: &Timeline, sort: LaneSort, cx: &mut Context<Self>) -> Div {
        let max = tl.slots.iter().copied().max().unwrap_or(0).max(1);
        let heat_cells: Vec<AnyElement> = tl
            .slots
            .iter()
            .enumerate()
            .map(|(i, &n)| {
                div()
                    .id(("cron-heat", i))
                    .flex_1()
                    .h_full()
                    .bg(heat(t, n, max))
                    .tooltip(ui::tip_text(format!("{} · {n} running", tl.slot_label(i))))
                    .into_any_element()
            })
            .collect();
        let axis = div().relative().h(px(16.)).flex_1().children(
            tl.hours.iter().filter(|(_, h)| h % 3 == 0).map(|(f, h)| {
                div()
                    .absolute()
                    .top_0()
                    .left(relative(*f))
                    .text_size(px(10.))
                    .text_color(t.faint)
                    .font_family(MONO)
                    .child(format!("{h:02}"))
            }),
        );
        let gutter = |child: Div| div().flex_none().w(px(NAME_W)).pr(px(10.)).child(child);
        div()
            .flex()
            .flex_col()
            .gap(px(4.))
            // T11: column titles above the lane names sort the lanes.
            .child(
                div()
                    .flex()
                    .items_end()
                    .child(gutter(
                        div().flex().gap(px(12.)).children(
                            [
                                (
                                    "cron-s-time",
                                    "TIME",
                                    LaneSort::Time,
                                    "Sort by first run of the day",
                                ),
                                (
                                    "cron-s-freq",
                                    "RUNS",
                                    LaneSort::Frequency,
                                    "Sort by runs that day, most first",
                                ),
                                (
                                    "cron-s-dur",
                                    "DURATION",
                                    LaneSort::Duration,
                                    "Sort by mean run duration, longest first",
                                ),
                            ]
                            .map(|(id, label, by, tip)| {
                                ui::sort_title(t, id, label, sort == by, tip).on_click(cx.listener(
                                    move |this, _, _, cx| this.set_cron(|c| c.sort = by, cx),
                                ))
                            }),
                        ),
                    ))
                    .child(axis),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .child(gutter(ui::label(t, "RUNNING")))
                    .child(
                        div()
                            .flex()
                            .flex_1()
                            .h(px(22.))
                            .rounded(px(4.))
                            .overflow_hidden()
                            .children(heat_cells),
                    ),
            )
    }

    /// T5, T6: one lane per CronJob, with hour rules and the "now" line over them.
    fn render_lanes(
        &self,
        t: &Theme,
        tl: &Timeline,
        filter: CronFilter,
        sort: LaneSort,
        now: i64,
    ) -> Div {
        let lanes: Vec<AnyElement> = tl
            .lanes
            .iter()
            .enumerate()
            .map(|(i, lane)| self.render_lane(t, i, lane, sort))
            .collect();
        let rules = div()
            .absolute()
            .top_0()
            .bottom_0()
            .left(px(NAME_W))
            .right_0()
            .children(tl.hours.iter().map(|(f, h)| {
                div()
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .left(relative(*f))
                    .w(px(1.))
                    .bg(if h % 3 == 0 {
                        t.border_strong
                    } else {
                        t.border
                    })
            }))
            .children(tl.fraction(now).map(|f| {
                div()
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .left(relative(f))
                    .w(px(1.))
                    .bg(t.danger)
            }));
        div()
            .relative()
            .flex()
            .flex_col()
            .child(rules)
            .children(lanes)
            .when(tl.lanes.is_empty(), |d| {
                d.child(
                    div()
                        .py(px(20.))
                        .text_size(px(12.))
                        .text_color(t.faint)
                        .child(match filter {
                            CronFilter::Suspended => "No suspended CronJobs here.",
                            _ => "No CronJobs to show.",
                        }),
                )
            })
    }

    /// T5: one CronJob: name and schedule, then its runs.
    fn render_lane(&self, t: &Theme, i: usize, lane: &cron::Lane, sort: LaneSort) -> AnyElement {
        let inp = &lane.input;
        let colour = if inp.suspended { t.faint } else { t.accent };
        let zone = if lane.zone_assumed {
            "UTC (assumed)".to_string()
        } else {
            lane.zone.clone()
        };
        let avg = match inp.avg {
            Some(a) => format!(
                "avg {} from {} Job{}",
                kh_core::text::duration(a.secs),
                a.samples,
                if a.samples == 1 { "" } else { "s" }
            ),
            None => "no finished Jobs, so no duration".into(),
        };
        let mut tip = format!(
            "{}{}\n{} · {zone}\n{} run{} this day · {avg}",
            inp.namespace
                .as_deref()
                .map(|n| format!("{n}/"))
                .unwrap_or_default(),
            inp.name,
            inp.schedule,
            lane.runs,
            if lane.runs == 1 { "" } else { "s" },
        );
        if inp.suspended {
            tip.push_str("\nSuspended");
        }
        let badge = match sort {
            LaneSort::Duration => lane.day_secs().map(kh_core::text::duration),
            _ => (lane.runs > 0).then(|| format!("{}×", lane.runs)),
        };

        let track = div()
            .relative()
            .flex_1()
            .h_full()
            .children(lane.bars.iter().map(|(s, e)| {
                div()
                    .absolute()
                    .top(px(LANE_H / 2. - 5.))
                    .left(relative(*s))
                    .w(relative((e - s).max(0.)))
                    .min_w(px(3.))
                    .h(px(10.))
                    .rounded(px(3.))
                    .bg(colour)
            }))
            .children(lane.dots.iter().map(|s| {
                div()
                    .absolute()
                    .top(px(LANE_H / 2. - 3.5))
                    .left(relative(*s))
                    .ml(px(-3.5))
                    .size(px(7.))
                    .rounded_full()
                    .bg(colour)
            }))
            .children(lane.note.clone().map(|n| {
                div()
                    .absolute()
                    .top(px(LANE_H / 2. - 8.))
                    .left(px(8.))
                    .text_size(px(11.))
                    .text_color(t.faint)
                    .child(n)
            }));

        div()
            .id(("cron-lane", i))
            .flex()
            .items_center()
            .h(px(LANE_H))
            .border_b_1()
            .border_color(t.border)
            .hover(|s| s.bg(t.hover))
            .tooltip(ui::tip_text(tip))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_none()
                    .w(px(NAME_W))
                    .pr(px(10.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(px(0.))
                                    .truncate()
                                    .text_size(px(12.))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(if inp.suspended { t.muted } else { t.text })
                                    .child(SharedString::from(inp.name.clone())),
                            )
                            // T11: what the lanes are sorted by: runs, or the day's mean duration.
                            .children(badge.map(|b| {
                                div()
                                    .flex_none()
                                    .font_family(MONO)
                                    .text_size(px(10.))
                                    .text_color(t.faint)
                                    .child(b)
                            })),
                    )
                    .child(
                        div()
                            .truncate()
                            .font_family(MONO)
                            .text_size(px(10.))
                            .text_color(t.faint)
                            .child(format!(
                                "{}{}",
                                inp.schedule,
                                if lane.zone_assumed {
                                    String::new()
                                } else {
                                    format!(" · {}", lane.zone)
                                }
                            )),
                    ),
            )
            .child(track)
            .into_any_element()
    }
}

impl KubeHuman {
    /// T12: a column per local hour, as tall as the runs that start in it.
    fn render_hourly(&self, t: &Theme, tl: &Timeline) -> Div {
        const H: f32 = 200.;
        let max = tl.hourly.iter().map(|h| h.runs).max().unwrap_or(0);
        let len = (tl.end - tl.start).max(1) as f32;
        let place = |h: &cron::HourCount| {
            (
                (h.start - tl.start) as f32 / len,
                (h.end - h.start) as f32 / len,
            )
        };
        let cols = tl.hourly.iter().enumerate().map(|(i, h)| {
            let (left, width) = place(h);
            let ratio = if max == 0 {
                0.
            } else {
                h.runs as f32 / max as f32
            };
            let tip = format!(
                "{:02}:00–{} · {} run{} from {} CronJob{}",
                h.hour,
                tl.clock(h.end),
                h.runs,
                if h.runs == 1 { "" } else { "s" },
                h.cron_jobs,
                if h.cron_jobs == 1 { "" } else { "s" },
            );
            div()
                .id(("cron-hour", i))
                .absolute()
                .top_0()
                .bottom_0()
                .left(relative(left))
                .w(relative(width))
                .px(px(3.))
                .flex()
                .flex_col()
                .justify_end()
                .items_center()
                .hover(|s| s.bg(t.hover))
                .tooltip(ui::tip_text(tip))
                .when(h.runs > 0, |d| {
                    d.child(
                        div()
                            .text_size(px(10.))
                            .text_color(t.muted)
                            .font_family(MONO)
                            .child(h.runs.to_string()),
                    )
                    .child(
                        div()
                            .w_full()
                            .h(px(((H - 16.) * ratio).max(2.)))
                            .rounded_t(px(3.))
                            .bg(heat(t, h.runs, max)),
                    )
                })
        });
        let labels = tl.hourly.iter().map(|h| {
            let (left, width) = place(h);
            div()
                .absolute()
                .top_0()
                .left(relative(left))
                .w(relative(width))
                .flex()
                .justify_center()
                .text_size(px(10.))
                .text_color(t.faint)
                .font_family(MONO)
                .child(format!("{:02}", h.hour))
        });
        div()
            .flex()
            .flex_col()
            .gap(px(6.))
            .child(
                div()
                    .flex()
                    .items_baseline()
                    .gap(px(8.))
                    .child(ui::label(t, "RUNS PER HOUR"))
                    .child(div().text_size(px(11.)).text_color(t.faint).child(format!(
                        "{} this day · max {max} · active CronJobs",
                        tl.hourly.iter().map(|h| h.runs).sum::<u32>()
                    ))),
            )
            .child(
                div()
                    .relative()
                    .h(px(H))
                    .border_b_1()
                    .border_color(t.border_strong)
                    .children(cols),
            )
            .child(div().relative().h(px(14.)).children(labels))
    }
}

/// T9: `UTC+7`, `UTC+5:30`, `UTC−3`, or `UTC`.
fn utc_offset(secs: i32) -> String {
    if secs == 0 {
        return "UTC".into();
    }
    let sign = if secs < 0 { '−' } else { '+' };
    let (h, m) = (secs.abs() / 3600, secs.abs() / 60 % 60);
    if m == 0 {
        format!("UTC{sign}{h}")
    } else {
        format!("UTC{sign}{h}:{m:02}")
    }
}

/// T4: shade by how many run, relative to the busiest slot.
fn heat(t: &Theme, n: u32, max: u32) -> Rgba {
    if n == 0 {
        return t.hover;
    }
    let r = n as f32 / max as f32;
    Rgba {
        a: 0.18 + 0.82 * r,
        ..t.accent
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn utc_offsets() {
        assert_eq!(super::utc_offset(7 * 3600), "UTC+7");
        assert_eq!(super::utc_offset(19_800), "UTC+5:30");
        assert_eq!(super::utc_offset(-3 * 3600), "UTC−3");
        assert_eq!(super::utc_offset(0), "UTC");
    }
}
