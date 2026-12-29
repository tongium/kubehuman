//! Fetch and writes for [manage](../../../intent/manage/spec.md) M4–M13 and
//! [workload-actions](../../../intent/workload-actions/spec.md). Writes are called only
//! from a Save or action the user confirmed (M1).

use futures::channel::oneshot;
use std::sync::Arc;

use k8s_openapi::api::autoscaling::v1::Scale;
use k8s_openapi::api::batch::v1::{CronJob, Job};
use k8s_openapi::api::core::v1::{ConfigMap, Secret};
use k8s_openapi::apimachinery::pkg::apis::meta::v1::{ObjectMeta, OwnerReference};
use kh_core::Kind;
use kh_core::browse::{RawObject, ResType};
use kube::api::{Api, DynamicObject, Patch, PatchParams, PostParams};
use serde::ser::{Serialize, SerializeMap, Serializer};
use zeroize::Zeroizing;

use crate::error::{self, ErrorKind, KhError};
use crate::{Backend, KubeConfigs};

/// `Some(name)` when the write created an object (M13).
pub type WriteResult = oneshot::Receiver<Result<Option<String>, KhError>>;

pub type GetResult = oneshot::Receiver<Result<Arc<RawObject>, KhError>>;

/// M9: one ConfigMap or Secret key's new value. `Debug` never shows the value.
pub struct KeyEdit {
    /// `Kind::Secret` or `Kind::ConfigMap`.
    pub kind: Kind,
    pub context: String,
    pub namespace: String,
    pub name: String,
    pub key: String,
    /// Plain text; for a Secret it's encoded and zeroized by [`Backend::set_key`].
    pub value: Zeroizing<String>,
    pub resource_version: Option<String>,
}

impl std::fmt::Debug for KeyEdit {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("KeyEdit")
            .field("kind", &self.kind)
            .field("namespace", &self.namespace)
            .field("name", &self.name)
            .field("key", &self.key)
            .finish_non_exhaustive()
    }
}

/// M8b: one ConfigMap or Secret key to remove.
#[derive(Debug)]
pub struct KeyDelete {
    /// `Kind::Secret` or `Kind::ConfigMap`.
    pub kind: Kind,
    pub context: String,
    pub namespace: String,
    pub name: String,
    pub key: String,
    /// A ConfigMap `binaryData` key.
    pub binary: bool,
    pub resource_version: Option<String>,
}

/// Set-image SI5: one container's new image.
#[derive(Debug)]
pub struct ImageEdit {
    pub context: String,
    /// A Deployment, StatefulSet or CronJob.
    pub res: ResType,
    pub namespace: String,
    pub name: String,
    pub container: String,
    pub image: String,
    /// The image the Summary showed; the write is refused if it changed since.
    pub current: String,
}

/// Workload-actions WA7: a new replica count.
#[derive(Debug)]
pub struct ScaleEdit {
    pub context: String,
    /// A Deployment or StatefulSet.
    pub res: ResType,
    pub namespace: String,
    pub name: String,
    pub replicas: i32,
    /// The count the dialog showed; the write is refused if it changed since.
    pub current: i32,
}

impl Backend {
    /// M4: one object, fresh, for the YAML editor. Only the M4 kinds, never a Secret (B4).
    pub fn get_object(
        &self,
        configs: &KubeConfigs,
        context: String,
        res: ResType,
        namespace: Option<String>,
        name: String,
    ) -> GetResult {
        let (tx, rx) = oneshot::channel();
        let kubeconfig = (*configs.config).clone();
        let clients = self.clients.clone();
        self.runtime.spawn(async move {
            let res = async {
                if !res.yaml_editable() {
                    return Err(read_only(&res));
                }
                let client = crate::cached_client(&clients, kubeconfig, &context).await?;
                let ar = crate::browse::api_resource(&res);
                let api: Api<DynamicObject> = match (&namespace, res.namespaced) {
                    (Some(ns), true) => Api::namespaced_with(client, ns, &ar),
                    _ => Api::all_with(client, &ar),
                };
                let obj = api.get(&name).await.map_err(|e| error::classify(&e))?;
                let body = serde_json::to_value(obj)
                    .map_err(|e| KhError::new(ErrorKind::Other, e.to_string()))?;
                let api_version = if res.group.is_empty() {
                    res.version.clone()
                } else {
                    format!("{}/{}", res.group, res.version)
                };
                RawObject::from_json(body, &res.kind, &api_version)
                    .map(Arc::new)
                    .ok_or_else(|| KhError::new(ErrorKind::Other, "Unexpected object."))
            }
            .await;
            let _ = tx.send(res);
        });
        rx
    }

