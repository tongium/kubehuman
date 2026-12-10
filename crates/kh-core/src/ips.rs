//! IP addresses of Pods, Services and Nodes ([find by IP](../../../intent/ip-search/spec.md)).

use std::ops::Range;
use std::sync::Arc;

use crate::text::find_ci;

/// What an IP belongs to (IP1).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum IpKind {
    Pod,
    Service,
    Node,
}

impl IpKind {
    pub fn label(self) -> &'static str {
        match self {
            IpKind::Pod => "Pod",
            IpKind::Service => "Service",
            IpKind::Node => "Node",
        }
    }
}

/// One address and what kind of address it is, e.g. `("10.0.0.5", "InternalIP")`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Address {
    pub ip: String,
    pub label: &'static str,
}

/// A slim record per object: just enough to answer "what is this IP?" (IP3).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IpEntry {
    pub kind: IpKind,
    /// `None` for Nodes.
    pub namespace: Option<String>,
    pub name: String,
    pub addresses: Vec<Address>,
    /// Short facts shown with a hit: node, owner and status for Pods, type for Services.
    pub facts: Vec<String>,
}

impl IpEntry {
    /// Matches the browse `RawObject::key` of the same object, to open it (IP4).
    pub fn key(&self) -> String {
        format!("{}/{}", self.namespace.as_deref().unwrap_or(""), self.name)
    }
}

/// One matched address.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IpHit {
    pub entry: Arc<IpEntry>,
    pub address: Address,
    /// Byte range of the match in `address.ip`.
    pub matched: Range<usize>,
}

/// IP1: a substring match over every address. Returns hits, and whether `limit` cut them off.
pub fn search_ips(entries: &[Arc<IpEntry>], needle: &str, limit: usize) -> (Vec<IpHit>, bool) {
    let mut hits = Vec::new();
    if !looks_like_ip_part(needle) {
        return (hits, false);
    }
    for e in entries {
        for a in &e.addresses {
            if let Some(matched) = find_ci(&a.ip, needle) {
                if hits.len() >= limit {
                    return (hits, true);
                }
                hits.push(IpHit {
                    entry: e.clone(),
                    address: a.clone(),
                    matched,
                });
            }
        }
    }
    (hits, false)
}

/// Only text that could be part of an IPv4 or IPv6 address is matched, so typing a
/// config key like `DB_HOST` doesn't list every IP that happens to contain a digit.
fn looks_like_ip_part(s: &str) -> bool {
    !s.is_empty()
        && s.chars().any(|c| c.is_ascii_digit() || c == ':')
        && s.chars()
            .all(|c| c.is_ascii_hexdigit() || c == '.' || c == ':')
}

/// The workload that owns a Pod, as `kind/name` (IP3). A ReplicaSet owner becomes its
/// Deployment, whose name is the ReplicaSet's minus the `pod-template-hash` suffix.
pub fn pod_owner(owner_kind: &str, owner_name: &str, template_hash: Option<&str>) -> String {
    match (owner_kind, template_hash) {
        ("ReplicaSet", Some(hash)) => match owner_name.strip_suffix(&format!("-{hash}")) {
            Some(deploy) => format!("deploy/{deploy}"),
            None => format!("rs/{owner_name}"),
        },
        ("ReplicaSet", None) => format!("rs/{owner_name}"),
        ("StatefulSet", _) => format!("sts/{owner_name}"),
        ("DaemonSet", _) => format!("ds/{owner_name}"),
        ("Job", _) => format!("job/{owner_name}"),
        (k, _) => format!("{}/{owner_name}", k.to_lowercase()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(kind: IpKind, name: &str, ips: &[&str]) -> Arc<IpEntry> {
        Arc::new(IpEntry {
            kind,
            namespace: (kind != IpKind::Node).then(|| "app".into()),
            name: name.into(),
            addresses: ips
                .iter()
                .map(|ip| Address {
                    ip: (*ip).into(),
                    label: "IP",
                })
                .collect(),
            facts: vec![],
        })
    }

    fn fixture() -> Vec<Arc<IpEntry>> {
        vec![
            entry(IpKind::Pod, "api-1", &["10.42.3.17", "fd00::17"]),
            entry(IpKind::Pod, "api-2", &["10.42.4.9"]),
            entry(IpKind::Service, "api", &["10.96.0.12"]),
            entry(IpKind::Node, "node-a", &["192.168.1.10"]),
        ]
    }

    fn names(hits: &[IpHit]) -> Vec<&str> {
        hits.iter().map(|h| h.entry.name.as_str()).collect()
    }

    #[test]
    fn matches_whole_and_partial_ips() {
        let (h, more) = search_ips(&fixture(), "10.42.3.17", 10);
        assert_eq!(names(&h), vec!["api-1"]);
        assert!(!more);
        let (h, _) = search_ips(&fixture(), "10.42.", 10);
        assert_eq!(names(&h), vec!["api-1", "api-2"]);
        assert_eq!(h[0].matched, 0..6);
    }

    #[test]
    fn matches_ipv6() {
        let (h, _) = search_ips(&fixture(), "FD00::", 10);
        assert_eq!(names(&h), vec!["api-1"]);
        assert_eq!(h[0].address.ip, "fd00::17");
    }

    #[test]
    fn ignores_text_that_is_not_an_ip() {
        assert!(search_ips(&fixture(), "DB_HOST", 10).0.is_empty());
        assert!(search_ips(&fixture(), "api", 10).0.is_empty());
        // Hex letters alone could be a word ("cafe"), so a digit or colon is needed.
        assert!(search_ips(&fixture(), "cafe", 10).0.is_empty());
        assert!(search_ips(&fixture(), "", 10).0.is_empty());
    }

    #[test]
    fn stops_at_limit() {
        let (h, more) = search_ips(&fixture(), "1", 2);
        assert_eq!(h.len(), 2);
        assert!(more);
    }

    #[test]
    fn owner_of_replica_set_pod_is_its_deployment() {
        assert_eq!(
            pod_owner("ReplicaSet", "api-5d9c7b", Some("5d9c7b")),
            "deploy/api"
        );
        assert_eq!(pod_owner("ReplicaSet", "api-5d9c7b", None), "rs/api-5d9c7b");
        assert_eq!(pod_owner("StatefulSet", "db", None), "sts/db");
        assert_eq!(pod_owner("Node", "node-a", None), "node/node-a");
    }

    #[test]
    fn key_matches_browse_key() {
        assert_eq!(entry(IpKind::Pod, "api-1", &[]).key(), "app/api-1");
        assert_eq!(entry(IpKind::Node, "node-a", &[]).key(), "/node-a");
    }
}
