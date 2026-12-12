# Intent: browse resources

Drafted from the user's request in a session, for the product owner to confirm. Status: draft.
Parent: [../intent.md](../intent.md) ("browse resources and see how they relate").

## Problem
- Seeing what runs in a cluster and why something is unhealthy takes several `kubectl get`/`describe` calls.
- Finding which pods belong to a Deployment or StatefulSet, or which Jobs a CronJob started, means matching labels and owners by hand.
- Custom resources are hard to find without knowing their names.
- Jobs started by hand and built-in kinds without a page (DaemonSets, Ingresses, HPAs and others) can't be seen at all.

## Affected users
Same as the parent intent.

## Constraints
Same as the parent intent: read-only, the user's own RBAC, secrets masked, responsive on large clusters.
