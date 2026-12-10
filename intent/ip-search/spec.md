# Spec: find by IP

From: [intent.md](./intent.md). Status: draft for product owner review. Extends [../spec.md](../spec.md) and [../browse/spec.md](../browse/spec.md); their rules still apply.

## Requirements
- **IP1.** The sidebar search (R9) also matches IP addresses of:
  - Pods: `status.podIPs`;
  - Services: cluster IPs, external IPs and load balancer ingress;
  - Nodes: all `status.addresses` of type InternalIP or ExternalIP.

  Matching is a substring, so `10.42.3.` finds a whole range.
- **IP2.** A new filter chip, **IPs**, limits search to IPs. **All** includes IPs too.
- **IP3.** Each result shows kind, name, namespace, the matched IP, and:
  - Pod: node, owner (Deployment, StatefulSet, DaemonSet, Job) and status;
  - Service: type;
  - Node: address type.
- **IP4.** Opening a result opens that object's detail in Browse (B6).
- **IP5.** Pods and Services follow the namespace scope (R13). Nodes are cluster-wide. A 403 shows "no access" as in R14 and B9.
- **IP6.** Pod IPs belong to running pods only. Pods that have finished (Succeeded, Failed) are left out, since their IP may already be reused.

## Design
- **Fetch:** the snapshot fetch (R15) also lists Pods, Services and Nodes with typed APIs, paginated, with the same per-namespace fallback. Refresh reloads them.
- **Size:** only a slim `IpEntry { kind, namespace, name, ips, extra }` is kept per object, not the full object. That keeps tens of thousands of pods cheap.
- **Search:** `kh-core::search` gets `SearchIn::Ips` and an IP index built with the rest of the snapshot. Unit-tested.
- **Opening:** IP4 reuses the browse detail. A Pod opens on its own (it isn't a page in B1), with the owner shown as now.

## Out of scope
- Reverse DNS and external IPs outside the cluster.
- Endpoints and EndpointSlices.
