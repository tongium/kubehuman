//! Shell into a container ([exec spec](../../../intent/exec/spec.md)). Opened only after the
//! UI's confirm (X2). Output is never logged (X11): no `Debug` on the byte events.

use futures::channel::mpsc;
use futures::{SinkExt, StreamExt};
use k8s_openapi::api::core::v1::Pod;
use k8s_openapi::apimachinery::pkg::apis::meta::v1::Status;
use kube::api::{Api, AttachParams, TerminalSize};
use kube::client::UpgradeConnectionError;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::task::AbortHandle;

use crate::error::{self, ErrorKind, KhError};
use crate::{Backend, KubeConfigs};

/// X3: bash if the container has it, else sh.
const SHELL: [&str; 3] = [
    "sh",
    "-c",
    "command -v bash >/dev/null 2>&1 && exec bash || exec sh",
];

#[derive(Clone, Debug)]
pub struct ExecRequest {
    pub context: String,
    pub namespace: String,
    pub pod: String,
    pub container: String,
    /// The terminal's size when it opens.
    pub cols: u16,
    pub rows: u16,
}

/// What the UI sends to the shell.
pub enum ExecInput {
    Bytes(Vec<u8>),
    Resize { cols: u16, rows: u16 },
}

/// What the shell sends back.
pub enum ExecEvent {
    /// Connected; the shell is starting.
    Started,
    Output(Vec<u8>),
    /// X7: the shell ended, with the exit code or why the connection closed.
    Exited(String),
    /// X3: it couldn't start.
    Failed(KhError),
}

/// A running shell. Dropping it closes the stream (X10).
pub struct ExecHandle {
    pub events: mpsc::UnboundedReceiver<ExecEvent>,
    pub input: mpsc::UnboundedSender<ExecInput>,
    abort: AbortHandle,
}

impl Drop for ExecHandle {
    fn drop(&mut self) {
        self.abort.abort();
    }
}

impl Backend {
    /// Opens a shell. See [`ExecHandle`].
    pub fn exec(&self, configs: &KubeConfigs, req: ExecRequest) -> ExecHandle {
        let (tx, events) = mpsc::unbounded();
        let (input, input_rx) = mpsc::unbounded();
        let kubeconfig = (*configs.config).clone();
        let clients = self.log_clients.clone();
        let task = self.runtime.spawn(async move {
            let res = async {
                // No read timeout: an idle shell must not be cut off.
                let client =
                    crate::cached_stream_client(&clients, kubeconfig, &req.context).await?;
                let pods: Api<Pod> = Api::namespaced(client, &req.namespace);
                let params = AttachParams::interactive_tty().container(req.container.clone());
                let attached = pods
                    .exec(&req.pod, SHELL, &params)
                    .await
                    .map_err(|e| exec_error(&e))?;
                Ok::<_, KhError>(attached)
            }
            .await;
            match res {
                Ok(attached) => run(attached, &req, input_rx, &tx).await,
                Err(e) => {
                    let _ = tx.unbounded_send(ExecEvent::Failed(e));
                }
            }
        });
        ExecHandle {
            events,
            input,
            abort: task.abort_handle(),
        }
    }
}

/// Aborts kube's message loop however the task ends.
struct Attached(kube::api::AttachedProcess);

impl Drop for Attached {
    fn drop(&mut self) {
        self.0.abort();
    }
}

