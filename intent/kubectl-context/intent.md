# Intent: kubectl context mismatch

Drafted from the user's request in a session, for the product owner to confirm. Status: draft.
Parent: [../intent.md](../intent.md).

## Problem
- Users switch context in the app, then run `kubectl` in a terminal and forget it's still on its own context. Commands then hit the wrong cluster.

## Affected users
Same as the parent intent.

## Constraints
- Same as the parent intent: the app stays read-only and never writes the kubeconfig (R3).
