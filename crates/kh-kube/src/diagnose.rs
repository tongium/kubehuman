//! Reads and rollback for [diagnose](../../../intent/diagnose/spec.md). The rollback is
//! called only from an action the user confirmed (manage M1).

use std::sync::Arc;

use futures::channel::oneshot;
use kh_core::browse::{RawObject, ResType};
use kube::Client;
use kube::api::{Api, DynamicObject, ListParams, PostParams};

use crate::error::{self, ErrorKind, KhError};
use crate::manage::{WriteResult, write_error};
use crate::{Backend, KubeConfigs};

pub type ObjectsResult = oneshot::Receiver<Result<Vec<RawObject>, KhError>>;

/// DG5: a Deployment to put back to an earlier revision.
#[derive(Debug)]
pub struct RollBack {
    pub context: String,
    pub namespace: String,
    pub name: String,
    pub replica_set: String,
    /// The current revision the user saw; refused if it changed since.
    pub shown: i64,
}

impl Backend {
    /// DG1: the events about one object.
    pub fn events(
        &self,
        configs: &KubeConfigs,
        context: String,
        obj: Arc<RawObject>,
    ) -> ObjectsResult {
        let (tx, rx) = oneshot::channel();
        let kubeconfig = (*configs.config).clone();
        let clients = self.clients.clone();
        self.runtime.spawn(async move {
            let res = async {
                let client = crate::cached_client(&clients, kubeconfig, &context).await?;
                let ns = obj.namespace.as_deref().unwrap_or("default");
                let params = ListParams::default().fields(&event_selector(&obj));
                list(client, ns, &ResType::events(), params).await
            }
            .await;
            let _ = tx.send(res);
        });
        rx
    }

    /// DG3: the ReplicaSets a Deployment's selector picks.
    pub fn revisions(
        &self,
        configs: &KubeConfigs,
        context: String,
        deployment: Arc<RawObject>,
    ) -> ObjectsResult {
        let (tx, rx) = oneshot::channel();
        let kubeconfig = (*configs.config).clone();
        let clients = self.clients.clone();
        self.runtime.spawn(async move {
            let res = async {
                let Some(selector) = kh_core::rollout::selector(&deployment) else {
                    return Ok(Vec::new());
                };
                let client = crate::cached_client(&clients, kubeconfig, &context).await?;
                let ns = deployment.namespace.as_deref().unwrap_or_default();
                let params = ListParams::default().labels(&selector);
                list(client, ns, &ResType::replica_sets(), params).await
            }
            .await;
            let _ = tx.send(res);
        });
        rx
    }

    /// DG5: `kubectl rollout undo --to-revision`.
    pub fn roll_back(&self, configs: &KubeConfigs, to: RollBack) -> WriteResult {
        let (tx, rx) = oneshot::channel();
        let kubeconfig = (*configs.config).clone();
        let clients = self.clients.clone();
        self.runtime.spawn(async move {
            let res = async {
                let client = crate::cached_client(&clients, kubeconfig, &to.context).await?;
                let api = |r: &ResType| -> Api<DynamicObject> {
                    let ar = crate::browse::api_resource(r);
                    Api::namespaced_with(client.clone(), &to.namespace, &ar)
                };
                let deployments = api(&ResType::deployments());
                let fresh = deployments
                    .get(&to.name)
                    .await
                    .map_err(|e| error::classify(&e))?;
                let replica_set = api(&ResType::replica_sets())
                    .get(&to.replica_set)
                    .await
                    .map_err(|e| error::classify(&e))?;
                let other = |e: serde_json::Error| KhError::new(ErrorKind::Other, e.to_string());
                let body = kh_core::diagnose::roll_back_body(
                    serde_json::to_value(fresh).map_err(other)?,
                    &serde_json::to_value(replica_set).map_err(other)?,
                    to.shown,
                )
                .map_err(|e| KhError::new(ErrorKind::Other, e))?;
                let body: DynamicObject = serde_json::from_value(body).map_err(other)?;
                deployments
                    .replace(&to.name, &PostParams::default(), &body)
                    .await
                    .map(|_| None)
                    .map_err(|e| write_error(&e))
            }
            .await;
            let _ = tx.send(res);
        });
        rx
    }
}

async fn list(
    client: Client,
    namespace: &str,
    res: &ResType,
    params: ListParams,
) -> Result<Vec<RawObject>, KhError> {
    let ar = crate::browse::api_resource(res);
    let api: Api<DynamicObject> = Api::namespaced_with(client, namespace, &ar);
    let found = api.list(&params).await.map_err(|e| error::classify(&e))?;
    Ok(found
        .items
        .into_iter()
        .filter_map(|o| serde_json::to_value(o).ok())
        .filter_map(|v| RawObject::from_json(v, &ar.kind, &ar.api_version))
        .collect())
}

/// The UID tells a recreated object from its namesake. The kubelet reports a Node's name
/// as its UID, so a Node goes without.
fn event_selector(obj: &RawObject) -> String {
    let mut s = format!(
        "involvedObject.kind={},involvedObject.name={}",
        obj.kind, obj.name
    );
    if obj.kind != "Node"
        && let Some(uid) = obj.body.pointer("/metadata/uid").and_then(|v| v.as_str())
    {
        s.push_str(&format!(",involvedObject.uid={uid}"));
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selects_an_objects_events() {
        let obj = |kind: &str| {
            let body = serde_json::json!({"metadata": {"name": "x", "uid": "u-1"}});
            RawObject::from_json(body, kind, "v1").unwrap()
        };
        assert_eq!(
            event_selector(&obj("Pod")),
            "involvedObject.kind=Pod,involvedObject.name=x,involvedObject.uid=u-1"
        );
        assert_eq!(
            event_selector(&obj("Node")),
            "involvedObject.kind=Node,involvedObject.name=x"
        );
    }
}
