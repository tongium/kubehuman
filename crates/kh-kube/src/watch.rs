//! Following a loaded list as it changes ([live-updates spec](../../../intent/live-updates/spec.md)).
//! `watch` only, and never on Secrets (LU2).

use std::hash::{BuildHasher, Hasher};
use std::sync::Arc;
use std::time::Duration;

use futures::channel::mpsc;
use futures::{Stream, StreamExt};
use kh_core::SnapChange;
use kh_core::browse::{RawObject, ResType};
use kh_core::live::Change;
use kube::Client;
use kube::api::{Api, DynamicObject, WatchEvent as ApiEvent, WatchParams};
use tokio::time::Instant;

use crate::browse::api_resource;
use crate::error::{self, ErrorKind, KhError};
use crate::{Backend, KubeConfigs};

/// The namespace one watch covers; `None` is the whole cluster.
pub type Part = Option<String>;

/// Where a list ended, and so where its watch starts.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Cursor {
    pub part: Part,
    pub version: String,
}

#[derive(Clone, Debug)]
pub struct WatchRequest {
    pub context: String,
    pub res: ResType,
    pub cursors: Vec<Cursor>,
}

#[derive(Debug)]
pub enum WatchEvent<C = Change> {
    /// Connected: what's on screen is current from here on.
    Open(Part),
    /// Changes in order, and where to resume. Empty when only the cursor moved.
    Changes { cursor: Cursor, changes: Vec<C> },
    /// The connection was lost; the watch retries by itself (LU10).
    Retrying { part: Part, error: KhError },
    /// The cluster no longer has the history since the cursor: list again.
    Expired(Part),
    /// This part can't be watched: no permission, or no `watch` in its API (LU2, LU9).
    Blocked { part: Part, error: KhError },
}

type Tx<C> = mpsc::UnboundedSender<WatchEvent<C>>;
/// Turns an object (deleted, if `true`) into the change it makes.
type Map<C> = fn(&ResType, bool, DynamicObject) -> Option<C>;

/// Spec Design → Watch, Batching.
#[derive(Clone, Copy)]
struct Timing {
    /// The server ends each watch after this.
    server: Duration,
    /// Still open this long after that: the connection is dead.
    grace: Duration,
    /// How long to wait for the server's first answer.
    open: Duration,
    retry_min: Duration,
    retry_max: Duration,
    /// A connection that lasted this long resets the retry wait.
    healthy: Duration,
    batch: Duration,
}

const TIMING: Timing = Timing {
    server: Duration::from_secs(290),
    grace: Duration::from_secs(5),
    open: Duration::from_secs(30),
    retry_min: Duration::from_secs(1),
    retry_max: Duration::from_secs(30),
    healthy: Duration::from_secs(5),
    batch: Duration::from_millis(250),
};

impl Backend {
    /// Follows a list from its cursors. Dropping the receiver stops it.
    pub fn watch(
        &self,
        configs: &KubeConfigs,
        req: WatchRequest,
    ) -> mpsc::UnboundedReceiver<WatchEvent> {
        self.watch_as(configs, req, raw_change)
    }

    /// Follows one of the snapshot's lists (LU1).
    pub fn watch_snapshot(
        &self,
        configs: &KubeConfigs,
        req: WatchRequest,
    ) -> mpsc::UnboundedReceiver<WatchEvent<SnapChange>> {
        self.watch_as(configs, req, crate::convert::snap_change)
    }

    fn watch_as<C: Send + 'static>(
        &self,
        configs: &KubeConfigs,
        req: WatchRequest,
        map: Map<C>,
    ) -> mpsc::UnboundedReceiver<WatchEvent<C>> {
        let (tx, rx) = mpsc::unbounded();
        let kubeconfig = (*configs.config).clone();
        // No read timeout: a quiet watch would be cut off.
        let clients = self.log_clients.clone();
        self.runtime.spawn(async move {
            let work = async {
                match crate::cached_stream_client(&clients, kubeconfig, &req.context).await {
                    Ok(client) => run(client, &req.res, req.cursors, map, TIMING, &tx).await,
                    Err(e) => block_all(req.cursors, &e, &tx),
                }
            };
            tokio::select! {
                () = work => {}
                () = crate::receiver_gone(&tx) => {}
            }
        });
        rx
    }
}

