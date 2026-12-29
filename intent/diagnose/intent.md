# Intent: see what broke, and undo it

Drafted from the user's request in a session, for the product owner to confirm. Status: draft.
Parent: [../intent.md](../intent.md).

## Problem
- A Pod is Pending or keeps failing, and the reason is only in its events. Today that takes `kubectl describe` in a terminal.
- A bad release has to be undone fast. Today that takes `kubectl rollout history`, then `rollout undo`, without seeing which images come back.

## Affected users
Same as the parent intent.

## Constraints
- Same as the parent intent: the user's own RBAC, nothing installed in the cluster.
- Going back changes what runs, so the user must see what will run before anything is sent.
- It must not undo a release someone else made since the history was shown.
- Reads stay cheap: only for the object on screen.
