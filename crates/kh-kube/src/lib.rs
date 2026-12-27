//! Kubernetes client and data fetching for kubehuman. Reads with `get`/`list`, and `watch` ([`watch`]); writes only
//! through [`manage`] and [`kubeconfig`], on an explicit user action.

pub mod browse;
mod convert;
mod error;
pub mod exec;
pub mod forward;
pub mod info;
pub mod kubeconfig;
pub mod logs;
pub mod manage;
pub mod rollout;
pub mod shell;
pub mod volumes;
pub mod watch;

use std::collections::HashMap;
use std::fmt::Debug;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures::channel::mpsc;
use k8s_openapi::api::apps::v1::{DaemonSet, Deployment, StatefulSet};
use k8s_openapi::api::batch::v1::{CronJob, Job};
use k8s_openapi::api::core::v1::{ConfigMap, Namespace, Node, Pod, Secret, Service};
use kh_core::browse::ResType;
use kh_core::{ConfigMapObj, IpEntry, NamespaceScope, Namespaces, SecretObj, Workload};
use kube::api::{Api, ListParams};
use kube::config::{KubeConfigOptions, Kubeconfig};
use kube::{Client, Config};
use serde::de::DeserializeOwned;
use tokio::sync::Semaphore;

pub use error::{ErrorKind, KhError};
use watch::{Cursor, Part};

/// Spec: up to 8 requests at once.
pub(crate) const MAX_IN_FLIGHT: usize = 8;
pub(crate) const PAGE_SIZE: u32 = 250;

/// One context from the kubeconfig.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ContextInfo {
    pub name: String,
    pub cluster: String,
    pub namespace: Option<String>,
}

/// The merged kubeconfig, held in memory. Written only through [`kubeconfig`] (R3, M10–M11).
#[derive(Clone)]
pub struct KubeConfigs {
    pub(crate) config: Arc<Kubeconfig>,
    pub contexts: Vec<ContextInfo>,
    pub current: Option<String>,
}

impl std::fmt::Debug for KubeConfigs {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // The kubeconfig can hold tokens and keys, so only names are printed.
        f.debug_struct("KubeConfigs")
            .field("contexts", &self.contexts)
            .field("current", &self.current)
            .finish()
    }
}

/// R1: `KUBECONFIG` (merged) or `~/.kube/config`.
pub fn load_kubeconfig() -> Result<KubeConfigs, KhError> {
    let config = Kubeconfig::read().map_err(|e| KhError::new(ErrorKind::Config, e.to_string()))?;
    let mut contexts: Vec<ContextInfo> = config
        .contexts
        .iter()
        .map(|c| ContextInfo {
            name: c.name.clone(),
            cluster: c
                .context
                .as_ref()
                .map(|x| x.cluster.clone())
                .unwrap_or_default(),
            namespace: c.context.as_ref().and_then(|x| x.namespace.clone()),
        })
        .collect();
    contexts.sort_by(|a, b| a.name.cmp(&b.name));
    let current = config
        .current_context
        .clone()
        .filter(|c| contexts.iter().any(|x| &x.name == c))
        .or_else(|| contexts.first().map(|c| c.name.clone()));
    Ok(KubeConfigs {
        config: Arc::new(config),
        contexts,
        current,
    })
}

/// kubectl-context K1/K3: `kubectl`'s current context, re-read from the same files as R1.
/// `None` if unset or unreadable (K4). Reads only (R3).
pub fn kubectl_context() -> Option<String> {
    Kubeconfig::read()
        .ok()?
        .current_context
        .filter(|c| !c.is_empty())
}

/// K2: the command that points `kubectl` at `context`, for the user to run.
pub fn use_context_command(context: &str) -> String {
    format!("kubectl config use-context {}", shell_quote(context))
}

fn shell_quote(s: &str) -> String {
    let plain = !s.is_empty()
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || "-_.:/@=+,".contains(c));
    if plain {
        s.to_string()
    } else {
        format!("'{}'", s.replace('\'', r"'\''"))
    }
}

