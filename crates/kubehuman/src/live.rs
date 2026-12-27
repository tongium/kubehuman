//! Live updates ([live-updates spec](../../../intent/live-updates/spec.md)): the visible
//! page's lists follow the cluster.

use std::collections::BTreeMap;
use std::sync::Arc;

use futures::StreamExt;
use gpui::{Context, Task};
use kh_core::browse::{RawObject, ResType};
use kh_core::live::{Change, apply};
use kh_core::text::now_unix;
use kh_core::{ConfigMapObj, Kind, ResourceRef, SnapChange, Workload};
use kh_kube::watch::{Cursor, Part, WatchEvent, WatchRequest};
use kh_kube::{ErrorKind, KhError};

use crate::app::{CtxState, KubeHuman, Page, Reload};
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

    /// Open, or never listed (e.g. no access), so there's nothing newer to wait for.
    fn is_settled(&self) -> bool {
        self.cursors.is_empty() || self.is_open()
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

    /// Takes in what an event says about the connection and the cursor.
    fn track<C>(&mut self, ev: &WatchEvent<C>) {
        match ev {
            WatchEvent::Open(part) => {
                self.conns.insert(part.clone(), Conn::Open);
            }
            WatchEvent::Changes { cursor, .. } => {
                if let Some(c) = self.cursors.iter_mut().find(|c| c.part == cursor.part) {
                    *c = cursor.clone();
                }
            }
            WatchEvent::Retrying { part, error } => {
                self.conns.insert(part.clone(), Conn::Lost(error.clone()));
            }
            WatchEvent::Expired(_) => {
                self.pause();
                self.expired = true;
            }
            WatchEvent::Blocked { part, error } => {
                self.conns.remove(part);
                self.blocked.insert(part.clone(), error.clone());
            }
        }
    }

    /// A watch from these cursors started.
    fn started(&mut self, cursors: &[Cursor], task: Task<()>) {
        for c in cursors {
            // A connection known to be lost stays so until it's open again.
            self.conns.entry(c.part.clone()).or_insert(Conn::Opening);
        }
        self.task = Some(task);
    }

    /// The Mac slept: the old connections are dead, but nothing has said so yet.
    fn slept(&mut self) {
        if self.task.take().is_none() {
            return;
        }
        for c in self.conns.values_mut() {
            *c = Conn::Lost(KhError::new(
                ErrorKind::Unreachable,
                "Reconnecting after sleep.",
            ));
        }
    }

    /// What `sync_live` should do for a list that should be followed.
    fn next(&mut self, now: i64) -> Next {
        if self.expired {
            if now - self.relisted_at < RELIST_SECS {
                return Next::Nothing;
            }
            self.relisted_at = now;
            Next::Relist
        } else if self.task.is_none() && !self.watchable().is_empty() {
            Next::Start
        } else {
            Next::Nothing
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

enum Next {
    Nothing,
    Start,
    Relist,
}

/// A snapshot object that can be open in a detail pane, and isn't a Secret.
pub enum Stored {
    ConfigMap(Arc<ConfigMapObj>),
    Workload(Arc<Workload>),
}

impl Stored {
    fn reference(&self) -> ResourceRef {
        match self {
            Stored::ConfigMap(c) => c.reference(),
            Stored::Workload(w) => w.reference(),
        }
    }
}

/// LU1: the snapshot kinds a page shows. Never Secrets (LU2).
pub fn stored_types(page: Page) -> Vec<ResType> {
    let config = [
        ResType::config_maps(),
        // Used by.
        ResType::deployments(),
        ResType::stateful_sets(),
        ResType::daemon_sets(),
        ResType::cron_jobs(),
        ResType::jobs(),
    ];
    let ips = [ResType::pods(), ResType::services(), ResType::nodes()];
    match page {
        Page::ConfigMaps => config.into(),
        Page::Search => config.into_iter().chain(ips).collect(),
        _ => Vec::new(),
    }
}

impl CtxState {
    /// Snapshot kinds that are current without a fetch.
    pub(crate) fn live_kinds(&self) -> Vec<ResType> {
        let live = self.live.iter().filter(|(_, l)| l.is_open());
        live.map(|(r, _)| r.clone()).collect()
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
        let lists = self.followable(&types);
        let stored = self.followable_stored();
        let lives = lists.iter().map(|(_, l)| &l.live);
        let watches: usize = lives
            .chain(stored.iter().map(|(_, l)| *l))
            .map(|l| l.watchable().len())
            .sum();
        // LU11.
        let fits = watches <= MAX_WATCHES;
        let mut follow: Vec<ResType> = lists.iter().map(|(r, _)| (*r).clone()).collect();
        let mut follow_stored: Vec<ResType> = stored.iter().map(|(r, _)| (*r).clone()).collect();
        if !fits {
            follow.clear();
            follow_stored.clear();
        }
        let now = now_unix();
        let (mut start, mut relist) = (Vec::new(), Vec::new());
        let (mut start_stored, mut relist_stored) = (Vec::new(), Vec::new());
        let Some(st) = self.state_mut() else { return };
        for (r, l) in st.lists.iter_mut() {
            if !follow.contains(r) {
                l.live.pause();
                continue;
            }
            match l.live.next(now) {
                Next::Start => start.push(r.clone()),
                Next::Relist => relist.push(r.clone()),
                Next::Nothing => {}
            }
        }
        // One fetch at a time: an expired kind waits for the one in flight.
        let loading = st.loading;
        for (r, l) in st.live.iter_mut() {
            if !follow_stored.contains(r) {
                l.pause();
                continue;
            }
            if l.expired && loading {
                continue;
            }
            match l.next(now) {
                Next::Start => start_stored.push(r.clone()),
                Next::Relist => relist_stored.push(r.clone()),
                Next::Nothing => {}
            }
        }
        for r in relist {
            self.load_list(r, cx);
        }
        for r in start {
            self.start_watch(r, cx);
        }
        for r in start_stored {
            self.start_stored_watch(r, cx);
        }
        if !relist_stored.is_empty() {
            self.refresh_with(Reload::Only(relist_stored), cx);
        }
    }

    /// The page's snapshot kinds that can be followed now.
    fn followable_stored(&self) -> Vec<(&ResType, &ListLive)> {
        let Some(st) = self.state().filter(|s| {
            !self.settings.live_off
                && s.complete
                && s.error.is_none()
                && s.snapshot_scope.as_ref() == Some(&s.scope)
        }) else {
            return Vec::new();
        };
        let types = stored_types(self.page);
        st.live
            .iter()
            .filter(|(r, _)| types.contains(r))
            // A kind being fetched again starts over when that's done.
            .filter(|(r, _)| !st.loading || st.kept.kinds.contains(r))
            .collect()
    }

    fn start_stored_watch(&mut self, res: ResType, cx: &mut Context<Self>) {
        let (Some(ctx), Some(configs)) = (self.context.clone(), self.configs.clone()) else {
            return;
        };
        let Some(l) = self.state().and_then(|s| s.live.get(&res)) else {
            return;
        };
        let cursors = l.watchable();
        let mut rx = self.backend.watch_snapshot(
            &configs,
            WatchRequest {
                context: ctx.clone(),
                res: res.clone(),
                cursors: cursors.clone(),
            },
        );
        let key = res.clone();
        let task = cx.spawn(async move |this, cx| {
            while let Some(ev) = rx.next().await {
                if this
                    .update(cx, |this, cx| this.apply_stored(&ctx, &key, ev, cx))
                    .is_err()
                {
                    break;
                }
            }
        });
        if let Some(l) = self.state_mut().and_then(|s| s.live.get_mut(&res)) {
            l.started(&cursors, task);
        }
    }

    fn apply_stored(
        &mut self,
        ctx: &str,
        res: &ResType,
        ev: WatchEvent<SnapChange>,
        cx: &mut Context<Self>,
    ) {
        if self.context.as_deref() != Some(ctx) {
            return;
        }
        let open = self.open_stored();
        let page = self.page;
        let types = stored_types(page);
        let Some(st) = self.state_mut() else { return };
        let Some(l) = st.live.get_mut(res) else {
            return;
        };
        l.track(&ev);
        let current = types
            .iter()
            .all(|r| st.live.get(r).is_none_or(ListLive::is_settled));
        if current {
            st.live_at = Some((page, now_unix()));
        }
        // Kinds tend to expire together: the next tick fetches them in one go.
        if let WatchEvent::Changes { changes, .. } = ev
            && st.snapshot.apply(changes)
        {
            self.search_due = true;
            self.note_stored(open);
        }
        cx.notify();
    }

    /// The ConfigMap or workload open in the detail pane, as the snapshot has it.
    pub(crate) fn open_stored(&self) -> Option<Stored> {
        let r = &self.open()?.resource;
        let snap = self.snapshot()?;
        match r.kind {
            Kind::Secret => None,
            Kind::ConfigMap => snap.config_map(r).cloned().map(Stored::ConfigMap),
            _ => snap.workload(r).cloned().map(Stored::Workload),
        }
    }

    /// LU7: after the snapshot changed. `before`: the open object until then, if it can
    /// be told that it's deleted when it's gone now.
    pub(crate) fn note_stored(&mut self, before: Option<Stored>) {
        if self.open_stored().is_some() {
            self.deleted_stored = None;
        } else if before.is_some() {
            self.deleted_stored = before;
        }
    }

    /// LU7: the open ConfigMap's or workload's last state, if it was deleted while open.
    pub(crate) fn deleted_stored(&self) -> Option<&Stored> {
        let open = self.open()?;
        self.deleted_stored
            .as_ref()
            .filter(|s| s.reference() == open.resource)
    }

    fn start_watch(&mut self, res: ResType, cx: &mut Context<Self>) {
        let (Some(ctx), Some(configs)) = (self.context.clone(), self.configs.clone()) else {
            return;
        };
        let Some(l) = self.list_state(&res) else {
            return;
        };
        let cursors = l.live.watchable();
        let mut rx = self.backend.watch(
            &configs,
            WatchRequest {
                context: ctx.clone(),
                res: res.clone(),
                cursors: cursors.clone(),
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
            l.live.started(&cursors, task);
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
        l.live.track(&ev);
        match ev {
            WatchEvent::Open(_) => {
                if l.live.is_open() {
                    l.fetched_at = Some(now_unix());
                    // Caught up, so an earlier failed refresh no longer matters.
                    l.update_failed = None;
                }
            }
            WatchEvent::Changes { changes, .. } => {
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
            WatchEvent::Expired(_) => self.sync_live(cx),
            WatchEvent::Retrying { .. } | WatchEvent::Blocked { .. } => {}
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
            st.lists.values_mut().for_each(|l| l.live.slept());
            st.live.values_mut().for_each(ListLive::slept);
            cx.notify();
        }
        self.sync_live(cx);
        // Results follow live changes at most once a tick (Design → Batching).
        if self.search_due && self.page == Page::Search {
            self.run_search(cx);
        }
        // Ages keep counting while the page says it's live.
        if now % AGES_SECS == 0 && self.live_status().is_some_and(|s| s.label.is_some()) {
            cx.notify();
        }
    }

    /// LU5: the visible page's state. `None` when it has none to show.
    pub(crate) fn live_status(&self) -> Option<LiveStatus> {
        if self.page == Page::Secrets {
            return None;
        }
        let types = self.live_types();
        let lists = self.followable(&types);
        let mut lives: Vec<(String, &ListLive)> = lists
            .iter()
            .map(|(r, l)| (plural_label(r), &l.live))
            .collect();
        let mut stored = self.followable_stored();
        stored.sort_by_key(|(r, _)| *r);
        lives.extend(stored.iter().map(|(r, l)| (plural_label(r), *l)));
        let watches: usize = lives.iter().map(|(_, l)| l.watchable().len()).sum();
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
            Page::Search => Some("Secrets update on refresh."),
            _ => None,
        };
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

    #[test]
    fn an_expired_list_reloads_but_not_in_a_loop() {
        let mut l = list(vec![("a", Conn::Open)]);
        assert!(matches!(l.next(100), Next::Start));
        l.track::<SnapChange>(&WatchEvent::Expired(None));
        assert!(matches!(l.next(100), Next::Relist));
        l.reload(true);
        l.listed(cursor("a"));
        l.loaded(true);
        assert!(matches!(l.next(101), Next::Start));
        l.track::<SnapChange>(&WatchEvent::Expired(None));
        assert!(matches!(l.next(105), Next::Nothing));
        assert!(matches!(l.next(110), Next::Relist));
    }

    #[test]
    fn secrets_are_never_followed() {
        for page in [Page::ConfigMaps, Page::Secrets, Page::Search] {
            assert!(stored_types(page).iter().all(|r| !r.is_secret()));
        }
        assert!(stored_types(Page::Secrets).is_empty());
    }
}