    /// M5–M6: replaces one object with the edited body. Its `resourceVersion` makes the
    /// server refuse the write if the object changed since it was loaded.
    pub fn replace_object(
        &self,
        configs: &KubeConfigs,
        context: String,
        res: ResType,
        body: serde_json::Value,
    ) -> WriteResult {
        let (tx, rx) = oneshot::channel();
        let kubeconfig = (*configs.config).clone();
        let clients = self.clients.clone();
        self.runtime.spawn(async move {
            let res = async {
                // M4: only some kinds; Secrets never (B4).
                if !res.yaml_editable() {
                    return Err(read_only(&res));
                }
                let client = crate::cached_client(&clients, kubeconfig, &context).await?;
                let obj: DynamicObject = serde_json::from_value(body)
                    .map_err(|e| KhError::new(ErrorKind::Other, e.to_string()))?;
                let name = obj.metadata.name.clone().unwrap_or_default();
                let ar = crate::browse::api_resource(&res);
                let api: Api<DynamicObject> = match (&obj.metadata.namespace, res.namespaced) {
                    (Some(ns), true) => Api::namespaced_with(client, ns, &ar),
                    _ => Api::all_with(client, &ar),
                };
                api.replace(&name, &PostParams::default(), &obj)
                    .await
                    .map(|_| None)
                    .map_err(|e| write_error(&e))
            }
            .await;
            let _ = tx.send(res);
        });
        rx
    }

    /// M9: sets one key of a ConfigMap or Secret. A Secret value is encoded here and the
    /// buffers are zeroized. Never logged.
    pub fn set_key(&self, configs: &KubeConfigs, edit: KeyEdit) -> WriteResult {
        let (tx, rx) = oneshot::channel();
        let kubeconfig = (*configs.config).clone();
        let clients = self.clients.clone();
        self.runtime.spawn(async move {
            let res = async {
                let KeyEdit {
                    kind,
                    context,
                    namespace,
                    name,
                    key,
                    value,
                    resource_version,
                } = edit;
                let client = crate::cached_client(&clients, kubeconfig, &context).await?;
                let secret = match kind {
                    Kind::Secret => true,
                    Kind::ConfigMap => false,
                    _ => return Err(KhError::new(ErrorKind::Other, "Only keys can be set.")),
                };
                let patch = KeyPatch {
                    resource_version: resource_version.as_deref(),
                    key: &key,
                    encoded: if secret {
                        kh_core::manage::encode_secret(&value)
                    } else {
                        value
                    },
                };
                if !secret {
                    let api: Api<ConfigMap> = Api::namespaced(client, &namespace);
                    return api
                        .patch(&name, &PatchParams::default(), &Patch::Merge(&patch))
                        .await
                        .map(|_| None)
                        .map_err(|e| write_error(&e));
                }
                let api: Api<Secret> = Api::namespaced(client, &namespace);
                let updated = api
                    .patch(&name, &PatchParams::default(), &Patch::Merge(&patch))
                    .await
                    .map_err(|e| write_error(&e))?;
                // The reply carries every value: move them into zeroizing holders and drop.
                drop(crate::convert::secret(updated));
                Ok(None)
            }
            .await;
            let _ = tx.send(res);
        });
        rx
    }

