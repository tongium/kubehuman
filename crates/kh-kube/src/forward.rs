//! Port forward ([port-forward spec](../../../intent/port-forward/spec.md)). Changes no
//! cluster object: a Service is read with `get`, its pods with `list`, then each local
//! connection opens its own `pods/portforward` stream.

use std::time::Duration;

use futures::channel::mpsc;
use k8s_openapi::api::core::v1::{Pod, Service};
use kh_core::forward::{self as core, TargetPort};
use kube::api::{Api, ListParams, Portforwarder};
use kube::client::UpgradeConnectionError;
use serde_json::Value;
use tokio::net::{TcpListener, TcpStream};
use tokio::task::{AbortHandle, JoinSet};

use crate::error::{self, ErrorKind, KhError};
use crate::{Backend, KubeConfigs};

/// P3: how many ports to try past a taken one.
const PORT_TRIES: u16 = 100;
/// How long to wait for a closed stream's error before giving up on it.
const CLOSE_WAIT: Duration = Duration::from_secs(5);

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ForwardKind {
    Pod,
    Service,
}

#[derive(Clone, Debug)]
pub struct ForwardRequest {
    pub context: String,
    pub namespace: String,
    pub kind: ForwardKind,
    pub name: String,
    /// The pod's port, or the Service's `port`.
    pub remote: u16,
    /// P3: the local port to try first.
    pub local: u16,
}

#[derive(Debug)]
pub enum ForwardEvent {
    /// P3, P4: listening on `127.0.0.1:local`, forwarding to `pod:remote`.
    Listening {
        local: u16,
        pod: String,
        remote: u16,
    },
    /// P5: a connection failed; the forward keeps listening.
    ConnFailed(KhError),
    /// P5: a connection opened its stream, so an earlier error no longer holds.
    ConnOk,
    /// P6: the forward couldn't start, or the listener stopped.
    Failed(KhError),
}

/// A running forward. Dropping it stops the listener and its connections (P10).
pub struct ForwardHandle {
    pub events: mpsc::UnboundedReceiver<ForwardEvent>,
    abort: AbortHandle,
}

impl Drop for ForwardHandle {
    fn drop(&mut self) {
        self.abort.abort();
    }
}

impl Backend {
    /// Starts a forward. See [`ForwardHandle`].
    pub fn port_forward(&self, configs: &KubeConfigs, req: ForwardRequest) -> ForwardHandle {
        let (tx, rx) = mpsc::unbounded();
        let kubeconfig = (*configs.config).clone();
        let clients = self.log_clients.clone();
        let task = self.runtime.spawn(async move {
            let res = async {
                // No read timeout: an idle forwarded connection must not be cut off.
                let client =
                    crate::cached_stream_client(&clients, kubeconfig, &req.context).await?;
                let (pod, remote) = resolve(&client, &req).await?;
                let listener = bind(req.local).await?;
                let local = listener.local_addr().map(|a| a.port()).unwrap_or(req.local);
                let _ = tx.unbounded_send(ForwardEvent::Listening {
                    local,
                    pod: pod.clone(),
                    remote,
                });
                serve(
                    listener,
                    Api::namespaced(client, &req.namespace),
                    pod,
                    remote,
                    &tx,
                )
                .await
            }
            .await;
            if let Err(e) = res {
                let _ = tx.unbounded_send(ForwardEvent::Failed(e));
            }
        });
        ForwardHandle {
            events: rx,
            abort: task.abort_handle(),
        }
    }
}

/// P4: the pod and its port.
async fn resolve(client: &kube::Client, req: &ForwardRequest) -> Result<(String, u16), KhError> {
    match req.kind {
        ForwardKind::Pod => Ok((req.name.clone(), req.remote)),
        ForwardKind::Service => {
            let other = |m: String| KhError::new(ErrorKind::Other, m);
            let svcs: Api<Service> = Api::namespaced(client.clone(), &req.namespace);
            let svc = svcs.get(&req.name).await.map_err(|e| api_error(&e))?;
            let svc = serde_json::to_value(&svc).map_err(|e| other(e.to_string()))?;
            let target = core::service_target(&svc, req.remote)
                .ok_or_else(|| other(format!("Service has no port {}", req.remote)))?;
            let selector = core::selector(&svc)
                .ok_or_else(|| other("Service has no selector, so no pod to forward to".into()))?;
            let pods: Api<Pod> = Api::namespaced(client.clone(), &req.namespace);
            let list = pods
                .list(&ListParams::default().labels(&selector))
                .await
                .map_err(|e| api_error(&e))?;
            let pods: Vec<Value> = list
                .items
                .iter()
                .filter_map(|p| serde_json::to_value(p).ok())
                .collect();
            let pod = core::pick_pod(&pods)
                .ok_or_else(|| other("No running pod behind this Service".into()))?;
            let name = pod
                .pointer("/metadata/name")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string();
            let port = core::resolve_port(pod, &target).ok_or_else(|| match &target {
                TargetPort::Name(n) => other(format!("Pod {name} has no port named {n}")),
                TargetPort::Number(n) => other(format!("Bad target port {n}")),
            })?;
            Ok((name, port))
        }
    }
}

