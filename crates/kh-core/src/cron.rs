//! CronJob timeline ([spec](../../../intent/cron-timeline/spec.md) T2–T13): cron schedules,
//! their run times, and a day of 15-minute slots.

use std::sync::Arc;

use jiff::Timestamp;
use jiff::civil::{Date, DateTime};
use jiff::tz::TimeZone;

use crate::browse::{RawObject, group_children, job_duration};

/// T3: slot length.
pub const SLOT_SECS: i64 = 15 * 60;

// ---------- schedules (T8) ----------

/// A parsed five-field schedule. Bit `n` set means value `n` matches.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Schedule {
    minutes: u64,
    hours: u32,
    dom: u32,
    months: u16,
    dow: u8,
    /// robfig: a field starting with `*` or `?` is "star"; dom and dow then AND, else OR.
    dom_star: bool,
    dow_star: bool,
}

const MONTHS: [&str; 12] = [
    "jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec",
];
const DAYS: [&str; 7] = ["sun", "mon", "tue", "wed", "thu", "fri", "sat"];

/// T8: parses a schedule as Kubernetes does. A `CRON_TZ=`/`TZ=` prefix is returned apart.
pub fn parse(expr: &str) -> Result<(Schedule, Option<String>), String> {
    let mut expr = expr.trim();
    let mut tz = None;
    for p in ["CRON_TZ=", "TZ="] {
        if let Some(rest) = expr.strip_prefix(p) {
            let (name, rest) = rest.split_once(char::is_whitespace).ok_or("no schedule")?;
            tz = Some(name.to_string());
            expr = rest.trim();
        }
    }
    let fields: Vec<&str> = match expr.to_ascii_lowercase().as_str() {
        "@yearly" | "@annually" => vec!["0", "0", "1", "1", "*"],
        "@monthly" => vec!["0", "0", "1", "*", "*"],
        "@weekly" => vec!["0", "0", "*", "*", "0"],
        "@daily" | "@midnight" => vec!["0", "0", "*", "*", "*"],
        "@hourly" => vec!["0", "*", "*", "*", "*"],
        e if e.starts_with("@every") => return Err("@every has no clock time".into()),
        e if e.starts_with('@') => return Err(format!("unknown descriptor {expr}")),
        _ => expr.split_whitespace().collect(),
    };
    if fields.len() != 5 {
        return Err(format!("expected 5 fields, got {}", fields.len()));
    }
    let star = |f: &str| f.starts_with('*') || f.starts_with('?');
    let mut dow = field(fields[4], 0, 7, &DAYS)?;
    if dow & (1 << 7) != 0 {
        dow = (dow | 1) & !(1 << 7);
    }
    Ok((
        Schedule {
            minutes: field(fields[0], 0, 59, &[])?,
            hours: field(fields[1], 0, 23, &[])? as u32,
            dom: field(fields[2], 1, 31, &[])? as u32,
            months: field(fields[3], 1, 12, &MONTHS)? as u16,
            dow: dow as u8,
            dom_star: star(fields[2]),
            dow_star: star(fields[4]),
        },
        tz,
    ))
}

/// One field: comma-separated `*`, `?`, `n`, `a-b`, each with an optional `/step`.
fn field(f: &str, min: u32, max: u32, names: &[&str]) -> Result<u64, String> {
    // Names map to their index; months are 1-based.
    let base = if names.len() == 12 { 1 } else { 0 };
    let num = |s: &str| -> Result<u32, String> {
        let l = s.to_ascii_lowercase();
        if let Some(i) = names.iter().position(|n| *n == l) {
            return Ok(i as u32 + base);
        }
        let n: u32 = s.parse().map_err(|_| format!("bad value {s:?}"))?;
        if n < min || n > max {
            return Err(format!("{n} out of range {min}-{max}"));
        }
        Ok(n)
    };
    let mut bits = 0u64;
    for part in f.split(',') {
        let (range, step) = match part.split_once('/') {
            Some((r, s)) => (r, s.parse::<u32>().map_err(|_| format!("bad step {s:?}"))?),
            None => (part, 1),
        };
        if step == 0 {
            return Err("step 0".into());
        }
        let (lo, hi) = match range {
            "*" | "?" => (min, max),
            r => match r.split_once('-') {
                Some((a, b)) => (num(a)?, num(b)?),
                // robfig: `n/step` runs from n to the max.
                None if part.contains('/') => (num(r)?, max),
                None => {
                    let n = num(r)?;
                    (n, n)
                }
            },
        };
        if lo > hi {
            return Err(format!("range {lo}-{hi} is backwards"));
        }
        let mut v = lo;
        while v <= hi {
            bits |= 1 << v;
            v += step;
        }
    }
    Ok(bits)
}