/// What a fetch reports while it runs. Results stream in (R12).
#[derive(Debug)]
pub enum FetchEvent {
    Namespaces(Namespaces),
    Secrets(Vec<SecretObj>),
    ConfigMaps(Vec<ConfigMapObj>),
    Workloads(Vec<Workload>),
    /// Find by IP (IP1): Pods, Services and Nodes.
    Ips(Vec<IpEntry>),
    /// One list finished: where a watch on it starts (live updates). Never for Secrets.
    Listed(ResType, Cursor),
    /// A 403 for one namespace (or `*` for cluster-wide with nowhere to fall back).
    NoAccess {
        namespace: String,
        what: &'static str,
    },
    /// A non-fatal problem with one list.
    Warning(KhError),
    /// The fetch can't continue (connection, login).
    Failed(KhError),
    Done,
}

#[derive(Clone, Debug)]
pub struct FetchRequest {
    pub context: String,
    pub scope: NamespaceScope,
    /// Spec concern 5: secrets across all namespaces are only fetched once the user agrees.
    pub include_secrets: bool,
    /// Kinds to leave out, because what's loaded is already current (live-updates LU12).
    pub skip: Vec<ResType>,
}

/// Runs kube-rs on its own tokio runtime, off the UI thread.
pub struct Backend {
    pub(crate) runtime: tokio::runtime::Runtime,
    /// B-spec: one client per context, so exec-plugin logins run once, not per list.
    pub(crate) clients: ClientCache,
    /// Logs, port forwards and watches: clients without a read timeout, so a quiet followed log
    /// (L5) or an idle forward isn't cut off.
    pub(crate) log_clients: ClientCache,
}

pub(crate) type ClientCache = Arc<Mutex<HashMap<String, Client>>>;

impl Backend {
    pub fn new() -> std::io::Result<Self> {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .thread_name("kh-kube")
            .enable_all()
            .build()?;
        Ok(Self {
            runtime,
            clients: Arc::default(),
            log_clients: Arc::default(),
        })
    }

    /// Spec Settings → Clear cache: drops cached clients, so the next request
    /// builds new ones from a fresh kubeconfig.
    pub fn clear_clients(&self) {
        for cache in [&self.clients, &self.log_clients] {
            if let Ok(mut m) = cache.lock() {
                m.clear();
            }
        }
    }

    /// Starts a fetch and returns a channel of events. Dropping the receiver cancels it.
    pub fn fetch(
        &self,
        configs: &KubeConfigs,
        req: FetchRequest,
    ) -> mpsc::UnboundedReceiver<FetchEvent> {
        let (tx, rx) = mpsc::unbounded();
        let kubeconfig = (*configs.config).clone();
        let clients = self.clients.clone();
        self.runtime.spawn(async move {
            let done_tx = tx.clone();
            if let Err(e) = run_fetch(&clients, kubeconfig, req, tx).await {
                let _ = done_tx.unbounded_send(FetchEvent::Failed(e));
            }
            let _ = done_tx.unbounded_send(FetchEvent::Done);
        });
        rx
    }
}

type Tx = mpsc::UnboundedSender<FetchEvent>;

/// A client for `context`, built once and reused.
pub(crate) async fn cached_client(
    cache: &ClientCache,
    kubeconfig: Kubeconfig,
    context: &str,
) -> Result<Client, KhError> {
    if let Some(c) = cache.lock().ok().and_then(|m| m.get(context).cloned()) {
        return Ok(c);
    }
    let client = client_for(kubeconfig, context, Some(Duration::from_secs(60))).await?;
    if let Ok(mut m) = cache.lock() {
        m.insert(context.to_string(), client.clone());
    }
    Ok(client)
}

