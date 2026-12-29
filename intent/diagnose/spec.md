# Spec: see what broke, and undo it

From: [intent.md](./intent.md). Status: draft for product owner review. Extends the browse Summary ([B6](../browse/spec.md)) and [manage](../manage/spec.md): its confirm (M1–M3) and errors (M6) apply.

## Requirements

### Events
- **DG1.** Every kind's Summary ends with an **EVENTS** section, except an Event's own. One row per event, newest first: reason, message, count when over 1, and age. Warnings have the alert icon.
- **DG2.** It shows the newest 10 and says how many more there are. With none, it says "No recent events".

### History and rollback
- **DG3.** A Deployment's Summary has a **HISTORY** section: one row per revision (its ReplicaSets), newest first, with the revision number, images and age. The running one is marked `current`.
- **DG4.** Each other row has a **Roll back** (undo icon, tooltip) icon button. The confirm (M1) also shows the revision, its images and the current ones, and says that ConfigMaps and Secrets don't go back.
- **DG5.** After the confirm, it does what `kubectl rollout undo --to-revision` does: puts the revision's pod template back, and its `kubernetes.io/change-cause`. It re-reads both objects first, sends the re-read `resourceVersion`, and refuses if:
  - the current revision is no longer the one shown;
  - the Deployment is paused;
  - the ReplicaSet isn't the Deployment's, or its template is already the current one.
- **DG6.** After it's done, a toast names the Deployment and revision, the list reloads, and a rollout watch starts ([RW1](../rollout-watch/spec.md)).

### Loading
- **DG7.** Both load when the Summary opens. They reload when the object changes (at most every 5 seconds) and on refresh (R15). The old rows stay until the new ones arrive.
- **DG8.** Each section shows its own error, such as "No access". The rest of the Summary still works.
- **DG9.** A deleted object ([LU7](../live-updates/spec.md)) keeps the rows it had, without Roll back.

## Design
- **Rows** (`kh-core::diagnose`): `events`, `revisions`, and `roll_back_body` (the DG5 checks). Unit-tested.
- **I/O** (`kh-kube::diagnose`), on the tokio runtime:
  - `events`: `list` with a field selector on the object's kind and name, and its UID except for a Node (the kubelet doesn't put the real one). Events of cluster-scoped objects are in `default`.
  - `revisions`: `list` of ReplicaSets by the Deployment's selector.
  - `roll_back`: `get` both, then `replace` the Deployment.
- **UI** (`kubehuman::diagnose`): one `Extras` for the open object, checked by the app's one-second ticker.

## Out of scope
- Rollback of StatefulSets and DaemonSets. Comparing revisions.
- A workload's Pods' events: open the Pod.
