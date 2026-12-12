//! kubectl commands shown in the Commands tab (browse B6b). Never run by the app.

use std::collections::BTreeSet;
use std::ops::Range;

use serde_json::Value;

/// A TCP port a Pod's container or a Service declares.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Port {
    pub port: i64,
    /// The port's name, if any.
    pub name: Option<String>,
    /// For a Pod: the container that declares it.
    pub container: Option<String>,
}

fn base(context: Option<&str>, verb: &[&str], namespace: Option<&str>) -> Vec<String> {
    let mut parts = vec!["kubectl".to_string()];
    if let Some(c) = context {
        parts.extend(["--context".into(), quote(c)]);
    }
    parts.extend(verb.iter().map(|v| v.to_string()));
    if let Some(ns) = namespace {
        parts.extend(["-n".into(), quote(ns)]);
    }
    parts
}

/// `kubectl --context <ctx> exec -it -n <ns> <pod> -c <container> -- sh`.
pub fn exec(context: Option<&str>, namespace: Option<&str>, pod: &str, container: &str) -> String {
    let mut parts = base(context, &["exec", "-it"], namespace);
    parts.extend([
        quote(pod),
        "-c".into(),
        quote(container),
        "--".into(),
        "sh".into(),
    ]);
    parts.join(" ")
}

/// `kubectl --context <ctx> port-forward -n <ns> <kind>/<name> <local>:<remote>`.
/// `kind` is `pod` or `svc`.
pub fn port_forward(
    context: Option<&str>,
    namespace: Option<&str>,
    kind: &str,
    name: &str,
    local: i64,
    remote: i64,
) -> String {
    let mut parts = base(context, &["port-forward"], namespace);
    parts.extend([
        quote(&format!("{kind}/{name}")),
        format!("{local}:{remote}"),
    ]);
    parts.join(" ")
}

/// A local port for each remote port, in order, so the commands can't trip up:
/// - ports below 1024 need root to bind, so they move to 8000 + port (80 → 8080, 443 → 8443);
/// - no two share a local port: a clash steps up to the next free one. Ports from 1024
///   keep their number and are placed first, so `80` and `8080` give `8081:80` and `8080:8080`.
pub fn local_ports(remote: &[i64]) -> Vec<i64> {
    let mut taken: BTreeSet<i64> = BTreeSet::new();
    let mut out = vec![0; remote.len()];
    let high = remote.iter().enumerate().filter(|(_, p)| **p >= 1024);
    let low = remote.iter().enumerate().filter(|(_, p)| **p < 1024);
    for (i, &p) in high.chain(low) {
        let mut l = if p < 1024 { p + 8000 } else { p };
        while taken.contains(&l) || l > 65535 {
            l = if l >= 65535 { 1024 } else { l + 1 };
        }
        taken.insert(l);
        out[i] = l;
    }
    out
}

/// What a word in a command is, for colouring (shell syntax).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShellToken {
    /// `kubectl`, its subcommand, and the program after `--`.
    Command,
    /// `-n`, `--context`, `-it`.
    Flag,
    /// A flag's value: the context, namespace or container.
    Value,
    /// `8080:80`.
    Port,
    /// `--`.
    Punct,
}

/// Colours a command built here: words split on spaces, single quotes kept together.
pub fn shell_tokens(cmd: &str) -> Vec<(Range<usize>, ShellToken)> {
    let mut words: Vec<Range<usize>> = Vec::new();
    let (mut start, mut quoted) = (None, false);
    for (i, c) in cmd.char_indices() {
        match c {
            '\'' => {
                quoted = !quoted;
                start.get_or_insert(i);
            }
            ' ' if !quoted => {
                if let Some(s) = start.take() {
                    words.push(s..i);
                }
            }
            _ => {
                start.get_or_insert(i);
            }
        }
    }
    if let Some(s) = start {
        words.push(s..cmd.len());
    }
    let mut out = Vec::new();
    let (mut want_cmd, mut want_value, mut after_dashes) = (true, false, false);
    for (n, r) in words.into_iter().enumerate() {
        let w = &cmd[r.clone()];
        let kind = if after_dashes {
            Some(ShellToken::Command)
        } else if want_value {
            want_value = false;
            Some(ShellToken::Value)
        } else if w == "--" {
            after_dashes = true;
            Some(ShellToken::Punct)
        } else if w.starts_with('-') {
            want_value = matches!(w, "--context" | "-n" | "-c");
            Some(ShellToken::Flag)
        } else if n == 0 || want_cmd {
            want_cmd = n == 0;
            Some(ShellToken::Command)
        } else if w.split_once(':').is_some_and(|(a, b)| {
            [a, b]
                .iter()
                .all(|x| !x.is_empty() && x.bytes().all(|c| c.is_ascii_digit()))
        }) {
            Some(ShellToken::Port)
        } else {
            None
        };
        if let Some(k) = kind {
            out.push((r, k));
        }
    }
    out
}

