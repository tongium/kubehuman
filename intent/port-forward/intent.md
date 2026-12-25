# Intent: port forward

Drafted from the user's request in a session, for the product owner to confirm. Status: draft.
Parent: [../intent.md](../intent.md). This changes the parent's and [browse](../browse/spec.md)'s "port-forward out of scope".

## Problem
- Reaching a pod or Service from the laptop (a dashboard, a database, an admin port) means copying a `kubectl port-forward` command into a terminal and keeping that terminal open.
- With several forwards open across terminals, it's hard to tell which local port goes where, or which are still alive.

## Affected users
Same as the parent intent.

## Constraints
- Same as the parent intent: the user's own RBAC, nothing installed in the cluster.
- Forwarding changes no cluster object, but it opens a path into the cluster: it starts only from an explicit user action and is reachable from this machine only.
- Forwarded traffic is never logged or written to disk.
