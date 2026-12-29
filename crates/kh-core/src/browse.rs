//! Browsing resources ([browse spec](../../../intent/browse/spec.md)): raw objects,
//! kubectl-style status, per-kind summaries, parent → child links and YAML.

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use serde_json::Value;

use crate::text::{age, duration};

/// A listable resource type (like kube's `ApiResource`, without the client).
#[derive(
    Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, serde::Serialize, serde::Deserialize,
)]
pub struct ResType {
    pub group: String,
    pub version: String,
    pub kind: String,
    pub plural: String,
    pub namespaced: bool,
}

impl ResType {
    fn builtin(group: &str, version: &str, kind: &str, plural: &str, namespaced: bool) -> Self {
        Self {
            group: group.into(),
            version: version.into(),
            kind: kind.into(),
            plural: plural.into(),
            namespaced,
        }
    }
    pub fn nodes() -> Self {
        Self::builtin("", "v1", "Node", "nodes", false)
    }
    /// Manage M4: ConfigMaps have no browse page, but their YAML can be edited.
    pub fn config_maps() -> Self {
        Self::builtin("", "v1", "ConfigMap", "configmaps", true)
    }
    pub fn daemon_sets() -> Self {
        Self::builtin("apps", "v1", "DaemonSet", "daemonsets", true)
    }
    /// The type of a snapshot object. `None` for Secrets (B4).
    pub fn for_kind(kind: crate::Kind) -> Option<Self> {
        use crate::Kind as K;
        Some(match kind {
            K::Secret => return None,
            K::ConfigMap => Self::config_maps(),
            K::Deployment => Self::deployments(),
            K::StatefulSet => Self::stateful_sets(),
            K::DaemonSet => Self::daemon_sets(),
            K::CronJob => Self::cron_jobs(),
            K::Job => Self::jobs(),
        })
    }
    pub fn pods() -> Self {
        Self::builtin("", "v1", "Pod", "pods", true)
    }
    pub fn services() -> Self {
        Self::builtin("", "v1", "Service", "services", true)
    }
    pub fn deployments() -> Self {
        Self::builtin("apps", "v1", "Deployment", "deployments", true)
    }
    pub fn stateful_sets() -> Self {
        Self::builtin("apps", "v1", "StatefulSet", "statefulsets", true)
    }
    pub fn cron_jobs() -> Self {
        Self::builtin("batch", "v1", "CronJob", "cronjobs", true)
    }
    pub fn jobs() -> Self {
        Self::builtin("batch", "v1", "Job", "jobs", true)
    }
    pub fn events() -> Self {
        Self::builtin("", "v1", "Event", "events", true)
    }
    pub fn replica_sets() -> Self {
        Self::builtin("apps", "v1", "ReplicaSet", "replicasets", true)
    }
    pub fn autoscalers() -> Self {
        Self::builtin(
            "autoscaling",
            "v2",
            "HorizontalPodAutoscaler",
            "horizontalpodautoscalers",
            true,
        )
    }
    /// Volumes V1.
    pub fn pvcs() -> Self {
        Self::builtin(
            "",
            "v1",
            "PersistentVolumeClaim",
            "persistentvolumeclaims",
            true,
        )
    }
    pub fn crds() -> Self {
        Self::builtin(
            "apiextensions.k8s.io",
            "v1",
            "CustomResourceDefinition",
            "customresourcedefinitions",
            false,
        )
    }

    /// B14: built-in kinds without a page of their own, for the Built-in type list.
    /// Never Secrets (B4); kinds with a page (B1) aren't repeated.
    pub fn builtin_catalog() -> Vec<ResType> {
        let b = Self::builtin;
        let mut v = vec![
            b("", "v1", "Endpoints", "endpoints", true),
            Self::events(),
            b("", "v1", "LimitRange", "limitranges", true),
            b("", "v1", "Namespace", "namespaces", false),
            b("", "v1", "PersistentVolume", "persistentvolumes", false),
            b("", "v1", "ResourceQuota", "resourcequotas", true),
            b("", "v1", "ServiceAccount", "serviceaccounts", true),
            b("apps", "v1", "DaemonSet", "daemonsets", true),
            Self::replica_sets(),
            Self::autoscalers(),
            b(
                "discovery.k8s.io",
                "v1",
                "EndpointSlice",
                "endpointslices",
                true,
            ),
            b("networking.k8s.io", "v1", "Ingress", "ingresses", true),
            b(
                "networking.k8s.io",
                "v1",
                "IngressClass",
                "ingressclasses",
                false,
            ),
            b(
                "networking.k8s.io",
                "v1",
                "NetworkPolicy",
                "networkpolicies",
                true,
            ),
            b(
                "policy",
                "v1",
                "PodDisruptionBudget",
                "poddisruptionbudgets",
                true,
            ),
            b(
                "rbac.authorization.k8s.io",
                "v1",
                "ClusterRole",
                "clusterroles",
                false,
            ),
            b(
                "rbac.authorization.k8s.io",
                "v1",
                "ClusterRoleBinding",
                "clusterrolebindings",
                false,
            ),
            b("rbac.authorization.k8s.io", "v1", "Role", "roles", true),
            b(
                "rbac.authorization.k8s.io",
                "v1",
                "RoleBinding",
                "rolebindings",
                true,
            ),
            b(
                "scheduling.k8s.io",
                "v1",
                "PriorityClass",
                "priorityclasses",
                false,
            ),
            b(
                "storage.k8s.io",
                "v1",
                "StorageClass",
                "storageclasses",
                false,
            ),
        ];
        v.sort_by(|a, b| (&a.group, &a.kind).cmp(&(&b.group, &b.kind)));
        v
    }

    /// B14: listed on the Built-in page rather than Custom resources.
    pub fn is_builtin_catalog(&self) -> bool {
        Self::builtin_catalog().contains(self)
    }

    pub fn api_version(&self) -> String {
        if self.group.is_empty() {
            self.version.clone()
        } else {
            format!("{}/{}", self.group, self.version)
        }
    }

    /// Manage M4: the only kinds whose YAML can be edited.
    pub fn yaml_editable(&self) -> bool {
        matches!(
            (self.group.as_str(), self.kind.as_str()),
            ("apps", "Deployment")
                | ("apps", "StatefulSet")
                | ("autoscaling", "HorizontalPodAutoscaler")
                | ("", "Service")
                | ("batch", "CronJob")
        )
    }

    /// B4: secrets only travel through the masked snapshot path.
    pub fn is_secret(&self) -> bool {
        self.group.is_empty() && (self.plural == "secrets" || self.kind == "Secret")
    }