/// TCP ports from a Pod's app containers (`spec.containers[].ports`).
/// port-forward is TCP only, so UDP and SCTP ports are left out.
/// A port declared by two containers is listed once (they share the Pod's network).
pub fn pod_ports(pod: &Value) -> Vec<Port> {
    let mut seen = BTreeSet::new();
    let containers = pod.pointer("/spec/containers").and_then(Value::as_array);
    containers
        .into_iter()
        .flatten()
        .flat_map(|c| {
            let cname = c.get("name").and_then(Value::as_str).map(str::to_string);
            ports_of(c.get("ports"), "containerPort")
                .into_iter()
                .map(move |mut p| {
                    p.container = cname.clone();
                    p
                })
        })
        .filter(|p| seen.insert(p.port))
        .collect()
}

/// TCP ports from a Service's `spec.ports`.
pub fn service_ports(svc: &Value) -> Vec<Port> {
    let mut seen = BTreeSet::new();
    let mut ports = ports_of(svc.pointer("/spec/ports"), "port");
    ports.retain(|p| seen.insert(p.port));
    ports
}

fn ports_of(list: Option<&Value>, key: &str) -> Vec<Port> {
    list.and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|p| p.get("protocol").and_then(Value::as_str).unwrap_or("TCP") == "TCP")
        .filter_map(|p| {
            Some(Port {
                port: p.get(key)?.as_i64()?,
                name: p.get("name").and_then(Value::as_str).map(str::to_string),
                container: None,
            })
        })
        .collect()
}

/// POSIX single-quoting, only when the word has characters a shell would treat specially.
fn quote(s: &str) -> String {
    let plain = !s.is_empty()
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || "-_.:/@=+,%".contains(c));
    if plain {
        s.to_string()
    } else {
        format!("'{}'", s.replace('\'', r"'\''"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn builds_exec() {
        assert_eq!(
            exec(Some("prod"), Some("web"), "api-7d9", "app"),
            "kubectl --context prod exec -it -n web api-7d9 -c app -- sh"
        );
        assert_eq!(exec(None, None, "p", "c"), "kubectl exec -it p -c c -- sh");
    }

    #[test]
    fn builds_port_forward() {
        assert_eq!(
            port_forward(Some("prod"), Some("web"), "svc", "api", 8080, 8080),
            "kubectl --context prod port-forward -n web svc/api 8080:8080"
        );
        assert_eq!(
            port_forward(None, None, "pod", "p", 8080, 80),
            "kubectl port-forward pod/p 8080:80"
        );
    }

    #[test]
    fn picks_safe_distinct_local_ports() {
        assert_eq!(local_ports(&[80, 443, 9090]), vec![8080, 8443, 9090]);
        // 8080 keeps its number; 80 steps past it.
        assert_eq!(local_ports(&[80, 8080]), vec![8081, 8080]);
        assert_eq!(local_ports(&[80, 8080, 8081]), vec![8082, 8080, 8081]);
        assert_eq!(local_ports(&[65535]), vec![65535]);
    }

    #[test]
    fn colours_words() {
        use ShellToken::*;
        let cmd = "kubectl --context 'a b' port-forward -n web svc/api 8080:80";
        let got: Vec<_> = shell_tokens(cmd)
            .into_iter()
            .map(|(r, k)| (&cmd[r], k))
            .collect();
        assert_eq!(
            got,
            vec![
                ("kubectl", Command),
                ("--context", Flag),
                ("'a b'", Value),
                ("port-forward", Command),
                ("-n", Flag),
                ("web", Value),
                ("8080:80", Port),
            ]
        );
        let cmd = "kubectl exec -it p -c app -- sh";
        let kinds: Vec<_> = shell_tokens(cmd).into_iter().map(|(_, k)| k).collect();
        assert_eq!(
            kinds,
            vec![Command, Command, Flag, Flag, Value, Punct, Command]
        );
    }

    #[test]
    fn quotes_odd_context_names() {
        assert_eq!(
            exec(Some("arn:aws:eks:us-east-1:1:cluster/x"), None, "p", "c"),
            "kubectl --context arn:aws:eks:us-east-1:1:cluster/x exec -it p -c c -- sh"
        );
        assert_eq!(
            exec(Some("my ctx's"), None, "p", "c"),
            r"kubectl --context 'my ctx'\''s' exec -it p -c c -- sh"
        );
    }

    #[test]
    fn reads_tcp_ports() {
        let pod = json!({"spec": {"containers": [
            {"name": "app", "ports": [
                {"name": "http", "containerPort": 8080},
                {"containerPort": 53, "protocol": "UDP"}
            ]},
            {"name": "side", "ports": [{"containerPort": 9090, "protocol": "TCP"}]},
            {"name": "dup", "ports": [{"containerPort": 9090}]},
            {"name": "none"}
        ]}});
        let ports = pod_ports(&pod);
        assert_eq!(ports.len(), 2, "9090 again on `dup` is listed once");
        assert_eq!(ports[0].port, 8080);
        assert_eq!(ports[0].name.as_deref(), Some("http"));
        assert_eq!(ports[0].container.as_deref(), Some("app"));
        assert_eq!(ports[1].container.as_deref(), Some("side"));

        let svc = json!({"spec": {"ports": [{"name": "web", "port": 80, "targetPort": 8080}]}});
        assert_eq!(service_ports(&svc)[0].port, 80);
        assert!(service_ports(&json!({})).is_empty());
    }
}
