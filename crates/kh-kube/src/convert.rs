//! Kubernetes objects → kh-core models.

use std::sync::Arc;

use k8s_openapi::api::apps::v1::{DaemonSet, Deployment, StatefulSet};
use k8s_openapi::api::batch::v1::{CronJob, Job};
use k8s_openapi::api::core::v1::{ConfigMap, Node, Pod, PodSpec, Secret, Service};
use k8s_openapi::apimachinery::pkg::apis::meta::v1::ObjectMeta;
use kh_core::browse::ResType;
use kh_core::ips::pod_owner;
use kh_core::{
    Address, BulkRef, ConfigMapObj, ConfigValue, EnvSource, EnvVar, IpEntry, IpKind, Kind,
    ResourceRef, SecretObj, SecretValue, SnapChange, Workload,
};
use kube::api::DynamicObject;
use serde::de::DeserializeOwned;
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
        resource_version: s.metadata.resource_version.clone(),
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
        resource_version: c.metadata.resource_version.clone(),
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

/// IP3, IP6: a running Pod's IPs, node, owner and phase. Finished Pods are left out.
pub fn pod_ips(p: Pod) -> Option<IpEntry> {
    let (namespace, name) = ns_name(&p.metadata);
    let status = p.status.unwrap_or_default();
    let phase = status.phase.unwrap_or_default();
    if matches!(phase.as_str(), "Succeeded" | "Failed") {
        return None;
    }
    let mut ips: Vec<String> = status
        .pod_ips
        .unwrap_or_default()
        .into_iter()
        .map(|i| i.ip)
        .collect();
    if ips.is_empty() {
        ips.extend(status.pod_ip);
    }
    // Pods on the host network share the node's IP; that's still useful to find.
    let host = p
        .spec
        .as_ref()
        .and_then(|s| s.host_network)
        .unwrap_or(false);
    let label = if host { "host network" } else { "Pod IP" };
    let addresses: Vec<Address> = ips.into_iter().map(|ip| Address { ip, label }).collect();
    if addresses.is_empty() {
        return None;
    }
    let hash = p
        .metadata
        .labels
        .as_ref()
        .and_then(|l| l.get("pod-template-hash"))
        .map(String::as_str);
    let mut facts = Vec::new();
    if let Some(node) = p.spec.and_then(|s| s.node_name) {
        facts.push(format!("on {node}"));
    }
    let owner = p
        .metadata
        .owner_references
        .as_ref()
        .and_then(|o| o.iter().find(|r| r.controller == Some(true)).or(o.first()));
    if let Some(o) = owner {
        facts.push(pod_owner(&o.kind, &o.name, hash));
    }
    if !phase.is_empty() {
        facts.push(phase);
    }
    Some(IpEntry {
        kind: IpKind::Pod,
        namespace: Some(namespace),
        name,
        addresses,
        facts,
    })
}

/// IP1: cluster IPs, external IPs and load balancer ingress IPs.
pub fn service_ips(s: Service) -> Option<IpEntry> {
    let (namespace, name) = ns_name(&s.metadata);
    let spec = s.spec.unwrap_or_default();
    let mut addresses = Vec::new();
    let mut push = |ip: String, label: &'static str| {
        if !ip.is_empty() && ip != "None" && !addresses.iter().any(|a: &Address| a.ip == ip) {
            addresses.push(Address { ip, label });
        }
    };
    let cluster = spec.cluster_ips.unwrap_or_default();
    if cluster.is_empty() {
        spec.cluster_ip
            .into_iter()
            .for_each(|ip| push(ip, "cluster IP"));
    } else {
        cluster.into_iter().for_each(|ip| push(ip, "cluster IP"));
    }
    for ip in spec.external_ips.unwrap_or_default() {
        push(ip, "external IP");
    }
    let ingress = s
        .status
        .and_then(|st| st.load_balancer)
        .and_then(|lb| lb.ingress)
        .unwrap_or_default();
    for ip in ingress.into_iter().filter_map(|i| i.ip) {
        push(ip, "load balancer");
    }
    if addresses.is_empty() {
        return None;
    }
    Some(IpEntry {
        kind: IpKind::Service,
        namespace: Some(namespace),
        name,
        addresses,
        facts: spec.type_.into_iter().collect(),
    })
}

