# Spec: pause schedules and scale workloads

From: [intent.md](./intent.md). Status: draft for product owner review. Extends [manage](../manage/spec.md): its confirm (M1–M3) and errors (M6) apply.

## Requirements

Both actions are in the browse detail header, next to Restart (M12) and Run now (M13). They need the object's current state, so snapshot pages don't have them.

### Suspend and resume a CronJob
- **WA1.** A CronJob has **Suspend** (pause icon), or **Resume** (resume icon) while it's suspended.
- **WA2.** The confirm (M1) also says what happens:
  - Suspend: no new runs start, and Jobs already running continue.
  - Resume: runs start on schedule again, and a run missed while suspended can start right away.
- **WA3.** After the confirm, it sets `spec.suspend` with a merge patch. The toast names the CronJob, and the list reloads (M14).

### Scale a Deployment or StatefulSet
- **WA4.** A Deployment or StatefulSet has **Scale** (scale icon). It opens the confirm dialog (M1), which also has the current replica count and a **Replicas** field, with the current count selected. ↑ and ↓ change it by 1. Enter or **Scale** sends it. Esc or Cancel closes it.
- **WA5.** It refuses anything but a whole number from 0 to 2147483647, and the current count.
- **WA6.** The dialog warns, without blocking, when:
  - the field is 0: every pod stops;
  - a HorizontalPodAutoscaler targets the object: it can change the count again. The dialog looks for one in the namespace when it opens; if that read fails, it shows no warning.
- **WA7.** After the confirm, it does what `kubectl scale --current-replicas` does, through the `scale` subresource (so RBAC on `deployments/scale` is enough). It re-reads the scale first and refuses if the count is no longer the one shown; the patch carries the re-read `resourceVersion`.
- **WA8.** After it's done, a toast names the object and the new count, the list reloads, and a rollout watch starts ([RW1](../rollout-watch/spec.md)). No watch for a StatefulSet with the `OnDelete` strategy: the watch reports those as failed.

## Design
- **Checks** (`kh-core::manage`): `is_suspended`, `replicas`, `check_replicas` (WA5) and `autoscaler_for` (WA6). Unit-tested.
- **Write** (`kh-kube::manage`): `set_suspend` and `scale`, on the tokio runtime. `scale` refuses other kinds.
- **UI** (`kubehuman::manage`): `Action::Suspend`, and `EditTarget::Scale`, which opens straight in the confirm with a `TextInput`.

## Out of scope
- Suspending a Job. Scaling ReplicaSets and custom resources.
- Changing an autoscaler's limits: edit its YAML (M4).
- Several objects at once.
