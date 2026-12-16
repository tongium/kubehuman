# Intent: manage resources and contexts

Drafted from the user's request in a session, for the product owner to confirm. Status: draft.
Parent: [../intent.md](../intent.md). This lifts the parent's "read-only" and "editing resources out of scope".

## Problem
- Fixing a wrong value means leaving the app for `kubectl edit`, or for `get -o yaml`, editing the file and then `apply`.
- Changing one secret value takes base64 encoding by hand and a `kubectl patch`.
- Switching context in the app doesn't switch `kubectl`. Terminal commands then hit the wrong cluster ([kubectl-context](../kubectl-context/intent.md)).
- Stale contexts pile up in the kubeconfig and clutter the picker.

## Affected users
Same as the parent intent.

## Constraints
- The user's own RBAC still decides what can change.
- A change to the cluster is never made by accident. Every change needs an explicit confirmation that names its target.
- Secret values stay safe as in the parent intent: never on disk or in logs, and masked until revealed.
- The kubeconfig changes only on an explicit user action, and kubectl can still read it.
