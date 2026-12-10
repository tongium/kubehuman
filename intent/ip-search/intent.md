# Intent: find by IP

Drafted from the user's request in a session, for the product owner to confirm. Status: draft.
Parent: [../intent.md](../intent.md).

## Problem
- An IP shows up in a log, an alert or a network error, and nobody knows what it belongs to.
- Finding it means `kubectl get pods -A -o wide | grep`, then the same for Services and Nodes.

## Affected users
Same as the parent intent. Mostly on-call engineers chasing network problems.

## Constraints
Same as the parent intent: read-only, the user's own RBAC, responsive on large clusters.