impl Schedule {
    fn matches_day(&self, d: Date) -> bool {
        if self.months & (1 << d.month()) == 0 {
            return false;
        }
        let dom = self.dom & (1 << d.day()) != 0;
        let dow = self.dow & (1 << d.weekday().to_sunday_zero_offset()) != 0;
        if self.dom_star || self.dow_star {
            dom && dow
        } else {
            dom || dow
        }
    }

    /// Run times in `[from, to)`, as Unix seconds, in order.
    pub fn runs(&self, tz: &TimeZone, from: i64, to: i64) -> Vec<i64> {
        let (Ok(f), Ok(t)) = (Timestamp::from_second(from), Timestamp::from_second(to)) else {
            return Vec::new();
        };
        let mut day = f.to_zoned(tz.clone()).date();
        let last = t.to_zoned(tz.clone()).date();
        let mut out = Vec::new();
        while day <= last {
            if self.matches_day(day) {
                for h in (0..24).filter(|h| self.hours & (1 << h) != 0) {
                    for m in (0..60).filter(|m| self.minutes & (1 << m) != 0) {
                        let dt = DateTime::new(day.year(), day.month(), day.day(), h, m, 0, 0);
                        let Ok(z) = dt.and_then(|dt| tz.to_ambiguous_zoned(dt).compatible()) else {
                            continue;
                        };
                        let s = z.timestamp().as_second();
                        if s >= from && s < to {
                            out.push(s);
                        }
                    }
                }
            }
            let Ok(next) = day.tomorrow() else { break };
            day = next;
        }
        out.sort_unstable();
        out.dedup();
        out
    }
}

// ---------- one CronJob (T9, T10) ----------

/// T10: the mean of finished Jobs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Avg {
    pub secs: i64,
    pub samples: usize,
}

/// What the timeline needs from a CronJob.
#[derive(Clone, Debug)]
pub struct CronInput {
    pub key: String,
    pub name: String,
    pub namespace: Option<String>,
    pub schedule: String,
    pub time_zone: Option<String>,
    pub suspended: bool,
    pub avg: Option<Avg>,
    /// T10: the finished Jobs still kept, by scheduled time.
    pub past: Vec<PastJob>,
}

/// A finished Job of a CronJob (T10).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PastJob {
    /// Its scheduled time (unix seconds).
    pub scheduled: i64,
    /// Its real duration.
    pub secs: i64,
}

/// T10: the mean duration of finished Jobs; running ones aren't counted.
pub fn mean_duration(jobs: &[Arc<RawObject>], now: i64) -> Option<Avg> {
    let done: Vec<i64> = jobs
        .iter()
        .filter_map(|j| job_duration(j, now))
        .filter(|d| !d.running && d.secs >= 0)
        .map(|d| d.secs)
        .collect();
    (!done.is_empty()).then(|| Avg {
        secs: done.iter().sum::<i64>() / done.len() as i64,
        samples: done.len(),
    })
}

/// When the controller scheduled Job `j`: its annotation (Kubernetes 1.28+), else the
/// `<cronjob>-<unix minutes>` name the controller gives it.
pub fn scheduled_at(j: &RawObject) -> Option<i64> {
    j.body
        .pointer("/metadata/annotations/batch.kubernetes.io~1cronjob-scheduled-timestamp")
        .and_then(|v| v.as_str())
        .and_then(|s| s.parse::<Timestamp>().ok())
        .map(|t| t.as_second())
        .or_else(|| {
            let mins: i64 = j.name.rsplit_once('-')?.1.parse().ok()?;
            Some(mins * 60)
        })
}

/// T10: each finished Job with a scheduled time, and its real duration.
fn past_runs(jobs: &[Arc<RawObject>], now: i64) -> Vec<PastJob> {
    let mut out: Vec<PastJob> = jobs
        .iter()
        .filter_map(|j| {
            let d = job_duration(j, now).filter(|d| !d.running && d.secs >= 0)?;
            Some(PastJob {
                scheduled: scheduled_at(j)?,
                secs: d.secs,
            })
        })
        .collect();
    out.sort_unstable_by_key(|p| p.scheduled);
    out
}

