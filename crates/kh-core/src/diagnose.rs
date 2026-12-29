//! Events, revisions and rollback for [diagnose](../../../intent/diagnose/spec.md).
//! UI-free and I/O-free.

use serde_json::Value;

use crate::browse::{RawObject, parse_time};

const REVISION: &str = "deployment.kubernetes.io/revision";
const CHANGE_CAUSE: &str = "kubernetes.io/change-cause";

/// DG1: one event about an object.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EventRow {
    pub warning: bool,
    pub reason: String,
    pub message: String,
    pub count: i64,
    pub last: Option<i64>,
}

/// DG1: newest first.
pub fn events(items: &[RawObject]) -> Vec<EventRow> {
    let mut rows: Vec<EventRow> = items
        .iter()
        .map(|o| {
            let text = |p: &str| o.body.pointer(p).and_then(Value::as_str);
            let count = |p: &str| o.body.pointer(p).and_then(Value::as_i64);
            EventRow {
                warning: text("/type") == Some("Warning"),
                reason: text("/reason").unwrap_or("Event").to_string(),
                message: text("/message").unwrap_or_default().trim().to_string(),
                count: count("/series/count").or(count("/count")).unwrap_or(1),
                last: [
                    "/series/lastObservedTime",
                    "/lastTimestamp",
                    "/eventTime",
                    "/firstTimestamp",
                ]
                .into_iter()
                .find_map(|p| parse_time(text(p)?))
                .or(o.created),
            }
        })
        .collect();
    rows.sort_by_key(|r| std::cmp::Reverse(r.last));
    rows
}

/// DG3: one revision of a Deployment.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Revision {
    pub number: i64,
    pub replica_set: String,
    pub images: String,
    pub created: Option<i64>,
    pub current: bool,
}

fn annotation<'a>(body: &'a Value, key: &str) -> Option<&'a str> {
    body.pointer("/metadata/annotations")?.get(key)?.as_str()
}

fn revision(body: &Value) -> Option<i64> {
    annotation(body, REVISION)?.parse().ok()
}

fn owned_by(replica_set: &Value, deployment: &Value) -> bool {
    let uid = deployment.pointer("/metadata/uid").and_then(Value::as_str);
    uid.is_some()
        && replica_set
            .pointer("/metadata/ownerReferences")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .any(|o| o.get("uid").and_then(Value::as_str) == uid)
}

/// DG3: a Deployment's revisions, newest first.
pub fn revisions(deployment: &RawObject, replica_sets: &[RawObject]) -> Vec<Revision> {
    let current = revision(&deployment.body);
    let mut rows: Vec<Revision> = replica_sets
        .iter()
        .filter(|rs| owned_by(&rs.body, &deployment.body))
        .filter_map(|rs| {
            let number = revision(&rs.body)?;
            let images: Vec<&str> = rs
                .body
                .pointer("/spec/template/spec/containers")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(|c| c.get("image")?.as_str())
                .collect();
            Some(Revision {
                number,
                replica_set: rs.name.clone(),
                images: images.join(", "),
                created: rs.created,
                current: current == Some(number),
            })
        })
        .collect();
    rows.sort_by_key(|r| std::cmp::Reverse(r.number));
    rows
}