    /// B3: the kind a row of this type expands to.
    pub fn child(&self) -> Option<ResType> {
        match (self.group.as_str(), self.kind.as_str()) {
            ("apps", "Deployment") | ("apps", "StatefulSet") => Some(Self::pods()),
            ("batch", "CronJob") => Some(Self::jobs()),
            ("batch", "Job") | ("apps", "DaemonSet") => Some(Self::pods()),
            ("", "PersistentVolumeClaim") | ("", "Service") => Some(Self::pods()),
            _ => None,
        }
    }

    /// B5: a CRD's served type (the storage version, else the first served one).
    pub fn from_crd(crd: &Value) -> Option<Self> {
        let spec = crd.get("spec")?;
        let versions = spec.get("versions")?.as_array()?;
        let served = |v: &&Value| v.get("served").and_then(Value::as_bool) == Some(true);
        let version = versions
            .iter()
            .filter(served)
            .find(|v| v.get("storage").and_then(Value::as_bool) == Some(true))
            .or_else(|| versions.iter().find(served))?;
        Some(Self {
            group: str_at(spec, &["group"])?.to_string(),
            version: str_at(version, &["name"])?.to_string(),
            kind: str_at(spec, &["names", "kind"])?.to_string(),
            plural: str_at(spec, &["names", "plural"])?.to_string(),
            namespaced: str_at(spec, &["scope"]) == Some("Namespaced"),
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OwnerRef {
    pub kind: String,
    pub name: String,
}

/// One listed object. Never a Secret (B4).
#[derive(Clone, Debug)]
pub struct RawObject {
    pub kind: String,
    pub namespace: Option<String>,
    pub name: String,
    pub created: Option<i64>,
    pub deleting: bool,
    pub labels: BTreeMap<String, String>,
    pub owners: Vec<OwnerRef>,
    /// The full object, without `metadata.managedFields`.
    pub body: Value,
}

impl RawObject {
    /// List items usually omit `apiVersion` and `kind`, so the listed type fills them in,
    /// first, like `kubectl get -o yaml`. Returns `None` for Secrets (B4).
    pub fn from_json(body: Value, kind: &str, api_version: &str) -> Option<Self> {
        let Value::Object(mut fields) = body else {
            return None;
        };
        let kind = fields
            .remove("kind")
            .and_then(|v| v.as_str().map(String::from))
            .unwrap_or_else(|| kind.to_string());
        if kind == "Secret" {
            return None;
        }
        let api_version = fields
            .remove("apiVersion")
            .and_then(|v| v.as_str().map(String::from))
            .unwrap_or_else(|| api_version.to_string());
        if let Some(m) = fields.get_mut("metadata").and_then(Value::as_object_mut) {
            m.remove("managedFields");
        }
        let mut ordered = serde_json::Map::new();
        ordered.insert("apiVersion".into(), Value::String(api_version));
        ordered.insert("kind".into(), Value::String(kind.clone()));
        ordered.extend(fields);
        let body = Value::Object(ordered);
        let meta = body.get("metadata")?;
        let name = str_at(meta, &["name"])?.to_string();
        let labels = meta
            .get("labels")
            .and_then(Value::as_object)
            .map(|m| {
                m.iter()
                    .filter_map(|(k, v)| Some((k.clone(), v.as_str()?.to_string())))
                    .collect()
            })
            .unwrap_or_default();
        let owners = meta
            .get("ownerReferences")
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(|o| {
                        Some(OwnerRef {
                            kind: str_at(o, &["kind"])?.to_string(),
                            name: str_at(o, &["name"])?.to_string(),
                        })
                    })
                    .collect()
            })
            .unwrap_or_default();
        Some(Self {
            namespace: str_at(meta, &["namespace"]).map(String::from),
            created: str_at(meta, &["creationTimestamp"]).and_then(parse_time),
            deleting: meta.get("deletionTimestamp").is_some_and(|v| !v.is_null()),
            kind,
            name,
            labels,
            owners,
            body,
        })
    }

    /// Unique within one list: `namespace/name`.
    pub fn key(&self) -> String {
        format!("{}/{}", self.namespace.as_deref().unwrap_or(""), self.name)
    }

    pub fn yaml(&self) -> String {
        to_yaml(&self.body)
    }
}

/// B3: the children of `parent` among `candidates` (Pods or Jobs), sorted by name.
pub fn children<'a>(
    parent: &RawObject,
    candidates: &'a [Arc<RawObject>],
) -> Vec<&'a Arc<RawObject>> {
    let mut out: Vec<&Arc<RawObject>> = candidates
        .iter()
        .filter(|c| {
            c.namespace == parent.namespace && parent_names(&parent.kind, c).contains(&parent.name)
        })
        .collect();
    out.sort_by(|a, b| a.name.cmp(&b.name));
    out
}

/// Logs L14: the Job pod whose logs to show: a running one first, else the newest.
pub fn job_log_pod<'a>(job: &RawObject, pods: &'a [Arc<RawObject>]) -> Option<&'a Arc<RawObject>> {
    children(job, pods).into_iter().max_by_key(|p| {
        let running = str_at(&p.body, &["status", "phase"]) == Some("Running");
        (running, p.created)
    })
}

/// B3: children grouped by their parent's [`RawObject::key`], in one pass.
pub fn group_children(
    parent_kind: &str,
    candidates: &[Arc<RawObject>],
) -> HashMap<String, Vec<Arc<RawObject>>> {
    let mut out: HashMap<String, Vec<Arc<RawObject>>> = HashMap::new();
    for c in candidates {
        for p in parent_names(parent_kind, c) {
            let key = format!("{}/{p}", c.namespace.as_deref().unwrap_or(""));
            out.entry(key).or_default().push(c.clone());
        }
    }
    for v in out.values_mut() {
        v.sort_by(|a, b| a.name.cmp(&b.name));
    }
    out
}

/// B1: a Job that no CronJob started; the Jobs page lists only these.
pub fn is_standalone_job(job: &RawObject) -> bool {
    !job.owners.iter().any(|o| o.kind == "CronJob")
}

/// B15: labels that name a Node's pool, by provider.
const NODE_POOL_LABELS: [&str; 9] = [
    "cloud.google.com/gke-nodepool",
    "eks.amazonaws.com/nodegroup",
    "alpha.eksctl.io/nodegroup-name",
    "karpenter.sh/nodepool",
    "karpenter.sh/provisioner-name",
    "kubernetes.azure.com/agentpool",
    "agentpool",
    "doks.digitalocean.com/node-pool",
    "node-pool",
];

/// B15: the Node's pool, from the first known pool label it has.
pub fn node_pool(node: &RawObject) -> Option<&str> {
    NODE_POOL_LABELS
        .iter()
        .find_map(|k| node.labels.get(*k))
        .map(String::as_str)
        .filter(|v| !v.is_empty())
}

