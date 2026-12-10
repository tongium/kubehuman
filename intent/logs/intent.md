# Intent: pod logs

Drafted from the user's request in a session, for the product owner to confirm. Status: draft.
Parent: [../intent.md](../intent.md). This changes the parent's "logs out of scope".

## Problem
- Finding out why a pod is unhealthy usually ends in its logs, which means leaving the app for `kubectl logs`.
- Many apps log JSON. Raw JSON lines are hard to scan for the level and message.
- A crash-looping container's useful logs are in its previous run (`kubectl logs --previous`), which people forget.

## Affected users
Same as the parent intent.

## Constraints
- Same as the parent intent: read-only, the user's own RBAC.
- Logs can contain secrets. They stay in memory only, never written to disk or sent anywhere.
- Stays responsive with chatty pods.
