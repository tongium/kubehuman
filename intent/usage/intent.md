# Intent: resource usage

Drafted from the user's request in a session, for the product owner to confirm. Status: draft.
Parent: [../intent.md](../intent.md). This changes the parent's "metrics out of scope".

## Problem
- When a node is under pressure, finding which pods use the most CPU or memory takes `kubectl top`, `describe node` and manual sorting.
- Usage alone doesn't say if a pod is misbehaving: it has to be compared with its requests and limits.

## Affected users
Same as the parent intent. Mostly SREs and on-call engineers.

## Constraints
- Same as the parent intent: read-only, the user's own RBAC, nothing installed in the cluster.
- Usage comes from what the cluster already exposes. Clusters without it still work.