/// The timeline inputs for CronJobs, with each one's Jobs (B3) for its mean duration.
pub fn inputs(cron_jobs: &[Arc<RawObject>], jobs: &[Arc<RawObject>], now: i64) -> Vec<CronInput> {
    let by_parent = group_children("CronJob", jobs);
    cron_jobs
        .iter()
        .map(|c| {
            let spec = c.body.get("spec");
            let s = |k: &str| spec.and_then(|s| s.get(k)).and_then(|v| v.as_str());
            let key = c.key();
            let jobs = by_parent.get(&key).map(Vec::as_slice).unwrap_or(&[]);
            CronInput {
                avg: mean_duration(jobs, now),
                past: past_runs(jobs, now),
                key,
                name: c.name.clone(),
                namespace: c.namespace.clone(),
                schedule: s("schedule").unwrap_or("").to_string(),
                time_zone: s("timeZone").map(String::from),
                suspended: spec
                    .and_then(|s| s.get("suspend"))
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false),
            }
        })
        .collect()
}

// ---------- the day (T2–T6) ----------

/// One run: its start and how long it took (`real`, from its Job) or is expected to
/// take (the mean, T10).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Run {
    pub start: i64,
    pub secs: Option<i64>,
    pub real: bool,
}

/// T5: one CronJob's lane. Positions are fractions of the day, 0.0–1.0.
#[derive(Clone, Debug)]
pub struct Lane {
    pub input: CronInput,
    /// The zone runs are computed in, and whether it's the assumed UTC (T9).
    pub zone: String,
    pub zone_assumed: bool,
    /// Runs starting within the day.
    pub runs: usize,
    pub first: Option<i64>,
    /// Each run starting within the day, in order (T13).
    pub starts: Vec<Run>,
    pub bars: Vec<(f32, f32)>,
    pub dots: Vec<f32>,
    pub note: Option<String>,
}

impl Lane {
    /// T11: the mean duration of the day's runs, real or expected (T10).
    pub fn day_secs(&self) -> Option<i64> {
        let v: Vec<i64> = self.starts.iter().filter_map(|r| r.secs).collect();
        (!v.is_empty()).then(|| v.iter().sum::<i64>() / v.len() as i64)
    }
}

#[derive(Clone, Debug)]
pub struct Timeline {
    pub date: Date,
    pub start: i64,
    pub end: i64,
    /// T4: how many lanes run in each slot; suspended ones aren't counted.
    pub slots: Vec<u32>,
    pub lanes: Vec<Lane>,
    /// T6: (fraction, hour) at each local hour.
    pub hours: Vec<(f32, i8)>,
    /// T12: runs started in each local hour.
    pub hourly: Vec<HourCount>,
    view_tz: TimeZone,
}

/// T12: one local hour of the bar chart. Suspended CronJobs aren't counted.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HourCount {
    pub start: i64,
    pub end: i64,
    pub hour: i8,
    /// Runs (Jobs) that start in the hour.
    pub runs: u32,
    /// CronJobs with at least one of those runs.
    pub cron_jobs: u32,
}

impl Timeline {
    /// T4: the busiest slot, if any runs.
    pub fn busiest(&self) -> Option<(usize, u32)> {
        let (i, n) = self
            .slots
            .iter()
            .enumerate()
            .max_by_key(|(i, n)| (**n, std::cmp::Reverse(*i)))?;
        (*n > 0).then_some((i, *n))
    }

    /// `00:00–00:15` for slot `i`, in local time.
    pub fn slot_label(&self, i: usize) -> String {
        let s = self.start + i as i64 * SLOT_SECS;
        format!(
            "{}–{}",
            self.clock(s),
            self.clock((s + SLOT_SECS).min(self.end))
        )
    }

    /// `HH:MM` local; the day's end shows as `24:00`.
    pub fn clock(&self, unix: i64) -> String {
        if unix >= self.end {
            return "24:00".into();
        }
        Timestamp::from_second(unix)
            .map(|t| {
                t.to_zoned(self.view_tz.clone())
                    .strftime("%H:%M")
                    .to_string()
            })
            .unwrap_or_default()
    }

    /// Where `unix` falls in the day, if it does.
    pub fn fraction(&self, unix: i64) -> Option<f32> {
        (unix >= self.start && unix < self.end)
            .then(|| (unix - self.start) as f32 / (self.end - self.start) as f32)
    }
}

/// T11: how lanes are ordered.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum LaneSort {
    /// By first run of the day.
    #[default]
    Time,
    /// Most runs that day first.
    Frequency,
    /// Longest runs that day first (T10 durations, averaged); none known after.
    Duration,
}