    /// M8b: removes one key of a ConfigMap or Secret.
    pub fn delete_key(&self, configs: &KubeConfigs, del: KeyDelete) -> WriteResult {
        let (tx, rx) = oneshot::channel();
        let kubeconfig = (*configs.config).clone();
        let clients = self.clients.clone();
        self.runtime.spawn(async move {
            let res = async {
                let client = crate::cached_client(&clients, kubeconfig, &del.context).await?;
                let patch = delete_key_patch(&del);
                let pp = PatchParams::default();
                match del.kind {
                    Kind::ConfigMap => {
                        let api: Api<ConfigMap> = Api::namespaced(client, &del.namespace);
                        api.patch(&del.name, &pp, &Patch::Merge(&patch))
                            .await
                            .map_err(|e| write_error(&e))?;
                    }
                    Kind::Secret => {
                        let api: Api<Secret> = Api::namespaced(client, &del.namespace);
                        let updated = api
                            .patch(&del.name, &pp, &Patch::Merge(&patch))
                            .await
                            .map_err(|e| write_error(&e))?;
                        // The reply carries every value: move them into zeroizing holders.
                        drop(crate::convert::secret(updated));
                    }
                    _ => return Err(KhError::new(ErrorKind::Other, "Only keys can be deleted.")),
                }
                Ok(None)
            }
            .await;
            let _ = tx.send(res);
        });
        rx
    }

    /// M12: `kubectl rollout restart` for one Deployment or StatefulSet.
    pub fn restart(
        &self,
        configs: &KubeConfigs,
        context: String,
        res: ResType,
        namespace: String,
        name: String,
    ) -> WriteResult {
        let (tx, rx) = oneshot::channel();
        let kubeconfig = (*configs.config).clone();
        let clients = self.clients.clone();
        self.runtime.spawn(async move {
            let res = async {
                if res != ResType::deployments() && res != ResType::stateful_sets() {
                    return Err(KhError::new(
                        ErrorKind::Other,
                        format!("{} can't be restarted here.", res.kind),
                    ));
                }
                let client = crate::cached_client(&clients, kubeconfig, &context).await?;
                let ar = crate::browse::api_resource(&res);
                let api: Api<DynamicObject> = Api::namespaced_with(client, &namespace, &ar);
                let now = jiff::Timestamp::now().strftime("%Y-%m-%dT%H:%M:%SZ");
                api.patch(
                    &name,
                    &PatchParams::default(),
                    &Patch::Merge(&restart_patch(&now.to_string())),
                )
                .await
                .map(|_| None)
                .map_err(|e| write_error(&e))
            }
            .await;
            let _ = tx.send(res);
        });
        rx
    }

    /// Set-image SI5: `kubectl set image` for one container, pinned to the version shown.
    pub fn set_image(&self, configs: &KubeConfigs, edit: ImageEdit) -> WriteResult {
        let (tx, rx) = oneshot::channel();
        let kubeconfig = (*configs.config).clone();
        let clients = self.clients.clone();
        self.runtime.spawn(async move {
            let res = async {
                let pod_spec = pod_spec_path(&edit.res).ok_or_else(|| {
                    KhError::new(
                        ErrorKind::Other,
                        format!("{} images can't be changed here.", edit.res.kind),
                    )
                })?;
                let client = crate::cached_client(&clients, kubeconfig, &edit.context).await?;
                let ar = crate::browse::api_resource(&edit.res);
                let api: Api<DynamicObject> = Api::namespaced_with(client, &edit.namespace, &ar);
                // SI5: status updates bump `resourceVersion` during a rollout, so the
                // check is on the image itself, against a fresh copy pinned below.
                let fresh = api.get(&edit.name).await.map_err(|e| error::classify(&e))?;
                let body = serde_json::to_value(&fresh)
                    .map_err(|e| KhError::new(ErrorKind::Other, e.to_string()))?;
                if container_image(&body, pod_spec, &edit.container) != Some(edit.current.as_str())
                {
                    return Err(KhError::new(
                        ErrorKind::Other,
                        "The image changed since it was shown. Cancel and look again.",
                    ));
                }
                let rv = fresh.metadata.resource_version.as_deref();
                let patch = image_patch(&edit, rv).expect("kind checked");
                api.patch(
                    &edit.name,
                    &PatchParams::default(),
                    &Patch::Strategic(&patch),
                )
                .await
                .map(|_| None)
                .map_err(|e| write_error(&e))
            }
            .await;
            let _ = tx.send(res);
        });
        rx
    }

