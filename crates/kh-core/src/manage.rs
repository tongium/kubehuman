//! Edit checks for [manage](../../../intent/manage/spec.md) M5. UI-free and I/O-free.

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use serde_json::Value;
use zeroize::Zeroizing;

use crate::browse::RawObject;

/// M5: parses edited YAML and checks it still names the same object.
/// `original` is the object as loaded. Returns the JSON body to send.
pub fn parse_edit(yaml: &str, original: &Value) -> Result<Value, String> {
    let edited: Value = serde_saphyr::from_str(yaml).map_err(|e| {
        // The parser adds a source snippet; its first line names the line and column.
        let msg = e.to_string();
        let first = msg
            .lines()
            .next()
            .unwrap_or_default()
            .trim_start_matches("error: ");
        format!("YAML doesn't parse: {first}")
    })?;
    let Value::Object(mut edited) = edited else {
        return Err("YAML must be a single object (a mapping).".into());
    };
    // M6: the version as loaded is always sent, so a deleted or edited line can't
    // turn the save into an unconditional overwrite.
    if let Some(rv) = original.pointer("/metadata/resourceVersion") {
        match edited.get_mut("metadata").and_then(Value::as_object_mut) {
            Some(m) => {
                m.insert("resourceVersion".into(), rv.clone());
            }
            None => return Err("metadata can't be removed.".into()),
        }
    }
    let edited = Value::Object(edited);
    for (path, label) in [
        ("/apiVersion", "apiVersion"),
        ("/kind", "kind"),
        ("/metadata/name", "metadata.name"),
        ("/metadata/namespace", "metadata.namespace"),
    ] {
        if edited.pointer(path) != original.pointer(path) {
            return Err(format!("{label} can't be changed here."));
        }
    }
    Ok(edited)
}

/// M6: the `resourceVersion` an object was loaded with.
pub fn resource_version(body: &Value) -> Option<&str> {
    body.pointer("/metadata/resourceVersion")
        .and_then(Value::as_str)
}

/// M9: a new secret value as Kubernetes stores it (base64), in a zeroized buffer.
pub fn encode_secret(value: &str) -> Zeroizing<String> {
    let mut out = Zeroizing::new(String::with_capacity(value.len().div_ceil(3) * 4));
    STANDARD.encode_string(value.as_bytes(), &mut out);
    out
}

/// M8a: a new ConfigMap or Secret key: `[-._a-zA-Z0-9]+`, at most 253 characters,
/// and not one of `existing`.
pub fn check_new_key<'a>(
    key: &str,
    mut existing: impl Iterator<Item = &'a str>,
) -> Result<(), String> {
    if key.is_empty() {
        return Err("Enter a key name.".into());
    }
    if key.len() > 253 {
        return Err("Key names are at most 253 characters.".into());
    }
    if !key
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || "-._".contains(c))
    {
        return Err("Key names use letters, digits, '-', '_' and '.' only.".into());
    }
    if key == "." || key == ".." {
        return Err("Key names can't be '.' or '..'.".into());
    }
    if existing.any(|k| k == key) {
        return Err(format!("{key} already exists. Edit it instead."));
    }
    Ok(())
}

/// Set-image SI2: the byte range of an image reference's tag, or of its digest when it is
/// pinned by one (`registry:5000/app:1.2@sha256:…`). `None` when it has neither.
pub fn image_tag_range(image: &str) -> Option<std::ops::Range<usize>> {
    if let Some(at) = image.find('@') {
        return Some(at + 1..image.len());
    }
    // A ':' before the last '/' is a registry port, not a tag.
    let name_start = image.rfind('/').map_or(0, |i| i + 1);
    let colon = image[name_start..].rfind(':')? + name_start;
    Some(colon + 1..image.len())
}

/// Set-image SI3: a new image for a container that now runs `current`.
pub fn check_image(image: &str, current: &str) -> Result<(), String> {
    if image.is_empty() {
        return Err("Enter an image.".into());
    }
    if image.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err("Images have no spaces.".into());
    }
    if image == current {
        return Err("That's the current image.".into());
    }
    Ok(())
}

/// Workload-actions WA1: whether a CronJob is suspended.
pub fn is_suspended(cron_job: &Value) -> bool {
    cron_job.pointer("/spec/suspend").and_then(Value::as_bool) == Some(true)
}