/// IP1: a Node's internal and external IPs.
pub fn node_ips(n: Node) -> Option<IpEntry> {
    let name = n.metadata.name.unwrap_or_default();
    let addresses: Vec<Address> = n
        .status
        .and_then(|s| s.addresses)
        .unwrap_or_default()
        .into_iter()
        .filter_map(|a| {
            let label = match a.type_.as_str() {
                "InternalIP" => "InternalIP",
                "ExternalIP" => "ExternalIP",
                _ => return None,
            };
            Some(Address {
                ip: a.address,
                label,
            })
        })
        .collect();
    if addresses.is_empty() {
        return None;
    }
    Some(IpEntry {
        kind: IpKind::Node,
        namespace: None,
        name,
        addresses,
        facts: Vec::new(),
    })
}

/// Live updates: what a watched object changes in the snapshot. An object the snapshot
/// doesn't keep (e.g. a finished Pod) is gone from it. Never a Secret (LU2).
pub fn snap_change(res: &ResType, deleted: bool, o: DynamicObject) -> Option<SnapChange> {
    let (namespace, name) = ns_name(&o.metadata);
    let is = |r: ResType| *res == r;
    let ip_kind = if is(ResType::pods()) {
        Some(IpKind::Pod)
    } else if is(ResType::services()) {
        Some(IpKind::Service)
    } else if is(ResType::nodes()) {
        Some(IpKind::Node)
    } else {
        None
    };
    if let Some(kind) = ip_kind {
        let entry = match kind {
            _ if deleted => None,
            IpKind::Pod => pod_ips(typed(o)?),
            IpKind::Service => service_ips(typed(o)?),
            IpKind::Node => node_ips(typed(o)?),
        };
        return Some(entry.map(SnapChange::Ip).unwrap_or(SnapChange::IpGone {
            kind,
            namespace: (kind != IpKind::Node).then_some(namespace),
            name,
        }));
    }
    let gone = |kind| SnapChange::Gone(ResourceRef::new(kind, namespace, name));
    if is(ResType::config_maps()) {
        return Some(if deleted {
            gone(Kind::ConfigMap)
        } else {
            SnapChange::ConfigMap(config_map(typed(o)?))
        });
    }
    let kind = [
        Kind::Deployment,
        Kind::StatefulSet,
        Kind::DaemonSet,
        Kind::CronJob,
        Kind::Job,
    ]
    .into_iter()
    .find(|k| ResType::for_kind(*k).is_some_and(is))?;
    let workload = match kind {
        _ if deleted => None,
        Kind::Deployment => Some(deployment(typed(o)?)),
        Kind::StatefulSet => Some(stateful_set(typed(o)?)),
        Kind::DaemonSet => Some(daemon_set(typed(o)?)),
        Kind::CronJob => Some(cron_job(typed(o)?)),
        _ => job(typed(o)?),
    };
    Some(match workload {
        Some(w) => SnapChange::Workload(w),
        None => gone(kind),
    })
}

