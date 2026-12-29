# Spec: browse resources

From: [intent.md](./intent.md). Status: ready for product owner review. Extends [../spec.md](../spec.md); its hard rules and R1–R17 still apply. Editing: [manage](../manage/spec.md).

## Requirements

### Sidebar
- **B1.** The sidebar lists kinds in sections with an icon each. Sections are separated by rules, and only Others is labelled. The list scrolls when it doesn't fit. The app opens on ConfigMaps.

  | Section | Items |
  |---|---|
  | Cluster | Nodes, Top pods ([usage U6](../usage/spec.md)) |
  | Workloads | Deployments, StatefulSets, CronJobs, Jobs (only those no CronJob started; the rest show under their CronJob) |
  | Config | ConfigMaps, Secrets |
  | Network | Services |
| Storage | Volumes ([volumes V1](../volumes/spec.md)) |
  | Others | Built-in (B14), Custom resources, Helm ([HE1](../helm/spec.md)) |

### Lists
- **B2.** Each page lists its kind in the active namespace scope (R13), filterable by name. Rows show name, namespace (when more than one), a status and age.
  - The CronJobs list footer opens CronJob analytics ([T1](../cron-timeline/spec.md)).
- **B3.** Clicking a row opens it, expands its children and collapses other rows; the chevron toggles. Children:
  - Deployment → its Pods: the Pod's ReplicaSet owner is named `<deployment>-<pod-template-hash>`.
  - StatefulSet → its Pods, by `ownerReferences`.
  - CronJob → its Jobs, by `ownerReferences`.
  - Job, DaemonSet → their Pods, by `ownerReferences`.
  - PersistentVolumeClaim → the Pods that mount it ([V3](../volumes/spec.md)).
  - Service → the Pods its `spec.selector` matches, in its namespace. No selector (e.g. ExternalName) matches none.
