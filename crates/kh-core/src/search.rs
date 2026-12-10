//! Config search over a snapshot (R9–R11).

use std::ops::Range;

use crate::ips::{IpHit, search_ips};
use crate::model::{ConfigValue, EnvSource, Kind, ResourceRef};
use crate::snapshot::{Snapshot, UsageIndex};
use crate::text::{Snippet, find_ci, snippet};

const CONTEXT_CHARS: usize = 40;
const PREVIEW_CHARS: usize = 80;
/// Stop after this many groups so huge result sets stay responsive.
pub const MAX_GROUPS: usize = 500;
/// The same cap for IP hits (IP1).
pub const MAX_IP_HITS: usize = 500;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SearchQuery {
    pub text: String,
    /// R10: off by default.
    pub include_secret_values: bool,
    /// R9: which kinds to search.
    pub scope: SearchIn,
}

/// The search filter chips (R9).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum SearchIn {
    #[default]
    All,
    ConfigMaps,
    Secrets,
    Env,
    /// Find by IP (IP2).
    Ips,
}

impl SearchIn {
    pub const ALL: [SearchIn; 5] = [
        Self::All,
        Self::ConfigMaps,
        Self::Secrets,
        Self::Env,
        Self::Ips,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::All => "All",
            Self::ConfigMaps => "ConfigMaps",
            Self::Secrets => "Secrets",
            Self::Env => "Env vars",
            Self::Ips => "IPs",
        }
    }

    fn has(self, other: SearchIn) -> bool {
        self == Self::All || self == other
    }
}

