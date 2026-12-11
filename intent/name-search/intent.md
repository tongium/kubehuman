# Intent: find by name

Drafted from the user's request in a session, for the product owner to confirm. Status: draft.
Parent: [../intent.md](../intent.md).

## Problem
- A name turns up in an alert, a log or a chat ("payments-worker is failing"), and it isn't clear what kind of object it is or which namespace it lives in.
- Finding it means guessing the kind and running `kubectl get <kind> -A | grep` for each.

## Affected users
Same as the parent intent.

## Constraints
Same as the parent intent: read-only, the user's own RBAC, responsive on large clusters.