    /// Workload-actions WA3: suspends or resumes a CronJob.
    pub fn set_suspend(
        &self,
        configs: &KubeConfigs,
        context: String,
        namespace: String,
        name: String,
        suspend: bool,
    ) -> WriteResult {
        let (tx, rx) = oneshot::channel();
        let kubeconfig = (*configs.config).clone();
        let clients = self.clients.clone();
        self.runtime.spawn(async move {
            let res = async {
                let client = crate::cached_client(&clients, kubeconfig, &context).await?;
                let api: Api<CronJob> = Api::namespaced(client, &namespace);
                let patch = serde_json::json!({ "spec": { "suspend": suspend } });
                api.patch(&name, &PatchParams::default(), &Patch::Merge(&patch))
                    .await
                    .map(|_| None)
                    .map_err(|e| write_error(&e))
            }
            .await;
            let _ = tx.send(res);
        });
        rx
    }

    /// Workload-actions WA7: `kubectl scale --current-replicas`, through the `scale`
    /// subresource.
    pub fn scale(&self, configs: &KubeConfigs, edit: ScaleEdit) -> WriteResult {
        let (tx, rx) = oneshot::channel();
        let kubeconfig = (*configs.config).clone();
        let clients = self.clients.clone();
        self.runtime.spawn(async move {
            let res = async {
                if edit.res != ResType::deployments() && edit.res != ResType::stateful_sets() {
                    return Err(KhError::new(
                        ErrorKind::Other,
                        format!("{} can't be scaled here.", edit.res.kind),
                    ));
                }
                let client = crate::cached_client(&clients, kubeconfig, &edit.context).await?;
                let ar = crate::browse::api_resource(&edit.res);
                let api: Api<DynamicObject> = Api::namespaced_with(client, &edit.namespace, &ar);
                let fresh = api
                    .get_scale(&edit.name)
                    .await
                    .map_err(|e| error::classify(&e))?;
                let patch = scale_patch(&fresh, &edit)?;
                api.patch_scale(&edit.name, &PatchParams::default(), &Patch::Merge(&patch))
                    .await
                    .map(|_| None)
                    .map_err(|e| write_error(&e))
            }
            .await;
            let _ = tx.send(res);
        });
        rx
    }

    /// M13: `kubectl create job --from=cronjob/<name>`. Returns the new Job's name.
    pub fn run_cron_job(
        &self,
        configs: &KubeConfigs,
        context: String,
        namespace: String,
        name: String,
    ) -> WriteResult {
        let (tx, rx) = oneshot::channel();
        let kubeconfig = (*configs.config).clone();
        let clients = self.clients.clone();
        self.runtime.spawn(async move {
            let res = async {
                let client = crate::cached_client(&clients, kubeconfig, &context).await?;
                let crons: Api<CronJob> = Api::namespaced(client.clone(), &namespace);
                let cj = crons.get(&name).await.map_err(|e| error::classify(&e))?;
                let job = job_from_cron(&cj).ok_or_else(|| {
                    KhError::new(ErrorKind::Other, "The CronJob has no job template.")
                })?;
                let jobs: Api<Job> = Api::namespaced(client, &namespace);
                let created = jobs
                    .create(&PostParams::default(), &job)
                    .await
                    .map_err(|e| write_error(&e))?;
                Ok(created.metadata.name)
            }
            .await;
            let _ = tx.send(res);
        });
        rx
    }
}