/// T11: lanes with no runs (or an unreadable schedule) always go last; ties go by name.
pub fn sort_lanes(lanes: &mut [Lane], by: LaneSort) {
    lanes.sort_by(|a, b| {
        let key = |l: &Lane| {
            let avg = l.day_secs().map(std::cmp::Reverse);
            (
                l.first.is_none(),
                std::cmp::Reverse(l.runs),
                (avg.is_none(), avg),
                l.first,
            )
        };
        let (ka, kb) = (key(a), key(b));
        let primary = match by {
            LaneSort::Time => (ka.0, ka.3).cmp(&(kb.0, kb.3)),
            LaneSort::Frequency => (ka.0, ka.1, ka.3).cmp(&(kb.0, kb.1, kb.3)),
            LaneSort::Duration => (ka.0, ka.2, ka.3).cmp(&(kb.0, kb.2, kb.3)),
        };
        primary.then_with(|| {
            (&a.input.name, &a.input.namespace).cmp(&(&b.input.name, &b.input.namespace))
        })
    });
}

/// T2–T6: the timeline of `date` in `view_tz`.
pub fn build(inputs: &[CronInput], view_tz: &TimeZone, date: Date) -> Timeline {
    let bound = |d: Date| {
        view_tz
            .to_ambiguous_zoned(d.to_datetime(jiff::civil::Time::midnight()))
            .compatible()
            .map(|z| z.timestamp().as_second())
            .unwrap_or(0)
    };
    let start = bound(date);
    let end = date.tomorrow().map(bound).unwrap_or(start + 86_400);
    let len = (end - start).max(1);
    let n_slots = ((len + SLOT_SECS - 1) / SLOT_SECS) as usize;
    let frac = |s: i64| ((s - start).clamp(0, len)) as f32 / len as f32;
    let mut slots = vec![0u32; n_slots];

    // T12: (start, input index) of every run that counts.
    let mut starts: Vec<(i64, usize)> = Vec::new();
    let mut lanes: Vec<Lane> = inputs
        .iter()
        .enumerate()
        .map(|(idx, inp)| {
            let mut lane = Lane {
                input: inp.clone(),
                zone: "UTC".into(),
                zone_assumed: true,
                runs: 0,
                first: None,
                starts: Vec::new(),
                bars: Vec::new(),
                dots: Vec::new(),
                note: None,
            };
            let (sched, prefix_tz) = match parse(&inp.schedule) {
                Ok(p) => p,
                Err(e) => {
                    lane.note = Some(format!("Can't read schedule: {e}"));
                    return lane;
                }
            };
            let tz = match inp.time_zone.clone().or(prefix_tz) {
                Some(name) => match TimeZone::get(&name) {
                    Ok(tz) => {
                        lane.zone = name;
                        lane.zone_assumed = false;
                        tz
                    }
                    Err(_) => {
                        lane.note = Some(format!("Unknown time zone {name}"));
                        return lane;
                    }
                },
                None => TimeZone::UTC,
            };
            // T10: a run's real duration if its Job is known, else the mean.
            let avg = inp.avg.map(|a| a.secs);
            let job = |r: i64| {
                inp.past
                    .binary_search_by_key(&r, |p| p.scheduled)
                    .ok()
                    .map(|i| inp.past[i])
            };
            // T9: a run from the day before may last past midnight.
            let lookback = inp
                .past
                .iter()
                .map(|p| p.secs)
                .chain(avg)
                .max()
                .unwrap_or(0)
                .clamp(0, 86_400);
            let runs = sched.runs(&tz, start - lookback, end);
            let mut hit = vec![false; n_slots];
            let slot = |s: i64| (((s - start) / SLOT_SECS) as usize).min(n_slots - 1);
            for &r in &runs {
                let kept = job(r);
                let known = kept.map(|p| p.secs);
                let dur = known.or(avg).map(|d| d.clamp(0, 86_400));
                if r >= start {
                    lane.runs += 1;
                    lane.first.get_or_insert(r);
                    lane.starts.push(Run {
                        start: r,
                        secs: dur,
                        real: known.is_some(),
                    });
                } else if dur.is_none_or(|d| r + d <= start) {
                    continue;
                }
                match dur {
                    Some(d) => {
                        let e = (r + d.max(1)).min(end);
                        if e <= start {
                            continue;
                        }
                        let (s0, e0) = (r.max(start), e);
                        for h in &mut hit[slot(s0)..=slot(e0 - 1)] {
                            *h = true;
                        }
                        match lane.bars.last_mut() {
                            Some(last) if frac(s0) <= last.1 => last.1 = last.1.max(frac(e0)),
                            _ => lane.bars.push((frac(s0), frac(e0))),
                        }
                    }
                    None => {
                        // One dot per slot: `* * * * *` would be 1440 otherwise.
                        let i = slot(r);
                        if !hit[i] {
                            hit[i] = true;
                            lane.dots.push(frac(r));
                        }
                    }
                }
            }
            // T4, T12: suspended CronJobs never fire, so they never add heat or runs.
            if !inp.suspended {
                starts.extend(runs.iter().filter(|r| **r >= start).map(|r| (*r, idx)));
                for (c, h) in slots.iter_mut().zip(&hit) {
                    *c += *h as u32;
                }
            }
            if runs.is_empty() {
                lane.note = Some("No runs this day".into());
            }
            lane
        })
        .collect();
    sort_lanes(&mut lanes, LaneSort::Time);

    let mut hours = Vec::new();
    let mut hourly: Vec<HourCount> = Vec::new();
    let mut h = start;
    while h < end {
        if let Ok(z) = Timestamp::from_second(h).map(|t| t.to_zoned(view_tz.clone())) {
            hours.push((frac(h), z.hour()));
            if let Some(last) = hourly.last_mut() {
                last.end = h;
            }
            hourly.push(HourCount {
                start: h,
                end,
                hour: z.hour(),
                runs: 0,
                cron_jobs: 0,
            });
            // Next local hour boundary, which DST may shift.
            let next = z
                .datetime()
                .with()
                .minute(0)
                .second(0)
                .subsec_nanosecond(0)
                .build()
                .ok()
                .and_then(|dt| dt.checked_add(jiff::Span::new().hours(1)).ok())
                .and_then(|dt| view_tz.to_ambiguous_zoned(dt).compatible().ok())
                .map(|z| z.timestamp().as_second());
            match next {
                Some(n) if n > h => h = n,
                _ => h += 3600,
            }
        } else {
            break;
        }
    }

    starts.sort_unstable();
    for hc in &mut hourly {
        let mut seen: Vec<usize> = Vec::new();
        for &(_, idx) in starts.iter().filter(|(s, _)| *s >= hc.start && *s < hc.end) {
            hc.runs += 1;
            if !seen.contains(&idx) {
                seen.push(idx);
            }
        }
        hc.cron_jobs = seen.len() as u32;
    }

    Timeline {
        date,
        start,
        end,
        slots,
        lanes,
        hours,
        hourly,
        view_tz: view_tz.clone(),
    }
}

