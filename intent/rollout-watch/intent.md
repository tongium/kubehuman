# Intent: watch a rollout live

Drafted from the user's request in a session, for the product owner to confirm. Status: draft.
Parent: [../intent.md](../intent.md).

## Problem
- After a restart or a new image, the user wants to see the pods roll: new ones starting, old ones ending, any crash.
- The app refreshes at the chosen interval (R15), often too slowly to follow a rollout, and the user ends up running `kubectl rollout status` in a terminal.

## Affected users
Same as the parent intent.

## Constraints
- Same as the parent intent: read-only reads, the user's own RBAC.
- Polling must stay cheap (one object and its pods), and never run forever.
