//! Pod logs ([logs spec](../../../intent/logs/spec.md)). `GET pods/{name}/log` only.

use std::pin::Pin;

use futures::channel::mpsc;
use futures::{AsyncBufRead, AsyncBufReadExt, StreamExt};
use k8s_openapi::api::core::v1::Pod;
use kube::api::{Api, LogParams};

use crate::error::{self, ErrorKind, KhError};
use crate::{Backend, KubeConfigs};

/// L3: a single load is capped at 10 MB.
pub const LIMIT_BYTES: i64 = 10 * 1024 * 1024;
/// Lines are sent in batches of whatever has arrived, up to this many.
const BATCH: usize = 500;
/// How often a stream checks whether its receiver was dropped.
const CANCEL_POLL: std::time::Duration = std::time::Duration::from_secs(1);

#[derive(Clone, Debug)]
pub struct LogRequest {
    pub context: String,
    pub namespace: String,
    pub pod: String,
    pub container: String,
    /// L4: the last terminated run.
    pub previous: bool,
    /// L3: the last N lines.
    pub tail_lines: i64,
    /// L5: keep streaming new lines.
    pub follow: bool,
}

#[derive(Debug)]
pub enum LogEvent {
    /// Raw lines, each starting with the API's RFC 3339 timestamp.
    Lines(Vec<String>),
    Failed(KhError),
    /// The stream ended: all lines loaded, or the container stopped while following.
    Done,
}

impl Backend {
    /// Streams a container's logs. Dropping the receiver cancels it.
    pub fn logs(
        &self,
        configs: &KubeConfigs,
        req: LogRequest,
    ) -> mpsc::UnboundedReceiver<LogEvent> {
        let (tx, rx) = mpsc::unbounded();
        let kubeconfig = (*configs.config).clone();
        let clients = self.log_clients.clone();
        self.runtime.spawn(async move {
            let work = async {
                let client =
                    crate::cached_stream_client(&clients, kubeconfig, &req.context).await?;
                let api: Api<Pod> = Api::namespaced(client, &req.namespace);
                let reader = api
                    .log_stream(&req.pod, &params(&req))
                    .await
                    .map_err(|e| log_error(&e))?;
                stream_lines(Box::pin(reader), &tx).await
            };
            // A followed quiet container sends nothing, so a failed send can't be
            // relied on to notice the receiver is gone; watch for it directly.
            let res = tokio::select! {
                res = work => res,
                () = receiver_gone(&tx) => return,
            };
            if let Err(e) = res {
                let _ = tx.unbounded_send(LogEvent::Failed(e));
            }
            let _ = tx.unbounded_send(LogEvent::Done);
        });
        rx
    }
}

/// Resolves once the receiver is dropped (the view closed or switched logs).
async fn receiver_gone(tx: &mpsc::UnboundedSender<LogEvent>) {
    while !tx.is_closed() {
        tokio::time::sleep(CANCEL_POLL).await;
    }
}

fn params(req: &LogRequest) -> LogParams {
    LogParams {
        container: Some(req.container.clone()),
        follow: req.follow,
        // Following has no end, so a byte cap would stop it; the UI caps lines instead.
        limit_bytes: (!req.follow).then_some(LIMIT_BYTES),
        previous: req.previous,
        tail_lines: Some(req.tail_lines),
        timestamps: true,
        ..Default::default()
    }
}

/// L13: a 403 reads "No access to logs"; other API errors keep their message, which
/// names the waiting reason for a container that hasn't started.
fn log_error(e: &kube::Error) -> KhError {
    if error::is_forbidden(e) {
        return KhError::new(
            ErrorKind::Forbidden,
            "No access to logs. Your account can't read pods/log here.",
        );
    }
    match e {
        kube::Error::Api(s) => KhError::new(ErrorKind::Other, s.message.clone()),
        other => error::classify(other),
    }
}

/// Reads lines (lossy UTF-8) and sends them in batches of what's ready.
async fn stream_lines(
    reader: Pin<Box<dyn AsyncBufRead + Send>>,
    tx: &mpsc::UnboundedSender<LogEvent>,
) -> Result<(), KhError> {
    let lines = futures::stream::unfold(Some(reader), |reader| async move {
        let mut r = reader?;
        let mut buf = Vec::new();
        match r.read_until(b'\n', &mut buf).await {
            Ok(0) => None,
            Ok(_) => {
                while matches!(buf.last(), Some(b'\n' | b'\r')) {
                    buf.pop();
                }
                Some((Ok(String::from_utf8_lossy(&buf).into_owned()), Some(r)))
            }
            // Stop after reporting the error once.
            Err(e) => Some((Err(e), None)),
        }
    });
    let mut chunks = std::pin::pin!(lines.ready_chunks(BATCH));
    while let Some(chunk) = chunks.next().await {
        let mut batch = Vec::with_capacity(chunk.len());
        let mut failed = None;
        for item in chunk {
            match item {
                Ok(line) => batch.push(line),
                Err(e) => failed = Some(e),
            }
        }
        if !batch.is_empty() && tx.unbounded_send(LogEvent::Lines(batch)).is_err() {
            return Ok(()); // receiver gone: cancelled
        }
        if let Some(e) = failed {
            return Err(KhError::new(
                ErrorKind::Unreachable,
                format!("The log stream stopped: {e}"),
            ));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test(start_paused = true)]
    async fn stream_stops_when_receiver_dropped() {
        let (tx, rx) = mpsc::unbounded::<LogEvent>();
        let gone = tokio::spawn(async move { receiver_gone(&tx).await });
        tokio::time::sleep(CANCEL_POLL * 3).await;
        assert!(!gone.is_finished());
        drop(rx);
        tokio::time::sleep(CANCEL_POLL * 2).await;
        assert!(gone.is_finished());
    }

    #[test]
    fn follow_drops_the_byte_cap() {
        let mut req = LogRequest {
            context: "c".into(),
            namespace: "n".into(),
            pod: "p".into(),
            container: "app".into(),
            previous: true,
            tail_lines: 1000,
            follow: false,
        };
        let p = params(&req);
        assert_eq!(p.limit_bytes, Some(LIMIT_BYTES));
        assert!(p.timestamps && p.previous);
        assert_eq!(p.tail_lines, Some(1000));
        req.follow = true;
        assert_eq!(params(&req).limit_bytes, None);
    }

    #[test]
    fn lines_are_batched_and_lossy() {
        let rt = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        let (tx, mut rx) = mpsc::unbounded();
        let data: &'static [u8] = b"a\r\nb\n\xffc\nlast-without-newline";
        rt.block_on(stream_lines(Box::pin(data), &tx)).unwrap();
        drop(tx);
        let mut got = Vec::new();
        while let Ok(LogEvent::Lines(v)) = rx.try_recv() {
            got.extend(v);
        }
        assert_eq!(got, vec!["a", "b", "\u{fffd}c", "last-without-newline"]);
    }
}
