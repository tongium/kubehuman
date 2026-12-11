# Spec: find by name

From: [intent.md](./intent.md). Status: draft for product owner review. Extends [../spec.md](../spec.md) (R9–R12) and [../ip-search/spec.md](../ip-search/spec.md); their rules still apply.

## Requirements
- **N1.** The search field (R9) also matches resource names, case-insensitive substring, of:
  - ConfigMaps, Secrets, Deployments, StatefulSets, DaemonSets, CronJobs and Jobs (the snapshot kinds, R15);
  - Pods, Services and Nodes (the IP records, IP1). Finished Pods are not kept (IP6), so they aren't found.
- **N2.** A filter chip, **Names**, limits search to names. **All** includes names. The other chips stay on contents only.
- **N3.** A resource that matches by name and by content shows once, with the name highlighted. A name-only match shows kind, name and namespace (and IP3 facts for Pods, Services and Nodes).
- **N4.** Opening a result works as R12 and IP4.
- **N5.** Namespace scope (R13) and the 500-result cap apply as for the rest of search.

## Design
- No new fetches: names come from the snapshot already in memory.
- `kh-core::search`: `SearchIn::Names`; `SearchGroup::name_match` marks a matched name, and a group may have a name match and no hits; `SearchResults::name_hits` lists Pods, Services and Nodes whose names match. Unit-tested.
- UI: Pod, Service and Node results merge IP and name matches into one row per object, listed before the other results.

## Out of scope
- Kinds outside the snapshot (custom resources, ReplicaSets, Jobs owned by CronJobs). Browse filters those by name (B2).
- Labels and annotations.
