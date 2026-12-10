//! Volumes and disk usage ([volumes spec](../../../intent/volumes/spec.md) V3–V6):
//! which pods mount a claim, which nodes to ask, and the kubelet's per-claim stats.

use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;

use serde_json::Value;

use crate::browse::RawObject;

/// V3: the claims a pod mounts, by `spec.volumes[].persistentVolumeClaim.claimName`.
pub fn claims_of(pod: &RawObject) -> Vec<String> {
    pod.body
        .pointer("/spec/volumes")
        .and_then(Value::as_array)
        .map(|vols| {
            vols.iter()
                .filter_map(|v| v.pointer("/persistentVolumeClaim/claimName")?.as_str())
                .map(String::from)
                .collect()
        })
        .unwrap_or_default()
}

/// A pod whose volumes the kubelet reports: scheduled and not finished.
fn is_live(pod: &RawObject) -> bool {
    let phase = pod.body.pointer("/status/phase").and_then(Value::as_str);
    pod.body.pointer("/spec/nodeName").is_some() && matches!(phase, Some("Running" | "Pending"))
}

/// V4: the nodes running a live pod that mounts one of `claims` (`namespace/name` keys).
pub fn nodes_to_ask(claims: &BTreeSet<String>, pods: &[Arc<RawObject>]) -> Vec<String> {
    let mut nodes = BTreeSet::new();
    for p in pods.iter().filter(|p| is_live(p)) {
        let ns = p.namespace.as_deref().unwrap_or("");
        if claims_of(p)
            .iter()
            .any(|c| claims.contains(&format!("{ns}/{c}")))
            && let Some(n) = p.body.pointer("/spec/nodeName").and_then(Value::as_str)
        {
            nodes.insert(n.to_string());
        }
    }
    nodes.into_iter().collect()
}

/// V6: the node of each mounted claim (`namespace/name` → node), from live pods.
pub fn claim_nodes(pods: &[Arc<RawObject>]) -> HashMap<String, String> {
    let mut out = HashMap::new();
    for p in pods.iter().filter(|p| is_live(p)) {
        let ns = p.namespace.as_deref().unwrap_or("");
        let Some(node) = p.body.pointer("/spec/nodeName").and_then(Value::as_str) else {
            continue;
        };
        for c in claims_of(p) {
            out.entry(format!("{ns}/{c}"))
                .or_insert_with(|| node.to_string());
        }
    }
    out
}

/// V5: one claim's filesystem, from the kubelet's stats summary.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct VolumeStat {
    pub used: Option<f64>,
    pub capacity: Option<f64>,
    pub available: Option<f64>,
    pub inodes_used: Option<f64>,
    pub inodes: Option<f64>,
}

impl VolumeStat {
    pub fn used_pct(&self) -> Option<f64> {
        crate::usage::pct(self.used, self.capacity)
    }
    pub fn inodes_pct(&self) -> Option<f64> {
        crate::usage::pct(self.inodes_used, self.inodes)
    }
    /// V2: the fuller of bytes and inodes, and whether it's inodes.
    pub fn fullest(&self) -> Option<(f64, bool)> {
        match (self.used_pct(), self.inodes_pct()) {
            (Some(b), Some(i)) if i > b => Some((i, true)),
            (Some(b), _) => Some((b, false)),
            (None, Some(i)) => Some((i, true)),
            (None, None) => None,
        }
    }
    /// V5: a disk can be full on inodes with bytes free.
    pub fn inodes_high(&self) -> bool {
        self.inodes_pct().is_some_and(|p| p >= 90.0)
    }
}

/// V4: per-claim stats (`namespace/name` → stats) from `/stats/summary`, matched by `pvcRef`.
pub fn parse_summary(summary: &Value) -> HashMap<String, VolumeStat> {
    let mut out = HashMap::new();
    let pods = summary.get("pods").and_then(Value::as_array);
    for v in pods
        .into_iter()
        .flatten()
        .filter_map(|p| p.get("volume")?.as_array())
        .flatten()
    {
        let Some(r) = v.get("pvcRef") else { continue };
        let (Some(ns), Some(name)) = (
            r.get("namespace").and_then(Value::as_str),
            r.get("name").and_then(Value::as_str),
        ) else {
            continue;
        };
        let n = |k: &str| v.get(k).and_then(Value::as_f64);
        out.insert(
            format!("{ns}/{name}"),
            VolumeStat {
                used: n("usedBytes"),
                capacity: n("capacityBytes"),
                available: n("availableBytes"),
                inodes_used: n("inodesUsed"),
                inodes: n("inodes"),
            },
        );
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn pod(name: &str, node: &str, phase: &str, claims: &[&str]) -> Arc<RawObject> {
        let vols: Vec<Value> = claims
            .iter()
            .map(|c| json!({"name": c, "persistentVolumeClaim": {"claimName": c}}))
            .chain([json!({"name": "tmp", "emptyDir": {}})])
            .collect();
        Arc::new(
            RawObject::from_json(
                json!({"metadata": {"name": name, "namespace": "db"},
                    "spec": {"nodeName": node, "volumes": vols},
                    "status": {"phase": phase}}),
                "Pod",
                "v1",
            )
            .unwrap(),
        )
    }

    #[test]
    fn claims_and_nodes() {
        let pods = vec![
            pod("a", "n1", "Running", &["data", "logs"]),
            pod("b", "n2", "Running", &["other"]),
            pod("c", "n3", "Succeeded", &["data"]),
        ];
        assert_eq!(claims_of(&pods[0]), ["data", "logs"]);
        let claims: BTreeSet<String> = ["db/data".to_string(), "db/other".into()].into();
        assert_eq!(nodes_to_ask(&claims, &pods), ["n1", "n2"]);
        let only: BTreeSet<String> = ["db/logs".to_string()].into();
        assert_eq!(nodes_to_ask(&only, &pods), ["n1"]);
        assert_eq!(
            claim_nodes(&pods).get("db/data").map(String::as_str),
            Some("n1")
        );
    }

    #[test]
    fn summary_matches_pvc_refs() {
        let s = json!({"pods": [{"volume": [
            {"name": "data", "usedBytes": 92.0, "capacityBytes": 100.0, "availableBytes": 8.0,
             "inodesUsed": 95, "inodes": 100, "pvcRef": {"name": "data", "namespace": "db"}},
            {"name": "tmp", "usedBytes": 1}
        ]}, {"podRef": {"name": "x"}}]});
        let m = parse_summary(&s);
        assert_eq!(m.len(), 1);
        let d = m["db/data"];
        assert_eq!(d.used_pct(), Some(92.0));
        assert!(d.inodes_high());
        assert_eq!(d.fullest(), Some((95.0, true)));
        assert!(parse_summary(&json!({})).is_empty());
    }
}
