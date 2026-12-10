//! An in-memory snapshot of one context (R15).

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::Arc;

use crate::ips::IpEntry;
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
        self.workloads
            .sort_by(|a, b| (&a.namespace, a.kind, &a.name).cmp(&(&b.namespace, b.kind, &b.name)));
    }

    pub fn add_ips(&mut self, items: Vec<IpEntry>) {
        self.ips.extend(items.into_iter().map(Arc::new));
        self.ips
            .sort_by(|a, b| (a.kind, &a.namespace, &a.name).cmp(&(b.kind, &b.namespace, &b.name)));
    }

    pub fn mark_no_access(&mut self, namespace: impl Into<String>, what: &'static str) {
        self.no_access
            .entry(namespace.into())
            .or_default()
            .insert(what);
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
