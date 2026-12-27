//! Live updates ([live-updates spec](../../../intent/live-updates/spec.md)): the visible
//! page's lists follow the cluster.

use std::collections::BTreeMap;
use std::sync::Arc;

use futures::StreamExt;
use gpui::{Context, Task};
use kh_core::browse::{RawObject, ResType};
use kh_core::live::{Change, apply};
use kh_core::text::now_unix;
use kh_kube::watch::{Cursor, Part, WatchEvent, WatchRequest};
use kh_kube::{ErrorKind, KhError};

use crate::app::{KubeHuman, Page};
use crate::browse::{ListState, plural_label};

/// LU11: watches open at once.
const MAX_WATCHES: usize = 30;
/// A tick this late means the Mac slept (LU10).
const SLEPT_SECS: i64 = 30;
/// How often a live page redraws its ages.
const AGES_SECS: i64 = 5;
/// Expired lists reload at most this often.
const RELIST_SECS: i64 = 10;

/// One part's connection.
enum Conn {
    Opening,
    Open,
    Lost(KhError),
}

/// How one list follows the cluster.
#[derive(Default)]
pub struct ListLive {
    /// Where the watches resume, one per list request.
    cursors: Vec<Cursor>,
    /// The cursors of the load in flight.
    incoming: Vec<Cursor>,
    /// LU9: parts that can't be watched, until the next Refresh or context switch.
    blocked: BTreeMap<Part, KhError>,
    conns: BTreeMap<Part, Conn>,
    /// Dropping it stops the watches.
    task: Option<Task<()>>,
    /// The cluster lost the history: list again.
    expired: bool,
    relisted_at: i64,
}

impl ListLive {
    /// Every watch of the list is connected, so it needs no reload.
    pub fn is_open(&self) -> bool {
        self.blocked.is_empty()
            && !self.conns.is_empty()
            && self.conns.values().all(|c| matches!(c, Conn::Open))
    }

    fn pause(&mut self) {
        self.task = None;
        self.conns.clear();
    }

    /// The context was left: stop, and forget what was refused.
    pub fn leave(&mut self) {
        self.pause();
        self.unblock();
    }

    pub fn unblock(&mut self) {
        self.blocked.clear();
    }

    /// A load started. `keep`: the current items stay until it's done.
    pub fn reload(&mut self, keep: bool) {
        self.pause();
        self.incoming.clear();
        self.expired = false;
        if !keep {
            self.cursors.clear();
        }
    }

    pub fn listed(&mut self, c: Cursor) {
        self.incoming.push(c);
    }

    /// The load ended. If it failed, the old items stay, and so do their cursors.
    pub fn loaded(&mut self, ok: bool) {
        let next = std::mem::take(&mut self.incoming);
        if ok {
            self.cursors = next;
        }
    }

    /// The cursors to watch from.
    fn watchable(&self) -> Vec<Cursor> {
        self.cursors
            .iter()
            .filter(|c| !self.blocked.contains_key(&c.part))
            .cloned()
            .collect()
    }
}

/// LU5: what the bottom bar says. Without a label, `tip` joins the update time's.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct LiveStatus {
    pub label: Option<&'static str>,
    pub tip: Option<String>,
    pub warn: bool,
}

impl KubeHuman {
    /// LU1: the kinds the visible page follows.
    fn live_types(&self) -> Vec<ResType> {
        if self.settings.live_off {
            return Vec::new();
        }
        let mut types = self.visible_types();
        if self.page == Page::TopPods && !types.contains(&ResType::pods()) {
            types.push(ResType::pods());
        }
        types
    }

