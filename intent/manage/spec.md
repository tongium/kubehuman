# Spec: manage resources and contexts

From: [intent.md](./intent.md). Status: draft for product owner review. Extends [../spec.md](../spec.md); its secret rules still apply. Replaces the parent's read-only rule (R3) and [browse](../browse/spec.md) "YAML: read-only".

## Requirements

### Confirm every change
- **M1.** Save, and every action (M8b, M11, M12, M13, opening a shell [X2](../exec/spec.md), changing an image [SI4](../set-image/spec.md), suspending or scaling [WA](../workload-actions/spec.md), rolling back [DG4](../diagnose/spec.md)), never writes directly. It opens a confirm dialog that names the context, the action, kind, namespace/name and (for a value) the key. It never shows a secret value. **Save** in the dialog sends it. **Cancel** or Esc goes back to the editor with the edit kept, or, for an action, closes the dialog.
- **M2.** While a save is in flight, Save and the dialog ignore further clicks. Open editors have a red border and a red Save button.
- **M3.** An editor targets the context it was opened in. Switching context, or opening another popover, closes it without saving.

### Edit YAML
- **M4.** Only these kinds can be edited as YAML: **Deployment, StatefulSet, HorizontalPodAutoscaler, Service, CronJob**. Their detail has an **Edit YAML** (pencil) action: in the browse YAML tab ([B6](../browse/spec.md)), and in the header on snapshot pages. Other kinds stay read-only, except through the forms below (M8–M8b, M12–M13); the backend refuses YAML for them too. It opens a modal editor with YAML syntax colours and line numbers. The modal title is the object's namespace/name. The object is fetched fresh (`get`) when the modal opens.
- **M5.** Save parses the YAML. Before the confirm, it refuses YAML that doesn't parse, or that changes `apiVersion`, `kind`, `metadata.name` or `metadata.namespace`. After the confirm, it replaces the object (`PUT`). Cancel or Esc closes the modal. A click outside doesn't.
- **M6.** `metadata.resourceVersion` is always sent as it was fetched, whatever the edited text says. If the object changed since then, the save fails with "changed since you opened it" and the edit stays open. Other errors (403, validation) show the server's message.
- **M7.** After a save, the modal closes with a toast, and the object's list and the snapshot reload.

### Edit and add keys
- **M8.** Each text key of a ConfigMap or Secret has an **Edit** (pencil) action. It opens an editor with the value (decoded, for a Secret). Binary keys can't be edited.
  - **Short values** open inline, under the key.
  - **Long values** (over 12 lines or 500 characters) open in a full-size modal with line numbers. Its title is the object's namespace/name and the key. Like the YAML modal (M5), a click outside doesn't close it.
  - **Full size** under an inline editor (also for Add key, M8a) moves the edit to the modal, with the text kept.
  - **Syntax colours**, inline and in the modal, if the value is JSON or YAML. The key's extension decides (`.json`, `.yaml`, `.yml`); without one of those, the content does. They're only colours: Save doesn't check the syntax.
  - **Indent guides** come with the colours, here and in the YAML modal (M4): a thin vertical line from each parent down its nested lines. The innermost one around the cursor is stronger.
- **M8a.** **Add key**, above the keys of a ConfigMap or Secret, opens a key-name field and a value editor. Key names must match `[-._a-zA-Z0-9]+`, be at most 253 characters, and not be an existing key (text or binary).
- **M8b.** Each key (text or binary) has a **Delete** (trash) action. After the confirm, it removes the key with a merge patch that sets it to `null` (`data`, and `binaryData` for a ConfigMap), with the loaded `resourceVersion` as in M6.
- **M9.** After the confirm, it patches only that key (`data.<key>`, base64 for a Secret, a JSON merge patch with the loaded `resourceVersion` as in M6), then re-fetches the snapshot. Values re-mask (R6). The toast names the key only (R7).

### Actions
- **M12.** A Deployment's or StatefulSet's detail header has **Restart** (with a restart icon). After the confirm, it does what `kubectl rollout restart` does: patches `spec.template.metadata.annotations["kubectl.kubernetes.io/restartedAt"]` with the current time (RFC 3339), so pods roll out again.
- **M13.** A CronJob's detail header has **Run now** (with a play icon). After the confirm, it does what `kubectl create job --from=cronjob/<name>` does: creates a Job from the CronJob's `jobTemplate` (labels, annotations and spec), with `generateName: <name>-manual-` (the name is cut so the Job name stays within 63 characters), the annotation `cronjob.kubernetes.io/instantiate: manual`, and an owner reference to the CronJob. The toast names the new Job.
- **M14.** After an action, the toast says it was done, and the list and snapshot reload as in M7. A Restart also starts a live rollout watch ([RW1](../rollout-watch/spec.md)).

