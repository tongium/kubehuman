# Spec: watch a rollout live

From: [intent.md](./intent.md). Status: draft for product owner review.

## Requirements
- **RW1.** A successful Restart ([M12](../manage/spec.md)), image change ([SI6](../set-image/spec.md)), Scale ([WA8](../workload-actions/spec.md)) or rollback ([DG6](../diagnose/spec.md)) of a Deployment or StatefulSet starts a watch on it, in the edit's context (M3). Not for a CronJob: a new image rolls nothing until its next run.
- **RW2.** Every second, the watch reads that object (`get`) and its pods (`list` in its namespace, by `spec.selector`). A tick is skipped while the last read is in flight.
- **RW3.** The object's browse Summary ([B6](../browse/spec.md)) shows a **ROLLOUT** section first:
  - A spinner and a progress line, as `kubectl rollout status` words it (table below), or the outcome: done, failed, stopped.
  - One row per pod: health dot, name, status (as the Pods list: e.g. ContainerCreating, Terminating, CrashLoopBackOff), ready, restarts, age, and its images.
  - An × stops the watch and hides the section.
- **RW4.** The watch stops when the rollout is done (and no old pod is still terminating: the status counts it done before they end) or failed, after 10 minutes, on ×, or on a context switch, Clear cache or Reset settings. Done and failed keep the last state shown, and the object's list reloads once.
- **RW5.** A failed read shows its error in the section; the watch keeps trying until RW4 stops it.

  | Kind | Waiting (in order) | Failed | Done |
  |---|---|---|---|
  | Deployment | spec not yet observed (`observedGeneration < generation`); `updatedReplicas < replicas`; old pods pending termination (`status.replicas > updatedReplicas`); `availableReplicas < updatedReplicas` | `Progressing` condition with `ProgressDeadlineExceeded` | otherwise |
  | StatefulSet | spec not yet observed; `readyReplicas < replicas`; partitioned: `updatedReplicas < replicas − partition`; `updateRevision ≠ currentRevision` | `OnDelete` strategy (pods don't roll by themselves) | otherwise |

## Design
- **Status** (`kh-core::rollout`): `progress(&RawObject) -> Progress` (RW3 table) and `selector` (matchLabels and matchExpressions). Unit-tested.
- **Read** (`kh-kube::rollout`): `rollout_status`, on the tokio runtime: `get` plus a labelled pod `list`.
- **UI** (`kubehuman::rollout`): watches keyed by context, kind and namespace/name, driven by the app's one-second ticker.

## Out of scope
- Pausing a rollout. Rollback and history: [diagnose](../diagnose/spec.md).
- Watching DaemonSets, or rollouts started outside the app.
