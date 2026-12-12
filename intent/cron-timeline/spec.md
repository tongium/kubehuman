# Spec: CronJob timeline

From: [intent.md](./intent.md). Status: draft for product owner review. Extends [../spec.md](../spec.md) and [../browse/spec.md](../browse/spec.md); their rules still apply.

## Requirements

### Opening it
- **T1.** On the CronJobs page, a chart icon button sits right of the list's filter box (the modal honours that filter). Clicking it opens **CronJob analytics**, a modal that fills the window but for a margin. Esc, the close button, a click outside, or clicking the icon again closes it. Choices made in it (tab, day, filter, sort) stay until the app quits.
- **T1b.** The title row is a slim bar, darker than the body, with no title text. On the left, a chart icon (hover: "CronJob analytics") and two tabs styled like the detail pane's (B6). On the right: the viewer's offset (T9), the day (T2) and close. Both tabs share the row.

  | Tab | Shows |
  |---|---|
  | **Summary** (default) | Tiles (T1a), runs per hour (T12), and the runs table with export (T13) |
  | **Timeline** | Filter (T7), then the sort titles (T11), hour axis and heat strip (T4, T6), which stay put while the lanes (T5) scroll |
- **T1a.** Four tiles sum up the day for every CronJob in scope (R13) and the list's name filter, whatever the SHOW filter (T7): CronJobs (active and suspended), runs started, the busiest 15 minutes, and the peak hour. Runs come from active CronJobs only.

### What it shows
- **T2.** One day, today, in the viewer's local time. ‹ and › step a day back or forward, and "Today" returns. Only the day view is in this release.
- **T3.** The day is cut into **15-minute slots** (96). Quarter-hours are the most common cron granularity: 30-minute slots would merge the :00 and :15 pile-ups and make short jobs look 30 minutes long.
- **T4.** A **heat strip** on top: each slot is shaded by how many of the shown CronJobs are running in it (suspended ones never fire, so they're never counted), with the busiest slot named ("Busiest 00:00–00:15 · 12 running").
- **T5.** Below it, one lane per CronJob (name and schedule), sorted by first run of the day:
  - With a known duration (T10), each run is a bar from its start. Runs that overlap or touch merge into one bar.
  - Without one, each run is a dot at its start.
  - A schedule that can't be read, or that has no run that day, shows a note in its lane.
  - Suspended CronJobs (under Suspended or All) are drawn faint.
  - Hovering a lane shows its schedule, time zone, average duration, and the number of runs that day.
- **T6.** An hour axis labels every 3 hours, with a rule each hour, and a "now" line on today.
- **T7.** Filter chips: **Active** (default), **Suspended**, **All**. Suspended CronJobs never fire, so Active is the default. The list's name filter and namespace scope (R13) also apply. Lanes aren't links: opening a CronJob would close the modal and lose its place.
- **T11.** Column titles above the lane names (**TIME**, **RUNS**, **DURATION**, styled as U3) order the lanes: **Time** (default, by first run of the day), **Frequency** (most runs that day first), or **Duration** (longest first, by the mean of that day's run durations per T10, so it matches the bars; unknown after). Ties go by first run. Each lane shows what it's sorted by: run count (`96×`), or under Duration, that mean (`1h 18m`). Lanes with no runs, or a schedule that can't be read, always go last.
- **T12.** **Runs per hour**: one column per local hour, 00–24, as tall as the number of runs (Jobs) that start in it, with the count on top and the hour below. Hovering a column shows the hour, its runs, and how many CronJobs they come from. Like the heat strip (T4), it counts only CronJobs that aren't suspended. Runs from the day before that spill past midnight count on their own day, not this one.

### Timing
- **T8.** Schedules follow Kubernetes (robfig `ParseStandard`):
  - five fields, with `*`, `?`, lists, ranges, `/step`, and month and weekday names;
  - weekday 7 is Sunday;
  - when both day-of-month and day-of-week are restricted, a day matches either;
  - `@yearly`, `@annually`, `@monthly`, `@weekly`, `@daily`, `@midnight` and `@hourly`.
  - `@every` has no fixed clock time, so its lane says "Can't read schedule: @every has no clock time".
- **T9.** Runs use `spec.timeZone`, or a `CRON_TZ=`/`TZ=` prefix. Without either, the controller-manager's zone applies; it's assumed to be **UTC**. The title row shows the viewer's offset as `UTC+7 (?)` (`UTC+5:30`, `UTC−3`, `UTC`); hovering it gives the full remark: local time and zone, 15-minute slots, and, once, that zone-less schedules are read as UTC (T1b), and the lane's hover shows the zone used. Times are then converted to local time. A run from the day before that lasts past local midnight shows at the start of the day.
- **T10.** A run's duration:
  - **Past, Job kept:** the Job's real duration (B10). The Job is matched by its `batch.kubernetes.io/cronjob-scheduled-timestamp` annotation, else its `<cronjob>-<unix minutes>` name.
  - **Otherwise** (future, or the Job is gone): the mean of the CronJob's finished Jobs.
  - Kubernetes keeps only a few Jobs (3 succeeded and 1 failed by default), so the hover shows how many Jobs the mean comes from. Jobs still running aren't counted.

### Runs table and export
- **T13.** Summary lists every run that starts that day, by start, from every CronJob in scope (T1a), suspended ones included and marked (T14).
  - Columns: `#` (row number, table only), then the CSV's `start,cron,name,namespace,duration,status`.
  - `start` is local `HH:MM`; `duration` is `HH:MM:SS` per T10, empty (`—` in the table) if unknown. In the table, a real duration is full colour and a mean is faint.
  - The table shows the first 500 rows and says how many more there are; the CSV has them all.
  - An icon-only button in the table's header (tooltip "Export runs as CSV") saves the rows to a file the user picks (default `cronjobs-<date>.csv` in Downloads). A toast confirms, or says there are no runs.
  - Writes only that local file; nothing is sent to the cluster.
- **T14.** `status` is the CronJob's: **Active**, or **Suspended** (its runs won't happen; shown in the warning colour). The table's header says how many rows are suspended. Tiles and charts still count active CronJobs only (T1a, T4, T12).

## Design
- **Model:** `kh-core::cron` parses schedules, lists run times in a window, and builds the timeline (slot counts, runs per hour, merged bars per CronJob) and the runs table and CSV (T13). It uses `jiff` (same pinned version as the app) for time zones. Unit-tested.
- **UI:** `kubehuman::cron_timeline`, shown as a full-window sheet (`Popover::CronTimeline`, so Esc and click-outside work like Settings). The timeline is cached per list data, filter, sort and day, and isn't rebuilt every frame. Bars and dots are positioned by fraction of the day.
- **Read-only:** no new requests. It uses the CronJobs and Jobs lists the page already loads (B7).

## Out of scope
- Week and month views.
- Run history beyond the Jobs the cluster keeps (needs Prometheus or similar).
- Suggesting or changing schedules (read-only).
