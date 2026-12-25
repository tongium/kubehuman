//! Rollout status for [rollout-watch](../../../intent/rollout-watch/spec.md) RW3, worded
//! like `kubectl rollout status`. UI-free and I/O-free.

use serde_json::Value;

use crate::browse::RawObject;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Progress {
    Waiting(String),
    Failed(String),
    Done(String),
}

impl Progress {
    pub fn finished(&self) -> bool {
        !matches!(self, Progress::Waiting(_))
    }
}

fn int(v: &Value, pointer: &str) -> Option<i64> {
    v.pointer(pointer).and_then(Value::as_i64)
}

fn text<'a>(v: &'a Value, pointer: &str) -> Option<&'a str> {
    v.pointer(pointer).and_then(Value::as_str)
}

/// RW3: a Deployment's or StatefulSet's rollout, from its latest read.
pub fn progress(o: &RawObject) -> Progress {
    let b = &o.body;
    let generation = int(b, "/metadata/generation").unwrap_or(0);
    let observed = int(b, "/status/observedGeneration").unwrap_or(0);
    let desired = int(b, "/spec/replicas").unwrap_or(1);
    let status = |f: &str| int(b, &format!("/status/{f}")).unwrap_or(0);
    let waiting = |s: String| Progress::Waiting(s);
    match o.kind.as_str() {
        "Deployment" => {
            if observed < generation {
                return waiting("Waiting for the new spec to be observed".into());
            }
            let deadline = b
                .pointer("/status/conditions")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .any(|c| {
                    text(c, "/type") == Some("Progressing")
                        && text(c, "/reason") == Some("ProgressDeadlineExceeded")
                });
            if deadline {
                return Progress::Failed("Exceeded its progress deadline".into());
            }
            let updated = status("updatedReplicas");
            if updated < desired {
                return waiting(format!("{updated} of {desired} new pods updated"));
            }
            let old = status("replicas") - updated;
            if old > 0 {
                return waiting(format!(
                    "{old} old {} pending termination",
                    if old == 1 { "pod" } else { "pods" }
                ));
            }
            let available = status("availableReplicas");
            if available < updated {
                return waiting(format!("{available} of {updated} new pods available"));
            }
            Progress::Done(format!(
                "Rolled out: {available} of {desired} pods available"
            ))
        }
        "StatefulSet" => {
            if text(b, "/spec/updateStrategy/type") == Some("OnDelete") {
                return Progress::Failed("OnDelete strategy: pods roll only when deleted".into());
            }
            if observed == 0 || observed < generation {
                return waiting("Waiting for the new spec to be observed".into());
            }
            let ready = status("readyReplicas");
            if ready < desired {
                return waiting(format!("{ready} of {desired} pods ready"));
            }
            let partition = int(b, "/spec/updateStrategy/rollingUpdate/partition").unwrap_or(0);
            if partition > 0 {
                let want = (desired - partition).max(0);
                let updated = status("updatedReplicas");
                if updated < want {
                    return waiting(format!("Partitioned: {updated} of {want} new pods updated"));
                }
                return Progress::Done(format!("Partitioned roll out done: {want} new pods"));
            }
            let (update, current) = (
                text(b, "/status/updateRevision"),
                text(b, "/status/currentRevision"),
            );
            if update != current {
                let updated = status("updatedReplicas");
                return waiting(format!("{updated} of {desired} pods at the new revision"));
            }
            Progress::Done(format!("Rolled out: {ready} of {desired} pods ready"))
        }
        k => Progress::Failed(format!("{k} rollouts can't be watched")),
    }
}