fn typed<K: DeserializeOwned>(o: DynamicObject) -> Option<K> {
    serde_json::from_value(serde_json::to_value(o).ok()?).ok()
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

    fn pod(json: &str) -> Pod {
        serde_json::from_str(json).unwrap()
    }

    #[test]
    fn running_pod_has_ips_node_and_deployment_owner() {
        let e = pod_ips(pod(r#"{
            "metadata": {"name": "api-5d9c7b-x1", "namespace": "app",
                "labels": {"pod-template-hash": "5d9c7b"},
                "ownerReferences": [{"apiVersion": "apps/v1", "kind": "ReplicaSet",
                    "name": "api-5d9c7b", "uid": "u", "controller": true}]},
            "spec": {"nodeName": "node-a", "containers": []},
            "status": {"phase": "Running", "podIP": "10.42.0.7",
                "podIPs": [{"ip": "10.42.0.7"}, {"ip": "fd00::7"}]}
        }"#))
        .unwrap();
        assert_eq!(e.kind, IpKind::Pod);
        assert_eq!(e.key(), "app/api-5d9c7b-x1");
        let ips: Vec<&str> = e.addresses.iter().map(|a| a.ip.as_str()).collect();
        assert_eq!(ips, vec!["10.42.0.7", "fd00::7"]);
        assert_eq!(e.facts, vec!["on node-a", "deploy/api", "Running"]);
    }

    #[test]
    fn finished_and_unscheduled_pods_are_skipped() {
        let done = r#"{"metadata": {"name": "j", "namespace": "a"},
            "status": {"phase": "Succeeded", "podIP": "10.0.0.1"}}"#;
        assert!(pod_ips(pod(done)).is_none());
        let pending = r#"{"metadata": {"name": "p", "namespace": "a"},
            "status": {"phase": "Pending"}}"#;
        assert!(pod_ips(pod(pending)).is_none());
    }

    #[test]
    fn service_ips_skip_headless_and_duplicates() {
        let s: Service = serde_json::from_str(
            r#"{"metadata": {"name": "web", "namespace": "a"},
                "spec": {"type": "LoadBalancer", "clusterIP": "10.96.0.5",
                    "clusterIPs": ["10.96.0.5"], "externalIPs": ["203.0.113.9"]},
                "status": {"loadBalancer": {"ingress": [{"ip": "203.0.113.9"},
                    {"ip": "198.51.100.4"}, {"hostname": "lb.example.com"}]}}}"#,
        )
        .unwrap();
        let e = service_ips(s).unwrap();
        let got: Vec<(&str, &str)> = e
            .addresses
            .iter()
            .map(|a| (a.ip.as_str(), a.label))
            .collect();
        assert_eq!(
            got,
            vec![
                ("10.96.0.5", "cluster IP"),
                ("203.0.113.9", "external IP"),
                ("198.51.100.4", "load balancer"),
            ]
        );
        assert_eq!(e.facts, vec!["LoadBalancer"]);
        let headless: Service = serde_json::from_str(
            r#"{"metadata": {"name": "h", "namespace": "a"}, "spec": {"clusterIP": "None"}}"#,
        )
        .unwrap();
        assert!(service_ips(headless).is_none());
    }

    #[test]
    fn node_ips_keep_internal_and_external_only() {
        let n: Node = serde_json::from_str(
            r#"{"metadata": {"name": "node-a"},
                "status": {"addresses": [{"type": "InternalIP", "address": "192.168.1.10"},
                    {"type": "Hostname", "address": "node-a"},
                    {"type": "ExternalIP", "address": "203.0.113.20"}]}}"#,
        )
        .unwrap();
        let e = node_ips(n).unwrap();
        assert_eq!(e.namespace, None);
        assert_eq!(e.key(), "/node-a");
        let labels: Vec<&str> = e.addresses.iter().map(|a| a.label).collect();
        assert_eq!(labels, vec!["InternalIP", "ExternalIP"]);
    }

    fn dynamic(json: &str) -> DynamicObject {
        serde_json::from_str(json).unwrap()
    }

    #[test]
    fn watched_objects_become_snapshot_changes() {
        let cm = r#"{"apiVersion": "v1", "kind": "ConfigMap",
            "metadata": {"name": "c", "namespace": "a"}, "data": {"k": "v"}}"#;
        let res = ResType::config_maps();
        assert!(matches!(
            snap_change(&res, false, dynamic(cm)),
            Some(SnapChange::ConfigMap(c)) if c.name == "c" && c.data.len() == 1
        ));
        assert!(matches!(
            snap_change(&res, true, dynamic(cm)),
            Some(SnapChange::Gone(r)) if r == ResourceRef::new(Kind::ConfigMap, "a", "c")
        ));
        // A Pod that finished leaves the snapshot, as it would on a refresh.
        let done = r#"{"apiVersion": "v1", "kind": "Pod",
            "metadata": {"name": "p", "namespace": "a"},
            "status": {"phase": "Succeeded", "podIP": "10.0.0.1"}}"#;
        assert!(matches!(
            snap_change(&ResType::pods(), false, dynamic(done)),
            Some(SnapChange::IpGone {
                kind: IpKind::Pod,
                ..
            })
        ));
        let deploy = r#"{"apiVersion": "apps/v1", "kind": "Deployment",
            "metadata": {"name": "d", "namespace": "a"},
            "spec": {"selector": {}, "template": {"spec": {"containers": []}}}}"#;
        assert!(matches!(
            snap_change(&ResType::deployments(), false, dynamic(deploy)),
            Some(SnapChange::Workload(w)) if w.kind == Kind::Deployment
        ));
    }
}
