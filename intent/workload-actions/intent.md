# Intent: pause schedules and scale workloads

Drafted from the user's request in a session, for the product owner to confirm. Status: draft.
Parent: [../intent.md](../intent.md).

## Problem
- During an incident or maintenance, a CronJob has to stop firing for a while, then start again.
- Load changes, or a stuck service, call for more, fewer or no replicas, quickly.
- Today both take the full YAML editor, or `kubectl` in a terminal, to change one field.

## Affected users
Same as the parent intent.

## Constraints
- Same as the parent intent: the user's own RBAC, nothing installed in the cluster.
- Both can take a service down or miss work, so the user must see the target and the consequence before anything is sent.
- It must not overwrite a replica count someone, or an autoscaler, changed since it was shown.
