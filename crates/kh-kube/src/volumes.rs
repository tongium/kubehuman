//! Disk usage (volumes spec V4): the kubelet's stats summary, asked of a few nodes.

use std::collections::HashMap;

use futures::StreamExt;
use futures::channel::oneshot;
use kh_core::volumes::{VolumeStat, parse_summary};
use kube::core::Request;

use crate::{Backend, KhError, KubeConfigs, error};

/// How many nodes are asked at once.
const PARALLEL: usize = 8;

/// One node's answer: per-claim stats (`namespace/name` → stats), or why not.
pub type NodeStats = (String, Result<HashMap<String, VolumeStat>, KhError>);

impl Backend {
    /// V4: `GET /api/v1/nodes/<node>/proxy/stats/summary` for each node. A `get`, so
    /// the app stays read-only. One node failing doesn't stop the others.
    pub fn volume_stats(
        &self,
        configs: &KubeConfigs,
        context: String,
        nodes: Vec<String>,
    ) -> oneshot::Receiver<Result<Vec<NodeStats>, KhError>> {
        let (tx, rx) = oneshot::channel();
        let kubeconfig = (*configs.config).clone();
        let clients = self.clients.clone();
        self.runtime.spawn(async move {
            let res = async {
                let client = crate::cached_client(&clients, kubeconfig, &context).await?;
                let out = futures::stream::iter(nodes)
                    .map(|node| {
                        let client = client.clone();
                        async move {
                            let res = async {
                                let req = Request::new("/api/v1/nodes")
                                    .get_subresource("proxy/stats/summary", &node)
                                    .map_err(|e| {
                                        KhError::new(crate::ErrorKind::Other, e.to_string())
                                    })?;
                                let v: serde_json::Value =
                                    client.request(req).await.map_err(|e| error::classify(&e))?;
                                Ok(parse_summary(&v))
                            }
                            .await;
                            (node, res)
                        }
                    })
                    .buffer_unordered(PARALLEL)
                    .collect::<Vec<_>>()
                    .await;
                Ok(out)
            }
            .await;
            let _ = tx.send(res);
        });
        rx
    }
}
