//! An in-memory snapshot of one context (R15).

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::Arc;

use crate::browse::ResType;
use crate::ips::{IpEntry, IpKind};
use crate::model::{ConfigMapObj, Kind, ResourceRef, SecretObj, Workload};

/// What we know about the cluster's namespaces (R14).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Namespaces {
    #[default]
    Unknown,
    Known(Vec<String>),
    /// Listing namespaces is forbidden; the user types names instead.
    Forbidden,
}

/// One change to a snapshot object. Never a Secret (live-updates LU2).
#[derive(Debug)]
pub enum SnapChange {
    ConfigMap(ConfigMapObj),
    Workload(Workload),
    Ip(IpEntry),
    /// Deleted, or no longer something the snapshot keeps (e.g. a finished Pod).
    Gone(ResourceRef),
    IpGone {
        kind: IpKind,
        namespace: Option<String>,
        name: String,
    },
}

/// Cheap to clone: objects are shared.
#[derive(Clone, Debug, Default)]
pub struct Snapshot {
    pub namespaces: Namespaces,
    pub secrets: Vec<Arc<SecretObj>>,
    pub config_maps: Vec<Arc<ConfigMapObj>>,
    pub workloads: Vec<Arc<Workload>>,
    /// Find by IP (IP1): slim records of Pods, Services and Nodes.
    pub ips: Vec<Arc<IpEntry>>,
    /// Namespace → what couldn't be read there (R14 "no access").
    pub no_access: BTreeMap<String, BTreeSet<&'static str>>,
    /// Unix seconds when the fetch started; `None` until the first fetch.
    pub fetched_at: Option<i64>,
}

impl Snapshot {
    pub fn add_secrets(&mut self, items: Vec<SecretObj>) {
        self.secrets.extend(items.into_iter().map(Arc::new));
        self.secrets
            .sort_by(|a, b| (&a.namespace, &a.name).cmp(&(&b.namespace, &b.name)));
    }

    pub fn add_config_maps(&mut self, items: Vec<ConfigMapObj>) {
        self.config_maps.extend(items.into_iter().map(Arc::new));
        self.config_maps
            .sort_by(|a, b| (&a.namespace, &a.name).cmp(&(&b.namespace, &b.name)));
    }

    pub fn add_workloads(&mut self, items: Vec<Workload>) {
        self.workloads.extend(items.into_iter().map(Arc::new));
        self.sort_workloads();
    }

    fn sort_workloads(&mut self) {
        self.workloads
            .sort_by(|a, b| (&a.namespace, a.kind, &a.name).cmp(&(&b.namespace, b.kind, &b.name)));
    }

    pub fn add_ips(&mut self, items: Vec<IpEntry>) {
        self.ips.extend(items.into_iter().map(Arc::new));
        self.sort_ips();
    }

    fn sort_ips(&mut self) {
        self.ips
            .sort_by(|a, b| (a.kind, &a.namespace, &a.name).cmp(&(b.kind, &b.namespace, &b.name)));
    }

    pub fn mark_no_access(&mut self, namespace: impl Into<String>, what: &'static str) {
        self.no_access
            .entry(namespace.into())
            .or_default()
            .insert(what);
    }

    /// Live-updates LU1: applies changes in order, keeping each list sorted. `false` if
    /// nothing the snapshot keeps is different.
    pub fn apply(&mut self, changes: Vec<SnapChange>) -> bool {
        let mut changed = false;
        for c in changes {
            changed |= match c {
                SnapChange::ConfigMap(c) => {
                    let at = self.find_config_map(&c.namespace, &c.name);
                    put(&mut self.config_maps, at, c);
                    true
                }
                SnapChange::Workload(w) => {
                    let at = self.find_workload(&w.namespace, w.kind, &w.name);
                    put(&mut self.workloads, at, w);
                    true
                }
                SnapChange::Ip(e) => {
                    let at = self.find_ip(e.kind, &e.namespace, &e.name);
                    // Pods report often, but rarely change what's kept here.
                    let same = at.is_ok_and(|i| *self.ips[i] == e);
                    if !same {
                        put(&mut self.ips, at, e);
                    }
                    !same
                }
                SnapChange::Gone(r) => match r.kind {
                    Kind::Secret => false,
                    Kind::ConfigMap => {
                        let at = self.find_config_map(&r.namespace, &r.name);
                        take(&mut self.config_maps, at)
                    }
                    kind => {
                        let at = self.find_workload(&r.namespace, kind, &r.name);
                        take(&mut self.workloads, at)
                    }
                },
                SnapChange::IpGone {
                    kind,
                    namespace,
                    name,
                } => {
                    let at = self.find_ip(kind, &namespace, &name);
                    take(&mut self.ips, at)
                }
            };
        }
        changed
    }

