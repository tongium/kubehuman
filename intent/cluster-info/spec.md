# Spec: cluster info

From: [intent.md](./intent.md). Status: draft for product owner review. Extends [../spec.md](../spec.md); its rules still apply.

## Requirements
- **C1.** **Cluster Info** (Go menu, ⌘I, or a click on the bottom bar's context name) opens a sheet for the current context.
- **C2.** It shows:

  | Field | From |
  |---|---|
  | Context, cluster, user | kubeconfig names |
  | Default namespace | kubeconfig, or "default" |
  | API server | kubeconfig `server` URL, copyable |
  | Kubernetes version | `GET /version`: git version and platform |

  Names only: tokens, certificates and exec settings are never shown.
- **C3.** The version loads when the sheet opens. If it fails, the field says why (R4); the other fields still show.

## Design
- **Fetch:** `kh-kube` adds `Backend::server_info(context)`: the kubeconfig fields plus `Client::apiserver_version()`. A `get`, so the app stays read-only.
- Nothing is cached: the sheet asks again each time it opens.

## Out of scope
- Node counts and capacity: the Nodes page (B1, U3) has them.
- Who the user is to the API server (needs a create call, `SelfSubjectReview`).
