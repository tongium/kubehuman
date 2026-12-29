# Intent: see what Helm installed

Drafted from the user's request in a session, for the product owner to confirm. Status: draft.
Parent: [../intent.md](../intent.md).

## Problem
- Much of a cluster comes from Helm charts, but the app doesn't show which chart and version made what's running, or with which values.
- Today that takes `helm list`, `helm history` and `helm get values` in a terminal, one release at a time.
- `helm get values` prints passwords in plain text.

## Affected users
Same as the parent intent.

## Constraints
- Same as the parent intent: the user's own RBAC, nothing installed in the cluster.
- It must work without the `helm` command.
- Values often hold passwords and tokens, so they're as sensitive as Secrets.