    /// Lists that can be followed now: loaded, current, and of the shown scope.
    fn followable<'a>(&'a self, types: &'a [ResType]) -> Vec<(&'a ResType, &'a ListState)> {
        let scope = self.state().map(|s| &s.scope);
        types
            .iter()
            .filter_map(|r| Some((r, self.list_state(r)?)))
            .filter(|(r, l)| {
                l.loaded
                    && !l.loading
                    && !l.stale
                    && l.error.is_none()
                    && (!r.namespaced || l.scope.as_ref() == scope)
            })
            .collect()
    }

    /// Starts and stops watches to match the visible page (LU3). Cheap when nothing changed.
    pub(crate) fn sync_live(&mut self, cx: &mut Context<Self>) {
        let types = self.live_types();
        let mut follow: Vec<ResType> = Vec::new();
        let mut watches = 0;
        for (r, l) in self.followable(&types) {
            watches += l.live.watchable().len();
            follow.push(r.clone());
        }
        // LU11.
        if watches > MAX_WATCHES {
            follow.clear();
        }
        let now = now_unix();
        let (mut start, mut relist) = (Vec::new(), Vec::new());
        let Some(st) = self.state_mut() else { return };
        for (r, l) in st.lists.iter_mut() {
            if !follow.contains(r) {
                l.live.pause();
            } else if l.live.expired {
                if now - l.live.relisted_at >= RELIST_SECS {
                    l.live.relisted_at = now;
                    relist.push(r.clone());
                }
            } else if l.live.task.is_none() {
                start.push(r.clone());
            }
        }
        for r in relist {
            self.load_list(r, cx);
        }
        for r in start {
            self.start_watch(r, cx);
        }
    }

    fn start_watch(&mut self, res: ResType, cx: &mut Context<Self>) {
        let (Some(ctx), Some(configs)) = (self.context.clone(), self.configs.clone()) else {
            return;
        };
        let Some(l) = self.list_state(&res) else {
            return;
        };
        let cursors = l.live.watchable();
        if cursors.is_empty() {
            return;
        }
        let parts: Vec<Part> = cursors.iter().map(|c| c.part.clone()).collect();
        let mut rx = self.backend.watch(
            &configs,
            WatchRequest {
                context: ctx.clone(),
                res: res.clone(),
                cursors,
            },
        );
        let key = res.clone();
        let task = cx.spawn(async move |this, cx| {
            while let Some(ev) = rx.next().await {
                if this
                    .update(cx, |this, cx| this.apply_watch(&ctx, &key, ev, cx))
                    .is_err()
                {
                    break;
                }
            }
        });
        if let Some(l) = self.state_mut().and_then(|s| s.lists.get_mut(&res)) {
            for p in parts {
                // A connection known to be lost stays so until it's open again.
                l.live.conns.entry(p).or_insert(Conn::Opening);
            }
            l.live.task = Some(task);
        }
    }

    /// Stopping a watch drops its task, so events only come from the current one.
    fn apply_watch(&mut self, ctx: &str, res: &ResType, ev: WatchEvent, cx: &mut Context<Self>) {
        if self.context.as_deref() != Some(ctx) {
            return;
        }
        let open_key = self
            .browse_open
            .as_ref()
            .filter(|o| o.res == *res)
            .map(|o| o.key.clone());
        let Some(l) = self.state_mut().and_then(|s| s.lists.get_mut(res)) else {
            return;
        };
        match ev {
            WatchEvent::Open(part) => {
                l.live.conns.insert(part, Conn::Open);
                if l.live.is_open() {
                    l.fetched_at = Some(now_unix());
                    // Caught up, so an earlier failed refresh no longer matters.
                    l.update_failed = None;
                }
            }
            WatchEvent::Changes { cursor, changes } => {
                if let Some(c) = l.live.cursors.iter_mut().find(|c| c.part == cursor.part) {
                    *c = cursor;
                }
                if l.live.is_open() {
                    l.fetched_at = Some(now_unix());
                }
                if !changes.is_empty() {
                    let find = |items: &[Arc<RawObject>]| {
                        let key = open_key.as_ref()?;
                        items.iter().find(|o| o.key() == *key).cloned()
                    };
                    // It may arrive and go within one batch.
                    let before = find(&l.items).or_else(|| {
                        changes.iter().rev().find_map(|c| match c {
                            Change::Set(o) if Some(o.key()) == open_key => Some(o.clone()),
                            _ => None,
                        })
                    });
                    apply(&mut l.items, changes);
                    if open_key.is_some() {
                        let after = find(&l.items);
                        // Deleted before this batch and still gone: keep the mark.
                        if after.is_some() || before.is_some() {
                            let gone = before.filter(|_| after.is_none());
                            self.note_deleted(res, gone);
                        }
                    }
                    self.sync_open(cx);
                }
            }
            WatchEvent::Retrying { part, error } => {
                tracing::debug!(kind = %res.kind, error = ?error.kind, "watch lost");
                l.live.conns.insert(part, Conn::Lost(error));
            }
            WatchEvent::Expired(_) => {
                l.live.pause();
                l.live.expired = true;
                self.sync_live(cx);
            }
            WatchEvent::Blocked { part, error } => {
                l.live.conns.remove(&part);
                l.live.blocked.insert(part, error);
            }
        }
        cx.notify();
    }

    /// LU7: the open object of this kind went (`Some`: its last state) or is there.
    pub(crate) fn note_deleted(&mut self, res: &ResType, gone: Option<Arc<RawObject>>) {
        match gone {
            Some(obj) => self.deleted = Some((res.clone(), obj)),
            None => {
                let back = self.deleted.as_ref().is_some_and(|(r, obj)| {
                    r == res
                        && self
                            .list_state(res)
                            .is_some_and(|l| l.items.iter().any(|i| i.key() == obj.key()))
                });
                if back {
                    self.deleted = None;
                }
            }
        }
    }

    /// LU7: the open object's last state, if it was deleted while open.
    pub(crate) fn deleted_open(&self) -> Option<&Arc<RawObject>> {
        let open = self.browse_open.as_ref()?;
        self.deleted
            .as_ref()
            .filter(|(r, obj)| *r == open.res && obj.key() == open.key)
            .map(|(_, obj)| obj)
    }

    /// Every second: catches anything that changed what's visible, and waking up (LU10).
    pub(crate) fn live_tick(&mut self, cx: &mut Context<Self>) {
        let now = now_unix();
        let slept = now - self.last_tick > SLEPT_SECS;
        self.last_tick = now;
        if slept && let Some(st) = self.state_mut() {
            // The old connections are dead, but nothing has said so yet.
            for l in st.lists.values_mut().filter(|l| l.live.task.is_some()) {
                l.live.task = None;
                for c in l.live.conns.values_mut() {
                    *c = Conn::Lost(KhError::new(
                        ErrorKind::Unreachable,
                        "Reconnecting after sleep.",
                    ));
                }
            }
            cx.notify();
        }
        self.sync_live(cx);
        // Ages keep counting while the page says it's live.
        if now % AGES_SECS == 0 && self.live_status().is_some_and(|s| s.label.is_some()) {
            cx.notify();
        }
    }

    /// LU5: the visible page's state. `None` when it has none to show.
    pub(crate) fn live_status(&self) -> Option<LiveStatus> {
        if !self.page.is_browse() && self.page != Page::TopPods {
            return None;
        }
        let types = self.live_types();
        let lists = self.followable(&types);
        let watches: usize = lists.iter().map(|(_, l)| l.live.watchable().len()).sum();
        if watches > MAX_WATCHES {
            return Some(LiveStatus {
                tip: Some(format!(
                    "Not live: this page needs {watches} connections, over the limit of {MAX_WATCHES}. Pick fewer namespaces."
                )),
                ..Default::default()
            });
        }
        let usage = match self.page {
            Page::Nodes | Page::TopPods => Some("CPU and memory use update on refresh."),
            Page::Volumes => Some("Disk use updates on refresh."),
            _ => None,
        };
        let lives: Vec<(String, &ListLive)> = lists
            .iter()
            .map(|(r, l)| (plural_label(r), &l.live))
            .collect();
        status(&lives, usage)
    }
}

