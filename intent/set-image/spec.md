# Spec: change a workload's image

From: [intent.md](./intent.md). Status: draft for product owner review. Extends [manage](../manage/spec.md): its confirm (M1–M3) and errors (M6) apply.

## Requirements
- **SI1.** In the browse Summary ([B6](../browse/spec.md)) of a Deployment, StatefulSet or CronJob, each IMAGES row (one per app container, not init) has an **Edit image** (pencil) action.
- **SI2.** It opens an inline field in the row, in the red edit frame (M2), with the current image. The tag is selected (the digest instead, if the image is pinned by one), so typing replaces it. Enter or Save asks to confirm. Esc or Cancel closes it.
- **SI3.** Before the confirm, it refuses an image that is empty, has spaces, or is the current image.
- **SI4.** The confirm (M1) names the context, kind and namespace/name, the container, the new image and the current one.
- **SI5.** After the confirm, it does what `kubectl set image` does for that container: a strategic merge patch of the pod template's `containers` entry with that name (`spec.template.spec`, or `spec.jobTemplate.spec.template.spec` for a CronJob). It first re-reads the object and refuses if that container's image is no longer the one shown ("The image changed since it was shown"); the patch carries the re-read `resourceVersion`. A status update during a rollout doesn't block it. Errors keep the field open.
- **SI6.** After a save, the field closes, a toast names the container and object, and the list reloads (M7). A Deployment or StatefulSet then shows its rollout live ([RW1](../rollout-watch/spec.md)).
- **SI7.** The field closes without saving when another object or tab is shown, or the context changes (M3).

## Design
- **Checks** (`kh-core::manage`): `image_tag_range` (the tag, else the digest, of an image reference) and `check_image` (SI3). Unit-tested.
- **Write** (`kh-kube::manage::set_image`): on the tokio runtime; refuses kinds other than SI1; `get`, then `Api<DynamicObject>::patch` with `Patch::Strategic`. Errors as M6.
- **UI** (`kubehuman`): `EditTarget::Image` in the one edit session (manage Design), with a single-line `TextInput`.

## Out of scope
- Init containers, DaemonSets, Jobs and Pods. Several containers at once.
- Rollback and history: [diagnose](../diagnose/spec.md).
