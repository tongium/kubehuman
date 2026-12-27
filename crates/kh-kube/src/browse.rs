//! Dynamic lists for browsing ([browse spec](../../../intent/browse/spec.md)). Read-only.

use std::sync::Arc;

use futures::channel::{mpsc, oneshot};
use kh_core::NamespaceScope;
use kh_core::browse::{RawObject, ResType};
use kube::Client;
use kube::api::{Api, ApiResource, DynamicObject, GroupVersionKind, ListParams};
use tokio::sync::Semaphore;

use crate::error::{self, ErrorKind, KhError};
use crate::watch::{Cursor, Part};
use crate::{Backend, KubeConfigs, MAX_IN_FLIGHT, PAGE_SIZE};

#[derive(Debug)]
pub enum ListEvent {
    Items(Vec<RawObject>),
    /// One list finished: where a watch on it starts (live updates).
    Listed(Cursor),
    /// A 403 for one namespace, or `*` for a cluster-wide list (B9).
    NoAccess(String),
    Warning(KhError),
    Failed(KhError),
    Done,
}

#[derive(Clone, Debug)]
pub struct ListRequest {
    pub context: String,
    pub scope: NamespaceScope,
    pub res: ResType,
    /// Known namespaces, for the per-namespace fallback on 403 (R14).
    pub fallback: Vec<String>,
    /// e.g. `spec.nodeName=node-a` (usage U4).
    pub field_selector: Option<String>,
}

/// Where the custom resource types came from (B5).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TypesSource {
    Crds,
    Discovery,
}

pub type TypesResult = Result<(Vec<ResType>, TypesSource), KhError>;

type Tx = mpsc::UnboundedSender<ListEvent>;

impl Backend {
    /// Lists one resource type. Dropping the receiver cancels it.
    pub fn list(
        &self,
        configs: &KubeConfigs,
        req: ListRequest,
    ) -> mpsc::UnboundedReceiver<ListEvent> {
        let (tx, rx) = mpsc::unbounded();
        let kubeconfig = (*configs.config).clone();
        let clients = self.clients.clone();
        self.runtime.spawn(async move {
            let res = async {
                // B4: secrets never take this path.
                if req.res.is_secret() {
                    return Err(KhError::new(
                        ErrorKind::Other,
                        "Secrets are shown on the Secrets page only.",
                    ));
                }
                let client = crate::cached_client(&clients, kubeconfig, &req.context).await?;
                run_list(client, req, tx.clone()).await
            }
            .await;
            if let Err(e) = res {
                let _ = tx.unbounded_send(ListEvent::Failed(e));
            }
            let _ = tx.unbounded_send(ListEvent::Done);
        });
        rx
    }

    /// B5: installed custom resource types, sorted by group then kind.
    pub fn custom_types(
        &self,
        configs: &KubeConfigs,
        context: String,
    ) -> oneshot::Receiver<TypesResult> {
        let (tx, rx) = oneshot::channel();
        let kubeconfig = (*configs.config).clone();
        let clients = self.clients.clone();
        self.runtime.spawn(async move {
            let res = async {
                let client = crate::cached_client(&clients, kubeconfig, &context).await?;
                let mut out = match crd_types(&client).await {
                    Ok(t) => (t, TypesSource::Crds),
                    Err(e) if error::is_forbidden(&e) => {
                        (discovered_types(&client).await?, TypesSource::Discovery)
                    }
                    Err(e) => return Err(error::classify(&e)),
                };
                out.0
                    .sort_by(|a, b| (&a.group, &a.kind).cmp(&(&b.group, &b.kind)));
                out.0
                    .dedup_by(|a, b| a.group == b.group && a.plural == b.plural);
                Ok(out)
            }
            .await;
            let _ = tx.send(res);
        });
        rx
    }
}

pub(crate) fn api_resource(r: &ResType) -> ApiResource {
    let gvk = GroupVersionKind::gvk(&r.group, &r.version, &r.kind);
    ApiResource::from_gvk_with_plural(&gvk, &r.plural)
}

async fn run_list(client: Client, req: ListRequest, tx: Tx) -> Result<(), KhError> {
    let ar = api_resource(&req.res);
    if !req.res.namespaced {
        return match list_streamed(
            Api::all_with(client, &ar),
            None,
            &ar,
            req.field_selector.as_deref(),
            &tx,
        )
        .await
        {
            Ok(()) => Ok(()),
            Err(e) if error::is_forbidden(&e) => {
                send(&tx, ListEvent::NoAccess("*".into()));
                Ok(())
            }
            Err(e) => Err(error::classify(&e)),
        };
    }

    let namespaces = match &req.scope {
        NamespaceScope::Selected(set) => set.iter().cloned().collect(),
        NamespaceScope::All => match list_streamed(
            Api::all_with(client.clone(), &ar),
            None,
            &ar,
            req.field_selector.as_deref(),
            &tx,
        )
        .await
        {
            Ok(()) => return Ok(()),
            Err(e) if error::is_forbidden(&e) && !req.fallback.is_empty() => req.fallback.clone(),
            Err(e) if error::is_forbidden(&e) => {
                send(&tx, ListEvent::NoAccess("*".into()));
                return Ok(());
            }
            Err(e) => return Err(error::classify(&e)),
        },
    };

    let sem = Arc::new(Semaphore::new(MAX_IN_FLIGHT));
    let mut tasks = Vec::new();
    for ns in namespaces {
        let (client, sem, tx, ar) = (client.clone(), sem.clone(), tx.clone(), ar.clone());
        let fs = req.field_selector.clone();
        tasks.push(tokio::spawn(async move {
            let _permit = sem.acquire_owned().await;
            match list_streamed(
                Api::namespaced_with(client, &ns, &ar),
                Some(ns.clone()),
                &ar,
                fs.as_deref(),
                &tx,
            )
            .await
            {
                Ok(()) => {}
                Err(e) if error::is_forbidden(&e) => {
                    send(&tx, ListEvent::NoAccess(ns));
                }
                Err(e) => {
                    let mut k = error::classify(&e);
                    k.message = format!("{} in {ns}: {}", ar.plural, k.message);
                    send(&tx, ListEvent::Warning(k));
                }
            }
        }));
    }
    for t in tasks {
        let _ = t.await;
    }
    Ok(())
}

