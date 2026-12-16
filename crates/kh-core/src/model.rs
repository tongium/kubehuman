//! UI-free models built from Kubernetes objects.

use std::fmt;
use std::sync::Arc;

use crate::value::SecretValue;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Kind {
    Secret,
    ConfigMap,
    Deployment,
    StatefulSet,
    DaemonSet,
    CronJob,
    Job,
}

impl Kind {
    pub fn short(self) -> &'static str {
        match self {
            Kind::Secret => "secret",
            Kind::ConfigMap => "configmap",
            Kind::Deployment => "deploy",
            Kind::StatefulSet => "sts",
            Kind::DaemonSet => "ds",
            Kind::CronJob => "cronjob",
            Kind::Job => "job",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Kind::Secret => "Secret",
            Kind::ConfigMap => "ConfigMap",
            Kind::Deployment => "Deployment",
            Kind::StatefulSet => "StatefulSet",
            Kind::DaemonSet => "DaemonSet",
            Kind::CronJob => "CronJob",
            Kind::Job => "Job",
        }
    }

    pub fn is_workload(self) -> bool {
        !matches!(self, Kind::Secret | Kind::ConfigMap)
    }
}

/// Identifies one namespaced object.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ResourceRef {
    pub kind: Kind,
    pub namespace: String,
    pub name: String,
}

impl ResourceRef {
    pub fn new(kind: Kind, namespace: impl Into<String>, name: impl Into<String>) -> Self {
        Self {
            kind,
            namespace: namespace.into(),
            name: name.into(),
        }
    }
}

impl fmt::Display for ResourceRef {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}/{}", self.kind.short(), self.name)
    }
}

/// A Secret. Values are `SecretValue`s; `Debug` is redacted by them.
#[derive(Debug)]
pub struct SecretObj {
    pub namespace: String,
    pub name: String,
    pub type_: String,
    pub created: Option<i64>,
    /// Manage M9: sent back with an edit, so a concurrent change is refused.
    pub resource_version: Option<String>,
    /// Sorted by key.
    pub data: Vec<(String, Arc<SecretValue>)>,
}

impl SecretObj {
    pub fn reference(&self) -> ResourceRef {
        ResourceRef::new(Kind::Secret, &self.namespace, &self.name)
    }
}

#[derive(Clone, Debug)]
pub enum ConfigValue {
    Text(String),
    Binary(usize),
}

#[derive(Debug)]
pub struct ConfigMapObj {
    pub namespace: String,
    pub name: String,
    pub created: Option<i64>,
    /// Manage M9: sent back with an edit, so a concurrent change is refused.
    pub resource_version: Option<String>,
    /// Sorted by key.
    pub data: Vec<(String, ConfigValue)>,
}

impl ConfigMapObj {
    pub fn reference(&self) -> ResourceRef {
        ResourceRef::new(Kind::ConfigMap, &self.namespace, &self.name)
    }
}

/// Where an env var's value comes from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EnvSource {
    Literal(String),
    ConfigMapKey { name: String, key: String },
    SecretKey { name: String, key: String },
    Field(String),
    Other,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EnvVar {
    pub container: String,
    pub name: String,
    pub source: EnvSource,
}

/// One `envFrom` entry, or a mounted volume, that pulls in a whole ConfigMap/Secret.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BulkRef {
    pub container: Option<String>,
    pub kind: Kind,
    pub name: String,
    /// `envFrom` (`true`) or a volume (`false`).
    pub env: bool,
}

#[derive(Debug)]
pub struct Workload {
    pub kind: Kind,
    pub namespace: String,
    pub name: String,
    pub created: Option<i64>,
    pub env: Vec<EnvVar>,
    pub bulk: Vec<BulkRef>,
}

impl Workload {
    pub fn reference(&self) -> ResourceRef {
        ResourceRef::new(self.kind, &self.namespace, &self.name)
    }

    /// Does this workload read the given ConfigMap or Secret?
    pub fn uses(&self, kind: Kind, name: &str) -> bool {
        self.bulk.iter().any(|b| b.kind == kind && b.name == name)
            || self.env.iter().any(|e| match (&e.source, kind) {
                (EnvSource::ConfigMapKey { name: n, .. }, Kind::ConfigMap) => n == name,
                (EnvSource::SecretKey { name: n, .. }, Kind::Secret) => n == name,
                _ => false,
            })
    }
}