/// P3: `127.0.0.1` only; a taken port steps to the next free one.
async fn bind(first: u16) -> Result<TcpListener, KhError> {
    let mut last = None;
    for port in (first..=u16::MAX).take(usize::from(PORT_TRIES)) {
        match TcpListener::bind(("127.0.0.1", port)).await {
            Ok(l) => return Ok(l),
            Err(e) if e.kind() == std::io::ErrorKind::AddrInUse => last = Some(e),
            Err(e) => return Err(bind_error(port, &e)),
        }
    }
    let msg = last.map_or_else(|| "no port to try".into(), |e| e.to_string());
    Err(KhError::new(
        ErrorKind::Other,
        format!("No free local port from {first}: {msg}"),
    ))
}

fn bind_error(port: u16, e: &std::io::Error) -> KhError {
    KhError::new(
        ErrorKind::Other,
        format!("Can't listen on localhost:{port}: {e}"),
    )
}

/// P5: each accepted connection gets its own stream. Connections live in a `JoinSet`,
/// so they stop with this task.
async fn serve(
    listener: TcpListener,
    pods: Api<Pod>,
    pod: String,
    remote: u16,
    tx: &mpsc::UnboundedSender<ForwardEvent>,
) -> Result<(), KhError> {
    let mut conns = JoinSet::new();
    loop {
        tokio::select! {
            accepted = listener.accept() => {
                let (conn, _) = accepted.map_err(|e| {
                    KhError::new(ErrorKind::Other, format!("Listener stopped: {e}"))
                })?;
                let (pods, pod, tx) = (pods.clone(), pod.clone(), tx.clone());
                conns.spawn(async move {
                    let ev = match connect(conn, &pods, &pod, remote).await {
                        Ok(()) => ForwardEvent::ConnOk,
                        Err(e) => ForwardEvent::ConnFailed(e),
                    };
                    let _ = tx.unbounded_send(ev);
                });
            }
            // Reap finished connections so the set doesn't grow.
            Some(_) = conns.join_next(), if !conns.is_empty() => {}
        }
    }
}

/// Aborts kube's message loop when the connection task stops or is aborted.
struct Forwarder(Option<Portforwarder>);

impl Drop for Forwarder {
    fn drop(&mut self) {
        if let Some(pf) = &self.0 {
            pf.abort();
        }
    }
}

async fn connect(
    mut conn: TcpStream,
    pods: &Api<Pod>,
    pod: &str,
    remote: u16,
) -> Result<(), KhError> {
    let pf = pods
        .portforward(pod, &[remote])
        .await
        .map_err(|e| api_error(&e))?;
    let mut pf = Forwarder(Some(pf));
    let inner = pf.0.as_mut().expect("set above");
    let mut upstream = inner
        .take_stream(remote)
        .ok_or_else(|| KhError::new(ErrorKind::Other, "No stream for the port"))?;
    let errors = inner.take_error(remote);
    let _ = tokio::io::copy_bidirectional(&mut conn, &mut upstream).await;
    drop(upstream);
    drop(conn);
    if let Some(pf) = pf.0.take() {
        let _ = tokio::time::timeout(CLOSE_WAIT, pf.join()).await;
    }
    // The pod reports a refused port (nothing listening) on the error channel.
    if let Some(errors) = errors
        && let Ok(Some(msg)) = tokio::time::timeout(CLOSE_WAIT, errors).await
    {
        return Err(KhError::new(ErrorKind::Other, pod_error(&msg, remote)));
    }
    Ok(())
}

/// The kubelet's message names network namespaces and both IP families; a refused
/// port reads better short.
fn pod_error(msg: &str, remote: u16) -> String {
    if msg.contains("connection refused") {
        format!("Nothing is listening on port {remote} in the pod")
    } else {
        msg.trim().to_string()
    }
}

/// P6: 403 reads "No access to port-forward"; other API errors keep their message.
fn api_error(e: &kube::Error) -> KhError {
    let forbidden = error::is_forbidden(e)
        || matches!(
            e,
            kube::Error::UpgradeConnection(UpgradeConnectionError::ProtocolSwitch(s))
                if s.as_u16() == 403
        );
    if forbidden {
        return KhError::new(
            ErrorKind::Forbidden,
            "No access to port-forward. Your account can't create pods/portforward here.",
        );
    }
    match e {
        kube::Error::Api(s) => KhError::new(ErrorKind::Other, s.message.clone()),
        other => error::classify(other),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refused_port_reads_short() {
        let msg = "error forwarding port 9 to pod abc: failed to connect to localhost:9 \
            inside namespace \"abc\", IPv4: dial tcp4 127.0.0.1:9: connect: connection refused ";
        assert_eq!(
            pod_error(msg, 9),
            "Nothing is listening on port 9 in the pod"
        );
        assert_eq!(pod_error(" other ", 9), "other");
    }

    #[tokio::test]
    async fn bind_steps_past_a_taken_port() {
        let taken = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let port = taken.local_addr().unwrap().port();
        let next = bind(port).await.unwrap();
        let addr = next.local_addr().unwrap();
        assert!(addr.ip().is_loopback());
        assert_ne!(addr.port(), port);
    }
}
