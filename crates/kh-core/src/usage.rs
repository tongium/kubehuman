//! CPU and memory usage against requests and limits
//! ([usage spec](../../../intent/usage/spec.md) U1–U7).

use std::cmp::Ordering;

use serde_json::Value;

use crate::browse::{RawObject, ResType};

impl ResType {
    /// U1: `nodes.metrics.k8s.io`.
    pub fn node_metrics() -> Self {
        Self::metrics("NodeMetrics", "nodes", false)
    }

    /// U1: `pods.metrics.k8s.io`.
    pub fn pod_metrics() -> Self {
        Self::metrics("PodMetrics", "pods", true)
    }

    fn metrics(kind: &str, plural: &str, namespaced: bool) -> Self {
        Self {
            group: "metrics.k8s.io".into(),
            version: "v1beta1".into(),
            kind: kind.into(),
            plural: plural.into(),
            namespaced,
        }
    }
}

/// A CPU quantity in millicores: `250m`, `1`, `1.5`, `12345n`, `100u`.
pub fn cpu_milli(q: &str) -> Option<f64> {
    let q = q.trim();
    let (num, scale) = match q.char_indices().last()? {
        (i, 'n') => (&q[..i], 1e-6),
        (i, 'u') => (&q[..i], 1e-3),
        (i, 'm') => (&q[..i], 1.0),
        (i, 'k') => (&q[..i], 1e6),
        _ => (q, 1e3),
    };
    num.parse::<f64>().ok().map(|n| n * scale)
}

/// A memory quantity in bytes: `512Mi`, `1G`, `128974848`, `129e6`, `1.5Gi`.
pub fn mem_bytes(q: &str) -> Option<f64> {
    let q = q.trim();
    const SUFFIXES: [(&str, f64); 13] = [
        ("Ki", 1024.0),
        ("Mi", 1048576.0),
        ("Gi", 1073741824.0),
        ("Ti", 1099511627776.0),
        ("Pi", 1125899906842624.0),
        ("Ei", 1152921504606846976.0),
        ("k", 1e3),
        ("M", 1e6),
        ("G", 1e9),
        ("T", 1e12),
        ("P", 1e15),
        ("E", 1e18),
        ("m", 1e-3),
    ];
    for (s, mult) in SUFFIXES {
        if let Some(num) = q.strip_suffix(s) {
            return num.parse::<f64>().ok().map(|n| n * mult);
        }
    }
    q.parse::<f64>().ok()
}

/// `250m` below one core, `1.5` from one core up.
pub fn fmt_cpu(milli: f64) -> String {
    if milli < 1000.0 {
        format!("{}m", milli.round() as i64)
    } else {
        let cores = milli / 1000.0;
        if cores >= 10.0 {
            format!("{cores:.0}")
        } else {
            format!("{cores:.2}")
                .trim_end_matches('0')
                .trim_end_matches('.')
                .to_string()
        }
    }
}

/// Binary units: `512 MiB`, `1.2 GiB`.
pub fn fmt_mem(bytes: f64) -> String {
    const UNITS: [&str; 5] = ["B", "KiB", "MiB", "GiB", "TiB"];
    let mut v = bytes;
    let mut u = 0;
    while v >= 1024.0 && u < UNITS.len() - 1 {
        v /= 1024.0;
        u += 1;
    }
    if u == 0 || v >= 100.0 {
        format!("{v:.0} {}", UNITS[u])
    } else {
        format!("{v:.1} {}", UNITS[u])
    }
}

/// CPU (millicores) and memory (bytes). `None` means not set or not known.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Res {
    pub cpu: Option<f64>,
    pub mem: Option<f64>,
}

impl Res {
    fn from_map(v: Option<&Value>) -> Self {
        let get = |k: &str| v?.get(k)?.as_str().map(str::to_string);
        Res {
            cpu: get("cpu").as_deref().and_then(cpu_milli),
            mem: get("memory").as_deref().and_then(mem_bytes),
        }
    }