### Contexts
- **M10.** Picking a context in the picker also makes it `kubectl`'s current context (like `kubectl config use-context`). If that write fails, the app still switches and a toast says so.
- **M11.** Each context row in the picker shows a faint grey ×. Hovering the row doesn't change it; only hovering the × itself turns it red. Clicking it closes the picker and opens the confirm dialog (M1) naming the context, so a double-click can't delete. **Delete** there removes the context entry from the kubeconfig (like `kubectl config delete-context`; clusters and users stay). The active context can't be deleted. If it was kubectl's current context, `current-context` is cleared.

## Design
- **Edit state** (`kubehuman`): at most one open editor (`EditSession`). It holds its target (YAML: `ResType`, namespace and name; key: the `ResourceRef` and key, or a new key; an action: delete key, restart, run now, with no editor), the context it was opened in, and a pending write while the confirm is shown.
- **Editor:** a multi-line text editor (`editor.rs`) adapted from the single-line input.
  - Newline keeps the indent. Tab inserts 2 spaces. ⌘↑/⌘↓ jump to the start or end, and Page Up/Page Down move by a screenful (⇧ selects). Multi-line paste works. Double-click selects a line. Scrolling follows the cursor, with the app's draggable scrollbars. A drag-select held past an edge keeps scrolling that way.
  - The inline key editor (M8) is as wide as the pane; long lines scroll sideways inside it, so Save stays in view. The wheel scrolls the editor first, and the pane only past its first or last line.
  - Keys: ⌘S or ⌘↩ save (opens the confirm), Esc cancel.
  - Colours come from `kh-core::syntax`, which picks JSON or YAML and the tokenizer.
    - JSON by content must parse whole. YAML by content needs every top-level line to be a key, list item or comment, and at least two of them.
    - A syntax found by content stays while the text is edited, so a half-typed line doesn't drop the colours.
    - Detection makes no copy of the value, since it can be a secret.
  - Guides come from `kh-core::syntax::indent_guides`, which follows the nesting, so any indent width works. Once per text change.
  - Lines are shaped once per text change. Line numbers sit in a gutter that stays put when the text scrolls sideways; only the rows in view are drawn.
  - The text is held in `Zeroizing<String>`, and the buffer is zeroized on drop.
- **Validate** (`kh-core::manage`): YAML → JSON (serde-saphyr) with the M5 identity checks and the M6 version pin; key names (M8a). Unit-tested.
- **Fetch and write** (`kh-kube::manage`): on the tokio runtime.
  - `get_object` and `replace_object` refuse kinds outside M4 (`ResType::yaml_editable`).
  - YAML: `Api<DynamicObject>::replace`.
  - Keys: `patch` (merge) on the Secret or ConfigMap; delete sets the key to `null`.
  - Restart: merge `patch` on the Deployment. Run now: `get` the CronJob, then `create` the Job. A Secret body is built in a `Zeroizing` buffer and is never logged or `Debug`-printed.
  - 409 → "changed since you opened it"; other errors go through `error::classify`.
- **Kubeconfig** (`kh-kube::kubeconfig`): follows kubectl's file rules for a merged `KUBECONFIG`.
  - `current-context` is written to kubectl's default file: the only file, or else the first file that exists, or else the last file. Without `KUBECONFIG`, `~/.kube/config`. Checked against kubectl 1.37.
  - A context is deleted from each file that defines it.
  - Files round-trip as untyped YAML values, so every field stays. Comments are lost, as with kubectl. The write goes to a temp file in the same folder, which is then renamed into place, and the file mode is kept.
  - It runs on the background executor, and then the app re-reads the kubeconfig.

## How each intent constraint is met
| Constraint | How |
|---|---|
| RBAC | Writes use the same client and identity. 403 shows as "No access". |
| No accidental change | Every write needs Save (or an action button) and then a confirm that names the context and target (M1), sent to the context the edit was opened in (M3). |
| Secrets safe | Secrets aren't fetched as YAML. Edit buffers and patch bodies are `Zeroizing` and never logged, and the confirm never shows the value. Nothing goes to disk. See parent concern 6. |
| Kubeconfig | Writes only on pick or delete (M10, M11), atomically, in kubectl's format and file rules. |

## Out of scope
- Creating or deleting cluster objects, except the Job that Run now creates (M13). Renaming keys.
- YAML editing of other kinds (M4).
- Suspend and scale: [workload-actions](../workload-actions/spec.md). Rollback: [diagnose](../diagnose/spec.md).
- Secrets as YAML (B4): their values are edited one key at a time.
- Changing an image from the Summary: [set-image](../set-image/spec.md).
- Port forward: [port-forward](../port-forward/spec.md). Shell (confirmed like an action): [exec](../exec/spec.md).
