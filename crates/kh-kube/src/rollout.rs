//! Reads for [rollout-watch](../../../intent/rollout-watch/spec.md) RW2. Read-only.

use futures::channel::oneshot;

use kh_core::browse::{RawObject, ResType};
use kube::api::{Api, DynamicObject, ListParams};

use crate::error::{self, ErrorKind, KhError};
use crate::{Backend, KubeConfigs};

/// RW2: the workload as read now, and the pods its selector picks.
pub struct RolloutRead {
    pub object: RawObject,
    pub pods: Vec<RawObject>,
}

pub type RolloutResult = oneshot::Receiver<Result<RolloutRead, KhError>>;

impl Backend {
    /// RW2: `get` one Deployment or StatefulSet, then `list` its pods by selector.
    pub fn rollout_status(
        &self,
        configs: &KubeConfigs,
        context: String,
        res: ResType,
        namespace: String,
        name: String,
    ) -> RolloutResult {
        let (tx, rx) = oneshot::channel();
        let kubeconfig = (*configs.config).clone();
        let clients = self.clients.clone();
        self.runtime.spawn(async move {
            let res = async {
                if res != ResType::deployments() && res != ResType::stateful_sets() {
                    return Err(KhError::new(
                        ErrorKind::Other,
                        format!("{} rollouts can't be watched.", res.kind),
                    ));
                }
                let client = crate::cached_client(&clients, kubeconfig, &context).await?;
                let ar = crate::browse::api_resource(&res);
                let api: Api<DynamicObject> = Api::namespaced_with(client.clone(), &namespace, &ar);
                let obj = api.get(&name).await.map_err(|e| error::classify(&e))?;
                let object = serde_json::to_value(obj)
                    .ok()
                    .and_then(|v| RawObject::from_json(v, &ar.kind, &ar.api_version))
                    .ok_or_else(|| KhError::new(ErrorKind::Other, "Unexpected object."))?;
                let Some(selector) = kh_core::rollout::selector(&object) else {
                    return Ok(RolloutRead {
                        object,
                        pods: Vec::new(),
                    });
                };
                let pods_ar = crate::browse::api_resource(&ResType::pods());
                let pods: Api<DynamicObject> = Api::namespaced_with(client, &namespace, &pods_ar);
                let list = pods
                    .list(&ListParams::default().labels(&selector))
                    .await
                    .map_err(|e| error::classify(&e))?;
                let mut pods: Vec<RawObject> = list
                    .items
                    .into_iter()
                    .filter_map(|o| serde_json::to_value(o).ok())
                    .filter_map(|v| RawObject::from_json(v, &pods_ar.kind, &pods_ar.api_version))
                    .collect();
                pods.sort_by(|a, b| a.name.cmp(&b.name));
                Ok(RolloutRead { object, pods })
            }
            .await;
            let _ = tx.send(res);
        });
        rx
    }
}