fn status(lists: &[(String, &ListLive)], usage: Option<&str>) -> Option<LiveStatus> {
    let conns = || lists.iter().flat_map(|(_, l)| l.conns.values());
    let lost = conns().find_map(|c| match c {
        Conn::Lost(e) => Some(e.message.clone()),
        _ => None,
    });
    if lost.is_some() || lists.iter().any(|(_, l)| l.expired) {
        return Some(LiveStatus {
            label: Some("Reconnecting…"),
            tip: lost,
            warn: true,
        });
    }
    let mut why: Vec<String> = Vec::new();
    for (kind, l) in lists {
        for (part, e) in &l.blocked {
            let place = match part {
                Some(ns) => format!("{kind} in {ns}"),
                None => kind.clone(),
            };
            why.push(match e.kind {
                ErrorKind::Forbidden => {
                    format!("{place}: your account has no permission to watch them.")
                }
                _ => format!("{place}: {}", e.message),
            });
        }
    }
    let mut any = false;
    for c in conns() {
        match c {
            Conn::Open => any = true,
            // Still connecting: say nothing yet.
            _ => return None,
        }
    }
    if !any {
        return (!why.is_empty()).then(|| LiveStatus {
            tip: Some(format!("Not live. {}", why.join("\n"))),
            ..Default::default()
        });
    }
    why.extend(usage.map(String::from));
    Some(LiveStatus {
        label: Some(if why.is_empty() {
            "Live"
        } else {
            "Partly live"
        }),
        tip: (!why.is_empty()).then(|| why.join("\n")),
        warn: false,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cursor(ns: &str) -> Cursor {
        Cursor {
            part: Some(ns.into()),
            version: "1".into(),
        }
    }

    fn list(conns: Vec<(&str, Conn)>) -> ListLive {
        ListLive {
            cursors: conns.iter().map(|(ns, _)| cursor(ns)).collect(),
            conns: conns
                .into_iter()
                .map(|(ns, c)| (Some(ns.to_string()), c))
                .collect(),
            ..Default::default()
        }
    }

    fn label(l: &ListLive, usage: Option<&str>) -> Option<&'static str> {
        status(&[("Pods".into(), l)], usage).and_then(|s| s.label)
    }

    fn denied() -> KhError {
        KhError::new(ErrorKind::Forbidden, "no")
    }

    #[test]
    fn says_live_only_when_every_list_is() {
        assert_eq!(label(&list(vec![("a", Conn::Open)]), None), Some("Live"));
        let l = list(vec![("a", Conn::Open), ("b", Conn::Opening)]);
        assert_eq!(label(&l, None), None);
        let l = list(vec![("a", Conn::Open), ("b", Conn::Lost(denied()))]);
        assert_eq!(label(&l, None), Some("Reconnecting…"));
        let l = list(vec![("a", Conn::Open)]);
        assert_eq!(label(&l, Some("usage")), Some("Partly live"));
    }

    #[test]
    fn a_refused_part_is_named_and_not_retried() {
        let mut l = list(vec![("a", Conn::Open)]);
        l.cursors.push(cursor("b"));
        l.blocked.insert(Some("b".into()), denied());
        let s = status(&[("Pods".into(), &l)], None).unwrap();
        assert_eq!(s.label, Some("Partly live"));
        assert!(s.tip.unwrap().starts_with("Pods in b: "));
        assert_eq!(l.watchable(), [cursor("a")]);
        assert!(!l.is_open());

        l.conns.clear();
        l.blocked.insert(Some("a".into()), denied());
        let s = status(&[("Pods".into(), &l)], None).unwrap();
        assert_eq!(s.label, None);
        assert!(s.tip.unwrap().starts_with("Not live. "));

        l.unblock();
        assert_eq!(l.watchable().len(), 2);
    }

    #[test]
    fn a_failed_reload_keeps_the_old_cursors() {
        let mut l = list(vec![("a", Conn::Open)]);
        l.reload(true);
        l.listed(cursor("b"));
        l.loaded(false);
        assert_eq!(l.watchable(), [cursor("a")]);
        l.reload(true);
        l.listed(cursor("b"));
        l.loaded(true);
        assert_eq!(l.watchable(), [cursor("b")]);
        l.reload(false);
        assert!(l.watchable().is_empty());
    }
}
