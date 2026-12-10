//! Kubernetes objects → kh-core models.

use std::sync::Arc;

use k8s_openapi::api::apps::v1::{DaemonSet, Deployment, StatefulSet};
use k8s_openapi::api::batch::v1::{CronJob, Job};
use k8s_openapi::api::core::v1::{ConfigMap, PodSpec, Secret};
use k8s_openapi::apimachinery::pkg::apis::meta::v1::ObjectMeta;
use kh_core::{
    BulkRef, ConfigMapObj, ConfigValue, EnvSource, EnvVar, Kind, SecretObj, SecretValue, Workload,
};
use zeroize::Zeroize;

fn created(m: &ObjectMeta) -> Option<i64> {
    m.creation_timestamp.as_ref().map(|t| t.0.as_second())
}

fn ns_name(m: &ObjectMeta) -> (String, String) {
    (
        m.namespace.clone().unwrap_or_default(),
        m.name.clone().unwrap_or_default(),
    )
}

/// Moves each value into a `SecretValue` right away (spec: "wrapped as soon as they arrive").
pub fn secret(mut s: Secret) -> SecretObj {
    let (namespace, name) = ns_name(&s.metadata);
    let mut data: Vec<(String, Arc<SecretValue>)> = s
        .data
        .take()
        .unwrap_or_default()
        .into_iter()
        .map(|(k, mut v)| {
            let bytes = std::mem::take(&mut v.0);
            v.0.zeroize();
            (k, Arc::new(SecretValue::new(bytes)))
        })
        .collect();
    if let Some(mut sd) = s.string_data.take() {
        for (k, v) in std::mem::take(&mut sd) {
            data.push((k, Arc::new(SecretValue::new(v.into_bytes()))));
        }
    }
    data.sort_by(|a, b| a.0.cmp(&b.0));
    SecretObj {
        created: created(&s.metadata),
        namespace,
        name,
        type_: s.type_.unwrap_or_else(|| "Opaque".into()),
        data,
    }
}

pub fn config_map(c: ConfigMap) -> ConfigMapObj {
    let (namespace, name) = ns_name(&c.metadata);
    let mut data: Vec<(String, ConfigValue)> = c
        .data
        .unwrap_or_default()
        .into_iter()
        .map(|(k, v)| (k, ConfigValue::Text(v)))
        .chain(
            c.binary_data
                .unwrap_or_default()
                .into_iter()
                .map(|(k, v)| (k, ConfigValue::Binary(v.0.len()))),
        )
        .collect();
    data.sort_by(|a, b| a.0.cmp(&b.0));
    ConfigMapObj {
        created: created(&c.metadata),
        namespace,
        name,
        data,
    }
}

fn workload(kind: Kind, meta: &ObjectMeta, spec: Option<&PodSpec>) -> Workload {
    let (namespace, name) = ns_name(meta);
    let mut w = Workload {
        kind,
        namespace,
        name,
        created: created(meta),
        env: Vec::new(),
        bulk: Vec::new(),
    };
    if let Some(spec) = spec {
        read_pod_spec(spec, &mut w);
    }
    w
}

fn read_pod_spec(spec: &PodSpec, w: &mut Workload) {
    let containers = spec
        .init_containers
        .iter()
        .flatten()
        .chain(spec.containers.iter());
    for c in containers {
        for e in c.env.iter().flatten() {
            let source = if let Some(vf) = &e.value_from {
                if let Some(r) = &vf.config_map_key_ref {
                    EnvSource::ConfigMapKey {
                        name: r.name.clone(),
                        key: r.key.clone(),
                    }
                } else if let Some(r) = &vf.secret_key_ref {
                    EnvSource::SecretKey {
                        name: r.name.clone(),
                        key: r.key.clone(),
                    }
                } else if let Some(r) = &vf.field_ref {
                    EnvSource::Field(r.field_path.clone())
                } else if let Some(r) = &vf.resource_field_ref {
                    EnvSource::Field(r.resource.clone())
                } else {
                    EnvSource::Other
                }
            } else {
                EnvSource::Literal(e.value.clone().unwrap_or_default())
            };
            w.env.push(EnvVar {
                container: c.name.clone(),
                name: e.name.clone(),
                source,
            });
        }
        for ef in c.env_from.iter().flatten() {
            if let Some(r) = &ef.config_map_ref {
                w.bulk.push(BulkRef {
                    container: Some(c.name.clone()),
                    kind: Kind::ConfigMap,
                    name: r.name.clone(),
                    env: true,
                });
            }
            if let Some(r) = &ef.secret_ref {
                w.bulk.push(BulkRef {
                    container: Some(c.name.clone()),
                    kind: Kind::Secret,
                    name: r.name.clone(),
                    env: true,
                });
            }
        }
    }
    for v in spec.volumes.iter().flatten() {
        let mut vol = |kind, name: Option<&String>| {
            if let Some(name) = name {
                w.bulk.push(BulkRef {
                    container: None,
                    kind,
                    name: name.clone(),
                    env: false,
                });
            }
        };
        if let Some(cm) = &v.config_map {
            vol(Kind::ConfigMap, Some(&cm.name));
        }
        if let Some(s) = &v.secret {
            vol(Kind::Secret, s.secret_name.as_ref());
        }
        if let Some(p) = &v.projected {
            for src in p.sources.iter().flatten() {
                if let Some(cm) = &src.config_map {
                    vol(Kind::ConfigMap, Some(&cm.name));
                }
                if let Some(s) = &src.secret {
                    vol(Kind::Secret, Some(&s.name));
                }
            }
        }
    }
}

