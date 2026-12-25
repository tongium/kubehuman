# Intent: change a workload's image

Drafted from the user's request in a session, for the product owner to confirm. Status: draft.
Parent: [../intent.md](../intent.md).

## Problem
- Releasing a new build often means changing just the image tag of a Deployment, StatefulSet or CronJob.
- Today that takes the full YAML editor, or `kubectl set image` in a terminal, to change one line.

## Affected users
Same as the parent intent.

## Constraints
- Same as the parent intent: the user's own RBAC, nothing installed in the cluster.
- A new image rolls out new pods, so it is sent only after a confirm that names the context, object, container and both images.
- It must not overwrite a change someone else made since the object was shown.
