# Spec: kubehuman v1

From: [intent.md](./intent.md). Status: ready for product owner review.

**Scope:**
- switch context;
- view and copy secrets;
- search config;
- filter by namespace.

Browsing resources is deferred.

## Requirements

### Context
- **R1.** Load contexts from `KUBECONFIG` (merged) or `~/.kube/config`, and start on `current-context`.
- **R2.** A picker you can filter by typing lets the user switch context. The active context and namespace are always visible.
- **R3.** Never write to the kubeconfig file. `kubectl`'s current context stays unchanged.
- **R4.** If a connection or login fails, show a readable error (unreachable, auth failed, plugin missing, forbidden). The app stays usable.

### Secrets
- **R5.** List secrets with name, namespace, type, number of keys and age.
- **R6.** Show values decoded from base64 and **masked**. The user can reveal one key or all keys. Values re-mask when the user leaves the secret.
- **R7.** **Copy value** on each key copies the decoded value without needing to reveal it. The confirmation shows the key name only.
- **R8.** Binary values are shown as "binary, N bytes" and are copied as base64.

### Config search
- **R9.** A case-insensitive substring search over keys and values in:
  - ConfigMaps;
  - Secret keys;
  - workload `env`/`envFrom`.
- **R10.** Searching secret **values** is off by default. An explicit toggle turns it on, and matches stay masked.
- **R11.** Results are grouped by resource, with a snippet of the match. Each ConfigMap or Secret result lists the workloads that use it.
- **R12.** Opening a result jumps to the matched key. Results stream in as they load.

### Namespace filter
- **R13.** Scope can be all namespaces, one, or several. It defaults to the context's namespace and is remembered per context.
- **R14.** If listing namespaces is forbidden, the user can type namespace names. Namespaces the user can't read show as "no access".

### Freshness
- **R15.** Data is a snapshot cached in memory per context. A **Refresh** action re-fetches it, and the snapshot's age is shown.

## Design
- **Stack:**
  - Rust and [GPUI](https://gpui.rs/), pinned to an exact version or git revision;
  - `kube` and `k8s-openapi`;
  - `secrecy`/`zeroize` for in-memory secret values.
- **Crates:**
  - `kubehuman`: the GPUI app.
  - `kh-core`: models, scope and the search index.
  - `kh-kube`: the client and data fetching.

  Only `kubehuman` depends on GPUI.
- **Async:**
  - kube-rs runs on a tokio runtime in its own thread.
  - The UI sends requests over channels and awaits the replies with `cx.spawn`.
  - Each request is tagged with the context it belongs to. Results from a previous context are dropped.
- **Context switching:**
  - Each switch builds a new `kube::Client` from the in-memory kubeconfig.
  - At startup the app reads `PATH` from the user's login shell, so cloud login plugins can be found when the app is opened from Finder.
- **Fetching:**
  - Only `list` and `get`, paginated, with up to 8 requests at once.
  - A 403 on a cluster-wide list falls back to listing per namespace.
  - Secret values are wrapped in `secrecy` types as soon as they arrive.
- **Search:** an in-memory index built from the snapshot, plus a map from each ConfigMap/Secret to the workloads that use it.
- **Clipboard:**
  - Copying uses GPUI's clipboard API.
  - On macOS, copied values get the concealed-type marker so clipboard managers can skip them.
  - An optional auto-clear after 30s is available.
- **Persistence:** only a settings file, holding the namespace filter per context. It never holds values. `tracing` logs never include values.

## How each constraint is met
| Constraint | How |
|---|---|
| Read-only | Only `get`/`list` requests are made, and the kubeconfig file is never written. |
| User's RBAC | Credentials come from kubeconfig only, and a 403 shows as "no access". |
| Nothing in the cluster | It's a local binary. |
| Secrets safe | Values stay in memory only, wrapped in `secrecy`, masked by default and kept out of logs. |
| Responsive | Kubernetes I/O runs off the UI thread, with paginated fetches, streamed results and a cached snapshot. |

## Open questions from the intent
| Question | Answer |
|---|---|
| Form factor | Desktop app (Rust + GPUI). |
| Secret value search | Allowed, behind a toggle that's off by default, with matches masked (R10). |
| Multi-cluster search | Not in v1. Carried forward. |
| Pod logs | Out of scope for v1. |
| Live updates | Snapshot plus Refresh (R15). Watching for live updates is carried forward. |
| Browse resources | Carried forward to a later spec. |

## Areas of concern
1. **GPUI is pre-1.0 and changes often:** pin a version and keep GPUI code inside the `kubehuman` crate.
2. **Platforms:** macOS first, then Linux? *Needs a decision.*
3. **Exec-plugin login:** test against EKS, GKE and OIDC clusters.
4. **Clipboard leaks a copied secret:** should auto-clear be on by default? *Needs a decision.*
5. **Cluster-wide `list secrets`:** it uses memory, and it may set off audit alerts. Warn the user before an all-namespaces secret fetch.