/// B3: whether a Service's `spec.selector` matches `pod`. No selector matches nothing.
pub fn selects(service: &RawObject, pod: &RawObject) -> bool {
    let Some(sel) = service
        .body
        .pointer("/spec/selector")
        .and_then(Value::as_object)
        .filter(|m| !m.is_empty())
    else {
        return false;
    };
    pod.namespace == service.namespace
        && sel.iter().all(|(k, v)| {
            v.as_str()
                .is_some_and(|v| pod.labels.get(k).map(String::as_str) == Some(v))
        })
}

/// B3: the Pods each Service selects, keyed by the Service's [`RawObject::key`].
pub fn group_selected(
    services: &[Arc<RawObject>],
    pods: &[Arc<RawObject>],
) -> HashMap<String, Vec<Arc<RawObject>>> {
    // Only Pods in a Service's own namespace can match, so large clusters stay fast.
    let mut by_ns: HashMap<Option<&str>, Vec<&Arc<RawObject>>> = HashMap::new();
    for p in pods {
        by_ns.entry(p.namespace.as_deref()).or_default().push(p);
    }
    let mut out = HashMap::new();
    for s in services {
        let Some(candidates) = by_ns.get(&s.namespace.as_deref()) else {
            continue;
        };
        let mut kids: Vec<Arc<RawObject>> = candidates
            .iter()
            .filter(|p| selects(s, p))
            .map(|p| Arc::clone(p))
            .collect();
        if !kids.is_empty() {
            kids.sort_by(|a, b| a.name.cmp(&b.name));
            out.insert(s.key(), kids);
        }
    }
    out
}

/// B11: the Deployment or StatefulSet that owns `pod`, as its type and key.
pub fn pod_workload(pod: &RawObject) -> Option<(ResType, String)> {
    let ns = pod.namespace.as_deref().unwrap_or("");
    [
        ("Deployment", ResType::deployments()),
        ("StatefulSet", ResType::stateful_sets()),
    ]
    .into_iter()
    .find_map(|(kind, res)| parent_name(kind, pod).map(|n| (res, format!("{ns}/{n}"))))
}

/// The names of `child`'s parents of kind `parent_kind`: one at most, except claims (V3).
fn parent_names(parent_kind: &str, child: &RawObject) -> Vec<String> {
    if parent_kind == "PersistentVolumeClaim" {
        return crate::volumes::claims_of(child);
    }
    parent_name(parent_kind, child).into_iter().collect()
}

fn parent_name(parent_kind: &str, child: &RawObject) -> Option<String> {
    match parent_kind {
        // Exact without listing ReplicaSets: the RS is named `<deployment>-<pod-template-hash>`.
        "Deployment" => {
            let hash = child.labels.get("pod-template-hash")?;
            child
                .owners
                .iter()
                .filter(|o| o.kind == "ReplicaSet")
                .find_map(|o| o.name.strip_suffix(&format!("-{hash}")))
                .map(String::from)
        }
        "StatefulSet" | "CronJob" | "Job" | "DaemonSet" => child
            .owners
            .iter()
            .find(|o| o.kind == parent_kind)
            .map(|o| o.name.clone()),
        _ => None,
    }
}

// ---------- status and summaries (B2, B6) ----------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Health {
    Good,
    Warn,
    Bad,
    Neutral,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Status {
    pub text: String,
    pub health: Health,
}

fn status(text: impl Into<String>, health: Health) -> Status {
    Status {
        text: text.into(),
        health,
    }
}

#[derive(Clone, Debug, Default)]
pub struct Section {
    pub title: String,
    pub rows: Vec<(String, String)>,
}

#[derive(Clone, Debug)]
pub struct Summary {
    pub status: Status,
    /// Short facts shown first.
    pub fields: Vec<(String, String)>,
    pub sections: Vec<Section>,
}

/// The one-line status for a list row.
pub fn row_status(o: &RawObject) -> Status {
    let b = &o.body;
    match o.kind.as_str() {
        "Pod" => pod_status(o).status,
        "Deployment" | "StatefulSet" => {
            let desired = int_at(b, &["spec", "replicas"]).unwrap_or(1);
            let ready = int_at(b, &["status", "readyReplicas"]).unwrap_or(0);
            let text = format!("{ready}/{desired} ready");
            let stuck = conditions(b).iter().any(|c| {
                c.kind == "Progressing" && c.reason.as_deref() == Some("ProgressDeadlineExceeded")
            });
            if desired == 0 {
                status("Scaled to 0", Health::Neutral)
            } else if stuck || ready == 0 {
                status(text, Health::Bad)
            } else if ready < desired {
                status(text, Health::Warn)
            } else {
                status(text, Health::Good)
            }
        }
        "DaemonSet" => {
            let desired = int_at(b, &["status", "desiredNumberScheduled"]).unwrap_or(0);
            let ready = int_at(b, &["status", "numberReady"]).unwrap_or(0);
            let text = format!("{ready}/{desired} ready");
            if desired == 0 {
                status("0 scheduled", Health::Neutral)
            } else if ready == 0 {
                status(text, Health::Bad)
            } else if ready < desired {
                status(text, Health::Warn)
            } else {
                status(text, Health::Good)
            }
        }
        "CronJob" => {
            let active = arr_len(b, &["status", "active"]);
            if bool_at(b, &["spec", "suspend"]) {
                status("Suspended", Health::Neutral)
            } else if active > 0 {
                status(format!("{active} running"), Health::Good)
            } else {
                status("Scheduled", Health::Neutral)
            }
        }
        "Job" => {
            let conds = conditions(b);
            let has = |k: &str| conds.iter().any(|c| c.kind == k && c.status == "True");
            if has("Complete") {
                status("Complete", Health::Good)
            } else if has("Failed") {
                status("Failed", Health::Bad)
            } else if int_at(b, &["status", "active"]).unwrap_or(0) > 0 {
                status("Running", Health::Warn)
            } else {
                status("Pending", Health::Neutral)
            }
        }
        "Node" => {
            let ready = conditions(b)
                .iter()
                .any(|c| c.kind == "Ready" && c.status == "True");
            let cordoned = bool_at(b, &["spec", "unschedulable"]);
            match (ready, cordoned) {
                (true, false) => status("Ready", Health::Good),
                (true, true) => status("Ready, SchedulingDisabled", Health::Warn),
                (false, _) => status("NotReady", Health::Bad),
            }
        }
        "Service" => status(
            str_at(b, &["spec", "type"]).unwrap_or("ClusterIP"),
            Health::Neutral,
        ),
        // V2.
        "PersistentVolumeClaim" => match str_at(b, &["status", "phase"]).unwrap_or("Pending") {
            "Bound" => status("Bound", Health::Good),
            "Lost" => status("Lost", Health::Bad),
            p => status(p, Health::Warn),
        },
        _ => match conditions(b).iter().find(|c| c.kind == "Ready") {
            Some(c) if c.status == "True" => status("Ready", Health::Good),
            Some(c) => status(
                c.reason.clone().unwrap_or_else(|| "Not ready".into()),
                Health::Bad,
            ),
            None => status("", Health::Neutral),
        },
    }
}