    /// Sums, keeping `None` only if both are `None`.
    fn add(self, o: Res) -> Res {
        let sum = |a: Option<f64>, b: Option<f64>| match (a, b) {
            (None, None) => None,
            (a, b) => Some(a.unwrap_or(0.0) + b.unwrap_or(0.0)),
        };
        Res {
            cpu: sum(self.cpu, o.cpu),
            mem: sum(self.mem, o.mem),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct ContainerUsage {
    pub name: String,
    pub used: Res,
    pub requests: Res,
    pub limits: Res,
}

/// One Pod's usage, requests and limits (U4, U6, U7).
#[derive(Clone, Debug, PartialEq)]
pub struct PodUsage {
    pub namespace: String,
    pub name: String,
    pub node: Option<String>,
    pub used: Res,
    pub requests: Res,
    pub limits: Res,
    pub containers: Vec<ContainerUsage>,
    /// Running or pending: counted in node totals (like `kubectl describe node`).
    pub active: bool,
}

impl PodUsage {
    pub fn key(&self) -> String {
        format!("{}/{}", self.namespace, self.name)
    }

    /// U4: CPU used above its request.
    pub fn cpu_over_request(&self) -> bool {
        matches!((self.used.cpu, self.requests.cpu), (Some(u), Some(r)) if r > 0.0 && u > r)
    }

    /// U4: memory used above its request.
    pub fn mem_over_request(&self) -> bool {
        matches!((self.used.mem, self.requests.mem), (Some(u), Some(r)) if r > 0.0 && u > r)
    }

    /// U4: a container at 90% or more of its memory limit.
    pub fn oom_risk(&self) -> bool {
        self.containers.iter().any(
            |c| matches!((c.used.mem, c.limits.mem), (Some(u), Some(l)) if l > 0.0 && u >= 0.9 * l),
        )
    }
}

/// Joins a Pod with its metrics (`PodMetrics`, if any).
pub fn pod_usage(pod: &RawObject, metrics: Option<&RawObject>) -> PodUsage {
    let b = &pod.body;
    let used_of = |name: &str| -> Res {
        let c = metrics
            .and_then(|m| m.body.get("containers")?.as_array())
            .and_then(|a| {
                a.iter()
                    .find(|c| c.get("name").and_then(Value::as_str) == Some(name))
            });
        Res::from_map(c.and_then(|c| c.get("usage")))
    };
    let containers: Vec<ContainerUsage> = b
        .pointer("/spec/containers")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .map(|c| {
                    let name = c
                        .get("name")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_string();
                    ContainerUsage {
                        used: used_of(&name),
                        requests: Res::from_map(c.pointer("/resources/requests")),
                        limits: Res::from_map(c.pointer("/resources/limits")),
                        name,
                    }
                })
                .collect()
        })
        .unwrap_or_default();
    let total =
        |f: fn(&ContainerUsage) -> Res| containers.iter().map(f).fold(Res::default(), Res::add);
    let phase = b.pointer("/status/phase").and_then(Value::as_str);
    PodUsage {
        namespace: pod.namespace.clone().unwrap_or_default(),
        name: pod.name.clone(),
        node: b
            .pointer("/spec/nodeName")
            .and_then(Value::as_str)
            .map(String::from),
        used: total(|c| c.used),
        requests: total(|c| c.requests),
        limits: total(|c| c.limits),
        active: !matches!(phase, Some("Succeeded" | "Failed")),
        containers,
    }
}

/// U3, U5: a Node's allocatable and used.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct NodeUsage {
    pub allocatable: Res,
    pub used: Res,
}

impl NodeUsage {
    pub fn cpu_pct(&self) -> Option<f64> {
        pct(self.used.cpu, self.allocatable.cpu)
    }

    pub fn mem_pct(&self) -> Option<f64> {
        pct(self.used.mem, self.allocatable.mem)
    }
}

/// `part` as a % of `whole`.
pub fn pct(part: Option<f64>, whole: Option<f64>) -> Option<f64> {
    match (part, whole) {
        (Some(p), Some(w)) if w > 0.0 => Some(p / w * 100.0),
        _ => None,
    }
}

pub fn node_usage(node: &RawObject, metrics: Option<&RawObject>) -> NodeUsage {
    NodeUsage {
        allocatable: Res::from_map(node.body.pointer("/status/allocatable")),
        used: Res::from_map(metrics.and_then(|m| m.body.get("usage"))),
    }
}

/// U5: totals over a node's active pods.
pub fn totals(pods: &[PodUsage]) -> (Res, Res, Res) {
    pods.iter()
        .filter(|p| p.active)
        .fold(Default::default(), |(u, r, l), p| {
            (u.add(p.used), r.add(p.requests), l.add(p.limits))
        })
}

/// U3, U4: what lists are sorted by, highest first.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SortBy {
    #[default]
    Cpu,
    Memory,
}

impl SortBy {
    pub fn label(self) -> &'static str {
        match self {
            SortBy::Cpu => "CPU",
            SortBy::Memory => "Memory",
        }
    }
}

/// Highest first; unknown usage last; then by name.
pub fn sort_pods(pods: &mut [PodUsage], by: SortBy) {
    pods.sort_by(|a, b| {
        let pick = |p: &PodUsage| match by {
            SortBy::Cpu => p.used.cpu,
            SortBy::Memory => p.used.mem,
        };
        desc(pick(a), pick(b)).then_with(|| a.key().cmp(&b.key()))
    });
}