/// Workload-actions WA4: the replicas a Deployment or StatefulSet asks for (default 1).
pub fn replicas(workload: &Value) -> i32 {
    workload
        .pointer("/spec/replicas")
        .and_then(Value::as_i64)
        .and_then(|n| i32::try_from(n).ok())
        .unwrap_or(1)
}

/// Workload-actions WA5: a new replica count for a workload that now has `current`.
pub fn check_replicas(text: &str, current: i32) -> Result<i32, String> {
    let text = text.trim();
    if text.is_empty() {
        return Err("Enter a number of replicas.".into());
    }
    let n = Some(text)
        .filter(|t| t.bytes().all(|b| b.is_ascii_digit()))
        .and_then(|t| t.parse::<i32>().ok())
        .ok_or_else(|| format!("Replicas must be a whole number from 0 to {}.", i32::MAX))?;
    if n == current {
        return Err("That's the current count.".into());
    }
    Ok(n)
}

/// Workload-actions WA6: the autoscaler among `hpas` (one namespace's) that targets this
/// `apps` workload.
pub fn autoscaler_for<'a>(hpas: &'a [RawObject], kind: &str, name: &str) -> Option<&'a str> {
    hpas.iter()
        .find(|h| {
            let at = |p: &str| {
                h.body
                    .pointer("/spec/scaleTargetRef")
                    .and_then(|t| t.get(p))
                    .and_then(Value::as_str)
            };
            at("kind") == Some(kind)
                && at("name") == Some(name)
                && at("apiVersion").is_none_or(|v| v.starts_with("apps/"))
        })
        .map(|h| h.name.as_str())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn original() -> Value {
        json!({
            "apiVersion": "apps/v1",
            "kind": "Deployment",
            "metadata": {"name": "web", "namespace": "prod", "resourceVersion": "42"},
            "spec": {"replicas": 2}
        })
    }

    #[test]
    fn accepts_a_spec_change() {
        let y = "apiVersion: apps/v1\nkind: Deployment\nmetadata:\n  name: web\n  namespace: prod\n  resourceVersion: \"42\"\nspec:\n  replicas: 3\n";
        let v = parse_edit(y, &original()).unwrap();
        assert_eq!(v.pointer("/spec/replicas"), Some(&json!(3)));
        assert_eq!(resource_version(&v), Some("42"));
    }

    #[test]
    fn round_trips_rendered_yaml() {
        let y = crate::browse::to_yaml(&original());
        assert_eq!(parse_edit(&y, &original()).unwrap(), original());
    }

    #[test]
    fn keeps_the_loaded_resource_version() {
        let y = crate::browse::to_yaml(&original());
        let removed = y
            .replace("  resourceVersion: '42'\n", "")
            .replace("  resourceVersion: \"42\"\n", "");
        assert_ne!(removed, y);
        let v = parse_edit(&removed, &original()).unwrap();
        assert_eq!(resource_version(&v), Some("42"));
        let changed = y.replace("42", "7");
        assert_eq!(
            resource_version(&parse_edit(&changed, &original()).unwrap()),
            Some("42")
        );
    }

    #[test]
    fn round_trip_keeps_awkward_values() {
        let x = json!({
            "apiVersion": "v1",
            "kind": "ConfigMap",
            "metadata": {
                "name": "c", "namespace": "n", "resourceVersion": "1",
                "annotations": {"kubectl.kubernetes.io/last-applied-configuration": "{\"a\":1,\"b\":[\"x\"]}\n"},
                "labels": {}
            },
            "data": {
                "multi": "line one\nline two\n",
                "zero": "08", "t": "true", "e": "1e3", "n": "null", "y": "yes", "on": "on",
                "num": "1.20", "colon": "a: b", "hash": "# not a comment", "empty": ""
            },
            "list": [], "nothing": null, "int": 3, "float": 1.5, "bool": false
        });
        let y = crate::browse::to_yaml(&x);
        assert_eq!(parse_edit(&y, &x).unwrap(), x, "{y}");
    }

    #[test]
    fn rejects_identity_changes() {
        for (from, to, what) in [
            ("name: web", "name: api", "metadata.name"),
            ("namespace: prod", "namespace: dev", "metadata.namespace"),
            ("kind: Deployment", "kind: StatefulSet", "kind"),
        ] {
            let y = crate::browse::to_yaml(&original()).replace(from, to);
            let e = parse_edit(&y, &original()).unwrap_err();
            assert!(e.starts_with(what), "{e}");
        }
    }

    #[test]
    fn checks_new_key_names() {
        let have = ["a", "tls.crt"];
        assert!(check_new_key("DB_HOST", have.into_iter()).is_ok());
        assert!(check_new_key("app.conf-2", have.into_iter()).is_ok());
        assert!(check_new_key("", have.into_iter()).is_err());
        assert!(check_new_key("has space", have.into_iter()).is_err());
        assert!(check_new_key("a/b", have.into_iter()).is_err());
        assert!(check_new_key("..", have.into_iter()).is_err());
        assert!(check_new_key(&"x".repeat(254), have.into_iter()).is_err());
        assert!(
            check_new_key("tls.crt", have.into_iter())
                .unwrap_err()
                .contains("exists")
        );
    }

    #[test]
    fn encodes_secret_values() {
        assert_eq!(encode_secret("postgres-pw").as_str(), "cG9zdGdyZXMtcHc=");
        assert_eq!(encode_secret("").as_str(), "");
    }

    #[test]
    fn finds_the_image_tag() {
        let tag = |i: &str| image_tag_range(i).map(|r| i[r].to_string());
        assert_eq!(tag("nginx:1.27").as_deref(), Some("1.27"));
        assert_eq!(tag("reg.io:5000/team/app:v2").as_deref(), Some("v2"));
        assert_eq!(tag("reg.io:5000/team/app"), None);
        assert_eq!(tag("nginx"), None);
        assert_eq!(tag("app:1@sha256:abc").as_deref(), Some("sha256:abc"));
        assert_eq!(tag("app:").as_deref(), Some(""));
    }

    #[test]
    fn checks_new_images() {
        assert!(check_image("app:2", "app:1").is_ok());
        assert!(check_image("", "app:1").is_err());
        assert!(check_image("app: 2", "app:1").is_err());
        assert!(
            check_image("app:1", "app:1")
                .unwrap_err()
                .contains("current")
        );
    }

    #[test]
    fn reads_suspend_and_replicas() {
        assert!(is_suspended(&json!({"spec": {"suspend": true}})));
        assert!(!is_suspended(&json!({"spec": {"suspend": false}})));
        assert!(!is_suspended(&json!({"spec": {}})));
        assert_eq!(replicas(&json!({"spec": {"replicas": 0}})), 0);
        assert_eq!(replicas(&json!({"spec": {}})), 1);
    }

    #[test]
    fn checks_replica_counts() {
        assert_eq!(check_replicas(" 5 ", 2), Ok(5));
        assert_eq!(check_replicas("0", 2), Ok(0));
        for bad in ["", "-1", "+3", "1.5", "two", "2147483648"] {
            assert!(check_replicas(bad, 2).is_err(), "{bad}");
        }
        assert!(check_replicas("2", 2).unwrap_err().contains("current"));
    }

    #[test]
    fn finds_the_autoscaler() {
        let hpa = |name: &str, target: Value| {
            RawObject::from_json(
                json!({
                    "metadata": {"name": name, "namespace": "prod"},
                    "spec": {"scaleTargetRef": target}
                }),
                "HorizontalPodAutoscaler",
                "autoscaling/v2",
            )
            .unwrap()
        };
        let hpas = [
            hpa(
                "other",
                json!({"apiVersion": "example.com/v1", "kind": "Deployment", "name": "web"}),
            ),
            hpa(
                "web-hpa",
                json!({"apiVersion": "apps/v1", "kind": "Deployment", "name": "web"}),
            ),
        ];
        assert_eq!(autoscaler_for(&hpas, "Deployment", "web"), Some("web-hpa"));
        assert_eq!(autoscaler_for(&hpas, "StatefulSet", "web"), None);
        assert_eq!(autoscaler_for(&hpas, "Deployment", "api"), None);
    }

    #[test]
    fn rejects_bad_yaml() {
        let e = parse_edit("a: [1,", &original()).unwrap_err();
        assert!(!e.contains('\n'), "{e}");
        assert!(parse_edit("- 1\n- 2\n", &original()).is_err());
    }
}
