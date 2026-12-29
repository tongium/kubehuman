//! UI-free models, namespace scope and config search for kubehuman.

pub mod browse;
pub mod commands;
pub mod cron;
pub mod diagnose;
pub mod forward;
pub mod helm;
pub mod ips;
pub mod live;
pub mod logs;
pub mod manage;
pub mod model;
pub mod rollout;
pub mod scope;
pub mod search;
pub mod snapshot;
pub mod syntax;
pub mod term_keys;
pub mod text;
pub mod usage;
pub mod value;
pub mod volumes;
pub mod yaml_syntax;

pub use ips::{Address, IpEntry, IpHit, IpKind};
pub use model::{
    BulkRef, ConfigMapObj, ConfigValue, EnvSource, EnvVar, Kind, ResourceRef, SecretObj, Workload,
};
pub use scope::NamespaceScope;
pub use search::{
    Hit, HitValue, NameHit, SearchGroup, SearchIn, SearchQuery, SearchResults, search,
};
pub use snapshot::{Namespaces, Snapshot, UsageIndex};
pub use value::SecretValue;