fn raw_change(res: &ResType, deleted: bool, o: DynamicObject) -> Option<Change> {
    if deleted {
        return Some(Change::Gone {
            namespace: o.metadata.namespace,
            name: o.metadata.name?,
        });
    }
    let api_version = api_resource(res).api_version;
    let raw = RawObject::from_json(serde_json::to_value(o).ok()?, &res.kind, &api_version)?;
    Some(Change::Set(Arc::new(raw)))
}

fn block_all<C>(cursors: Vec<Cursor>, e: &KhError, tx: &Tx<C>) {
    for c in cursors {
        let _ = tx.unbounded_send(WatchEvent::Blocked {
            part: c.part,
            error: e.clone(),
        });
    }
}

async fn run<C>(
    client: Client,
    res: &ResType,
    cursors: Vec<Cursor>,
    map: Map<C>,
    t: Timing,
    tx: &Tx<C>,
) {
    // LU2, B4: a watch would stream secret values into memory.
    if res.is_secret() {
        let e = KhError::new(ErrorKind::Other, "Secrets are never watched.");
        return block_all(cursors, &e, tx);
    }
    let ar = api_resource(res);
    futures::future::join_all(cursors.into_iter().map(|c| {
        let api = match &c.part {
            Some(ns) => Api::namespaced_with(client.clone(), ns, &ar),
            None => Api::all_with(client.clone(), &ar),
        };
        follow(api, res, c, map, t, tx)
    }))
    .await;
}

/// Why one connection ended.
enum End {
    /// The server closed it normally.
    Finished,
    Lost(KhError),
    Expired,
    Blocked(KhError),
}

impl End {
    fn from_error(e: &kube::Error) -> Self {
        match e {
            kube::Error::Api(s) if s.code == 410 => End::Expired,
            // 404, 405: the type is gone, or its API has no `watch`.
            kube::Error::Api(s) if matches!(s.code, 403..=405) => End::Blocked(error::classify(e)),
            _ => End::Lost(error::classify(e)),
        }
    }
}

/// Watches one part until it expires or is blocked, reconnecting as needed.
async fn follow<C>(
    api: Api<DynamicObject>,
    res: &ResType,
    mut cursor: Cursor,
    map: Map<C>,
    t: Timing,
    tx: &Tx<C>,
) {
    let params = WatchParams {
        timeout: Some(t.server.as_secs() as u32),
        bookmarks: true,
        ..Default::default()
    };
    let part = cursor.part.clone();
    let mut wait = t.retry_min;
    loop {
        let started = Instant::now();
        let opened = tokio::time::timeout(t.open, api.watch(&params, &cursor.version)).await;
        let end = match opened {
            Err(_) => End::Lost(unreachable("The cluster didn't answer.")),
            Ok(Err(e)) => End::from_error(&e),
            Ok(Ok(stream)) => {
                let _ = tx.unbounded_send(WatchEvent::Open(part.clone()));
                read(Box::pin(stream), res, &mut cursor, map, t, tx).await
            }
        };
        let healthy = started.elapsed() >= t.healthy;
        if healthy {
            wait = t.retry_min;
        }
        let error = match end {
            End::Finished if healthy => continue,
            // Closed at once, again and again: don't hammer the cluster.
            End::Finished => unreachable("The cluster closed the connection."),
            End::Lost(e) => e,
            End::Expired => {
                let _ = tx.unbounded_send(WatchEvent::Expired(part));
                return;
            }
            End::Blocked(error) => {
                let _ = tx.unbounded_send(WatchEvent::Blocked { part, error });
                return;
            }
        };
        let _ = tx.unbounded_send(WatchEvent::Retrying {
            part: part.clone(),
            error,
        });
        tokio::time::sleep(jitter(wait)).await;
        wait = (wait * 2).min(t.retry_max);
    }
}

