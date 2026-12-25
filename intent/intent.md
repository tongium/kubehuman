# Intent: kubehuman — a Kubernetes viewer for humans

Author: Warinthorn Tuadsin. Status: draft.

## Problem
Simple read-only questions take too many `kubectl` steps:
- **Read a secret:** `get -o jsonpath` and then `base64 -d`, one key at a time.
- **Find where a config value is set and who uses it:** search ConfigMaps, Secrets and env vars by hand.
- **Understand what's running and why it's unhealthy:** several `get`/`describe` calls.

Existing dashboards are heavy or have to be installed in the cluster.

## Proposed outcome
Anyone with cluster access can, in seconds and without knowing `kubectl`:
- read secret values (revealed on purpose) and copy them;
- search by key or value and see where it's defined and who uses it;
- browse resources and see how they relate;
- see and switch the current cluster and namespace.

## Affected users and systems
- **Users:** developers, on-call engineers and SREs, and people new to a cluster.
- **Systems:** Kubernetes clusters, reached through the user's kubeconfig.

## Constraints
- Read-only by default, and it uses only the user's own kubeconfig identity and permissions (RBAC). Every change needs an explicit, confirmed Save: see [manage](manage/intent.md).
- Nothing installed in the cluster.
- Secret values are never written to disk or logs, never sent off the machine, and stay hidden until revealed.
- Stays responsive on large clusters.
- **Out of scope:** replacing kubectl, Helm or GitOps tools. Editing was added later: see [manage](manage/intent.md). Pod logs and resource usage were added later: see [logs](logs/intent.md) and [usage](usage/intent.md). Port forwarding and shells were added later: see [port forward](port-forward/intent.md) and [exec](exec/intent.md).

## Open questions
- Form factor?
- Search secret values: allowed, and how is it safeguarded?
- Multi-cluster search in v1?
- Pod logs?
- Live updates or snapshot?