pub struct PodStatus {
    pub status: Status,
    pub ready: String,
    pub restarts: i64,
}

/// kubectl's STATUS column: the most telling container reason, else the phase.
pub fn pod_status(o: &RawObject) -> PodStatus {
    let b = &o.body;
    let phase = str_at(b, &["status", "phase"]).unwrap_or("Pending");
    let mut reason = str_at(b, &["status", "reason"])
        .unwrap_or(phase)
        .to_string();
    let statuses = arr_at(b, &["status", "containerStatuses"]);
    let total = arr_len(b, &["spec", "containers"]).max(statuses.len());
    let ready = statuses
        .iter()
        .filter(|c| c.get("ready").and_then(Value::as_bool) == Some(true))
        .count();
    let restarts = statuses
        .iter()
        .filter_map(|c| c.get("restartCount").and_then(Value::as_i64))
        .sum();

    let mut initializing = false;
    let inits = arr_at(b, &["status", "initContainerStatuses"]);
    for (i, c) in inits.iter().enumerate() {
        if let Some(t) = c.pointer("/state/terminated") {
            if int_at(t, &["exitCode"]).unwrap_or(0) == 0 {
                continue;
            }
            reason = match str_at(t, &["reason"]) {
                Some(r) => format!("Init:{r}"),
                None => format!("Init:ExitCode:{}", int_at(t, &["exitCode"]).unwrap_or(0)),
            };
        } else if let Some(r) = c
            .pointer("/state/waiting/reason")
            .and_then(Value::as_str)
            .filter(|r| *r != "PodInitializing")
        {
            reason = format!("Init:{r}");
        } else {
            reason = format!("Init:{i}/{}", inits.len());
        }
        initializing = true;
        break;
    }

    if !initializing {
        for c in statuses.iter().rev() {
            if let Some(r) = c.pointer("/state/waiting/reason").and_then(Value::as_str) {
                reason = r.to_string();
            } else if let Some(t) = c.pointer("/state/terminated") {
                reason = match str_at(t, &["reason"]) {
                    Some(r) => r.to_string(),
                    None => match int_at(t, &["signal"]).filter(|s| *s != 0) {
                        Some(s) => format!("Signal:{s}"),
                        None => format!("ExitCode:{}", int_at(t, &["exitCode"]).unwrap_or(0)),
                    },
                };
            }
        }
    }
    if o.deleting && reason != "NodeLost" {
        reason = "Terminating".into();
    }

    let health = match reason.as_str() {
        "Running" if ready == total => Health::Good,
        "Succeeded" | "Completed" => Health::Neutral,
        "Running" | "Pending" | "ContainerCreating" | "PodInitializing" | "Terminating" => {
            Health::Warn
        }
        r if r.starts_with("Init:") && r[5..].contains('/') => Health::Warn,
        _ => Health::Bad,
    };
    PodStatus {
        status: status(reason, health),
        ready: format!("{ready}/{total}"),
        restarts,
    }
}

struct Condition {
    kind: String,
    status: String,
    reason: Option<String>,
    message: Option<String>,
    last_transition: Option<i64>,
}

fn conditions(b: &Value) -> Vec<Condition> {
    arr_at(b, &["status", "conditions"])
        .iter()
        .filter_map(|c| {
            Some(Condition {
                kind: str_at(c, &["type"])?.to_string(),
                status: str_at(c, &["status"]).unwrap_or("Unknown").to_string(),
                reason: str_at(c, &["reason"]).map(String::from),
                message: str_at(c, &["message"]).map(String::from),
                last_transition: str_at(c, &["lastTransitionTime"]).and_then(parse_time),
            })
        })
        .collect()
}

fn conditions_section(b: &Value) -> Option<Section> {
    let rows: Vec<(String, String)> = conditions(b)
        .into_iter()
        .map(|c| {
            let mut v = c.status;
            for extra in [c.reason, c.message].into_iter().flatten() {
                v.push_str(" · ");
                v.push_str(&extra);
            }
            (c.kind, v)
        })
        .collect();
    (!rows.is_empty()).then(|| Section {
        title: "Conditions".into(),
        rows,
    })
}

fn containers_section(title: &str, pod_spec: Option<&Value>) -> Option<Section> {
    let rows: Vec<(String, String)> = pod_spec
        .and_then(|s| s.get("containers"))
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|c| {
            Some((
                str_at(c, &["name"])?.to_string(),
                str_at(c, &["image"]).unwrap_or("").to_string(),
            ))
        })
        .collect();
    (!rows.is_empty()).then(|| Section {
        title: title.into(),
        rows,
    })
}

fn map_section(title: &str, map: Option<&Value>) -> Option<Section> {
    let rows: Vec<(String, String)> = map
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
        .map(|(k, v)| {
            (
                k.clone(),
                v.as_str()
                    .map(String::from)
                    .unwrap_or_else(|| v.to_string()),
            )
        })
        .collect();
    (!rows.is_empty()).then(|| Section {
        title: title.into(),
        rows,
    })
}

