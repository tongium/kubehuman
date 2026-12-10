# Intent: CronJob timeline

Drafted from the user's request in a session, for the product owner to confirm. Status: draft.
Parent: [../intent.md](../intent.md).

## Problem
- Many CronJobs fire at the same popular times (midnight, the top of the hour). The pile-ups load the cluster and its databases, and are hard to spot.
- Seeing which hours of the day are busy means reading every schedule, converting time zones and guessing how long each job runs.
- Suspended CronJobs make it unclear what actually runs.

## Affected users
Same as the parent intent. Mostly SREs and people choosing a schedule for a new job.

## Constraints
- Same as the parent intent: read-only, the user's own RBAC, nothing installed in the cluster.
- Works from what the cluster already keeps. There's no run history beyond the last few Jobs.