/// Descending, with `None` last.
pub fn desc(a: Option<f64>, b: Option<f64>) -> Ordering {
    match (a, b) {
        (Some(a), Some(b)) => b.partial_cmp(&a).unwrap_or(Ordering::Equal),
        (Some(_), None) => Ordering::Less,
        (None, Some(_)) => Ordering::Greater,
        (None, None) => Ordering::Equal,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn obj(v: Value, kind: &str) -> RawObject {
        RawObject::from_json(v, kind, "v1").unwrap()
    }

    #[test]
    fn cpu_quantities() {
        assert_eq!(cpu_milli("250m"), Some(250.0));
        assert_eq!(cpu_milli("1"), Some(1000.0));
        assert_eq!(cpu_milli("1.5"), Some(1500.0));
        assert_eq!(cpu_milli("12345678n"), Some(12.345678));
        assert_eq!(cpu_milli("500u"), Some(0.5));
        assert_eq!(cpu_milli("lots"), None);
    }

    #[test]
    fn memory_quantities() {
        assert_eq!(mem_bytes("512Mi"), Some(536870912.0));
        assert_eq!(mem_bytes("1G"), Some(1e9));
        assert_eq!(mem_bytes("128974848"), Some(128974848.0));
        assert_eq!(mem_bytes("129e6"), Some(129e6));
        assert_eq!(mem_bytes("1.5Gi"), Some(1610612736.0));
        assert_eq!(mem_bytes("4096Ki"), Some(4194304.0));
    }

    #[test]
    fn formats() {
        assert_eq!(fmt_cpu(250.4), "250m");
        assert_eq!(fmt_cpu(1500.0), "1.5");
        assert_eq!(fmt_cpu(2000.0), "2");
        assert_eq!(fmt_cpu(12_400.0), "12");
        assert_eq!(fmt_mem(536870912.0), "512 MiB");
        assert_eq!(fmt_mem(1288490188.8), "1.2 GiB");
        assert_eq!(fmt_mem(900.0), "900 B");
    }

    fn pod() -> RawObject {
        obj(
            json!({
                "metadata": {"name": "api-1", "namespace": "app"},
                "spec": {"nodeName": "node-a", "containers": [
                    {"name": "api", "resources": {
                        "requests": {"cpu": "100m", "memory": "256Mi"},
                        "limits": {"memory": "512Mi"}}},
                    {"name": "sidecar", "resources": {"requests": {"cpu": "50m"}}}
                ]},
                "status": {"phase": "Running"}
            }),
            "Pod",
        )
    }

    fn metrics() -> RawObject {
        obj(
            json!({
                "metadata": {"name": "api-1", "namespace": "app"},
                "containers": [
                    {"name": "api", "usage": {"cpu": "180000000n", "memory": "480Mi"}},
                    {"name": "sidecar", "usage": {"cpu": "5m", "memory": "20Mi"}}
                ]
            }),
            "PodMetrics",
        )
    }

    #[test]
    fn pod_sums_and_flags() {
        let u = pod_usage(&pod(), Some(&metrics()));
        assert_eq!(u.node.as_deref(), Some("node-a"));
        assert_eq!(u.requests.cpu, Some(150.0));
        assert_eq!(u.requests.mem, Some(268435456.0));
        assert_eq!(u.limits.cpu, None);
        assert_eq!(u.used.cpu, Some(185.0));
        assert_eq!(u.used.mem, Some(524288000.0));
        assert!(u.cpu_over_request());
        assert!(u.mem_over_request());
        // 480Mi of a 512Mi limit is 94%.
        assert!(u.oom_risk());
        let no_metrics = pod_usage(&pod(), None);
        assert_eq!(no_metrics.used, Res::default());
        assert!(!no_metrics.cpu_over_request() && !no_metrics.oom_risk());
    }

    #[test]
    fn node_percentages() {
        let node = obj(
            json!({"metadata": {"name": "node-a"},
                "status": {"allocatable": {"cpu": "4", "memory": "8Gi"}}}),
            "Node",
        );
        let m = obj(
            json!({"metadata": {"name": "node-a"},
                "usage": {"cpu": "1", "memory": "2Gi"}}),
            "NodeMetrics",
        );
        let u = node_usage(&node, Some(&m));
        assert_eq!(u.cpu_pct(), Some(25.0));
        assert_eq!(u.mem_pct(), Some(25.0));
        assert_eq!(node_usage(&node, None).cpu_pct(), None);
    }

    #[test]
    fn sorting_puts_unknown_last() {
        let mut a = pod_usage(&pod(), Some(&metrics()));
        a.name = "a".into();
        let mut b = a.clone();
        b.name = "b".into();
        b.used.cpu = Some(900.0);
        b.used.mem = Some(1.0);
        let mut c = a.clone();
        c.name = "c".into();
        c.used = Res::default();
        let mut v = vec![c.clone(), a.clone(), b.clone()];
        sort_pods(&mut v, SortBy::Cpu);
        let names: Vec<&str> = v.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(names, vec!["b", "a", "c"]);
        sort_pods(&mut v, SortBy::Memory);
        let names: Vec<&str> = v.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(names, vec!["a", "b", "c"]);
    }

    #[test]
    fn totals_skip_finished_pods() {
        let mut done = pod_usage(&pod(), Some(&metrics()));
        done.active = false;
        let live = pod_usage(&pod(), Some(&metrics()));
        let (used, req, _) = totals(&[live, done]);
        assert_eq!(used.cpu, Some(185.0));
        assert_eq!(req.cpu, Some(150.0));
    }
}