fn read_only(res: &ResType) -> KhError {
    KhError::new(
        ErrorKind::Other,
        format!("{} can't be edited as YAML here.", res.kind),
    )
}

/// M8b: `{"metadata":{"resourceVersion":…},"data":{key:null}}` (`binaryData` for a binary
/// ConfigMap key).
fn delete_key_patch(del: &KeyDelete) -> serde_json::Value {
    let field = if del.binary && del.kind == Kind::ConfigMap {
        "binaryData"
    } else {
        "data"
    };
    let mut patch = serde_json::json!({ field: { del.key.as_str(): null } });
    if let Some(rv) = &del.resource_version {
        patch["metadata"] = serde_json::json!({ "resourceVersion": rv });
    }
    patch
}

/// M12: the annotation `kubectl rollout restart` sets.
fn restart_patch(now: &str) -> serde_json::Value {
    serde_json::json!({
        "spec": { "template": { "metadata": { "annotations": {
            "kubectl.kubernetes.io/restartedAt": now
        }}}}
    })
}

/// Workload-actions WA7: the patch for a scale just read, pinned to its `resourceVersion`.
/// Refused if its count is no longer the one shown.
fn scale_patch(fresh: &Scale, edit: &ScaleEdit) -> Result<serde_json::Value, KhError> {
    // The API leaves out a count of 0.
    let now = fresh.spec.as_ref().and_then(|s| s.replicas).unwrap_or(0);
    if now != edit.current {
        return Err(KhError::new(
            ErrorKind::Other,
            format!(
                "The replica count changed to {now} since it was shown. Cancel and look again."
            ),
        ));
    }
    let mut patch = serde_json::json!({ "spec": { "replicas": edit.replicas } });
    if let Some(rv) = &fresh.metadata.resource_version {
        patch["metadata"] = serde_json::json!({ "resourceVersion": rv });
    }
    Ok(patch)
}

/// Set-image SI5: the strategic merge patch `kubectl set image` sends (containers merge by
/// name), plus the `resourceVersion`. `None` for kinds outside SI1.
fn image_patch(edit: &ImageEdit, resource_version: Option<&str>) -> Option<serde_json::Value> {
    let pod_spec = serde_json::json!({ "containers": [
        { "name": edit.container, "image": edit.image }
    ]});
    let template = serde_json::json!({ "template": { "spec": pod_spec } });
    let spec = if edit.res == ResType::cron_jobs() {
        serde_json::json!({ "jobTemplate": { "spec": template } })
    } else if edit.res == ResType::deployments() || edit.res == ResType::stateful_sets() {
        template
    } else {
        return None;
    };
    let mut patch = serde_json::json!({ "spec": spec });
    if let Some(rv) = resource_version {
        patch["metadata"] = serde_json::json!({ "resourceVersion": rv });
    }
    Some(patch)
}

/// SI5: where a kind keeps its pod spec. `None` for kinds outside SI1.
fn pod_spec_path(res: &ResType) -> Option<&'static str> {
    if *res == ResType::cron_jobs() {
        Some("/spec/jobTemplate/spec/template/spec")
    } else if *res == ResType::deployments() || *res == ResType::stateful_sets() {
        Some("/spec/template/spec")
    } else {
        None
    }
}

/// The image of the app container named `container`.
fn container_image<'a>(
    body: &'a serde_json::Value,
    pod_spec: &str,
    container: &str,
) -> Option<&'a str> {
    body.pointer(pod_spec)?
        .get("containers")?
        .as_array()?
        .iter()
        .find(|c| c.get("name").and_then(|n| n.as_str()) == Some(container))?
        .get("image")?
        .as_str()
}

