# Intent: live updates

Drafted from the user's request in a session, for the product owner to confirm. Status: draft.
Parent: [../intent.md](../intent.md) (open question "Live updates or snapshot?").

## Problem
- What's on screen can be out of date, and nothing shows that an object has changed or gone.
- To follow something as it happens (pods starting, a Job finishing, a node going NotReady), the user keeps pressing Refresh.
- A short auto-refresh interval loads everything again each time, even when nothing changed. That is slow on a large cluster and adds load to its API server.

## Affected users
Same as the parent intent. Most of all, on-call engineers during an incident.

## Constraints
- Same as the parent intent: the user's own RBAC, nothing installed in the cluster, responsive on large clusters.
- Secret values are held no longer, and fetched no more often, than today.
- Low load on the cluster: only for what the user is looking at.
- The user can always tell whether the data is current.
- A change on screen never disturbs what the user is reading, selecting or editing.
