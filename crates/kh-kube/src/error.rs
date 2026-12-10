//! Readable connection errors (R4).

use std::error::Error as _;
use std::fmt;

use kube::client::AuthError;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ErrorKind {
    Config,
    Unreachable,
    AuthFailed,
    PluginMissing,
    Forbidden,
    Other,
}

impl ErrorKind {
    pub fn title(self) -> &'static str {
        match self {
            ErrorKind::Config => "Kubeconfig problem",
            ErrorKind::Unreachable => "Cluster unreachable",
            ErrorKind::AuthFailed => "Login failed",
            ErrorKind::PluginMissing => "Login plugin missing",
            ErrorKind::Forbidden => "No access",
            ErrorKind::Other => "Request failed",
        }
    }
}

/// An error that's safe to show: it never contains credentials or secret values.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KhError {
    pub kind: ErrorKind,
    pub message: String,
}

impl KhError {
    pub fn new(kind: ErrorKind, message: impl Into<String>) -> Self {
        Self {
            kind,
            message: message.into(),
        }
    }
}

impl fmt::Display for KhError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.kind.title(), self.message)
    }
}

impl std::error::Error for KhError {}

pub fn is_forbidden(e: &kube::Error) -> bool {
    matches!(e, kube::Error::Api(s) if s.code == 403)
}

pub fn classify(e: &kube::Error) -> KhError {
    use kube::Error as E;
    match e {
        E::Api(s) => match s.code {
            401 => KhError::new(
                ErrorKind::AuthFailed,
                "The cluster rejected your credentials. Log in again and refresh.",
            ),
            403 => KhError::new(ErrorKind::Forbidden, s.message.clone()),
            code => KhError::new(ErrorKind::Other, format!("{} (HTTP {code})", s.message)),
        },
        E::Auth(a) => classify_auth(a),
        E::InferKubeconfig(k) => KhError::new(ErrorKind::Config, k.to_string()),
        E::InferConfig(k) => KhError::new(ErrorKind::Config, k.to_string()),
        E::HyperError(_) | E::Service(_) => {
            // Auth errors from exec plugins arrive boxed inside the service stack.
            let mut src: Option<&(dyn std::error::Error + 'static)> = e.source();
            while let Some(s) = src {
                if let Some(a) = s.downcast_ref::<AuthError>() {
                    return classify_auth(a);
                }
                src = s.source();
            }
            KhError::new(ErrorKind::Unreachable, chain(e))
        }
        other => KhError::new(ErrorKind::Other, chain(other)),
    }
}

fn classify_auth(a: &AuthError) -> KhError {
    match a {
        AuthError::AuthExecStart(io) if io.kind() == std::io::ErrorKind::NotFound => KhError::new(
            ErrorKind::PluginMissing,
            "The login command from your kubeconfig wasn't found on PATH.",
        ),
        // Only stderr is shown: stdout of an exec plugin carries the token.
        AuthError::AuthExecRun { cmd, out } => {
            let stderr = String::from_utf8_lossy(&out.stderr);
            let tail: String = stderr
                .trim()
                .chars()
                .rev()
                .take(400)
                .collect::<Vec<_>>()
                .into_iter()
                .rev()
                .collect();
            KhError::new(
                ErrorKind::AuthFailed,
                format!("`{cmd}` exited with {}. {tail}", out.status),
            )
        }
        other => KhError::new(ErrorKind::AuthFailed, other.to_string()),
    }
}

fn chain(e: &dyn std::error::Error) -> String {
    let mut msg = e.to_string();
    let mut src = e.source();
    while let Some(s) = src {
        let part = s.to_string();
        if !msg.contains(&part) {
            msg.push_str(": ");
            msg.push_str(&part);
        }
        src = s.source();
    }
    msg
}
