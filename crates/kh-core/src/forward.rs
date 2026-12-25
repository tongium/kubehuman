//! Port forward target resolution ([port-forward spec](../../../intent/port-forward/spec.md) P4).
//! Pure functions over raw JSON; the backend fetches the objects.

use serde_json::Value;

/// A Service port's `targetPort`: a number, or a container port's name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TargetPort {
    Number(u16),
    Name(String),
}

/// P4: the `targetPort` behind a Service's `port`. Missing means the same as `port`.
/// `None` if the Service doesn't declare `port`.
pub fn service_target(svc: &Value, port: u16) -> Option<TargetPort> {
    let entry = svc
        .pointer("/spec/ports")
        .and_then(Value::as_array)?
        .iter()
        .find(|p| p.get("port").and_then(Value::as_u64) == Some(u64::from(port)))?;
    Some(match entry.get("targetPort") {
        Some(Value::Number(n)) => n
            .as_u64()
            .and_then(|n| u16::try_from(n).ok())
            .map_or(TargetPort::Number(port), TargetPort::Number),
        Some(Value::String(s)) => match s.parse::<u16>() {
            Ok(n) => TargetPort::Number(n),
            Err(_) => TargetPort::Name(s.clone()),
        },
        _ => TargetPort::Number(port),
    })
}

/// P4: `spec.selector` as a label selector (`a=b,c=d`). `None` when it has none.
pub fn selector(svc: &Value) -> Option<String> {
    let map = svc.pointer("/spec/selector").and_then(Value::as_object)?;
    let mut parts: Vec<String> = map
        .iter()
        .filter_map(|(k, v)| Some(format!("{k}={}", v.as_str()?)))
        .collect();
    if parts.is_empty() {
        return None;
    }
    parts.sort();
    Some(parts.join(","))
}

fn is_running(pod: &Value) -> bool {
    pod.pointer("/status/phase").and_then(Value::as_str) == Some("Running")
        && pod.pointer("/metadata/deletionTimestamp").is_none()
}

fn is_ready(pod: &Value) -> bool {
    pod.pointer("/status/conditions")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .any(|c| {
            c.get("type").and_then(Value::as_str) == Some("Ready")
                && c.get("status").and_then(Value::as_str) == Some("True")
        })
}

/// P4: a Running and Ready pod first, else a Running one.
pub fn pick_pod(pods: &[Value]) -> Option<&Value> {
    let running = || pods.iter().filter(|p| is_running(p));
    running().find(|p| is_ready(p)).or_else(|| running().next())
}

/// P4: the pod port for a target: a number as is, a name looked up in `containerPort`s.
pub fn resolve_port(pod: &Value, target: &TargetPort) -> Option<u16> {
    match target {
        TargetPort::Number(n) => Some(*n),
        TargetPort::Name(name) => pod
            .pointer("/spec/containers")
            .and_then(Value::as_array)?
            .iter()
            .filter_map(|c| c.get("ports").and_then(Value::as_array))
            .flatten()
            .find(|p| p.get("name").and_then(Value::as_str) == Some(name))
            .and_then(|p| p.get("containerPort")?.as_u64())
            .and_then(|n| u16::try_from(n).ok()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn target_port_forms() {
        let svc = json!({"spec": {"ports": [
            {"port": 80, "targetPort": 8080},
            {"port": 443, "targetPort": "https"},
            {"port": 9000},
            {"port": 9001, "targetPort": "9002"},
        ]}});
        assert_eq!(service_target(&svc, 80), Some(TargetPort::Number(8080)));
        assert_eq!(
            service_target(&svc, 443),
            Some(TargetPort::Name("https".into()))
        );
        assert_eq!(service_target(&svc, 9000), Some(TargetPort::Number(9000)));
        assert_eq!(service_target(&svc, 9001), Some(TargetPort::Number(9002)));
        assert_eq!(service_target(&svc, 1), None);
    }

    #[test]
    fn selector_sorted_or_none() {
        let svc = json!({"spec": {"selector": {"b": "2", "a": "1"}}});
        assert_eq!(selector(&svc).as_deref(), Some("a=1,b=2"));
        assert_eq!(selector(&json!({"spec": {"selector": {}}})), None);
        assert_eq!(selector(&json!({"spec": {"type": "ExternalName"}})), None);
    }

    #[test]
    fn picks_ready_then_running() {
        let pending = json!({"metadata": {"name": "p"}, "status": {"phase": "Pending"}});
        let running = json!({"metadata": {"name": "r"}, "status": {"phase": "Running"}});
        let ready = json!({"metadata": {"name": "ok"}, "status": {"phase": "Running",
            "conditions": [{"type": "Ready", "status": "True"}]}});
        let deleting = json!({"metadata": {"name": "d", "deletionTimestamp": "x"},
            "status": {"phase": "Running", "conditions": [{"type": "Ready", "status": "True"}]}});
        let pods = vec![pending.clone(), deleting, running.clone(), ready.clone()];
        assert_eq!(pick_pod(&pods), Some(&ready));
        let pods = vec![pending.clone(), running.clone()];
        assert_eq!(pick_pod(&pods), Some(&running));
        assert_eq!(pick_pod(&[pending]), None);
    }

    #[test]
    fn resolves_named_port() {
        let pod = json!({"spec": {"containers": [
            {"name": "a", "ports": [{"name": "http", "containerPort": 8080}]},
            {"name": "b", "ports": [{"name": "https", "containerPort": 8443}]},
        ]}});
        assert_eq!(
            resolve_port(&pod, &TargetPort::Name("https".into())),
            Some(8443)
        );
        assert_eq!(resolve_port(&pod, &TargetPort::Name("nope".into())), None);
        assert_eq!(resolve_port(&pod, &TargetPort::Number(1)), Some(1));
    }
}