    /// Fills in the kinds a partial fetch left out, from the snapshot it replaces.
    pub fn carry(&mut self, from: &Snapshot, kinds: &[ResType], secrets: bool) {
        let keeps = |r: Option<ResType>| r.is_some_and(|r| kinds.contains(&r));
        if secrets {
            self.secrets = from.secrets.clone();
        }
        if kinds.contains(&ResType::config_maps()) {
            self.config_maps = from.config_maps.clone();
        }
        let workloads = from.workloads.iter();
        self.workloads.extend(
            workloads
                .filter(|w| keeps(ResType::for_kind(w.kind)))
                .cloned(),
        );
        self.sort_workloads();
        let ips = from.ips.iter();
        self.ips
            .extend(ips.filter(|e| keeps(Some(ip_type(e.kind)))).cloned());
        self.sort_ips();
        for (ns, what) in &from.no_access {
            for w in what {
                if (secrets && *w == "secrets") || kinds.iter().any(|k| k.plural == *w) {
                    self.mark_no_access(ns.clone(), w);
                }
            }
        }
    }

    fn find_config_map(&self, ns: &str, name: &str) -> Result<usize, usize> {
        self.config_maps
            .binary_search_by(|c| (c.namespace.as_str(), c.name.as_str()).cmp(&(ns, name)))
    }

    fn find_workload(&self, ns: &str, kind: Kind, name: &str) -> Result<usize, usize> {
        self.workloads.binary_search_by(|w| {
            (w.namespace.as_str(), w.kind, w.name.as_str()).cmp(&(ns, kind, name))
        })
    }

    fn find_ip(&self, kind: IpKind, ns: &Option<String>, name: &str) -> Result<usize, usize> {
        self.ips
            .binary_search_by(|e| (e.kind, &e.namespace, e.name.as_str()).cmp(&(kind, ns, name)))
    }

    pub fn secret(&self, r: &ResourceRef) -> Option<&Arc<SecretObj>> {
        self.secrets
            .iter()
            .find(|s| s.namespace == r.namespace && s.name == r.name)
    }

    pub fn config_map(&self, r: &ResourceRef) -> Option<&Arc<ConfigMapObj>> {
        self.config_maps
            .iter()
            .find(|c| c.namespace == r.namespace && c.name == r.name)
    }

    pub fn workload(&self, r: &ResourceRef) -> Option<&Arc<Workload>> {
        self.workloads
            .iter()
            .find(|w| w.kind == r.kind && w.namespace == r.namespace && w.name == r.name)
    }

    pub fn usage(&self) -> UsageIndex {
        UsageIndex::build(&self.workloads)
    }
}

fn ip_type(kind: IpKind) -> ResType {
    match kind {
        IpKind::Pod => ResType::pods(),
        IpKind::Service => ResType::services(),
        IpKind::Node => ResType::nodes(),
    }
}

fn put<T>(items: &mut Vec<Arc<T>>, at: Result<usize, usize>, item: T) {
    match at {
        Ok(i) => items[i] = Arc::new(item),
        Err(i) => items.insert(i, Arc::new(item)),
    }
}

fn take<T>(items: &mut Vec<Arc<T>>, at: Result<usize, usize>) -> bool {
    at.map(|i| items.remove(i)).is_ok()
}

/// Maps each ConfigMap/Secret to the workloads that use it (R11).
#[derive(Debug, Default)]
pub struct UsageIndex {
    map: HashMap<ResourceRef, Vec<ResourceRef>>,
}