/// Reads one connection, sending changes at most once per `batch`.
async fn read<C>(
    mut stream: impl Stream<Item = kube::Result<ApiEvent<DynamicObject>>> + Unpin,
    res: &ResType,
    cursor: &mut Cursor,
    map: Map<C>,
    t: Timing,
    tx: &Tx<C>,
) -> End {
    let dead = tokio::time::sleep(t.server + t.grace);
    tokio::pin!(dead);
    let mut pending: Vec<C> = Vec::new();
    // The next send, once something is waiting for it.
    let mut due: Option<Instant> = None;
    let mut next_ok = Instant::now();
    let end = loop {
        let event = tokio::select! {
            () = &mut dead => break End::Lost(unreachable("The cluster stopped answering.")),
            () = tokio::time::sleep_until(due.unwrap_or(next_ok)), if due.is_some() => {
                due = None;
                next_ok = Instant::now() + t.batch;
                flush(cursor, &mut pending, tx);
                continue;
            }
            event = stream.next() => event,
        };
        let version = match event {
            None => break End::Finished,
            Some(Err(e)) => break End::from_error(&e),
            Some(Ok(ApiEvent::Error(s))) => break End::from_error(&kube::Error::Api(s)),
            Some(Ok(ApiEvent::Bookmark(b))) => Some(b.metadata.resource_version),
            Some(Ok(ApiEvent::Added(o) | ApiEvent::Modified(o))) => {
                let version = o.metadata.resource_version.clone();
                pending.extend(map(res, false, o));
                version
            }
            Some(Ok(ApiEvent::Deleted(o))) => {
                let version = o.metadata.resource_version.clone();
                pending.extend(map(res, true, o));
                version
            }
        };
        if let Some(v) = version.filter(|v| !v.is_empty()) {
            cursor.version = v;
        }
        due.get_or_insert(next_ok);
    };
    if due.is_some() {
        flush(cursor, &mut pending, tx);
    }
    end
}

fn flush<C>(cursor: &Cursor, pending: &mut Vec<C>, tx: &Tx<C>) {
    let _ = tx.unbounded_send(WatchEvent::Changes {
        cursor: cursor.clone(),
        changes: std::mem::take(pending),
    });
}

fn unreachable(message: &str) -> KhError {
    KhError::new(ErrorKind::Unreachable, message)
}