/// A client for `context` with no read timeout, built once and reused (logs).
pub(crate) async fn cached_stream_client(
    cache: &ClientCache,
    kubeconfig: Kubeconfig,
    context: &str,
) -> Result<Client, KhError> {
    if let Some(c) = cache.lock().ok().and_then(|m| m.get(context).cloned()) {
        return Ok(c);
    }
    let client = client_for(kubeconfig, context, None).await?;
    if let Ok(mut m) = cache.lock() {
        m.insert(context.to_string(), client.clone());
    }
    Ok(client)
}

async fn client_for(
    kubeconfig: Kubeconfig,
    context: &str,
    read_timeout: Option<Duration>,
) -> Result<Client, KhError> {
    let opts = KubeConfigOptions {
        context: Some(context.to_string()),
        ..Default::default()
    };
    let mut config = Config::from_custom_kubeconfig(kubeconfig, &opts)
        .await
        .map_err(|e| KhError::new(ErrorKind::Config, e.to_string()))?;
    config.connect_timeout = Some(Duration::from_secs(10));
    config.read_timeout = read_timeout;
    Client::try_from(config).map_err(|e| error::classify(&e))
}

async fn run_fetch(
    clients: &ClientCache,
    kubeconfig: Kubeconfig,
    req: FetchRequest,
    tx: Tx,
) -> Result<(), KhError> {
    let client = cached_client(clients, kubeconfig, &req.context).await?;

    // Listing namespaces doubles as the connection and login check.
    let namespaces = match list_pages::<Namespace>(Api::all(client.clone())).await {
        Ok(items) => {
            let mut names: Vec<String> =
                items.into_iter().filter_map(|n| n.metadata.name).collect();
            names.sort();
            Namespaces::Known(names)
        }
        Err(e) if error::is_forbidden(&e) => Namespaces::Forbidden,
        Err(e) => return Err(error::classify(&e)),
    };
    send(&tx, FetchEvent::Namespaces(namespaces.clone()));

    let sem = Arc::new(Semaphore::new(MAX_IN_FLIGHT));
    let fallback: Vec<String> = match &namespaces {
        Namespaces::Known(n) => n.clone(),
        _ => Vec::new(),
    };
    let targets = match &req.scope {
        NamespaceScope::All => None,
        NamespaceScope::Selected(set) => Some(set.iter().cloned().collect::<Vec<_>>()),
    };

    let mut tasks = Vec::new();
    macro_rules! kind {
        ($ty:ty, $what:literal, $res:expr, $map:expr) => {
            let res: Option<ResType> = $res;
            if !res.as_ref().is_some_and(|r| req.skip.contains(r)) {
                tasks.push(tokio::spawn(fetch_kind::<$ty, _>(
                    client.clone(),
                    targets.clone(),
                    fallback.clone(),
                    sem.clone(),
                    tx.clone(),
                    $what,
                    res,
                    $map,
                )));
            }
        };
    }
    if req.include_secrets {
        kind!(Secret, "secrets", None, |v: Vec<Secret>| {
            FetchEvent::Secrets(v.into_iter().map(convert::secret).collect())
        });
    }
    kind!(
        ConfigMap,
        "configmaps",
        Some(ResType::config_maps()),
        |v: Vec<ConfigMap>| {
            FetchEvent::ConfigMaps(v.into_iter().map(convert::config_map).collect())
        }
    );
    kind!(
        Deployment,
        "deployments",
        Some(ResType::deployments()),
        |v: Vec<Deployment>| {
            FetchEvent::Workloads(v.into_iter().map(convert::deployment).collect())
        }
    );
    kind!(
        StatefulSet,
        "statefulsets",
        Some(ResType::stateful_sets()),
        |v: Vec<StatefulSet>| {
            FetchEvent::Workloads(v.into_iter().map(convert::stateful_set).collect())
        }
    );
    kind!(
        DaemonSet,
        "daemonsets",
        Some(ResType::daemon_sets()),
        |v: Vec<DaemonSet>| {
            FetchEvent::Workloads(v.into_iter().map(convert::daemon_set).collect())
        }
    );
    kind!(CronJob, "cronjobs", Some(ResType::cron_jobs()), |v: Vec<
        CronJob,
    >| {
        FetchEvent::Workloads(v.into_iter().map(convert::cron_job).collect())
    });
    kind!(Job, "jobs", Some(ResType::jobs()), |v: Vec<Job>| {
        FetchEvent::Workloads(v.into_iter().filter_map(convert::job).collect())
    });
    kind!(Pod, "pods", Some(ResType::pods()), |v: Vec<Pod>| {
        FetchEvent::Ips(v.into_iter().filter_map(convert::pod_ips).collect())
    });
    kind!(Service, "services", Some(ResType::services()), |v: Vec<
        Service,
    >| {
        FetchEvent::Ips(v.into_iter().filter_map(convert::service_ips).collect())
    });
    // IP5: Nodes are cluster-wide, with no per-namespace fallback.
    if !req.skip.contains(&ResType::nodes()) {
        let (client, sem, tx) = (client.clone(), sem.clone(), tx.clone());
        tasks.push(tokio::spawn(async move {
            let _permit = sem.acquire_owned().await;
            let map = |v: Vec<Node>| {
                FetchEvent::Ips(v.into_iter().filter_map(convert::node_ips).collect())
            };
            match list_streamed(Api::<Node>::all(client), &tx, &map).await {
                Ok(version) => listed(&tx, &Some(ResType::nodes()), None, version),
                Err(e) if error::is_forbidden(&e) => {
                    send(
                        &tx,
                        FetchEvent::NoAccess {
                            namespace: "*".into(),
                            what: "nodes",
                        },
                    );
                }
                Err(e) => {
                    send(&tx, FetchEvent::Warning(warn("nodes", None, &e)));
                }
            }
        }));
    }
    for t in tasks {
        let _ = t.await;
    }
    Ok(())
}