/// B6: the Summary tab.
pub fn summary(o: &RawObject, now: i64) -> Summary {
    let b = &o.body;
    let mut fields: Vec<(String, String)> = Vec::new();
    let mut sections: Vec<Section> = Vec::new();
    let mut field = |k: &str, v: Option<String>| {
        if let Some(v) = v.filter(|v| !v.is_empty()) {
            fields.push((k.to_string(), v));
        }
    };
    let s = |p: &[&str]| str_at(b, p).map(String::from);

    match o.kind.as_str() {
        "Pod" => {
            let ps = pod_status(o);
            field("Ready", Some(ps.ready));
            field("Restarts", Some(ps.restarts.to_string()));
            field("Node", s(&["spec", "nodeName"]));
            field("Pod IP", s(&["status", "podIP"]));
            field("QoS", s(&["status", "qosClass"]));
            let statuses = arr_at(b, &["status", "containerStatuses"]);
            let rows: Vec<(String, String)> = arr_at(b, &["spec", "containers"])
                .iter()
                .filter_map(|c| {
                    let name = str_at(c, &["name"])?;
                    let st = statuses.iter().find(|x| str_at(x, &["name"]) == Some(name));
                    let mut parts = vec![str_at(c, &["image"]).unwrap_or("").to_string()];
                    if let Some(st) = st {
                        let state = st
                            .get("state")
                            .and_then(Value::as_object)
                            .and_then(|m| m.iter().next())
                            .map(|(k, v)| match str_at(v, &["reason"]) {
                                Some(r) => format!("{k} ({r})"),
                                None => k.clone(),
                            });
                        parts.extend(state);
                        let ready = st.get("ready").and_then(Value::as_bool) == Some(true);
                        parts.push(if ready { "ready" } else { "not ready" }.into());
                        let n = int_at(st, &["restartCount"]).unwrap_or(0);
                        if n > 0 {
                            parts.push(format!("{n} restarts"));
                        }
                        if let Some(r) = st
                            .pointer("/lastState/terminated/reason")
                            .and_then(Value::as_str)
                        {
                            parts.push(format!("last: {r}"));
                        }
                    }
                    Some((name.to_string(), parts.join(" · ")))
                })
                .collect();
            if !rows.is_empty() {
                sections.push(Section {
                    title: "Containers".into(),
                    rows,
                });
            }
        }
        "Deployment" | "StatefulSet" => {
            let desired = int_at(b, &["spec", "replicas"]).unwrap_or(1);
            let n = |p: &str| int_at(b, &["status", p]).unwrap_or(0);
            field("Replicas", Some(format!("{desired} desired")));
            field(
                "Status",
                Some(format!(
                    "{} ready · {} updated · {} available",
                    n("readyReplicas"),
                    n("updatedReplicas"),
                    n("availableReplicas")
                )),
            );
            field("Strategy", s(&["spec", "strategy", "type"]));
            field("Update strategy", s(&["spec", "updateStrategy", "type"]));
            field("Service", s(&["spec", "serviceName"]));
            field(
                "Selector",
                b.pointer("/spec/selector/matchLabels").map(join_map),
            );
            sections.extend(containers_section(
                "Images",
                b.pointer("/spec/template/spec"),
            ));
        }
        "CronJob" => {
            field("Schedule", s(&["spec", "schedule"]));
            field("Time zone", s(&["spec", "timeZone"]));
            field(
                "Suspended",
                Some(
                    if bool_at(b, &["spec", "suspend"]) {
                        "Yes"
                    } else {
                        "No"
                    }
                    .into(),
                ),
            );
            field(
                "Last run",
                s(&["status", "lastScheduleTime"])
                    .and_then(|t| parse_time(&t))
                    .map(|t| format!("{} ago", age(t, now))),
            );
            field(
                "Active jobs",
                Some(arr_len(b, &["status", "active"]).to_string()),
            );
            sections.extend(containers_section(
                "Images",
                b.pointer("/spec/jobTemplate/spec/template/spec"),
            ));
        }
        "Job" => {
            let n = |p: &str| int_at(b, &["status", p]).unwrap_or(0);
            let completions = int_at(b, &["spec", "completions"]).unwrap_or(1);
            field(
                "Succeeded",
                Some(format!("{}/{completions}", n("succeeded"))),
            );
            field("Failed", Some(n("failed").to_string()));
            field("Active", Some(n("active").to_string()));
            let at = |p: &str| {
                s(&["status", p])
                    .and_then(|t| parse_time(&t))
                    .map(|t| format!("{} ago", age(t, now)))
            };
            field("Started", at("startTime"));
            field("Finished", at("completionTime"));
            field("Duration", job_duration(o, now).map(|d| d.label()));
            sections.extend(containers_section(
                "Images",
                b.pointer("/spec/template/spec"),
            ));
        }
        "Node" => {
            let roles: Vec<&str> = o
                .labels
                .keys()
                .filter_map(|k| k.strip_prefix("node-role.kubernetes.io/"))
                .collect();
            field("Roles", Some(roles.join(", ")));
            field("Pool", node_pool(o).map(String::from));
            let info = |k: &str| s(&["status", "nodeInfo", k]);
            field("Version", info("kubeletVersion"));
            let addresses: Vec<String> = arr_at(b, &["status", "addresses"])
                .iter()
                .filter_map(|a| {
                    Some(format!(
                        "{} ({})",
                        str_at(a, &["address"])?,
                        str_at(a, &["type"])?
                    ))
                })
                .collect();
            field("Addresses", Some(addresses.join(", ")));
            field("OS", info("osImage"));
            field("Kernel", info("kernelVersion"));
            field("Runtime", info("containerRuntimeVersion"));
            let res = |k: &str| {
                // B15: memory in readable binary units (16393844Ki → 15.6 GiB).
                let readable = |q: String| match k {
                    "memory" => crate::usage::mem_bytes(&q).map_or(q, crate::usage::fmt_mem),
                    _ => q,
                };
                let cap = |r: &str| {
                    s(&["status", "capacity", r])
                        .map(readable)
                        .unwrap_or_default()
                };
                let alloc = |r: &str| {
                    s(&["status", "allocatable", r])
                        .map(readable)
                        .unwrap_or_default()
                };
                (!cap(k).is_empty())
                    .then(|| format!("{} capacity · {} allocatable", cap(k), alloc(k)))
            };
            field("CPU", res("cpu"));
            field("Memory", res("memory"));
            field("Pods", res("pods"));
            let taints: Vec<(String, String)> = arr_at(b, &["spec", "taints"])
                .iter()
                .filter_map(|t| {
                    let key = str_at(t, &["key"])?;
                    let v = str_at(t, &["value"]).unwrap_or("");
                    Some((
                        key.to_string(),
                        format!("{v}:{}", str_at(t, &["effect"]).unwrap_or("")),
                    ))
                })
                .collect();
            if !taints.is_empty() {
                sections.push(Section {
                    title: "Taints".into(),
                    rows: taints,
                });
            }
        }
        "Service" => {
            field("Type", s(&["spec", "type"]));
            field("Cluster IP", s(&["spec", "clusterIP"]));
            let external: Vec<String> = arr_at(b, &["status", "loadBalancer", "ingress"])
                .iter()
                .filter_map(|i| str_at(i, &["ip"]).or_else(|| str_at(i, &["hostname"])))
                .map(String::from)
                .chain(
                    arr_at(b, &["spec", "externalIPs"])
                        .iter()
                        .filter_map(|v| v.as_str().map(String::from)),
                )
                .collect();
            field("External", Some(external.join(", ")));
            field("External name", s(&["spec", "externalName"]));
            field("Selector", b.pointer("/spec/selector").map(join_map));
            let ports: Vec<(String, String)> = arr_at(b, &["spec", "ports"])
                .iter()
                .map(|p| {
                    let port = int_at(p, &["port"]).unwrap_or(0);
                    let proto = str_at(p, &["protocol"]).unwrap_or("TCP");
                    let target = p
                        .get("targetPort")
                        .map(|v| {
                            v.as_str()
                                .map(String::from)
                                .unwrap_or_else(|| v.to_string())
                        })
                        .unwrap_or_else(|| port.to_string());
                    let mut v = format!("{port}/{proto} → {target}");
                    if let Some(np) = int_at(p, &["nodePort"]) {
                        v.push_str(&format!(" · node port {np}"));
                    }
                    (str_at(p, &["name"]).unwrap_or("").to_string(), v)
                })
                .collect();
            if !ports.is_empty() {
                sections.push(Section {
                    title: "Ports".into(),
                    rows: ports,
                });
            }
        }
        // V5: the Disk section is added by the app, which holds the kubelet stats.
        "PersistentVolumeClaim" => {
            field("Capacity", s(&["status", "capacity", "storage"]));
            field(
                "Requested",
                s(&["spec", "resources", "requests", "storage"]),
            );
            let modes: Vec<&str> = arr_at(b, &["spec", "accessModes"])
                .iter()
                .filter_map(Value::as_str)
                .collect();
            field("Access modes", Some(modes.join(", ")));
            field("Storage class", s(&["spec", "storageClassName"]));
            field("Volume mode", s(&["spec", "volumeMode"]));
            field("Volume", s(&["spec", "volumeName"]));
        }
        _ => {
            field("API version", s(&["apiVersion"]));
        }
    }

    field("Namespace", o.namespace.clone());
    field("Age", o.created.map(|c| age(c, now)));
    field(
        "Owner",
        Some(
            o.owners
                .iter()
                .map(|w| format!("{} {}", w.kind, w.name))
                .collect::<Vec<_>>()
                .join(", "),
        ),
    );
    sections.extend(conditions_section(b));
    sections.extend(map_section("Labels", b.pointer("/metadata/labels")));

    Summary {
        status: row_status(o),
        fields,
        sections,
    }
}