/// Between half of `d` and all of it, so many watches don't retry in step.
fn jitter(d: Duration) -> Duration {
    let r = std::hash::RandomState::new().build_hasher().finish() % 1000;
    d.mul_f64(0.5 + r as f64 / 2000.)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    /// What the mock API server does with one request.
    enum Reply {
        /// A watch response with these events, then: close it, or keep it open.
        Events(Vec<String>, Then),
        Status(u16),
        /// Closes the connection without answering.
        Drop,
    }

    enum Then {
        End,
        /// Breaks off in the middle of the response.
        Cut,
        Hold,
    }

    const FAST: Timing = Timing {
        server: Duration::from_secs(290),
        grace: Duration::from_secs(5),
        open: Duration::from_secs(5),
        retry_min: Duration::from_millis(10),
        retry_max: Duration::from_millis(40),
        healthy: Duration::ZERO,
        batch: Duration::from_millis(1),
    };

    fn event(kind: &str, name: &str, rv: &str) -> String {
        format!(
            r#"{{"type":"{kind}","object":{{"apiVersion":"v1","kind":"Pod","metadata":{{"namespace":"a","name":"{name}","resourceVersion":"{rv}"}}}}}}"#
        )
    }

    /// Answers one request per reply, then nothing. Returns the client and the paths asked.
    async fn server(replies: Vec<Reply>) -> (Client, Arc<Mutex<Vec<String>>>) {
        let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let asked = Arc::new(Mutex::new(Vec::new()));
        let seen = asked.clone();
        tokio::spawn(async move {
            let mut held = Vec::new();
            for reply in replies {
                let (mut s, _) = listener.accept().await.unwrap();
                let mut head = Vec::new();
                while !head.ends_with(b"\r\n\r\n") {
                    head.push(s.read_u8().await.unwrap());
                }
                let head = String::from_utf8(head).unwrap();
                let path = head.split(' ').nth(1).unwrap().to_string();
                seen.lock().unwrap().push(path);
                match reply {
                    Reply::Drop => {}
                    Reply::Status(code) => {
                        let body = format!(
                            r#"{{"kind":"Status","apiVersion":"v1","status":"Failure","message":"no","reason":"no","code":{code}}}"#
                        );
                        let len = body.len();
                        let r = format!(
                            "HTTP/1.1 {code} X\r\ncontent-type: application/json\r\ncontent-length: {len}\r\nconnection: close\r\n\r\n{body}"
                        );
                        s.write_all(r.as_bytes()).await.unwrap();
                    }
                    Reply::Events(events, then) => {
                        s.write_all(
                            b"HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ntransfer-encoding: chunked\r\nconnection: close\r\n\r\n",
                        )
                        .await
                        .unwrap();
                        for e in events {
                            let chunk = format!("{:x}\r\n{e}\n\r\n", e.len() + 1);
                            s.write_all(chunk.as_bytes()).await.unwrap();
                        }
                        match then {
                            Then::End => s.write_all(b"0\r\n\r\n").await.unwrap(),
                            Then::Cut => {}
                            Then::Hold => held.push(s),
                        }
                    }
                }
            }
            std::future::pending::<()>().await;
        });
        let config = kube::Config::new(url.parse().unwrap());
        (Client::try_from(config).unwrap(), asked)
    }

    fn cursor(part: Option<&str>, version: &str) -> Cursor {
        Cursor {
            part: part.map(String::from),
            version: version.into(),
        }
    }

    /// Runs a pod watch from version 5 and describes its events until `n` have come.
    async fn events(replies: Vec<Reply>, t: Timing, n: usize) -> (Vec<String>, Vec<String>) {
        let (client, asked) = server(replies).await;
        let (tx, mut rx) = mpsc::unbounded();
        let task = tokio::spawn(async move {
            run(
                client,
                &ResType::pods(),
                vec![cursor(None, "5")],
                raw_change,
                t,
                &tx,
            )
            .await
        });
        let mut out = Vec::new();
        while out.len() < n {
            let ev = tokio::time::timeout(Duration::from_secs(10), rx.next())
                .await
                .expect("an event in time");
            let Some(ev) = ev else { break };
            out.push(match ev {
                WatchEvent::Open(_) => "open".into(),
                WatchEvent::Changes { cursor, changes } => {
                    let list: Vec<String> = changes
                        .iter()
                        .map(|c| match c {
                            Change::Set(o) => format!("+{}", o.key()),
                            Change::Gone { name, .. } => format!("-{name}"),
                        })
                        .collect();
                    format!("{} @{}", list.join(" "), cursor.version)
                }
                WatchEvent::Retrying { .. } => "retrying".into(),
                WatchEvent::Expired(_) => "expired".into(),
                WatchEvent::Blocked { error, .. } => format!("blocked {:?}", error.kind),
            });
        }
        task.abort();
        let asked = asked.lock().unwrap().clone();
        (out, asked)
    }

    #[tokio::test]
    async fn resumes_where_the_last_connection_ended() {
        let bookmark = r#"{"type":"BOOKMARK","object":{"apiVersion":"v1","kind":"Pod","metadata":{"resourceVersion":"9"}}}"#;
        let slow = Timing {
            batch: Duration::from_millis(100),
            ..FAST
        };
        let first = vec![
            event("ADDED", "x", "6"),
            event("DELETED", "y", "7"),
            bookmark.into(),
        ];
        let (got, asked) = events(
            vec![
                Reply::Events(first, Then::End),
                Reply::Events(vec![event("MODIFIED", "x", "12")], Then::Hold),
            ],
            slow,
            // The first change may arrive on its own or with the rest.
            4,
        )
        .await;
        assert_eq!(got[0], "open");
        assert!(got.iter().any(|e| e.ends_with("@9")), "{got:?}");
        assert!(!got.contains(&"retrying".to_string()), "{got:?}");
        assert!(asked[0].contains("watch=true") && asked[0].contains("resourceVersion=5"));
        assert!(asked[0].contains("allowWatchBookmarks=true"));
        assert!(asked[1].contains("resourceVersion=9"), "{asked:?}");
    }

    #[tokio::test]
    async fn reconnects_after_a_dropped_connection() {
        let (got, asked) = events(
            vec![
                Reply::Events(vec![event("ADDED", "x", "6")], Then::Cut),
                Reply::Drop,
                Reply::Status(500),
                Reply::Events(vec![], Then::Hold),
            ],
            FAST,
            5,
        )
        .await;
        // kube reports a cut stream as its end, so the first reconnect is at once.
        assert_eq!(got, ["open", "+a/x @6", "retrying", "retrying", "open"]);
        assert!(asked[3].contains("resourceVersion=6"), "{asked:?}");
    }

    #[tokio::test]
    async fn a_connection_closed_at_once_counts_as_lost() {
        let t = Timing {
            healthy: Duration::from_secs(5),
            ..FAST
        };
        let (got, _) = events(vec![Reply::Events(vec![], Then::End)], t, 2).await;
        assert_eq!(got, ["open", "retrying"]);
    }

    #[tokio::test]
    async fn expired_history_asks_for_a_new_list() {
        // As an error event inside the stream, and as the response itself.
        let gone = r#"{"type":"ERROR","object":{"kind":"Status","apiVersion":"v1","status":"Failure","message":"too old","reason":"Expired","code":410}}"#;
        let (got, _) = events(vec![Reply::Events(vec![gone.into()], Then::Hold)], FAST, 9).await;
        assert_eq!(got, ["open", "expired"]);
        let (got, _) = events(vec![Reply::Status(410)], FAST, 9).await;
        assert_eq!(got, ["expired"]);
    }

    #[tokio::test]
    async fn no_permission_or_no_watch_stops_for_good() {
        let (got, asked) = events(vec![Reply::Status(403)], FAST, 9).await;
        assert_eq!(got, ["blocked Forbidden"]);
        assert_eq!(asked.len(), 1);
        let (got, _) = events(vec![Reply::Status(405)], FAST, 9).await;
        assert_eq!(got, ["blocked Other"]);
    }

    #[tokio::test]
    async fn a_silent_connection_counts_as_dead() {
        let t = Timing {
            server: Duration::from_millis(50),
            grace: Duration::from_millis(50),
            ..FAST
        };
        let (got, _) = events(vec![Reply::Events(vec![], Then::Hold)], t, 2).await;
        assert_eq!(got, ["open", "retrying"]);
    }

    #[tokio::test]
    async fn secrets_are_refused_without_a_request() {
        let (client, asked) = server(vec![Reply::Status(500)]).await;
        let (tx, mut rx) = mpsc::unbounded();
        let secrets = ResType {
            group: String::new(),
            version: "v1".into(),
            kind: "Secret".into(),
            plural: "secrets".into(),
            namespaced: true,
        };
        run(
            client,
            &secrets,
            vec![cursor(Some("a"), "1")],
            raw_change,
            FAST,
            &tx,
        )
        .await;
        assert!(matches!(
            rx.next().await,
            Some(WatchEvent::Blocked { part: Some(p), .. }) if p == "a"
        ));
        assert!(asked.lock().unwrap().is_empty());
    }

    #[test]
    fn jitter_stays_in_range() {
        let d = Duration::from_secs(4);
        for _ in 0..100 {
            let j = jitter(d);
            assert!(j >= d / 2 && j <= d);
        }
    }
}