/// DG5: the Deployment to send, with the ReplicaSet's pod template. Both are fresh reads;
/// `shown` is the current revision the user saw.
pub fn roll_back_body(
    mut deployment: Value,
    replica_set: &Value,
    shown: i64,
) -> Result<Value, String> {
    if revision(&deployment) != Some(shown) {
        return Err(
            "The current revision changed since it was shown. Cancel and look again.".into(),
        );
    }
    if deployment.pointer("/spec/paused").and_then(Value::as_bool) == Some(true) {
        return Err("The Deployment is paused. Resume it first.".into());
    }
    if !owned_by(replica_set, &deployment) {
        return Err("That revision isn't this Deployment's.".into());
    }
    let mut template = replica_set
        .pointer("/spec/template")
        .cloned()
        .ok_or("That revision has no pod template.")?;
    // The Deployment controller adds this label to each ReplicaSet.
    if let Some(labels) = template
        .pointer_mut("/metadata/labels")
        .and_then(Value::as_object_mut)
    {
        labels.remove("pod-template-hash");
    }
    let slot = deployment
        .pointer_mut("/spec/template")
        .ok_or("The Deployment has no pod template.")?;
    if *slot == template {
        return Err("That revision is the same as the current one.".into());
    }
    *slot = template;
    if let Some(a) = deployment
        .pointer_mut("/metadata/annotations")
        .and_then(Value::as_object_mut)
    {
        match annotation(replica_set, CHANGE_CAUSE) {
            Some(cause) => {
                a.insert(CHANGE_CAUSE.into(), cause.into());
            }
            None => {
                a.remove(CHANGE_CAUSE);
            }
        }
    }
    Ok(deployment)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn raw(kind: &str, body: Value) -> RawObject {
        RawObject::from_json(body, kind, "v1").unwrap()
    }

    fn deployment() -> Value {
        json!({
            "metadata": {"name": "web", "namespace": "prod", "uid": "d-1", "resourceVersion": "9",
                "annotations": {REVISION: "3", CHANGE_CAUSE: "bad release", "keep": "me"}},
            "spec": {"replicas": 4, "template": {
                "metadata": {"labels": {"app": "web"}},
                "spec": {"containers": [{"name": "c", "image": "web:3"}]}}}
        })
    }

    fn replica_set(n: i64, uid: &str) -> Value {
        json!({
            "metadata": {"name": format!("web-{n}"), "namespace": "prod",
                "annotations": {REVISION: n.to_string()},
                "ownerReferences": [{"kind": "Deployment", "name": "web", "uid": uid}]},
            "spec": {"replicas": 0, "template": {
                "metadata": {"labels": {"app": "web", "pod-template-hash": "x"}},
                "spec": {"containers": [{"name": "c", "image": format!("web:{n}")}]}}}
        })
    }

    #[test]
    fn events_newest_first() {
        let rows = events(&[
            raw(
                "Event",
                json!({"metadata": {"name": "a"}, "type": "Normal", "reason": "Pulled",
                    "message": "ok", "lastTimestamp": "2026-12-29T01:00:00Z"}),
            ),
            raw(
                "Event",
                json!({"metadata": {"name": "b"}, "type": "Warning", "reason": "BackOff",
                    "message": "again\n", "count": 2, "lastTimestamp": null,
                    "series": {"count": 7, "lastObservedTime": "2026-12-29T02:00:00.123456Z"}}),
            ),
        ]);
        assert_eq!(rows[0].reason, "BackOff");
        assert_eq!((rows[0].warning, rows[0].count), (true, 7));
        assert_eq!(rows[0].message, "again");
        assert_eq!((rows[1].warning, rows[1].count), (false, 1));
        assert!(rows[0].last > rows[1].last);
    }

    #[test]
    fn lists_only_its_own_revisions() {
        let sets: Vec<RawObject> = [(1, "d-1"), (3, "d-1"), (2, "other"), (10, "d-1")]
            .into_iter()
            .map(|(n, uid)| raw("ReplicaSet", replica_set(n, uid)))
            .collect();
        let rows = revisions(&raw("Deployment", deployment()), &sets);
        let got: Vec<_> = rows.iter().map(|r| (r.number, r.current)).collect();
        assert_eq!(got, [(10, false), (3, true), (1, false)]);
        assert_eq!(rows[2].images, "web:1");
    }

    #[test]
    fn rolls_back_only_the_template() {
        let body = roll_back_body(deployment(), &replica_set(1, "d-1"), 3).unwrap();
        assert_eq!(
            body["spec"]["template"],
            json!({"metadata": {"labels": {"app": "web"}},
                "spec": {"containers": [{"name": "c", "image": "web:1"}]}})
        );
        assert_eq!(body["spec"]["replicas"], 4);
        assert_eq!(body["metadata"]["resourceVersion"], "9");
        assert_eq!(body["metadata"]["annotations"]["keep"], "me");
        assert!(body["metadata"]["annotations"].get(CHANGE_CAUSE).is_none());
    }

    #[test]
    fn refuses_an_unsafe_roll_back() {
        let err = |d: Value, rs: Value, shown| roll_back_body(d, &rs, shown).unwrap_err();
        assert!(err(deployment(), replica_set(1, "d-1"), 2).contains("changed"));
        assert!(err(deployment(), replica_set(1, "other"), 3).contains("isn't"));
        assert!(err(deployment(), replica_set(3, "d-1"), 3).contains("same"));
        let mut paused = deployment();
        paused["spec"]["paused"] = json!(true);
        assert!(err(paused, replica_set(1, "d-1"), 3).contains("paused"));
    }
}