// ---------- runs table and export (T13) ----------

/// T13: one run in the runs table and the CSV.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RunRow {
    pub start: i64,
    /// Local `HH:MM`.
    pub clock: String,
    pub schedule: String,
    pub name: String,
    pub namespace: String,
    /// Per T10; `real` when it comes from the run's own Job.
    pub secs: Option<i64>,
    pub real: bool,
    /// T14: the CronJob is suspended, so the run won't happen.
    pub suspended: bool,
}

impl RunRow {
    /// T14: the CronJob's status.
    pub fn status(&self) -> &'static str {
        if self.suspended {
            "Suspended"
        } else {
            "Active"
        }
    }

    /// `HH:MM:SS`, or empty when unknown.
    pub fn duration(&self) -> String {
        self.secs
            .map(|s| format!("{:02}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60))
            .unwrap_or_default()
    }
}

/// T13: every run starting that day, by start, from every lane (T14 marks suspended ones).
pub fn run_rows(tl: &Timeline) -> Vec<RunRow> {
    let mut rows: Vec<RunRow> = tl
        .lanes
        .iter()
        .flat_map(|l| {
            l.starts.iter().map(move |r| RunRow {
                start: r.start,
                clock: tl.clock(r.start),
                schedule: l.input.schedule.clone(),
                name: l.input.name.clone(),
                namespace: l.input.namespace.clone().unwrap_or_default(),
                secs: r.secs,
                real: r.real,
                suspended: l.input.suspended,
            })
        })
        .collect();
    rows.sort_by(|a, b| (a.start, &a.namespace, &a.name).cmp(&(b.start, &b.namespace, &b.name)));
    rows
}

/// T13: the rows as CSV: `start,cron,name,namespace,duration,status`.
pub fn to_csv(rows: &[RunRow]) -> String {
    let mut out = String::from("start,cron,name,namespace,duration,status\n");
    for r in rows {
        let fields = [
            r.clock.clone(),
            r.schedule.clone(),
            r.name.clone(),
            r.namespace.clone(),
            r.duration(),
            r.status().to_string(),
        ];
        let line: Vec<String> = fields.iter().map(|f| csv_field(f)).collect();
        out.push_str(&line.join(","));
        out.push('\n');
    }
    out
}

fn csv_field(f: &str) -> String {
    if f.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", f.replace('"', "\"\""))
    } else {
        f.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use jiff::civil::date;

    fn utc(y: i16, mo: i8, d: i8, h: i8, mi: i8) -> i64 {
        TimeZone::UTC
            .to_ambiguous_zoned(DateTime::new(y, mo, d, h, mi, 0, 0).unwrap())
            .compatible()
            .unwrap()
            .timestamp()
            .as_second()
    }

    fn day_runs(expr: &str, d: Date) -> Vec<(i8, i8)> {
        let (s, _) = parse(expr).unwrap();
        let from = utc(d.year(), d.month(), d.day(), 0, 0);
        s.runs(&TimeZone::UTC, from, from + 86_400)
            .into_iter()
            .map(|t| {
                let z = Timestamp::from_second(t).unwrap().to_zoned(TimeZone::UTC);
                (z.hour(), z.minute())
            })
            .collect()
    }

    fn input(name: &str, schedule: &str, avg: Option<i64>) -> CronInput {
        CronInput {
            key: format!("ns/{name}"),
            name: name.into(),
            namespace: Some("ns".into()),
            schedule: schedule.into(),
            time_zone: None,
            suspended: false,
            avg: avg.map(|secs| Avg { secs, samples: 1 }),
            past: Vec::new(),
        }
    }

    #[test]
    fn fields() {
        let d = date(2026, 12, 10); // Thursday
        assert_eq!(
            day_runs("*/15 2 * * *", d),
            [(2, 0), (2, 15), (2, 30), (2, 45)]
        );
        assert_eq!(
            day_runs("5,10-12 0 * * *", d),
            [(0, 5), (0, 10), (0, 11), (0, 12)]
        );
        assert_eq!(day_runs("50/5 23 * * *", d), [(23, 50), (23, 55)]);
        assert_eq!(day_runs("@hourly", d).len(), 24);
        assert_eq!(day_runs("@daily", d), [(0, 0)]);
        assert_eq!(day_runs("0 9 * * MON-FRI", d), [(9, 0)]);
        assert!(day_runs("0 9 * * sat,7", d).is_empty());
        assert_eq!(day_runs("0 9 * DEC thu", d), [(9, 0)]);
    }

    #[test]
    fn dom_or_dow() {
        // Both restricted: either matches. 10th is a Thursday, not Monday: still runs.
        assert_eq!(day_runs("0 1 10 * MON", date(2026, 12, 10)), [(1, 0)]);
        assert_eq!(day_runs("0 1 10 * MON", date(2026, 12, 14)), [(1, 0)]);
        assert!(day_runs("0 1 10 * MON", date(2026, 12, 15)).is_empty());
        // `*` in either: both must match.
        assert!(day_runs("0 1 * * MON", date(2026, 12, 10)).is_empty());
        assert!(day_runs("0 1 */2 * MON", date(2026, 12, 10)).is_empty());
    }

    #[test]
    fn bad_schedules() {
        assert!(parse("@every 5m").is_err());
        assert!(parse("* * *").is_err());
        assert!(parse("61 * * * *").is_err());
        assert!(parse("*/0 * * * *").is_err());
        assert_eq!(
            parse("CRON_TZ=Asia/Bangkok 0 1 * * *")
                .unwrap()
                .1
                .as_deref(),
            Some("Asia/Bangkok")
        );
    }

    #[test]
    fn zones_and_spill() {
        let bkk = TimeZone::get("Asia/Bangkok").unwrap(); // UTC+7
        // Viewer in Bangkok: a UTC midnight job runs at 07:00 local.
        let tl = build(&[input("a", "0 0 * * *", None)], &bkk, date(2026, 12, 10));
        assert_eq!(tl.slots.len(), 96);
        assert_eq!(tl.lanes[0].dots, [7. / 24.]);
        assert_eq!(tl.slots[28], 1);
        assert!(tl.lanes[0].zone_assumed);
        // timeZone set: runs at 00:00 Bangkok.
        let mut b = input("b", "0 0 * * *", None);
        b.time_zone = Some("Asia/Bangkok".into());
        let tl = build(&[b], &bkk, date(2026, 12, 10));
        assert_eq!(tl.lanes[0].dots, [0.]);
        // 23:30 local daily for 2h: yesterday's run fills 00:00–01:30, today's 23:30–24:00.
        let mut c = input("c", "30 23 * * *", Some(7200));
        c.time_zone = Some("Asia/Bangkok".into());
        let tl = build(&[c], &bkk, date(2026, 12, 10));
        assert_eq!(tl.lanes[0].bars, [(0., 1.5 / 24.), (23.5 / 24., 1.)]);
        assert_eq!(tl.lanes[0].runs, 1);
        assert_eq!(&tl.slots[..7], [1, 1, 1, 1, 1, 1, 0]);
        assert_eq!(tl.slots[94..], [1, 1]);
    }

    #[test]
    fn heat_and_merge() {
        let tl = build(
            &[
                input("a", "*/5 0 * * *", Some(600)), // merges into 00:00–01:05
                input("b", "0 0 * * *", None),
                input("c", "nope", None),
            ],
            &TimeZone::UTC,
            date(2026, 12, 10),
        );
        let a = tl.lanes.iter().find(|l| l.input.name == "a").unwrap();
        assert_eq!(a.bars.len(), 1);
        assert_eq!(a.runs, 12);
        assert_eq!(&tl.slots[..6], [2, 1, 1, 1, 1, 0]);
        assert_eq!(tl.busiest(), Some((0, 2)));
        assert_eq!(tl.slot_label(0), "00:00–00:15");
        assert_eq!(tl.slot_label(95), "23:45–24:00");
        assert!(
            tl.lanes
                .last()
                .unwrap()
                .note
                .as_deref()
                .unwrap()
                .starts_with("Can't read")
        );
        assert_eq!(tl.hours.len(), 24);
    }

    #[test]
    fn suspended_adds_no_heat() {
        let mut s = input("s", "0 0 * * *", None);
        s.suspended = true;
        let tl = build(&[s], &TimeZone::UTC, date(2026, 12, 10));
        assert_eq!(tl.lanes[0].dots, [0.]);
        assert_eq!(tl.busiest(), None);
        assert!(tl.hourly.iter().all(|h| h.runs == 0));
    }

    #[test]
    fn sorting() {
        let mut tl = build(
            &[
                input("late-often", "*/30 12-23 * * *", None),
                input("early-once", "0 1 * * *", None),
                input("bad", "nope", None),
            ],
            &TimeZone::UTC,
            date(2026, 12, 10),
        );
        let names = |tl: &Timeline| {
            tl.lanes
                .iter()
                .map(|l| l.input.name.clone())
                .collect::<Vec<_>>()
        };
        assert_eq!(names(&tl), ["early-once", "late-often", "bad"]);
        sort_lanes(&mut tl.lanes, LaneSort::Frequency);
        assert_eq!(names(&tl), ["late-often", "early-once", "bad"]);
    }

    #[test]
    fn hourly_counts() {
        let tl = build(
            &[
                input("a", "*/15 * * * *", None),
                input("b", "0 0,5 * * *", Some(7200)),
            ],
            &TimeZone::UTC,
            date(2026, 12, 10),
        );
        assert_eq!(tl.hourly.len(), 24);
        assert_eq!((tl.hourly[0].runs, tl.hourly[0].cron_jobs), (5, 2));
        assert_eq!((tl.hourly[1].runs, tl.hourly[1].cron_jobs), (4, 1));
        assert_eq!(tl.hourly[23].end, tl.end);
        // Yesterday's runs spill into the bars, not into today's counts.
        let mut c = input("c", "30 23 * * *", Some(7200));
        c.time_zone = Some("UTC".into());
        let tl = build(&[c], &TimeZone::UTC, date(2026, 12, 10));
        assert_eq!(tl.hourly.iter().map(|h| h.runs).sum::<u32>(), 1);
        assert_eq!(tl.hourly[23].runs, 1);
    }

    #[test]
    fn real_durations_and_csv() {
        let d = date(2026, 12, 10);
        // Past run at 01:00 took 30 min; 13:00 has no Job, so the mean (10 min) applies.
        let mut a = input("a", "0 1,13 * * *", Some(600));
        a.past = vec![PastJob {
            scheduled: utc(2026, 12, 10, 1, 0),
            secs: 1800,
        }];
        let b = input("b,x", "30 0 * * *", None);
        let mut sus = input("s", "0 5 * * *", Some(60));
        sus.suspended = true;
        let tl = build(&[a, b, sus], &TimeZone::UTC, d);
        let a = tl.lanes.iter().find(|l| l.input.name == "a").unwrap();
        assert_eq!(
            a.bars,
            [(1. / 24., 1.5 / 24.), (13. / 24., (13. + 1. / 6.) / 24.)]
        );
        assert!(a.starts[0].real && !a.starts[1].real);
        assert_eq!(
            to_csv(&run_rows(&tl)),
            "start,cron,name,namespace,duration,status\n\
             00:30,30 0 * * *,\"b,x\",ns,,Active\n\
             01:00,\"0 1,13 * * *\",a,ns,00:30:00,Active\n\
             05:00,0 5 * * *,s,ns,00:01:00,Suspended\n\
             13:00,\"0 1,13 * * *\",a,ns,00:10:00,Active\n"
        );
        // A real run from yesterday spills past midnight even without a mean.
        let mut c = input("c", "0 23 * * *", None);
        c.past = vec![PastJob {
            scheduled: utc(2026, 12, 9, 23, 0),
            secs: 7200,
        }];
        let tl = build(&[c], &TimeZone::UTC, d);
        assert_eq!(tl.lanes[0].bars, [(0., 1. / 24.)]);
        assert_eq!(tl.lanes[0].dots, [23. / 24.]);
    }

    #[test]
    fn duration_sort_and_scheduled_at() {
        let mut tl = build(
            &[
                input("none", "0 1 * * *", None),
                input("short", "0 2 * * *", Some(60)),
                input("long", "0 3 * * *", Some(600)),
                input("bad", "nope", Some(9999)),
            ],
            &TimeZone::UTC,
            date(2026, 12, 10),
        );
        sort_lanes(&mut tl.lanes, LaneSort::Duration);
        let names: Vec<_> = tl.lanes.iter().map(|l| l.input.name.as_str()).collect();
        assert_eq!(names, ["long", "short", "none", "bad"]);

        let job = |name: &str, ann: Option<&str>| RawObject {
            kind: "Job".into(),
            namespace: Some("ns".into()),
            name: name.into(),
            created: None,
            deleting: false,
            labels: Default::default(),
            owners: Vec::new(),
            body: match ann {
                Some(a) => serde_json::json!({"metadata": {"annotations": {
                    "batch.kubernetes.io/cronjob-scheduled-timestamp": a}}}),
                None => serde_json::json!({}),
            },
        };
        let at = utc(2026, 12, 10, 7, 0);
        assert_eq!(
            scheduled_at(&job("x", Some("2026-12-10T14:00:00+07:00"))),
            Some(at)
        );
        assert_eq!(
            scheduled_at(&job(&format!("my-job-{}", at / 60), None)),
            Some(at)
        );
        assert_eq!(scheduled_at(&job("my-job", None)), None);

        // T10: only finished Jobs give a duration; a failed one counts too.
        let with = |name: &str, status: serde_json::Value| {
            let mut j = job(name, None);
            j.body["status"] = status;
            Arc::new(j)
        };
        let m = at / 60;
        let past = past_runs(
            &[
                with(
                    &format!("a-{m}"),
                    serde_json::json!({"startTime": "2026-12-10T07:00:00Z",
                    "completionTime": "2026-12-10T07:05:00Z"}),
                ),
                with(
                    &format!("a-{}", m + 1),
                    serde_json::json!({"startTime": "2026-12-10T07:01:00Z",
                    "conditions": [{"type": "Failed", "status": "True",
                        "lastTransitionTime": "2026-12-10T07:02:00Z"}]}),
                ),
                with(
                    &format!("a-{}", m + 2),
                    serde_json::json!({"startTime": "2026-12-10T07:02:00Z",
                    "active": 1}),
                ),
            ],
            at + 600,
        );
        let got: Vec<_> = past.iter().map(|p| p.secs).collect();
        assert_eq!(got, [300, 60]);
    }

    #[test]
    fn dst_day() {
        // US spring forward: a 23-hour day.
        let ny = TimeZone::get("America/New_York").unwrap();
        let tl = build(&[], &ny, date(2026, 3, 8));
        assert_eq!(tl.end - tl.start, 23 * 3600);
        assert_eq!(tl.slots.len(), 92);
        assert_eq!(tl.hours.len(), 23);
    }
}