/// Lists one kind: cluster-wide for "all namespaces", falling back to per-namespace on 403.
#[allow(clippy::too_many_arguments)]
async fn fetch_kind<K, F>(
    client: Client,
    targets: Option<Vec<String>>,
    fallback: Vec<String>,
    sem: Arc<Semaphore>,
    tx: Tx,
    what: &'static str,
    res: Option<ResType>,
    map: F,
) where
    K: kube::Resource<Scope = k8s_openapi::NamespaceResourceScope>
        + Clone
        + DeserializeOwned
        + Debug
        + Send
        + 'static,
    K::DynamicType: Default,
    F: Fn(Vec<K>) -> FetchEvent + Send + Sync + Clone + 'static,
{
    let namespaces = match targets {
        Some(ns) => ns,
        None => {
            let permit = sem.clone().acquire_owned().await;
            let done = list_streamed(Api::<K>::all(client.clone()), &tx, &map).await;
            drop(permit);
            match done {
                Ok(version) => return listed(&tx, &res, None, version),
                Err(e) if error::is_forbidden(&e) => {
                    if fallback.is_empty() {
                        send(
                            &tx,
                            FetchEvent::NoAccess {
                                namespace: "*".into(),
                                what,
                            },
                        );
                        return;
                    }
                    fallback
                }
                Err(e) => {
                    send(&tx, FetchEvent::Warning(warn(what, None, &e)));
                    return;
                }
            }
        }
    };

    let mut tasks = Vec::new();
    for ns in namespaces {
        let (client, sem, tx, map) = (client.clone(), sem.clone(), tx.clone(), map.clone());
        let res = res.clone();
        tasks.push(tokio::spawn(async move {
            let _permit = sem.acquire_owned().await;
            match list_streamed(Api::<K>::namespaced(client, &ns), &tx, &map).await {
                Ok(version) => listed(&tx, &res, Some(ns), version),
                Err(e) if error::is_forbidden(&e) => {
                    send(
                        &tx,
                        FetchEvent::NoAccess {
                            namespace: ns,
                            what,
                        },
                    );
                }
                Err(e) => {
                    send(&tx, FetchEvent::Warning(warn(what, Some(&ns), &e)));
                }
            }
        }));
    }
    for t in tasks {
        let _ = t.await;
    }
}