pub fn deployment(d: Deployment) -> Workload {
    let spec = d.spec.template.spec.as_ref();
    workload(Kind::Deployment, &d.metadata, spec)
}

pub fn stateful_set(d: StatefulSet) -> Workload {
    let spec = d.spec.template.spec.as_ref();
    workload(Kind::StatefulSet, &d.metadata, spec)
}

pub fn daemon_set(d: DaemonSet) -> Workload {
    let spec = d.spec.template.spec.as_ref();
    workload(Kind::DaemonSet, &d.metadata, spec)
}

pub fn cron_job(d: CronJob) -> Workload {
    let spec = d
        .spec
        .job_template
        .spec
        .as_ref()
        .and_then(|s| s.template.spec.as_ref());
    workload(Kind::CronJob, &d.metadata, spec)
}

/// Jobs created by a CronJob are skipped: the CronJob already covers them.
pub fn job(d: Job) -> Option<Workload> {
    if d.metadata
        .owner_references
        .iter()
        .flatten()
        .any(|o| o.kind == "CronJob")
    {
        return None;
    }
    let spec = d.spec.as_ref().and_then(|s| s.template.spec.as_ref());
    Some(workload(Kind::Job, &d.metadata, spec))
}

#[cfg(test)]
mod tests {
    use super::*;
    use k8s_openapi::ByteString;
    use std::collections::BTreeMap;

    #[test]
    fn secret_values_are_wrapped() {
        let s = Secret {
            metadata: ObjectMeta {
                name: Some("db".into()),
                namespace: Some("app".into()),
                ..Default::default()
            },
            data: Some(BTreeMap::from([
                ("b".to_string(), ByteString(b"two".to_vec())),
                ("a".to_string(), ByteString(vec![0xff])),
            ])),
            ..Default::default()
        };
        let obj = secret(s);
        assert_eq!(obj.type_, "Opaque");
        assert_eq!(obj.data[0].0, "a");
        assert!(obj.data[0].1.is_binary());
        assert_eq!(obj.data[1].1.revealed_text().as_str(), "two");
        assert!(!format!("{obj:?}").contains("two\""));
    }

    #[test]
    fn deployment_refs() {
        let d: Deployment = serde_json_fixture();
        let w = deployment(d);
        assert!(w.uses(Kind::ConfigMap, "settings"));
        assert!(w.uses(Kind::Secret, "db"));
        assert!(w.uses(Kind::Secret, "tls"));
        assert!(!w.uses(Kind::Secret, "settings"));
        assert_eq!(w.env.len(), 2);
    }

    fn serde_json_fixture() -> Deployment {
        serde_json::from_str(
            r#"{
              "metadata": {"name": "api", "namespace": "app"},
              "spec": {
                "selector": {},
                "template": {"spec": {
                  "containers": [{
                    "name": "main",
                    "env": [
                      {"name": "MODE", "value": "prod"},
                      {"name": "DB_HOST", "valueFrom": {"configMapKeyRef": {"name": "settings", "key": "host"}}}
                    ],
                    "envFrom": [{"secretRef": {"name": "db"}}]
                  }],
                  "volumes": [{"name": "t", "secret": {"secretName": "tls"}}]
                }}
              }
            }"#,
        )
        .unwrap()
    }
}
