# Intent: shell into a container

Drafted from the user's request in a session, for the product owner to confirm. Status: draft.
Parent: [../intent.md](../intent.md). This changes the parent's and [browse](../browse/spec.md)'s "exec out of scope".

## Problem
- Checking a file, an env var or the network from inside a container means copying a `kubectl exec` command into a terminal.
- Moving between the app and a terminal loses the context and pod you were looking at.

## Affected users
Same as the parent intent.

## Constraints
- Same as the parent intent: the user's own RBAC, nothing installed in the cluster.
- A shell can change anything the container can, so it starts only after a confirm that names the context, pod and container.
- Terminal output can contain secrets: memory only, never logged or written to disk.
- The container must not reach the user's clipboard.