/// M13: the Job `kubectl create job --from=cronjob/<name>` makes, named by the server.
fn job_from_cron(cj: &CronJob) -> Option<Job> {
    let name = cj.metadata.name.as_deref()?;
    let template = cj.spec.job_template.clone();
    let meta = template.metadata.unwrap_or_default();
    let mut annotations = meta.annotations.unwrap_or_default();
    annotations.insert("cronjob.kubernetes.io/instantiate".into(), "manual".into());
    // The server adds 5 characters; Job names must fit a 63-character label.
    let base: String = name.chars().take(63 - "-manual-".len() - 5).collect();
    Some(Job {
        metadata: ObjectMeta {
            generate_name: Some(format!("{base}-manual-")),
            namespace: cj.metadata.namespace.clone(),
            labels: meta.labels,
            annotations: Some(annotations),
            owner_references: cj.metadata.uid.clone().map(|uid| {
                vec![OwnerReference {
                    api_version: "batch/v1".into(),
                    kind: "CronJob".into(),
                    name: name.into(),
                    uid,
                    controller: Some(true),
                    block_owner_deletion: None,
                }]
            }),
            ..Default::default()
        },
        spec: template.spec,
        status: None,
    })
}

/// M6: a 409 means someone else changed the object first.
pub(crate) fn write_error(e: &kube::Error) -> KhError {
    match e {
        kube::Error::Api(s) if s.code == 409 => KhError::new(
            ErrorKind::Other,
            "It changed since you opened it. Cancel, refresh and edit again.",
        ),
        _ => error::classify(e),
    }
}

/// `{"metadata":{"resourceVersion":…},"data":{key: base64}}`, serialized straight from
/// the zeroized buffer. `Debug` (needed by kube) is redacted.
struct KeyPatch<'a> {
    resource_version: Option<&'a str>,
    key: &'a str,
    encoded: Zeroizing<String>,
}

impl std::fmt::Debug for KeyPatch<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("KeyPatch")
            .field("key", &self.key)
            .field("value", &"<redacted>")
            .finish()
    }
}

