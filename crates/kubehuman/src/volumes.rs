//! Volumes and disk usage ([volumes spec](../../../intent/volumes/spec.md) V2–V7):
//! the kubelet's per-claim stats beside the Volumes list.

use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;

use gpui::{AnyElement, Context, Div, IntoElement, Task, div, prelude::*, px};
use kh_core::browse::{RawObject, ResType, Section};
use kh_core::usage::fmt_mem;
use kh_core::volumes::{VolumeStat, claim_nodes, nodes_to_ask};
use kh_kube::{ErrorKind, KhError};

use crate::app::{KubeHuman, Page};
use crate::theme::Theme;
use crate::ui;

/// V4: per-claim stats for one context, from the nodes asked.
pub struct VolumeStats {
    pub ctx: String,
    pub stats: HashMap<String, VolumeStat>,
    /// Nodes that answered.
    pub answered: BTreeSet<String>,
    /// Nodes that didn't, and why.
    pub failed: HashMap<String, KhError>,
    /// The whole request failed (e.g. no client).
    pub error: Option<KhError>,
    pub loading: bool,
    /// The pods list generation these stats were asked for (V7).
    pods_gen: u64,
    _task: Task<()>,
}

/// V6: why a claim has no usage.
pub enum Disk {
    Known(VolumeStat),
    Loading,
    NotMounted,
    NoStats,
    NodeFailed(String),
    Unknown,
}

impl KubeHuman {
    /// V7: ask the nodes once the claims and pods are in, and again after each reload.
    pub(crate) fn sync_volume_stats(&mut self, cx: &mut Context<Self>) {
        if self.page != Page::Volumes {
            return;
        }
        let ready = |r: &ResType| self.list_state(r).is_some_and(|l| l.loaded && !l.loading);
        if !ready(&ResType::pvcs()) || !ready(&ResType::pods()) {
            return;
        }
        // Each pods load (first, Refresh, auto-refresh) gets one round of stats.
        let pods_gen = self.list_state(&ResType::pods()).map(|l| l.generation);
        let asked = self
            .current_stats()
            .is_some_and(|v| Some(v.pods_gen) == pods_gen);
        if !asked {
            self.load_volume_stats(cx);
        }
    }

    /// U2, V7: auto-refresh while the pods are live, so they don't reload themselves.
    pub(crate) fn refresh_volume_stats(&mut self, cx: &mut Context<Self>) {
        let pods_live = self
            .list_state(&ResType::pods())
            .is_some_and(|l| l.live.is_open());
        if pods_live && self.current_stats().is_none_or(|v| !v.loading) {
            self.load_volume_stats(cx);
        }
    }

    fn load_volume_stats(&mut self, cx: &mut Context<Self>) {
        let (Some(ctx), Some(configs)) = (self.context.clone(), self.configs.clone()) else {
            return;
        };
        let claims: BTreeSet<String> = self
            .list_state(&ResType::pvcs())
            .map(|l| l.items.iter().map(|c| c.key()).collect())
            .unwrap_or_default();
        let pods = self.list_state(&ResType::pods()).map(|l| l.items.clone());
        let nodes = nodes_to_ask(&claims, pods.as_deref().unwrap_or_default());
        let pods_gen = self
            .list_state(&ResType::pods())
            .map_or(0, |l| l.generation);
        let rx = self.backend.volume_stats(&configs, ctx.clone(), nodes);
        let task = cx.spawn(async move |this, cx| {
            let res = rx.await;
            let _ = this.update(cx, |this, cx| {
                let Some(v) = this.volume_stats.as_mut() else {
                    return;
                };
                v.loading = false;
                v.stats.clear();
                v.answered.clear();
                v.failed.clear();
                match res {
                    Ok(Ok(nodes)) => {
                        for (node, r) in nodes {
                            match r {
                                Ok(s) => {
                                    v.stats.extend(s);
                                    v.answered.insert(node);
                                }
                                Err(e) => {
                                    v.failed.insert(node, e);
                                }
                            }
                        }
                    }
                    Ok(Err(e)) => v.error = Some(e),
                    Err(_) => {}
                }
                cx.notify();
            });
        });
        // Keep the last numbers on screen while reloading.
        let (stats, answered, failed) = match self.volume_stats.take() {
            Some(v) if v.ctx == ctx => (v.stats, v.answered, v.failed),
            _ => Default::default(),
        };
        self.volume_stats = Some(VolumeStats {
            ctx,
            stats,
            answered,
            failed,
            error: None,
            loading: true,
            pods_gen,
            _task: task,
        });
    }

    fn current_stats(&self) -> Option<&VolumeStats> {
        self.volume_stats
            .as_ref()
            .filter(|v| Some(&v.ctx) == self.context.as_ref())
    }

    /// V6: a claim's usage, or why there is none.
    pub(crate) fn disk(&self, claim: &RawObject) -> Disk {
        let Some(v) = self.current_stats() else {
            return Disk::Loading;
        };
        let key = claim.key();
        if let Some(s) = v.stats.get(&key) {
            return Disk::Known(*s);
        }
        let pods = self
            .list_state(&ResType::pods())
            .map(|l| l.items.as_slice())
            .unwrap_or_default();
        match claim_nodes(pods).get(&key) {
            None => Disk::NotMounted,
            Some(n) if v.failed.contains_key(n) => Disk::NodeFailed(n.clone()),
            Some(n) if v.answered.contains(n) => Disk::NoStats,
            Some(_) if v.loading => Disk::Loading,
            Some(_) => Disk::Unknown,
        }
    }