/// What's shown on the value side of a hit.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HitValue {
    /// The value matched; this is the text around the match.
    Matched(Snippet),
    /// Only the key matched; a short preview of the value.
    Preview(String),
    /// Secret values are never shown in results (R10).
    Masked,
    Binary(usize),
    /// An env var that points somewhere else, e.g. `configmap/app · DB_HOST`.
    Reference(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hit {
    /// Key name, or `container: NAME` for env vars.
    pub key: String,
    /// The bare key, used to jump to it (R12).
    pub jump_key: String,
    pub key_match: Option<Range<usize>>,
    pub value_matched: bool,
    pub value: HitValue,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SearchGroup {
    pub resource: ResourceRef,
    pub hits: Vec<Hit>,
    pub used_by: Vec<ResourceRef>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SearchResults {
    pub groups: Vec<SearchGroup>,
    pub truncated: bool,
    /// IP1: Pods, Services and Nodes with a matching address.
    pub ip_hits: Vec<IpHit>,
    pub ip_truncated: bool,
}

impl SearchResults {
    pub fn hit_count(&self) -> usize {
        self.groups.iter().map(|g| g.hits.len()).sum::<usize>() + self.ip_hits.len()
    }

    pub fn is_empty(&self) -> bool {
        self.groups.is_empty() && self.ip_hits.is_empty()
    }
}

/// Runs a case-insensitive substring search (R9).
pub fn search(snap: &Snapshot, q: &SearchQuery) -> SearchResults {
    let needle = q.text.trim();
    let mut out = SearchResults::default();
    if needle.is_empty() {
        return out;
    }
    if q.scope.has(SearchIn::Ips) {
        (out.ip_hits, out.ip_truncated) = search_ips(&snap.ips, needle, MAX_IP_HITS);
    }
    let usage = UsageIndex::build(&snap.workloads);
    let push = |out: &mut SearchResults, resource: ResourceRef, hits: Vec<Hit>| {
        if hits.is_empty() {
            return false;
        }
        if out.groups.len() >= MAX_GROUPS {
            out.truncated = true;
            return true;
        }
        let used_by = if resource.kind.is_workload() {
            Vec::new()
        } else {
            usage.used_by(&resource).to_vec()
        };
        out.groups.push(SearchGroup {
            resource,
            hits,
            used_by,
        });
        false
    };

    let config_maps = if q.scope.has(SearchIn::ConfigMaps) {
        &snap.config_maps[..]
    } else {
        &[]
    };
    let secrets = if q.scope.has(SearchIn::Secrets) {
        &snap.secrets[..]
    } else {
        &[]
    };
    let workloads = if q.scope.has(SearchIn::Env) {
        &snap.workloads[..]
    } else {
        &[]
    };

    for cm in config_maps {
        let hits = cm
            .data
            .iter()
            .filter_map(|(key, value)| {
                let key_match = find_ci(key, needle);
                let (value_matched, value) = match value {
                    ConfigValue::Text(t) => match find_ci(t, needle) {
                        Some(r) => (true, HitValue::Matched(snippet(t, r, CONTEXT_CHARS))),
                        None => (false, HitValue::Preview(preview(t))),
                    },
                    ConfigValue::Binary(n) => (false, HitValue::Binary(*n)),
                };
                (key_match.is_some() || value_matched).then(|| Hit {
                    key: key.clone(),
                    jump_key: key.clone(),
                    key_match,
                    value_matched,
                    value,
                })
            })
            .collect();
        if push(&mut out, cm.reference(), hits) {
            return out;
        }
    }

    for s in secrets {
        let hits = s
            .data
            .iter()
            .filter_map(|(key, value)| {
                let key_match = find_ci(key, needle);
                let value_matched = q.include_secret_values && value.contains_ci(needle);
                (key_match.is_some() || value_matched).then(|| Hit {
                    key: key.clone(),
                    jump_key: key.clone(),
                    key_match,
                    value_matched,
                    value: HitValue::Masked,
                })
            })
            .collect();
        if push(&mut out, s.reference(), hits) {
            return out;
        }
    }

    for w in workloads {
        let mut hits = Vec::new();
        for e in &w.env {
            let label = format!("{}: {}", e.container, e.name);
            let key_match = find_ci(&e.name, needle).map(|r| {
                let off = e.container.len() + 2;
                r.start + off..r.end + off
            });
            let (value_matched, value) = match &e.source {
                EnvSource::Literal(t) => match find_ci(t, needle) {
                    Some(r) => (true, HitValue::Matched(snippet(t, r, CONTEXT_CHARS))),
                    None => (false, HitValue::Preview(preview(t))),
                },
                other => {
                    let text = describe_source(other);
                    match find_ci(&text, needle) {
                        Some(r) => (true, HitValue::Matched(snippet(&text, r, CONTEXT_CHARS))),
                        None => (false, HitValue::Reference(text)),
                    }
                }
            };
            if key_match.is_some() || value_matched {
                hits.push(Hit {
                    key: label,
                    jump_key: e.name.clone(),
                    key_match,
                    value_matched,
                    value,
                });
            }
        }
        for b in w.bulk.iter().filter(|b| b.env) {
            let text = format!("envFrom {}/{}", b.kind.short(), b.name);
            if let Some(r) = find_ci(&text, needle) {
                let container = b.container.clone().unwrap_or_default();
                hits.push(Hit {
                    key: container.clone(),
                    jump_key: container,
                    key_match: None,
                    value_matched: true,
                    value: HitValue::Matched(snippet(&text, r, CONTEXT_CHARS)),
                });
            }
        }
        if push(&mut out, w.reference(), hits) {
            return out;
        }
    }
    out
}

/// How an env var's source reads in the UI.
pub fn describe_source(src: &EnvSource) -> String {
    match src {
        EnvSource::Literal(t) => t.clone(),
        EnvSource::ConfigMapKey { name, key } => {
            format!("{}/{name} · {key}", Kind::ConfigMap.short())
        }
        EnvSource::SecretKey { name, key } => format!("{}/{name} · {key}", Kind::Secret.short()),
        EnvSource::Field(path) => format!("field {path}"),
        EnvSource::Other => "(other source)".into(),
    }
}

fn preview(t: &str) -> String {
    let line: String = t
        .chars()
        .take(PREVIEW_CHARS)
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    if t.chars().count() > PREVIEW_CHARS {
        format!("{line}…")
    } else {
        line
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{BulkRef, ConfigMapObj, EnvVar, SecretObj, Workload};
    use crate::value::SecretValue;
    use std::sync::Arc;

    fn fixture() -> Snapshot {
        let mut s = Snapshot::default();
        s.add_config_maps(vec![ConfigMapObj {
            namespace: "app".into(),
            name: "settings".into(),
            created: None,
            data: vec![
                (
                    "DB_HOST".into(),
                    ConfigValue::Text("postgres.internal".into()),
                ),
                ("LOG_LEVEL".into(), ConfigValue::Text("debug".into())),
            ],
        }]);
        s.add_secrets(vec![SecretObj {
            namespace: "app".into(),
            name: "db".into(),
            type_: "Opaque".into(),
            created: None,
            data: vec![
                (
                    "DB_PASSWORD".into(),
                    Arc::new(SecretValue::new(b"postgres-pw".to_vec())),
                ),
                ("token".into(), Arc::new(SecretValue::new(b"abc".to_vec()))),
            ],
        }]);
        s.add_workloads(vec![
            Workload {
                kind: Kind::Deployment,
                namespace: "app".into(),
                name: "api".into(),
                created: None,
                env: vec![
                    EnvVar {
                        container: "main".into(),
                        name: "DB_HOST".into(),
                        source: EnvSource::ConfigMapKey {
                            name: "settings".into(),
                            key: "DB_HOST".into(),
                        },
                    },
                    EnvVar {
                        container: "main".into(),
                        name: "MODE".into(),
                        source: EnvSource::Literal("postgres-mode".into()),
                    },
                ],
                bulk: vec![BulkRef {
                    container: Some("main".into()),
                    kind: Kind::Secret,
                    name: "db".into(),
                    env: true,
                }],
            },
            Workload {
                kind: Kind::StatefulSet,
                namespace: "other".into(),
                name: "settings-user".into(),
                created: None,
                env: vec![],
                bulk: vec![BulkRef {
                    container: None,
                    kind: Kind::ConfigMap,
                    name: "settings".into(),
                    env: false,
                }],
            },
        ]);
        s
    }

    fn q(text: &str, secrets: bool) -> SearchQuery {
        SearchQuery {
            text: text.into(),
            include_secret_values: secrets,
            scope: SearchIn::All,
        }
    }

    #[test]
    fn scope_limits_kinds() {
        let kinds = |scope| {
            let r = search(
                &fixture(),
                &SearchQuery {
                    text: "db".into(),
                    include_secret_values: false,
                    scope,
                },
            );
            r.groups.iter().map(|g| g.resource.kind).collect::<Vec<_>>()
        };
        assert_eq!(
            kinds(SearchIn::All),
            vec![Kind::ConfigMap, Kind::Secret, Kind::Deployment]
        );
        assert_eq!(kinds(SearchIn::ConfigMaps), vec![Kind::ConfigMap]);
        assert_eq!(kinds(SearchIn::Secrets), vec![Kind::Secret]);
        assert_eq!(kinds(SearchIn::Env), vec![Kind::Deployment]);
    }

    #[test]
    fn ips_are_searched_in_all_and_ips_only() {
        use crate::ips::{Address, IpEntry, IpKind};
        let mut snap = fixture();
        snap.add_ips(vec![IpEntry {
            kind: IpKind::Pod,
            namespace: Some("app".into()),
            name: "api-1".into(),
            addresses: vec![Address {
                ip: "10.42.0.7".into(),
                label: "Pod IP",
            }],
            facts: vec![],
        }]);
        let run = |scope| {
            search(
                &snap,
                &SearchQuery {
                    text: "10.42".into(),
                    include_secret_values: false,
                    scope,
                },
            )
        };
        assert_eq!(run(SearchIn::All).ip_hits.len(), 1);
        assert_eq!(run(SearchIn::Ips).ip_hits.len(), 1);
        assert!(run(SearchIn::Ips).groups.is_empty());
        assert!(run(SearchIn::ConfigMaps).ip_hits.is_empty());
        assert_eq!(run(SearchIn::All).hit_count(), 1);
    }

    #[test]
    fn empty_query_returns_nothing() {
        assert!(search(&fixture(), &q("  ", false)).groups.is_empty());
    }

    #[test]
    fn finds_keys_and_values_case_insensitively() {
        let r = search(&fixture(), &q("POSTGRES", false));
        let kinds: Vec<_> = r.groups.iter().map(|g| g.resource.kind).collect();
        // ConfigMap value + Deployment literal. Secret value not searched (R10).
        assert_eq!(kinds, vec![Kind::ConfigMap, Kind::Deployment]);
        let cm = &r.groups[0];
        assert_eq!(cm.hits.len(), 1);
        assert!(cm.hits[0].value_matched);
        match &cm.hits[0].value {
            HitValue::Matched(s) => assert_eq!(s.matched, "postgres"),
            v => panic!("{v:?}"),
        }
    }

    #[test]
    fn secret_values_need_toggle_and_stay_masked() {
        let off = search(&fixture(), &q("pw", false));
        assert!(off.groups.is_empty());
        let on = search(&fixture(), &q("pw", true));
        assert_eq!(on.groups.len(), 1);
        let hit = &on.groups[0].hits[0];
        assert_eq!(hit.key, "DB_PASSWORD");
        assert!(hit.value_matched);
        assert_eq!(hit.value, HitValue::Masked);
        assert!(!format!("{on:?}").contains("postgres-pw"));
    }

    #[test]
    fn secret_keys_match_without_toggle() {
        let r = search(&fixture(), &q("password", false));
        assert_eq!(r.groups.len(), 1);
        assert_eq!(r.groups[0].hits[0].value, HitValue::Masked);
        assert_eq!(
            r.groups[0].used_by,
            vec![ResourceRef::new(Kind::Deployment, "app", "api")]
        );
    }

    #[test]
    fn used_by_is_per_namespace() {
        let r = search(&fixture(), &q("LOG_LEVEL", false));
        let g = &r.groups[0];
        assert_eq!(g.resource.kind, Kind::ConfigMap);
        // `other/settings-user` mounts a *different* namespace's "settings".
        assert_eq!(
            g.used_by,
            vec![ResourceRef::new(Kind::Deployment, "app", "api")]
        );
    }

    #[test]
    fn env_hits_point_to_key() {
        let r = search(&fixture(), &q("db_host", false));
        let w = r
            .groups
            .iter()
            .find(|g| g.resource.kind == Kind::Deployment)
            .unwrap();
        let h = &w.hits[0];
        assert_eq!(h.key, "main: DB_HOST");
        assert_eq!(h.jump_key, "DB_HOST");
        assert_eq!(h.key_match, Some(6..13));
    }

    #[test]
    fn env_from_is_searchable() {
        let r = search(&fixture(), &q("secret/db", false));
        assert_eq!(r.groups.len(), 1);
        assert_eq!(r.groups[0].resource.name, "api");
    }
}