/// RW2: `spec.selector` as a label selector string. `None` when it has none.
pub fn selector(o: &RawObject) -> Option<String> {
    let sel = o.body.pointer("/spec/selector")?;
    let mut parts: Vec<String> = sel
        .get("matchLabels")
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
        .filter_map(|(k, v)| Some(format!("{k}={}", v.as_str()?)))
        .collect();
    for e in sel
        .get("matchExpressions")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let key = text(e, "/key")?;
        let values: Vec<&str> = e
            .get("values")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .collect();
        parts.push(match text(e, "/operator")? {
            "In" => format!("{key} in ({})", values.join(",")),
            "NotIn" => format!("{key} notin ({})", values.join(",")),
            "Exists" => key.to_string(),
            "DoesNotExist" => format!("!{key}"),
            _ => return None,
        });
    }
    (!parts.is_empty()).then(|| parts.join(","))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn obj(kind: &str, body: Value) -> RawObject {
        let mut body = body;
        body["metadata"]["name"] = json!("web");
        RawObject::from_json(body, kind, "apps/v1").unwrap()
    }

    fn deploy(generation: i64, status: Value) -> RawObject {
        obj(
            "Deployment",
            json!({"metadata": {"generation": generation}, "spec": {"replicas": 3}, "status": status}),
        )
    }

    #[test]
    fn deployment_waits_for_the_new_spec() {
        // Right after a patch the old status still reads all available.
        let p = progress(&deploy(
            5,
            json!({"observedGeneration": 4, "replicas": 3, "updatedReplicas": 3, "availableReplicas": 3}),
        ));
        assert_eq!(
            p,
            Progress::Waiting("Waiting for the new spec to be observed".into())
        );
    }

    #[test]
    fn deployment_steps() {
        let s = |u: i64, r: i64, a: i64| {
            progress(&deploy(
                5,
                json!({"observedGeneration": 5, "replicas": r, "updatedReplicas": u, "availableReplicas": a}),
            ))
        };
        assert_eq!(
            s(1, 4, 3),
            Progress::Waiting("1 of 3 new pods updated".into())
        );
        assert_eq!(
            s(3, 4, 3),
            Progress::Waiting("1 old pod pending termination".into())
        );
        assert_eq!(
            s(3, 3, 2),
            Progress::Waiting("2 of 3 new pods available".into())
        );
        assert!(matches!(s(3, 3, 3), Progress::Done(_)));
        assert!(s(3, 3, 3).finished());
    }

    #[test]
    fn deployment_deadline_fails() {
        let p = progress(&deploy(
            5,
            json!({"observedGeneration": 5, "updatedReplicas": 1, "conditions": [
                {"type": "Progressing", "status": "False", "reason": "ProgressDeadlineExceeded"}
            ]}),
        ));
        assert!(matches!(p, Progress::Failed(_)));
    }

    fn sts(spec: Value, status: Value) -> RawObject {
        obj(
            "StatefulSet",
            json!({"metadata": {"generation": 2}, "spec": spec, "status": status}),
        )
    }

    #[test]
    fn statefulset_steps() {
        let spec = json!({"replicas": 2});
        let ok = json!({"observedGeneration": 2, "readyReplicas": 2, "updatedReplicas": 2,
            "updateRevision": "b", "currentRevision": "b"});
        assert!(matches!(
            progress(&sts(spec.clone(), ok.clone())),
            Progress::Done(_)
        ));
        let mut s = ok.clone();
        s["observedGeneration"] = json!(1);
        assert!(matches!(
            progress(&sts(spec.clone(), s)),
            Progress::Waiting(_)
        ));
        let mut s = ok.clone();
        s["readyReplicas"] = json!(1);
        assert_eq!(
            progress(&sts(spec.clone(), s)),
            Progress::Waiting("1 of 2 pods ready".into())
        );
        let mut s = ok.clone();
        s["currentRevision"] = json!("a");
        s["updatedReplicas"] = json!(1);
        assert_eq!(
            progress(&sts(spec, s)),
            Progress::Waiting("1 of 2 pods at the new revision".into())
        );
    }

    #[test]
    fn statefulset_partition_and_on_delete() {
        let part = json!({"replicas": 3, "updateStrategy": {"type": "RollingUpdate", "rollingUpdate": {"partition": 2}}});
        let st = json!({"observedGeneration": 2, "readyReplicas": 3, "updatedReplicas": 0,
            "updateRevision": "b", "currentRevision": "a"});
        assert!(matches!(
            progress(&sts(part.clone(), st.clone())),
            Progress::Waiting(_)
        ));
        let mut st2 = st;
        st2["updatedReplicas"] = json!(1);
        assert!(matches!(progress(&sts(part, st2)), Progress::Done(_)));
        let od = json!({"replicas": 1, "updateStrategy": {"type": "OnDelete"}});
        assert!(matches!(progress(&sts(od, json!({}))), Progress::Failed(_)));
    }

    #[test]
    fn builds_selectors() {
        let o = obj(
            "Deployment",
            json!({"spec": {"selector": {
                "matchLabels": {"app": "web"},
                "matchExpressions": [
                    {"key": "tier", "operator": "In", "values": ["a", "b"]},
                    {"key": "canary", "operator": "DoesNotExist"}
                ]
            }}}),
        );
        assert_eq!(
            selector(&o).as_deref(),
            Some("app=web,tier in (a,b),!canary")
        );
        assert_eq!(selector(&obj("Deployment", json!({"spec": {}}))), None);
    }
}