    /// V6: one note above the list when `nodes/proxy` is forbidden, or the request failed.
    pub(crate) fn volume_note(&self) -> Option<String> {
        let v = self.current_stats()?;
        if let Some(e) = &v.error {
            return Some(format!("Disk usage isn't available: {}", e.message));
        }
        v.failed
            .values()
            .any(|e| e.kind == ErrorKind::Forbidden)
            .then(|| "Disk usage needs nodes/proxy access.".to_string())
    }

    /// V2: sort claims by used %, fullest first, when picked.
    pub(crate) fn sort_claims(&self, items: &mut [Arc<RawObject>]) {
        if !self.volume_sort_used {
            return;
        }
        let used = |o: &RawObject| match self.disk(o) {
            Disk::Known(s) => s.fullest().map(|(p, _)| p),
            _ => None,
        };
        items.sort_by(|a, b| kh_core::usage::desc(used(a), used(b)));
    }

    pub(crate) fn set_volume_sort(&mut self, used: bool, cx: &mut Context<Self>) {
        self.volume_sort_used = used;
        cx.notify();
    }

    /// V2: the Volumes list header; clicking a column title sorts by it.
    pub(crate) fn render_volume_header(&self, t: &Theme, cx: &mut Context<Self>) -> AnyElement {
        div()
            .flex()
            .items_center()
            .gap(px(8.))
            .pl(px(22.))
            .pr(px(14.))
            .py(px(4.))
            .child(
                div().flex_1().flex().child(
                    ui::sort_title(
                        t,
                        "vol-sort-name",
                        "NAME",
                        !self.volume_sort_used,
                        "Sort by name",
                    )
                    .on_click(cx.listener(|this, _, _, cx| this.set_volume_sort(false, cx))),
                ),
            )
            .child(
                div().w(px(72.)).flex().child(
                    ui::sort_title(
                        t,
                        "vol-sort-used",
                        "USED",
                        self.volume_sort_used,
                        "Sort by disk used, fullest first",
                    )
                    .on_click(cx.listener(|this, _, _, cx| this.set_volume_sort(true, cx))),
                ),
            )
            .into_any_element()
    }

    /// V2: the used % and its bar for a claim's row, or a short reason.
    pub(crate) fn claim_row_usage(&self, t: &Theme, claim: &RawObject) -> Div {
        let mut label = "USED";
        let (value, pct, colour) = match self.disk(claim) {
            Disk::Known(s) => match s.fullest() {
                Some((p, inodes)) => {
                    if inodes {
                        label = "INODES";
                    }
                    (format!("{p:.0}%"), Some(p), t.faint)
                }
                None => ("—".into(), None, t.faint),
            },
            Disk::Loading => ("…".into(), None, t.faint),
            Disk::NotMounted => ("not mounted".into(), None, t.faint),
            Disk::NoStats => ("no stats".into(), None, t.faint),
            Disk::NodeFailed(_) | Disk::Unknown => ("no data".into(), None, t.warn),
        };
        div()
            .flex()
            .flex_col()
            .flex_none()
            .gap(px(3.))
            .w(px(72.))
            .child(
                div()
                    .flex()
                    .justify_between()
                    .text_size(px(10.))
                    .text_color(colour)
                    .child(if pct.is_some() { label } else { "" })
                    .child(value),
            )
            .when(pct.is_some(), |d| d.child(crate::usage::meter(t, pct, 72.)))
    }

    /// V5: the Disk section of a claim's summary.
    pub(crate) fn disk_section(&self, claim: &RawObject) -> Section {
        let rows = match self.disk(claim) {
            Disk::Known(s) => {
                let size = |b: Option<f64>| b.map(fmt_mem).unwrap_or_else(|| "—".into());
                let mut rows = vec![
                    (
                        "Used".to_string(),
                        match s.used_pct() {
                            Some(p) => {
                                format!("{} of {} ({p:.0}%)", size(s.used), size(s.capacity))
                            }
                            None => size(s.used),
                        },
                    ),
                    ("Available".into(), size(s.available)),
                ];
                if let (Some(u), Some(n), Some(p)) = (s.inodes_used, s.inodes, s.inodes_pct()) {
                    let mark = if s.inodes_high() {
                        " · nearly out of inodes"
                    } else {
                        ""
                    };
                    rows.push(("Inodes".into(), format!("{u:.0} of {n:.0} ({p:.0}%){mark}")));
                }
                rows
            }
            Disk::Loading => vec![("Usage".into(), "Loading…".into())],
            Disk::NotMounted => vec![(
                "Usage".into(),
                "Not mounted: no running pod uses this claim, so the kubelet has no stats.".into(),
            )],
            Disk::NoStats => vec![("Usage".into(), "No stats from the volume's driver.".into())],
            Disk::NodeFailed(n) => {
                let why = self
                    .current_stats()
                    .and_then(|v| v.failed.get(&n))
                    .map(|e| e.message.clone())
                    .unwrap_or_default();
                vec![("Usage".into(), format!("No data from node {n}: {why}"))]
            }
            Disk::Unknown => vec![(
                "Usage".into(),
                "Not known yet. Refresh to try again.".into(),
            )],
        };
        Section {
            title: "Disk".into(),
            rows,
        }
    }
}