/// B10: how long a Job ran, or has run so far.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct JobDuration {
    pub secs: i64,
    pub running: bool,
}

impl JobDuration {
    pub fn label(self) -> String {
        if self.running {
            format!("{} (running)", duration(self.secs))
        } else {
            duration(self.secs)
        }
    }

    /// For a list row, beside the age: worded so the two can't be confused.
    pub fn row_label(self) -> String {
        let verb = if self.running { "running" } else { "took" };
        format!("{verb} {}", duration(self.secs))
    }
}

/// B10: start to completion, or to the Failed condition; else start to now while active.
pub fn job_duration(o: &RawObject, now: i64) -> Option<JobDuration> {
    let b = &o.body;
    let start = str_at(b, &["status", "startTime"]).and_then(parse_time)?;
    let failed_at = conditions(b)
        .into_iter()
        .find(|c| c.kind == "Failed" && c.status == "True")
        .and_then(|c| c.last_transition);
    let end = str_at(b, &["status", "completionTime"])
        .and_then(parse_time)
        .or(failed_at);
    match end {
        Some(end) => Some(JobDuration {
            secs: end - start,
            running: false,
        }),
        // Not finished and nothing running (suspended): no duration to show.
        None => (int_at(b, &["status", "active"]).unwrap_or(0) > 0).then_some(JobDuration {
            secs: now - start,
            running: true,
        }),
    }
}

// ---------- YAML ----------

/// The object as YAML (B6). Keys come out sorted, so `apiVersion`, `kind`, `metadata` lead.
pub fn to_yaml(v: &Value) -> String {
    serde_saphyr::to_string(v).unwrap_or_else(|e| format!("# could not render YAML: {e}\n"))
}

// ---------- JSON helpers ----------

fn at<'a>(v: &'a Value, path: &[&str]) -> Option<&'a Value> {
    path.iter().try_fold(v, |v, k| v.get(k))
}

fn str_at<'a>(v: &'a Value, path: &[&str]) -> Option<&'a str> {
    at(v, path)?.as_str()
}

fn int_at(v: &Value, path: &[&str]) -> Option<i64> {
    at(v, path)?.as_i64()
}

fn bool_at(v: &Value, path: &[&str]) -> bool {
    at(v, path).and_then(Value::as_bool).unwrap_or(false)
}

fn arr_at<'a>(v: &'a Value, path: &[&str]) -> &'a [Value] {
    at(v, path)
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[])
}

fn arr_len(v: &Value, path: &[&str]) -> usize {
    arr_at(v, path).len()
}

fn join_map(v: &Value) -> String {
    v.as_object()
        .map(|m| {
            m.iter()
                .map(|(k, v)| format!("{k}={}", v.as_str().unwrap_or("")))
                .collect::<Vec<_>>()
                .join(", ")
        })
        .unwrap_or_default()
}