impl UsageIndex {
    pub fn build(workloads: &[Arc<Workload>]) -> Self {
        let mut map: HashMap<ResourceRef, BTreeSet<ResourceRef>> = HashMap::new();
        for w in workloads {
            let mut add = |kind: Kind, name: &str| {
                map.entry(ResourceRef::new(kind, &w.namespace, name))
                    .or_default()
                    .insert(w.reference());
            };
            for b in &w.bulk {
                add(b.kind, &b.name);
            }
            for e in &w.env {
                match &e.source {
                    crate::model::EnvSource::ConfigMapKey { name, .. } => {
                        add(Kind::ConfigMap, name)
                    }
                    crate::model::EnvSource::SecretKey { name, .. } => add(Kind::Secret, name),
                    _ => {}
                }
            }
        }
        Self {
            map: map
                .into_iter()
                .map(|(k, v)| (k, v.into_iter().collect()))
                .collect(),
        }
    }

    pub fn used_by(&self, r: &ResourceRef) -> &[ResourceRef] {
        self.map.get(r).map(Vec::as_slice).unwrap_or(&[])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ips::Address;
    use crate::model::{BulkRef, ConfigValue};

    fn cm(ns: &str, name: &str, v: &str) -> ConfigMapObj {
        ConfigMapObj {
            namespace: ns.into(),
            name: name.into(),
            created: None,
            resource_version: None,
            data: vec![("k".into(), ConfigValue::Text(v.into()))],
        }
    }

    fn deploy(name: &str, uses: &str) -> Workload {
        Workload {
            kind: Kind::Deployment,
            namespace: "a".into(),
            name: name.into(),
            created: None,
            env: Vec::new(),
            bulk: vec![BulkRef {
                container: None,
                kind: Kind::ConfigMap,
                name: uses.into(),
                env: false,
            }],
        }
    }

    fn pod(name: &str, ip: &str) -> IpEntry {
        IpEntry {
            kind: IpKind::Pod,
            namespace: Some("a".into()),
            name: name.into(),
            addresses: vec![Address {
                ip: ip.into(),
                label: "Pod IP",
            }],
            facts: Vec::new(),
        }
    }

    #[test]
    fn changes_keep_the_lists_sorted_and_used_by_current() {
        let mut s = Snapshot::default();
        s.add_config_maps(vec![cm("a", "b", "1"), cm("b", "a", "1")]);
        s.add_workloads(vec![deploy("web", "b")]);
        assert!(s.apply(vec![
            SnapChange::ConfigMap(cm("a", "c", "1")),
            SnapChange::ConfigMap(cm("a", "b", "2")),
            SnapChange::Gone(ResourceRef::new(Kind::ConfigMap, "b", "a")),
            SnapChange::Workload(deploy("api", "c")),
            SnapChange::Workload(deploy("web", "c")),
        ]));
        let names: Vec<&str> = s.config_maps.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(names, ["b", "c"]);
        assert!(matches!(&s.config_maps[0].data[0].1, ConfigValue::Text(v) if v == "2"));
        let usage = s.usage();
        let used = |n: &str| {
            usage
                .used_by(&ResourceRef::new(Kind::ConfigMap, "a", n))
                .len()
        };
        assert_eq!((used("b"), used("c")), (0, 2));
    }

    #[test]
    fn says_when_nothing_changed() {
        let mut s = Snapshot::default();
        s.add_ips(vec![pod("x", "10.0.0.1")]);
        let gone = |name: &str| SnapChange::IpGone {
            kind: IpKind::Pod,
            namespace: Some("a".into()),
            name: name.into(),
        };
        assert!(!s.apply(vec![SnapChange::Ip(pod("x", "10.0.0.1")), gone("y")]));
        assert!(s.apply(vec![SnapChange::Ip(pod("x", "10.0.0.2"))]));
        assert!(s.apply(vec![gone("x")]));
        assert!(s.ips.is_empty());
    }

    #[test]
    fn a_partial_fetch_keeps_the_kinds_it_left_out() {
        let mut old = Snapshot::default();
        old.add_config_maps(vec![cm("a", "b", "1")]);
        old.add_workloads(vec![deploy("web", "b")]);
        old.add_ips(vec![pod("x", "10.0.0.1")]);
        old.mark_no_access("a", "deployments");
        old.mark_no_access("a", "configmaps");
        let mut next = Snapshot::default();
        next.add_config_maps(vec![cm("a", "new", "1")]);
        next.carry(&old, &[ResType::deployments()], true);
        assert_eq!(next.config_maps[0].name, "new");
        assert_eq!(next.workloads.len(), 1);
        assert!(next.ips.is_empty());
        let kept: Vec<_> = next.no_access["a"].iter().copied().collect();
        assert_eq!(kept, ["deployments"]);
    }
}