async fn run(
    attached: kube::api::AttachedProcess,
    req: &ExecRequest,
    mut input: mpsc::UnboundedReceiver<ExecInput>,
    tx: &mpsc::UnboundedSender<ExecEvent>,
) {
    let mut attached = Attached(attached);
    let p = &mut attached.0;
    let (Some(mut stdin), Some(mut stdout)) = (p.stdin(), p.stdout()) else {
        let _ = tx.unbounded_send(ExecEvent::Failed(KhError::new(
            ErrorKind::Other,
            "The shell's streams didn't open",
        )));
        return;
    };
    let mut resize = p.terminal_size();
    let status = p.take_status();
    // The first size goes out before the shell draws anything.
    if let Some(r) = resize.as_mut() {
        let _ = r
            .send(TerminalSize {
                width: req.cols,
                height: req.rows,
            })
            .await;
    }
    let _ = tx.unbounded_send(ExecEvent::Started);
    let mut buf = vec![0u8; 16 * 1024];
    let mut input_open = true;
    loop {
        tokio::select! {
            n = stdout.read(&mut buf) => match n {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    if tx.unbounded_send(ExecEvent::Output(buf[..n].to_vec())).is_err() {
                        return;
                    }
                }
            },
            msg = input.next(), if input_open => match msg {
                Some(ExecInput::Bytes(b)) => {
                    if stdin.write_all(&b).await.is_err() {
                        break;
                    }
                    let _ = stdin.flush().await;
                }
                Some(ExecInput::Resize { cols, rows }) => {
                    if let Some(r) = resize.as_mut() {
                        let _ = r.send(TerminalSize { width: cols, height: rows }).await;
                    }
                }
                // The UI dropped its sender: nothing more to type, keep reading.
                None => input_open = false,
            },
        }
    }
    drop(stdin);
    let why = match status {
        Some(s) => match tokio::time::timeout(std::time::Duration::from_secs(3), s).await {
            Ok(Some(s)) => describe_exit(&s),
            _ => "Connection closed".to_string(),
        },
        None => "Connection closed".to_string(),
    };
    let _ = tx.unbounded_send(ExecEvent::Exited(why));
}

/// X7: "Exited (code 0)", "Exited (code 1)", or the server's reason.
pub fn describe_exit(s: &Status) -> String {
    if s.status.as_deref() == Some("Success") {
        return "Exited (code 0)".into();
    }
    let code = s
        .details
        .as_ref()
        .and_then(|d| d.causes.as_ref())
        .into_iter()
        .flatten()
        .find(|c| c.reason.as_deref() == Some("ExitCode"))
        .and_then(|c| c.message.clone());
    if let Some(code) = code {
        return format!("Exited (code {code})");
    }
    let msg = s.message.clone().unwrap_or_default();
    if msg.contains("executable file not found") || msg.contains("no such file or directory") {
        return "This container has no shell".into();
    }
    if msg.is_empty() {
        "Connection closed".into()
    } else {
        msg
    }
}

/// X3: 403 reads "No access to exec"; other API errors keep their message.
fn exec_error(e: &kube::Error) -> KhError {
    let forbidden = error::is_forbidden(e)
        || matches!(
            e,
            kube::Error::UpgradeConnection(UpgradeConnectionError::ProtocolSwitch(s))
                if s.as_u16() == 403
        );
    if forbidden {
        return KhError::new(
            ErrorKind::Forbidden,
            "No access to exec. Your account can't create pods/exec here.",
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
    use k8s_openapi::apimachinery::pkg::apis::meta::v1::{StatusCause, StatusDetails};

    #[test]
    fn exit_descriptions() {
        let ok = Status {
            status: Some("Success".into()),
            ..Default::default()
        };
        assert_eq!(describe_exit(&ok), "Exited (code 0)");
        let failed = Status {
            status: Some("Failure".into()),
            reason: Some("NonZeroExitCode".into()),
            details: Some(StatusDetails {
                causes: Some(vec![StatusCause {
                    reason: Some("ExitCode".into()),
                    message: Some("130".into()),
                    ..Default::default()
                }]),
                ..Default::default()
            }),
            ..Default::default()
        };
        assert_eq!(describe_exit(&failed), "Exited (code 130)");
        let no_shell = Status {
            status: Some("Failure".into()),
            message: Some("exec: \"sh\": executable file not found in $PATH: unknown".into()),
            ..Default::default()
        };
        assert_eq!(describe_exit(&no_shell), "This container has no shell");
    }
}