/// RFC 3339 in UTC (`2026-11-02T10:00:00Z`, optional fraction) to Unix seconds.
pub fn parse_time(s: &str) -> Option<i64> {
    let b = s.as_bytes();
    if b.len() < 20 || b[4] != b'-' || b[7] != b'-' || b[10] != b'T' || !s.ends_with('Z') {
        return None;
    }
    let n = |r: std::ops::Range<usize>| s.get(r)?.parse::<i64>().ok();
    let (y, m, d) = (n(0..4)?, n(5..7)?, n(8..10)?);
    let (hh, mm, ss) = (n(11..13)?, n(14..16)?, n(17..19)?);
    // Days from civil (Howard Hinnant).
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * ((m + 9) % 12) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    Some(days * 86_400 + hh * 3600 + mm * 60 + ss)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_some_kinds_edit_as_yaml() {
        let yes: Vec<String> = ResType::builtin_catalog()
            .into_iter()
            .chain([
                ResType::deployments(),
                ResType::stateful_sets(),
                ResType::cron_jobs(),
                ResType::services(),
                ResType::config_maps(),
                ResType::jobs(),
                ResType::pods(),
                ResType::daemon_sets(),
            ])
            .filter(|r| r.yaml_editable())
            .map(|r| r.kind)
            .collect::<std::collections::BTreeSet<_>>()
            .into_iter()
            .collect();
        assert_eq!(
            yes,
            [
                "CronJob",
                "Deployment",
                "HorizontalPodAutoscaler",
                "Service",
                "StatefulSet"
            ]
        );
    }
    use serde_json::json;

    fn obj(v: Value, kind: &str) -> RawObject {
        RawObject::from_json(v, kind, "v1").unwrap()
    }

    #[test]
    fn secrets_are_refused() {
        assert!(
            RawObject::from_json(json!({"kind":"Secret","metadata":{"name":"x"}}), "x", "v1")
                .is_none()
        );
        assert!(RawObject::from_json(json!({"metadata":{"name":"x"}}), "Secret", "v1").is_none());
        assert!(ResType::builtin("", "v1", "Secret", "secrets", true).is_secret());
        assert!(!ResType::pods().is_secret());
    }

    #[test]
    fn builtin_catalog_is_unique_and_secret_free() {
        let v = ResType::builtin_catalog();
        assert!(v.iter().all(|r| !r.is_secret()));
        let mut kinds: Vec<_> = v.iter().map(|r| (&r.group, &r.kind)).collect();
        let n = kinds.len();
        kinds.dedup();
        assert_eq!(kinds.len(), n);
        // Kinds with their own page (B1) aren't repeated.
        for r in [ResType::jobs(), ResType::deployments(), ResType::pvcs()] {
            assert!(!r.is_builtin_catalog());
        }
        assert!(v.iter().any(|r| r.kind == "DaemonSet"));
    }

    #[test]
    fn standalone_jobs_and_owned_pods() {
        let owned = |kind: &str, name: &str| {
            json!({"metadata":{"name":"x","namespace":"ns",
                "ownerReferences":[{"kind":kind,"name":name}]}})
        };
        let from_cron = obj(owned("CronJob", "nightly"), "Job");
        let manual = obj(
            json!({"metadata":{"name":"migrate","namespace":"ns"}}),
            "Job",
        );
        assert!(!is_standalone_job(&from_cron));
        assert!(is_standalone_job(&manual));

        let pod = Arc::new(obj(owned("Job", "migrate"), "Pod"));
        assert!(group_children("Job", std::slice::from_ref(&pod)).contains_key("ns/migrate"));
        let pod = Arc::new(obj(owned("DaemonSet", "agent"), "Pod"));
        assert!(group_children("DaemonSet", &[pod]).contains_key("ns/agent"));
        assert_eq!(ResType::jobs().child(), Some(ResType::pods()));
    }

    #[test]
    fn node_pool_and_readable_memory() {
        let n = obj(
            json!({"metadata":{"name":"n1","labels":{"cloud.google.com/gke-nodepool":"default-pool"}},
                "status":{"capacity":{"memory":"16393844Ki"},"allocatable":{"memory":"14Gi"}}}),
            "Node",
        );
        assert_eq!(node_pool(&n), Some("default-pool"));
        let bare = obj(json!({"metadata":{"name":"n2"}}), "Node");
        assert_eq!(node_pool(&bare), None);
        let sum = summary(&n, 0);
        let mem = sum
            .fields
            .iter()
            .find(|(k, _)| k == "Memory")
            .map(|(_, v)| v.as_str());
        assert_eq!(mem, Some("15.6 GiB capacity · 14.0 GiB allocatable"));
    }

    #[test]
    fn managed_fields_are_dropped() {
        let o = obj(
            json!({"metadata":{"name":"a","managedFields":[{"manager":"x"}]}}),
            "Pod",
        );
        assert!(o.body.pointer("/metadata/managedFields").is_none());
        let y = o.yaml();
        assert!(!y.contains("managedFields"));
        assert!(y.starts_with("apiVersion: v1\nkind: Pod\nmetadata:"), "{y}");
    }

    #[test]
    fn time_parses() {
        assert_eq!(parse_time("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(parse_time("2026-11-02T10:00:00Z"), Some(1_793_613_600));
        assert_eq!(parse_time("2026-11-02T10:00:00.123Z"), Some(1_793_613_600));
        assert_eq!(parse_time("nope"), None);
    }

    fn pod(name: &str, owner: (&str, &str), hash: Option<&str>) -> Arc<RawObject> {
        let mut labels = serde_json::Map::new();
        if let Some(h) = hash {
            labels.insert("pod-template-hash".into(), json!(h));
        }
        Arc::new(obj(
            json!({"metadata":{"name":name,"namespace":"ns","labels":labels,
                "ownerReferences":[{"kind":owner.0,"name":owner.1}]}}),
            "Pod",
        ))
    }

    #[test]
    fn job_logs_prefer_running_then_newest() {
        let job = obj(json!({"metadata":{"name":"j","namespace":"ns"}}), "Job");
        let mk = |name: &str, phase: &str, created: &str| {
            Arc::new(obj(
                json!({"metadata":{"name":name,"namespace":"ns","creationTimestamp":created,
                    "ownerReferences":[{"kind":"Job","name":"j"}]},"status":{"phase":phase}}),
                "Pod",
            ))
        };
        let mut pods = vec![
            mk("old-failed", "Failed", "2026-12-01T00:00:00Z"),
            mk("new-failed", "Failed", "2026-12-03T00:00:00Z"),
        ];
        assert_eq!(job_log_pod(&job, &pods).unwrap().name, "new-failed");
        pods.push(mk("running", "Running", "2026-12-02T00:00:00Z"));
        assert_eq!(job_log_pod(&job, &pods).unwrap().name, "running");
        assert!(job_log_pod(&job, &pods[..0]).is_none());
    }

    #[test]
    fn deployment_children_match_replicaset_exactly() {
        let dep = obj(
            json!({"metadata":{"name":"api","namespace":"ns"}}),
            "Deployment",
        );
        let pods = vec![
            pod("api-7f9-a", ("ReplicaSet", "api-7f9"), Some("7f9")),
            // Another deployment named `api-v2` whose RS starts with `api-`.
            pod("api-v2-55-b", ("ReplicaSet", "api-v2-55"), Some("55")),
            pod("api-0", ("StatefulSet", "api"), None),
        ];
        let kids: Vec<&str> = children(&dep, &pods)
            .iter()
            .map(|p| p.name.as_str())
            .collect();
        assert_eq!(kids, ["api-7f9-a"]);

        let sts = obj(
            json!({"metadata":{"name":"api","namespace":"ns"}}),
            "StatefulSet",
        );
        let kids: Vec<&str> = children(&sts, &pods)
            .iter()
            .map(|p| p.name.as_str())
            .collect();
        assert_eq!(kids, ["api-0"]);

        let grouped = group_children("Deployment", &pods);
        assert_eq!(grouped["ns/api"].len(), 1);
        assert_eq!(grouped["ns/api-v2"][0].name, "api-v2-55-b");
    }

    #[test]
    fn services_select_pods_by_labels() {
        let svc = |sel: Value| {
            Arc::new(obj(
                json!({"metadata":{"name":"web","namespace":"ns"},"spec":{"selector":sel}}),
                "Service",
            ))
        };
        let labelled = |name: &str, ns: &str, app: &str| {
            Arc::new(obj(
                json!({"metadata":{"name":name,"namespace":ns,"labels":{"app":app,"tier":"fe"}}}),
                "Pod",
            ))
        };
        let pods = vec![
            labelled("web-b", "ns", "web"),
            labelled("web-a", "ns", "web"),
            labelled("api-a", "ns", "api"),
            labelled("web-x", "other", "web"),
        ];
        let other = Arc::new(obj(
            json!({"metadata":{"name":"web","namespace":"other"},"spec":{"selector":{"app":"web"}}}),
            "Service",
        ));
        let grouped = group_selected(&[svc(json!({"app":"web"})), other], &pods);
        let names: Vec<&str> = grouped["other/web"]
            .iter()
            .map(|p| p.name.as_str())
            .collect();
        assert_eq!(names, ["web-x"]);
        let names: Vec<&str> = grouped["ns/web"].iter().map(|p| p.name.as_str()).collect();
        assert_eq!(names, ["web-a", "web-b"]);
        assert!(!selects(&svc(json!({"app":"web","tier":"be"})), &pods[0]));
        assert!(group_selected(&[svc(json!({}))], &pods).is_empty());
        assert!(group_selected(&[svc(Value::Null)], &pods).is_empty());
    }

    #[test]
    fn pods_name_their_workload() {
        let p = pod("api-7f9-a", ("ReplicaSet", "api-7f9"), Some("7f9"));
        assert_eq!(
            pod_workload(&p),
            Some((ResType::deployments(), "ns/api".into()))
        );
        let p = pod("db-0", ("StatefulSet", "db"), None);
        assert_eq!(
            pod_workload(&p),
            Some((ResType::stateful_sets(), "ns/db".into()))
        );
        let p = pod("job-x", ("Job", "job"), None);
        assert_eq!(pod_workload(&p), None);
    }

    fn pod_with(status: Value) -> RawObject {
        obj(
            json!({"metadata":{"name":"p"},"spec":{"containers":[{"name":"c"}]},"status":status}),
            "Pod",
        )
    }

    #[test]
    fn pod_status_like_kubectl() {
        let s = pod_status(&pod_with(json!({"phase":"Running","containerStatuses":[
            {"name":"c","ready":true,"restartCount":0,"state":{"running":{}}}]})));
        assert_eq!(
            (s.status.text.as_str(), s.status.health),
            ("Running", Health::Good)
        );
        assert_eq!(s.ready, "1/1");

        let s = pod_status(&pod_with(json!({"phase":"Running","containerStatuses":[
            {"name":"c","ready":false,"restartCount":7,
             "state":{"waiting":{"reason":"CrashLoopBackOff"}},
             "lastState":{"terminated":{"reason":"OOMKilled"}}}]})));
        assert_eq!(
            (s.status.text.as_str(), s.status.health),
            ("CrashLoopBackOff", Health::Bad)
        );
        assert_eq!(s.restarts, 7);

        let s = pod_status(&pod_with(json!({"phase":"Succeeded","containerStatuses":[
            {"name":"c","ready":false,"state":{"terminated":{"reason":"Completed","exitCode":0}}}]})));
        assert_eq!(
            (s.status.text.as_str(), s.status.health),
            ("Completed", Health::Neutral)
        );

        let s = pod_status(&pod_with(
            json!({"phase":"Pending","initContainerStatuses":[
            {"name":"i","state":{"waiting":{"reason":"PodInitializing"}}}]}),
        ));
        assert_eq!(s.status.text, "Init:0/1");

        let mut p = pod_with(json!({"phase":"Running"}));
        p.deleting = true;
        assert_eq!(pod_status(&p).status.text, "Terminating");
    }

    #[test]
    fn workload_status() {
        let d = |spec: Value, st: Value| {
            row_status(&obj(
                json!({"metadata":{"name":"d"},"spec":spec,"status":st}),
                "Deployment",
            ))
        };
        assert_eq!(
            d(json!({"replicas":2}), json!({"readyReplicas":2})).health,
            Health::Good
        );
        assert_eq!(
            d(json!({"replicas":2}), json!({"readyReplicas":1})).health,
            Health::Warn
        );
        assert_eq!(d(json!({"replicas":2}), json!({})).health, Health::Bad);
        assert_eq!(d(json!({"replicas":0}), json!({})).text, "Scaled to 0");
    }

    #[test]
    fn job_durations() {
        let job = |status: Value| obj(json!({"metadata": {"name": "j"}, "status": status}), "Job");
        let t0 = parse_time("2026-01-01T00:00:00Z").unwrap();
        let done = job(json!({"startTime": "2026-01-01T00:00:00Z",
            "completionTime": "2026-01-01T00:02:10Z"}));
        assert_eq!(job_duration(&done, t0 + 999).unwrap().label(), "2m 10s");
        assert_eq!(
            job_duration(&done, t0 + 999).unwrap().row_label(),
            "took 2m 10s"
        );
        let failed = job(json!({"startTime": "2026-01-01T00:00:00Z", "conditions": [
            {"type": "Failed", "status": "True", "lastTransitionTime": "2026-01-01T00:00:45Z"}]}));
        assert_eq!(job_duration(&failed, t0 + 999).unwrap().label(), "45s");
        let running = job(json!({"startTime": "2026-01-01T00:00:00Z", "active": 1}));
        assert_eq!(
            job_duration(&running, t0 + 65).unwrap().label(),
            "1m 5s (running)"
        );
        assert_eq!(
            job_duration(&running, t0 + 65).unwrap().row_label(),
            "running 1m 5s"
        );
        let suspended = job(json!({"startTime": "2026-01-01T00:00:00Z"}));
        assert_eq!(job_duration(&suspended, t0 + 65), None);
        assert_eq!(job_duration(&job(json!({})), t0), None);
    }

    #[test]
    fn crd_type() {
        let t = ResType::from_crd(&json!({"spec":{"group":"example.com","scope":"Namespaced",
            "names":{"kind":"Widget","plural":"widgets"},
            "versions":[{"name":"v1beta1","served":true,"storage":false},
                        {"name":"v1","served":true,"storage":true}]}}))
        .unwrap();
        assert_eq!((t.version.as_str(), t.namespaced), ("v1", true));
        assert_eq!(t.api_version(), "example.com/v1");
    }

    #[test]
    fn yaml_quotes_ambiguous_strings() {
        let y = to_yaml(&json!({
            "a": "true", "b": "no", "c": "1.0", "d": "0x1", "e": "~", "f": "",
            "g": "k: v", "h": "x # y", "i": " pad", "j": "line1\nline2", "k": {}, "l": [],
            "m": 3, "n": true, "o": null
        }));
        let want = r#"a: "true"
b: "no"
c: "1.0"
d: "0x1"
e: "~"
f: ""
g: "k: v"
h: "x # y"
i: " pad"
j: |-
  line1
  line2
k: {}
l: []
m: 3
"n": true
o: null
"#;
        assert_eq!(y, want);
    }
}
