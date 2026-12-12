# Spec: resource usage

From: [intent.md](./intent.md). Status: draft for product owner review. Extends [../spec.md](../spec.md) and [../browse/spec.md](../browse/spec.md); their rules still apply.

## Requirements

### Source
- **U1.** Usage comes from the Metrics API (`metrics.k8s.io`, served by metrics-server). If it isn't installed or is forbidden, pages say "Usage needs metrics-server" and show requests and limits only.
- **U2.** Usage is a point-in-time snapshot. It reloads with Refresh and auto-refresh (B8), together with the page's lists, so the page's update time covers it.

### Nodes
- **U3.** The Nodes list (B1) adds columns: CPU and memory used as a % of allocatable, each with a small bar (amber from 70%, red from 90%). The columns sit at the right end of each row, under a header (**NAME**, **CPU**, **MEMORY**); clicking a title sorts by it (name A–Z, usage highest first), and the active title is accented with a down arrow. Without metrics the header shows only NAME and "no metrics". A Node's pod count is in its detail (U4), since counting pods for every Node would mean listing every pod in the cluster.
- **U4.** Nodes and Pods get a **Usage** tab in their detail pane (B6), after Summary and YAML (and Logs, L1). A Node's Usage tab lists every pod on the node, with:

  | Column | Shows |
  |---|---|
  | Pod | name, namespace |
  | CPU | used, request, limit |
  | Memory | used, request, limit |

  - Sorted by CPU used (default) or memory used, highest first: click the CPU or MEMORY column title (as in U3).
  - Usage above the request is marked, and memory near its limit is marked as an OOM risk (90% or more).
  - Clicking a pod opens it in place, with its Logs tab (L1). The Node's pod list stays loaded meanwhile.
- **U5.** Above its pods, the Node's Usage tab shows totals: used, requested and limited, as a % of allocatable.

### Pods
- **U6.** A new page, **Top pods**, in the Cluster section of the sidebar (B1). It lists pods in the namespace scope (R13) with the U4 columns plus node, sorted the same way.
- **U7.** A Pod's Usage tab shows usage per container next to its requests and limits.

## Design
- **Fetch:** `kh-kube` lists `nodes.metrics.k8s.io` and `pods.metrics.k8s.io` (v1beta1) with the dynamic API, as ordinary browse lists (B7–B9) loaded beside the visible page's kinds. Pods on a node come from a `list` with `fieldSelector=spec.nodeName=<node>`, made only when the Usage tab opens, since it spans every namespace. All are `list` calls, so the app stays read-only.
- **Model:** `kh-core::usage` parses Kubernetes quantities (`250m`, `1.5`, `12345n`, `512Mi`, `1G`…), sums requests and limits per pod, and joins metrics to pods by namespace and name. Unit-tested.
- **Format:** CPU in cores or millicores (`0.25`, `250m`), memory in binary units (`512 MiB`, `1.2 GiB`).

## Out of scope
- History and graphs over time (needs Prometheus or similar).
- Storage and network usage.
