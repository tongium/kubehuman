# Spec: volumes and disk usage

From: [intent.md](./intent.md). Status: draft for product owner review. Extends [../spec.md](../spec.md) and [../browse/spec.md](../browse/spec.md); their rules still apply.

## Requirements

### Page
- **V1.** A new page, **Volumes**, in a Storage section of the sidebar (B1). It lists PersistentVolumeClaims in the namespace scope (R13), as a browse page (B2, B7–B9).
- **V2.** Each row shows name, status (Bound green, Pending amber, Lost red), capacity and storage class, plus disk used as a % of capacity with a small bar (amber from 70%, red from 90%, as U3). When inodes are fuller than bytes, the row shows inodes instead, labelled so. The used column sits at the right end of each row, under a header (**NAME**, **USED**); clicking a title sorts by name, or by the fuller of the two with the fullest first (as U3).
- **V3.** A claim expands to the pods that mount it (B3), matched by `spec.volumes[].persistentVolumeClaim.claimName` in the same namespace. A pod that mounts several claims appears under each.

### Disk usage
- **V4.** Usage comes from the kubelet's stats summary (`GET /api/v1/nodes/<node>/proxy/stats/summary`), which needs `get` on `nodes/proxy`. Only nodes running a pod that mounts a listed claim are asked. Claims match on the summary's `pvcRef` (namespace and name).
- **V5.** The detail pane's Summary (B6) shows status, capacity, requested size, access modes, storage class, volume mode and volume, then **Disk**: used, available and capacity in binary units, and inodes used. Inodes at 90% or more are marked, since a disk can be full on inodes with bytes free.
- **V6.** When usage isn't known, the row and summary say why:

  | Case | Shown |
  |---|---|
  | No running pod mounts the claim | not mounted |
  | The node answered but has no stats for it (some CSI drivers) | no stats from the driver |
  | `nodes/proxy` forbidden | Disk usage needs nodes/proxy access (once, above the list) |
  | Another node error | no data from node `<node>` |

  One node failing doesn't hide usage from the others.
- **V7.** Usage reloads with Refresh and auto-refresh (B8), after the page's pods, so the update time covers it.

## Design
- **Fetch:** the page lists `persistentvolumeclaims` and, as its child kind, `pods`. When the pods list finishes, `kh-kube` gets the stats summary from each needed node (up to 8 at once) with `kube::core::Request::get_subresource("proxy/stats/summary", node)`. All are `get`/`list` calls, so the app stays read-only.
- **Model:** `kh-core::volumes` parses the summary into per-claim stats, finds the nodes to ask and formats sizes. Unit-tested.
- **Keys:** with ten pages, Custom resources moves from ⌘9 to ⌘0 ([keyboard K4](../keyboard/spec.md)).

## Out of scope
- PersistentVolumes and StorageClasses as pages.
- Usage history and alerts (needs Prometheus or similar).
- Expanding, deleting or snapshotting volumes (read-only).