- **B4.** ConfigMaps and Secrets pages use the snapshot (R5–R8, R15). Secrets are never loaded through the browse path, so they can't appear unmasked in YAML.
- **B5.** Custom resources: the list first shows installed types grouped by API group, from `customresourcedefinitions`. On 403 it falls back to API discovery. Picking a type lists its objects.
- **B5a.** A star on each type (in the type list, and beside the open type's name) pins it to the sidebar, indented under its page (Custom resources, or Built-in for B14 types). Clicking a pinned item opens that type's list. Click the star again to unpin. Pins are saved per context in settings.

### Detail
- **B6.** Selecting a row opens a detail pane with two tabs:
  - **Tab style:** underline tabs on the header's bottom rule. The open one has full-colour text and an accent underline; the others are muted.
  - **Summary:** a readable view per kind (table below).
  - **Long text in the detail pane:** names, field labels and key names wrap. Fixed-height text (header status, Usage pod rows) shows the full text on hover.
  - **YAML:** the full object, syntax-coloured and selectable (R17), with a copy button for the whole text. `metadata.managedFields` is dropped. Deployments, StatefulSets, HPAs, Services and CronJobs can be edited in a modal, with a confirm before saving ([M4](../manage/spec.md)).
  - Pods add **Logs** ([L1](../logs/spec.md)); Nodes and Pods add **Usage** ([U4](../usage/spec.md)); Pods and Services add **Commands** (B6b).

  | Kind | Summary |
  |---|---|
  | Node | Ready, roles, pool (B15), version, IPs, OS, runtime, capacity (memory in KiB/MiB/GiB), taints, conditions |
  | Deployment, StatefulSet | ready/desired, images (editable, [SI1](../set-image/spec.md)), strategy or service, selector, conditions |
  | CronJob | schedule, suspended, last run, active Jobs, images (editable, SI1) |
  | Job | succeeded/completions, failed, start and finish, duration |
  | Pod | kubectl-style status (e.g. CrashLoopBackOff, OOMKilled, Terminating), ready, restarts, node, IP, containers with state and last termination |
  | Service | type, cluster IP, external address, ports, selector |
  | Custom | API version, conditions if any |

  All kinds also show namespace, age, owner, labels and events ([DG1](../diagnose/spec.md)). Deployments add their history ([DG3](../diagnose/spec.md)).
- **B6b.** **Commands** lists kubectl commands to run in a terminal, each selectable with a copy button and shell-coloured (command, flags, values, ports). The app never runs them, except that a port-forward row can be started ([P1](../port-forward/spec.md)) and an exec row opens a shell after a confirm ([X1](../exec/spec.md)). Each has `-n <ns>`, shell-quoted when needed. `--context <ctx>` is left out, since picking a context also switches kubectl ([M10](../manage/spec.md)); it's added only while kubectl's current context differs from the app's ([kubectl-context](../kubectl-context/spec.md)).

  | Section | Shown for | One per | Command |
  |---|---|---|---|
  | Exec | Pod | app container (not init) | `exec -it <pod> -c <container> -- sh` |
  | Port forward | Pod | TCP `containerPort` | `port-forward pod/<pod> <local>:<port>` |
  | Port forward | Service | TCP `spec.ports[].port` | `port-forward svc/<svc> <local>:<port>` |

  - **Local port:** the same number, except ports below 1024 (root-only) move to 8000 + port (80 → 8080, 443 → 8443). No two commands share a local port: a clash steps to the next free one, and ports from 1024 keep theirs. A moved port's caption says so (`→ localhost:8080`).
  - A divider separates the sections.
  - Each port is listed once. port-forward is TCP only, so UDP and SCTP ports are left out. An empty section says so.
- **B10.** A Job's duration runs from `status.startTime` to `completionTime`, or, for a failed Job, to its Failed condition's `lastTransitionTime`. A Job still running shows the time so far, marked "running". Job rows under a CronJob show it too, worded so it can't be mistaken for the age beside it: `took 2m 10s · 3h`, or `running 1m 5s · 3h`.

- **B11.** A Service's Summary has a **Selects** section: links to the Pods it selects (B3), with their status, and to the Deployments and StatefulSets that own them. A link opens that object in the detail pane and is part of the link history ([R19](../spec.md)). The object's kind loads if it isn't cached (B7).

### Loading
- **B7.** A page's kinds load when it's first opened, and stay cached per context.
- **B8.** Auto-refresh (R15) reloads the snapshot and the visible page's kinds that aren't live ([LU12](../live-updates/spec.md)); Refresh reloads more (B12). Other cached pages are marked stale and reload when next opened. The update time (R15) is the visible page's data time.
- **B9.** A 403 on a list shows "No access" in that list. Cluster-scoped kinds (Nodes, custom resource types) have no per-namespace fallback.
- **B12.** The Refresh icon and ⌘R reload the snapshot and the visible page first, then every other B1 page's kind except Built-in and Custom resources, with their child kinds and metrics. Secrets still wait for [R16](../spec.md). Auto-refresh reloads only the visible page (B8). The icon spins and ignores clicks until all of it is done.
- **B13.** Loading shows a spinner: in place of a sidebar item's count while its kind loads, above "Loading…" notes in panes, and in place of the bottom bar's status dot during a first load.
- **B14.** Built-in: a fixed list of built-in kinds that have no page, grouped by API group like B5 (core first): DaemonSet, ReplicaSet, Ingress, IngressClass, NetworkPolicy, Endpoints, EndpointSlice, HorizontalPodAutoscaler, PodDisruptionBudget, PersistentVolume, StorageClass, Namespace, Event, LimitRange, ResourceQuota, ServiceAccount, PriorityClass, Role, RoleBinding, ClusterRole, ClusterRoleBinding. Picking one lists its objects. Like custom resources, a type loads only when opened, and Refresh (B12) reloads it only while it's the visible page. DaemonSets show `ready/desired`; the others use the generic status.
- **B15.** Nodes rows show, under the name, a status dot coloured by health (the full status, e.g. `Ready, SchedulingDisabled`, on hover), then the pool name (no "pool" prefix; GKE names already end in `-pool`) and age. The pool is read from the first label found: `cloud.google.com/gke-nodepool`, `eks.amazonaws.com/nodegroup`, `alpha.eksctl.io/nodegroup-name`, `karpenter.sh/nodepool`, `karpenter.sh/provisioner-name`, `kubernetes.azure.com/agentpool`, `agentpool`, `doks.digitalocean.com/node-pool`, `node-pool`. The Nodes filter matches the name or the pool.

## Design
- **Fetch:** `kh-kube` lists with the dynamic API (`DynamicObject`), paginated, with the R14 per-namespace fallback. It refuses core `secrets`. One `kube::Client` is cached per context.
- **Model:** `kh-core::browse` holds the raw object (JSON, without `managedFields`), the summaries, pod status, child linking and YAML (`serde-saphyr`). All are unit-tested.
- **Stale results:** each (context, kind) list has its own generation, so a refresh can't drop a list that's still loading.

## Out of scope
- A standalone Pods page (Pods are reached through owners, Top pods and IP search).
- Kind-specific summaries for B14 types beyond DaemonSet status; they show the generic Summary and YAML.
- Port forward: [../port-forward/spec.md](../port-forward/spec.md). Exec: [../exec/spec.md](../exec/spec.md). Pod logs: [../logs/spec.md](../logs/spec.md).
- Live watching: [../live-updates/spec.md](../live-updates/spec.md).