fn warn(what: &str, ns: Option<&str>, e: &kube::Error) -> KhError {
    let mut k = error::classify(e);
    k.message = match ns {
        Some(ns) => format!("{what} in {ns}: {}", k.message),
        None => format!("{what}: {}", k.message),
    };
    k
}

/// Says where a finished list ended, for kinds that can be watched.
fn listed(tx: &Tx, res: &Option<ResType>, part: Part, version: Option<String>) {
    if let (Some(res), Some(version)) = (res, version) {
        send(
            tx,
            FetchEvent::Listed(res.clone(), Cursor { part, version }),
        );
    }
}

/// Paginated `list`, sending each page as it arrives. Returns the list's version, unless
/// it was cancelled.
async fn list_streamed<K, F>(api: Api<K>, tx: &Tx, map: &F) -> Result<Option<String>, kube::Error>
where
    K: Clone + DeserializeOwned + Debug,
    F: Fn(Vec<K>) -> FetchEvent,
{
    let mut token: Option<String> = None;
    // Every page is of the same moment, so the first one's version covers them all.
    let mut version: Option<String> = None;
    loop {
        let mut lp = ListParams::default().limit(PAGE_SIZE);
        if let Some(t) = &token {
            lp = lp.continue_token(t);
        }
        let page = api.list(&lp).await?;
        token = page.metadata.continue_.clone().filter(|t| !t.is_empty());
        version = version.or(page.metadata.resource_version.clone());
        if !page.items.is_empty() && !send(tx, map(page.items)) {
            return Ok(None); // receiver gone: cancelled
        }
        if token.is_none() {
            return Ok(version.filter(|v| !v.is_empty()));
        }
    }
}

async fn list_pages<K>(api: Api<K>) -> Result<Vec<K>, kube::Error>
where
    K: Clone + DeserializeOwned + Debug,
{
    let mut out = Vec::new();
    let mut token: Option<String> = None;
    loop {
        let mut lp = ListParams::default().limit(PAGE_SIZE);
        if let Some(t) = &token {
            lp = lp.continue_token(t);
        }
        let page = api.list(&lp).await?;
        token = page.metadata.continue_.clone().filter(|t| !t.is_empty());
        out.extend(page.items);
        if token.is_none() {
            return Ok(out);
        }
    }
}

/// How often a stream checks whether its receiver was dropped.
pub(crate) const CANCEL_POLL: Duration = Duration::from_secs(1);

/// Resolves once the receiver is dropped (the view closed or moved on).
pub(crate) async fn receiver_gone<T>(tx: &mpsc::UnboundedSender<T>) {
    while !tx.is_closed() {
        tokio::time::sleep(CANCEL_POLL).await;
    }
}

fn send(tx: &Tx, ev: FetchEvent) -> bool {
    tx.unbounded_send(ev).is_ok()
}

#[cfg(test)]
mod tests {
    use super::use_context_command;

    #[test]
    fn use_context_command_quotes_when_needed() {
        assert_eq!(
            use_context_command("gke_proj_asia-southeast1_prod"),
            "kubectl config use-context gke_proj_asia-southeast1_prod"
        );
        assert_eq!(
            use_context_command("arn:aws:eks:us-east-1:1:cluster/prod"),
            "kubectl config use-context arn:aws:eks:us-east-1:1:cluster/prod"
        );
        assert_eq!(
            use_context_command("my ctx"),
            "kubectl config use-context 'my ctx'"
        );
        assert_eq!(
            use_context_command("it's"),
            r"kubectl config use-context 'it'\''s'"
        );
    }
}
