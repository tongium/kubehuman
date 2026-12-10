//! Cluster info (cluster-info spec C1–C3): kubeconfig names and the server version.

use futures::channel::oneshot;

use crate::{Backend, KhError, KubeConfigs, error};

/// What the kubeconfig says about a context. Names and the server URL only:
/// never tokens, certificates or exec settings.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ContextDetails {
    pub context: String,
    pub cluster: String,
    pub user: Option<String>,
    pub namespace: Option<String>,
    pub server: Option<String>,
}

/// `GET /version`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ServerVersion {
    pub git_version: String,
    pub platform: String,
}

impl KubeConfigs {
    /// C2: the context's names and server URL.
    pub fn details(&self, context: &str) -> Option<ContextDetails> {
        let named = self.config.contexts.iter().find(|c| c.name == context)?;
        let ctx = named.context.as_ref()?;
        let server = self
            .config
            .clusters
            .iter()
            .find(|c| c.name == ctx.cluster)
            .and_then(|c| c.cluster.as_ref())
            .and_then(|c| c.server.as_deref())
            .map(strip_userinfo);
        Some(ContextDetails {
            context: named.name.clone(),
            cluster: ctx.cluster.clone(),
            user: ctx.user.clone(),
            namespace: ctx.namespace.clone(),
            server,
        })
    }
}

/// A server URL can carry `user:password@`; it's never shown.
fn strip_userinfo(url: &str) -> String {
    let (scheme, rest) = url.split_once("://").unwrap_or(("", url));
    let host_end = rest.find('/').unwrap_or(rest.len());
    let rest = match rest[..host_end].rfind('@') {
        Some(at) => &rest[at + 1..],
        None => rest,
    };
    if scheme.is_empty() {
        rest.to_string()
    } else {
        format!("{scheme}://{rest}")
    }
}

impl Backend {
    /// C3: the server's version. A `get`, so the app stays read-only.
    pub fn server_version(
        &self,
        configs: &KubeConfigs,
        context: String,
    ) -> oneshot::Receiver<Result<ServerVersion, KhError>> {
        let (tx, rx) = oneshot::channel();
        let kubeconfig = (*configs.config).clone();
        let clients = self.clients.clone();
        self.runtime.spawn(async move {
            let res = async {
                let client = crate::cached_client(&clients, kubeconfig, &context).await?;
                let v = client
                    .apiserver_version()
                    .await
                    .map_err(|e| error::classify(&e))?;
                Ok(ServerVersion {
                    git_version: v.git_version,
                    platform: v.platform,
                })
            }
            .await;
            let _ = tx.send(res);
        });
        rx
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn server_urls_never_show_credentials() {
        assert_eq!(
            strip_userinfo("https://10.0.0.1:6443"),
            "https://10.0.0.1:6443"
        );
        assert_eq!(
            strip_userinfo("https://admin:hunter2@k8s.example.com/prefix"),
            "https://k8s.example.com/prefix"
        );
        assert_eq!(strip_userinfo("https://h/a@b"), "https://h/a@b");
    }
}