impl Serialize for KeyPatch<'_> {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        struct One<'a>(&'a str, &'a str);
        impl Serialize for One<'_> {
            fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
                let mut m = s.serialize_map(Some(1))?;
                m.serialize_entry(self.0, self.1)?;
                m.end()
            }
        }
        let mut m = s.serialize_map(None)?;
        if let Some(rv) = self.resource_version {
            m.serialize_entry("metadata", &One("resourceVersion", rv))?;
        }
        m.serialize_entry("data", &One(self.key, self.encoded.as_str()))?;
        m.end()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn delete_key_shape() {
        let mut d = KeyDelete {
            kind: Kind::ConfigMap,
            context: "c".into(),
            namespace: "ns".into(),
            name: "cm".into(),
            key: "a.txt".into(),
            binary: false,
            resource_version: Some("4".into()),
        };
        assert_eq!(
            delete_key_patch(&d).to_string(),
            r#"{"data":{"a.txt":null},"metadata":{"resourceVersion":"4"}}"#
        );
        d.binary = true;
        assert_eq!(
            delete_key_patch(&d)["binaryData"]["a.txt"],
            serde_json::Value::Null
        );
        assert!(delete_key_patch(&d).get("data").is_none());
    }

    #[test]
    fn image_patch_shape() {
        let mut e = ImageEdit {
            context: "c".into(),
            res: ResType::deployments(),
            namespace: "ns".into(),
            name: "web".into(),
            container: "app".into(),
            image: "app:2".into(),
            current: "app:1".into(),
        };
        assert_eq!(
            image_patch(&e, Some("9")).unwrap(),
            serde_json::json!({"metadata":{"resourceVersion":"9"},"spec":{"template":{"spec":{"containers":[{"name":"app","image":"app:2"}]}}}})
        );
        e.res = ResType::cron_jobs();
        assert_eq!(
            image_patch(&e, None).unwrap()["spec"]["jobTemplate"]["spec"]["template"]["spec"]["containers"]
                [0]["image"],
            "app:2"
        );
        e.res = ResType::pods();
        assert!(image_patch(&e, None).is_none());
    }

    #[test]
    fn finds_a_container_image() {
        let body = serde_json::json!({"spec": {"jobTemplate": {"spec": {"template": {"spec": {
            "containers": [{"name": "a", "image": "a:1"}, {"name": "b", "image": "b:7"}]
        }}}}}});
        let path = pod_spec_path(&ResType::cron_jobs()).unwrap();
        assert_eq!(container_image(&body, path, "b"), Some("b:7"));
        assert_eq!(container_image(&body, path, "c"), None);
        assert!(pod_spec_path(&ResType::pods()).is_none());
    }

    #[test]
    fn scale_patch_is_pinned_and_checked() {
        let scale = |spec: serde_json::Value| -> Scale {
            serde_json::from_value(serde_json::json!({
                "metadata": {"name": "web", "resourceVersion": "9"}, "spec": spec
            }))
            .unwrap()
        };
        let mut e = ScaleEdit {
            context: "c".into(),
            res: ResType::deployments(),
            namespace: "ns".into(),
            name: "web".into(),
            replicas: 5,
            current: 2,
        };
        assert_eq!(
            scale_patch(&scale(serde_json::json!({"replicas": 2})), &e).unwrap(),
            serde_json::json!({"metadata": {"resourceVersion": "9"}, "spec": {"replicas": 5}})
        );
        assert!(scale_patch(&scale(serde_json::json!({"replicas": 3})), &e).is_err());
        // The API leaves out 0.
        e.current = 0;
        assert!(scale_patch(&scale(serde_json::json!({})), &e).is_ok());
    }

    #[test]
    fn restart_sets_annotation() {
        assert_eq!(
            restart_patch("2026-12-16T03:00:00Z")["spec"]["template"]["metadata"]["annotations"]["kubectl.kubernetes.io/restartedAt"],
            "2026-12-16T03:00:00Z"
        );
    }

    #[test]
    fn job_from_cron_like_kubectl() {
        let cj: CronJob = serde_json::from_value(serde_json::json!({
            "metadata": {"name": "n".repeat(70), "namespace": "jobs", "uid": "u-1"},
            "spec": {"schedule": "* * * * *", "jobTemplate": {
                "metadata": {"labels": {"app": "x"}, "annotations": {"a": "b"}},
                "spec": {"template": {"spec": {"containers": [{"name": "c", "image": "i"}], "restartPolicy": "Never"}}}
            }}
        }))
        .unwrap();
        let job = job_from_cron(&cj).unwrap();
        let gen_name = job.metadata.generate_name.clone().unwrap();
        assert_eq!(gen_name.len() + 5, 63);
        assert!(gen_name.ends_with("-manual-"));
        assert_eq!(job.metadata.namespace.as_deref(), Some("jobs"));
        assert_eq!(job.metadata.labels.unwrap()["app"], "x");
        let ann = job.metadata.annotations.unwrap();
        assert_eq!(ann["cronjob.kubernetes.io/instantiate"], "manual");
        assert_eq!(ann["a"], "b");
        let owner = &job.metadata.owner_references.unwrap()[0];
        assert_eq!(
            (owner.kind.as_str(), owner.uid.as_str()),
            ("CronJob", "u-1")
        );
        assert_eq!(owner.controller, Some(true));
        assert!(job.spec.is_some());
    }

    #[test]
    fn secret_patch_shape() {
        let p = KeyPatch {
            resource_version: Some("7"),
            key: "DB_PASSWORD",
            encoded: kh_core::manage::encode_secret("pw"),
        };
        assert_eq!(
            serde_json::to_string(&p).unwrap(),
            r#"{"metadata":{"resourceVersion":"7"},"data":{"DB_PASSWORD":"cHc="}}"#
        );
    }
}
