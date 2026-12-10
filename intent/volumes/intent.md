# Intent: volumes and disk usage

Drafted from the user's request in a session, for the product owner to confirm. Status: draft.
Parent: [../intent.md](../intent.md).

## Problem
- A PersistentVolumeClaim that fills up breaks its app (databases stop writing, queues stall), often with no warning beforehand.
- Checking how full a claim is takes `kubectl exec … df` in a pod that mounts it, or a monitoring stack the user may not have.
- It isn't obvious which pods use a claim, or whether anything mounts it at all.

## Affected users
Same as the parent intent. Mostly SREs and on-call engineers.

## Constraints
- Same as the parent intent: read-only, the user's own RBAC, nothing installed in the cluster.
- Works without Prometheus. Clusters that don't expose disk usage still list their claims.