/// Paginated `list`, sending each page as it arrives, then where the list ended.
async fn list_streamed(
    api: Api<DynamicObject>,
    part: Part,
    ar: &ApiResource,
    field_selector: Option<&str>,
    tx: &Tx,
) -> Result<(), kube::Error> {
    let mut token: Option<String> = None;
    // Every page is of the same moment, so the first one's version covers them all.
    let mut version: Option<String> = None;
    loop {
        let mut lp = ListParams::default().limit(PAGE_SIZE);
        if let Some(t) = &token {
            lp = lp.continue_token(t);
        }
        if let Some(fs) = field_selector {
            lp = lp.fields(fs);
        }
        let page = api.list(&lp).await?;
        token = page.metadata.continue_.clone().filter(|t| !t.is_empty());
        version = version.or(page.metadata.resource_version.clone());
        let items: Vec<RawObject> = page
            .items
            .into_iter()
            .filter_map(|o| serde_json::to_value(o).ok())
            .filter_map(|v| RawObject::from_json(v, &ar.kind, &ar.api_version))
            .collect();
        if !items.is_empty() && !send(tx, ListEvent::Items(items)) {
            return Ok(()); // receiver gone: cancelled
        }
        if token.is_none() {
            if let Some(version) = version.filter(|v| !v.is_empty()) {
                send(tx, ListEvent::Listed(Cursor { part, version }));
            }
            return Ok(());
        }
    }
}

async fn crd_types(client: &Client) -> Result<Vec<ResType>, kube::Error> {
    let api: Api<DynamicObject> = Api::all_with(client.clone(), &api_resource(&ResType::crds()));
    let mut out = Vec::new();
    let mut token: Option<String> = None;
    loop {
        let mut lp = ListParams::default().limit(PAGE_SIZE);
        if let Some(t) = &token {
            lp = lp.continue_token(t);
        }
        let page = api.list(&lp).await?;
        token = page.metadata.continue_.clone().filter(|t| !t.is_empty());
        out.extend(
            page.items
                .iter()
                .filter_map(|o| serde_json::to_value(o).ok())
                .filter_map(|v| ResType::from_crd(&v)),
        );
        if token.is_none() {
            return Ok(out);
        }
    }
}

/// B5 fallback: aggregated discovery (`GET /apis`), minus built-in groups.
async fn discovered_types(client: &Client) -> Result<Vec<ResType>, KhError> {
    let list = client
        .list_api_groups_aggregated()
        .await
        .map_err(|e| error::classify(&e))?;
    let mut out = Vec::new();
    for g in list.items {
        let group = g.metadata.and_then(|m| m.name).unwrap_or_default();
        if is_builtin_group(&group) {
            continue;
        }
        // Versions come in preference order.
        let Some(v) = g.versions.into_iter().next() else {
            continue;
        };
        let version = v.version.unwrap_or_default();
        for r in v.resources {
            let (Some(plural), Some(kind)) = (r.resource, r.response_kind.and_then(|k| k.kind))
            else {
                continue;
            };
            if !r.verbs.iter().any(|v| v == "list") {
                continue;
            }
            out.push(ResType {
                group: group.clone(),
                version: version.clone(),
                kind,
                plural,
                namespaced: r.scope.as_deref() == Some("Namespaced"),
            });
        }
    }
    Ok(out)
}

/// API groups served by Kubernetes itself, not by CRDs.
fn is_builtin_group(group: &str) -> bool {
    const BUILTIN: &[&str] = &[
        "",
        "admissionregistration.k8s.io",
        "apiextensions.k8s.io",
        "apiregistration.k8s.io",
        "apps",
        "authentication.k8s.io",
        "authorization.k8s.io",
        "autoscaling",
        "batch",
        "certificates.k8s.io",
        "coordination.k8s.io",
        "discovery.k8s.io",
        "events.k8s.io",
        "flowcontrol.apiserver.k8s.io",
        "internal.apiserver.k8s.io",
        "metrics.k8s.io",
        "networking.k8s.io",
        "node.k8s.io",
        "policy",
        "rbac.authorization.k8s.io",
        "resource.k8s.io",
        "scheduling.k8s.io",
        "storage.k8s.io",
        "storagemigration.k8s.io",
    ];
    BUILTIN.contains(&group)
}

fn send(tx: &Tx, ev: ListEvent) -> bool {
    tx.unbounded_send(ev).is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builtin_groups_are_skipped() {
        assert!(is_builtin_group("apps"));
        assert!(is_builtin_group("networking.k8s.io"));
        assert!(!is_builtin_group("gateway.networking.k8s.io"));
        assert!(!is_builtin_group("cert-manager.io"));
    }
}
